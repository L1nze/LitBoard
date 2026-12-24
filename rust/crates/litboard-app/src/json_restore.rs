//! JSON 导入预检与独立的备份恢复确认流程。

use crate::state::{AppState, DispatchEffects};
use litboard_citation::{JsonImportPayload, parse_json_import};
use litboard_model::WorkspaceSnapshot;
use std::path::{Path, PathBuf};

const PENDING_MESSAGE: &str = "已读取 JSON 备份，请确认恢复";
const CHANGED_MESSAGE: &str = "恢复确认期间文献库已变化，请重新选择备份";

pub(super) enum JsonFileBatch {
    Append(Vec<Option<String>>),
    Restore(WorkspaceSnapshot),
}

/// 在任何导入写入前识别 JSON，并保留已经验证的文本供追加入口使用。
pub(super) fn inspect_json_files(paths: &[PathBuf]) -> Result<JsonFileBatch, String> {
    let mut files = Vec::with_capacity(paths.len());
    let mut first_error = None;
    for path in paths {
        if !is_json_file(path) {
            files.push(None);
            continue;
        }
        match read_json_file(path) {
            Ok((_, JsonImportPayload::ReplaceWorkspace(next))) => {
                if paths.len() != 1 {
                    return Err("JSON 备份必须单独选择恢复，本批文件未导入".into());
                }
                return Ok(JsonFileBatch::Restore(next));
            }
            Ok((text, JsonImportPayload::AppendPapers(_))) => files.push(Some(text)),
            Err(err) => {
                first_error.get_or_insert(err);
                files.push(None);
            }
        }
    }
    match first_error {
        Some(err) => Err(err),
        None => Ok(JsonFileBatch::Append(files)),
    }
}

/// 通过扩展名识别JSON导入文件。
fn is_json_file(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json"))
}

/// 读取JSON并校验备份结构或CSL文献数据。
fn read_json_file(path: &Path) -> Result<(String, JsonImportPayload), String> {
    let error = |e: &str| format!("JSON 导入失败（{}）：{e}", path.display());
    let bytes = std::fs::read(path).map_err(|e| error(&e.to_string()))?;
    let text = litboard_import::decode_import_text(&bytes).map_err(|e| error(&e))?;
    let raw: serde_json::Value = serde_json::from_str(&text).map_err(|e| error(&e.to_string()))?;
    if raw.get("papers").is_some_and(|papers| !papers.is_array()) {
        return Err(error("备份的 papers 字段必须为数组"));
    }
    let parsed = parse_json_import(&text).map_err(|e| error(&e))?;
    if matches!(&parsed, JsonImportPayload::AppendPapers(_)) {
        let valid = raw.as_array().map_or_else(|| is_csl_item(&raw), |items| items.iter().all(is_csl_item));
        if !valid {
            return Err(error("JSON 中没有有效的 CSL 文献数据"));
        }
    }
    Ok((text, parsed))
}

/// 检查对象是否具备CSL文献标识字段且非备份结构。
fn is_csl_item(item: &serde_json::Value) -> bool {
    item.is_object() && item.get("papers").is_none() && item.get("schemaVersion").is_none()
        && ["id", "title", "author", "DOI"].iter().any(|key| item.get(key).is_some_and(|value| !value.is_null()))
}

/// 保存用户看到的源快照及确认时的目标版本，避免确认后重新读取文件。
pub(crate) struct PendingJsonRestore {
    next: WorkspaceSnapshot,
    previous: WorkspaceSnapshot,
    library_dir: Option<PathBuf>,
    revision: Option<(u64, i64)>,
}

impl AppState {
    /// 读取恢复目标的当前版本，包含本窗口提交及其他 SQLite 连接写入。
    fn json_restore_revision(&self) -> Result<Option<(u64, i64)>, String> {
        let Some(svc) = self.library.as_ref() else { return Ok(None) };
        let commit = svc.commit_revision().map_err(|e| e.to_string())?;
        let data = svc.data_version().map_err(|e| e.to_string())?;
        Ok(Some((commit, data)))
    }

    /// 判断仍未提交的笔记、详情及评论草稿。
    fn has_unsaved_restore_drafts(&self) -> bool {
        let drafts = &self.view.reader_workbench;
        self.view.detail_editing || self.has_note_drafts()
            || drafts.editing_comment_id.is_some() || !self.view.new_note_content.is_empty()
    }

