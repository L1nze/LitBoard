//! 文档准备、指纹/DOI 匹配和保存后的索引提交。

use super::{
    DocumentImportResult, apply_auto_rename_if_enabled, build_attachment_snap,
    copy_into_managed_item_dir, index_attachment_if_missing, index_attachment_pages,
    insert_attachment_ordered, repair_managed_attachment, same_selected_path, sha256_hex,
};
use super::metadata::{InspectedDocument, inspect_document};
use crate::actions_library::now_millis;
use crate::state::AppState;
use litboard_core::merge_import_into_base;
use litboard_import::folder::supported_document;
use litboard_model::{AttachmentSnapshot, PaperSnapshot, attachment_kind_for_file, normalize_doi, normalize_paper};
use litboard_types::PaperId;
use std::fs;
use std::path::{Path, PathBuf};

struct PreparedDocument<'a> {
    path: &'a Path,
    canonical: Option<PathBuf>,
    bytes: Vec<u8>,
    fingerprint: String,
    inspection: InspectedDocument,
    doi: String,
    arxiv: String,
    file_name: String,
    kind: &'static str,
    ext: String,
}

impl<'a> PreparedDocument<'a> {
    /// 读取所选文档并提取本地元数据。
    fn read(path: &'a Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|e| format!("读取源文件失败：{e}"))?;
        if !supported_document(path) { return Err("不支持的文档格式".into()); }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let inspection = InspectedDocument::default();
        let (doi, arxiv) = (String::new(), String::new());
        let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("document").to_owned();
        let kind = attachment_kind_for_file(&file_name);
        let fingerprint = sha256_hex(&bytes);
        Ok(Self { path, canonical: fs::canonicalize(path).ok(), bytes, fingerprint, inspection, doi, arxiv, file_name, kind, ext })
    }

    /// 仅在已有相同指纹且正文有效时略过全文提取。
    fn inspect(&mut self, already_indexed: bool) -> Result<(),String> {
        if !matches!(self.ext.as_str(), "pdf" | "epub") {return Ok(());}
        self.inspection=if self.ext=="pdf" && already_indexed {
            super::metadata::inspect_pdf(&self.bytes,false)?
        } else { inspect_document(&self.ext, &self.bytes)? };
        self.doi = self.inspection.doi(&self.ext);
        self.arxiv = self.inspection.arxiv_id(&self.ext);
        Ok(())
    }

    /// 由已检查的元数据创建入库候选。
    fn metadata(&self, id: &PaperId, now: i64) -> PaperSnapshot {
        let mut incoming: PaperSnapshot = serde_json::from_value(serde_json::json!({"id": id.as_str()})).expect("paper");
        self.inspection.fill_new_paper(&mut incoming, self.path, &self.ext);
        incoming.doi.clone_from(&self.doi);
        incoming.added_at = now;
        normalize_paper(&mut incoming);
        incoming
    }

    /// 按类型与源路径匹配尚无指纹的旧附件。
    fn same_path_without_fingerprint(&self, att: &AttachmentSnapshot) -> bool {
        att.kind == self.kind && att.fingerprint.is_empty()
            && same_selected_path(&att.path, self.path, self.canonical.as_deref())
    }

    /// 忽略十六进制大小写比较文档与附件指纹。
    fn same_fingerprint(&self, att: &AttachmentSnapshot) -> bool {
        att.fingerprint.eq_ignore_ascii_case(&self.fingerprint)
    }

    /// 优先按指纹查找附件，再匹配缺失指纹的旧路径。
    fn existing_attachment(&self, paper: &PaperSnapshot) -> Option<usize> {
        paper.attachments.iter().position(|att| self.same_fingerprint(att))
            .or_else(|| paper.attachments.iter().position(|att| self.same_path_without_fingerprint(att)))
    }
}

