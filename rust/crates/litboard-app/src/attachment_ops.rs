//! 单条文献多附件全生命周期管理：精确打开、外部程序/定位文件夹、受管收纳与单篇全文索引。

#![forbid(unsafe_code)]

#[path = "pdf_attachment_import.rs"]
mod attachment_import;
#[path = "snapshot_preview.rs"]
pub(crate) mod snapshot_preview;

use crate::actions_library::now_millis;
use crate::actions_tools::reader_tab_key;
use crate::state::{AppState, DispatchEffects};
use litboard_model::{AttachmentSnapshot, normalize_paper};
use litboard_types::PaperId;
use litboard_ui::UiAction;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// 外部程序打开与系统文件管理器定位抽象（单测可注入记录桩避免弹出系统窗口）。
pub trait OsAttachmentLauncher: Send + Sync {
    /// 用系统默认程序打开指定路径。
    fn open_path(&self, path: &Path) -> Result<(), String>;
    /// 在系统文件管理器中定位并选中指定路径。
    fn reveal_in_folder(&self, path: &Path) -> Result<(), String>;
}

/// 生产环境操作系统原生附件启动器。
pub struct NativeOsLauncher;

impl OsAttachmentLauncher for NativeOsLauncher {
    fn open_path(&self, path: &Path) -> Result<(), String> { open_path_with_os(path) }
    fn reveal_in_folder(&self, path: &Path) -> Result<(), String> { reveal_in_folder(path) }
}

/// 去除系统启动器不识别的扩展路径前缀。
#[cfg(windows)]
fn clean_win_path(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let s = resolved.to_string_lossy();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_owned()
}

/// 用默认查看器打开精确的本机文件。
pub fn open_path_with_os(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let clean = clean_win_path(path);
        Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", "Start-Process -FilePath $env:LITBOARD_OPEN_ATTACHMENT_FILE"])
            .env("LITBOARD_OPEN_ATTACHMENT_FILE", clean)
            .creation_flags(0x0800_0000).spawn().map(|_| ()).map_err(|e| format!("无法用外部程序打开：{e}"))
    }
    #[cfg(target_os = "macos")]
    { Command::new("open").arg(path).spawn().map(|_| ()).map_err(|e| format!("无法打开：{e}")) }
    #[cfg(all(unix, not(target_os = "macos")))]
    { Command::new("xdg-open").arg(path).spawn().map(|_| ()).map_err(|e| format!("无法打开：{e}")) }
}

/// 在系统文件管理器中定位并选中目标文件（Windows 使用 `explorer.exe /select` + 无黑框）。
pub fn reveal_in_folder(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let clean = clean_win_path(path).replace('"', "");
        Command::new("explorer.exe").raw_arg(format!(r#"/select,"{clean}""#))
            .creation_flags(0x0800_0000).spawn().map(|_| ()).map_err(|e| format!("无法定位文件夹：{e}"))
    }
    #[cfg(target_os = "macos")]
    { Command::new("open").args(["-R"]).arg(path).spawn().map(|_| ()).map_err(|e| format!("无法定位：{e}")) }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
        Command::new("xdg-open").arg(dir).spawn().map(|_| ()).map_err(|e| format!("无法定位：{e}"))
    }
}

/// 解析网页快照目录入口（优先 `index.html`/`index.htm`，否则首个 `.html`/`.htm`）。
pub fn resolve_snapshot_entry(dir: &Path) -> Result<PathBuf, String> {
    if !dir.is_dir() {
        return Ok(dir.to_path_buf());
    }
    let mut names: Vec<String> = fs::read_dir(dir)
        .map_err(|e| format!("读取快照目录失败：{e}"))?
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    let entry = names.iter().find(|n| n.eq_ignore_ascii_case("index.html") || n.eq_ignore_ascii_case("index.htm"))
        .or_else(|| names.iter().find(|n| {
            let l = n.to_ascii_lowercase();
            l.ends_with(".html") || l.ends_with(".htm")
        }));
    entry.map(|n| dir.join(n)).ok_or_else(|| format!("快照目录中没有可读的 HTML 入口文件：{}", dir.display()))
}

impl AppState {
    /// 注入自定义系统启动器（供自动化测试拦截外部程序与资源管理器调用）。
    pub fn set_os_launcher(&mut self, launcher: std::sync::Arc<dyn OsAttachmentLauncher>) {
        self.os_launcher = launcher;
    }

