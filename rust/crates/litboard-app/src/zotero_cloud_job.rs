//! 非阻塞后台 Zotero WebDAV 云端 `.zip` PDF 附件迁移调度器与落盘索引回写。

use crate::actions_library::now_millis;
use crate::cred_vault::CRED_WEBDAV_PASS;
use crate::runner::SharedWaker;
use crate::settings_sync_dispatch::Revision;
#[path = "zotero_cloud_commit.rs"]
mod zotero_cloud_commit;
#[path = "zotero_cloud_files.rs"]
mod zotero_cloud_files;
use zotero_cloud_files::finalize_migrated_pdfs;
#[path = "zotero_report.rs"]
pub(crate) mod zotero_report;
use crate::settings_ops_extra::{enrich_zotero_attachment_keys, sanitize_pdf_filename, sha256_hex};
use crate::state::{AppState, DispatchEffects};
use crate::webdav_client::UreqHttpTransport;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use litboard_integrations::ZoteroCloudMigrationReport;
use litboard_integrations::zotero_cloud::migrate_with_progress;
use litboard_model::{PaperSnapshot, WorkspaceSnapshot, normalize_paper};
use litboard_reader_pdf::PdfTextSource;
use litboard_search::{FulltextEntry, FulltextStore, SharedFulltextStore};
use rusqlite::Connection;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

/// 后台 Zotero 云迁移线程执行输入快照。
struct ZoteroCloudJobInput {
    cloud_folder_url: String,
    headers: BTreeMap<String, String>,
    url_rewrites: Vec<(String, String)>,
    config_dir: PathBuf,
    zotero_dir: PathBuf,
    workspace: WorkspaceSnapshot,
}

/// 后台 Zotero 云迁移线程回传主线程的结果载荷。
pub struct ZoteroCloudJobResult {
    updated_papers: Vec<PaperSnapshot>,
    fulltext_entries: Vec<FulltextEntry>,
    outcome: Result<ZoteroCloudMigrationReport, String>,
    files: CloudFiles,
}

/// 迁移未提交时回滚新增文件。
#[derive(Default)]
struct CloudFiles(Vec<PathBuf>);

impl Drop for CloudFiles {
    /// 删除未提交的独占文件。
    fn drop(&mut self) { for path in &self.0 { let _ = fs::remove_file(path); } }
}

/// 独立持有的 Zotero 云附件后台迁移运行时（避免与其他后台通道耦合）。
#[derive(Default)]
pub struct ZoteroCloudJobRuntime {
    rx: Option<Receiver<ZoteroCloudJobResult>>,
    progress: Option<Receiver<(usize, usize)>>,
    revision: Option<Revision>,
    pub(crate) pending_report_export: Option<litboard_ui::settings_state::ZoteroReportView>,
    /// 是否有迁移任务仍在后台执行。
    pub in_flight: bool,
    /// 可选 CPUI 唤醒槽。
    pub waker: Option<SharedWaker>,
}

impl ZoteroCloudJobRuntime {
    /// 启动后台线程执行云迁移，结束后通过 `mpsc` 与 `SharedWaker` 通知主线程。
    fn spawn(&mut self, input: ZoteroCloudJobInput) {
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        let (progress_tx, progress_rx) = mpsc::channel();
        self.progress = Some(progress_rx);
        self.in_flight = true;
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let result = execute_zotero_cloud_job(input, |done, total| {
                let _ = progress_tx.send((done, total));
                wake_cloud(&waker);
            });
            let _ = tx.send(result);
            wake_cloud(&waker);
        });
    }

    /// 非阻塞检查后台迁移结果是否已回传。
    fn try_recv(&mut self) -> Option<ZoteroCloudJobResult> {
        let item = match self.rx.as_ref()?.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => ZoteroCloudJobResult { updated_papers: Vec::new(), fulltext_entries: Vec::new(), outcome: Err("后台迁移任务异常结束".into()), files: CloudFiles::default() },
        };
        self.rx = None;
        self.progress = None;
        self.in_flight = false;
        Some(item)
    }
}

