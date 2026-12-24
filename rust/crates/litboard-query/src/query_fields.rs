//! 文献字段及跨层级条件的语法校验。

use crate::ast::{CmpOp, ObjectScope, QueryError, QueryExpr};
use crate::text::{date_start, doi_search_value};

/// 只把词首的字段比较符解释为语法，保留 URL、DOI 和引号内比较符。
fn comparison(word: &str) -> Option<(&str, CmpOp, bool, &str)> {
    let end = word.find(|c: char| !c.is_ascii_alphabetic())?;
    if end == 0 {
        return None;
    }
    let tail = &word[end..];
    for (sep, op) in [
        (">=", CmpOp::Ge),
        ("<=", CmpOp::Le),
        (">", CmpOp::Gt),
        ("<", CmpOp::Lt),
        ("=", CmpOp::Eq),
        (":", CmpOp::Eq),
    ] {
        if let Some(value) = tail.strip_prefix(sep) {
            return Some((&word[..end], op, sep == ":", value));
        }
    }
    None
}

/// 解析字段比较条件或普通关键词查询。
pub(super) fn parse_atom(
    word: &str,
    exact: bool,
    scope: Option<ObjectScope>,
) -> Result<QueryExpr, QueryError> {
    if !exact && let Some((key, op, colon, value)) = comparison(word) {
        let key = key.to_ascii_lowercase();
        if let Some(scope) = scope {
            return object_field(scope, &key, op, value);
        }
        if let Some(expr) = special_field(&key, op, colon, value)? {
            return Ok(expr);
        }
        if let Some(field) = normalize_field(&key) {
            return paper_field(field, op, value);
        }
    }
    Ok(QueryExpr::Term {
        value: word.to_owned(),
    })
}

/// 解析存在、状态、目录及非负数量条件。
fn special_field(
    key: &str,
    op: CmpOp,
    colon: bool,
    value: &str,
) -> Result<Option<QueryExpr>, QueryError> {
    let expr = match key {
        "has" | "missing" | "is" | "folder" | "folderid" => flag_field(key, op, value)?,
        "annotations" | "annotation" | "attachments" | "attachment" | "pdfs" | "notes"
            if !colon || key != "notes" =>
        {
            let target = match key {
                "annotation" => "annotations",
                "attachment" => "attachments",
                _ => key,
            };
            let number = value.parse::<i64>().ok().filter(|v| *v >= 0);
            let Some(value) = number.filter(|_| !colon) else {
                return Err(QueryError(format!("数量字段 {key} 需要非负整数比较")));
            };
            QueryExpr::Count {
                target: target.into(),
                op,
                value,
            }
        }
        _ => return Ok(None),
    };
    Ok(Some(expr))
}

/// 校验存在、缺失、状态和目录条件并构造节点。
fn flag_field(key: &str, op: CmpOp, value: &str) -> Result<QueryExpr, QueryError> {
    if op != CmpOp::Eq || value.is_empty() {
        return Err(QueryError(format!("字段 {key} 需要有效匹配值")));
    }
    let target = value.to_ascii_lowercase();
    Ok(match key {
        "has" => QueryExpr::Has { target },
        "missing" => QueryExpr::Missing { target },
        "is" => QueryExpr::Is { state: target },
        "folder" => QueryExpr::Folder { name: value.into() },
        _ => QueryExpr::FolderId { id: value.into() },
    })
}

/// 规范化DOI并校验日期、数值及文本字段条件。
fn paper_field(field: &str, op: CmpOp, raw: &str) -> Result<QueryExpr, QueryError> {
    let value = if field == "doi" {
        doi_search_value(raw)
    } else {
        raw.to_owned()
    };
    if field == "lastread" {
        if date_start(&value).is_none() {
            return Err(QueryError("阅读日期需要 YYYY[-MM[-DD]]".into()));
        }
    } else if matches!(field, "year" | "citations" | "rating") {
        if value.parse::<i64>().is_err() {
            return Err(QueryError(format!("字段 {field} 需要数字")));
        }
    } else if op != CmpOp::Eq || value.is_empty() {
        return Err(QueryError(format!("字段 {field} 需要有效匹配值")));
    }
    Ok(QueryExpr::Field {
        field: field.into(),
        op,
        value,
    })
}

/// 校验对象组字段、页码数值及适用比较符。
fn object_field(
    scope: ObjectScope,
    key: &str,
    op: CmpOp,
    value: &str,
) -> Result<QueryExpr, QueryError> {
    let field = object_field_name(scope, key)?;
    if field == "page" && value.parse::<i64>().is_err() {
        return Err(QueryError("页码需要数字".into()));
    }
    if value.is_empty() || (field != "page" && op != CmpOp::Eq) {
        return Err(QueryError(format!("字段 {field} 需要有效匹配值")));
    }
    Ok(QueryExpr::Field {
        field: field.into(),
        op,
        value: value.into(),
    })
}

/// 按对象类型识别并规范化组内字段别名。
fn object_field_name(scope: ObjectScope, key: &str) -> Result<&str, QueryError> {
    Ok(match (scope, key) {
        (ObjectScope::Annotation, "text" | "quote") | (ObjectScope::Note, "content" | "text") => {
            "text"
        }
        (ObjectScope::Annotation, "comment" | "note") => "comment",
        (ObjectScope::Annotation, "tag" | "tags") => "tags",
        (ObjectScope::Annotation, "color" | "type" | "page")
        | (ObjectScope::Note, "title" | "format") => key,
        (ObjectScope::Attachment, "kind" | "type") => "kind",
        (ObjectScope::Attachment, "name" | "file") => "fileName",
        (ObjectScope::Attachment, "path" | "zotero") => key,
        _ => return Err(QueryError(format!("组内不支持字段 {key}"))),
    })
}

/// 将文献查询字段别名映射为标准字段名。
fn normalize_field(key: &str) -> Option<&str> {
    Some(match key {
        "author" | "authors" => "authors",
        "journal" | "venue" => "venue",
        "tag" | "tags" => "tags",
        "type" | "entrytype" => "entryType",
        "cited" | "citations" => "citations",
        "bibkey" | "key" => "key",
        "note" | "notes" => "notes",
        "sourcetype" => "sourceType",
        "lastread" | "readat" | "lastreadat" => "lastread",
        "title" | "year" | "rating" | "status" | "doi" | "abstract" | "publisher" | "place"
        | "series" => key,
        _ => return None,
    })
}
