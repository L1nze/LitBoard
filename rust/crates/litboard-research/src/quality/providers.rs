//! 期刊 API 的固定端点、分批查询、可取消限速和有限重试。

use super::{
    config::{Provider, RankConfig},
    normalize,
    refs::JournalRef,
    rules::Rank,
};
use litboard_net::HttpRequest;
use serde_json::{Value, json};

const BATCH: usize = 20;
#[path = "request.rs"]
mod request;
use request::request_json;
pub(super) use request::{Failure, RequestContext};

#[derive(Default)]
pub(super) struct FetchReport {
    pub rows: Vec<(usize, Rank)>,
    pub warning: Option<&'static str>,
}

/// 查询未缓存期刊；中途渠道失效时保留此前成功的批次供后续筛查。
pub(super) fn fetch(
    provider: Provider,
    config: &RankConfig,
    refs: &[(usize, &JournalRef)],
    ctx: &RequestContext<'_>,
) -> Result<FetchReport, Failure> {
    match provider {
        Provider::SciGreat => fetch_sci(config, refs, ctx),
        Provider::EasyScholar => fetch_easy(config, refs, ctx),
    }
}

/// 分批查询 SciGreat 等级并保留已成功结果。
fn fetch_sci(
    config: &RankConfig,
    refs: &[(usize, &JournalRef)],
    ctx: &RequestContext<'_>,
) -> Result<FetchReport, Failure> {
    let mut report = FetchReport::default();
    for batch in refs.chunks(BATCH) {
        let items: Vec<_> = batch
            .iter()
            .map(|(_, reference)| scigreat_query(reference))
            .collect();
        let request = sci_request(config, &items);
        let payload = match request_json(Provider::SciGreat, request, ctx) {
            Ok(payload) => payload,
            Err(Failure::Rejected(reason)) => {
                report.warning = Some(reason);
                break;
            }
            Err(e) => return Err(e),
        };
        read_sci_batch(&payload, &items, batch, &mut report);
    }
    Ok(report)
}

/// 构造带认证头的 SciGreat 批量评级请求。
fn sci_request(config: &RankConfig, items: &[Value]) -> HttpRequest {
    let mut request = HttpRequest::post_json(
        Provider::SciGreat.endpoint(),
        Value::Array(items.to_vec()).to_string(),
    );
    request.headers.insert(
        "Authorization".into(),
        format!("Bearer {}", Provider::SciGreat.key(config)),
    );
    request
}

/// 按期刊 ISSN 和名称构造评级查询项。
fn scigreat_query(reference: &JournalRef) -> Value {
    let mut item = json!({});
    if !reference.issns.is_empty() {
        item["issn"] = json!(reference.issns);
    }
    if !reference.names.is_empty() {
        item["journal"] = json!(reference.names);
    }
    item
}

/// 有 query 回显时按回显关联，避免批次乱序将错误分区赋给文献。
fn read_sci_batch(
    payload: &Value,
    items: &[Value],
    batch: &[(usize, &JournalRef)],
    report: &mut FetchReport,
) {
    let Some(results) = payload["results"].as_array() else {
        report.warning = Some("响应缺少 results 列表");
        return;
    };
    let slots = sci_slots(results, items, report);
    for ((idx, _), rank) in batch.iter().zip(slots) {
        if let Some(rank) = rank {
            report.rows.push((*idx, rank));
        } else {
            report.warning = Some("响应缺少有效的期刊查询结果");
        }
    }
}

/// 先建立批次位置映射，再按请求顺序归并等级。
fn sci_slots(results: &[Value], items: &[Value], report: &mut FetchReport) -> Vec<Option<Rank>> {
    let mut slots = vec![None; items.len()];
    for (position, result) in results.iter().enumerate() {
        let Some(index) = result_slot(result, items, position, results.len()) else {
            continue;
        };
        if slots[index].is_some() {
            report.warning = Some("返回了重复的期刊查询结果");
            continue;
        }
        if let Some(data) = result.get("data") && (data.is_null() || data.is_object()) {
            slots[index] = Some(normalize::scigreat(data));
        }
    }
    slots
}

/// 通过回显身份或完整批次位置关联评级结果。
fn result_slot(result: &Value, items: &[Value], pos: usize, result_len: usize) -> Option<usize> {
    if let Some(query) = result.get("query").filter(|v| v.is_object()) {
        if let Some(exact) = items.iter().position(|item| item == query) {
            return Some(exact);
        }
        let issns = normalized_values(&query["issn"], super::refs::normalize_issn);
        if !issns.is_empty() {
            return unique_match(items, "issn", &issns, super::refs::normalize_issn);
        }
        let names = normalized_values(&query["journal"], |s| Some(super::refs::normalize_name(s)));
        if !names.is_empty() {
            return unique_match(items, "journal", &names, |s| {
                Some(super::refs::normalize_name(s))
            });
        }
    }
    (result_len == items.len() && pos < items.len()).then_some(pos)
}

/// 对回显中顺序变化或标量写法的 ISSN/刊名，仍按唯一身份关联。
fn normalized_values(value: &Value, normalize: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let values = if let Some(items) = value.as_array() {
        items.iter().filter_map(Value::as_str).collect()
    } else {
        value.as_str().into_iter().collect::<Vec<_>>()
    };
    values
        .into_iter()
        .filter_map(normalize)
        .filter(|s| !s.is_empty())
        .collect()
}

/// 按规范化字段查找唯一匹配的查询项位置。
fn unique_match(
    items: &[Value],
    field: &str,
    query: &[String],
    normalize: impl Fn(&str) -> Option<String> + Copy,
) -> Option<usize> {
    let mut matches = items.iter().enumerate().filter(|(_, item)| {
        normalized_values(&item[field], normalize)
            .iter()
            .any(|v| query.contains(v))
    });
    let (index, _) = matches.next()?;
    matches.next().is_none().then_some(index)
}

/// 200 中缺少评级表示未命中，非对象字段表示响应异常。
fn valid_easy_shape(payload: &Value) -> bool {
    let data = &payload["data"];
    let official = &data["officialRank"];
    [data, official, &official["select"], &official["all"]]
        .iter()
        .all(|value| value.is_null() || value.is_object())
}

/// 构造 EasyScholar 按刊名检索的认证请求。
fn easy_request(config: &RankConfig, name: &str) -> HttpRequest {
    let url = format!(
        "{}?secretKey={}&publicationName={}",
        Provider::EasyScholar.endpoint(),
        crate::discovery_cn::encode_query(Provider::EasyScholar.key(config)),
        crate::discovery_cn::encode_query(name)
    );
    HttpRequest::get(url)
}

/// 按刊名逐项查询 EasyScholar 并记录部分结果。
fn fetch_easy(
    config: &RankConfig,
    refs: &[(usize, &JournalRef)],
    ctx: &RequestContext<'_>,
) -> Result<FetchReport, Failure> {
    let mut report = FetchReport::default();
    for (idx, reference) in refs {
        ctx.cancel.check().map_err(|_| Failure::Cancelled)?;
        let Some(name) = reference.name() else {
            continue;
        };
        let request = easy_request(config, name);
        match request_json(Provider::EasyScholar, request, ctx) {
            Ok(payload) if valid_easy_shape(&payload) => report
                .rows
                .push((*idx, normalize::easyscholar(&payload, name))),
            Ok(_) => {
                report.warning = Some("EasyScholar 等级响应结构无效");
                break;
            }
            Err(Failure::Rejected(reason)) => {
                report.warning = Some(reason);
                break;
            }
            Err(e) => return Err(e),
        }
    }
    Ok(report)
}