/// 唤醒主线程处理迁移进度与结果。
fn wake_cloud(waker: &Option<SharedWaker>) {
    if let Some(slot) = waker && let Ok(guard) = slot.lock() && let Some(w) = guard.as_ref() { w.wake(); }
}

impl AppState {
    /// 绑定 Zotero 云迁移后台任务使用的 CPUI 唤醒槽。
    pub fn set_zotero_cloud_waker(&mut self, slot: SharedWaker) {
        self.zotero_cloud.waker = Some(slot);
    }

    /// 校验 WebDAV 配置并启动非阻塞 Zotero 云端 `.zip` PDF 迁移后台任务。
    pub(crate) fn start_zotero_cloud_migration(&mut self, fx: &mut DispatchEffects) {
        if self.zotero_cloud.in_flight {
            let msg = "Zotero 云端迁移正在后台执行中…".to_owned();
            self.view.settings.zotero_status = msg.clone();
            fx.toast = Some(msg);
            return;
        }
        self.clear_zotero_report();
        self.view.settings.zotero_preview = None;
        let (input, revision) = match self.zotero_cloud_input() {
            Ok(input) => input,
            Err(err) => {
                self.fail_zotero_report("cloud-migration", "迁移前校验失败，请核对设置和本机库状态");
                self.view.settings.zotero_status = err;
                return;
            }
        };
        let sub = self.view.settings.zotero_webdav_folder.clone();
        self.zotero_cloud.revision = Some(revision);
        self.zotero_cloud.spawn(input);
        let msg = format!("正在后台迁移 Zotero 云端 PDF（目录：{}）…", if sub.is_empty() { "根目录" } else { &sub });
        self.view.settings.zotero_status = msg.clone();
        fx.toast = Some(msg);
    }

    /// 在后台下载开始前记录库版本和输入快照。
    fn zotero_cloud_input(&mut self) -> Result<(ZoteroCloudJobInput, Revision), String> {
        if self.library.as_ref().is_some_and(|svc| svc.has_unsaved_changes()) {
            return Err("文献库有未保存的更改，请先保存".into());
        }
        self.pause_auto_index(true);
        let revision = self.workspace_revision()?;
        let webdav_url = pick_non_empty(&self.view.settings.webdav_url, &self.settings.webdav_url);
        let webdav_user = pick_non_empty(&self.view.settings.webdav_user, &self.settings.webdav_user);
        if webdav_url.is_empty() || webdav_user.is_empty() {
            return Err("请先在「云同步」配置 WebDAV 地址与凭据后再迁移云端 PDF".into());
        }
        let pass = resolve_webdav_password(self);
        let sub = pick_non_empty(&self.view.settings.zotero_webdav_folder, &self.settings.zotero_webdav_folder);
        let zotero_dir = PathBuf::from(pick_non_empty(&self.view.settings.zotero_dir, &self.settings.zotero_dir));
        let input = ZoteroCloudJobInput {
            cloud_folder_url: join_webdav_url(&webdav_url, &sub),
            headers: build_basic_auth_headers(&webdav_user, &pass),
            url_rewrites: self.settings_rt.endpoints.url_rewrites.clone(),
            config_dir: self.settings_rt.config_dir.clone(),
            zotero_dir,
            workspace: self.workspace_ref().clone(),
        };
        Ok((input, revision))
    }

    /// 非阻塞轮询 Zotero 云端迁移完成事件，写回 SQLite、全文索引与状态文案。
    pub fn poll_zotero_cloud_job(&mut self) -> Option<String> {
        if let Some((done, total)) = self.zotero_cloud.progress.as_ref().and_then(|rx| rx.try_iter().last()) {
            self.view.settings.zotero_status = format!("正在迁移 Zotero 云端 PDF（{done}/{total}）…");
        }
        let mut done = self.zotero_cloud.try_recv()?;
        let revision = self.zotero_cloud.revision.take();
        let msg = match done.outcome {
            Ok(report) => {
                let commit = self.commit_zotero_cloud_updates(revision, done.updated_papers, done.fulltext_entries);
                if commit.is_ok() { done.files.0.clear(); }
                let (view, message) = zotero_report::cloud_report(report, commit);
                self.publish_zotero_report(view);
                message
            }
            Err(err) => {
                self.fail_zotero_report("cloud-migration", "迁移任务未完成，请核对错误状态");
                format!("Zotero 云端迁移失败：{err}")
            }
        };
        self.view.settings.zotero_status = msg.clone();
        self.view.settings.pdf_index_stats = self.fulltext.as_ref().map_or_else(
            || crate::settings_ops::fulltext_stats_op(None, self.workspace_ref()),
            |s| s.with_store(|f| crate::settings_ops::fulltext_stats_op(Some(f), self.workspace_ref())),
        );
        Some(msg)
    }

