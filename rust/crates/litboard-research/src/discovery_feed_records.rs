//! 三种恢复来源的原生身份、摘要和可访问链接归一化。
use super::xml::Node;
use crate::discovery_cn::{source_issns, source_url};
use crate::error::ResearchError;
use crate::models::{AuthorEntry, EvidenceProviders, ExtId, ResearchWork};
use crate::normalize::{normalize_doi, strip_jats_html};
use serde_json::Value;

/// arXiv 官方 Atom ID 去除版本号，保持跨版本标识稳定。
fn arxiv_id(raw: &str) -> String {
    let raw = raw.trim().split(['?', '#']).next().unwrap_or("");
    if raw.contains("://") {
        let Ok(parsed) = litboard_net::parse_url(raw) else { return String::new() };
        if !matches!(parsed.host.as_str(), "arxiv.org"|"www.arxiv.org"|"export.arxiv.org") || parsed.port.is_some() { return String::new(); }
    }
    let raw = raw.split_once("/abs/").or_else(|| raw.split_once("/pdf/")).map_or(raw, |(_, id)| id);
    let raw = raw.trim_end_matches(".pdf");
    let id = raw.rsplit_once('v').filter(|(_, version)| !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit()))
        .map_or(raw, |(base, _)| base);
    let valid = id.split_once('.').is_some_and(|(a,b)| a.len() == 4 && matches!(b.len(),4|5) && a.bytes().all(|c| c.is_ascii_digit()) && b.bytes().all(|c| c.is_ascii_digit()))
        || id.split_once('/').is_some_and(|(a,b)| !a.is_empty() && a.bytes().all(|c| c.is_ascii_alphabetic() || c == b'-' || c == b'.') && b.len() == 7 && b.bytes().all(|c| c.is_ascii_digit()));
    if valid { id.to_owned() } else { String::new() }
}

/// 解析 arXiv 元数据、错误条目和版本 PDF 链接。
pub(super) fn arxiv_row(entry: &Node) -> Result<Option<ResearchWork>, ResearchError> {
    let raw_id = entry.value(&["id"]);
    let title = entry.value(&["title"]);
    let id = arxiv_id(&raw_id);
    if raw_id.contains("/api/errors") || id.is_empty() && title.to_ascii_lowercase().contains("error") {
        return Err(ResearchError::InvalidInput(format!("arXiv 查询失败：{}", entry.value(&["summary"]))));
    }
    if id.is_empty() || title.is_empty() { return Ok(None); }
    let authors = entry.children("author").map(|a| author(a.value(&["name"]))).filter(|a| !a.name.is_empty()).take(50).collect();
    let abstract_text = entry.value(&["summary"]);
    let date = entry.value(&["published"]);
    Ok(Some(ResearchWork {
        title, doi: normalize_doi(&entry.value(&["doi"])), year: year_of(&date), pubdate: date.chars().take(10).collect(),
        source_name: nonempty(entry.value(&["journal_ref"]),"arXiv".into()), work_type: "preprint".into(), authors,
        lang: nonempty(entry.attr("xml:lang").into(),entry.value(&["language"])),
        page_url: format!("https://arxiv.org/abs/{id}"), oa_url: arxiv_pdf(entry, &id), is_oa: true,
        evidence_providers: provenance("arxiv", &abstract_text), abstract_text,
        extra_ids: vec![ExtId { kind: "arxiv".into(), value: id }], ..Default::default()
    }))
}

/// 只接受同一 arXiv 条目的官方 PDF 链接。
fn arxiv_pdf(entry: &Node, id: &str) -> String {
    entry.children("link").filter(|link| link.attr("type") == "application/pdf" || link.attr("title") == "pdf")
        .find_map(|link| {
            let raw = link.attr("href");
            let version = ["https://arxiv.org/pdf/", "http://arxiv.org/pdf/", "https://export.arxiv.org/pdf/", "http://export.arxiv.org/pdf/", "https://www.arxiv.org/pdf/", "http://www.arxiv.org/pdf/"]
                .iter().find_map(|prefix| raw.strip_prefix(prefix))?;
            let version = version.split(['?', '#']).next()?;
            (arxiv_id(version) == id).then(|| format!("https://arxiv.org/pdf/{version}"))
        }).unwrap_or_else(|| format!("https://arxiv.org/pdf/{id}"))
}

