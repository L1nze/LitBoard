//! PDF 前几页的版面标题、作者和重复页眉识别。

use super::rules::{clean_title, eligible_title, front_matter, is_chinese_journal_masthead};
use super::{clean_cjk_whitespace, is_metadata_line, label_value, reference_heading, split_authors};
use litboard_pdf_sys::RawTextLine;
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct LayoutLine {
    pub(super) text: String,
    size: f32,
    top: f64,
    left: f64,
    right: f64,
    weight: usize,
}

/// 取非空白字符字号的中位数，避免首字下沉或单个大符号拉高整行字号。
fn line_representative_size(text: &str, sizes: &[f32]) -> (f32, usize) {
    let mut vals: Vec<f32> = text.chars().zip(sizes.iter().copied())
        .filter(|(c, s)| !c.is_whitespace() && s.is_finite() && *s > 0.0)
        .map(|(_, s)| s).collect();
    if vals.is_empty() {
        vals = sizes.iter().copied().filter(|s| s.is_finite() && *s > 0.0).collect();
    }
    if vals.is_empty() { return (0.0, 0); }
    vals.sort_by(f32::total_cmp);
    (vals[vals.len() / 2], vals.len())
}

/// 识别旋转竖排页边戳（如 arXiv 左侧竖排编号）。
fn is_vertical_margin_stamp(line: &RawTextLine) -> bool {
    let w = (line.bbox[2] - line.bbox[0]).abs();
    let h = (line.bbox[3] - line.bbox[1]).abs();
    let chars = line.text.chars().filter(|c| !c.is_whitespace()).count();
    chars >= 2 && h > w * 2.5 && w < 30.0
}

/// 按页面视觉顺序聚合同一栏同一行的文字片段，保留代表字号。
pub(super) fn visual_lines(raw: &[RawTextLine]) -> Vec<LayoutLine> {
    let mut fragments: Vec<_> = raw.iter().filter(|l| !l.text.trim().is_empty() && !is_vertical_margin_stamp(l)).map(|l| {
        let (size, weight) = line_representative_size(&l.text, &l.sizes);
        LayoutLine { text: l.text.clone(), size, top: l.bbox[1], left: l.bbox[0], right: l.bbox[2], weight }
    }).collect();
    fragments.sort_by(|a, b| a.top.total_cmp(&b.top).then_with(|| a.left.total_cmp(&b.left)));
    let mut rows: Vec<Vec<LayoutLine>> = Vec::new();
    for fragment in fragments {
        let same_row = rows.last().and_then(|row| row.last()).is_some_and(|prev| {
            let gap = fragment.left - prev.right;
            let limit = f64::from(prev.size.max(fragment.size).max(10.0)) * 4.5;
            (prev.top - fragment.top).abs() <= 2.5 && gap >= -6.0 && gap <= limit
        });
        if same_row { rows.last_mut().expect("row").push(fragment); } else { rows.push(vec![fragment]); }
    }
    rows.into_iter().map(merge_visual_row).collect()
}

/// 合并同一视觉行片段并按字符权重选取代表字号。
fn merge_visual_row(mut row: Vec<LayoutLine>) -> LayoutLine {
    row.sort_by(|a, b| a.left.total_cmp(&b.left));
    let text = row.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ");
    let mut weighted: Vec<(f32, usize)> = row.iter().map(|l| (l.size, l.weight.max(1))).collect();
    weighted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total: usize = weighted.iter().map(|(_, w)| *w).sum();
    let (mut acc, mut size) = (0, weighted[0].0);
    for (s, w) in weighted {
        acc += w;
        if acc * 2 >= total { size = s; break; }
    }
    LayoutLine {
        text: clean_cjk_whitespace(&text), size, weight: total,
        top: row.iter().map(|l| l.top).fold(f64::INFINITY, f64::min),
        left: row[0].left, right: row.iter().map(|l| l.right).fold(0.0, f64::max),
    }
}

