//! PDF 出版信息的本地标签、期刊页眉和文章编号解析。

use super::{heading_boundary, labeled_value, layout, layout::LayoutLine, reference_heading};
use litboard_model::PaperSnapshot;

/// 优先题录标签，再使用首发引文及版面出版信息。
pub(super) fn fill_publication(paper: &mut PaperSnapshot, pages: &[Vec<LayoutLine>], lines: &[Vec<&str>]) {
    let front = publication_front(lines);
    let (venue, citation_year) = citation_publication(&front, &paper.title).unwrap_or_default();
    let reference_page = lines.iter().position(|page| page.iter().any(|line| reference_heading(line)));
    let headers = &pages[..reference_page.map_or(pages.len(), |i| i + 1).min(pages.len())];
    paper.venue = labeled_value(&front, &["journal", "venue", "conference", "期刊", "杂志", "会议"])
        .or_else(|| (!venue.is_empty()).then_some(venue))
        .unwrap_or_else(|| {
            let repeated = layout::repeated_venue(headers, &paper.title, &paper.authors);
            if repeated.is_empty() { layout::front_page_venue(headers, &paper.title, &paper.authors) } else { repeated }
        });
    paper.year = labeled_value(&front, &["year", "publicationdate", "date", "年份", "出版日期", "网络首发日期", "网络首发时间"])
        .as_deref().and_then(parse_year)
        .or_else(|| date_label_year(&front, &["网络首发日期", "网络首发时间"]))
        .or_else(|| front.iter().flatten().find_map(|line| chinese_publication_year(line)))
        .or(citation_year)
        .or_else(|| labeled_value(&front, &["引用格式", "citation"]).as_deref().and_then(citation_year_suffix));
    paper.volume = labeled_value(&front, &["volume", "vol.", "卷"]).unwrap_or_default();
    paper.issue = labeled_value(&front, &["issue", "no.", "期"]).unwrap_or_default();
    paper.pages = labeled_value(&front, &["pages", "pp.", "页码"]).unwrap_or_default();
    paper.issn = labeled_value(&front, &["issn"]).unwrap_or_default();
    for page in &front { fill_page_publication(paper, page); }
    fill_edge_publication(paper, headers, &front);
}

/// 页眉页脚补出版信息，收稿年只作末级回退。
fn fill_edge_publication(paper: &mut PaperSnapshot, pages: &[Vec<LayoutLine>], front: &[Vec<&str>]) {
    let edges: Vec<Vec<&str>> = pages.iter().map(|page| {
        layout::publication_edges(page).map(|line| line.text.as_str()).collect()
    }).collect();
    for page in &edges {
        for line in page {
            if publication_line(paper, line) { fill_volume_issue(paper, line); }
        }
    }
    if paper.year.is_none() {
        paper.year = date_label_year(front, &["收稿日期"])
            .or_else(|| date_label_year(&edges, &["收稿日期"]))
            .or_else(|| first_header_year(front));
    }
}

/// 从首页正文前的顶部刊头提取四位出版年份（如 MARCH 2026 / Jun. 15 2023）。
fn first_header_year(front: &[Vec<&str>]) -> Option<i64> {
    const MONTHS: &[&str] = &[
        "jan", "january", "feb", "february", "mar", "march", "apr", "april", "may", "jun", "june",
        "jul", "july", "aug", "august", "sep", "sept", "september", "oct", "october", "nov", "november", "dec", "december",
    ];
    front.first()?.iter().take(3).find_map(|line| {
        let lower = line.to_ascii_lowercase();
        if lower.contains("latex class files") { return None; }
        let has_month = lower.split(|c: char| !c.is_ascii_alphabetic()).any(|w| MONTHS.contains(&w));
        (has_month || lower.contains("vol.") || lower.contains("automatica")).then(|| parse_year(line)).flatten()
    })
}

