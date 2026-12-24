//! 中文公共题录及回环兼容载荷：分库身份、文献类型与摘要/片段。
use super::{pubscholar, utils, wanfang};
use crate::discovery::{DiscoverySource, normalize_chinese_work};
use crate::models::ResearchWork;
use crate::normalize::normalize_chinese_id;
use serde_json::Value;

/// 按中文来源及载荷格式分派题录解析。
pub(super) fn record(source: DiscoverySource, raw: &Value) -> Option<ResearchWork> {
    match source {
        DiscoverySource::PubScholar if raw.get("mainTitle").is_some() => pubscholar::record(raw),
        DiscoverySource::Wanfang if raw.get("fields").is_some() && (raw.get("resourceType").is_some() || raw.get("resource_type").is_some()) => wanfang::record(raw),
        _ => generic(source, raw),
    }
}

/// 将通用中文题录字段转换为规范调研记录。
fn generic(source: DiscoverySource, raw: &Value) -> Option<ResearchWork> {
    let fields = raw.get("fields").filter(|f| f.is_object()).unwrap_or(raw);
    let title = utils::clean(fields,&["title","Title","articleTitle","篇名","titleCn","题名"]);
    if title.is_empty() { return None; }
    let id = native_id(source, raw, fields);
    let label = utils::first(fields,&["workType","type","documentType","degree","degreeName","degreeLevel","Degree","DegreeType","DegreeName","DegreeLevel","resourceType","文献类型","学位","essayType"]);
    let mut kind = work_type(source,&id,&label);
    if kind.is_empty() && !utils::first(fields,&["journal","journalName","PeriodicalTitle"]).is_empty() { kind = "article"; }
    let (abstract_text,snippet) = abstract_and_snippet(fields);
    let (pubdate,year) = utils::publication_date(&utils::first(fields,&["pubdate","date","publishDate","publicationDate","PublishDate","发表时间","年份","year","pubYear","publishYear","PublishYear"]));
    let url = utils::first(fields,&["pageUrl","url","landingUrl","detailUrl"]);
    let page_url = landing(source,&id,&url,&utils::first(fields,&["filename","fileName","文件名"]));
    let work = ResearchWork { title, doi:utils::doi(&utils::first(fields,&["doi","DOI"])), pubdate, year, work_type:kind.into(),
        authors:utils::authors(fields,&["authors","author","authorNames","作者","Creator"]),
        source_name:utils::clean(fields,&["sourceName","journal","source","venue","journalName","来源","期刊名称","PeriodicalTitle","OriginalOrganization","MeetingTitle"]),
        abstract_text, snippet, page_url, issns:utils::field_issns(fields), lang:utils::language(&utils::first(fields,&["language","lang","Language"])),
        cited_by:utils::first(fields,&["citedBy","citations","citedCount","CitedCount"]).parse::<i64>().unwrap_or(0).max(0),
        keywords:utils::values(&fields["keywords"]), ..Default::default() };
    Some(normalize_chinese_work(source,&id,work))
}

/// 区分完整摘要与明确截断的摘要片段。
fn abstract_and_snippet(raw: &Value) -> (String,String) {
    let mut abstract_text = utils::clean(raw,&["fullAbstract","abstract_text","abstract","abstractCn","Abstract"]);
    let mut snippet = utils::clean(raw,&["snippet","abstractSnippet","abstractPreview","preview","summary","摘要片段"]);
    if raw["isFullAbstract"] == false || raw["abstractTruncated"] == true || raw["abstractIsSnippet"] == true {
        if snippet.is_empty() { snippet = abstract_text.clone(); }
        abstract_text.clear();
    }
    (abstract_text,snippet)
}

/// 提取并规范化各中文来源的原生编号。
fn native_id(source: DiscoverySource, raw: &Value, fields: &Value) -> String {
    let explicitly = match source {
        DiscoverySource::Cnki => cnki_id(fields),
        DiscoverySource::Wanfang => wanfang_id(raw, fields),
        DiscoverySource::Cqvip => utils::first(fields,&["cqvipId","articleId","id","gch"]),
        DiscoverySource::PubScholar => utils::first(fields,&["pubscholarId","id"]),
        _ => String::new(),
    };
    let normalized = normalize_chinese_id(source.as_str(),&explicitly);
    if normalized.is_empty() && source == DiscoverySource::Cnki {
        let url = utils::first(fields,&["pageUrl","url","detailUrl"]);
        return cnki_url_id(&url);
    }
    normalized
}

