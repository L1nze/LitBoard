//! CSL-JSON 导入/导出与 GB/T 7714 / APA 参考文献格式化（对齐 `js/csljson.js` 与 `docs/architecture.md`）。

use litboard_model::{CreatorSnapshot, PaperSnapshot, WorkspaceSnapshot, normalize_paper, normalize_workspace};
use litboard_types::PaperId;
use serde_json::{Value, json};

/// JSON 导入分流结果：单条或数组 CSL 走追加去重，仅显式含 `papers` 的备份对象可走整库替换。
#[derive(Debug, Clone)]
pub enum JsonImportPayload {
    /// 追加去重导入的文献列表。
    AppendPapers(Vec<PaperSnapshot>),
    /// 整库恢复备份工作区。
    ReplaceWorkspace(WorkspaceSnapshot),
}

/// 解析 CSL-JSON（单条/数组）或 LitBoard 整库 JSON 备份。
pub fn parse_json_import(input: &str) -> Result<JsonImportPayload, String> {
    let val: Value = serde_json::from_str(input).map_err(|e| format!("invalid json: {e}"))?;
    if let Some(arr) = val.as_array() {
        let papers = arr.iter().enumerate().map(|(i, v)| csl_item_to_paper(v, i)).collect();
        return Ok(JsonImportPayload::AppendPapers(papers));
    }
    if val.get("papers").and_then(Value::as_array).is_some() {
        let ws: WorkspaceSnapshot = serde_json::from_value(val).map_err(|e| format!("invalid backup: {e}"))?;
        return Ok(JsonImportPayload::ReplaceWorkspace(normalize_workspace(ws)));
    }
    if val.is_object() {
        return Ok(JsonImportPayload::AppendPapers(vec![csl_item_to_paper(&val, 0)]));
    }
    Err("unsupported JSON import payload".into())
}

/// 提取 CSL 允许的字符串、数字或数组首值。
fn text(value: &Value) -> String {
    let v = value.get(0).unwrap_or(value);
    match v {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.trim().to_owned(),
        _ => String::new(),
    }
}

const TYPES: &[(&str, &str)] = &[
    ("article-journal", "article"), ("article-magazine", "article"), ("paper-conference", "inproceedings"),
    ("book", "book"), ("chapter", "incollection"), ("thesis", "phdthesis"), ("thesis", "mastersthesis"),
    ("report", "report"), ("article-newspaper", "newspaper"), ("webpage", "webpage"),
    ("post", "webpage"), ("post-weblog", "webpage"), ("patent", "patent"),
    ("manuscript", "preprint"), ("article", "preprint"),
];

/// 读入出版和访问日期，保留原有精度。
fn read_date(value: &Value) -> String {
    if let Some(parts) = value.pointer("/date-parts/0").and_then(Value::as_array) {
        let fields = parts.iter().take(3).map(text).collect::<Vec<_>>().join("-");
        return super::ris::parse_date(&fields);
    }
    super::ris::parse_date(&text(&value["raw"]))
}

/// 同时支持机构名与分列姓名。
fn creators(item: &Value, role: &str) -> Vec<CreatorSnapshot> {
    item[role].as_array().into_iter().flatten().filter_map(|a| {
        let creator = CreatorSnapshot {
            creator_type: role.to_string(), family: text(&a["family"]),
            given: text(&a["given"]), name: text(&a["literal"]),
        };
        (!creator.family.is_empty() || !creator.given.is_empty() || !creator.name.is_empty()).then_some(creator)
    }).collect()
}

/// 仅将标识相符的文档快照用于引文渲染。
pub fn embedded_paper(item: &Value, expected_id: &str) -> Option<PaperSnapshot> {
    if item.get("id")?.as_str()? != expected_id || item.get("title")?.as_str()?.trim().is_empty() {
        return None;
    }
    let id = PaperId::new(expected_id).ok()?;
    let mut paper = csl_item_to_paper(item, 0);
    paper.id = id;
    Some(paper)
}

