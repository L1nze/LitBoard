//! 明确白名单字段及 OpenAlex 过滤表达式，参数错误在网络前终止。

use super::{ResearchError, Value, invalid};
use serde_json::Map;

const FILTERS: [(&str, &str, char); 11] = [
    ("author_id", "authorships.author.id", 'A'),
    ("cited_by", "cited_by", 'W'),
    ("cited_by_count", "cited_by_count", 'n'),
    ("cites", "cites", 'W'),
    ("funder_id", "grants.funder", 'F'),
    ("institution_id", "authorships.institutions.id", 'I'),
    ("publication_year", "publication_year", 'n'),
    (
        "publisher_id",
        "primary_location.source.host_organization",
        'P',
    ),
    ("related_to", "related_to", 'W'),
    (
        "source_country_code",
        "primary_location.source.country_code",
        'c',
    ),
    ("source_id", "primary_location.source.id", 'S'),
];
const HOST_FIELDS: [&str; 4] = [
    "journal_rank",
    "fetch_fulltext",
    "fulltext_limit",
    "use_openalex_content_api",
];

pub(super) struct Topic {
    pub query: String,
    pub filter: String,
    pub page: u64,
    per_page: usize,
    sort: &'static str,
}

impl Topic {
    /// 解析主题检索参数及分页、筛选和排序规则。
    pub(super) fn parse(name: &str, args: &Value) -> Result<Self, ResearchError> {
        let args = object(args)?;
        let chinese = name == "search_chinese";
        check_topic_fields(args, chinese)?;
        let query = text(args, "query")?.unwrap_or_default();
        let filter = build_filters(args, chinese)?;
        if chinese && query.replace(',', " ").trim().is_empty() {
            return Err(invalid("中文检索需要非空关键词"));
        }
        if query.is_empty() && filter.is_empty() {
            return Err(invalid("须提供关键词或有效过滤条件"));
        }
        let page = parse_page(args)?;
        let sort = sort_for(&query, &filter);
        let per_page = if name == "search_semantic" { 50 } else { 100 };
        Ok(Self {
            query,
            filter,
            page,
            per_page,
            sort,
        })
    }

    /// 生成主题检索分页、排序和过滤参数。
    pub(super) fn params(&self) -> Vec<(&'static str, String)> {
        let mut params = vec![
            ("per_page", self.per_page.to_string()),
            ("page", self.page.to_string()),
            ("sort", self.sort.into()),
        ];
        if !self.filter.is_empty() {
            params.push(("filter", self.filter.clone()));
        }
        params
    }
}

/// 读取正整数页码，缺省取首页。
fn parse_page(args: &Map<String, Value>) -> Result<u64, ResearchError> {
    match args.get("page") {
        None => Ok(1),
        Some(value) => value
            .as_u64()
            .filter(|n| *n > 0)
            .ok_or_else(|| invalid("page 须为正整数")),
    }
}

/// 依关键词及引文关系选择相关度或被引量排序。
fn sort_for(query: &str, filter: &str) -> &'static str {
    let links = ["cited_by:", "cites:", "related_to:"];
    if query.is_empty()
        || filter
            .split(',')
            .any(|part| links.iter().any(|key| part.starts_with(key)))
    {
        "cited_by_count:desc"
    } else {
        "relevance_score:desc"
    }
}

/// 校验检索参数为 JSON 对象。
pub(super) fn object(args: &Value) -> Result<&Map<String, Value>, ResearchError> {
    args.as_object()
        .ok_or_else(|| invalid("检索参数必须为对象"))
}

/// 读取可缺省的字符串检索字段并去除空白。
pub(super) fn text(
    args: &Map<String, Value>,
    field: &str,
) -> Result<Option<String>, ResearchError> {
    match args.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.trim().to_owned())),
        _ => Err(invalid("query 须为字符串")),
    }
}

/// 限制精确编号检索的可用参数。
pub(super) fn check_id_fields(args: &Map<String, Value>) -> Result<(), ResearchError> {
    if args
        .keys()
        .any(|key| key != "query" && !HOST_FIELDS.contains(&key.as_str()))
    {
        return Err(invalid(
            "search_ids 只接受 query 编号列表，不接受筛选或分页",
        ));
    }
    Ok(())
}