/// 提取 PubMed PMID、本文 DOI 与结构化摘要。
pub(super) fn pubmed_row(record: &Node, from: Option<i32>, to: Option<i32>) -> Option<ResearchWork> {
    let book = record.name == "PubmedBookArticle";
    let citation = record.child(if book { "BookDocument" } else { "MedlineCitation" })?;
    let article = if book { citation } else { citation.child("Article")? };
    let id = citation.value(&["PMID"]);
    let title = nonempty(article.value(&["ArticleTitle"]),nonempty(article.value(&["Book", "BookTitle"]),article.value(&["VernacularTitle"])));
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) || title.is_empty() { return None; }
    let date = pubmed_date(article, from, to);
    let abstract_text = med_abstract(article);
    let doi = pubmed_doi(record, article, book);
    let extra_ids = pubmed_ids(record,citation,book,id.clone());
    Some(ResearchWork {
        title, doi, year: year_of(&date), pubdate: date, work_type: med_type(article,book).into(),
        source_name: nonempty(article.value(&["Journal", "Title"]), nonempty(article.value(&["Journal","ISOAbbreviation"]),article.value(&["Book", "BookTitle"]))),
        issns: med_issns(article,citation), page_url: format!("https://pubmed.ncbi.nlm.nih.gov/{id}/"),
        lang: article.value(&["Language"]), authors: med_authors(article),
        evidence_providers: provenance("pubmed", &abstract_text), abstract_text,
        extra_ids, ..Default::default()
    })
}

/// 读取期刊或文章日期及月份缩写。
fn pubmed_date(article: &Node, from: Option<i32>, to: Option<i32>) -> String {
    let dates: Vec<_> = article.children("ArticleDate").chain(article.path(&["Journal", "JournalIssue", "PubDate"]))
        .chain(article.path(&["Book", "PubDate"])).map(med_date).filter(|s| !s.is_empty()).collect();
    dates.iter().find(|date| year_of(date).is_some_and(|year| from.is_none_or(|y|year>=y) && to.is_none_or(|y|year<=y)))
        .or_else(|| dates.first()).cloned().unwrap_or_default()
}

/// 解析医学题录日期并兼容月份缩写。
fn med_date(date: &Node) -> String {
    let raw = nonempty(date.value(&["Year"]), date.value(&["MedlineDate"]));
    let Some(year) = year_of(&raw) else { return String::new() };
    let month = date.value(&["Month"]);
    let months = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let month = month.parse::<usize>().ok().or_else(|| months.iter().position(|m| month.to_ascii_lowercase().starts_with(m)).map(|i| i + 1));
    let Some(month) = month.filter(|m| (1..=12).contains(m)) else { return year.to_string() };
    match date.value(&["Day"]).parse::<u32>().ok().filter(|d| (1..=31).contains(d)) {
        Some(day) => format!("{year:04}-{month:02}-{day:02}"),
        None => format!("{year:04}-{month:02}"),
    }
}

/// 仅采用本文 DOI，避免引用文献串入。
fn pubmed_doi(record: &Node, article: &Node, book: bool) -> String {
    let data = if book { "PubmedBookData" } else { "PubmedData" };
    let article_doi = record.path(&[data, "ArticleIdList"]).or_else(|| article.child("ArticleIdList"))
        .and_then(|ids| ids.children("ArticleId").find(|id| id.attr("IdType") == "doi"));
    let location_doi = article.children("ELocationID").find(|id| id.attr("EIdType") == "doi" && id.attr("ValidYN") != "N");
    normalize_doi(&article_doi.or(location_doi).map(Node::text).unwrap_or_default())
}

