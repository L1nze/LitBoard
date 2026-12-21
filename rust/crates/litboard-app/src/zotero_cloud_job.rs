//! 非阻塞后台 Zotero WebDAV 云端 `.zip` PDF 附件迁移调度器与落盘索引回写。

use crate::actions_library::now_millis;
use crate::cred_vault::CRED_WEBDAV_PASS;
use crate::runner::SharedWaker;
use crate::settings_ops_extra::{enrich_zotero_attachment_keys, sanitize_pdf_filename, sha256_hex};
use crate::state::{AppState, DispatchEffects};
use crate::webdav_client::UreqHttpTransport;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use litboard_integrations::{ZoteroCloudMigrationReport, migrate_zotero_cloud_attachments};
use litboard_model::{PaperSnapshot, WorkspaceSnapshot, normalize_paper};
use litboard_reader_core::ReaderDocument;
use litboard_reader_pdf::PdfDocument;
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
}

/// 独立持有的 Zotero 云附件后台迁移运行时（避免与其他后台通道耦合）。
#[derive(Default)]
pub struct ZoteroCloudJobRuntime {
    rx: Option<Receiver<ZoteroCloudJobResult>>,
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
        self.in_flight = true;
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let result = execute_zotero_cloud_job(input);
            let _ = tx.send(result);
            if let Some(slot) = waker && let Ok(guard) = slot.lock() && let Some(w) = guard.as_ref() {
                w.wake();
            }
        });
    }

    /// 非阻塞检查后台迁移结果是否已回传。
    fn try_recv(&mut self) -> Option<ZoteroCloudJobResult> {
        let item = self.rx.as_ref()?.try_recv().ok()?;
        self.rx = None;
        self.in_flight = false;
        Some(item)
    }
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
        let webdav_url = pick_non_empty(&self.view.settings.webdav_url, &self.settings.webdav_url);
        let webdav_user = pick_non_empty(&self.view.settings.webdav_user, &self.settings.webdav_user);
        if webdav_url.is_empty() || webdav_user.is_empty() {
            self.view.settings.zotero_status = "请先在「云同步」配置 WebDAV 地址与凭据后再迁移云端 PDF".into();
            return;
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
        self.zotero_cloud.spawn(input);
        let msg = format!("正在后台迁移 Zotero 云端 PDF（目录：{}）…", if sub.is_empty() { "根目录" } else { &sub });
        self.view.settings.zotero_status = msg.clone();
        fx.toast = Some(msg);
    }

    /// 非阻塞轮询 Zotero 云端迁移完成事件，写回 SQLite、全文索引与状态文案。
    pub fn poll_zotero_cloud_job(&mut self) -> Option<String> {
        let done = self.zotero_cloud.try_recv()?;
        let msg = match done.outcome {
            Ok(report) => {
                self.commit_zotero_cloud_updates(done.updated_papers, done.fulltext_entries);
                format_migration_summary(&report)
            }
            Err(err) => format!("Zotero 云端迁移失败：{err}"),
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

    /// 将迁移恢复的文献路径与 PDF 全文页条目提交到本地库与全文检索。
    fn commit_zotero_cloud_updates(&mut self, papers: Vec<PaperSnapshot>, entries: Vec<FulltextEntry>) {
        if !papers.is_empty() {
            for paper in papers { self.upsert_paper_quiet(paper); }
            self.flush_and_rebuild();
        }
        if !entries.is_empty() { self.write_migrated_fulltext(&entries); }
    }

    /// 将迁移提取的全文页写入内存或磁盘可写 `FulltextStore`。
    fn write_migrated_fulltext(&mut self, entries: &[FulltextEntry]) {
        if self.fulltext.is_none() {
            self.fulltext = open_writable_fulltext(self.library_dir.as_deref()).map(|s| Arc::new(SharedFulltextStore::new(s)));
        }
        let mut need_reopen = false;
        if let Some(shared) = &self.fulltext {
            shared.with_store(|s| {
                for entry in entries {
                    if s.put(entry).is_err() { need_reopen = true; }
                }
            });
        }
        if need_reopen && let Some(store) = open_writable_fulltext(self.library_dir.as_deref()) {
            for entry in entries { let _ = store.put(entry); }
            self.fulltext = Some(Arc::new(SharedFulltextStore::new(store)));
        }
    }
}

/// 打开可写全文检索库（真实库优先读写打开 `litboard.sqlite`，否则内存建库）。
fn open_writable_fulltext(library_dir: Option<&Path>) -> Option<FulltextStore> {
    if let Some(dir) = library_dir {
        let sqlite = dir.join("litboard.sqlite");
        if sqlite.exists() && let Ok(conn) = Connection::open(&sqlite) {
            let _ = litboard_search::init_fulltext_schema(&conn);
            return Some(FulltextStore::from_connection(conn, false));
        }
    }
    FulltextStore::open_in_memory().ok()
}

/// 在后台线程中汇总 Zotero 附件键、下载解包 `.zip`、落盘计算 SHA-256 并提取全文。
fn execute_zotero_cloud_job(mut input: ZoteroCloudJobInput) -> ZoteroCloudJobResult {
    enrich_zotero_attachment_keys(&mut input.workspace, &input.zotero_dir);
    let stamp = now_millis();
    let staging_dir = input.config_dir.join("synced-attachments").join(format!(".zotero-stage-{stamp}"));
    let mut transport = UreqHttpTransport::new(None, input.url_rewrites);
    let report = match migrate_zotero_cloud_attachments(
        &mut transport, &input.cloud_folder_url, &input.headers, &mut input.workspace, &staging_dir,
    ) {
        Ok(r) => r,
        Err(e) => {
            let _ = fs::remove_dir_all(&staging_dir);
            return ZoteroCloudJobResult { updated_papers: Vec::new(), fulltext_entries: Vec::new(), outcome: Err(e.to_string()) };
        }
    };
    let (updated_papers, fulltext_entries) = finalize_migrated_pdfs(&mut input.workspace, &staging_dir, &input.config_dir, stamp);
    let _ = fs::remove_dir_all(&staging_dir);
    ZoteroCloudJobResult { updated_papers, fulltext_entries, outcome: Ok(report) }
}

/// 将暂存目录中新解出的 PDF 归档至受管目录，计算 SHA-256 并提取页文本。
fn finalize_migrated_pdfs(
    ws: &mut WorkspaceSnapshot, staging_dir: &Path, config_dir: &Path, now: i64,
) -> (Vec<PaperSnapshot>, Vec<FulltextEntry>) {
    let (mut updated, mut ft_entries) = (Vec::new(), Vec::new());
    for paper in &mut ws.papers {
        let src = PathBuf::from(&paper.pdf_path);
        if !src.starts_with(staging_dir) || !src.is_file() { continue; }
        let Ok(bytes) = fs::read(&src) else { continue };
        let file_name = sanitize_pdf_filename(&paper.pdf_file_name, paper.id.as_str());
        let dest_dir = config_dir.join("synced-attachments").join("items").join(paper.id.as_str());
        let dest_path = dest_dir.join(&file_name);
        if fs::create_dir_all(&dest_dir).is_err() || fs::write(&dest_path, &bytes).is_err() { continue; }
        let fp = sha256_hex(&bytes);
        let path_str = dest_path.to_string_lossy().into_owned();
        let att_id = bind_paper_pdf_fields(paper, &path_str, &file_name, &fp, now);
        let pages = extract_pdf_pages(&bytes, paper);
        ft_entries.push(FulltextEntry {
            paper_id: paper.id.as_str().to_owned(), attachment_id: att_id,
            fingerprint: fp, method: "extract".into(), pages, updated_at: now,
        });
        updated.push(paper.clone());
    }
    (updated, ft_entries)
}

/// 将落盘后的 PDF 路径、文件名与 SHA-256 指纹绑定到文献快照与主附件。
fn bind_paper_pdf_fields(paper: &mut PaperSnapshot, path: &str, name: &str, fp: &str, now: i64) -> String {
    (paper.pdf_path, paper.pdf_file_name, paper.pdf_fingerprint, paper.updated_at) = (path.to_owned(), name.to_owned(), fp.to_owned(), now);
    if let Some(primary) = paper.attachments.iter_mut().find(|a| a.kind == "pdf") {
        (primary.path, primary.file_name, primary.fingerprint) = (path.to_owned(), name.to_owned(), fp.to_owned());
    }
    normalize_paper(paper);
    paper.attachments.iter().find(|a| a.kind == "pdf")
        .map(|a| a.id.as_str().to_owned())
        .unwrap_or_else(|| format!("att_{}", paper.id.as_str()))
}

/// 从迁移落盘的 PDF 字节中抽取各页纯文本（失败时回退元数据摘要）。
fn extract_pdf_pages(bytes: &[u8], paper: &PaperSnapshot) -> Vec<String> {
    if let Ok(doc) = PdfDocument::open(bytes) {
        let pages: Vec<String> = (0..doc.page_count()).filter_map(|i| doc.page_plain_text(i).ok()).collect();
        if pages.iter().any(|p| !p.trim().is_empty()) { return pages; }
    }
    vec![format!("{} {} {}", paper.title, paper.abstract_text, paper.venue)]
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

/// 格式化 Zotero 云端迁移完成后的中文统计摘要。
fn format_migration_summary(report: &ZoteroCloudMigrationReport) -> String {
    let skipped = report.existing + report.missing;
    if report.failed > 0 {
        format!("Zotero 云端迁移完成：成功恢复 {} 份 PDF，跳过 {} 份，失败 {} 份", report.downloaded, skipped, report.failed)
    } else {
        format!("Zotero 云端迁移完成：成功恢复 {} 份 PDF，跳过 {} 份", report.downloaded, skipped)
    }
}