/// 将单条 CSL 对象映射到题录和三类创作者。
fn csl_item_to_paper(item: &Value, seq: usize) -> PaperSnapshot {
    let id = PaperId::new(format!("p_csl_{}", seq + 1)).expect("csl id");
    let mut p: PaperSnapshot = serde_json::from_value(json!({"id": id.as_str()})).expect("base");
    p.key = text(&item["id"]).chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')).take(120).collect();
    p.key_pinned = !p.key.is_empty();
    p.original_type = text(&item["type"]);
    p.entry_type = match TYPES.iter().find(|(ty, _)| *ty == p.original_type) {
        Some((_, ty)) => (*ty).to_owned(),
        None => { p.source_type.clone_from(&p.original_type); "misc".into() }
    };
    p.creators = ["author", "editor", "translator"].iter().flat_map(|role| creators(item, role)).collect();
    p.date = read_date(&item["issued"]);
    p.access_date = read_date(&item["accessed"]);
    p.venue = ["container-title", "event-title", "publisher"].iter().map(|k| text(&item[*k]))
        .find(|s| !s.is_empty()).unwrap_or_default();
    for (field, name) in [
        (&mut p.title, "title"), (&mut p.volume, "volume"), (&mut p.issue, "issue"), (&mut p.pages, "page"),
        (&mut p.publisher, "publisher"), (&mut p.place, "publisher-place"), (&mut p.series, "collection-title"),
        (&mut p.isbn, "ISBN"), (&mut p.issn, "ISSN"), (&mut p.language, "language"), (&mut p.edition, "edition"),
        (&mut p.journal_abbreviation, "container-title-short"),
        (&mut p.doi, "DOI"), (&mut p.url, "URL"), (&mut p.abstract_text, "abstract"),
    ] { *field = text(&item[name]); }
    normalize_paper(&mut p);
    p
}

/// 保留日期精度，按 CSL 规范输出数字数组。
fn add_date(item: &mut Value, key: &str, raw: &str) {
    let parts: Vec<_> = raw.split('-').map_while(|s| s.parse::<u32>().ok()).collect();
    if !parts.is_empty() { item[key] = json!({"date-parts": [parts]}); }
}

/// 按角色导出机构和姓名。
fn add_people(item: &mut Value, p: &PaperSnapshot) {
    for role in ["author", "editor", "translator"] {
        let people: Vec<_> = p.creators.iter().filter(|c| c.creator_type == role).map(|c| {
            if !c.name.is_empty() { json!({"literal": c.name}) } else { json!({"family": c.family, "given": c.given}) }
        }).collect();
        if !people.is_empty() { item[role] = Value::Array(people); }
    }
    if item["author"].is_null() && !p.authors.is_empty() {
        item["author"] = Value::Array(p.authors.iter().map(|name| match name.split_once(',') {
            Some((family, given)) => json!({"family":family.trim(),"given":given.trim()}),
            None => json!({"literal":name}),
        }).collect());
    }
}

/// 将单篇文献转换成 CSL 条目。
pub(crate) fn csl_export(p: &PaperSnapshot) -> Value {
    let ty = TYPES.iter().find(|(ty, kind)| *kind == p.entry_type && *ty == p.original_type)
        .or_else(|| TYPES.iter().find(|(_, kind)| *kind == p.entry_type))
        .map_or(if p.original_type.is_empty() { "article" } else { &p.original_type }, |(ty, _)| *ty);
    let mut item = json!({
        "id": if p.key.is_empty() { p.id.as_str() } else { &p.key }, "type": ty,
        "title": p.title, "volume": p.volume, "issue": p.issue, "page": p.pages,
        "publisher": p.publisher, "language": p.language, "edition": p.edition,
    });
    for (name, value) in [("container-title", &p.venue), ("DOI", &p.doi), ("URL", &p.url),
        ("publisher-place", &p.place), ("collection-title", &p.series), ("abstract", &p.abstract_text),
        ("ISBN", &p.isbn), ("ISSN", &p.issn), ("container-title-short", &p.journal_abbreviation)] {
        if !value.is_empty() { item[name] = json!(value); }
    }
    add_people(&mut item, p);
    let year = p.year.map(|y| y.to_string()).unwrap_or_default();
    add_date(&mut item, "issued", if p.date.is_empty() { &year } else { &p.date });
    add_date(&mut item, "accessed", &p.access_date);
    item
}

/// 导出活动文献的 CSL-JSON 数组。
pub fn export_csl_json(papers: &[PaperSnapshot]) -> String {
    let items: Vec<_> = papers.iter().filter(|p| p.deleted_at.is_none()).map(csl_export).collect();
    serde_json::to_string_pretty(&items).unwrap_or_else(|_| "[]".into())
}

/// 按 GB/T 7714-2015 定制格式输出单条参考文献（依项目约定省略 DOI/URL）。
pub fn format_gbt7714(p: &PaperSnapshot) -> String {
    let authors = if p.authors.is_empty() { "佚名".to_owned() } else { p.authors.join(", ") };
    let mark = match p.entry_type.as_str() {
        "inproceedings" => "[C]",
        "book" => "[M]",
        "phdthesis" | "mastersthesis" => "[D]",
        _ => "[J]",
    };
    let year = p.year.map(|y| y.to_string()).unwrap_or_else(|| "n.d.".into());
    let venue = if p.venue.is_empty() { String::new() } else { format!("{}, ", p.venue) };
    let pages = if p.pages.is_empty() { String::new() } else { format!(": {}", p.pages) };
    format!("{authors}. {}{mark}. {venue}{year}{pages}.", p.title)
}
