//! 中文渠道公开检索参数与源字段映射。
#![forbid(unsafe_code)]
use super::{DiscoverySource, ResearchError, encode_query};
use serde_json::{Value, json};

/// 公开共享记录限定 PubScholar 数据集。
pub(super) fn query_url(source: DiscoverySource, base: &str, query: &str, limit: usize) -> Result<String, ResearchError> {
    let encoded = encode_query(query);
    let url = match source {
        DiscoverySource::PubScholar if base.starts_with("https://api.openaire.eu/") => {
            let key = "openaire____%3A%3A5b0a44e9440d46c9597500f1bbfd2643";
            format!("{base}?search={encoded}&filter=collectedFrom.key%3A{key}&page_size={limit}")
        }
        DiscoverySource::PubScholar => format!("{base}?q={encoded}&pageSize={limit}"),
        DiscoverySource::Cnki if base.starts_with("https://kns.cnki.net/") =>
            super::browser_search(source,query).unwrap_or_default(),
        DiscoverySource::Cnki => format!("{base}?q={encoded}&size={limit}"),
        DiscoverySource::Cqvip => format!("{base}?key={encoded}&pageSize={limit}"),
        DiscoverySource::Wanfang => format!("{base}?q={encoded}&rows={limit}"),
        _ => return Err(ResearchError::InvalidInput("非中文渠道".into())),
    };
    Ok(url)
}

/// 兼容各来源的原生字段。
pub(super) fn fields(source: DiscoverySource, raw: &Value) -> Option<Value> {
    match source {
        DiscoverySource::PubScholar if raw["mainTitle"].is_string() => {
            let id = raw["originalIds"].as_array()?.iter().filter_map(Value::as_str)
                .find_map(|s| s.strip_prefix("pubscholar:"))?;
            let authors = raw["authors"].as_array().into_iter().flatten()
                .filter_map(|a| a["fullName"].as_str()).collect::<Vec<_>>();
            Some(json!({"id":id,"title":raw["mainTitle"],"authors":authors,"year":raw["publicationDate"],
                "journal":raw["container"]["name"],"abstract":raw["descriptions"][0]}))
        }
        DiscoverySource::Wanfang if raw["fields"].is_object() => {
            let fields = &raw["fields"];
            let first = |k: &str| fields[k].get(0).unwrap_or(&fields[k]);
            Some(json!({"id":first("Id"),"title":first("Title"),"doi":first("DOI"),"authors":fields["Creator"],
                "year":first("PublishYear"),"journal":first("PeriodicalTitle"),"abstract":first("Abstract")}))
        }
        DiscoverySource::Cnki if raw["篇名"].is_string() => Some(json!({
            "title":raw["篇名"],"author":raw["作者"],"journal":raw["来源"],"year":raw["发表时间"],"filename":raw["文件名"]})),
        DiscoverySource::Cqvip if raw["titleCn"].is_string() => Some(json!({
            "title":raw["titleCn"],"id":raw["articleId"],"authors":raw["authorNames"],"journal":raw["journalName"],
            "year":raw["publishYear"],"abstract":raw["abstractCn"]})),
        _ => None,
    }
}

/// 验证四个原生响应格式。
#[test]
fn native_fields() {
    use DiscoverySource::*;
    for (source,data) in [
        (PubScholar,json!({"mainTitle":"标题","originalIds":["pubscholar:42"],"authors":[{"fullName":"甲"}]})),
        (Cnki,json!({"篇名":"标题","文件名":"A001"})),
        (Wanfang,json!({"fields":{"Title":["标题"],"Id":"42"}})),
        (Cqvip,json!({"titleCn":"标题","articleId":"42"})),
    ] {
        assert_eq!(super::parse_chinese_record(source,&data).unwrap().title, "标题");
    }
}
