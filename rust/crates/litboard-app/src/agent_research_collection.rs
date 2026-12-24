//! 调研文献收藏依据存活身份、规范 DOI 和文件指纹。
use crate::actions_library::now_millis;
use crate::state::AppState;
use litboard_model::{PaperSnapshot, normalize_paper};
use litboard_net::CancelToken;
use litboard_research::{ResearchWork, SharedResearchDb, normalize_doi, openalex_work_id};
use serde_json::{Value, json};
#[path = "research_collection_fields.rs"]
mod fields;

/// 从真实调研库回读并解析旧重定向身份。
pub(crate) fn resolve_agent_work(db: Option<&SharedResearchDb>, id: &str) -> Result<ResearchWork, String> {
    let db = db.ok_or("调研库不可用")?;
    db.with_db(|d| d.get_works(&[id.to_owned()])).map_err(|e| e.to_string())?
        .pop().ok_or_else(|| format!("调研文献不存在：{id}"))
}

impl AppState {
    /// 根据标识读取调研库中的有效文献记录。
    pub(crate) fn agent_research_work(&self, id: &str) -> Result<ResearchWork, String> {
        resolve_agent_work(self.research_db.as_deref(), id)
    }

    /// 缺省或空文件夹参数沿用当前主要文件夹。
    pub(crate) fn agent_target_folder(&self, args: &Value) -> Result<Option<String>, String> {
        let folder = match args.get("folderId") {
            Some(Value::String(id)) if !id.trim().is_empty() => Some(id.trim().to_owned()),
            Some(Value::String(_)) | None | Some(Value::Null) => self.view.selected_folder.clone(),
            _ => return Err("无效文件夹 ID".into()),
        };
        if let Some(id) = &folder { self.validate_agent_folder(id)?; }
        Ok(folder)
    }

    /// 选择可靠身份命中，发现多个主库候选时拒绝自动合并。
    pub(crate) fn prepare_research_paper(&mut self, requested: &str, work: &ResearchWork, folder: Option<&str>, fingerprint: Option<&str>) -> Result<(PaperSnapshot, bool), String> {
        let existing = self.match_research_paper(requested, work, fingerprint)?;
        let mut incoming = self.research_paper(requested, work, folder);
        let is_new = existing.is_none();
        if let Some(mut paper) = existing {
            incoming.id = paper.id.clone();
            litboard_core::merge_import_into_base(&mut paper, &incoming);
            fields::merge_source(&mut paper, incoming);
            normalize_paper(&mut paper);
            return Ok((paper, is_new));
        }
        Ok((incoming, is_new))
    }

    /// 按身份、DOI及指纹匹配主库，拒绝冲突或多重命中。
    fn match_research_paper(&self, requested: &str, work: &ResearchWork, fingerprint: Option<&str>) -> Result<Option<PaperSnapshot>, String> {
        let doi = normalize_doi(&work.doi);
        let keys = fields::external_keys(work);
        let mut found = None;
        for paper in self.workspace_ref().papers.iter().filter(|p| p.deleted_at.is_none()) {
            let paper_doi = normalize_doi(&paper.doi);
            let identity = fields::matches_external(paper, &keys) || self.paper_matches_work(paper, requested, work)?;
            let same_doi = !doi.is_empty() && doi == paper_doi;
            let same_file = fingerprint.is_some_and(|hash| paper.pdf_fingerprint.eq_ignore_ascii_case(hash)
                || paper.attachments.iter().any(|a| a.fingerprint.eq_ignore_ascii_case(hash)));
            if !(identity || same_doi || same_file) { continue; }
            if !doi.is_empty() && !paper_doi.is_empty() && doi != paper_doi { return Err(format!("文献身份与 DOI 冲突：{}", paper.id.as_str())); }
            if found.is_some() { return Err("存在多个可靠身份匹配的主库文献，请先处理重复项".into()); }
            found = Some(paper.clone());
        }
        if found.is_some() { return Ok(found); }
        self.paper_by_registration_alias(work)
    }

    /// 显式标识未命中才使用自动登记时核验的本地别名。
    fn paper_by_registration_alias(&self, work:&ResearchWork) -> Result<Option<PaperSnapshot>,String> {
        let links:std::collections::HashSet<_>=work.extra_ids.iter()
            .filter(|x|x.kind=="litboard").filter_map(|x|x.value.strip_prefix("local:")).collect();
        if links.is_empty() {return Ok(None);}
        let mut papers=self.workspace_ref().papers.iter()
            .filter(|p|p.deleted_at.is_none() && links.contains(p.id.as_str()));
        let Some(p)=papers.next() else {return Ok(None)};
        if papers.next().is_some() {return Err("调研记录对应多篇文献，请先处理重复项".into());}
        let doi=normalize_doi(&p.doi);
        if !doi.is_empty() && !work.doi.is_empty() && doi!=normalize_doi(&work.doi) {
            return Err("已登记的文献与当前 DOI 不一致".into());
        }
        Ok(Some(p.clone()))
    }

