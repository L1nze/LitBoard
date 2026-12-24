//! 按两种准确身份分批查找，返回真正匹配的文献，允许部分编号未命中。

use super::{
    CancelToken, LiveDiscoveryClient, ResearchError, ResearchWork, Value, filters, invalid,
};
use crate::{discovery_cn::encode_query, normalize_doi, openalex_work_id};
use crate::discovery_live::coverage::FetchedSource;
use std::collections::HashSet;

/// 分别按文献编号和 DOI 分批精确检索。
pub(super) fn search(
    client: &LiveDiscoveryClient,
    args: &Value,
    cancel: &CancelToken,
) -> Result<FetchedSource, ResearchError> {
    let args = filters::object(args)?;
    filters::check_id_fields(args)?;
    let query = filters::text(args, "query")?.unwrap_or_default();
    let identifiers = Identifiers::parse(&query)?;
    let mut fetched = collect(client, "openalex_id", &identifiers.works, |w| &w.id, cancel)?;
    let dois = collect(client, "doi", &identifiers.dois, |w| &w.doi, cancel)?;
    if dois.coverage.pages_scanned.is_some() { fetched.coverage.include(dois.coverage); }
    fetched.works.extend(dois.works);
    Ok(fetched)
}

#[derive(Default)]
struct Identifiers {
    works: Vec<String>,
    dois: Vec<String>,
}

impl Identifiers {
    /// 完整校验后才发出任何请求，重复编号仅保留首次出现。
    fn parse(query: &str) -> Result<Self, ResearchError> {
        let mut result = Self::default();
        let mut seen = HashSet::new();
        for raw in query
            .split(',')
            .map(str::trim)
            .filter(|raw| !raw.is_empty())
        {
            let decoded = percent_decode(raw)?;
            let id = openalex_work_id(&decoded);
            if !id.is_empty() {
                if seen.insert(id.clone()) {
                    result.works.push(id);
                }
                continue;
            }
            let doi = normalize_doi(&decoded);
            if !valid_doi(&doi) {
                return Err(invalid("无效的 OpenAlex 文献 ID 或 DOI"));
            }
            if seen.insert(doi.clone()) {
                result.dois.push(doi);
            }
        }
        if seen.is_empty() {
            return Err(invalid("须提供 OpenAlex 文献 ID 或 DOI"));
        }
        Ok(result)
    }
}

/// 校验 DOI 前缀长度并拒绝非法分隔符。
fn valid_doi(doi: &str) -> bool {
    let Some((registrant, _)) = doi.split_once('/') else {
        return false;
    };
    (7..=12).contains(&registrant.len())
        && !doi.contains([',', '|'])
        && !doi.chars().any(char::is_control)
}

/// 分批按两种字段查找，避免混合编号漏检。
fn collect(
    client: &LiveDiscoveryClient,
    field: &str,
    values: &[String],
    key: fn(&ResearchWork) -> &String,
    cancel: &CancelToken,
) -> Result<FetchedSource, ResearchError> {
    let mut fetched = FetchedSource::default();
    let mut start = 0;
    while start < values.len() {
        let end = batch_end(values, start);
        let batch = &values[start..end];
        let rows = client.filtered_rows(
            &[
                ("per_page", "100".into()),
                ("filter", format!("{field}:{}", batch.join("|"))),
            ],
            cancel,
        )?;
        fetched.works.extend(rows.works.into_iter().filter(|work| batch.contains(key(work))));
        fetched.coverage.include(rows.coverage);
        start = end;
    }
    Ok(fetched)
}

/// 每批最多 100 个，长 DOI 按编码后的 URL 长度进一步切分。
fn batch_end(values: &[String], start: usize) -> usize {
    let mut bytes = 0;
    let mut end = start;
    for value in values[start..].iter().take(100) {
        let size = encode_query(value).len() + 3;
        if end > start && bytes + size > 6000 {
            break;
        }
        bytes += size;
        end += 1;
    }
    end
}

/// 解码有效百分号转义并检查 UTF-8。
fn percent_decode(raw: &str) -> Result<String, ResearchError> {
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(a), Some(b)) = (
                (bytes[index + 1] as char).to_digit(16),
                (bytes[index + 2] as char).to_digit(16),
            )
        {
            decoded.push((a * 16 + b) as u8);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).map_err(|_| invalid("编号的 URL 编码无效"))
}
