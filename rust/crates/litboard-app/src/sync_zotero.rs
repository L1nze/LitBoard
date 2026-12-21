//! Zotero 两步导入向导。
#![forbid(unsafe_code)]

use crate::actions_library::now_millis;
use crate::settings_ops::{import_zotero_with_options_op, scan_zotero_preview_op};
use crate::state::{AppState, DispatchEffects};
use std::path::PathBuf;

impl AppState {
    /// 只读扫描并填充预览卡片。
    pub(super) fn handle_scan_zotero_preview(&mut self, fx: &mut DispatchEffects) {
        let dir = PathBuf::from(self.view.settings.zotero_dir.trim());
        match scan_zotero_preview_op(&dir, self.workspace_ref()) {
            Ok(preview) => {
                let msg = format!("扫描完成：预计新增 {} 篇，重复 {} 篇，附件 {} 份", preview.new_count, preview.dup_count, preview.att_count);
                self.view.settings.zotero_preview = Some(preview);
                self.view.settings.zotero_status = msg.clone();
                fx.toast = Some(msg);
            }
            Err(err) => {
                self.view.settings.zotero_preview = None;
                self.view.settings.zotero_status = format!("扫描失败：{err}");
            }
        }
    }

    /// 按勾选选项导入并清空预览。
    pub(super) fn handle_confirm_zotero_import(&mut self, tags: bool, folders: bool, notes: bool, fx: &mut DispatchEffects) {
        let dir = PathBuf::from(self.view.settings.zotero_dir.trim());
        match import_zotero_with_options_op(&dir, self.library.as_mut(), &mut self.memory_ws, tags, folders, notes, now_millis()) {
            Ok(msg) => {
                self.view.settings.zotero_preview = None;
                self.rebuild_projection();
                self.view.settings.zotero_status = msg.clone();
                fx.toast = Some(msg);
            }
            Err(err) => { self.view.settings.zotero_status = format!("导入失败：{err}"); }
        }
    }
}