/// 判断字符是否处于基本汉字区间。
pub(super) fn is_cjk(c: char) -> bool { ('\u{4e00}'..='\u{9fff}').contains(&c) }

pub(super) struct TitleCandidate {
    pub(super) text: String,
    page: usize,
    end: usize,
    score: f32,
    pub(super) reliable: bool,
}

/// 从前五页选取标题；首页已有可靠标题时不跨页被正文大字号抢占。
pub(super) fn guess_title(pages: &[Vec<LayoutLine>]) -> Option<TitleCandidate> {
    if let Some(first) = pages.first().and_then(|lines| title_from_page(0, lines))
        && first.reliable {
        return Some(first);
    }
    pages.iter().enumerate().filter_map(|(page, lines)| title_from_page(page, lines))
        .max_by(|a, b| a.score.total_cmp(&b.score).then_with(|| b.page.cmp(&a.page)))
}

/// 按字符权重 30% 分位统计页面正文字号基准（兼顾稀疏标题页与页码干扰）。
fn body_font_size(lines: &[LayoutLine]) -> f32 {
    let mut weighted: Vec<(f32, usize)> = lines.iter().filter(|l| l.size > 0.0).map(|l| (l.size, l.weight.max(1))).collect();
    if weighted.is_empty() { return 0.0; }
    weighted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total: usize = weighted.iter().map(|(_, w)| *w).sum();
    let mut acc = 0;
    for (s, w) in weighted {
        acc += w;
        if acc * 10 >= total * 3 { return s; }
    }
    0.0
}

/// 依据页面字号层级与正文字号基准筛选标题候选并计算可信度。
fn title_from_page(page: usize, lines: &[LayoutLine]) -> Option<TitleCandidate> {
    let raw_max = lines.iter().filter(|l| l.text.chars().count() > 1).map(|l| l.size).fold(0.0, f32::max);
    if raw_max == 0.0 || lines.iter().filter(|l| l.size >= raw_max - 0.5).any(|l| cover_banner(&l.text)) { return None; }
    let max_size = lines.iter().filter(|l| eligible_title(&l.text)).map(|l| l.size).fold(0.0, f32::max);
    if max_size == 0.0 { return None; }
    let start = lines.iter().position(|line| line.size >= max_size - 0.5 && eligible_title(&line.text))?;
    let body_size = body_font_size(lines);
    let hierarchy = max_size >= body_size + 1.5;
    let (end, text) = collect_title_lines(lines, start, max_size, hierarchy);
    let text = clean_title(&text);
    if !(4..=350).contains(&text.chars().count()) || !eligible_title(&text) || text.ends_with(['。', '；', ';', '，', ',']) { return None; }
    if !hierarchy && (page > 0 || start > 2 || text.contains(['。', '，', '“', '”']) || text.chars().count() > 80) { return None; }
    let score = score_title(&text, max_size, page, hierarchy);
    let reliable = hierarchy && start <= 6 && score >= 40.0 && lines[end + 1..].iter().any(|line| {
        line.size < max_size - 0.5 && is_abstract_or_intro(&line.text)
    });
    Some(TitleCandidate { text, page, end, score, reliable })
}

/// 识别摘要或引言起始行，用于确认标题下方存在正文结构。
fn is_abstract_or_intro(text: &str) -> bool {
    label_value(text, &["abstract", "summary", "摘要"]).is_some()
        || text.trim_start().to_ascii_lowercase().starts_with("i. introduction")
        || text.trim_start().to_ascii_lowercase().starts_with("1. introduction")
}

/// 识别网络首发或投稿等封面说明文字。
fn cover_banner(text: &str) -> bool {
    front_matter(text) && (["网络", "首发", "定稿", "投稿", "征稿"].iter().any(|s| text.contains(s))
        || text.to_ascii_lowercase().contains("accepted manuscript"))
}

