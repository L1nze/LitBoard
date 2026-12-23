//! 浏览器扩展真实 Loopback 服务管理器：127.0.0.1 启停、高熵令牌持久化与 UI 状态投影。

pub(crate) use crate::live_bridge_backend::apply_pdf_to_paper;
use crate::live_bridge_backend::{BridgeSnapshotCache, ChannelBridgeBackend};
use crate::runner::SharedWaker;
use litboard_bridge::{BridgeConfig, BridgeServer, DEFAULT_BRIDGE_PORT};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_ui::BridgeViewState;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, RwLock, mpsc};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// 浏览器扩展回环服务推送到主应用线程的事件。
#[derive(Debug, Clone)]
pub enum BridgeEvent {
    /// 扩展一键入库的新文献快照。
    SavePaper(Box<PaperSnapshot>),
    /// 重复收藏时为已有文献追加文件夹。
    AssignFolder(litboard_types::PaperId, String),
    /// 扩展上传并落盘的 PDF 附件挂接通知。
    AttachPdf {
        #[doc = "目标文献 ID。"] paper_id: String,
        #[doc = "原始文件名。"] file_name: String,
        #[doc = "本机已保存 PDF 路径。"] path: String,
    },
}

/// 持久化到 `bridge_config.json` 的扩展桥配置。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BridgePersistedConfig {
    enabled: bool,
    port: u16,
    token: String,
}

/// 浏览器扩展回环服务管理器（启停、令牌持久化、端口暴露与事件拉取）。
pub struct LiveBridgeManager {
    config_path: Option<PathBuf>,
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
    /// 初始化桥接管理器并从配置目录加载或生成随机高熵令牌。
    pub fn new(config_dir: Option<&Path>, library_dir: Option<&Path>, waker: SharedWaker) -> Self {
        let config_path = config_dir.map(|d| d.join("bridge_config.json"));
        let persisted = config_path.as_deref().and_then(load_persisted_config);
        let (enabled, port, token) = match persisted {
            Some(c) if !c.token.is_empty() => (c.enabled, c.port, c.token),
            _ => (false, DEFAULT_BRIDGE_PORT, generate_high_entropy_token()),
        };
        let pdf_dir = library_dir
            .map(|d| d.join("bridge_pdfs"))
            .unwrap_or_else(|| std::env::temp_dir().join("litboard-bridge-pdfs"));
        let (tx, rx) = mpsc::channel();
        let mut mgr = Self {
            config_path, pdf_dir, enabled, port, token, received_count: 0, last_error: None,
            cache: Arc::new(RwLock::new(BridgeSnapshotCache::default())),
            tx, rx, waker, server: None,
        };
        mgr.persist_config();
        if mgr.enabled {
            let _ = mgr.start_on_port(mgr.port);
        }
        mgr
    }

    /// 绑定并启动 `127.0.0.1:<port>` 浏览器扩展服务（`port == 0` 自动分配可用端口）。
    pub fn start_on_port(&mut self, port: u16) -> Result<u16, String> {
        self.stop();
        let backend = Arc::new(ChannelBridgeBackend {
            cache: Arc::clone(&self.cache), tx: self.tx.clone(),
            waker: Arc::clone(&self.waker), pdf_dir: self.pdf_dir.clone(), seq: AtomicU64::new(0),
        });
        match BridgeServer::start(BridgeConfig::new(port, self.token.clone()), backend) {
            Ok(srv) => {
                let actual = srv.local_addr().port();
                self.port = actual;
                self.enabled = true;
                self.last_error = None;
                self.server = Some(srv);
                self.persist_config();
                Ok(actual)
            }
            Err(e) => {
                let msg = format!("启动 127.0.0.1:{port} 失败：{e}");
                self.last_error = Some(msg.clone());
                self.enabled = false;
                self.persist_config();
                Err(msg)
            }
        }
    }

    /// 停止运行中的回环接收服务。
    pub fn stop(&mut self) {
        if let Some(srv) = self.server.take() {
            srv.stop();
        }
    }

    /// 切换启用开关：启用时启动监听，停用时关闭并持久化状态。
    pub fn set_enabled(&mut self, enabled: bool) -> Result<(), String> {
        if enabled {
            let target = if self.port == 0 { DEFAULT_BRIDGE_PORT } else { self.port };
            self.start_on_port(target).map(|_| ())
        } else {
            self.stop();
            self.enabled = false;
            self.last_error = None;
            self.persist_config();
            Ok(())
        }
    }

    /// 重新生成随机高熵令牌；若服务运行中则热重启以立即生效。
    pub fn regenerate_token(&mut self) -> Result<(), String> {
        self.token = generate_high_entropy_token();
        self.persist_config();
        if self.server.is_some() { self.start_on_port(self.port).map(|_| ()) } else { Ok(()) }
    }

    /// 返回当前完整访问令牌（供一键复制）。
    pub fn token(&self) -> &str { &self.token }

    /// 返回当前实际监听端口（未启动时返回配置端口）。
    pub fn port(&self) -> u16 { self.server.as_ref().map_or(self.port, |s| s.local_addr().port()) }

    /// 同步最新工作区快照到桥接只读缓存。
    pub fn sync_workspace(&self, ws: &WorkspaceSnapshot, current_folder: Option<&str>) {
        if let Ok(mut guard) = self.cache.write() {
            guard.papers = ws.papers.clone();
            guard.folders = ws.folders.clone();
            guard.current_folder_id = current_folder.unwrap_or("").to_owned();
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

    /// 将当前启停开关、端口与令牌持久化到配置文件。
    fn persist_config(&self) {
        let Some(path) = &self.config_path else { return };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let cfg = BridgePersistedConfig { enabled: self.enabled, port: self.port, token: self.token.clone() };
        if let Ok(bytes) = serde_json::to_vec_pretty(&cfg) {
            let _ = fs::write(path, bytes);
        }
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

/// 将完整令牌脱敏为 `前6位••••后4位`。
pub fn mask_token(token: &str) -> String {
    if token.len() <= 10 { return "••••".into(); }
    format!("{}••••{}", &token[..6], &token[token.len() - 4..])
}

/// 从磁盘读取持久化扩展桥配置。
fn load_persisted_config(path: &Path) -> Option<BridgePersistedConfig> {
    fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok())
}
