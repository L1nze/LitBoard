//! 笔记摘录元数据解析、过期来源检测（已更新 / 已删除）与回写同步，以及 `litboard://` 深链解析。

use litboard_model::{AnnotationSnapshot, WorkspaceSnapshot};
use serde::{Deserialize, Serialize};

const EXCERPT_PREFIX: &str = "<!--lbex ";
const EXCERPT_SUFFIX: &str = "-->";
const EXCERPT_END: &str = "<!--/lbex-->";

/// `litboard://` 深链解析结果（兼容 `litboard://paper/<id>` 与 `litboard://open/paper/<id>`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LitboardLinkTarget {
    /// 目标文献 ID。
    pub paper_id: String,
    /// 可选 1 基页码。
    pub page_1based: Option<usize>,
    /// 可选来源批注 ID。
    pub annotation_id: Option<String>,
    /// 可选附件 ID。
    pub attachment_id: Option<String>,
    /// 可选 EPUB CFI 定位串。
    pub epubcfi: Option<String>,
}

/// 嵌入 Markdown 摘录块的元数据锚点（与 `js/excerpt.js` 字段契约兼容）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExcerptMeta {
    /// 格式版本号（当前为 1）。
    #[serde(default = "default_version")]
    pub v: u8,
    /// 所属文献 ID。
    #[serde(default)]
    pub paper_id: String,
    /// 所属文献标题快照。
    #[serde(default)]
    pub paper_title: String,
    /// 所属附件 ID。
    #[serde(default)]
    pub attachment_id: String,
    /// 来源批注 ID。
    #[serde(default)]
    pub annotation_id: String,
    /// 来源 0 基页码（EPUB 可为空）。
    #[serde(default)]
    pub page_index: Option<i64>,
    /// 可选 EPUB CFI 锚点。
    #[serde(default)]
    pub epubcfi: String,
    /// 摘录创建/同步时的来源批注 `updated_at` 毫秒时间戳。
    #[serde(default)]
    pub source_updated_at: Option<i64>,
    /// 用户是否点击了「保留」忽略当前版本的来源文本差异。
    #[serde(default, skip_serializing_if = "is_false")]
    pub kept: bool,
}

fn default_version() -> u8 { 1 }
fn is_false(b: &bool) -> bool { !*b }

/// 从笔记 Markdown 中解析出的单条摘录块。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedExcerpt {
    /// 摘录元数据。
    pub meta: ExcerptMeta,
    /// 摘录正文（去掉 `> ` 前缀）。
    pub quote: String,
    /// 附带评论正文。
    pub comment: String,
    /// 在原文中的字节起止范围（用于精准替换/删除）。
    pub start: usize,
    /// 在原文中的字节结束位置（含结束标记）。
    pub end: usize,
}

/// 摘录与当前实时批注的比对状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExcerptStatus {
    /// 与来源批注保持一致（或已被用户保留确认）。
    Fresh,
    /// 来源批注的正文、评论或时间戳已发生变化。
    Changed,
    /// 来源批注或所属文献已被删除。
    Deleted,
}

/// 单条摘录的过期检测报告。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaleExcerptReport {
    /// 比对状态。
    pub status: ExcerptStatus,
    /// 原摘录块信息。
    pub excerpt: ParsedExcerpt,
    /// 回跳原文的 `litboard://` 链接。
    pub locate_url: String,
    /// 来源批注当前最新正文（存在时提供）。
    pub current_quote: Option<String>,
    /// 来源批注当前最新评论（存在时提供）。
    pub current_comment: Option<String>,
    /// 来源批注当前最新 `updated_at`。
    pub current_updated_at: Option<i64>,
}

/// 生成标准 `litboard://paper/<id>?page=<N>&ann=<ann_id>` 回跳原文链接。
pub fn build_excerpt_locate_url(meta: &ExcerptMeta) -> String {
    let mut params = Vec::new();
    if let Some(p) = meta.page_index { params.push(format!("page={}", p + 1)); }
    if !meta.annotation_id.is_empty() { params.push(format!("ann={}", meta.annotation_id)); }
    if !meta.attachment_id.is_empty() { params.push(format!("attachment={}", meta.attachment_id)); }
    if !meta.epubcfi.is_empty() { params.push(format!("epubcfi={}", meta.epubcfi)); }
    if params.is_empty() {
        format!("litboard://paper/{}", meta.paper_id)
    } else {
        format!("litboard://paper/{}?{}", meta.paper_id, params.join("&"))
    }
}