/// 有明确大小字号区分时拼接相邻的大标题行。
fn collect_title_lines(lines: &[LayoutLine], start: usize, max_size: f32, hierarchy: bool) -> (usize, String) {
    let mut end = start;
    let mut text = lines[start].text.clone();
    if hierarchy {
        for (idx, line) in lines.iter().enumerate().skip(start + 1) {
            if line.size < max_size - 0.5 || !eligible_title(&line.text)
                || line.top - lines[end].top > f64::from(max_size) * 2.5 { break; }
            text.push(' ');
            text.push_str(&line.text);
            end = idx;
        }
    }
    (end, text)
}

/// 按标题长度、标点、字号及页次等因素评分。
fn score_title(text: &str, max_size: f32, page: usize, hierarchy: bool) -> f32 {
    let len = text.chars().count();
    let preferred = if text.chars().any(is_cjk) { 15..=80 } else { 20..=200 };
    let allowed = if text.chars().any(is_cjk) { 10..=120 } else { 10..=300 };
    let mut score = if preferred.contains(&len) { 40.0 } else if allowed.contains(&len) { 20.0 } else { -10.0 };
    if text.ends_with(['。', '；', ';']) { score -= 30.0; }
    if text.ends_with(['.', '．']) { score -= 10.0; }
    score += (max_size + 1.0).log10() * 8.0 - page as f32 * 1.5;
    if hierarchy { score += 6.0; }
    score
}

/// 从标题末行与摘要之间收集 1–3 行作者行并过滤单位、脚注与角标。
pub(super) fn authors_from_layout(pages: &[Vec<LayoutLine>], title: &TitleCandidate) -> Vec<String> {
    let Some(lines) = pages.get(title.page) else { return Vec::new(); };
    let band = &lines[title.end + 1..];
    let Some(end_idx) = band.iter().position(|line| is_abstract_or_intro(&line.text)) else { return Vec::new(); };
    let mut found = Vec::new();
    for line in band[..end_idx].iter().filter(|l| !author_band_noise(&l.text)) {
        let names = split_authors(&line.text);
        if !names.is_empty() && names.iter().all(|n| plausible_name(n)) {
            found.extend(names);
            if found.len() >= 12 { break; }
        } else if !found.is_empty() {
            break;
        }
    }
    found
}

/// 识别作者区域中的机构、脚注及其他非姓名行（国家名按整词匹配防误伤 Susan/Francesca）。
pub(super) fn author_band_noise(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let compact = lower.split_whitespace().collect::<String>();
    let has_country = lower.split(|c: char| !c.is_ascii_alphabetic()).any(|w| {
        matches!(w, "china" | "usa" | "switzerland" | "germany" | "france" | "canada" | "singapore" | "netherlands")
    }) || lower.contains("united states");
    compact.starts_with(['(', '（']) || compact.contains('@') || has_country
        || compact.chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | '，' | '.' | '．' | '、' | '*' | '†' | '‡'))
        || ["大学", "学院", "研究院", "研究所", "实验室", "公司", "医院", "机构", "收稿日期", "修回日期",
            "基金项目", "作者简介", "通信作者", "通讯作者", "中图分类号", "文献标志码", "doi", "school", "college",
            "institute", "university", "laborator", "department", "academy", "hospital", "correspondingauthor"]
            .iter().any(|word| compact.contains(word))
}

/// 依据姓名长度和字符格式判断中西文姓名可信度。
fn plausible_name(name: &str) -> bool {
    if name.chars().any(is_cjk) {
        return (2..=6).contains(&name.chars().count()) && name.chars().all(|c| is_cjk(c) || c == '·');
    }
    let words: Vec<_> = name.split(|c: char| c.is_whitespace() || c == ',').filter(|word| !word.is_empty()).collect();
    (2..=6).contains(&words.len()) && words.iter().all(|word| {
        word.chars().next().is_some_and(char::is_uppercase) && word.chars().all(|c| c.is_alphabetic() || matches!(c, '.' | '\'' | '’' | '-' ))
    })
}

