//! 用操作系统文件锁保证库互斥，独立的回环连接记录只用于转交启动参数。

use crate::deep_link::{DeepLinkTarget, parse_litboard_url};
use crate::services::PlatformError;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions, TryLockError};
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const LOCK_FILE_NAME: &str = "litboard-instance.lock";
const MAX_PACKET_BYTES: u64 = 64 * 1024;
const IO_TIMEOUT: Duration = Duration::from_millis(500);

/// 次实例转交给主实例的参数与深链载荷。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecondInstanceMessage {
    /// 次实例启动参数列表。
    pub args: Vec<String>,
    /// 从启动参数解析出的有效深链。
    pub deep_links: Vec<DeepLinkTarget>,
}

/// 单实例获取结果。
pub enum AcquireOutcome {
    /// 成功成为主实例，持有锁与监听守卫。
    Primary(SingleInstanceGuard),
    /// 已有主实例运行，本次参数已转交完毕。
    ForwardedToPrimary,
}

#[derive(Serialize, Deserialize)]
struct LockRecord {
    port: u16,
    token: String,
    pid: u32,
    #[serde(default)]
    system_locked: bool,
}

#[derive(Serialize, Deserialize)]
struct ForwardPacket {
    token: String,
    args: Vec<String>,
}

/// 主实例守卫在清理自身转交记录后才释放文件锁。
pub struct SingleInstanceGuard {
    stopped: Arc<AtomicBool>,
    listener: thread::Thread,
    _record: PublishedRecord,
    _owner: File,
}

impl Drop for SingleInstanceGuard {
    /// 唤醒并停止监听，不等待回环连接。
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        self.listener.unpark();
    }
}

struct PublishedRecord {
    #[cfg(windows)]
    _file: File,
    #[cfg(not(windows))]
    lock_path: PathBuf,
    #[cfg(not(windows))]
    token: String,
}

#[cfg(not(windows))]
impl Drop for PublishedRecord {
    /// 仅撤回仍属于本次实例的转交记录。
    fn drop(&mut self) {
        if read_record(&self.lock_path).is_some_and(|r| r.token == self.token) {
            let _ = fs::remove_file(&self.lock_path);
        }
    }
}

/// 生成每次启动唯一的鉴权口令。
fn make_token() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{}-{nanos}", std::process::id())
}

/// 读取已发布的转交地址。
fn read_record(path: &Path) -> Option<LockRecord> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// 连接已有实例，搬移预占只检查占用而不发消息。
fn contact(record: LockRecord, args: Option<&[String]>) -> std::io::Result<()> {
    let addr = SocketAddr::from(([127, 0, 0, 1], record.port));
    let mut stream = TcpStream::connect_timeout(&addr, IO_TIMEOUT)?;
    let Some(args) = args else { return Ok(()) };
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let packet = ForwardPacket { token: record.token, args: args.to_vec() };
    let bytes = serde_json::to_vec(&packet).map_err(std::io::Error::other)?;
    stream.write_all(&bytes)
}

/// 处理单条次实例连接（带超时、64 KiB 读取上限与口令鉴权）。
fn handle_connection(
    stream: TcpStream,
    token: &str,
    on_message: &Arc<dyn Fn(SecondInstanceMessage) + Send + Sync>,
) {
    if stream.set_nonblocking(false).and_then(|()| stream.set_read_timeout(Some(IO_TIMEOUT))).is_err() {
        return;
    }
    let mut buf = Vec::new();
    if stream.take(MAX_PACKET_BYTES).read_to_end(&mut buf).is_err() {
        return;
    }
    let Ok(packet) = serde_json::from_slice::<ForwardPacket>(&buf) else { return };
    if packet.token != token {
        return;
    }
    let deep_links = packet.args.iter().filter_map(|a| parse_litboard_url(a)).collect();
    on_message(SecondInstanceMessage { args: packet.args, deep_links });
}

/// 允许守卫退出时唤醒监听线程，无须等待新连接。
fn spawn_listener(
    listener: TcpListener,
    token: String,
    stopped: Arc<AtomicBool>,
    on_message: Arc<dyn Fn(SecondInstanceMessage) + Send + Sync>,
) -> std::io::Result<thread::Thread> {
    listener.set_nonblocking(true)?;
    let worker = thread::Builder::new().name("litboard-instance".into()).spawn(move || {
        while !stopped.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((stream, _)) => handle_connection(stream, &token, &on_message),
                Err(e) if e.kind() == ErrorKind::WouldBlock => thread::park_timeout(Duration::from_millis(25)),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    })?;
    Ok(worker.thread().clone())
}

