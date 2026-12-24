//! 五个只读 MCP 工具的参数描述与续读约定。

use serde_json::{Value, json};

/// 返回全部公开只读工具定义。
pub fn tool_definitions() -> Vec<Value> {
    vec![search_papers(), get_paper(), read_paper_pages(), search_fulltext(), export_bibtex()]
}

/// 定义目录筛选与摘要续页参数。
fn search_papers() -> Value {
    paged(
        "search_papers",
        "按书目关键词、年份和标签查询。按 nextOffset 翻页，summaryTruncated 可通过 get_paper 查看详情。",
        json!({
            "query":{"type":"string"}, "yearFrom":{"type":"integer"}, "yearTo":{"type":"integer"}, "tag":{"type":"string"}
        }),
        &[],
    )
}

/// 定义详情定位与字段续读参数。
fn get_paper() -> Value {
    schema(
        "get_paper",
        "按 ID 或引用键读详情。metadataIssues 标识摘要预览，deferredFields 可按 field 和 nextFromChar 续读。",
        json!({
            "id":{"type":"string"}, "citekey":{"type":"string"}, "field":{"type":"string"}, "fromChar":offset()
        }),
        &[],
    )
}

/// 定义一基页码与字符续读参数。
fn read_paper_pages() -> Value {
    schema(
        "read_paper_pages",
        "读取 PDF 页或 EPUB 章节。页码从 1 开始，按 next 续读并移除截断段尾的附加标记。",
        json!({
            "paperId":{"type":"string"}, "attachmentId":{"type":"string"}, "fromPage":{"type":"integer","minimum":1},
            "toPage":{"type":"integer","minimum":1}, "fromChar":offset()
        }),
        &["paperId"],
    )
}

/// 定义匹配模式及挂载位置续页参数。
fn search_fulltext() -> Value {
    paged(
        "search_fulltext",
        "检索已索引全文，按附件 SHA-256 分组。auto 对 1–2 个英文字母整词匹配。按 nextOffset 和 nextPositionOffset 续读，locations 提供可回读页码。",
        json!({
            "query":{"type":"string"}, "matchMode":{"type":"string","enum":["auto","word","substring"],"default":"auto"},
            "positionOffset":offset()
        }),
        &["query"],
    )
}

/// 定义 BibTeX 导出与续传参数。
fn export_bibtex() -> Value {
    paged(
        "export_bibtex",
        "按 ID 或引用键导出。按 nextOffset 和 nextFromChar 拼接至 complete；超长缺失标识以 missingIndices 返回。",
        json!({
            "ids":{"type":"array","items":{"type":"string"}}, "fromChar":offset()
        }),
        &[],
    )
}

/// 添加通用目录和分组分页参数。
fn paged(name: &str, description: &str, mut properties: Value, required: &[&str]) -> Value {
    properties["cursor"] = json!({"type":"string"});
    properties["offset"] = offset();
    properties["limit"] = json!({"type":"integer","minimum":1,"maximum":100});
    schema(name, description, properties, required)
}

/// 构造非负游标参数。
fn offset() -> Value {
    json!({"type":"integer","minimum":0})
}

/// 包装工具公开的输入 schema。
fn schema(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    let mut input = json!({"type":"object","properties":properties});
    if !required.is_empty() {
        input["required"] = json!(required);
    }
    json!({"name":name, "description":description, "inputSchema":input})
}