    /// 比对本地及调研标识，兼容调研记录重定向。
    fn paper_matches_work(&self, paper: &PaperSnapshot, requested: &str, work: &ResearchWork) -> Result<bool, String> {
        if work.id.strip_prefix("local:") == Some(paper.id.as_str()) { return Ok(true); }
        if paper.id.as_str() == work.id || paper.research_ids.iter().any(|id| id == requested || id == &work.id) { return Ok(true); }
        let oa = openalex_work_id(&paper.openalex_id);
        if !oa.is_empty() && (oa == work.id || work.extra_ids.iter().any(|id| id.kind == "openalex" && openalex_work_id(&id.value) == oa)) { return Ok(true); }
        if let Some(db) = self.research_db.as_ref() {
            for ids in paper.research_ids.chunks(500) {
                let rows = db.with_db(|d| d.get_works(ids)).map_err(|e| e.to_string())?;
                if rows.iter().any(|row| row.id == work.id) { return Ok(true); }
            }
        }
        Ok(false)
    }

    /// 将调研文献转换为带目录归属的主库条目。
    fn research_paper(&mut self, requested: &str, work: &ResearchWork, folder: Option<&str>) -> PaperSnapshot {
        let now = now_millis();
        let id = format!("p_res_{now}_{}", self.next_seq());
        let mut paper: PaperSnapshot = serde_json::from_value(json!({"id":id})).expect("paper");
        paper.title = work.title.clone();
        paper.authors = work.authors.iter().map(|a| a.name.clone()).collect();
        paper.year = work.year.map(i64::from);
        paper.date = work.pubdate.clone();
        paper.venue = work.source_name.clone();
        paper.doi = normalize_doi(&work.doi);
        paper.abstract_text = work.abstract_text.clone();
        paper.url = work.page_url.clone();
        paper.oa_url = work.oa_url.clone();
        paper.language = work.lang.clone();
        paper.citations = (work.cited_by > 0).then_some(work.cited_by);
        paper.issn = work.issns.first().cloned().unwrap_or_default();
        fields::map_source(&mut paper, work, requested);
        if let Some(fid) = folder { paper.folder_ids.push(fid.to_owned()); }
        paper.added_at = now;
        paper.updated_at = now;
        normalize_paper(&mut paper);
        paper
    }

    /// 单篇收纳原子提交，返回实际主库身份与新增/合并状态。
    pub(crate) fn collect_one_work(&mut self, id: &str, folder: Option<&str>, cancel: &CancelToken) -> Result<Value, String> {
        cancel.check().map_err(|e| e.to_string())?;
        self.ensure_agent_write_ready()?;
        let work = self.agent_research_work(id)?;
        let (mut paper, added) = self.prepare_research_paper(id, &work, folder, None)?;
        cancel.check().map_err(|e| e.to_string())?;
        if added || self.agent_paper(paper.id.as_str())? != paper {
            paper.updated_at = now_millis();
            self.persist_paper(paper.clone())?;
        }
        let saved = self.agent_paper(paper.id.as_str())?;
        if !saved.research_ids.contains(&work.id) || folder.is_some_and(|id| !saved.folder_ids.iter().any(|f| f == id)) {
            return Err("未能核验主库收藏回执".into());
        }
        Ok(json!({"ok":true,"workId":work.id,"paperId":saved.id.as_str(),"added":added}))
    }

    /// 逐篇收藏调研文献并汇总新增、合并与失败回执。
    pub(crate) fn collect_work_receipts(&mut self, ids: &[String], folder: Option<&str>, cancel: &CancelToken) -> Value {
        let mut results = Vec::new();
        for id in ids {
            let item = self.collect_one_work(id, folder, cancel).unwrap_or_else(|error| json!({"ok":false,"workId":id,"error":error}));
            results.push(item);
        }
        let added = results.iter().filter(|row| row["added"] == true).count();
        let merged = results.iter().filter(|row| row["ok"] == true && row["added"] == false).count();
        let failed = results.len() - added - merged;
        json!({"ok":failed==0,"added":added,"merged":merged,"items":results,"summary":format!("AI 已新增 {added} 篇、合并 {merged} 篇，失败 {failed} 篇")})
    }

    /// 图节点收藏复用身份和提交逻辑。
    pub(crate) fn collect_research_works_into_library(&mut self, work_ids: &[String], folder_id: Option<&str>) -> Result<usize, String> {
        let args = folder_id.map_or_else(|| json!({}), |id| json!({"folderId":id}));
        let folder = self.agent_target_folder(&args)?;
        let receipt = self.collect_work_receipts(work_ids, folder.as_deref(), &CancelToken::new());
        if receipt["ok"] != true {
            return Err(receipt["items"].as_array().and_then(|rows| rows.iter().find_map(|row| row["error"].as_str())).unwrap_or("收藏失败").into());
        }
        Ok(receipt["added"].as_u64().unwrap_or(0) as usize)
    }
}
