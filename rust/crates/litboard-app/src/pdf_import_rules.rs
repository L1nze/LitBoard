//! PDF 标题清洗、非标题噪声过滤、中文刊头识别与 arXiv 编号提取规则。

use super::{clean_cjk_whitespace, is_metadata_line, layout};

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

/// 清理标题中的汉字间空白、内联标签及末尾脚注标记。
pub(super) fn clean_title(text: &str) -> String {
    let stripped = strip_inline_markup(text);
    clean_cjk_whitespace(&stripped).trim_end_matches(['∗', '*', '†', '‡', '✩', '★']).trim().to_owned()
}

/// 剥离 PDF 元数据常见的简单 XML/HTML 内联格式标签。
pub(super) fn strip_inline_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('>') else { out.push_str(&rest[open..]); return out; };
        let tag = after[..close].trim().trim_start_matches('/').to_ascii_lowercase();
        if !matches!(tag.as_str(), "i" | "b" | "em" | "strong" | "sup" | "sub" | "italic" | "bold") {
            out.push_str(&rest[open..open + close + 2]);
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

/// 排除元数据、刊头、版权页脚、括号落款、项目符号及公式碎片。
pub(super) fn eligible_title(text: &str) -> bool {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    let compact = trimmed.split_whitespace().collect::<String>();
    let bracket_note = (trimmed.starts_with('（') && (trimmed.ends_with('）') || !trimmed.contains('）')))
        || (trimmed.starts_with('(') && (trimmed.ends_with(')') || !trimmed.contains(')')))
        || (trimmed.ends_with('）') && !trimmed.contains('（'))
        || (trimmed.ends_with(')') && !trimmed.contains('('))
        || (compact.chars().count() <= 24 && (compact.contains("月发布") || compact.contains("年发布") || compact.contains("日发布")));
    let copyright_or_noise = trimmed.contains('©') || lower.contains("copyright") || lower.contains("all rights reserved")
        || lower.contains("/$") || trimmed.starts_with(['•', '▪', '‣', '●', '■', '◆', '○'])
        || (trimmed.contains('=') && trimmed.chars().next().is_some_and(|c| c.is_ascii_digit()))
        || ["journal of latex class files", "contents lists available", "journal homepage:",
            "engineering notes", "article info", "preprint submitted to", "manuscript received"]
            .iter().any(|s| lower.contains(s));
    trimmed.chars().count() >= 4 && !is_metadata_line(trimmed) && !front_matter(trimmed)
        && !bracket_note && !copyright_or_noise && !is_chinese_journal_masthead(&compact)
        && !lower.starts_with("arxiv:") && !lower.starts_with("http://") && !lower.starts_with("https://")
        && !trimmed.chars().all(|c| c.is_ascii_digit() || c.is_ascii_punctuation() || c.is_whitespace())
}

/// 识别独立的中文期刊艺术字刊头（如“航空学报”“电光与控制”），排除普通学术题名。
pub(super) fn is_chinese_journal_masthead(compact: &str) -> bool {
    let len = compact.chars().count();
    (3..=10).contains(&len) && compact.chars().all(layout::is_cjk)
        && ["学报", "期刊", "杂志", "导报", "快报", "通报", "公报", "年报", "通讯", "科学报", "研究报", "技术报", "工程报", "大学报"]
            .iter().any(|suffix| compact.ends_with(suffix))
}

/// 从前五页（参考文献前）提取首个标准 arXiv 编号。
pub(super) fn arxiv_from_front(pages: &[Vec<&str>]) -> Option<String> {
    for page in pages {
        for line in page {
            if reference_heading(line) { return None; }
            if let Some(id) = extract_arxiv_id(line) { return Some(id); }
        }
    }
    None
}

/// 解析文本中的 `arXiv:YYMM.NNNNN[vN]` 编号（支持 `.pdf` / 句号结尾与多处出现）。
pub(super) fn extract_arxiv_id(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    for marker in ["arxiv:", "arxiv.org/abs/", "arxiv.org/pdf/"] {
        let mut rest = lower.as_str();
        while let Some(idx) = rest.find(marker) {
            rest = &rest[idx + marker.len()..];
            if let Some(id) = parse_arxiv_token(rest.trim_start()) { return Some(id); }
        }
    }
    None
}

/// 校验单个 arXiv 候选片段并去除合法版本号与 `.pdf` 后缀。
fn parse_arxiv_token(rest: &str) -> Option<String> {
    let raw = rest.split(|c: char| !c.is_ascii_alphanumeric() && c != '.').next()?;
    let token = raw.strip_suffix(".pdf").unwrap_or(raw).trim_end_matches('.');
    let (base, ver) = match token.split_once('v') {
        Some((b, v)) if !v.is_empty() && v.bytes().all(|x| x.is_ascii_digit()) => (b, v),
        Some(_) => return None,
        None => (token, ""),
    };
    let _ = ver;
    let (yymm, seq) = base.split_once('.')?;
    (yymm.len() == 4 && (4..=5).contains(&seq.len())
        && yymm.bytes().chain(seq.bytes()).all(|b| b.is_ascii_digit())).then(|| base.to_owned())
}

/// 从官方 `doi.org` 超链接提取标准 DOI（避免非 ASCII 偏移错位）。
pub(super) fn extract_doi_from_uri(uri: &str) -> Option<String> {
    let trimmed = uri.trim();
    let lower = trimmed.to_ascii_lowercase();
    let prefix = ["https://doi.org/", "http://doi.org/", "https://dx.doi.org/", "http://dx.doi.org/"]
        .into_iter().find(|p| lower.starts_with(p))?;
    crate::pdf_direct_import::extract_doi_from_text(&trimmed[prefix.len()..])
}

/// 识别行内显式 DOI 标签或 IEEE 标准 `Digital Object Identifier` 声明。
pub(super) fn extract_inline_doi(line: &str) -> Option<String> {
    let lower = line.to_ascii_lowercase();
    for marker in ["digital object identifier", "doi:", "doi：", "doi.org/"] {
        if let Some(pos) = lower.find(marker)
            && let Some(doi) = crate::pdf_direct_import::extract_doi_from_text(&line[pos + marker.len()..])
        {
            return Some(doi);
        }
    }
    None
}

/// 从首页超链接采集 DOI 与 arXiv 标识（与 Zotero 链接扫描对齐）。
pub(super) fn scan_page_links(uris: &[String], link_doi: &mut String, arxiv: &mut String) {
    for uri in uris {
        if link_doi.is_empty() && let Some(doi) = extract_doi_from_uri(uri) { *link_doi = doi; }
        if arxiv.is_empty() && let Some(id) = extract_arxiv_id(uri) { *arxiv = id; }
    }
}

/// 验证可用于自动检索的题名，过滤占位及路径。
pub(super) fn usable_lookup_title(title: &str) -> bool {
    let lower = title.to_ascii_lowercase();
    (4..=350).contains(&title.chars().count()) && title.chars().any(char::is_alphabetic)
        && !front_matter(title) && !is_metadata_line(title)
        && !["untitled", "document", "unknown", "pdf", "title"].contains(&lower.as_str())
        && !lower.starts_with("microsoft word") && !lower.starts_with("adobe acrobat")
        && !title.starts_with('/') && !title.contains('\\') && !title.contains("://")
        && ![".pdf", ".doc", ".docx", ".epub", ".odt", ".rtf"].iter().any(|suffix| lower.ends_with(suffix))
}

/// 识别以 DOI 编号或标识链接开头的文本行。
pub(super) fn doi_identifier_line(line: &str) -> bool {
    let lower = line.trim().to_ascii_lowercase();
    ["10.", "doi ", "doi.org/", "https://doi.org/", "http://doi.org/", "https://dx.doi.org/", "http://dx.doi.org/"]
        .iter().any(|prefix| lower.starts_with(prefix))
}

/// 识别中英文参考文献章节标题。
pub(super) fn reference_heading(line: &str) -> bool {
    let compact = line.split_whitespace().collect::<String>().to_ascii_lowercase();
    let heading = compact.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '、' | '．'));
    matches!(heading.trim_end_matches([':', '：']), "references" | "bibliography" | "参考文献" | "参考资料")
        || ["references:", "references：", "参考文献：", "参考文献:", "references[", "参考文献["].iter().any(|prefix| heading.starts_with(prefix))
}
