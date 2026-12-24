//! 处理标签关闭、恢复、草稿保护与跨窗口移动。

use crate::state::{AppState, DispatchEffects};
use litboard_types::PaperId;
use litboard_ui::{ClosedWorkspaceTab, LibraryTabState, WorkspaceAction, WorkspaceNoteView, WorkspaceTab};

#[path = "workspace_close_drafts.rs"]
mod close_drafts;

/// 跨窗移交的标签和库投影。
pub(crate) struct WorkspaceTabTransfer {
    pub(crate) tab: WorkspaceTab,
    library: Option<LibraryTabState>,
    note: Option<WorkspaceNoteView>,
    pinned: bool,
}

impl AppState {
    /// 执行已通过草稿检查的关闭动作。
    pub(super) fn dispatch_workspace_close(&mut self, action: WorkspaceAction, fx: &mut DispatchEffects) {
        use WorkspaceAction::{Close, CloseFocused, CloseLeft, CloseOthers, CloseRight, ReopenClosed};
        match action {
            Close(tab) => self.close_workspace_tab(&tab, fx),
            CloseFocused => {
                if let Some(tab) = self.view.workspace.active().cloned() { self.close_workspace_tab(&tab, fx); }
            }
            CloseOthers(tab) => self.close_workspace_siblings(&tab, |_, _| true, fx),
            CloseLeft(tab) => self.close_workspace_siblings(&tab, |idx, anchor| idx < anchor, fx),
            CloseRight(tab) => self.close_workspace_siblings(&tab, |idx, anchor| idx > anchor, fx),
            ReopenClosed => self.reopen_workspace_tab(fx),
            _ => {}
        }
    }

    /// 批量关闭前逐个核对草稿。
    fn close_workspace_siblings(
        &mut self, anchor: &WorkspaceTab, matches: impl Fn(usize, usize) -> bool, fx: &mut DispatchEffects,
    ) {
        let (tabs, anchor_index) = self.view.workspace.siblings(anchor);
        let targets: Vec<_> = tabs.iter().enumerate()
            .filter(|(index, tab)| *tab != anchor && !self.view.workspace.is_pinned(tab) && matches(*index, anchor_index))
            .map(|(_, tab)| tab.clone()).collect();
        if !targets.iter().all(|tab| self.prepare_workspace_tab(tab, fx)) { return; }
        for tab in targets { self.close_workspace_tab_unchecked(&tab); }
        self.sync_workspace_focus();
    }

    /// 关闭并保存供恢复使用的标签身份。
    pub(crate) fn close_workspace_tab(&mut self, tab: &WorkspaceTab, fx: &mut DispatchEffects) {
        if self.prepare_workspace_tab(tab, fx) {
            self.close_workspace_tab_unchecked(tab);
            self.sync_workspace_focus();
        }
    }

    /// 已通过草稿检测后释放附件资源。
    fn close_workspace_tab_unchecked(&mut self, tab: &WorkspaceTab) {
        if !self.view.workspace.contains(tab) { return; }
        let pinned = self.view.workspace.is_pinned(tab);
        let record = match tab {
            WorkspaceTab::Library(id) => {
                let snapshot = self.view.library_tab_snapshot(*id).unwrap_or_default();
                self.view.take_library_tab(*id);
                Some(ClosedWorkspaceTab::Library { id: *id, state: Box::new(snapshot), pinned })
            }
            WorkspaceTab::Reader(id) => {
                let record = self.closed_workspace_reader(id, pinned);
                self.release_reader_tab(id);
                record
            }
            WorkspaceTab::Note { paper_id, note_id } => {
                self.view.workspace_notes.remove(note_id);
                Some(ClosedWorkspaceTab::Note { paper_id: paper_id.clone(), note_id: note_id.clone(), pinned })
            }
        };
        self.view.workspace.close(tab);
        if let Some(record) = record { self.view.push_closed_workspace_tab(record); }
    }

    /// 记下关闭时的阅读附件身份。
    fn closed_workspace_reader(&self, id: &str, pinned: bool) -> Option<ClosedWorkspaceTab> {
        let tab = self.view.reader_tabs.iter().find(|tab| tab.id == id)?;
        let identity = self.workspace_attachment_identity(&tab.paper_id, &tab.attachment_id);
        let file_stamp = identity.as_ref().and_then(|(path, _)| workspace_file_stamp(path));
        Some(ClosedWorkspaceTab::Reader {
            identity, file_stamp, paper_id: tab.paper_id.clone(), file_id: tab.attachment_id.clone(), pinned,
        })
    }

    /// 恢复最近关闭的库标签或经核对的附件。
    fn reopen_workspace_tab(&mut self, fx: &mut DispatchEffects) {
        let Some(record) = self.view.pop_closed_workspace_tab() else { return };
        match record {
            ClosedWorkspaceTab::Library { id, state, pinned } => {
                let tab = WorkspaceTab::Library(id);
                self.view.workspace.open(tab.clone());
                self.view.restore_library_tab(id, *state);
                self.view.workspace.set_pinned(&tab, pinned);
                self.dismiss_alternate_workspace();
                self.sync_workspace_focus();
            }
            ClosedWorkspaceTab::Reader { paper_id, file_id, identity, file_stamp, pinned } =>
                self.reopen_workspace_reader(&paper_id, &file_id, identity, file_stamp, pinned, fx),
            ClosedWorkspaceTab::Note { paper_id, note_id, pinned } => {
                self.open_workspace_note(paper_id.as_ref(), &note_id, fx);
                self.view.workspace.set_pinned(&WorkspaceTab::Note { paper_id, note_id }, pinned);
            }
        }
    }

