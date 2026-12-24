//! Zotero 两步导入向导、直接导入及核对报告。
#![forbid(unsafe_code)]

use crate::actions_library::now_millis;
use crate::settings_ops::{import_zotero_report_op, scan_zotero_preview_op};
use crate::state::{AppState, DispatchEffects};
use std::path::{Path, PathBuf};

impl AppState {
    /// 只读扫描并填充预览卡片。
    pub(super) fn handle_scan_zotero_preview(&mut self, fx: &mut DispatchEffects) {
        if self.zotero_cloud.in_flight { self.view.settings.zotero_status = "请先等待 Zotero 云端迁移结束".into(); return; }
        self.clear_zotero_report();
        let dir = PathBuf::from(self.view.settings.zotero_dir.trim());
        match scan_zotero_preview_op(&dir, self.workspace_ref()) {
            Ok(preview) => {
                let msg = format!("扫描完成：预计新增 {} 篇，重复 {} 篇，附件 {} 份（缺失 {} 份，转换问题 {} 项）",
                    preview.new_count, preview.dup_count, preview.att_count, preview.missing_count, preview.issue_count);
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

    /// 取消预览不启动写入和报告生成。
    pub(super) fn cancel_zotero_preview(&mut self) {
        if self.view.settings.zotero_preview.take().is_some() {
            self.clear_zotero_report();
            self.view.settings.zotero_status = "已取消 Zotero 导入预览".into();
        }
    }

    /// 按已确认的来源和选项执行导入。
    pub(super) fn handle_confirm_zotero_import(&mut self, tags: bool, folders: bool, notes: bool, fx: &mut DispatchEffects) {
        let Some(preview) = &self.view.settings.zotero_preview else {
            self.view.settings.zotero_status = "请先扫描预览，再确认导入".into();
            return;
        };
        if Path::new(self.view.settings.zotero_dir.trim()) != Path::new(&preview.source_dir) {
            self.view.settings.zotero_preview = None;
            self.clear_zotero_report();
            self.view.settings.zotero_status = "Zotero 数据目录已变化，请重新扫描预览".into();
            return;
        }
        self.run_local_zotero_import(tags, folders, notes, fx);
    }

    /// 直接导入与两步确认共用相同默认选项和持久化路径。
    pub(crate) fn handle_direct_zotero_import(&mut self, fx: &mut DispatchEffects) {
        self.run_local_zotero_import(true, true, true, fx);
    }

    /// 执行本地Zotero导入，更新列表并发布核对报告。
    fn run_local_zotero_import(&mut self, tags: bool, folders: bool, notes: bool, fx: &mut DispatchEffects) {
        self.pause_auto_index(true);
        if self.zotero_cloud.in_flight { self.view.settings.zotero_status = "请先等待 Zotero 云端迁移结束".into(); return; }
        self.view.settings.zotero_preview = None;
        self.clear_zotero_report();
        let dir = PathBuf::from(self.view.settings.zotero_dir.trim());
        let copy_root = self.view.settings.zotero_copy_files.then_some(self.settings_rt.config_dir.as_path());
        let result = import_zotero_report_op((&dir, copy_root), self.library.as_mut(), &mut self.memory_ws, tags, folders, notes, now_millis());
        let message = match result {
            Ok(result) => {
                if result.report.status != "failed" { self.rebuild_projection(); }
                self.publish_zotero_report(result.report);
                result.message
            }
            Err(err) => {
                self.fail_zotero_report("local-import", "读取来源或提交文献库失败，请核对导入状态");
                format!("导入失败：{err}")
            }
        };
        self.view.settings.zotero_status = message.clone();
        fx.toast = Some(message);
    }
}
