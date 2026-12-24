//! 调研目录选中文献的审批导出与引用键生成。

use super::*;
use litboard_citation::export_bibtex;
use litboard_model::{citation_key_base, parse_creator_name};
use litboard_protocol::PaperSnapshot;
use litboard_research::{ResearchWork, catalog_query::{CatalogSelection, MAX_EXPORT_IDS}};
use std::cmp::Ordering;
use std::collections::BTreeSet;

const MAX_BIB_BYTES: usize = 1_000_000;

/// 按指定顺序导出选中文献并登记会话附件。
pub(super) fn export(db: &SharedResearchDb, store: Option<&SessionStore>, args: &Value, ctx: &ToolExecutionContext<'_>) -> Result<Value, AgentError> {
    check_args(args, &["work_ids", "sort", "cite_key_style"])?;
    let store = store.ok_or_else(|| invalid("当前会话没有可登记附件的存储"))?;
    let ids = selected_ids(args)?;
    let sort = Sort::parse(string_arg(args, "sort")?.unwrap_or("publication_year:desc"))?;
    let style = string_arg(args, "cite_key_style")?.unwrap_or("author_year");
    if !matches!(style, "author_year" | "openalex_id") { return Err(invalid("cite_key_style 只支持 author_year 或 openalex_id")); }
    let reader = reader(db, ctx.cancel)?;
    let mut selected = reader.selection(&ids).map_err(|e| research_error(e, ctx.cancel))?;
    if selected.works.is_empty() { return Err(AgentError::NotFound("选中的 work ID 均不在当前调研库".into())); }
    selected.works.sort_by(|a, b| sort.compare(a,b));
    let (bib, mut receipt) = build_export(selected, style, ids.len(), ctx.cancel)?;
    ctx.cancel.check()?;
    let attachment = store.save_attachment(ctx.session_id, "literature-export.bib", bib.as_bytes(), "application/x-bibtex", "调研目录 BibTeX 导出")?;
    receipt["file"] = json!(attachment.rel_path);
    receipt["attachmentId"] = json!(attachment.id);
    receipt["bytes"] = json!(attachment.size);
    receipt["name"] = json!(attachment.name);
    Ok(receipt)
}

/// 解析导出文献 ID，限制数量并拒绝通配符。
fn selected_ids(args: &Value) -> Result<Vec<String>, AgentError> {
    let value = args.get("work_ids").ok_or_else(|| invalid("必须提供明确的 work_ids"))?;
    let ids = match value {
        Value::String(raw) if raw.len() <= MAX_EXPORT_IDS * 257 => raw.split(',').take(MAX_EXPORT_IDS + 1).map(str::trim).map(str::to_owned).collect::<Vec<_>>(),
        Value::Array(rows) if rows.len() <= MAX_EXPORT_IDS => rows.iter().map(|row| row.as_str().map(str::trim).filter(|id| id.len() <= 256).map(str::to_owned)
            .ok_or_else(|| invalid("work_ids 必须是字符串数组或逗号分隔字符串"))).collect::<Result<Vec<_>,_>>()?,
        _ => return Err(invalid("work_ids 必须是字符串数组或逗号分隔字符串")),
    };
    if ids.is_empty() || ids.len() > MAX_EXPORT_IDS || ids.iter().any(|id| id.is_empty() || id == "*" || id.len() > 256) {
        return Err(invalid("必须明确选择 1–100 个有效 work ID，禁止通配导出"));
    }
    Ok(ids)
}

struct Sort { column: String, descending: bool }
impl Sort {
    /// 解析允许的排序字段及升降序。
    fn parse(raw: &str) -> Result<Self, AgentError> {
        if raw.len() > 64 { return Err(invalid("sort 超过参数长度预算")); }
        let (column, direction) = raw.split_once(':').unwrap_or((raw,"asc"));
        let column = column.trim().to_ascii_lowercase();
        let direction = direction.trim().to_ascii_lowercase();
        if !matches!(column.as_str(), "id" | "title" | "publication_year" | "year" | "publication_date" | "pubdate" | "cited_by_count" | "cited_by" | "source_name" | "is_oa") || !matches!(direction.as_str(), "asc" | "desc") {
            return Err(invalid("sort 仅允许 id/title/publication_year/publication_date/cited_by_count/source_name/is_oa[:asc|desc]"));
        }
        Ok(Self { column, descending: direction == "desc" })
    }
    /// 按指定字段比较文献，同值按 ID 稳定排序。
    fn compare(&self, a: &ResearchWork, b: &ResearchWork) -> Ordering {
        let order = match self.column.as_str() {
            "title" => a.title.cmp(&b.title), "publication_year" | "year" => a.year.cmp(&b.year),
            "publication_date" | "pubdate" => a.pubdate.cmp(&b.pubdate), "cited_by_count" | "cited_by" => a.cited_by.cmp(&b.cited_by),
            "source_name" => a.source_name.cmp(&b.source_name), "is_oa" => a.is_oa.cmp(&b.is_oa), _ => a.id.cmp(&b.id),
        };
        let order = if self.descending { order.reverse() } else { order };
        order.then_with(|| a.id.cmp(&b.id))
    }
}

