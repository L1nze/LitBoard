//! 浏览器扩展真实 Loopback 服务管理器：127.0.0.1 启停、高熵令牌持久化与 UI 状态投影。

#[path = "live_bridge_config.rs"]
mod config;

pub(crate) use crate::live_bridge_backend::apply_pdf_to_paper;
use crate::live_bridge_backend::{BridgeSnapshotCache, ChannelBridgeBackend};
use crate::runner::SharedWaker;
use litboard_bridge::{BridgeConfig, BridgeServer, DEFAULT_BRIDGE_PORT};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_ui::BridgeViewState;
use sha2::{Digest, Sha256};
use std::collections::{HashSet, hash_map::RandomState};
use std::hash::{BuildHasher, Hasher};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock, mpsc};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// 浏览器扩展回环服务推送到主应用线程的事件。
#[derive(Debug, Clone)]
pub enum BridgeEvent {
    /// 扩展一键入库的新文献快照。
    SavePaper(Box<PaperSnapshot>),
    /// 为已提交的扩展收藏补题录、下载附带文档。
    Supplement {
        /// 目标文献。
        paper_id: String,
        /// 扩展提交的链接和检索字段。
        request: Box<litboard_bridge::BridgeSaveRequest>,
    },
    /// 重复收藏时为已有文献追加文件夹。
    AssignFolder(litboard_types::PaperId, String),
    /// 扩展上传并落盘的 PDF 附件挂接通知。
    AttachPdf {
        #[doc = "目标文献 ID。"] paper_id: String,
        #[doc = "原始文件名。"] file_name: String,
        #[doc = "文件内容指纹。"] fingerprint: String,
        #[doc = "本机已保存 PDF 路径。"] path: String,
    },
}

/// 浏览器扩展回环服务管理器（启停、令牌持久化、端口暴露与事件拉取）。
pub struct LiveBridgeManager {
    config_dir: Option<PathBuf>,
    pdf_dir: PathBuf,
    enabled: bool,
    port: u16,
    token: String,
    received_count: usize,
    last_error: Option<String>,
    cache: Arc<RwLock<BridgeSnapshotCache>>,
    tx: mpsc::Sender<BridgeEvent>,
    rx: mpsc::Receiver<BridgeEvent>,
    waker: SharedWaker,
    server: Option<BridgeServer>,
}

impl LiveBridgeManager {
    /// 加载配对和启用意愿，读取失败时停止接收。
    pub fn new(config_dir: Option<&Path>, library_dir: Option<&Path>, waker: SharedWaker) -> Self {
        let (enabled, port, token, last_error) = match config::load(config_dir, library_dir) {
            Ok((enabled, port, token)) => (enabled, port, token, None),
            Err(error) => (false, DEFAULT_BRIDGE_PORT, String::new(), Some(error)),
        };
        let pdf_dir = library_dir
            .map(|d| d.join("bridge_pdfs"))
            .unwrap_or_else(|| std::env::temp_dir().join("litboard-bridge-pdfs"));
        let (tx, rx) = mpsc::channel();
        let mut mgr = Self {
            config_dir: config_dir.map(Path::to_path_buf), pdf_dir,
            enabled, port, token, received_count: 0, last_error,
            cache: Arc::new(RwLock::new(BridgeSnapshotCache::default())),
            tx, rx, waker, server: None,
        };
        if mgr.enabled { let _ = mgr.start_on_port(mgr.port); }
        mgr
    }

    /// 保留启用意愿并在端口冲突时顺延尝试。
    pub fn start_on_port(&mut self, port: u16) -> Result<u16, String> {
        if self.token.is_empty() { return Err("扩展配对令牌不可用，请重置令牌".into()); }
        self.stop();
        self.enabled = true;
        self.port = port;
        self.last_error = None;
        let result = self.persist_config().and_then(|()| self.start_listener(port));
        self.last_error = result.as_ref().err().cloned();
        result
    }

    /// 绑定回环服务并持久化实际端口。
    fn start_listener(&mut self, port: u16) -> Result<u16, String> {
        let backend: Arc<dyn litboard_bridge::BridgeBackend> = Arc::new(ChannelBridgeBackend {
            cache: Arc::clone(&self.cache), tx: self.tx.clone(),
            waker: Arc::clone(&self.waker), pdf_dir: self.pdf_dir.clone(), seq: Default::default(),
        });
        let candidates = port..=if port == 0 { 0 } else { port.saturating_add(7) };
        for candidate in candidates {
            match BridgeServer::start(BridgeConfig::new(candidate, self.token.clone()), backend.clone()) {
                Ok(server) => {
                    self.port = server.local_addr().port();
                    self.persist_config()?;
                    self.server = Some(server);
                    return Ok(self.port);
                }
                Err(error) if error.kind() == ErrorKind::AddrInUse => continue,
                Err(error) => return Err(format!("启动 127.0.0.1:{candidate} 失败：{error}")),
            }
        }
        Err(format!("127.0.0.1:{port} 起的候选桥接端口均被占用"))
    }