/// 从至少两页重复出现的页眉页脚识别期刊名，排除栏目名及作者。
pub(super) fn repeated_venue(pages: &[Vec<LayoutLine>], title: &str, authors: &[String]) -> String {
    let compact_title = title.split_whitespace().collect::<String>();
    let mut counts = BTreeMap::<String, usize>::new();
    for page in pages {
        let mut seen = BTreeSet::new();
        for line in publication_edges(page) {
            let compact = line.text.split_whitespace().collect::<String>();
            if front_matter(&compact) { continue; }
            if let Some(name) = english_venue_candidate(&line.text, title, authors) {
                seen.insert(name);
            }
            if is_metadata_line(&line.text) { continue; }
            for run in compact.split(|c| !is_cjk(c)) {
                let candidate = if compact.contains('卷') { run.trim_end_matches('第') } else { run };
                if !(3..=16).contains(&candidate.chars().count()) || candidate.ends_with('等')
                    || compact_title.contains(candidate) || authors.iter().any(|a| a == candidate) || front_matter(candidate) { continue; }
                seen.insert(candidate.to_owned());
            }
        }
        for candidate in seen { *counts.entry(candidate).or_default() += 1; }
    }
    counts.into_iter().filter(|(_, count)| *count >= 2)
        .max_by_key(|(name, count)| count * 100 + name.chars().count() + usize::from(name.ends_with(['报', '志', '刊']) || name.ends_with("通报")) * 20)
        .map(|(name, _)| name).unwrap_or_default()
}

/// 引文页仅取参考文献章节之前的页眉。
pub(super) fn publication_edges(page: &[LayoutLine]) -> impl Iterator<Item = &LayoutLine> {
    let boundary = page.iter().position(|line| reference_heading(&line.text));
    let front = &page[..boundary.unwrap_or(page.len())];
    let tail_start = if boundary.is_some() { front.len() } else { front.len().saturating_sub(3).max(3) };
    front.iter().take(3).chain(front.iter().skip(tail_start))
}

/// 从首页顶部刊头补提单页出现的期刊名（如中文刊头或 IEEE 顶栏）。
pub(super) fn front_page_venue(pages: &[Vec<LayoutLine>], title: &str, authors: &[String]) -> String {
    let Some(first) = pages.first() else { return String::new(); };
    for line in first.iter().take(4) {
        let compact = line.text.split_whitespace().collect::<String>();
        if is_chinese_journal_masthead(&compact) && !title.contains(&compact) { return compact; }
        if let Some(name) = english_venue_candidate(&line.text, title, authors) { return name; }
    }
    String::new()
}

/// 英文重复页眉去除卷期和页码后缀，排除 LaTeX 模板占位。
fn english_venue_candidate(line: &str, title: &str, authors: &[String]) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    if lower.contains("doi") || lower.contains("http") || lower.contains("latex class files")
        || line.contains(['[', ']']) { return None; }
    let trimmed = line.trim_start_matches(|c: char| c.is_ascii_digit() || c.is_whitespace());
    let t_lower = trimmed.to_ascii_lowercase();
    let end = [" vol.", " vol ", " volume ", " no.", " no ", " pp.", " pp ", ", vol"]
        .iter().filter_map(|marker| t_lower.find(marker)).min().unwrap_or(trimmed.len());
    let name = trimmed[..end].trim().trim_end_matches([',', ';', '，', '；']).trim();
    let name_lower = name.to_ascii_lowercase();
    if !["journal", "transactions", "proceedings", "bulletin", "letters", "review"].iter()
        .any(|keyword| name_lower.split(|c: char| !c.is_ascii_alphabetic()).any(|word| word == *keyword)) { return None; }
    if !(8..=100).contains(&name.len()) || title.to_ascii_lowercase().contains(&name_lower)
        || authors.iter().any(|a| a.eq_ignore_ascii_case(name)) { return None; }
    Some(name.to_owned())
}
