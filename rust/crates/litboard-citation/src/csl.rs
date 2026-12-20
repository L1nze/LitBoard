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

/// 将单条 CSL-JSON 对象转换为规范化 `PaperSnapshot`。
fn csl_item_to_paper(item: &Value, seq: usize) -> PaperSnapshot {
    let id = PaperId::new(format!("p_csl_{}", seq + 1)).expect("csl id");
    let mut p: PaperSnapshot = serde_json::from_value(json!({"id": id.as_str()})).expect("base");
    p.key = item.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
    p.entry_type = match item.get("type").and_then(Value::as_str).unwrap_or("") {
        "paper-conference" => "inproceedings",
        "book" => "book",
        "chapter" => "incollection",
        "thesis" => "phdthesis",
        _ => "article",
    }.to_owned();
    p.title = item.get("title").and_then(Value::as_str).unwrap_or("").to_owned();
    p.venue = item.get("container-title").and_then(Value::as_str).unwrap_or("").to_owned();
    p.doi = item.get("DOI").and_then(Value::as_str).unwrap_or("").to_owned();
    p.url = item.get("URL").and_then(Value::as_str).unwrap_or("").to_owned();
    p.volume = item.get("volume").and_then(Value::as_str).unwrap_or("").to_owned();
    p.issue = item.get("issue").and_then(Value::as_str).unwrap_or("").to_owned();
    p.pages = item.get("page").and_then(Value::as_str).unwrap_or("").to_owned();
    p.abstract_text = item.get("abstract").and_then(Value::as_str).unwrap_or("").to_owned();
    p.year = item.pointer("/issued/date-parts/0/0").and_then(Value::as_i64);
    if let Some(authors) = item.get("author").and_then(Value::as_array) {
        p.creators = authors.iter().map(|a| CreatorSnapshot {
            creator_type: "author".into(),
            family: a.get("family").and_then(Value::as_str).unwrap_or("").to_owned(),
            given: a.get("given").and_then(Value::as_str).unwrap_or("").to_owned(),
            name: a.get("literal").and_then(Value::as_str).unwrap_or("").to_owned(),
        }).collect();
    }
    normalize_paper(&mut p);
    p
}

/// 将文献列表导出为 CSL-JSON 数组字符串。
pub fn export_csl_json(papers: &[PaperSnapshot]) -> String {
    let items: Vec<Value> = papers.iter().filter(|p| p.deleted_at.is_none()).map(|p| {
        let authors: Vec<Value> = p.creators.iter().filter(|c| c.creator_type == "author").map(|c| {
            if !c.name.is_empty() { json!({"literal": c.name}) } else { json!({"family": c.family, "given": c.given}) }
        }).collect();
        let mut obj = json!({
            "id": if p.key.is_empty() { p.id.as_str() } else { &p.key },
            "type": if p.entry_type == "inproceedings" { "paper-conference" } else { "article-journal" },
            "title": p.title,
            "author": authors,
            "container-title": p.venue,
            "DOI": p.doi,
        });
        if let Some(y) = p.year {
            obj["issued"] = json!({"date-parts": [[y]]});
        }
        obj
    }).collect();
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
