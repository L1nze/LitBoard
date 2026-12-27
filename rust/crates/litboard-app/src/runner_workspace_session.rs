//! 在真正的桌面启动和正常退出中还原本机工作区。

use super::{LitBoardApp, WindowConfig};
use super::file::WorkspaceFile;
use super::snapshot::{WindowReaderSnapshot, WindowWorkspaceSnapshot};
use crate::actions_tools::reader_tab_key;
use crate::auto_fulltext::managed_path::{managed_root, open_managed};
use crate::state::DispatchEffects;
use cpui::{Ui, Window};
use litboard_model::{AttachmentSnapshot, normalize_hex64};
use litboard_platform::DeepLinkTarget;
use litboard_ui::WorkspaceTab;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// 桌面启动待展示的窗口和退出意图。
#[derive(Default)]
pub(super) struct SessionRuntime {
    enabled: bool,
    activate: Option<u64>,
    pending_native: Vec<u64>,
    pub(super) quit_all: bool,
    pub(super) save_failed_window: Option<u64>,
}

impl LitBoardApp {
    /// 只从真实桌面启动路径读取本机工作区。
    pub(in crate::runner) fn enable_workspace_session(&mut self) {
        self.windows.session.enabled = true;
        let Some((focused, snapshots)) = self.workspace_session_file().and_then(|file| file.load()) else { return };
        let status = self.state.view.status_banner.take();
        let mut pending = Vec::new();
        for (index, snapshot) in snapshots.into_iter().enumerate() {
            let id = if index == 0 { 0 } else { self.register_workspace_window(self.fresh_window_view()).0 };
            self.mount_workspace_window(id);
            self.restore_session_view(snapshot);
            if id != 0 { pending.push(id); }
            if index == focused { self.windows.session.activate = Some(id); }
        }
        self.mount_workspace_window(0);
        self.state.view.status_banner = status;
        self.windows.session.pending_native = pending;
    }

    /// 在原生首帧创建恢复记录里的其余窗口。
    pub(in crate::runner) fn show_workspace_session_windows(&mut self, ui: &mut Ui<'_>) {
        if ui.window() != Window::MAIN { return; }
        let active = self.windows.session.activate.take();
        for id in std::mem::take(&mut self.windows.session.pending_native) {
            let Some(entry) = self.windows.entries.get(&id) else { continue };
            let english = self.state.view.language == litboard_ui::UiLanguage::EnUs;
            let config = WindowConfig { title: super::window_name(id, english), ..WindowConfig::default() };
            let prefs = &self.state.view.settings;
            let mut options = Self::window_options_for_preferences(&config, &prefs.theme_id, self.state.settings.reduce_motion)
                .focused(active == Some(id));
            if let Some((x, y)) = ui.window_position() {
                let offset = 32.0 * (id % 8) as f32;
                options = options.position(x + offset, y + offset);
            }
            ui.open_window(entry.native, options);
        }
    }

    /// 在恢复的标签归属窗口或最近焦点窗口打开启动链接。
    pub(in crate::runner) fn apply_workspace_startup_link(&mut self, target: &DeepLinkTarget) {
        let source = self.windows.mounted;
        let tab = self.state.source_link_reader_tab(target).map(WorkspaceTab::Reader);
        let owner = tab.as_ref().and_then(|tab| self.owner_of_tab(tab));
        let window = owner.or(self.windows.session.activate).unwrap_or(source);
        self.mount_workspace_window(window);
        self.state.apply_deep_link(target);
        if tab.as_ref() == self.state.view.workspace.active() && tab.is_some() {
            self.windows.session.activate = Some(window);
        }
        self.mount_workspace_window(source);
    }

    /// 正常结束前冲刷所有打开的窗口布局。
    pub(in crate::runner) fn persist_workspace_session(&mut self) -> Result<(), String> {
        self.persist_workspace_session_except(None)
    }

