//! 只识别知网、万方和维普正式列表中的题名与原生编号。
use super::{DiscoverySource, ResearchWork, records, tree::Node};
use serde_json::{Value, json};

/// 读取指定类名下的独立作者或关键词。
fn fields(row: &Node, class: &str, tag: &str) -> Vec<String> {
    let mut items = Vec::new();
    if let Some(area) = row.find(|n| n.class(class)) {
        area.visit(&mut |n| {
            if n.tag == tag && !n.text.is_empty() { items.push(n.text.clone()); }
        });
    }
    items
}

/// 读取列表摘要片段，保留预览的证据属性。
fn snippet(text: &str) -> &str {
    text.trim_start_matches("摘要").trim_start_matches([':', '：', ' '])
}

/// 仅接受站内正式详情路径。
fn link<'a>(href: &'a str, host: &str) -> Option<&'a str> {
    let path = href.strip_prefix(host).unwrap_or(href);
    (path.starts_with('/') && !path.starts_with("//") && !path.contains(['\\', '#'])).then_some(path)
}

/// 验证知网详情链接与列表分库编号的一致性。
fn cnki_identity(row: &Node, anchor: &Node) -> Option<Value> {
    let path = link(anchor.attr("href"), "https://kns.cnki.net")?;
    let (route, query) = path.split_once('?')?;
    let hd = route.to_ascii_lowercase();
    let abstract_link = matches!(hd.as_str(), "/kcms2/article/abstract"|"/kcms/article/abstract");
    if !abstract_link && !matches!(hd.as_str(), "/kcms/detail/detail.aspx"|"/kcms2/detail/detail.aspx") { return None; }
    let url = format!("https://kns.cnki.net{path}");
    let linked = records::cnki_url_id(&url);
    let Some(tag) = row.find(|n| !n.attr("data-filename").is_empty()) else {
        return (!linked.is_empty()).then(|| json!({"cnkiId":linked,"pageUrl":url}));
    };
    let db = if tag.attr("data-dbcode").is_empty() { tag.attr("data-dbname") } else { tag.attr("data-dbcode") };
    let file = tag.attr("data-filename");
    let stamp = records::cnki_stamp(db, file);
    let opaque = abstract_link && query.starts_with("v=") && !query.contains('&') && query.len() > 2;
    if stamp.is_empty() || linked != stamp && !opaque { return None; }
    Some(json!({"cnkiId":stamp,"pageUrl":url,"filename":file}))
}

/// 详情列表只收录可见的人名链接，按出现顺序去重。
fn cnki_authors(row: &Node) -> Value {
    let authors = fields(row, "author", "a");
    if !authors.is_empty() { return json!(authors); }
    let mut names = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if let Some(info) = row.find(|node| node.class("authorinfo")) {
        info.visit(&mut |node| {
            let name = node.text.trim();
            if node.tag == "a" && node.attr("href").contains("/author/")
                && name != "等" && !name.trim_matches(['.', '…']).is_empty() && seen.insert(name)
            {
                names.push(name);
            }
        });
    }
    if names.is_empty() { json!(row.field("author")) } else { json!(names) }
}

/// 从论文来源字段或详情列表的期刊链接取刊名。
fn cnki_venue(row: &Node) -> &str {
    let source = row.field("source");
    if !source.is_empty() { return source; }
    row.find(|n| n.class("baseinfo"))
        .and_then(|base| base.find(|n| n.tag == "a" && n.attr("href").contains("knavi/detail")))
        .map_or("", |link| link.text.as_str())
}

