//! 统一文件选择、粘贴和拖放导入。先预检整批 JSON，按实际提交结果汇总。
use super::json_restore::{JsonFileBatch, inspect_json_files};
use crate::pdf_direct_import::DocumentImportResult;
use crate::state::{AppState, DispatchEffects};
use litboard_import::{BatchImportStats, decode_bibtex, decode_import_text, import_references_into_folder};
use litboard_ui::{LibraryLocation, LibraryScope};
use std::path::{Path, PathBuf};

#[derive(Default)]
struct ImportReport {
    documents: DocumentImportResult,
    errors: Vec<String>,
}

impl ImportReport {
    /// 是否已有成功提交的文献。
    fn has_imported_documents(&self) -> bool {
        self.documents.added > 0 || self.documents.matched > 0
    }

    /// 合并已提交的单文件统计。
    fn record(&mut self, path: &Path, result: Result<DocumentImportResult, String>) {
        match result {
            Ok(item) => {
                let total = &mut self.documents;
                total.added += item.added;
                total.matched += item.matched;
                total.filed += item.filed;
                total.attached += item.attached;
                total.indexed += item.indexed;
                total.index_failed += item.index_failed;
            }
            Err(error) => {
                let file = path.file_name().unwrap_or_default().to_string_lossy();
                self.errors.push(format!("{file}：{error}"));
            }
        }
    }

    /// 区分已匹配、补充附件和导入失败。
    fn summary(self, total: usize) -> String {
        let d = self.documents;
        let mut out = format!("已处理 {total} 个文件，新增 {} 篇文献", d.added);
        for (label, count) in [("匹配", d.matched), ("追加附件", d.attached),
            ("追加归属", d.filed), ("索引失败", d.index_failed), ("导入失败", self.errors.len())] {
            if count > 0 { out.push_str(&format!("，{label} {count}")); }
        }
        if !self.errors.is_empty() { out.push_str(&format!("（{}）", self.errors.join("；"))); }
        out
    }
}

/// 识别 EndNote XML 并提示受支持的迁移格式。
fn xml_import_notice(text: &str) -> &'static str {
    let lower = text.to_ascii_lowercase();
    if lower.match_indices("<records").any(|(i, tag)| {
        lower[i + tag.len()..].starts_with(|c: char| c == '>' || c.is_whitespace())
    }) {
        "暂不支持 EndNote XML：请在 EndNote 中导出为 RIS 后再导入"
    } else {
        "无法识别的 XML 格式（支持 .bib / .ris / .json / .pdf）"
    }
}

impl AppState {
    /// 粘贴与文件走同一套 BibTeX 解析和匹配。
    pub(crate) fn handle_paste_bibtex(&mut self, text: &str, fx: &mut DispatchEffects) {
        if text.trim().is_empty() { return; }
        let folder = self.view.selected_folder.clone();
        let result = self.import_references("bib", text, folder.as_deref());
        self.rebuild_projection();
        fx.toast = Some(match result {
            Ok(stats) => format!("BibTeX 导入完成：新增 {} 篇，匹配 {} 篇", stats.added, stats.matched),
            Err(reason) => reason,
        });
    }

    /// 导入普通文件，单独的整库备份只进入待确认态。
    pub fn import_local_files(&mut self, paths: &[PathBuf]) -> String {
        let folder = self.view.selected_folder.clone();
        self.import_local_files_into(paths, folder.as_deref())
    }

    /// 向落点目录导入，不改变用户当前的目录选择。
    pub(crate) fn import_local_files_into(&mut self, paths: &[PathBuf], folder: Option<&str>) -> String {
        if paths.is_empty() { return "未选择导入文件".into(); }
        let json_files = match inspect_json_files(paths) {
            Ok(JsonFileBatch::Append(files)) => files,
            Ok(JsonFileBatch::Restore(next)) => return self.prepare_json_restore(&paths[0], next),
            Err(err) => return err,
        };
        if let Some(folder) = folder
            && !self.workspace_ref().folders.iter().any(|f| f.id == folder && f.deleted_at.is_none())
        {
            return "导入失败：目标文件夹不存在".into();
        }
        let mut report = ImportReport::default();
        for (path, json) in paths.iter().zip(json_files) {
            let result = self.import_single_file(path, json.as_deref(), folder);
            if let Err(err) = &result && self.has_unsaved_library_changes() {
                self.refresh_file_import(&report);
                return err.clone();
            }
            report.record(path, result);
        }
        self.refresh_file_import(&report);
        report.summary(paths.len())
    }

    /// 刷新提交结果，必要时打开空工作区。
    fn refresh_file_import(&mut self, report: &ImportReport) {
        self.rebuild_projection();
        if report.has_imported_documents() { self.reveal_library_for_import(); }
    }

    /// 空工作区用全部文献显示导入结果。
    pub(crate) fn reveal_library_for_import(&mut self) {
        if self.view.workspace.active().is_none() {
            self.open_library_location(LibraryLocation::Scope(LibraryScope::All));
        }
    }

    /// JSON 只使用预检过的文本，避免文件被替换。
    fn import_single_file(&mut self, path: &Path, json: Option<&str>, folder: Option<&str>)
        -> Result<DocumentImportResult, String>
    {
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
        let read = || std::fs::read(path).map_err(|e| format!("读取失败：{e}"));
        match ext.as_str() {
            _ if litboard_import::folder::supported_document(path) => self.import_document_into(path, folder),
            "bib" | "bibtex" | "txt" => self.import_references("bib", &decode_bibtex(&read()?)?, folder),
            "ris" => self.import_references("ris", &decode_import_text(&read()?)?, folder),
            "xml" => Err(xml_import_notice(&decode_import_text(&read()?)?).into()),
            "json" => self.import_references("json", json.ok_or("缺少预检结果")?, folder),
            _ => Err("不支持的导入格式".into()),
        }
    }

    /// 在确认写入成功后才返回新增及匹配数。
    fn import_references(&mut self, format: &str, text: &str, folder: Option<&str>)
        -> Result<DocumentImportResult, String>
    {
        let stats = if let Some(svc) = &mut self.library {
            let stats = svc.append_references(format, text, folder)?;
            self.retry_library_save()?;
            stats
        } else {
            self.import_to_memory(format, text, folder)?
        };
        if stats.added == 0 && stats.merged == 0 {
            let name = if format == "bib" { "BibTeX" } else { format };
            return Err(format!("没有解析到 {name} 条目"));
        }
        Ok(DocumentImportResult { added: stats.added, matched: stats.merged, ..Default::default() })
    }

    /// 演示库仅在确有导入时记录撤销点。
    fn import_to_memory(&mut self, format: &str, text: &str, folder: Option<&str>) -> Result<BatchImportStats, String> {
        let mut next = self.memory_ws.clone();
        let stats = import_references_into_folder(&mut next, format, text, folder)?;
        if stats.added > 0 || stats.merged > 0 {
            self.push_memory_undo();
            self.memory_ws = next;
            self.mark_memory_dirty();
        }
        Ok(stats)
    }
}