/// 生成 BibTeX 及引用键回执，检查大小预算。
fn build_export(selection: CatalogSelection, style: &str, requested_count: usize, cancel: &litboard_net::CancelToken) -> Result<(String, Value), AgentError> {
    let mut papers = Vec::new();
    let mut entries = Vec::new();
    let mut used = BTreeSet::new();
    for work in &selection.works {
        cancel.check()?;
        let mut paper = to_paper(work)?;
        paper.key = unique_key(&key_base(work, &paper, style), &mut used);
        entries.push(json!({"workId":work.id,"citeKey":paper.key}));
        papers.push(paper);
    }
    let bib = export_bibtex(&papers);
    if bib.is_empty() || bib.len() > MAX_BIB_BYTES { return Err(invalid("BibTeX 超出文件大小预算，请分批导出")); }
    let resolved: Vec<_> = selection.resolved.iter().map(|(requested, actual)| json!({"requestedId":requested,"workId":actual})).collect();
    let receipt = json!({"ok":true,"count":papers.len(),"requestedCount":requested_count,"distinctRequestedCount":resolved.len()+selection.missing.len(),
        "entries":entries,"resolved":resolved,"missing":selection.missing,"note":"通过 read_session_file 读取已登记 BibTeX，引用键以附件内容为准"});
    // 保存前保证完整回执（包括引用键及重定向）可回到模型端。
    if receipt.to_string().len() > litboard_research::catalog_query::CATALOG_OUTPUT_BYTES - 1000 {
        return Err(invalid("导出身份回执超过输出预算，请减少本次选中文献"));
    }
    Ok((bib, receipt))
}

/// 将调研题录转换为导出所需的书目快照。
fn to_paper(work: &ResearchWork) -> Result<PaperSnapshot, AgentError> {
    let entry_type = entry_type(work);
    let thesis = matches!(entry_type, "phdthesis" | "mastersthesis");
    let authors: Vec<_> = work.authors.iter().map(|a| a.name.clone()).collect();
    let creators: Vec<_> = authors.iter().filter_map(|a| parse_creator_name(a)).collect();
    let url = if !work.oa_url.is_empty() { work.oa_url.clone() } else if !work.doi.is_empty() { format!("https://doi.org/{}", work.doi) } else { work.page_url.clone() };
    let mut paper: PaperSnapshot = serde_json::from_value(json!({"id":work.id,"entryType":entry_type,"title":work.title,
        "authors":authors,"creators":creators,"date":work.pubdate,"year":work.year,"venue":if thesis { "" } else { &work.source_name },
        "doi":work.doi,"url":url,"abstract":work.abstract_text,"language":work.lang}))
        .map_err(|_| invalid("无法转换选中文献的书目字段"))?;
    if thesis && !work.source_name.is_empty() { paper.bibtex_extra.insert("school".into(),work.source_name.clone()); }
    if !work.pubdate.is_empty() && let Some(year) = work.year && work.pubdate != year.to_string() {
        paper.bibtex_extra.insert("year".into(), year.to_string());
    }
    Ok(paper)
}

/// 将文献类型映射为 BibTeX 条目类型。
fn entry_type(work: &ResearchWork) -> &'static str {
    match work.work_type.to_ascii_lowercase().as_str() {
        "article" | "journal-article" | "journalarticle" => "article",
        "conference" | "conference-paper" | "proceedings-article" | "inproceedings" => "inproceedings",
        "book" | "monograph" => "book", "book-chapter" | "booksection" | "incollection" => "incollection",
        "master-thesis" | "mastersthesis" => "mastersthesis", "doctoral-thesis" | "phdthesis" | "thesis" => "phdthesis",
        "dissertation" if work.id.to_ascii_uppercase().starts_with("CNKI:CMFD") => "mastersthesis",
        "dissertation" => "phdthesis", "report" | "techreport" => "techreport", "patent" => "misc", _ => "misc",
    }
}

/// 按样式生成并清理引用键基名。
fn key_base(work: &ResearchWork, paper: &PaperSnapshot, style: &str) -> String {
    let ascii_family = paper.creators.first().is_some_and(|c| c.family.chars().any(|ch| ch.is_ascii_alphanumeric()));
    let base = if style == "author_year" && ascii_family { citation_key_base(paper) } else { work.id.clone() };
    let safe: String = base.chars().filter(|ch| ch.is_ascii_alphanumeric() || "-_:./".contains(*ch)).take(120).collect();
    if safe.is_empty() { "work".into() } else { safe }
}

/// 追加后缀生成忽略大小写的唯一引用键。
fn unique_key(base: &str, used: &mut BTreeSet<String>) -> String {
    for index in 0usize.. {
        let key = if index == 0 { base.to_owned() } else if index <= 26 { format!("{base}{}", char::from(b'a' + index as u8 - 1)) } else { format!("{base}{index}") };
        if used.insert(key.to_ascii_lowercase()) { return key; }
    }
    unreachable!()
}
