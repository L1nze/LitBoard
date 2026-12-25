//! 可信题名及精确标识匹配，未命中继续查询其它学术服务。
use super::{EnrichCredentials, EnrichHttpClient, EnrichedMetadata, metadata::{field, from_work, combine}, percent_encode};
use litboard_model::PaperSnapshot;
use litboard_research::{ResearchWork, normalize_crossref_work, normalize_openalex_work, normalize_s2_work};
use litboard_model::normalize_doi;
use serde_json::Value;

const S2_FIELDS: &str = "title,authors,year,venue,abstract,externalIds,citationCount,url,journal,openAccessPdf";
type Normalizer = fn(&Value) -> ResearchWork;

/// 读取成功响应中的 JSON。
fn get(client: &dyn EnrichHttpClient, url: &str, headers: &[(&str,&str)]) -> Option<Value> {
    let (200, body) = client.get_text(url, headers).ok()? else { return None };
    serde_json::from_str(&body).ok()
}

/// 题名仅允许规范化一致或九成前缀匹配。
fn title_matches(want: &str, got: &str) -> bool {
    let key = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let (a,b) = (key(want),key(got));
    let (short,long) = (a.chars().count().min(b.chars().count()),a.chars().count().max(b.chars().count()));
    short > 0 && (a == b || ((a.starts_with(&b) || b.starts_with(&a)) && short * 10 >= long * 9))
}

/// 逐条筛选候选，额外核对调用方的标识要求。
fn choose(raw: &Value, list: &str, normalize: Normalizer, source: &str,
    guard: impl Fn(&EnrichedMetadata) -> bool) -> Option<EnrichedMetadata> {
    raw.pointer(list)?.as_array()?.iter().filter_map(|item| {
        let meta = from_work(normalize(item),item,source);
        guard(&meta).then_some(meta)
    }).next()
}

/// 先逐条筛选，再回退到其他来源。
pub(crate) fn lookup_by_title_matching(client: &dyn EnrichHttpClient, title: &str, creds: &EnrichCredentials,
    guard: impl Fn(&EnrichedMetadata) -> bool) -> Result<EnrichedMetadata,String> {
    if title.trim().chars().count() < 8 { return Err("题名过短，无法可靠匹配".into()); }
    let enc = percent_encode(title);
    let cr = format!("https://api.crossref.org/works?query.title={enc}&rows=3");
    let oa = creds.append_openalex_params(&format!("https://api.openalex.org/works?search={enc}&per-page=3"));
    let s2 = format!("https://api.semanticscholar.org/graph/v1/paper/search?query={enc}&limit=3&fields={S2_FIELDS}");
    let s2_headers = creds.s2_headers();
    let providers: [(_,_,Normalizer,_,_);3] = [
        (cr,"/message/items",normalize_crossref_work,"Crossref",&[][..]),
        (oa,"/results",normalize_openalex_work,"OpenAlex",&[][..]),
        (s2,"/data",normalize_s2_work,"Semantic Scholar",s2_headers.as_slice()),
    ];
    for (url,list,normalize,source,headers) in providers {
        if let Some(raw) = get(client,&url,headers)
            && let Some(meta) = choose(&raw,list,normalize,source,|m| title_matches(title,&m.title) && guard(m)) {
            return Ok(meta);
        }
    }
    Err(format!("按标题检索未命中：{title}"))
}

/// 精确 DOI 必须与返回标识一致。
pub(crate) fn lookup_by_doi(client: &dyn EnrichHttpClient, doi: &str, creds: &EnrichCredentials) -> Result<EnrichedMetadata,String> {
    lookup_by_doi_until(client,doi,creds,None)
}

/// DOI 已知时继续寻找尚缺字段。
pub(crate) fn lookup_by_doi_for_paper(client: &dyn EnrichHttpClient, paper: &PaperSnapshot, creds: &EnrichCredentials) -> Result<EnrichedMetadata,String> {
    let doi = normalize_doi(&paper.doi);
    lookup_by_doi_until(client,&doi,creds,Some(paper))
}