/// 解析 `litboard://paper/<id>?page=<N>&ann=<ann_id>` 与 `litboard://open/paper/<id>?...` 深链。
pub fn parse_litboard_link(raw_url: &str) -> Option<LitboardLinkTarget> {
    let rest = raw_url.trim()
        .strip_prefix("litboard://open/paper/")
        .or_else(|| raw_url.trim().strip_prefix("litboard://paper/"))?;
    let (id_part, query) = rest.split_once('?').unwrap_or((rest, ""));
    let paper_id = decode_uri_basic(id_part.trim_end_matches('/'));
    if paper_id.is_empty() { return None; }
    let mut target = LitboardLinkTarget { paper_id, page_1based: None, annotation_id: None, attachment_id: None, epubcfi: None };
    for pair in query.split('&').filter(|s| !s.is_empty()) {
        let Some((k, v)) = pair.split_once('=') else { continue };
        let val = decode_uri_basic(v);
        match k {
            "page" => target.page_1based = val.parse::<usize>().ok().filter(|&p| p > 0),
            "ann" | "annotation" if !val.is_empty() => target.annotation_id = Some(val),
            "attachment" if !val.is_empty() => target.attachment_id = Some(val),
            "epubcfi" if !val.is_empty() => target.epubcfi = Some(val),
            _ => {}
        }
    }
    Some(target)
}

/// 生成带元注释、`> ` 引文、评论与 `[↩ 定位原文](litboard://...)` 回链的标准 Markdown 摘录块。
pub fn build_excerpt_block(meta: &ExcerptMeta, quote: &str, comment: &str) -> String {
    let mut norm = meta.clone();
    norm.v = 1;
    let json = serde_json::to_string(&norm).unwrap_or_else(|_| "{}".into());
    let mut lines = vec![format!("{EXCERPT_PREFIX}{json} {EXCERPT_SUFFIX}")];
    let clean_q = quote.replace("\r\n", "\n");
    for l in clean_q.trim().lines() { lines.push(format!("> {l}")); }
    let clean_c = comment.trim();
    if !clean_c.is_empty() { lines.push(String::new()); lines.push(clean_c.to_owned()); }
    lines.push(String::new());
    lines.push(format!("[↩ 定位原文]({})", build_excerpt_locate_url(&norm)));
    lines.push(EXCERPT_END.into());
    lines.join("\n")
}

/// 解析 Markdown 笔记中全部 `<!--lbex ...-->` 摘录块（按出现顺序返回）。
pub fn parse_excerpts(markdown: &str) -> Vec<ParsedExcerpt> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    let mut active: Option<(ExcerptMeta, usize, Vec<String>, Vec<String>)> = None;
    for raw_line in markdown.split_inclusive('\n') {
        let line_end = cursor + raw_line.len();
        let line = raw_line.trim_end_matches(['\r', '\n']);
        let trimmed = line.trim();
        if let Some(meta) = parse_begin_marker(trimmed) {
            if let Some(prev) = active.take() { out.push(finish_parsed(prev, cursor)); }
            active = Some((meta, cursor, Vec::new(), Vec::new()));
        } else if trimmed == EXCERPT_END {
            if let Some(prev) = active.take() { out.push(finish_parsed(prev, cursor + line.len())); }
        } else if let Some((_, _, ref mut quotes, ref mut comments)) = active {
            collect_excerpt_body_line(line, quotes, comments);
        }
        cursor = line_end;
    }
    if let Some(prev) = active.take() { out.push(finish_parsed(prev, markdown.len())); }
    out
}

/// 检测笔记中所有摘录块相对于实时文献库批注的新鲜度（返回非 `Fresh` 项列表）。
pub fn detect_stale_excerpts(markdown: &str, ws: &WorkspaceSnapshot) -> Vec<StaleExcerptReport> {
    parse_excerpts(markdown).into_iter().filter_map(|ex| {
        if ex.meta.annotation_id.is_empty() { return None; }
        let locate_url = build_excerpt_locate_url(&ex.meta);
        let Some(ann) = find_live_annotation(ws, &ex.meta.paper_id, &ex.meta.annotation_id) else {
            return Some(StaleExcerptReport {
                status: ExcerptStatus::Deleted, excerpt: ex, locate_url,
                current_quote: None, current_comment: None, current_updated_at: None,
            });
        };
        let is_kept_same = ex.meta.kept && ex.meta.source_updated_at == Some(ann.updated_at);
        let ts_diff = ex.meta.source_updated_at.is_some_and(|t| t != ann.updated_at);
        let text_diff = ann.text.trim() != ex.quote.trim() || ann.comment.trim() != ex.comment.trim();
        if !is_kept_same && (ts_diff || text_diff) {
            return Some(StaleExcerptReport {
                status: ExcerptStatus::Changed, excerpt: ex, locate_url,
                current_quote: Some(ann.text.clone()), current_comment: Some(ann.comment.clone()),
                current_updated_at: Some(ann.updated_at),
            });
        }
        None
    }).collect()
}

