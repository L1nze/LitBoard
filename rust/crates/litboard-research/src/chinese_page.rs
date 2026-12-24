//! 中文公开列表的人工验证、单页覆盖及主动导入。
#[path = "chinese_page_tree.rs"]
mod tree;
#[path = "chinese_page_rows.rs"]
mod rows;
use super::{DiscoverySource, ResearchError, records, utils};
use crate::{DiscoveryQuery, DiscoveryReport, LiveDiscoveryClient, ResearchWork, SourceFetchStatus,
    discovery_live::{SourceCoverage, coverage::FetchedSource}, merge_discovery_results};
use litboard_net::CancelToken;
use tree::Node;

/// 区分主动浏览、已观察到的验证和网络故障。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChineseIssue {
    /// 需用户打开官方页面。
    Manual,
    /// 响应中出现登录或验证提示。
    Verification,
    /// 请求超时。
    Timeout,
}

/// 为手工操作提供可辨认的来源状态。
pub(super) fn issue(kind: ChineseIssue, message: impl Into<String>) -> ResearchError {
    ResearchError::ChineseSource { kind, message: message.into() }
}

/// 仅生成固定官方检索入口，不使用响应中的重定向地址。
pub fn official_url(source: DiscoverySource, query: &str, kind: &str) -> Option<String> {
    super::sources::browser_search(source, query, Some(kind), None)
}

/// 按原请求生成带年份的人工续作入口。
pub fn official_query_url(source: DiscoverySource, query: &DiscoveryQuery, kind: &str) -> Option<String> {
    super::browser_search_for(source, query, Some(kind))
}

/// 限定可手工导入的站点。
pub fn supports(source: DiscoverySource) -> bool {
    matches!(source, DiscoverySource::Cnki|DiscoverySource::Cqvip|DiscoverySource::Wanfang)
}

/// 识别可见验证控件和登录提示，隐藏模板不参与判断。
fn gate(node: &Node) -> bool {
    if matches!(node.attr("id"), "tCaptchaDyMainWrap"|"tcaptcha_transform_dy") || node.class("geetest_panel") { return true; }
    if node.tag == "iframe" && ["验证码", "安全验证"].iter().any(|s| node.attr("title").contains(s)) { return true; }
    if node.tag == "input" && (node.attr("placeholder").contains("验证码") || node.attr("type") == "password") { return true; }
    let dialog = node.attr("role") == "dialog" || node.tag == "dialog" || node.tag == "title"
        || ["login-dialog", "login-modal", "layui-layer", "layui-layer-page", "ivu-modal-wrap"].iter().any(|c| node.class(c));
    dialog && ["登录", "安全验证", "人机验证", "验证码", "访问验证", "完成验证"].iter().any(|s| node.text.contains(s))
}

/// 读取站点标记的上游总数。
fn total(source: DiscoverySource, root: &Node) -> Option<usize> {
    let (text, prefix, suffix) = match source {
        DiscoverySource::Cnki => (root.field("pagerTitleCell"), "共找到", "条结果"),
        DiscoverySource::Cqvip => (root.field("search-main"), "共找到", "篇文章"),
        DiscoverySource::Wanfang => (root.field("total-number"), "找到", "条文献"),
        _ => return None,
    };
    text.split_once(prefix)?.1.split_once(suffix)?.0.trim().replace([',','，'], "").parse().ok()
}

/// 只接受正式结果容器中出现的零命中提示。
fn empty(source: DiscoverySource, root: &Node) -> bool {
    let notice = match source {
        DiscoverySource::Cnki => root.find(|n| matches!(n.attr("id"), "briefBox"|"ModuleSearchResult")).map(|n| n.field("no-content")),
        DiscoverySource::Cqvip => Some(root.field("search-result-list")),
        DiscoverySource::Wanfang => Some(root.field("no-result")),
        _ => None,
    };
    notice.is_some_and(|msg| ["暂无数据", "未检索到", "未找到", "没有找到", "没有检索到数据", "暂无检索结果", "暂无相关", "未搜索到"].iter().any(|s| msg.contains(s)))
}

/// 识别有下一页的公开列表，缺少分页信息保持未知。
fn next(source: DiscoverySource, root: &Node) -> Option<bool> {
    let button = match source {
        DiscoverySource::Cnki => root.find(|n| n.attr("id") == "PageNext"),
        DiscoverySource::Cqvip => root.find(|n| n.class("page"))?.find(|n| n.class("layui-laypage-next")),
        DiscoverySource::Wanfang => root.find(|n| n.class("bottom-pagination"))?.find(|n| n.class("next")),
        _ => None,
    }?;
    Some(button.enabled())
}