    /// 分发多附件查看、管理与单篇全文索引动作。
    pub(crate) fn dispatch_attachment_action(&mut self, action: UiAction, fx: &mut DispatchEffects) {
        match action {
            UiAction::OpenAttachment { paper_id, attachment_id } => self.handle_open_attachment(&paper_id, &attachment_id, fx),
            UiAction::OpenAttachmentExternal { paper_id, attachment_id } => self.handle_open_external(&paper_id, attachment_id.as_deref(), fx),
            UiAction::RevealAttachmentInFolder { paper_id, attachment_id } => self.handle_reveal_in_folder(&paper_id, attachment_id.as_deref(), fx),
            UiAction::RequestAttachFilesToPaper(pid) => { fx.attach_files_for_paper = Some(pid); }
            UiAction::AttachFilesToPaper { paper_id, paths } => self.handle_attach_files(&paper_id, &paths, fx),
            UiAction::SetPrimaryAttachment { paper_id, attachment_id } => self.handle_set_primary_attachment(&paper_id, &attachment_id, fx),
            UiAction::RemoveAttachment { paper_id, attachment_id } => self.handle_remove_attachment(&paper_id, &attachment_id, fx),
            UiAction::BuildPaperFulltext(pid) => self.handle_build_paper_fulltext(&pid, fx),
            _ => {}
        }
    }

