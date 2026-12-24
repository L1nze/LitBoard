//! MCP 全文结果按消息预算分页，支持同内容挂载位置的续读。

use crate::McpError;
use crate::budget::{budget_error, encode_cursor, fits_response};
use crate::fulltext::{HitGroup, SNIPPET_GROUPS, SNIPPETS_PER_GROUP};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(crate) struct SearchPage {
    pub value: Value,
    offset: usize,
    position: usize,
}

impl SearchPage {
    /// 初始化查询窗口和续读字段。
    pub(crate) fn new(query: &str, mode: &str, offset: usize, position: usize) -> Self {
        let value = json!({
            "query":query, "matchMode":mode, "coverage":{"indexed":0,"attachments":0},
            "total":0, "matchedAttachments":0, "truncated":false, "totalIsExact":true,
            "offset":offset, "positionOffset":position, "nextOffset":null, "nextCursor":null,
            "nextPositionOffset":null, "hits":[]
        });
        Self { value, offset, position }
    }

    /// 记录已核验范围和总数精度。
    pub(crate) fn set_totals(&mut self, total: usize, matched: usize, truncated: bool) {
        self.value["total"] = json!(total);
        self.value["matchedAttachments"] = json!(matched);
        self.value["truncated"] = json!(truncated);
        self.value["totalIsExact"] = json!(!truncated);
    }

    /// 逐组装入结果并停在首个未返回位置。
    pub(crate) fn finish(mut self, groups: Vec<HitGroup>, limit: usize) -> Result<Value, McpError> {
        if self.position > 0 && groups.get(self.offset).is_none_or(|g| self.position >= g.positions) {
            return Err(McpError::InvalidParams("positionOffset outside the selected hit".into()));
        }
        for (index, group) in groups.iter().enumerate().skip(self.offset).take(limit) {
            let start = if index == self.offset { self.position } else { 0 };
            let render = |length, snippets| self.render(group, index, start, length, snippets, groups.len());
            let next = fit_group(render, group.positions - start, index == self.offset)?;
            let Some(next) = next else { break };
            self.value = next;
            if !self.value["nextPositionOffset"].is_null() {
                break;
            }
        }
        if !fits_response(&self.value) {
            return Err(budget_error("查询超出字节预算"));
        }
        Ok(self.value)
    }

    /// 拼装一个组窗口与相应的续读位置。
    fn render(&self, group: &HitGroup, index: usize, start: usize, length: usize, snippets: bool, total: usize) -> Value {
        let mut page = self.value.clone();
        let next_position = (start + length < group.positions).then_some(start + length);
        let next = if next_position.is_some() { Some(index) } else { (index + 1 < total).then_some(index + 1) };
        page["nextPositionOffset"] = json!(next_position);
        page["nextOffset"] = json!(next);
        page["nextCursor"] = json!(next.map(encode_cursor));
        let enabled = index - self.offset < SNIPPET_GROUPS;
        page["hits"].as_array_mut().expect("hits array").push(project_hit(group, index, start, length, enabled, snippets));
        page
    }
}

/// 递增探测页长，必要时截取首组的位置前缀。
fn fit_group(render: impl Fn(usize, bool) -> Value, length: usize, first: bool) -> Result<Option<Value>, McpError> {
    let mut high = length.min(128);
    loop {
        let page = render(high, true);
        if !fits_response(&page) {
            break;
        }
        if high == length {
            return Ok(Some(page));
        }
        high = length.min(high.saturating_mul(2));
    }
    if !first {
        return Ok(None);
    }
    let snippets = fits_response(&render(1, true));
    let mut low = 1;
    let mut best = None;
    while low <= high {
        let middle = low + (high - low) / 2;
        let page = render(middle, snippets);
        if fits_response(&page) {
            best = Some(page);
            low = middle + 1;
        } else {
            high = middle - 1;
        }
    }
    best.map(Some).ok_or_else(|| budget_error("查询或标识超出字节预算"))
}

/// 保留代表项片段与可回读的挂载地址。
fn project_hit(group: &HitGroup, index: usize, start: usize, length: usize, enabled: bool, budgeted: bool) -> Value {
    let rep = &group.members[0];
    let locations = locations(group, start, length);
    let pages = if start < rep.pages.len() { locations[0]["pages"].clone() } else { json!([]) };
    let snippets: Vec<_> = if enabled && budgeted {
        rep.snippets
            .iter()
            .filter_map(|s| {
                let page = s.page + 1;
                pages.as_array()?.contains(&json!(page)).then(|| json!({"page":page, "text":s.text}))
            })
            .collect()
    } else {
        Vec::new()
    };
    let status = snippet_status(rep.count, rep.snippets.len(), snippets.len(), enabled, budgeted);
    let mut seen = BTreeSet::new();
    let paper_ids: Vec<_> = locations.iter().filter_map(|loc| loc["paperId"].as_str()).filter(|id| seen.insert(*id)).collect();
    json!({
        "paperId":rep.paper_id, "attachmentId":rep.attachment_id, "pages":pages, "count":rep.count,
        "snippets":snippets, "snippetStatus":status, "fingerprint":group.fingerprint,
        "truncated":rep.truncated || status != "complete" || length < group.positions,
        "paperIds":paper_ids, "locations":locations, "locationCount":group.members.len(),
        "positionCount":group.positions, "offset":index
    })
}

/// 截取连续挂载页码并转换为一基页码。
fn locations(group: &HitGroup, mut start: usize, mut length: usize) -> Vec<Value> {
    let mut locations = Vec::new();
    for member in &group.members {
        if length == 0 {
            break;
        }
        if start >= member.pages.len() {
            start -= member.pages.len();
            continue;
        }
        let end = member.pages.len().min(start + length);
        let pages: Vec<_> = member.pages[start..end].iter().map(|p| p + 1).collect();
        locations.push(json!({"paperId":member.paper_id, "attachmentId":member.attachment_id, "pages":pages}));
        length -= end - start;
        start = 0;
    }
    locations
}

/// 说明代表项的片段为何未全部返回。
fn snippet_status(count: usize, ready: usize, shown: usize, enabled: bool, budgeted: bool) -> &'static str {
    if !enabled {
        return "group_limit";
    }
    if !budgeted {
        return "response_budget";
    }
    if shown < ready {
        return "position_window";
    }
    if shown < count.min(SNIPPETS_PER_GROUP) {
        return "unavailable";
    }
    if count > SNIPPETS_PER_GROUP { "per_hit_limit" } else { "complete" }
}