/// 对指定来源批注执行「采用更新」：以最新批注正文与评论重写对应摘录块。
pub fn adopt_excerpt_update(markdown: &str, annotation_id: &str, ann: &AnnotationSnapshot) -> Option<String> {
    let target = parse_excerpts(markdown).into_iter().find(|e| e.meta.annotation_id == annotation_id)?;
    let mut next_meta = target.meta.clone();
    next_meta.source_updated_at = Some(ann.updated_at);
    next_meta.kept = false;
    let replacement = build_excerpt_block(&next_meta, &ann.text, &ann.comment);
    Some(splice_range(markdown, target.start, target.end, &replacement))
}

/// 对指定来源批注执行「保留」：保留当前摘录内容并将基准时间戳同步至最新批注版本。
pub fn keep_excerpt_current(markdown: &str, annotation_id: &str, ann_updated_at: i64) -> Option<String> {
    let target = parse_excerpts(markdown).into_iter().find(|e| e.meta.annotation_id == annotation_id)?;
    let mut next_meta = target.meta.clone();
    next_meta.source_updated_at = Some(ann_updated_at);
    next_meta.kept = true;
    let replacement = build_excerpt_block(&next_meta, &target.quote, &target.comment);
    Some(splice_range(markdown, target.start, target.end, &replacement))
}

/// 从笔记中移除指定来源批注对应的整段摘录块并折叠多余空行。
pub fn remove_excerpt_block(markdown: &str, annotation_id: &str) -> Option<String> {
    let target = parse_excerpts(markdown).into_iter().find(|e| e.meta.annotation_id == annotation_id)?;
    let raw = splice_range(markdown, target.start, target.end, "");
    let cleaned = raw.replace("\n\n\n", "\n\n").trim().to_owned();
    Some(cleaned)
}

/// 在工作区活跃文献中按 `(paper_id, annotation_id)` 查找实时批注。
pub(crate) fn find_live_annotation<'a>(ws: &'a WorkspaceSnapshot, paper_id: &str, ann_id: &str) -> Option<&'a AnnotationSnapshot> {
    if !paper_id.is_empty()
        && let Some(p) = ws.papers.iter().find(|p| p.deleted_at.is_none() && p.id.as_str() == paper_id)
        && let Some(a) = p.pdf_annotations.iter().find(|a| a.id == ann_id)
    {
        return Some(a);
    }
    ws.papers.iter().filter(|p| p.deleted_at.is_none()).find_map(|p| p.pdf_annotations.iter().find(|a| a.id == ann_id))
}

/// 解析 `<!--lbex {...} -->` 起始行中的 JSON 元数据。
fn parse_begin_marker(trimmed: &str) -> Option<ExcerptMeta> {
    let json = trimmed.strip_prefix(EXCERPT_PREFIX)?.strip_suffix(EXCERPT_SUFFIX)?.trim();
    serde_json::from_str::<ExcerptMeta>(json).ok()
}

/// 将摘录块内部行归类到引用正文或个人评论（跳过自动生成的回链行）。
fn collect_excerpt_body_line(line: &str, quotes: &mut Vec<String>, comments: &mut Vec<String>) {
    let trimmed = line.trim();
    if trimmed.starts_with("[↩") && trimmed.contains("litboard://") { return; }
    if let Some(q) = line.strip_prefix("> ").or_else(|| line.strip_prefix('>')) && comments.is_empty() {
        quotes.push(q.to_owned());
    } else if !trimmed.is_empty() {
        comments.push(trimmed.to_owned());
    }
}

/// 组装完成的 `ParsedExcerpt`。
fn finish_parsed(state: (ExcerptMeta, usize, Vec<String>, Vec<String>), end: usize) -> ParsedExcerpt {
    let (meta, start, quotes, comments) = state;
    ParsedExcerpt { meta, quote: quotes.join("\n").trim().to_owned(), comment: comments.join("\n").trim().to_owned(), start, end }
}

/// 按字节区间替换原字符串片段。
fn splice_range(src: &str, start: usize, end: usize, rep: &str) -> String {
    let mut out = String::with_capacity(src.len() + rep.len());
    out.push_str(&src[..start.min(src.len())]);
    out.push_str(rep);
    out.push_str(&src[end.min(src.len())..]);
    out
}

/// 轻量解码 URL 中的常见百分号编码（空格与斜杠等）。
fn decode_uri_basic(raw: &str) -> String {
    let mut out = Vec::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