/// 从知网库代码及文件名解析原生编号。
fn cnki_id(raw: &Value) -> String {
    let db = utils::first(raw,&["dbname","dbcode","dbName","dbCode","数据库"]);
    let filename = utils::first(raw,&["filename","fileName","文件名"]);
    if !db.is_empty() && !filename.is_empty() { return cnki_stamp(&db,&filename); }
    let id = utils::first(raw,&["cnkiId","id","filename","文件名"]);
    let bare = id.strip_prefix("cnki:").unwrap_or(&id);
    if let Some((db,file)) = bare.split_once('.') { return cnki_stamp(db,file); }
    String::new()
}

/// 校验知网分库代码并组合规范文献编号。
pub(super) fn cnki_stamp(db: &str, filename: &str) -> String {
    let code = db.chars().take(4).collect::<String>().to_ascii_uppercase();
    if !matches!(code.as_str(),"CJFQ"|"CJFD"|"CJFN"|"CJFT"|"CMFD"|"CDFD"|"CDMD"|"CAPJ"|"CCJD"|"CPFD"|"IPFD"|"CIPD"|"CCND"|"CJTL"|"ZHYX"|"SCPD"|"SCSF"|"SNAD") { return String::new(); }
    let tail = db.get(4..).unwrap_or("").to_ascii_uppercase();
    if !tail.is_empty() && !tail.bytes().all(|b|b.is_ascii_digit()) && !matches!(tail.as_str(),"TOTAL"|"AUTO") && !tail.strip_prefix("LAST").is_some_and(|s|!s.is_empty() && s.bytes().all(|b|b.is_ascii_digit())) { return String::new(); }
    normalize_chinese_id("cnki",&format!("{code}.{filename}"))
}

/// 从合法知网详情页解析唯一库代码和文件名。
pub(super) fn cnki_url_id(url: &str) -> String {
    let Ok(parsed) = litboard_net::parse_url(url) else { return String::new() };
    if !matches!(parsed.host.as_str(),"kns.cnki.net"|"kns8.cnki.net"|"kns8s.cnki.net"|"oversea.cnki.net") || parsed.port.is_some() { return String::new(); }
    if !matches!(parsed.path_lower().as_str(),"/kcms/detail/detail.aspx"|"/kcms2/detail/detail.aspx"|"/kcms2/article/abstract"|"/kcms/article/abstract") { return String::new(); }
    let query = parsed.path_and_query.split_once('?').map_or("",|(_,q)|q.split('#').next().unwrap_or(""));
    let mut db = None;
    let mut file = None;
    for (name,value) in query.split('&').filter_map(|part|part.split_once('=')) {
        let slot = if name.eq_ignore_ascii_case("filename") { &mut file }
            else if name.eq_ignore_ascii_case("dbcode") || name.eq_ignore_ascii_case("dbname") { &mut db }
            else { continue; };
        if slot.is_some() { return String::new(); }
        *slot = utils::percent_decode(value);
    }
    cnki_stamp(db.as_deref().unwrap_or(""),file.as_deref().unwrap_or(""))
}

/// 提取万方编号并按资源类别补充分库前缀。
fn wanfang_id(raw: &Value, fields: &Value) -> String {
    let mut id = utils::first(fields,&["wanfangId","id","Id","articleId","gch"]);
    if id.is_empty() { id = utils::first(raw,&["id","wanfangId"]); }
    if !normalize_chinese_id("wanfang",&id).is_empty() { return id; }
    let kind = utils::first(raw,&["resourceType","resource_type","kind","type"]).to_ascii_lowercase();
    if matches!(kind.as_str(),"periodical"|"thesis"|"conference") { return format!("{kind}_{id}"); }
    String::new()
}