    /// 保存将继续打开的窗口布局。
    pub(super) fn persist_workspace_session_except(&mut self, closed: Option<u64>) -> Result<(), String> {
        if !self.windows.session.enabled || self.state.library.is_none() { return Ok(()); }
        let file = self.workspace_session_file().ok_or_else(|| self.state.workspace_message(
            "无法访问当前文献库的工作区目录", "The current library workspace folder could not be accessed.",
        ))?;
        let mut focused = 0;
        let mut snapshots = Vec::new();
        for (&id, entry) in &self.windows.entries {
            if Some(id) == closed { continue; }
            if id == self.windows.focused { focused = snapshots.len(); }
            let view = entry.view.as_ref().unwrap_or(&self.state.view);
            let mut snapshot = WindowWorkspaceSnapshot::capture(view, &self.state.view.reader_tabs);
            snapshot.readers.retain_mut(|reader| self.capture_managed_reader(reader));
            snapshots.push(snapshot);
        }
        file.save(focused, snapshots)
    }

    /// 使用当前健康库目录保存或读取会话。
    fn workspace_session_file(&self) -> Option<WorkspaceFile> {
        self.state.library.as_ref()?;
        WorkspaceFile::new(self.state.library_dir.as_deref()?)
    }

    /// 只重开仍与本机受管文件相符的阅读器。
    fn restore_session_view(&mut self, mut snapshot: WindowWorkspaceSnapshot) {
        snapshot.prefer_primary_detail_sections(&self.state.settings.layout);
        let ready: BTreeSet<_> = snapshot.readers.iter().filter_map(|reader| self.restore_managed_reader(reader)).collect();
        snapshot.restore_view(&mut self.state.view, |reader| ready.contains(&reader.id));
        self.restore_window_notes();
        self.state.sync_workspace_focus();
    }

    /// 空指纹旧附件以已验证的本机内容生成标记。
    fn capture_managed_reader(&self, reader: &mut WindowReaderSnapshot) -> bool {
        let Some((item, root)) = self.managed_reader_item(reader) else { return false };
        let expected = normalize_hex64(&item.fingerprint);
        let actual = if expected.is_empty() { verified_file_hash(Path::new(&item.path), &root) } else { Some(expected) };
        let Some(fingerprint) = actual else { return false };
        reader.fingerprint = fingerprint;
        true
    }

    /// 核对附件归属、格式、标识和内容后加载阅读器。
    fn restore_managed_reader(&mut self, reader: &WindowReaderSnapshot) -> Option<String> {
        if self.owner_of_tab(&WorkspaceTab::Reader(reader.id.clone())).is_some() { return None; }
        let (item, root) = self.managed_reader_item(reader)?;
        let saved = normalize_hex64(&reader.fingerprint);
        let current = normalize_hex64(&item.fingerprint);
        if saved.is_empty() || !current.is_empty() && current != saved { return None; }
        let path = PathBuf::from(&item.path);
        let guard = open_managed(&path, &root)?;
        if !litboard_assets::sha256_file(&path).is_ok_and(|(hash, _)| hash == saved) { return None; }
        self.state.handle_open_attachment(&reader.paper_id, &reader.attachment_id, &mut DispatchEffects::default());
        drop(guard);
        self.state.view.reader_tabs.iter().any(|tab| tab.id == reader.id).then(|| reader.id.clone())
    }

    /// 先查当前库记录，再检查路径和扩展名。
    fn managed_reader_item(&self, reader: &WindowReaderSnapshot) -> Option<(&AttachmentSnapshot, PathBuf)> {
        if reader.id != reader_tab_key(&reader.paper_id, &reader.attachment_id) { return None; }
        let paper = self.state.workspace_ref().papers.iter().find(|p| p.id == reader.paper_id && p.deleted_at.is_none())?;
        let item = paper.attachments.iter().find(|a| a.id.as_str() == reader.attachment_id)?;
        let path = Path::new(&item.path);
        let extension = path.extension()?.to_str()?;
        if !matches!(item.kind.as_str(), "pdf" | "epub") || !extension.eq_ignore_ascii_case(&item.kind) { return None; }
        let root = managed_root(path, self.state.config_dir.as_deref()?, self.state.library_dir.as_deref()?)?;
        Some((item, root))
    }
}

/// 按现有受管路径守卫计算文件内容标记。
fn verified_file_hash(path: &Path, root: &Path) -> Option<String> {
    let _guard = open_managed(path, root)?;
    litboard_assets::sha256_file(path).ok().map(|(hash, _)| hash)
}