/// Windows 只允许共享读，由系统随句柄关闭撤回记录。
fn write_lock_file(lock_path: PathBuf, port: u16, token: &str) -> std::io::Result<PublishedRecord> {
    let record = LockRecord { port, token: token.to_owned(), pid: std::process::id(), system_locked: true };
    let bytes = serde_json::to_vec(&record).map_err(std::io::Error::other)?;
    let mut options = OpenOptions::new();
    #[cfg(windows)]
    {
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
        options.share_mode(1).custom_flags(FILE_FLAG_DELETE_ON_CLOSE);
    }
    let mut file = options.write(true).create_new(true).open(&lock_path)?;
    file.write_all(&bytes)?;
    #[cfg(windows)]
    return Ok(PublishedRecord { _file: file });
    #[cfg(not(windows))]
    Ok(PublishedRecord { lock_path, token: record.token })
}

/// 获取实例锁或向原窗口转发启动参数。
pub fn acquire_or_forward(
    runtime_dir: &Path,
    args: &[String],
    on_message: impl Fn(SecondInstanceMessage) + Send + Sync + 'static,
) -> Result<AcquireOutcome, PlatformError> {
    acquire(runtime_dir, Some(args), Arc::new(on_message)).map_err(|e| PlatformError::Io(e.to_string()))
}

/// 搬库前预占目标，不向已有实例转交任何参数。
pub fn reserve_instance(
    runtime_dir: &Path, on_message: impl Fn(SecondInstanceMessage) + Send + Sync + 'static,
) -> Result<SingleInstanceGuard, PlatformError> {
    match acquire(runtime_dir, None, Arc::new(on_message)) {
        Ok(AcquireOutcome::Primary(guard)) => Ok(guard),
        Ok(AcquireOutcome::ForwardedToPrimary) => Err(PlatformError::Io("目标文献库已在其他窗口打开".into())),
        Err(e) => Err(PlatformError::Io(e.to_string())),
    }
}

/// 主锁文件始终保留，进程终止时由系统解除独占。
fn acquire(
    dir: &Path, args: Option<&[String]>, on_message: Arc<dyn Fn(SecondInstanceMessage) + Send + Sync>,
) -> std::io::Result<AcquireOutcome> {
    fs::create_dir_all(dir)?;
    let path = dir.join(LOCK_FILE_NAME);
    let mut options = OpenOptions::new();
    #[cfg(windows)]
    options.share_mode(3); // 允许读写，持有主锁期间禁止删除或替换。
    let owner = options.read(true).write(true).create(true).truncate(false).open(dir.join("litboard-instance.owner"))?;
    match owner.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return occupied(&path, args),
        Err(TryLockError::Error(e)) => return Err(e),
    }
    if let Some(record) = read_record(&path).filter(|r| !r.system_locked) {
        match contact(record, args) {
            Ok(()) => return Ok(AcquireOutcome::ForwardedToPrimary),
            Err(e) if e.kind() == ErrorKind::ConnectionRefused => {}
            Err(e) => return Err(e),
        }
    }
    if path.try_exists()? { fs::remove_file(&path)?; }
    start_primary(path, owner, on_message).map(AcquireOutcome::Primary)
}

/// 主锁在用时短等转交记录，失败也不能接管。
fn occupied(path: &Path, args: Option<&[String]>) -> std::io::Result<AcquireOutcome> {
    if let Some(args) = args {
        for _ in 0..10 {
            if let Some(record) = read_record(path) {
                contact(record, Some(args))?;
                return Ok(AcquireOutcome::ForwardedToPrimary);
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
    Err(std::io::Error::new(ErrorKind::WouldBlock, "目标文献库已在其他窗口打开或正在搬移"))
}

/// 绑定端口后发布地址，失败自动释放本次占用。
fn start_primary(
    lock_path: PathBuf, owner: File, on_message: Arc<dyn Fn(SecondInstanceMessage) + Send + Sync>,
) -> std::io::Result<SingleInstanceGuard> {
    let socket = TcpListener::bind("127.0.0.1:0")?;
    let port = socket.local_addr()?.port();
    let token = make_token();
    let stopped = Arc::new(AtomicBool::new(false));
    let record = write_lock_file(lock_path, port, &token)?;
    let listener = spawn_listener(socket, token, stopped.clone(), on_message)?;
    Ok(SingleInstanceGuard { stopped, listener, _record: record, _owner: owner })
}
