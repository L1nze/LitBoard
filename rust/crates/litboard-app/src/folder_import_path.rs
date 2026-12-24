//! 目录导入路径复用及单文档提交。

use super::ImportError;
use crate::actions_library::now_millis;
use crate::pdf_direct_import::DocumentImportResult;
use crate::state::AppState;
use litboard_import::folder::FolderDocument;
use litboard_model::FolderSnapshot;

impl AppState {
    /// 检查指定导入目标文件夹是否仍有效。
    pub(super) fn check_import_target(&self, target: Option<&str>) -> Result<(), String> {
        if let Some(id) = target
            && !self.workspace_ref().folders.iter().any(|f| f.id == id && f.deleted_at.is_none())
        {
            return Err("目标文件夹已不存在".into());
        }
        Ok(())
    }

    /// 导入单份文档并在普通失败时清理新建空目录。
    pub(super) fn import_folder_document(
        &mut self, file: &FolderDocument, target: Option<&str>, reveal: bool,
    ) -> Result<DocumentImportResult, ImportError> {
        if self.library.is_some() {
            return self.commit_folder_document(file, target, reveal);
        }
        let mut result = None;
        self.with_history_group("folder_import", |app| {
            result = Some(app.commit_folder_document(file, target, reveal));
        });
        result.expect("memory import runs within its history group")
    }

    /// 沿指定目录导入文档并处理失败补偿。
    fn commit_folder_document(
        &mut self, file: &FolderDocument, target: Option<&str>, reveal: bool,
    ) -> Result<DocumentImportResult, ImportError> {
        let (parent, created) = self.prepare_import_folder(&file.folders, target, reveal)
            .map_err(ImportError::Fatal)?;
        let result = self.import_document_into(&file.path, Some(&parent));
        let result = match result {
            Err(ref err) if err.starts_with("复制附件失败") && !self.is_import_save_failure(err)
                && !file.path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("pdf")) => {
                self.import_document_into(&file.path, Some(&parent))
            }
            other => other,
        };
        match result {
            Ok(result) => Ok(result),
            Err(err) if self.is_import_save_failure(&err) => Err(ImportError::Fatal(err)),
            Err(err) => {
                self.discard_empty_import_folders(&created).map_err(|cleanup| {
                    ImportError::Fatal(format!("{err}；清理空文件夹失败：{cleanup}"))
                })?;
                Err(ImportError::File(err))
            }
        }
    }

    /// 识别导入错误是否涉及文献库保存失败或冲突。
    fn is_import_save_failure(&self, error: &str) -> bool {
        self.has_unsaved_library_changes() || error.contains("LITBOARD_CONFLICT")
            || error.starts_with("保存失败") || error.starts_with("保存冲突")
    }

    /// 沿相对目录层级复用或创建文件夹并保存。
    fn prepare_import_folder(
        &mut self, names: &[String], target: Option<&str>, reveal: bool,
    ) -> Result<(String, Vec<String>), String> {
        self.check_import_target(target)?;
        if self.has_unsaved_library_changes() {
            self.retry_library_save()?;
        }
        let mut parent = target.unwrap_or_default().to_owned();
        let mut created = Vec::new();
        let now = now_millis();
        for name in names {
            if reveal && !parent.is_empty() {
                self.view.expanded_folders.insert(parent.clone());
            }
            if let Some(id) = self.reusable_folder_id(&parent, name) {
                parent = id;
            } else {
                parent = self.create_import_folder(parent, name, now);
                created.push(parent.clone());
            }
        }
        self.retry_library_save()?;
        Ok((parent, created))
    }

    /// 查找同级未删除的同名目录，优先精确大小写匹配。
    fn reusable_folder_id(&self, parent: &str, name: &str) -> Option<String> {
        let siblings = self.workspace_ref().folders.iter()
            .filter(|f| f.deleted_at.is_none() && f.parent_id == parent);
        let lower = name.to_lowercase();
        siblings.clone().find(|f| f.name == name)
            .or_else(|| siblings.clone().find(|f| f.name.to_lowercase() == lower))
            .map(|folder| folder.id.clone())
    }

    /// 创建带父级及排序编号的导入文件夹。
    fn create_import_folder(&mut self, parent_id: String, name: &str, now: i64) -> String {
        let id = format!("f_{now}_{}", self.next_seq());
        let folder = FolderSnapshot {
            id: id.clone(),
            name: name.to_owned(),
            parent_id,
            sort_index: self.workspace_ref().folders.len() as i64,
            updated_at: now,
            deleted_at: None,
        };
        if let Some(service) = &mut self.library { service.upsert_folder(folder); }
        else { self.memory_ws.folders.push(folder); }
        id
    }

    /// 仅移除本次单文件导入新建的空枝。
    fn discard_empty_import_folders(&mut self, created: &[String]) -> Result<(), String> {
        if created.is_empty() {
            return Ok(());
        }
        for id in created { self.view.expanded_folders.remove(id); }
        let Some(svc) = self.library.as_mut() else {
            self.memory_ws.folders.retain(|folder| !created.contains(&folder.id));
            return Ok(());
        };
        let now = now_millis();
        for id in created.iter().rev() {
            if let Some(mut folder) = svc.workspace().folders.iter().find(|f| &f.id == id).cloned() {
                folder.deleted_at = Some(now);
                folder.updated_at = now;
                svc.upsert_folder(folder);
            }
        }
        self.retry_library_save()
    }
}