/// 逐源合并匹配同一 DOI 的结果。
fn lookup_by_doi_until(client: &dyn EnrichHttpClient, doi: &str, creds: &EnrichCredentials,
    paper: Option<&PaperSnapshot>) -> Result<EnrichedMetadata,String> {
    let enc = percent_encode(doi);
    let cr = format!("https://api.crossref.org/works/{enc}");
    let oa = creds.append_openalex_params(&format!("https://api.openalex.org/works/https://doi.org/{enc}"));
    let s2 = format!("https://api.semanticscholar.org/graph/v1/paper/DOI:{enc}?fields={S2_FIELDS}");
    let s2_headers = creds.s2_headers();
    let providers: [(_,_,Normalizer,_,_);3] = [
        (cr,"/message",normalize_crossref_work,"Crossref",&[][..]),
        (oa,"",normalize_openalex_work,"OpenAlex",&[][..]),
        (s2,"",normalize_s2_work,"Semantic Scholar",s2_headers.as_slice()),
    ];
    let mut combined = None;
    for (url,path,normalize,source,headers) in providers {
        if let Some(raw) = get(client,&url,headers) && let Some(item) = raw.pointer(path) {
            let mut meta = from_work(normalize(item),item,source);
            if !meta.doi.is_empty() && normalize_doi(&meta.doi).eq_ignore_ascii_case(doi) {
                retain_useful_abstract(paper,&mut meta);
                let result = combined.get_or_insert_with(EnrichedMetadata::default);
                combine(result,meta);
                if complete(paper,result) { break; }
            }
        }
    }
    combined.ok_or_else(|| format!("未找到 DOI：{doi}"))
}

/// 剔除无法改善现有摘要的候选。
fn retain_useful_abstract(paper: Option<&PaperSnapshot>, meta: &mut EnrichedMetadata) {
    let Some(paper) = paper else { return };
    if paper.abstract_text.is_empty() { return; }
    let mut trial = paper.clone();
    crate::live_enrich::merge_enriched_into_paper(&mut trial,meta);
    if trial.abstract_text == paper.abstract_text { meta.abstract_text.clear(); }
}

/// 是否已经补齐所需核心字段。
fn complete(paper: Option<&PaperSnapshot>, meta: &EnrichedMetadata) -> bool {
    let Some(paper) = paper else { return true };
    let mut trial = paper.clone();
    crate::live_enrich::merge_enriched_into_paper(&mut trial,meta);
    !crate::live_enrich::needs_metadata_enrich(&trial)
}

/// arXiv 查询优先走 OpenAlex 映射（可直达已发表期刊版）与 Semantic Scholar。
pub(crate) fn lookup_by_arxiv(client: &dyn EnrichHttpClient, arxiv: &str, creds: &EnrichCredentials) -> Result<EnrichedMetadata,String> {
    let enc = percent_encode(arxiv);
    let oa_url = creds.append_openalex_params(&format!("https://api.openalex.org/works/https://doi.org/10.48550/arxiv.{enc}"));
    if let Some(raw) = get(client, &oa_url, &[]) {
        let meta = from_work(normalize_openalex_work(&raw), &raw, "OpenAlex (arXiv)");
        if !meta.title.is_empty() { return Ok(meta); }
    }
    let s2_url = format!("https://api.semanticscholar.org/graph/v1/paper/ARXIV:{enc}?fields={S2_FIELDS}");
    if let Some(raw) = get(client, &s2_url, &creds.s2_headers())
        && raw.pointer("/externalIds/ArXiv").and_then(Value::as_str).is_some_and(|id| id == arxiv)
    {
        let meta = from_work(normalize_s2_work(&raw), &raw, "Semantic Scholar (arXiv)");
        if !meta.title.is_empty() { return Ok(meta); }
    }
    lookup_by_doi(client, &format!("10.48550/arxiv.{arxiv}"), creds)
}