impl AppState {
    /// 直接导入本地受支持文档，成功提交后才计数及索引。
    pub(crate) fn import_document_into(&mut self, path: &Path, folder_id: Option<&str>) -> Result<DocumentImportResult, String> {
        self.validate_document_target(folder_id)?;
        let mut document = PreparedDocument::read(path)?;
        let hit = self.match_fingerprint(&document);
        let reuse = hit.as_ref().is_some_and(|p| self.known_body(&document, p));
        document.inspect(reuse)?;
        let now = now_millis();
        if let Some(existing) = hit.or_else(||self.match_imported_document(&document)) {
            return self.merge_imported_document(existing, document, folder_id, now);
        }
        let id = PaperId::new(format!("p_imp_{now}_{}", self.next_seq())).expect("paper id");
        let mut paper = document.metadata(&id, now);
        append_folder(&mut paper, folder_id);
        let result = DocumentImportResult { added: 1, ..Default::default() };
        self.append_imported_attachment(paper, document, now, result)
    }

    /// 保留待保存草稿，并校验指定目录仍然有效。
    fn validate_document_target(&mut self, folder_id: Option<&str>) -> Result<(), String> {
        if self.has_unsaved_library_changes() { self.retry_library_save()?; }
        if let Some(folder) = folder_id
            && !self.workspace_ref().folders.iter().any(|f| f.id == folder && f.deleted_at.is_none()) {
            return Err("目标文件夹不存在".into());
        }
        Ok(())
    }

    /// 在抽字前先按文件指纹找已有条目。
    fn match_fingerprint(&self, doc:&PreparedDocument<'_>) -> Option<PaperSnapshot> {
        self.workspace_ref().papers.iter().filter(|p|p.deleted_at.is_none()).find(|p|
            p.pdf_fingerprint.eq_ignore_ascii_case(&doc.fingerprint)
            || p.attachments.iter().any(|att|doc.same_fingerprint(att))).cloned()
    }

    /// 读取附件索引元数据，已有正文不解压或重算。
    fn known_body(&mut self, doc:&PreparedDocument<'_>, paper:&PaperSnapshot)->bool {
        if doc.kind!="pdf" {return false;}
        let Some(att)=paper.attachments.iter().find(|a|doc.same_fingerprint(a)) else { return false; };
        self.ensure_fulltext_loaded();
        self.fulltext.as_ref().is_some_and(|s|s.with_store(|store| {
            store.entry_meta(paper.id.as_str(),att.id.as_str()).ok().flatten()
                .is_some_and(|m|m.has_pages && m.fingerprint.eq_ignore_ascii_case(&doc.fingerprint))
        }))
    }

    /// 指纹未命中时依次核验 DOI 和旧版缺指纹附件。
    fn match_imported_document(&self, doc: &PreparedDocument<'_>) -> Option<PaperSnapshot> {
        let active = || self.workspace_ref().papers.iter().filter(|p| p.deleted_at.is_none());
        active().find(|p| !doc.doi.is_empty() && normalize_doi(&p.doi).eq_ignore_ascii_case(&doc.doi))
            .or_else(|| active().find(|p| {
                (doc.doi.is_empty() || p.doi.is_empty() || normalize_doi(&p.doi).eq_ignore_ascii_case(&doc.doi))
                    && p.attachments.iter().any(|att| doc.same_path_without_fingerprint(att))
            })).cloned()
    }

    /// 原文献只补空字段，来源目录取并集，附件按实际指纹追加或修复。
    fn merge_imported_document(
        &mut self, mut paper: PaperSnapshot, doc: PreparedDocument<'_>, folder: Option<&str>, now: i64,
    ) -> Result<DocumentImportResult, String> {
        let before = paper.clone();
        let mut result = DocumentImportResult { matched: 1, filed: usize::from(append_folder(&mut paper, folder)), ..Default::default() };
        let incoming = doc.metadata(&paper.id, now);
        merge_import_into_base(&mut paper, &incoming);
        if let Some(pos) = doc.existing_attachment(&paper) {
            return self.reuse_imported_attachment(paper, before, doc, pos, result, now);
        }
        result.attached = 1;
        self.append_imported_attachment(paper, doc, now, result)
    }