/// 正文章节及参考文献不参与题录回退。
fn publication_front<'a>(lines: &[Vec<&'a str>]) -> Vec<Vec<&'a str>> {
    let mut front = Vec::new();
    for page in lines {
        let boundary = page.iter().position(|line| reference_heading(line) || heading_boundary(line));
        front.push(page[..boundary.unwrap_or(page.len())].to_vec());
        if boundary.is_some() { break; }
    }
    front
}

/// 匹配有冒号或无冒号的中文出版日期。
fn date_label_year(lines: &[Vec<&str>], labels: &[&str]) -> Option<i64> {
    labeled_value(lines, labels).as_deref().and_then(parse_year).or_else(|| {
        lines.iter().flatten().find_map(|line| {
            let compact = line.split_whitespace().collect::<String>();
            let tail = labels.iter().find_map(|label| compact.strip_prefix(label))?;
            let tail = tail.trim_start_matches([':', '：']);
            tail.get(..4).filter(|year| year.bytes().all(|b| b.is_ascii_digit())).and_then(parse_year)
        })
    })
}

/// 识别页眉的中文出版年月。
fn chinese_publication_year(line: &str) -> Option<i64> {
    let (prefix, month) = line.split_once('年')?;
    let year = prefix.trim_end();
    let year = year.get(year.len().saturating_sub(4)..)?;
    let month = month.trim().split_once('月')?.0.trim();
    if !year.bytes().all(|b| b.is_ascii_digit()) || !month.parse::<u32>().is_ok_and(|n| (1..=12).contains(&n)) { return None; }
    if prefix.trim() != year && !["学报", "期刊", "杂志", "通报"].iter().any(|name| prefix.contains(name)) { return None; }
    parse_year(year)
}

/// 从单页文章编号、ISSN及卷期标签补齐出版信息。
fn fill_page_publication(paper: &mut PaperSnapshot, page: &[&str]) {
    let compact = page.join("").split_whitespace().collect::<String>();
    for line in page {
        let compact_line = line.split_whitespace().collect::<String>();
        if let Some((_, code)) = compact_line.split_once("文章编号") {
            fill_article_code(paper, code.trim_start_matches([':', '：']));
        }
    }
    if let Some((_, code)) = compact.split_once("文章编号") {
        fill_article_code(paper, code.trim_start_matches([':', '：']));
    }
    if paper.issn.is_empty() { paper.issn = find_issn(&compact).unwrap_or_default(); }
    for line in page {
        if publication_line(paper, line) || line.contains('卷') && line.trim_end().ends_with('期') {
            fill_volume_issue(paper, line);
        }
    }
}

/// 从文本中的ISSN标识提取格式有效的刊号。
fn find_issn(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let (_, tail) = lower.split_once("j.issn.").or_else(|| lower.split_once("issn"))?;
    tail.trim_start_matches([':', '：']).get(..9).filter(|s| valid_issn(s)).map(str::to_ascii_uppercase)
}

/// 仅从自身题名或明确引用格式中读取刊名和年份。
fn citation_publication(lines: &[Vec<&str>], title: &str) -> Option<(String, Option<i64>)> {
    let title = title.split_whitespace().collect::<String>().to_lowercase();
    let labeled = labeled_value(lines, &["引用格式", "citation"]);
    labeled.as_deref().and_then(parse_citation_publication).or_else(|| {
        lines.iter().flatten().find_map(|line| {
            let compact = line.split_whitespace().collect::<String>().to_lowercase();
            let labeled = compact.starts_with("引用格式");
            (labeled || !title.is_empty() && compact.contains(&title) && !compact.starts_with('['))
                .then(|| parse_citation_publication(line)).flatten()
        })
    })
}

