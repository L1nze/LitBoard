//! 查询构建器使用的字段、条件行和表达式。

/// 逻辑连接或否定。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum QueryJoin {
    /// 同时满足。
    #[default]
    And,
    /// 任一满足。
    Or,
    /// 排除本条件。
    Not,
}

/// 允许的文献字段、对象组及计数条件。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum QueryField {
    #[default]
    #[doc = "标题。"] Title,
    #[doc = "作者。"] Author,
    #[doc = "年份。"] Year,
    #[doc = "期刊或会议。"] Venue,
    #[doc = "标签。"] Tag,
    #[doc = "阅读状态。"] Status,
    #[doc = "文献类型。"] Type,
    #[doc = "被引次数。"] Citations,
    #[doc = "评分。"] Rating,
    #[doc = "数字对象标识符。"] Doi,
    #[doc = "引用键。"] Key,
    #[doc = "笔记文本。"] Notes,
    #[doc = "摘要。"] Abstract,
    #[doc = "文件夹名称。"] Folder,
    #[doc = "文件夹标识。"] FolderId,
    #[doc = "最近阅读日期。"] LastRead,
    #[doc = "具备条件。"] Flag,
    #[doc = "缺失字段。"] Missing,
    #[doc = "关键词。"] Text,
    #[doc = "批注组。"] Annotation,
    #[doc = "笔记组。"] Note,
    #[doc = "附件组。"] Attachment,
    #[doc = "批注数量。"] Annotations,
    #[doc = "笔记数量。"] NoteCount,
    #[doc = "附件数量。"] Attachments,
    #[doc = "PDF 数量。"] Pdfs,
}

/// 可编辑的单条条件。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct QueryCondRow {
    #[doc = "逻辑连接。"] pub join: QueryJoin,
    #[doc = "条件字段。"] pub field: QueryField,
    #[doc = "比较符。"] pub op: String,
    #[doc = "匹配值或组内条件。"] pub value: String,
}

impl Default for QueryCondRow {
    /// 初始化标题检索条件。
    fn default() -> Self {
        Self { join: QueryJoin::And, field: QueryField::Title, op: ":".into(), value: String::new() }
    }
}

impl QueryField {
    /// 返回文献字段或数量目标名称。
    pub(crate) fn name(self) -> &'static str {
        use QueryField::*;
        match self {
            Title => "title", Author => "author", Year => "year", Venue => "venue",
            Tag => "tag", Status => "status", Type => "type", Citations => "citations",
            Rating => "rating", Doi => "doi", Key => "key", Notes | NoteCount => "notes",
            Abstract => "abstract", Folder => "folder", FolderId => "folderid", LastRead => "lastread",
            Annotations => "annotations", Attachments => "attachments", Pdfs => "pdfs",
            Flag => "has", Missing => "missing", Text => "", Annotation => "ann",
            Note => "note", Attachment => "attachment",
        }
    }

    /// 判断是否使用数值或日期比较符。
    pub(crate) fn comparable(self) -> bool {
        use QueryField::*;
        matches!(self, Year | Citations | Rating | LastRead | Annotations | NoteCount | Attachments | Pdfs)
    }
}

/// 将条件组合成可提交给解析器的表达式。
pub fn build_query_expression(rows: &[QueryCondRow]) -> String {
    let mut out = String::new();
    for row in rows {
        let value = row.value.trim();
        if value.is_empty() { continue; }
        if !out.is_empty() {
            out.push_str(if row.join == QueryJoin::Or { " OR " } else { " AND " });
        }
        if row.join == QueryJoin::Not { out.push('!'); }
        out.push_str(&format_atom(row, value));
    }
    out
}

/// 保留组内语法，对普通值按需加引号。
fn format_atom(row: &QueryCondRow, value: &str) -> String {
    use QueryField::*;
    let field = row.field.name();
    if matches!(row.field, Annotation | Note | Attachment) {
        return format!("{field}({value})");
    }
    let quoted = if value.contains(['(', ')']) || value.chars().any(char::is_whitespace)
        || row.field == Text && (matches!(value, "AND" | "OR" | "NOT") || value.starts_with(['!', '-', '/'])
            || value.contains([':', '<', '>', '=']))
    {
        format!("\"{value}\"")
    } else { value.to_owned() };
    if row.field == Text { return quoted; }
    let op = if row.field.comparable() && matches!(row.op.as_str(), "=" | ">=" | "<=" | ">" | "<") {
        &row.op
    } else { ":" };
    format!("{field}{op}{quoted}")
}