/// PMC 归档号是公有文章入口，不据此声称已获得开放许可或 PDF。
fn pubmed_ids(record: &Node, citation: &Node, book: bool, pmid: String) -> Vec<ExtId> {
    let mut ids = vec![ExtId {kind:"pmid".into(),value:pmid}];
    let data = if book { "PubmedBookData" } else { "PubmedData" };
    let pmcid = record.path(&[data,"ArticleIdList"]).or_else(|| citation.child("ArticleIdList"))
        .into_iter().flat_map(|list|list.children("ArticleId")).filter(|id|id.attr("IdType").eq_ignore_ascii_case("pmc"))
        .map(|id|id.text().to_ascii_uppercase()).find(|id|id.strip_prefix("PMC").is_some_and(|s|!s.is_empty() && s.bytes().all(|b|b.is_ascii_digit())));
    if let Some(pmcid) = pmcid {
        let url = format!("https://pmc.ncbi.nlm.nih.gov/articles/{pmcid}/");
        ids.push(ExtId {kind:"pmcid".into(),value:pmcid});
        ids.push(ExtId {kind:"pmc_url".into(),value:url});
    }
    ids
}

/// 提取 PubMed 期刊及关联 ISSN。
fn med_issns(article: &Node, citation: &Node) -> Vec<String> {
    source_issns(article.child("Journal").into_iter().flat_map(|j|j.children("ISSN")).map(Node::text)
        .chain(std::iter::once(citation.value(&["MedlineJournalInfo","ISSNLinking"]))))
}

/// 依据 PubMed 记录结构及标签判定文献类别。
fn med_type(article: &Node, book: bool) -> &'static str {
    if book { return if article.value(&["ArticleTitle"]).is_empty() { "book" } else { "book-chapter" }; }
    let types: Vec<_> = article.child("PublicationTypeList").into_iter().flat_map(|list|list.children("PublicationType")).map(|t|t.text().to_ascii_lowercase()).collect();
    if types.iter().any(|t|t == "preprint") { "preprint" }
    else if types.iter().any(|t|t == "dataset") { "dataset" } else { "article" }
}

/// 保留结构化摘要的栏目标签。
fn med_abstract(article: &Node) -> String {
    article.child("Abstract").into_iter().flat_map(|a| a.children("AbstractText")).map(|section| {
        let text = section.text();
        let label = section.attr("Label");
        if !text.is_empty() && !label.is_empty() { format!("{label}: {text}") } else { text }
    }).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n")
}

/// 兼容团体和个人作者。
fn med_authors(article: &Node) -> Vec<AuthorEntry> {
    article.child("AuthorList").or_else(|| article.path(&["Book", "AuthorList"]))
        .into_iter().flat_map(|list| list.children("Author")).map(|a| {
            let first = nonempty(a.value(&["ForeName"]), a.value(&["Initials"]));
            let name = nonempty(a.value(&["CollectiveName"]), format!("{} {}", first, a.value(&["LastName"])).trim().into());
            let mut author = author(name);
            author.orcid = a.children("Identifier").find(|id|id.attr("Source").eq_ignore_ascii_case("ORCID"))
                .map(Node::text).map(|id|id.trim_start_matches("https://orcid.org/").trim_start_matches("http://orcid.org/").to_owned()).filter(|id|!id.is_empty());
            author
        }).filter(|a| !a.name.is_empty()).take(50).collect()
}

/// Europe PMC 的 PPR 记录保留独立编号和真实摘要。
pub(super) fn preprint_row(item: &Value) -> Option<ResearchWork> {
    let id = item.get("id")?.as_str()?.trim().to_ascii_uppercase();
    if !id.strip_prefix("PPR").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        || item.get("source").and_then(Value::as_str).is_some_and(|s| s != "PPR") { return None; }
    let title = strip_jats_html(value(item, "title"));
    if title.is_empty() { return None; }
    let date = ["firstPublicationDate", "electronicPublicationDate", "pubYear"].into_iter().map(|key| value(item,key))
        .find(|date| year_of(date).is_some()).unwrap_or("");
    let abstract_text = strip_jats_html(value(item, "abstractText"));
    let (page_url, oa_url, source_name) = preprint_links(item,&id);
    Some(ResearchWork {
        title, doi: normalize_doi(value(item,"doi")), year: year_of(date), pubdate: date.chars().take(10).collect(),
        work_type: "preprint".into(), source_name,
        issns: source_issns([value(&item["journalInfo"]["journal"],"issn").into(), value(&item["journalInfo"]["journal"],"essn").into()]),
        cited_by: item.get("citedByCount").and_then(|v|v.as_i64().or_else(||v.as_str()?.parse().ok())).unwrap_or_default(),
        page_url, is_oa: value(item,"isOpenAccess") == "Y" || !oa_url.is_empty(), oa_url, authors: preprint_authors(item),
        lang: value(item,"language").into(), evidence_providers: provenance("preprints", &abstract_text), abstract_text,
        extra_ids: vec![ExtId { kind: "ppr".into(), value: id }], ..Default::default()
    })
}