/// 分离引文的期刊标记、刊名及年。
fn parse_citation_publication(line: &str) -> Option<(String, Option<i64>)> {
    let rest = line.match_indices('[').find_map(|(start, _)| {
        let (marker, rest) = line[start + 1..].split_once(']')?;
        let compact = marker.split_whitespace().collect::<String>().to_ascii_uppercase();
        matches!(compact.as_str(), "J" | "J/OL").then_some(rest)
    })?;
    let rest = rest.trim().trim_start_matches(['．', '.']).trim();
    let (venue, tail) = citation_venue_parts(rest);
    if !(2..=100).contains(&venue.chars().count()) || !venue.chars().any(char::is_alphabetic) { return None; }
    Some((venue.to_owned(), citation_year_suffix(tail)))
}

/// 年份须是引文分隔符后的独立四位数字。
fn citation_year_suffix(text: &str) -> Option<i64> {
    text.split([',', '，', '．', '.', '；', ';']).find_map(|part| {
        let part = part.trim();
        let year = part.get(..4)?;
        (year.bytes().all(|b| b.is_ascii_digit()) && part[4..].trim().is_empty()).then(|| parse_year(year)).flatten()
    })
}

/// 刊名允许英文空格，年份和卷期由后缀分离。
fn citation_venue_parts(rest: &str) -> (&str, &str) {
    let mut end = rest.find([',', '，', ';', '；', '．', '。']).unwrap_or(rest.len());
    if let Some((dot, _)) = rest[..end].match_indices('.').find(|(i, _)| parse_year(rest[*i + 1..end].trim()).is_some_and(|_| rest[*i + 1..end].trim().len() == 4)) {
        end = dot;
    }
    let before = rest[..end].trim_end_matches('.').trim();
    let year = before.split_whitespace().find(|word| {
        word.get(..4).is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit()) && parse_year(s).is_some())
    });
    if let Some(year) = year && let Some(pos) = before.find(year) {
        return (before[..pos].trim_end_matches(['.', ' ']), &rest[pos..]);
    }
    (before, &rest[end..])
}

/// 从文本提取有效范围内的四位出版年份。
fn parse_year(value: &str) -> Option<i64> {
    value.split(|c: char| !c.is_ascii_digit()).find_map(|part| {
        let year = part.parse::<i64>().ok()?;
        (part.len() == 4 && (1000..=3000).contains(&year)).then_some(year)
    })
}

/// 识别独立卷期及年月页脚。
pub(super) fn publication_footer(line: &str) -> bool {
    let lower = line.trim().to_ascii_lowercase();
    let compact = lower.split_whitespace().collect::<String>();
    compact.starts_with('第') && compact.contains('卷')
        || english_tail(&lower, "vol").is_some() && (lower.starts_with("vol")
            || english_tail(&lower, "no").is_some() && lower.get(..4).is_some_and(|s| parse_year(s).is_some()))
        || (lower.starts_with("pp") || lower.starts_with('页')) && page_range(&lower).is_some()
}

/// 已识别刊名开头的页眉也可提供卷期页码。
fn publication_line(paper: &PaperSnapshot, line: &str) -> bool {
    let lower = line.trim_start().to_lowercase();
    let compact = lower.split_whitespace().collect::<String>();
    publication_footer(line) || !paper.venue.is_empty() && lower.starts_with(&paper.venue.to_lowercase())
        || !paper.volume.is_empty() && (lower.starts_with("no") && english_tail(&lower, "no").is_some()
            || compact.starts_with('第') && decimal_after(&compact, "第", "期").is_some())
}

/// 从独立出版行补齐卷期及页码范围。
fn fill_volume_issue(paper: &mut PaperSnapshot, line: &str) {
    let compact = line.split_whitespace().collect::<String>();
    let lower = line.to_ascii_lowercase();
    if paper.volume.is_empty()
        && let Some(volume) = english_number(&lower, "vol").or_else(|| decimal_after(&compact, "第", "卷")) {
        paper.volume = volume;
    }
    if paper.issue.is_empty()
        && let Some(issue) = english_number(&lower, "no")
            .or_else(|| compact.split_once('卷').and_then(|(_, rest)| decimal_after(rest, "第", "期")))
            .or_else(|| decimal_after(&compact, "第", "期")) {
        paper.issue = issue;
    }
    if lower.contains("vol") && paper.year.is_none() {
        paper.year = lower.split_once("vol").and_then(|(prefix, _)| prefix.split_whitespace().last()).and_then(parse_year);
    }
    if paper.pages.is_empty() { paper.pages = page_range(&lower).unwrap_or_default(); }
}

