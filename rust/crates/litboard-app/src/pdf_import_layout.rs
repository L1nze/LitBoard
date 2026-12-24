//! PDF 前几页的版面标题、作者和重复页眉识别。

use super::{clean_cjk_whitespace, is_metadata_line, label_value, reference_heading, split_authors};
use litboard_pdf_sys::RawTextLine;
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct LayoutLine {
    pub(super) text: String,
    size: f32,
    top: f64,
    left: f64,
}

/// 按页面视觉顺序聚合同一行的文字片段，保留字体大小。
pub(super) fn visual_lines(raw: &[RawTextLine]) -> Vec<LayoutLine> {
    let mut fragments: Vec<_> = raw.iter().filter(|line| !line.text.trim().is_empty()).map(|line| LayoutLine {
        text: line.text.clone(), size: line.sizes.iter().copied().fold(0.0, f32::max),
        top: line.bbox[1], left: line.bbox[0],
    }).collect();
    fragments.sort_by(|a, b| a.top.total_cmp(&b.top).then_with(|| a.left.total_cmp(&b.left)));
    let mut rows: Vec<Vec<LayoutLine>> = Vec::new();
    for fragment in fragments {
        if let Some(row) = rows.last_mut() && (row[0].top - fragment.top).abs() <= 2.5 {
            row.push(fragment);
        } else {
            rows.push(vec![fragment]);
        }
    }
    rows.into_iter().map(|mut row| {
        row.sort_by(|a, b| a.left.total_cmp(&b.left));
        let text = row.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ");
        LayoutLine { text: clean_cjk_whitespace(&text), size: row.iter().map(|l| l.size).fold(0.0, f32::max),
            top: row.iter().map(|l| l.top).fold(f64::INFINITY, f64::min), left: row[0].left }
    }).collect()
}

/// 判断字符是否处于基本汉字区间。
pub(super) fn is_cjk(c: char) -> bool { ('\u{4e00}'..='\u{9fff}').contains(&c) }

/// 首发说明、期刊封面、投稿指南等常见非标题行。
pub(super) fn front_matter(text: &str) -> bool {
    let compact = text.split_whitespace().collect::<String>();
    let lower = compact.to_ascii_lowercase();
    ["网络首发", "首发论文", "录用定稿", "排版定稿", "整期汇编定稿", "出版确认", "出版管理条例",
        "期刊出版管理规定", "征稿简则", "投稿须知", "稿约", "目次", "目录", "引用格式", "基金项目",
        "作者简介", "通信作者", "通讯作者", "收稿日期", "修回日期", "中图分类号", "文献标志码", "文献标识码"]
        .iter().any(|signal| compact.contains(signal))
        || ["研究与设计", "研究与开发", "研究论文", "技术研究", "技术应用", "综述栏目", "参考文献"].contains(&compact.as_str())
        || ["issn", "isbn", "cn"].iter().any(|label| lower.strip_prefix(label).is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit() || c == ':' || c == '：')))
        || lower.starts_with("doi:") || lower.starts_with("doi：")
        || (compact.starts_with('《') && compact.ends_with('》') && compact.chars().count() <= 30)
        || ["tableofcontents", "callforpapers", "submissionguidelines", "copyrightnotice", "acceptedmanuscript",
            "references", "introduction", "abstract", "keywords"].contains(&lower.as_str())
        || ["引言", "前言", "结论", "摘要", "关键词"].contains(&compact.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.'))
}

/// 清理标题中的汉字间空白及末尾脚注标记。
pub(super) fn clean_title(text: &str) -> String {
    clean_cjk_whitespace(text).trim_end_matches(['∗', '*', '†', '‡']).trim().to_owned()
}

pub(super) struct TitleCandidate {
    pub(super) text: String,
    page: usize,
    end: usize,
    score: f32,
    pub(super) reliable: bool,
}

/// 从前五页选取最大字号的连续标题行；同字号页面保留首个可用正文行。
pub(super) fn guess_title(pages: &[Vec<LayoutLine>]) -> Option<TitleCandidate> {
    pages.iter().enumerate().filter_map(|(page, lines)| title_from_page(page, lines))
        .max_by(|a, b| a.score.total_cmp(&b.score).then_with(|| b.page.cmp(&a.page)))
}

