//! 隔离 PDFium 子进程客户端：按需拉起无窗口子进程，子进程崩溃时自动记录并自愈重建。

use crate::PdfSysError;
use crate::worker_proto::{WorkerRequest, WorkerResponse, read_frame, write_frame};
use std::fs::{self, OpenOptions};
use std::io::{BufReader, BufWriter, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_CRASH_LOG_BYTES: u64 = 64 * 1024;
static SHARED_WORKER: OnceLock<PdfWorkerClient> = OnceLock::new();
static WORKER_PDFIUM_PATH: OnceLock<Result<PathBuf, String>> = OnceLock::new();

/// 启动配置（可执行文件路径与启动参数）。
#[derive(Debug, Clone)]
struct LaunchSpec {
    exe: PathBuf,
    args: Vec<String>,
}

/// 存活中的子进程连接。
struct LiveChild {
    child: Child,
    stdin: BufWriter<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

/// 受互斥锁保护的持久子进程状态。
struct WorkerState {
    spec: LaunchSpec,
    generation: u64,
    live: Option<LiveChild>,
}

/// 面向调用方的线程安全 PDFium 隔离客户端。
#[derive(Clone)]
pub struct PdfWorkerClient {
    state: Arc<Mutex<WorkerState>>,
}

/// 启用进程外 PDFium 隔离模式（复用当前可执行文件的 `--pdf-worker` 子命令）。
pub fn enable_isolated_pdfium_worker() {
    let Ok(exe) = std::env::current_exe() else { return };
    let _ = SHARED_WORKER.set(PdfWorkerClient::new(exe, vec!["--pdf-worker".into()]));
}

/// 返回已启用的全局隔离客户端（未启用时走进程内模式）。
pub(crate) fn shared_worker() -> Option<&'static PdfWorkerClient> {
    SHARED_WORKER.get()
}

/// 查询隔离模式下子进程的 PDFium 加载路径（缓存结果）。
pub(crate) fn isolated_pdfium_status() -> Option<Result<PathBuf, String>> {
    let client = shared_worker()?;
    Some(WORKER_PDFIUM_PATH.get_or_init(|| client.ping()).clone())
}

impl PdfWorkerClient {
    /// 使用指定命令创建独立隔离客户端（可用于集成测试）。
    pub fn new(exe: PathBuf, args: Vec<String>) -> Self {
        let state = WorkerState { spec: LaunchSpec { exe, args }, generation: 0, live: None };
        Self { state: Arc::new(Mutex::new(state)) }
    }

    /// 探活并获取子进程内 PDFium 实际路径。
    pub fn ping(&self) -> Result<PathBuf, String> {
        let (resp, _, _) = self.call("ping", &WorkerRequest::Ping, &[]).map_err(|e| e.to_string())?;
        match resp {
            WorkerResponse::Pong { path } => Ok(PathBuf::from(path)),
            WorkerResponse::Err(err) => Err(err.into_sys().to_string()),
            _ => Err("PDFium 隔离进程返回了无效探活响应".into()),
        }
    }

    /// 发送一次隔离 RPC；子进程崩溃时清理并自增代次，绝不拖垮主进程。
    pub(crate) fn call(
        &self,
        op: &str,
        req: &WorkerRequest,
        blob: &[u8],
    ) -> Result<(WorkerResponse, Vec<u8>, u64), PdfSysError> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.ensure_live().map_err(|e| PdfSysError::WorkerCrashed(format!("启动 PDF 隔离进程失败：{e}")))?;
        let epoch = state.generation;
        let result = {
            let live = state.live.as_mut().expect("worker live");
            write_frame(&mut live.stdin, req, blob).and_then(|()| read_frame::<WorkerResponse>(&mut live.stdout))
        };
        match result {
            Ok((resp, out_blob)) => Ok((resp, out_blob, epoch)),
            Err(io_err) => {
                let detail = state.handle_crash(op, &io_err);
                Err(PdfSysError::WorkerCrashed(detail))
            }
        }
    }

    /// 仅当子进程仍处于同一代次时尽力发送关闭句柄指令。
    pub(crate) fn close_best_effort(&self, expected_gen: u64, doc_id: u64) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.generation != expected_gen {
            return;
        }
        let Some(live) = state.live.as_mut() else { return };
        let req = WorkerRequest::Close { doc_id };
        if let Err(err) = write_frame(&mut live.stdin, &req, &[])
            .and_then(|()| read_frame::<WorkerResponse>(&mut live.stdout))
        {
            let _ = state.handle_crash("close", &err);
        }
    }

    /// 返回当前客户端代次，用于判断文档是否需重新同步。
    pub(crate) fn generation(&self) -> u64 {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).generation
    }
}

impl WorkerState {
    /// 若子进程未启动或已退出，拉起新的隔离进程。
    fn ensure_live(&mut self) -> Result<(), String> {
        if let Some(live) = self.live.as_mut()
            && matches!(live.child.try_wait(), Ok(None))
        {
            return Ok(());
        }
        if let Some(mut old) = self.live.take() {
            let _ = old.child.kill();
            let _ = old.child.wait();
        }
        let mut cmd = Command::new(&self.spec.exe);
        cmd.args(&self.spec.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        apply_no_window(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        let stdin = child.stdin.take().ok_or_else(|| "missing worker stdin".to_owned())?;
        let stdout = child.stdout.take().ok_or_else(|| "missing worker stdout".to_owned())?;
        self.generation += 1;
        self.live = Some(LiveChild {
            child,
            stdin: BufWriter::new(stdin),
            stdout: BufReader::new(stdout),
        });
        Ok(())
    }

    /// 回收异常退出的子进程并记录崩溃诊断日志。
    fn handle_crash(&mut self, op: &str, io_err: &std::io::Error) -> String {
        let status = self.live.take().map(reap_child_status).unwrap_or_else(|| "unknown".into());
        self.generation += 1;
        let detail = format!("op={op} status={status} io={io_err}");
        append_crash_log("pdf-worker-crash", &detail);
        format!("PDFium 渲染子进程异常退出（{status}），已自动隔离恢复")
    }
}

/// 回收子进程并格式化退出码（Windows 保留十六进制异常码如 `0xc0000005`）。
fn reap_child_status(mut live: LiveChild) -> String {
    drop(live.stdin);
    drop(live.stdout);
    let status = match live.child.try_wait() {
        Ok(Some(st)) => Ok(st),
        _ => {
            let _ = live.child.kill();
            live.child.wait()
        }
    };
    match status {
        Ok(st) => match st.code() {
            Some(code) => format!("exit=0x{:08x}", code as u32),
            None => format!("{st}"),
        },
        Err(e) => format!("wait_err={e}"),
    }
}

/// Windows 下隐藏子进程控制台窗口，避免桌面端闪烁黑框。
#[cfg(windows)]
fn apply_no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

/// 非 Windows 平台无需特殊进程创建标志。
#[cfg(not(windows))]
fn apply_no_window(_cmd: &mut Command) {}

/// 返回存放本地崩溃诊断日志的目录。
pub fn crash_log_path() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_RUNTIME_DIR"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("LitBoardRust")
        .join("last-crash.log")
}

/// 追加轻量崩溃或隔离事件到本机诊断日志（不记录凭据，超过上限自动轮转）。
pub fn append_crash_log(tag: &str, detail: &str) {
    let path = crash_log_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_CRASH_LOG_BYTES) {
        let _ = fs::remove_file(&path);
    }
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let clean = detail.replace(['\r', '\n'], " ");
        let _ = writeln!(file, "[{ts}] [{tag}] {clean}");
    }
}