/// 限定列表区域，避免混入推荐文献或页外同名元素。
fn collect(source: DiscoverySource, root: &Node) -> Vec<&Node> {
    let mut items = Vec::new();
    let scope = match source {
        DiscoverySource::Cqvip => root.find(|n| n.class("search-result-list")),
        _ => Some(root),
    };
    if let Some(scope) = scope {
        scope.visit(&mut |n| {
            let tag = match source {
                DiscoverySource::Cnki if n.class("result-table-list") => "tr",
                DiscoverySource::Cnki if n.class("result-detail-list") => "dd",
                DiscoverySource::Cqvip if n.class("simple-list") || n.class("full-list") => "dl",
                DiscoverySource::Cqvip if n.class("table-list") => "tr",
                DiscoverySource::Wanfang if n.class("normal-list") => { items.push(n); return; },
                _ => return,
            };
            n.visit(&mut |row| { if row.tag == tag { items.push(row); } });
        });
    }
    items
}

/// 解析同一页的结果，合并维普的重复列表视图。
pub(super) fn page(source: DiscoverySource, input: &str, cancel: &CancelToken) -> Result<FetchedSource, ResearchError> {
    let invalid = || issue(ChineseIssue::Manual, "未识别公开题录，请在浏览器中核对官网结果后重新导入");
    let root = tree::parse(input).ok_or_else(invalid)?;
    if root.find(gate).is_some() { return Err(issue(ChineseIssue::Verification, "请在浏览器中打开官网，人工完成登录或验证后再导入公开题录")); }
    let total = total(source, &root);
    let items = collect(source, &root);
    let mut works = Vec::new();
    let mut missing = false;
    for row in items {
        cancel.check().map_err(|e| ResearchError::InvalidInput(e.to_string()))?;
        if let Some(work) = rows::parse(source, row) { works.push((source, work)); }
        else if row.tag != "tr" || row.find(|n| n.tag == "td").is_some() { missing = true; }
    }
    let works: Vec<_> = merge_discovery_results(works).into_iter().map(|c| c.work).collect();
    if works.is_empty() {
        if missing || total.is_some_and(|n| n > 0) || !empty(source, &root) && total != Some(0) { return Err(invalid()); }
        return Ok(FetchedSource { works, coverage:SourceCoverage::page(0,Some(0),None) });
    }
    if total.is_some_and(|n| n < works.len()) { return Err(invalid()); }
    let coverage = SourceCoverage::page(works.len(), total, if missing { Some(true) } else { next(source, &root) });
    Ok(FetchedSource { works, coverage })
}

impl LiveDiscoveryClient {
    /// 导入用户主动提供的一页题录，保留检索时的筛选范围。
    pub fn import_chinese_page(&self, query: &DiscoveryQuery, input: &str, cancel: &CancelToken) -> Result<DiscoveryReport, ResearchError> {
        cancel.check().map_err(|e| ResearchError::InvalidInput(e.to_string()))?;
        let [source] = query.sources.as_slice() else { return Err(ResearchError::InvalidInput("请指定一个中文来源".into())); };
        if !supports(*source) || query.query.trim().is_empty() { return Err(ResearchError::InvalidInput("无效的中文检索来源或检索词".into())); }
        let mut fetched = page(*source, input, cancel)?;
        let kind = self.document_type.as_deref();
        fetched.works.retain(|w| utils::matches_document_type(&w.work_type, kind)
            && query.year_from.is_none_or(|from| w.year.is_some_and(|year| year >= from))
            && query.year_to.is_none_or(|to| w.year.is_some_and(|year| year <= to)));
        fetched.works.truncate(query.per_source.clamp(1, 25));
        let status = SourceFetchStatus { source:*source, count:fetched.works.len(), error:None, issue:None,
            browser_url:super::browser_search_for(*source, query, kind), coverage:fetched.coverage };
        let candidates = merge_discovery_results(fetched.works.into_iter().map(|work| (*source,work)).collect());
        cancel.check().map_err(|e| ResearchError::InvalidInput(e.to_string()))?;
        Ok(DiscoveryReport { candidates, statuses:vec![status] })
    }
}