    /// 停止运行中的回环接收服务。
    pub fn stop(&mut self) {
        if let Some(srv) = self.server.take() {
            srv.stop();
        }
    }

    /// 切换启用意愿并持久化。
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), String> {
        if enabled {
            let target = if self.port == 0 { DEFAULT_BRIDGE_PORT } else { self.port };
            self.start_on_port(target).map(|_| ())
        } else {
            self.stop();
            self.enabled = false;
            let result = self.persist_config();
            self.last_error = result.as_ref().err().cloned();
            result
        }
    }

    /// 保持配对状态并切换附件目录。
    pub(crate) fn rebind(&mut self, config: &Path, library: &Path) -> Result<(), String> {
        let running = self.server.is_some();
        self.stop();
        self.config_dir = Some(config.to_path_buf());
        self.pdf_dir = library.join("bridge_pdfs");
        let result = if running { self.start_on_port(self.port).map(|_| ()) } else { self.persist_config() };
        self.last_error = result.as_ref().err().cloned();
        result
    }

    /// 保存新令牌后重启运行中的桥接服务。
    pub fn regenerate_token(&mut self) -> Result<(), String> {
        let token = generate_high_entropy_token();
        if let Some(dir) = &self.config_dir { config::save(dir, self.enabled, self.port, &token)?; }
        self.token = token;
        self.last_error = None;
        if self.server.is_some() { self.start_on_port(self.port).map(|_| ()) } else { Ok(()) }
    }

    /// 返回当前完整访问令牌（供一键复制）。
    pub fn token(&self) -> &str { &self.token }

    /// 返回当前实际监听端口（未启动时返回配置端口）。
    pub fn port(&self) -> u16 { self.server.as_ref().map_or(self.port, |s| s.local_addr().port()) }

    /// 刷新缓存并保留尚未提交的收藏。
    pub fn sync_workspace(&self, ws: &WorkspaceSnapshot, current_folder: Option<&str>) {
        if let Ok(mut guard) = self.cache.write() {
            let BridgeSnapshotCache { papers, pending, folders, current_folder_id } = &mut *guard;
            if pending.is_empty() {
                papers.clone_from(&ws.papers);
            } else {
                let saved: HashSet<_> = ws.papers.iter().map(|paper| &paper.id).collect();
                pending.retain(|id| !saved.contains(id));
                papers.retain(|paper| pending.contains(&paper.id));
                papers.extend_from_slice(&ws.papers);
            }
            folders.clone_from(&ws.folders);
            *current_folder_id = current_folder.unwrap_or("").to_owned();
        }
    }

    /// 非阻塞拉取全部待处理扩展推送事件。
    pub fn drain_events(&mut self) -> Vec<BridgeEvent> {
        let mut out = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            if matches!(ev, BridgeEvent::SavePaper(_)) {
                self.received_count += 1;
            }
            out.push(ev);
        }
        out
    }

    /// 生成供 UI 渲染的脱敏视图状态投影。
    pub fn to_view_state(&self) -> BridgeViewState {
        let running = self.server.is_some();
        let port = self.port();
        let endpoint = format!("http://127.0.0.1:{port}");
        let status_text = if let Some(err) = &self.last_error {
            err.clone()
        } else if running {
            format!("正在监听 {endpoint}，等待 Chrome/Edge 扩展一键推送文献。")
        } else {
            "已停止（勾选上方开关即可启动 127.0.0.1 接收服务）".into()
        };
        BridgeViewState {
            enabled: self.enabled, running, port, endpoint,
            masked_token: mask_token(&self.token),
            received_count: self.received_count, status_text,
        }
    }

    /// 保存桥接配置和受保护的配对令牌。
    fn persist_config(&self) -> Result<(), String> {
        self.config_dir.as_deref().map_or(Ok(()), |dir| config::save(dir, self.enabled, self.port, &self.token))
    }
}

/// 生成 48 字符高熵随机十六进制令牌（混合多轮 `RandomState`、纳秒时钟与进程熵）。
pub fn generate_high_entropy_token() -> String {
    let mut hasher = Sha256::new();
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    hasher.update(nanos.to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    let inst = Instant::now();
    for i in 0u64..8 {
        let mut rh = RandomState::new().build_hasher();
        rh.write_u64(i);
        rh.write_u128(inst.elapsed().as_nanos());
        hasher.update(rh.finish().to_le_bytes());
    }
    hasher.finalize().iter().take(24).map(|b| format!("{b:02x}")).collect()
}

/// 扩展令牌沿用统一的凭据预览。
pub fn mask_token(token: &str) -> String {
    crate::settings_dispatch::secrets::mask(token)
}