    /// 重导旧附件，必要时修复受管路径并保留原附件标识。
    fn reuse_imported_attachment(
        &mut self, mut paper: PaperSnapshot, before: PaperSnapshot, doc: PreparedDocument<'_>,
        pos: usize, mut result: DocumentImportResult, now: i64,
    ) -> Result<DocumentImportResult, String> {
        let id = paper.id.clone();
        let att = &mut paper.attachments[pos];
        repair_managed_attachment(&self.settings_rt.config_dir, id.as_str(), doc.path, &doc.bytes, &doc.fingerprint, att)?;
        let indexed_att = att.clone();
        if paper != before {
            paper.updated_at = now;
            normalize_paper(&mut paper);
            self.persist_paper(paper)?;
        }
        if matches!(indexed_att.kind.as_str(), "pdf" | "epub") {
            self.ensure_fulltext_loaded();
            let pages = (!doc.inspection.pages.is_empty()).then_some(doc.inspection.pages);
            let indexed = index_attachment_if_missing(self.fulltext.as_ref(), id.as_str(), &indexed_att, pages, now);
            self.record_document_index_result(&mut result, indexed);
        }
        Ok(result)
    }

    /// 新附件受管复制、挂接、提交成功后写入全文索引。
    fn append_imported_attachment(
        &mut self, mut paper: PaperSnapshot, doc: PreparedDocument<'_>, now: i64,
        mut result: DocumentImportResult,
    ) -> Result<DocumentImportResult, String> {
        let id = paper.id.clone();
        let indexed_att = self.stage_document_attachment(&mut paper, &doc, now)?;
        let lookup = (result.added == 1 && doc.kind == "pdf").then(|| {
            let issn = if paper.venue.is_empty() { paper.issn.clone() } else { String::new() };
            (doc.inspection.lookup_title(), issn)
        });
        let need_rank = !paper.venue.trim().is_empty()
            && paper.journal_rank.as_ref().is_none_or(|r| !litboard_integrations::has_journal_rank_data(r));
        self.persist_paper(paper)?;
        if need_rank && !self.integrations.enrich.credentials().journal_api_key.trim().is_empty() {
            self.integrations.enrich.queue_auto_rank_paper(id.clone());
        }
        if let Some((title, issn)) = lookup {
            self.enqueue_pdf_lookup_with_arxiv(&id, &doc.fingerprint, &doc.doi, &doc.arxiv, title.as_deref(), &issn);
        }
        self.ensure_fulltext_loaded();
        let indexed = index_attachment_pages(self.fulltext.as_ref(), id.as_str(), &indexed_att, Some(doc.inspection.pages), now);
        self.record_document_index_result(&mut result, indexed);
        Ok(result)
    }

    /// 复制受管文档、挂接附件并按设置自动重命名。
    fn stage_document_attachment(
        &mut self, paper: &mut PaperSnapshot, doc: &PreparedDocument<'_>, now: i64,
    ) -> Result<AttachmentSnapshot, String> {
        let stored = copy_into_managed_item_dir(
            &self.settings_rt.config_dir, paper.id.as_str(), doc.path, &doc.bytes, &doc.fingerprint,
        ).map_err(|e| format!("复制附件失败：{e}"))?;
        let att = build_attachment_snap(
            format!("att_{now}_{}", self.next_seq()), doc.kind.into(), doc.file_name.clone(), stored, &doc.fingerprint, now,
        );
        insert_attachment_ordered(paper, att.clone());
        if self.settings.auto_rename_on_import {
            apply_auto_rename_if_enabled(paper, att.id.as_str(), &self.settings.pdf_rename_template);
        }
        paper.updated_at = now;
        normalize_paper(paper);
        Ok(paper.attachments.iter().find(|a| a.id == att.id).cloned().unwrap_or(att))
    }

    /// 记录文档索引成功或失败，成功时刷新文献列表。
    fn record_document_index_result(&mut self, result: &mut DocumentImportResult, indexed: Result<bool, String>) {
        match indexed {
            Ok(indexed) => result.indexed = usize::from(indexed),
            Err(err) => {
                result.index_failed = 1;
                self.view.status_banner = Some(format!("文档已保存，全文索引失败：{err}"));
            }
        }
        if result.indexed != 0 { self.rebuild_projection(); }
    }
}

/// 追加尚未归属的目标文件夹并返回是否改变。
fn append_folder(paper: &mut PaperSnapshot, folder_id: Option<&str>) -> bool {
    let Some(folder) = folder_id.filter(|id| !paper.folder_ids.iter().any(|f| f == id)) else { return false };
    paper.folder_ids.push(folder.to_owned());
    true
}