/// 完整英文缩写后允许点号和空格。
fn english_tail<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.match_indices(prefix).find_map(|(i, _)| {
        let previous = text[..i].chars().next_back();
        if previous.is_some_and(|c| c.is_ascii_alphabetic()) { return None; }
        let tail = text[i + prefix.len()..].trim_start();
        let tail = tail.strip_prefix('.').unwrap_or(tail).trim_start();
        tail.starts_with(|c: char| c.is_ascii_digit()).then_some(tail)
    })
}

/// 提取英文卷号或期号。
fn english_number(text: &str, prefix: &str) -> Option<String> {
    let tail = english_tail(text, prefix)?;
    let len = tail.bytes().take_while(u8::is_ascii_digit).count();
    Some(tail[..len].parse::<u32>().ok()?.to_string())
}

/// 提取中英文范围并校验页序。
fn page_range(text: &str) -> Option<String> {
    let tail = english_tail(text, "pp").or_else(|| text.split_once('页').map(|(_, tail)| tail.trim()))?;
    let (first, tail) = tail.split_once(['-', '–', '—', '至'])?;
    let first = first.trim().parse::<u32>().ok()?;
    let tail = tail.trim_start();
    let len = tail.bytes().take_while(u8::is_ascii_digit).count();
    let last = tail[..len].parse::<u32>().ok()?;
    (first > 0 && first <= last).then(|| format!("{first}-{last}"))
}

/// 读取指定前后缀限定的数字并规范化其表示。
fn decimal_after(text: &str, prefix: &str, suffix: &str) -> Option<String> {
    let (_, tail) = text.split_once(prefix)?;
    let len = tail.bytes().take_while(u8::is_ascii_digit).count();
    if len == 0 || !tail[len..].starts_with(suffix) { return None; }
    Some(tail[..len].parse::<u32>().ok()?.to_string())
}

/// 校验ISSN的长度、连字符及末位字符格式。
fn valid_issn(issn: &str) -> bool {
    issn.len() == 9 && issn.as_bytes().iter().enumerate().all(|(i, b)| {
        if i == 4 { *b == b'-' } else { b.is_ascii_digit() || (i == 8 && matches!(b, b'x' | b'X')) }
    })
}

/// 识别 GB/T 7713 文章编号 ISSN(年)期-起始页-页数，即使后续还有其他标签。
fn fill_article_code(paper: &mut PaperSnapshot, code: &str) {
    let Some((issn, rest)) = code.split_once(['(', '（']) else { return };
    let Some((year, suffix)) = rest.split_once([')', '）']) else { return };
    let mut parts = suffix.splitn(3, '-');
    let (Some(issue), Some(first), Some(count)) = (parts.next(), parts.next(), parts.next()) else { return };
    let count_len = count.bytes().take_while(u8::is_ascii_digit).count();
    let (Ok(issue), Ok(first), Ok(count)) = (issue.parse::<u32>(), first.parse::<u32>(), count[..count_len].parse::<u32>()) else { return };
    if !valid_issn(issn) || parse_year(year).is_none() || first == 0 || !(1..=60).contains(&count) { return; }
    if paper.issn.is_empty() { paper.issn = issn.to_owned(); }
    if paper.year.is_none() { paper.year = parse_year(year); }
    if paper.issue.is_empty() { paper.issue = issue.to_string(); }
    if paper.pages.is_empty() && let Some(last) = first.checked_add(count - 1) {
        paper.pages = format!("{first}-{last}");
    }
}