    /// 阻塞等待 Zotero 云端迁移后台线程结束（仅供集成测试使用）。
    pub fn wait_for_zotero_cloud_job(&mut self, timeout: Duration) -> Option<String> {
        let deadline = Instant::now() + timeout;
        while self.zotero_cloud.in_flight && Instant::now() < deadline {
            if let Some(msg) = self.poll_zotero_cloud_job() { return Some(msg); }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.poll_zotero_cloud_job()
    }

}

/// 在后台线程中汇总 Zotero 附件键、下载解包 `.zip`、落盘计算 SHA-256 并提取全文。
fn execute_zotero_cloud_job(mut input: ZoteroCloudJobInput, progress: impl FnMut(usize, usize)) -> ZoteroCloudJobResult {
    let original = input.workspace.clone();
    enrich_zotero_attachment_keys(&mut input.workspace, &input.zotero_dir);
    let stamp = now_millis();
    let staging_dir = input.config_dir.join("synced-attachments").join(format!(".zotero-stage-{}-{stamp}", std::process::id()));
    if let Err(err) = fs::create_dir_all(staging_dir.parent().expect("managed stage parent")).and_then(|()| fs::create_dir(&staging_dir)) {
        return ZoteroCloudJobResult { updated_papers: Vec::new(), fulltext_entries: Vec::new(), outcome: Err(err.to_string()), files: CloudFiles::default() };
    }
    let mut transport = UreqHttpTransport::new(None, input.url_rewrites);
    let mut report = match migrate_with_progress(
        &mut transport, &input.cloud_folder_url, &input.headers, &mut input.workspace, &staging_dir, progress,
    ) {
        Ok(r) => r,
        Err(e) => {
            let _ = fs::remove_dir_all(&staging_dir);
            return ZoteroCloudJobResult { updated_papers: Vec::new(), fulltext_entries: Vec::new(), outcome: Err(e.to_string()), files: CloudFiles::default() };
        }
    };
    let (updated_papers, fulltext_entries, files) = finalize_migrated_pdfs(&mut input.workspace, &original, &staging_dir, &input.config_dir, stamp, &mut report);
    let _ = fs::remove_dir_all(&staging_dir);
    ZoteroCloudJobResult { updated_papers, fulltext_entries, outcome: Ok(report), files: CloudFiles(files) }
}

/// 优先读取视图非空字段，否则回退已持久化设置字段。
fn pick_non_empty(view_val: &str, saved_val: &str) -> String {
    let v = view_val.trim();
    if !v.is_empty() { v.to_owned() } else { saved_val.trim().to_owned() }
}

/// 解析 WebDAV 密码（优先取视图草稿，其次读受保护凭据库）。
fn resolve_webdav_password(state: &AppState) -> String {
    let draft = state.view.settings.webdav_password_draft.trim();
    if !draft.is_empty() { return draft.to_owned(); }
    state.credentials.get(CRED_WEBDAV_PASS).ok().flatten().unwrap_or_default()
}

/// 拼接 WebDAV 基础地址与 Zotero 子目录路径。
fn join_webdav_url(base: &str, sub: &str) -> String {
    let (b, s) = (base.trim_end_matches('/'), sub.trim().trim_matches('/'));
    if s.is_empty() { b.to_owned() } else { format!("{b}/{s}") }
}

/// 构造 WebDAV Basic Auth 请求头集合。
fn build_basic_auth_headers(user: &str, pass: &str) -> BTreeMap<String, String> {
    let mut headers = BTreeMap::new();
    headers.insert("Authorization".into(), format!("Basic {}", B64.encode(format!("{user}:{pass}"))));
    headers
}