/// 读取知网表格和详情列表中的可见刊期、作者和预览。
fn cnki(row: &Node) -> Option<Value> {
    let title = row.find(|n| n.class("name")).unwrap_or(row);
    let anchor = title.find(|n| n.tag == "a" && !n.attr("href").is_empty() && (n.class("fz14") || title.class("name")))?;
    let mut raw = cnki_identity(row, anchor)?;
    raw["title"] = json!(anchor.text);
    raw["authors"] = cnki_authors(row);
    raw["date"] = json!(row.field("date"));
    raw["sourceName"] = json!(cnki_venue(row));
    raw["type"] = json!(row.field("data"));
    raw["snippet"] = json!(snippet(row.field("abstract")));
    raw["keywords"] = json!(fields(row, "keywords", "a"));
    Some(raw)
}

/// 从独立年份字段读取出版年，排除摘要里的年份。
fn year(text: &str) -> Option<&str> {
    text.split(|c: char| !c.is_ascii_digit()).find(|s| s.len() == 4 && matches!(&s[..2], "18"|"19"|"20"))
}

/// 用万方隐藏的正式编号构建固定详情地址。
fn wanfang(row: &Node) -> Option<Value> {
    let area = row.find(|n| n.class("title-area"))?;
    let id = area.children.iter().find(|n| n.class("title-id-hidden"))?.text.as_str();
    let (_, file) = id.split_once('_')?;
    if file.len() > 256 || !file.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !file.bytes().all(|b| b.is_ascii_alphanumeric() || b"._~-".contains(&b)) { return None; }
    let mut authors = Vec::new();
    let mut date = None;
    row.visit(&mut |n| {
        if n.class("authors") || n.class("org") {
            if let Some(y) = year(&n.text) { date = Some(y); }
            else if n.class("authors") { authors.push(&n.text); }
        }
    });
    let journal = row.field("periodical-title").trim_matches(['《','》']);
    let source = if journal.is_empty() { row.field("org") } else { journal };
    Some(json!({"title":area.field("title"),"wanfangId":id,"type":row.field("essay-type"),
        "year":date,"sourceName":source,"authors":authors,"snippet":snippet(row.field("abstract-area"))}))
}

/// 维普仅接受正式文章详情中唯一的字母数字编号。
fn vip_id(anchor: &Node) -> Option<&str> {
    let path = link(anchor.attr("href"), "https://qikan.cqvip.com")?;
    let (route, query) = path.split_once('?')?;
    if !route.eq_ignore_ascii_case("/Qikan/Article/Detail") { return None; }
    let mut ids = query.split('&').filter_map(|part| part.strip_prefix("id="));
    let id = ids.next()?;
    (ids.next().is_none() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_alphanumeric())
        && id.bytes().any(|b| b.is_ascii_digit())).then_some(id)
}

/// 读取维普简表、全文列表或表格的书目元数据。
fn vip(row: &Node) -> Option<Value> {
    let title = row.find(|n| matches!(n.tag.as_str(), "dt"|"td") && n.find(|a| a.tag == "a" && vip_id(a).is_some()).is_some())?;
    let anchor = title.find(|a| a.tag == "a" && vip_id(a).is_some())?;
    let source = row.field("from");
    let journal = source.split_once('《').and_then(|(_,s)| s.split_once('》')).map_or(source, |(s,_)| s);
    let authors = fields(row, "author", "a");
    let names = if authors.is_empty() { json!(row.field("author").trim_start_matches("作者：")) } else { json!(authors) };
    Some(json!({"title":anchor.text,"cqvipId":vip_id(anchor)?,"year":year(row.field("vol")),
        "sourceName":journal,"authors":names,"snippet":snippet(row.field("abstract"))}))
}

/// 复用原生身份、类型和证据字段的既有规范化规则。
pub(super) fn parse(source: DiscoverySource, row: &Node) -> Option<ResearchWork> {
    let raw = match source {
        DiscoverySource::Cnki => cnki(row),
        DiscoverySource::Cqvip => vip(row),
        DiscoverySource::Wanfang => wanfang(row),
        _ => None,
    }?;
    let work = records::record(source, &raw)?;
    (!work.extra_ids.is_empty() && !work.page_url.is_empty()).then_some(work)
}