/// 依据来源编号及文献标签判定题录类别。
fn work_type(source: DiscoverySource, id: &str, label: &str) -> &'static str {
    let lower = label.to_ascii_lowercase();
    if source == DiscoverySource::Cnki {
        if id.starts_with("CMFD.") { return "master-thesis"; }
        if id.starts_with("CDFD.") { return "doctoral-thesis"; }
        if id.starts_with("CDMD.") && label.is_empty() { return "dissertation"; }
        if id.starts_with("CCND.") { return "newspaper-article"; }
        if ["CPFD.","IPFD.","CIPD."].iter().any(|p|id.starts_with(p)) { return "proceedings-article"; }
    }
    let degree = utils::degree_type(label);
    if degree != "dissertation" { return degree; }
    if lower.contains("学位") || lower.contains("thesis") || lower.contains("dissertation") || id.starts_with("thesis_") { return "dissertation"; }
    if lower.contains("会议") || lower.contains("conference") || id.starts_with("conference_") || id.starts_with("nstlhy_") { return "proceedings-article"; }
    if lower.contains("报纸") || lower.contains("newspaper") { return "newspaper-article"; }
    if lower.contains("期刊") || matches!(lower.as_str(),"article"|"journal"|"journal-article"|"periodical") || id.starts_with("periodical_") || id.starts_with("nstlqk_") || source == DiscoverySource::PubScholar || source == DiscoverySource::Cqvip { return "article"; }
    if source == DiscoverySource::Cnki && (id.starts_with("CJF") || id.starts_with("CAPJ.")) { return "article"; }
    ""
}

/// 生成原生详情地址或保留安全文献链接。
fn landing(source: DiscoverySource, id: &str, raw: &str, filename: &str) -> String {
    if !id.is_empty() {
        match source {
            DiscoverySource::Cnki if let Some((db,file)) = id.split_once('.') => {
                let nh = matches!(db,"CMFD"|"CDFD"|"CDMD") && (filename.to_ascii_lowercase().ends_with(".nh") || raw.to_ascii_lowercase().contains(".nh"));
                let suffix = if nh { ".nh" } else { "" };
                return format!("https://kns.cnki.net/kcms/detail/detail.aspx?dbcode={db}&filename={file}{suffix}");
            }
            DiscoverySource::Wanfang if let Some((kind,file)) = id.split_once('_') => {
                if !file.contains('%') { return format!("https://d.wanfangdata.com.cn/{kind}/{}",super::encode_query(file)); }
            }
            DiscoverySource::Cqvip => return format!("https://qikan.cqvip.com/Qikan/Article/Detail?id={id}"),
            _ => {}
        }
    }
    let url = utils::safe_url(raw).unwrap_or_default();
    if litboard_net::parse_url(&url).ok().is_some_and(|u| matches!(u.host.as_str(),"kns.cnki.net"|"s.wanfangdata.com.cn"|"qikan.cqvip.com"|"pubscholar.cn") && (u.path_lower().contains("search") || u.path_lower()=="/" || u.path_lower()=="/paper")) { String::new() } else { url }
}

/// 验证维普原生与万方旧载荷保留书目字段。
#[test]
fn native_cqvip_and_legacy_wanfang_metadata() {
    use serde_json::json;
    let vip=record(DiscoverySource::Cqvip,&json!({"titleCn":"维普论文","articleId":"A42","authorNames":["王明"],"journalName":"期刊","publishYear":2024,"abstractCn":"完整摘要","ISSN":"1000-1234"})).unwrap();
    assert_eq!(vip.work_type,"article");assert_eq!(vip.year,Some(2024));assert_eq!(vip.issns,["1000-1234"]);
    assert_eq!(vip.abstract_text,"完整摘要");assert_eq!(vip.extra_ids[0].value,"A42");
    assert_eq!(vip.page_url,"https://qikan.cqvip.com/Qikan/Article/Detail?id=A42");
    let fallback=record(DiscoverySource::Wanfang,&json!({"fields":{"Title":["旧题录"],"Id":"periodical_ABC","Creator":["王明"],"PublishYear":"2023","PeriodicalTitle":"期刊","Abstract":"摘要"}})).unwrap();
    assert_eq!(fallback.work_type,"article");assert_eq!(fallback.extra_ids[0].value,"periodical_ABC");assert_eq!(fallback.abstract_text,"摘要");
}
