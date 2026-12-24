//! BibTeX 解析与导出（对齐 `js/bibtex.js`）。

mod fields;
mod files;
mod latex;
mod parse;

use litboard_model::PaperSnapshot;

/// 解析 BibTeX 文本为规范化文献列表。
pub fn parse_bibtex(input: &str) -> Vec<PaperSnapshot> {
    parse::entries(input)
        .into_iter()
        .enumerate()
        .map(|(seq, entry)| fields::paper_from_bib(entry, seq))
        .collect()
}

/// 将文献列表导出为标准 BibTeX 文本。
pub fn export_bibtex(papers: &[PaperSnapshot]) -> String {
    papers
        .iter()
        .filter(|p| p.deleted_at.is_none())
        .map(format_single_bib)
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// 将单篇文献组装为BibTeX条目。
fn format_single_bib(p: &PaperSnapshot) -> String {
    let key = if p.key.is_empty() {
        p.id.as_str()
    } else {
        &p.key
    };
    let mut lines = vec![format!("@{}{{{},", p.entry_type, key)];
    add_field(&mut lines, "title", &bib_escape(&p.title));
    add_creators(&mut lines, p);
    add_date_and_venue(&mut lines, p);
    add_publication(&mut lines, p);
    add_extras(&mut lines, p);
    lines.push("}".to_owned());
    lines.join("\n")
}

/// 将非空字段追加为引文格式行。
fn add_field(lines: &mut Vec<String>, name: &str, value: &str) {
    if !value.is_empty() {
        lines.push(format!("  {name} = {{{value}}},"));
    }
}

/// 导出作者和编辑者，兼容旧作者列表。
fn add_creators(lines: &mut Vec<String>, p: &PaperSnapshot) {
    let authors = creator_text(p, "author");
    let authors = if authors.is_empty() {
        bib_escape(&p.authors.join(" and "))
    } else {
        authors
    };
    add_field(
        lines,
        "author",
        &authors.replace(['\u{2010}', '\u{2011}', '\u{2212}'], "-"),
    );
    add_field(lines, "editor", &creator_text(p, "editor"));
}

/// 按日期精度及条目类型导出日期、期刊或书名。
fn add_date_and_venue(lines: &mut Vec<String>, p: &PaperSnapshot) {
    if !p.date.is_empty() && p.date != p.year.map(|y| y.to_string()).unwrap_or_default() {
        add_field(lines, "date", &bib_escape(&p.date));
    } else if let Some(year) = p.year {
        add_field(lines, "year", &year.to_string());
    }
    if p.entry_type != "book" {
        let venue_field = match p.entry_type.as_str() {
            "inproceedings" | "incollection" => "booktitle",
            _ if p.bibtex_flavor == "biblatex" => "journaltitle",
            _ => "journal",
        };
        add_field(lines, venue_field, &bib_escape(&p.venue));
    }
}

/// 导出出版信息、标识符和摘要等字段。
fn add_publication(lines: &mut Vec<String>, p: &PaperSnapshot) {
    let pages = p
        .pages
        .split_once('-')
        .filter(|(a, b)| a == b && a.bytes().all(|c| c.is_ascii_digit()))
        .map_or(p.pages.as_str(), |(a, _)| a);
    let place = if p.bibtex_flavor == "biblatex" {
        "location"
    } else {
        "address"
    };
    for (name, value) in [
        ("volume", p.volume.as_str()),
        ("number", &p.issue),
        ("pages", pages),
        ("publisher", &p.publisher),
        (place, &p.place),
        ("series", &p.series),
        ("issn", &p.issn),
        ("isbn", &p.isbn),
        ("edition", &p.edition),
        ("language", &p.language),
        ("doi", &p.doi),
        ("url", &p.url),
        ("abstract", &p.abstract_text),
        ("urldate", &p.access_date),
    ] {
        add_field(lines, name, &bib_escape(value));
    }
}

/// 导出字段名合法的扩展元数据，排除引用键。
fn add_extras(lines: &mut Vec<String>, p: &PaperSnapshot) {
    for (name, value) in &p.bibtex_extra {
        if !matches!(name.as_str(), "citationkey" | "citekey")
            && !name.is_empty()
            && name.len() <= 80
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
        {
            add_field(lines, name, &bib_escape(value));
        }
    }
}

/// 按创作者角色拼接姓名并保护机构名。
fn creator_text(p: &PaperSnapshot, role: &str) -> String {
    p.creators
        .iter()
        .filter(|c| c.creator_type == role)
        .map(|c| {
            if !c.name.is_empty() {
                format!("{{{}}}", bib_escape(&c.name))
            } else if c.given.is_empty() {
                bib_escape(&c.family)
            } else {
                format!("{}, {}", bib_escape(&c.family), bib_escape(&c.given))
            }
        })
        .collect::<Vec<_>>()
        .join(" and ")
}

/// 转义引文字段中的花括号、反斜线和波浪号。
fn bib_escape(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if matches!(ch, '{' | '}' | '\\' | '~') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}