    /// 拒绝覆盖未保存的本地修改或中断后台任务。
    fn json_restore_ready(&self) -> Result<(), String> {
        if self.has_unsaved_library_changes() || self.has_unsaved_restore_drafts() {
            return Err("恢复失败：请先保存或取消未保存的文献修改".into());
        }
        if self.integrations.folder_import.is_some() {
            return Err("恢复失败：请等待文件夹导入完成或取消后重试".into());
        }
        if self.ocr_cancel_token.is_some() || self.settings_rt.bg.in_flight > 0 {
            return Err("恢复失败：请等待当前后台任务结束后重试".into());
        }
        Ok(())
    }

    /// 单独选择备份后仅显示确认，尚不写入数据库或创建安全备份。
    pub(super) fn prepare_json_restore(&mut self, path: &Path, next: WorkspaceSnapshot) -> String {
        if self.pending_json_restore.is_some() {
            return PENDING_MESSAGE.into();
        }
        if let Err(err) = self.json_restore_ready() {
            return err;
        }
        self.suspend_library_maintenance();
        let revision = match self.json_restore_revision() {
            Ok(value) => value,
            Err(err) => return self.report_library_error("读取恢复目标版本", err),
        };
        let previous = self.workspace_ref().clone();
        self.view.restore_json_prompt = Some(litboard_ui::JsonRestorePrompt {
            path: path.display().to_string(), incoming: next.papers.len(), current: previous.papers.len(),
        });
        self.pending_json_restore = Some(PendingJsonRestore {
            next, previous, library_dir: self.library_dir.clone(), revision,
        });
        PENDING_MESSAGE.into()
    }

    /// 取消恢复只丢弃待确认的快照。
    pub(crate) fn cancel_json_restore(&mut self) {
        self.pending_json_restore = None;
        self.view.restore_json_prompt = None;
        if self.view.status_banner.as_deref() == Some(PENDING_MESSAGE) {
            self.view.status_banner = None;
        }
    }

    /// 用户明确确认后，核对版本并提交，失败时保留原工作区。
    pub(crate) fn confirm_json_restore(&mut self, fx: &mut DispatchEffects) {
        let Some(pending) = self.pending_json_restore.take() else { return };
        self.cancel_json_restore();
        let result = self.commit_json_restore(pending);
        if let Err(err) = result {
            fx.toast = Some(self.report_library_error("恢复 JSON 备份", err));
            return;
        }
        self.reset_view_after_restore();
        fx.toast = Some(format!("已从 JSON 备份恢复 {} 篇文献", self.workspace_ref().papers.len()));
    }

    /// 提交成功后清理旧库的阅读器、选择与筛选。
    fn reset_view_after_restore(&mut self) {
        self.reset_pdf_lookups();
        self.release_reader_storage();
        let tabs: Vec<_> = self.view.reader_tabs.iter().map(|t| t.id.clone()).collect();
        for tab in tabs {
            self.close_reader_tab(&tab);
        }
        self.view.reader_workbench = Default::default();
        self.view.detail_editing = false;
        self.view.detail_drawer_open = false;
        self.view.gov.checked_ids.clear();
        self.view.expanded_paper_ids.clear();
        self.view.selected_row = None;
        self.view.scope = litboard_ui::LibraryScope::All;
        self.sync_undo_flags(false, false);
        self.clear_filters();
    }

    /// 确认时重新核对本地状态，并使用带事务内版本保护的整库替换。
    fn commit_json_restore(&mut self, pending: PendingJsonRestore) -> Result<(), String> {
        self.json_restore_ready()?;
        if self.library_dir != pending.library_dir || self.workspace_ref() != &pending.previous
            || self.json_restore_revision()? != pending.revision {
            return Err(CHANGED_MESSAGE.into());
        }
        if let Some(svc) = &self.library {
            let root = self.library_dir.as_ref().ok_or("文献库目录未就绪")?.join("restore-backups");
            svc.create_backup(&root, 10).map_err(|e| format!("创建恢复前安全备份失败：{e}"))?;
        }
        // 在替换前废止删除推断，避免提交后崩溃传播删除。
        self.invalidate_sync_for_restore()?;
        if let Some(svc) = &mut self.library {
            let (_, version) = pending.revision.ok_or(CHANGED_MESSAGE)?;
            svc.replace_all_if_unchanged(pending.next, version).map_err(|e| e.to_string())?;
        } else {
            self.memory_ws = pending.next;
            self.memory_undo.clear();
            self.memory_redo.clear();
            self.mark_memory_dirty();
        }
        Ok(())
    }
}