/// 识别 ISBN-10 和 ISBN-13。
pub(super) fn detect_isbn(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    let s = lower.strip_prefix("isbn").unwrap_or(&lower).trim_start_matches([':', ' ']);
    let id: String = s.chars().filter(|c| *c != '-' && !c.is_whitespace()).collect();
    let valid = id.len() == 10 && id.bytes().take(9).all(|b| b.is_ascii_digit())
        && id.bytes().last().is_some_and(|b| b == b'x' || b.is_ascii_digit())
        || id.len() == 13 && (id.starts_with("978") || id.starts_with("979")) && id.bytes().all(|b| b.is_ascii_digit());
    valid.then(|| id.to_ascii_uppercase())
}

/// 识别带前缀或七至九位 PMID。
pub(super) fn detect_pmid(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    let (s,min) = lower.strip_prefix("pmid").map_or((lower.as_str(),7),|v| (v.trim_start_matches([':', ' ']),1));
    ((min..=9).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.to_owned())
}

/// 提取日期中明确的四位年份。
fn year(raw: &str) -> Option<i64> {
    raw.split(|c: char| !c.is_ascii_digit()).find(|s| s.len()==4).and_then(|s| s.parse().ok())
}

/// 从来源的作者列表提取名称。
fn authors(raw: &Value) -> Vec<String> {
    raw["authors"].as_array().into_iter().flatten().map(|a| field(a,&["/name"])).filter(|s| !s.is_empty()).collect()
}

/// 仅返回请求 PMID 对应的记录。
pub(super) fn lookup_by_pmid(client: &dyn EnrichHttpClient, id: &str) -> Result<EnrichedMetadata,String> {
    let url = format!("https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esummary.fcgi?db=pubmed&retmode=json&id={id}");
    let raw = get(client,&url,&[]).unwrap_or_default();
    let rec = &raw["result"][id];
    let title = field(rec,&["/title"]);
    if title.is_empty() || rec.get("error").is_some() || rec.get("uid").and_then(Value::as_str).is_some_and(|v| v != id) {
        return Err(format!("未找到 PMID：{id}"));
    }
    let doi = rec["articleids"].as_array().into_iter().flatten().find(|v| v["idtype"] == "doi")
        .map(|v| field(v,&["/value"])).unwrap_or_default();
    Ok(EnrichedMetadata { title: title.trim_end_matches('.').into(), authors: authors(rec),
        year: year(&field(rec,&["/pubdate"])), venue: field(rec,&["/fulljournalname"]), doi,
        volume: field(rec,&["/volume"]), issue: field(rec,&["/issue"]), pages: field(rec,&["/pages"]),
        issn: field(rec,&["/issn","/essn"]), source: "PubMed".into(), ..Default::default() })
}

/// 仅返回请求 ISBN 对应的书籍。
pub(super) fn lookup_by_isbn(client: &dyn EnrichHttpClient, id: &str) -> Result<EnrichedMetadata,String> {
    let key = format!("ISBN:{id}");
    let url = format!("https://openlibrary.org/api/books?bibkeys={key}&format=json&jscmd=data");
    let raw = get(client,&url,&[]).unwrap_or_default();
    let rec = &raw[key.as_str()];
    let mut title = field(rec,&["/title"]);
    if title.is_empty() { return Err(format!("未找到 ISBN：{id}")); }
    let subtitle = field(rec,&["/subtitle"]);
    if !subtitle.is_empty() { title.push_str(&format!(": {subtitle}")); }
    Ok(EnrichedMetadata { title, authors: authors(rec), year: year(&field(rec,&["/publish_date"])),
        publisher: field(rec,&["/publishers/0/name"]), isbn: id.into(), url: field(rec,&["/url"]),
        source: "OpenLibrary".into(), ..Default::default() })
}