/// 优先结构化作者清单。
fn preprint_authors(item: &Value) -> Vec<AuthorEntry> {
    let authors: Vec<_> = item.pointer("/authorList/author").and_then(Value::as_array).into_iter().flatten()
        .map(|a| author(nonempty(value(a,"fullName").into(), format!("{} {}", value(a,"firstName"), value(a,"lastName")).trim().into())))
        .filter(|a| !a.name.is_empty()).take(50).collect();
    if authors.is_empty() {
        value(item,"authorString").split(',').map(|name| author(name.trim().into())).filter(|a| !a.name.is_empty()).take(50).collect()
    } else { authors }
}

/// 保留正式发布平台页面，仅采用来源标注公开可读的 PDF。
fn preprint_links(item: &Value, id: &str) -> (String,String,String) {
    let mut landing = String::new();
    let mut pdf = String::new();
    let mut platform = String::new();
    for link in item.pointer("/fullTextUrlList/fullTextUrl").and_then(Value::as_array).into_iter().flatten() {
        let Some(url) = source_url(value(link,"url")) else { continue };
        if platform.is_empty() && let Ok(parsed) = litboard_net::parse_url(&url) {
            for (host,name) in [("biorxiv.org","bioRxiv"),("medrxiv.org","medRxiv"),("researchsquare.com","Research Square")] {
                if parsed.host == host || parsed.host.ends_with(&format!(".{host}")) { platform = name.into(); break; }
            }
        }
        let style = value(link,"documentStyle");
        if style.eq_ignore_ascii_case("html") && landing.is_empty() { landing = url.clone(); }
        if style.eq_ignore_ascii_case("pdf") && pdf.is_empty() && open_preprint_pdf(link,item) { pdf = url; }
    }
    if landing.is_empty() { landing = format!("https://europepmc.org/article/PPR/{id}"); }
    if platform.is_empty() { platform = [value(&item["bookOrReportDetails"],"publisher"),value(&item["journalInfo"]["journal"],"title"),value(item,"publisher")].into_iter().find(|s|!s.is_empty()).unwrap_or("Europe PMC").into(); }
    (landing,pdf,platform)
}

/// 根据预印本链接访问权声明判断 PDF 可读性。
fn open_preprint_pdf(link:&Value,item:&Value) -> bool {
    let declared: Vec<_> = [value(link,"availability"),value(link,"availabilityCode")].into_iter().map(|s|s.trim().to_ascii_lowercase()).filter(|s|!s.is_empty()).collect();
    if declared.is_empty() { return value(item,"isOpenAccess") == "Y"; }
    declared.iter().all(|s|matches!(s.as_str(),"oa"|"f"|"open access"|"free"|"free to read"))
}

/// 读取学术源 JSON 文本字段，缺失时返回空串。
fn value<'a>(item: &'a Value, name: &str) -> &'a str { item.get(name).and_then(Value::as_str).unwrap_or("") }
/// 从日期前四位解析出版年份。
fn year_of(date: &str) -> Option<i32> { date.get(..4)?.parse().ok() }
/// 字段空白时返回备用内容。
fn nonempty(value: String, fallback: String) -> String { if value.trim().is_empty() { fallback } else { value } }
/// 构造无 ORCID 的作者条目。
fn author(name: String) -> AuthorEntry { AuthorEntry { name, orcid: None } }
/// 仅为非空摘要登记真实学术来源。
fn provenance(source: &str, abs: &str) -> EvidenceProviders {
    EvidenceProviders { abstract_provider: (!abs.is_empty()).then(|| source.into()), snippet_provider: None }
}