/// 依据页面字号和版面筛选标题候选并计算可信度。
fn title_from_page(page: usize, lines: &[LayoutLine]) -> Option<TitleCandidate> {
    let max_size = lines.iter().filter(|l| l.text.chars().count() > 1).map(|l| l.size).fold(0.0, f32::max);
    if max_size == 0.0 { return None; }
    let largest = |line: &LayoutLine| line.size >= max_size - 0.5;
    let is_prominent_cover = lines.iter().filter(|l| largest(l)).any(|l| cover_banner(&l.text));
    if is_prominent_cover { return None; }
    let start = lines.iter().position(|line| largest(line) && eligible_title(&line.text))?;
    let hierarchy = lines.iter().any(|line| line.size < max_size - 0.5);
    let (end, text) = collect_title_lines(lines, start, max_size, hierarchy);
    let text = clean_title(&text);
    if !(4..=350).contains(&text.chars().count()) || front_matter(&text) { return None; }
    let score = score_title(&text, max_size, page, hierarchy);
    let reliable = hierarchy && start <= 4 && score >= 40.0 && lines[end + 1..].iter().any(|line| {
        line.size < max_size - 0.5 && label_value(&line.text, &["abstract", "summary", "摘要"]).is_some()
    });
    Some(TitleCandidate { text, page, end, score, reliable })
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

/// 排除元数据、网址及无意义符号等非标题行。
fn eligible_title(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    text.chars().count() >= 4 && !is_metadata_line(text) && !front_matter(text)
        && !lower.starts_with("arxiv:") && !lower.starts_with("http://") && !lower.starts_with("https://")
        && !text.chars().all(|c| c.is_ascii_digit() || c.is_ascii_punctuation() || c.is_whitespace())
}

/// 从标题末行与摘要之间找裸姓名行，过滤单位、脚注、通信作者、纯角标等行。
pub(super) fn authors_from_layout(pages: &[Vec<LayoutLine>], title: &TitleCandidate) -> Vec<String> {
    let Some(lines) = pages.get(title.page) else { return Vec::new(); };
    let band = &lines[title.end + 1..];
    let Some(abstract_index) = band.iter().position(|line| label_value(&line.text, &["abstract", "summary", "摘要"]).is_some()) else { return Vec::new(); };
    band[..abstract_index].iter().filter(|line| !author_band_noise(&line.text)).find_map(|line| {
        let names = split_authors(&line.text);
        (!names.is_empty() && names.iter().all(|n| plausible_name(n))).then_some(names)
    }).unwrap_or_default()
}

/// 识别作者区域中的机构、脚注及其他非姓名行。
pub(super) fn author_band_noise(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let compact = lower.split_whitespace().collect::<String>();
    compact.starts_with(['(', '（']) || compact.chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | '，' | '.' | '．' | '、' | '*' | '†' | '‡'))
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

/// 英文重复页眉去除卷期和页码后缀。
fn english_venue_candidate(line: &str, title: &str, authors: &[String]) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    if lower.contains("doi") || lower.contains("http") || line.contains(['[', ']']) { return None; }
    let end = [" vol.", " vol ", " volume ", " no.", " no ", " pp.", " pp "].iter()
        .filter_map(|marker| lower.find(marker)).min().unwrap_or(line.len());
    let name = line[..end].trim().trim_end_matches([',', ';', '，', '；']).trim();
    let name_lower = name.to_ascii_lowercase();
    if !["journal", "transactions", "proceedings", "bulletin", "letters", "review"].iter()
        .any(|keyword| name_lower.split(|c: char| !c.is_ascii_alphabetic()).any(|word| word == *keyword)) { return None; }
    if !(8..=100).contains(&name.len()) || title.to_ascii_lowercase().contains(&name_lower)
        || authors.iter().any(|a| a.eq_ignore_ascii_case(name)) { return None; }
    Some(name.to_owned())
}
