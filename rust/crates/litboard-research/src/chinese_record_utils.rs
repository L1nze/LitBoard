//! 题录字段、日期、期刊编号及安全来源地址的共享解析。
use crate::models::AuthorEntry;
use crate::normalize::{normalize_doi, strip_jats_html};
use serde_json::Value;

/// 从单值或数组提取非空文本及整数值。
pub(crate) fn values(value: &Value) -> Vec<String> {
    let items = value.as_array().map_or(std::slice::from_ref(value), Vec::as_slice);
    items.iter().filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
        .or_else(|| v.as_i64().map(|n| n.to_string()))).collect()
}

/// 按候选字段优先级读取首个非空值。
pub(super) fn first(raw: &Value, names: &[&str]) -> String {
    names.iter().find_map(|name| values(&raw[*name]).into_iter().next()).unwrap_or_default()
}

/// 读取首个可用字段并清除 HTML 标签。
pub(super) fn clean(raw: &Value, names: &[&str]) -> String { strip_jats_html(&first(raw, names)) }

/// 仅从来源实际给出的 ISSN 读取纸本、电子与关联编号。
pub(crate) fn issns(inputs: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out = Vec::new();
    for input in inputs {
        for part in input.split([',', ';', '，', '；', ' ']) {
            let token = part.trim().replace('-', "").to_ascii_uppercase();
            let bytes = token.as_bytes();
            if bytes.len() != 8 || !bytes[..7].iter().all(u8::is_ascii_digit) || !(bytes[7].is_ascii_digit() || bytes[7] == b'X') { continue; }
            let id = format!("{}-{}", &token[..4], &token[4..]);
            if !out.contains(&id) { out.push(id); }
        }
    }
    out
}

/// 从题录兼容字段提取规范化期刊 ISSN。
pub(super) fn field_issns(raw: &Value) -> Vec<String> {
    issns(["issn","ISSN","issns","ISSNs","eissn","eISSN","EISSN","pissn","pISSN","PISSN","issnOnline","issnPrinted","issnLinking","issn-L","ISSN-L","InternationalStandardSerialNumber"]
        .iter().flat_map(|key| values(&raw[*key])))
}

/// 解析兼容作者字段并去重及限量。
pub(super) fn authors(raw: &Value, keys: &[&str]) -> Vec<AuthorEntry> {
    let mut out: Vec<AuthorEntry> = Vec::new();
    for value in keys.iter().filter_map(|k| raw.get(*k)) {
        let names = value.as_array().map_or(std::slice::from_ref(value), Vec::as_slice);
        for name in names {
            let text = name.as_str().map(str::to_owned).unwrap_or_else(|| first(name,&["fullName","name","display_name","authorName","authorCn"]));
            let parts = if value.is_array() || name.is_object() { vec![text.as_str()] } else { text.split([';', '；', '、', ',', '，', '\n']).collect() };
            for part in parts.into_iter().map(str::trim).filter(|s| !s.is_empty() && !matches!(*s,"等"|"…"|"...")) {
                if !out.iter().any(|a| a.name == part) { out.push(AuthorEntry { name: part.into(), orcid: None }); }
            }
        }
        if !out.is_empty() { break; }
    }
    out.truncate(50);
    out
}

/// 日期从来源日期字段读取，缺月份时保留年，不补造完整日期。
pub(crate) fn publication_date(raw: &str) -> (String, Option<i32>) {
    let raw = raw.trim();
    let Some(year) = raw.get(..4).and_then(|s| s.parse::<i32>().ok()).filter(|y| (1000..=9999).contains(y)) else { return (String::new(), None) };
    let mut date = year.to_string();
    if let Some(tail) = raw.get(4..).and_then(|s| s.strip_prefix(['-','/','年'])) {
        let month: String = tail.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(m) = month.parse::<u32>() && (1..=12).contains(&m) {
            date.push_str(&format!("-{m:02}"));
            if let Some(rest) = tail.get(month.len()..).and_then(|s| s.strip_prefix(['-','/','月'])) {
                let day: String = rest.chars().take_while(char::is_ascii_digit).collect();
                if let Ok(d) = day.parse::<u32>() && (1..=31).contains(&d) { date.push_str(&format!("-{d:02}")); }
            }
        }
    }
    (date,Some(year))
}

/// 统一常用中英文语言代码。
pub(super) fn language(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "chi"|"zho"|"chi/zho"|"中文"|"zh-cn" => "zh".into(),
        "eng"|"英文"|"en-us" => "en".into(),
        other => other.into(),
    }
}

/// 保留有效公开 HTTPS 地址，旧官方 HTTP 地址按同一域名升级。
pub(crate) fn safe_url(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\') { return None; }
    let parsed = litboard_net::parse_url(raw).ok()?;
    let host = parsed.host.trim_end_matches('.');
    if !host.contains('.') || [".localhost",".local",".internal"].iter().any(|suffix|host.ends_with(suffix)) { return None; }
    let url = if parsed.scheme == "http" && parsed.port.is_none() && matches!(parsed.host.as_str(), "doi.org"|"dx.doi.org"|"pubscholar.cn"|"kns.cnki.net"|"d.wanfangdata.com.cn"|"qikan.cqvip.com"|"arxiv.org"|"export.arxiv.org"|"www.ncbi.nlm.nih.gov"|"pmc.ncbi.nlm.nih.gov") {
        format!("https://{}{}", parsed.host, parsed.path_and_query)
    } else { raw.to_owned() };
    litboard_net::validate_url(&url, litboard_net::UrlPolicy::PublicHttpsOnly).ok().map(|_| url)
}

/// 解析百分号转义并校验 UTF-8。
pub(super) fn percent_decode(raw: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(raw.len());
    let mut iter = raw.bytes();
    while let Some(b) = iter.next() {
        if b == b'%' {
            let a = (iter.next()? as char).to_digit(16)?;
            let b = (iter.next()? as char).to_digit(16)?;
            bytes.push((a*16+b) as u8);
        } else { bytes.push(b); }
    }
    String::from_utf8(bytes).ok()
}

/// 去除 DOI 地址查询片段并解码规范化编号。
pub(crate) fn doi(raw: &str) -> String {
    let trimmed = raw.trim();
    let original = if trimmed.starts_with("http://") || trimmed.starts_with("https://") { trimmed.split(['?', '#']).next().unwrap_or("") } else { trimmed };
    normalize_doi(&percent_decode(original).unwrap_or_else(|| original.to_owned()))
}

/// 根据明确学位标签判定硕士、博士或未分级。
pub(super) fn degree_type(label: &str) -> &'static str {
    let label = label.to_ascii_lowercase();
    let doctoral = label.contains("博士") || label.contains("doctoral") || label.contains("phd") || label.contains("ph.d");
    let master = label.contains("硕士") || label.contains("master");
    match (master,doctoral && !label.contains("博士后")) { (true,false)=>"master-thesis",(false,true)=>"doctoral-thesis",_=>"dissertation" }
}

/// 未声明学位级别时不能猜测硕士或博士。
pub(super) fn matches_document_type(work_type: &str, requested: Option<&str>) -> bool {
    match requested {
        Some("journal") => matches!(work_type, "article"|"journal-article"),
        Some("master") => work_type == "master-thesis",
        Some("doctoral") => work_type == "doctoral-thesis",
        _ => true,
    }
}