    /// 按精确附件 ID 打开内置阅读标签、网页快照或系统外部默认程序。
    pub(crate) fn handle_open_attachment(&mut self, pid: &PaperId, att_id: &str, fx: &mut DispatchEffects) {
        let Some(paper) = self.workspace_ref().papers.iter().find(|p| &p.id == pid && p.deleted_at.is_none()).cloned() else { return };
        let Some(att) = paper.attachments.iter().find(|a| a.id.as_str() == att_id).cloned() else {
            fx.toast = Some("未找到指定附件".into());
            return;
        };
        let (path, tab_id, title) = (Path::new(&att.path), reader_tab_key(pid, att_id), attachment_display_title(&att, &paper.title));
        if att.kind == "snapshot" || snapshot_preview::is_web_page(path) {
            fx.toast = Some(self.preview_snapshot(path, &title).unwrap_or_else(|err| err));
            return;
        }
        if self.is_reader_sample_attachment(&paper, &att) {
            self.activate_or_open_synthetic_tab(&paper, &tab_id, &title, fx);
            return;
        }
        if att.path.trim().is_empty() || !path.exists() {
            fx.toast = Some(missing_attachment_toast(&att));
            return;
        }
        if path.is_dir() {
            fx.toast = Some(self.preview_snapshot(path, &title).unwrap_or_else(|err| err));
            return;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        if matches!(ext.as_str(), "pdf" | "epub") {
            self.open_real_reader_attachment(&paper, path, &tab_id, &title, fx);
        } else {
            self.launch_external_path(path, &title, fx);
        }
    }

    /// 用系统默认程序打开指定或主附件（快照目录自动解析 HTML 入口）。
    fn handle_open_external(&mut self, pid: &PaperId, att_id: Option<&str>, fx: &mut DispatchEffects) {
        let Some(att) = self.resolve_target_attachment(pid, att_id) else {
            fx.toast = Some("该文献暂无可打开的本地附件".into());
            return;
        };
        let path = Path::new(&att.path);
        if att.path.trim().is_empty() || !path.exists() {
            fx.toast = Some(missing_attachment_toast(&att));
            return;
        }
        let title = attachment_display_title(&att, "附件");
        if path.is_dir() { self.open_snapshot_dir(path, &title, fx); } else { self.launch_external_path(path, &title, fx); }
    }

    /// 在系统文件管理器中定位指定或主附件所在文件夹。
    fn handle_reveal_in_folder(&mut self, pid: &PaperId, att_id: Option<&str>, fx: &mut DispatchEffects) {
        let Some(att) = self.resolve_target_attachment(pid, att_id) else {
            fx.toast = Some("该文献暂无可定位的本地附件".into());
            return;
        };
        let path = Path::new(&att.path);
        if att.path.trim().is_empty() || !path.exists() {
            fx.toast = Some(missing_attachment_toast(&att));
            return;
        }
        match self.os_launcher.reveal_in_folder(path) {
            Ok(()) => fx.toast = Some(format!("已定位文件：{}", attachment_display_title(&att, "附件"))),
            Err(err) => fx.toast = Some(err),
        }
    }

    /// 将指定 PDF 附件前置为文献主 PDF 并持久化。
    pub(crate) fn handle_set_primary_attachment(&mut self, pid: &PaperId, att_id: &str, fx: &mut DispatchEffects) {
        let Some(mut paper) = self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned() else { return };
        let Some(pos) = paper.attachments.iter().position(|a| a.id.as_str() == att_id) else { return };
        let chosen = paper.attachments.remove(pos);
        paper.attachments.insert(0, chosen);
        paper.updated_at = now_millis();
        normalize_paper(&mut paper);
        if self.persist_paper_action(paper, fx) {
            fx.toast = Some("已设为主 PDF".into());
        }
    }

    /// 从文献解除附件关联（不删除磁盘文件，支持撤销并失效其全文索引）。
    pub(crate) fn handle_remove_attachment(&mut self, pid: &PaperId, att_id: &str, fx: &mut DispatchEffects) {
        let Some(mut paper) = self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned() else { return };
        let Some(pos) = paper.attachments.iter().position(|a| a.id.as_str() == att_id) else { return };
        let removed = paper.attachments.remove(pos);
        if !paper.attachments.iter().any(|a| a.kind == "pdf") {
            paper.pdf_path.clear(); paper.pdf_file_name.clear(); paper.pdf_fingerprint.clear();
            paper.pdf_cloud_name.clear(); paper.pdf_sync_signature.clear();
        }
        paper.updated_at = now_millis();
        normalize_paper(&mut paper);
        if !self.persist_paper_action(paper, fx) { return; }
        self.close_reader_tab(&reader_tab_key(pid, att_id));
        self.ensure_fulltext_loaded();
        if let Some(ft) = &self.fulltext
            && let Err(err) = ft.with_store(|s| s.invalidate(pid.as_str(), Some(att_id))) {
            fx.toast = Some(format!("已移除附件：{}（全文索引清理失败：{err}）", attachment_display_title(&removed, "附件")));
            return;
        }
        self.rebuild_projection();
        fx.toast = Some(format!("已移除附件：{}", attachment_display_title(&removed, "附件")));
    }

    /// 为单篇或已勾选多篇文献的本地 PDF/EPUB 在后台构建全文索引。
    pub(crate) fn handle_build_paper_fulltext(&mut self, pid: &PaperId, fx: &mut DispatchEffects) {
        let bulk = self.view.gov.checked_ids.len() > 1 && self.view.gov.checked_ids.contains(pid);
        let ids: Vec<PaperId> = if bulk {
            self.view.gov.checked_ids.iter().cloned().collect()
        } else {
            vec![pid.clone()]
        };
        self.start_fulltext_build_job(Some(ids), !bulk, false, fx);
    }

    /// 解析并调用外部浏览器打开网页快照目录。
    fn open_snapshot_dir(&self, dir: &Path, title: &str, fx: &mut DispatchEffects) {
        let entry = litboard_agent::file_tools::session_links::checked_link_directory(dir)
            .map_err(|err| err.to_string()).and_then(|path| resolve_snapshot_entry(&path))
            .and_then(|path| litboard_agent::file_tools::session_links::checked_link_file(&path).map_err(|err| err.to_string()));
        match entry {
            Ok(path) => self.launch_external_path(&path, title, fx),
            Err(err) => fx.toast = Some(err),
        }
    }

    /// 调用可注入系统启动器打开非 PDF/EPUB 附件或快照入口。
    fn launch_external_path(&self, path: &Path, title: &str, fx: &mut DispatchEffects) {
        match self.os_launcher.open_path(path) {
            Ok(()) => fx.toast = Some(format!("已用外部程序打开：{title}")),
            Err(err) => fx.toast = Some(err),
        }
    }

    /// 按精确附件 ID 或主附件规则解析目标附件快照。
    fn resolve_target_attachment(&self, pid: &PaperId, att_id: Option<&str>) -> Option<AttachmentSnapshot> {
        let paper = self.workspace_ref().papers.iter().find(|p| &p.id == pid)?;
        if let Some(id) = att_id {
            return paper.attachments.iter().find(|a| a.id.as_str() == id).cloned();
        }
        paper.attachments.iter().find(|a| a.kind == "pdf")
            .or_else(|| paper.attachments.iter().find(|a| a.kind == "epub"))
            .or_else(|| paper.attachments.first()).cloned()
    }
}

/// 生成附件缺失或未下载的明确可操作提示文案。
fn missing_attachment_toast(att: &AttachmentSnapshot) -> String {
    if !att.cloud_name.trim().is_empty() {
        format!("该附件尚未下载到本机（云端对象：{}），请执行云同步拉取附件", att.cloud_name.trim())
    } else {
        format!("本地附件文件不存在：{}", att.path)
    }
}

/// 推导附件在标签栏与提示条中的可读展示名。
fn attachment_display_title(att: &AttachmentSnapshot, fallback: &str) -> String {
    if !att.file_name.trim().is_empty() { return att.file_name.trim().to_owned(); }
    Path::new(&att.path).file_name().and_then(|n| n.to_str()).filter(|s| !s.is_empty()).unwrap_or(fallback).to_owned()
}