    /// 核对原附件后恢复阅读并应用固定状态。
    fn reopen_workspace_reader(
        &mut self, paper_id: &PaperId, file_id: &str, identity: Option<(String, String)>,
        file_stamp: Option<(u64, std::time::SystemTime)>,
        pinned: bool, fx: &mut DispatchEffects,
    ) {
        let current = self.workspace_attachment_identity(paper_id, file_id);
        let matches_file = self.library.is_none()
            || current.as_ref().is_some_and(|(path, hash)| workspace_file_matches(path, hash, file_stamp));
        if current != identity || !matches_file {
            fx.toast = Some(self.workspace_message("原附件已移除或更换", "The attachment has been removed or replaced."));
            return;
        }
        if file_id.is_empty() && self.library.is_none() { self.open_paper_reader(paper_id, fx); }
        else { self.handle_open_attachment(paper_id, file_id, fx); }
        if let Some(tab @ WorkspaceTab::Reader(id)) = self.view.workspace.active()
            && self.view.reader_tabs.iter().any(|reader| &reader.id == id && &reader.paper_id == paper_id
                && (reader.attachment_id == file_id || file_id.is_empty()))
        {
            let tab = tab.clone();
            self.view.workspace.set_pinned(&tab, pinned);
        }
    }

    /// 读取当前仍有效的附件身份。
    fn workspace_attachment_identity(&self, paper_id: &PaperId, file_id: &str) -> Option<(String, String)> {
        let paper = self.workspace_ref().papers.iter().find(|paper| &paper.id == paper_id && paper.deleted_at.is_none())?;
        let file = paper.attachments.iter().find(|file| file.id.as_str() == file_id)?;
        Some((file.path.clone(), file.fingerprint.clone()))
    }

    /// 保存标签草稿并保护未完成的手工批注。
    fn prepare_workspace_tab(&mut self, tab: &WorkspaceTab, fx: &mut DispatchEffects) -> bool {
        if !self.flush_close_drafts(fx) { return false; }
        if let WorkspaceTab::Reader(id) = tab {
            if let Some(reason) = self.reader_draft_notice(id) {
                fx.toast = Some(reason);
                return false;
            }
            if let Err(reason) = self.save_tab_position_checked(id) {
                fx.toast = Some(reason);
                return false;
            }
        }
        if self.has_unsaved_library_changes() && let Err(reason) = self.retry_library_save() {
            fx.toast = Some(reason);
            return false;
        }
        true
    }

    /// 返回当前语言的工作区提示。
    pub(crate) fn workspace_message(&self, zh: &str, en: &str) -> String {
        if self.view.language == litboard_ui::UiLanguage::EnUs { en.into() } else { zh.into() }
    }

    /// 提取标签而保留共享阅读器资源。
    pub(crate) fn take_workspace_tab(&mut self, tab: &WorkspaceTab) -> Option<WorkspaceTabTransfer> {
        if !self.view.workspace.contains(tab) { return None; }
        let mut fx = DispatchEffects::default();
        if !self.prepare_workspace_tab(tab, &mut fx) {
            if let Some(message) = fx.toast { self.view.status_banner = Some(message); }
            return None;
        }
        let pinned = self.view.workspace.is_pinned(tab);
        let library = match tab {
            WorkspaceTab::Library(id) => self.view.take_library_tab(*id),
            WorkspaceTab::Reader(id) => { self.save_pdf_scroll(id); None }
            WorkspaceTab::Note { .. } => None,
        };
        let note = match tab {
            WorkspaceTab::Note { note_id, .. } => self.view.workspace_notes.remove(note_id),
            _ => None,
        };
        self.view.workspace.close(tab);
        self.sync_workspace_focus();
        Some(WorkspaceTabTransfer { tab: tab.clone(), library, note, pinned })
    }

    /// 将移动的标签挂入焦点窗格。
    pub(crate) fn receive_workspace_tab(&mut self, transfer: WorkspaceTabTransfer) {
        let WorkspaceTabTransfer { tab, library, note, pinned } = transfer;
        if let WorkspaceTab::Library(id) = tab && let Some(view) = library {
            self.view.receive_library_tab(id, view);
        }
        if let WorkspaceTab::Note { note_id, .. } = &tab && let Some(note) = note {
            self.view.workspace_notes.insert(note_id.clone(), note);
        }
        self.view.workspace.open(tab.clone());
        self.view.workspace.set_pinned(&tab, pinned);
        self.dismiss_alternate_workspace();
        self.sync_workspace_focus();
    }
}

/// 读取旧附件的本机文件状态。
fn workspace_file_stamp(path: &str) -> Option<(u64, std::time::SystemTime)> {
    let file = std::fs::metadata(path).ok()?;
    if !file.is_file() { return None; }
    Some((file.len(), file.modified().ok()?))
}

/// 核对指纹，旧附件回退到文件状态。
fn workspace_file_matches(path: &str, hash: &str, stamp: Option<(u64, std::time::SystemTime)>) -> bool {
    let hash = litboard_model::normalize_hex64(hash);
    if hash.is_empty() { return stamp.is_some() && workspace_file_stamp(path) == stamp; }
    litboard_assets::sha256_file(std::path::Path::new(path)).is_ok_and(|(current, _)| current == hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 同路径替换后的附件不能撤销关闭。
    #[test]
    fn changed_workspace_file_cannot_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("reader.pdf");
        std::fs::write(&path, b"old").unwrap();
        let name = path.to_str().unwrap();
        let stamp = workspace_file_stamp(name);
        let (hash, _) = litboard_assets::sha256_file(&path).unwrap();
        assert!(workspace_file_matches(name, "", stamp));
        assert!(workspace_file_matches(name, &hash, stamp));
        std::fs::write(&path, b"replaced").unwrap();
        assert!(!workspace_file_matches(name, "", stamp));
        assert!(!workspace_file_matches(name, &hash, stamp));
    }
}