/// 校验主题检索字段和中文筛选范围。
fn check_topic_fields(args: &Map<String, Value>, chinese: bool) -> Result<(), ResearchError> {
    for key in args.keys().map(String::as_str) {
        if matches!(key, "query" | "page") || HOST_FIELDS.contains(&key) {
            continue;
        }
        if chinese && !matches!(key, "publication_year" | "cited_by_count") {
            return Err(invalid("中文检索仅支持年份和被引量过滤"));
        }
        if !FILTERS.iter().any(|(name, _, _)| *name == key) {
            return Err(invalid("不支持的 OpenAlex 检索过滤参数"));
        }
    }
    Ok(())
}

/// 按字段白名单构造规范的 OpenAlex 过滤式。
fn build_filters(args: &Map<String, Value>, chinese: bool) -> Result<String, ResearchError> {
    let mut parts = Vec::new();
    for (field, api, kind) in FILTERS {
        let value = match args.get(field) {
            None if field == "source_country_code" && chinese => "cn".into(),
            None if field == "publication_year" && !chinese => ">2021".into(),
            None | Some(Value::Null) => continue,
            Some(Value::String(value)) => value.trim().to_owned(),
            Some(Value::Number(value)) if kind == 'n' && value.is_u64() => value.to_string(),
            _ => return Err(invalid("OpenAlex 过滤值类型错误")),
        };
        if value.is_empty() {
            continue;
        }
        let normalized = match kind {
            'c' => country(&value)?,
            'n' => numeric(&value)?,
            _ => entity_expression(&value, kind)?,
        };
        parts.push(format!("{api}:{normalized}"));
    }
    Ok(parts.join(","))
}

/// 校验并统一双字母国家代码。
fn country(value: &str) -> Result<String, ResearchError> {
    if value.len() != 2 || !value.bytes().all(|b| b.is_ascii_alphabetic()) {
        return Err(invalid("source_country_code 须为两字母国家代码"));
    }
    Ok(value.to_ascii_lowercase())
}

/// 校验整数、比较值及有序数值范围表达式。
fn numeric(value: &str) -> Result<String, ResearchError> {
    for part in value.split(['|', '+']) {
        let bare = part.strip_prefix(['>', '<', '!']).unwrap_or(part);
        let valid = if let Some((first, last)) = bare.split_once('-') {
            first
                .parse::<u64>()
                .ok()
                .zip(last.parse::<u64>().ok())
                .is_some_and(|(a, b)| a <= b)
        } else {
            bare.parse::<u64>().is_ok()
        };
        if !valid {
            return Err(invalid("年份或被引量过滤须为整数、比较值或有序范围"));
        }
    }
    Ok(value.to_owned())
}

/// 保留 OpenAlex OR/AND/排除语法，限定各实体标识类型。
fn entity_expression(value: &str, kind: char) -> Result<String, ResearchError> {
    let mut normalized = String::new();
    for token in value.split_inclusive(['|', '+']) {
        let bare = token.trim_end_matches(['|', '+']);
        let negated = bare.starts_with('!');
        let id = entity_id(bare.strip_prefix('!').unwrap_or(bare), kind)?;
        if negated {
            normalized.push('!');
        }
        normalized.push_str(&id);
        if let Some(separator) = token.chars().last().filter(|c| matches!(c, '|' | '+')) {
            normalized.push(separator);
        }
    }
    if normalized.ends_with(['|', '+']) {
        return Err(invalid("OpenAlex 实体过滤表达式不完整"));
    }
    Ok(normalized)
}

/// 校验并规范指定类型的 OpenAlex 实体编号。
fn entity_id(value: &str, kind: char) -> Result<String, ResearchError> {
    let upper = value.trim().to_ascii_uppercase();
    let id = upper
        .strip_prefix("HTTPS://OPENALEX.ORG/")
        .or_else(|| upper.strip_prefix("HTTP://OPENALEX.ORG/"))
        .unwrap_or(&upper)
        .trim_end_matches('/');
    if id
        .strip_prefix(kind)
        .is_some_and(|tail| !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()))
    {
        Ok(id.into())
    } else {
        Err(invalid("OpenAlex 实体 ID 类型或格式错误"))
    }
}
