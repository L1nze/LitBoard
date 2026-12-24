//! BibTeX 字段向文献快照的映射。

use super::files::file_attachments;
use super::latex::clean_latex;
use super::parse::{Entry, Fields, fully_braced};
use litboard_model::{
    CreatorSnapshot, PaperSnapshot, normalize_date, normalize_paper, parse_creator_name,
};
use litboard_types::PaperId;

const MAPPED_FIELDS: &[&str] = &[
    "title",
    "author",
    "editor",
    "year",
    "date",
    "journal",
    "journaltitle",
    "booktitle",
    "doi",
    "url",
    "abstract",
    "volume",
    "number",
    "issue",
    "pages",
    "publisher",
    "issn",
    "isbn",
    "edition",
    "language",
    "file",
    "urldate",
    "accessdate",
    "lastchecked",
    "location",
    "address",
    "series",
];

/// 保护机构名中的 and，只在顶层拆分作者与编辑者。
fn creators(raw: &str, role: &str) -> Vec<CreatorSnapshot> {
    let mut result = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    let mut escaped = false;
    for (i, ch) in raw.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            'a' | 'A' if depth == 0 && i > start && is_and_separator(raw, i) => {
                result.extend(creator(&raw[start..i], role));
                start = i + 3;
            }
            _ => {}
        }
    }
    result.extend(creator(&raw[start..], role));
    result
}

/// 识别由空白包围的作者姓名分隔词。
fn is_and_separator(raw: &str, i: usize) -> bool {
    raw[..i].ends_with(char::is_whitespace)
        && raw
            .get(i..i + 3)
            .is_some_and(|s| s.eq_ignore_ascii_case("and"))
        && raw[i + 3..].starts_with(char::is_whitespace)
}

/// 从姓名文本构造个人或机构创作者。
fn creator(raw: &str, role: &str) -> Option<CreatorSnapshot> {
    let raw = raw.trim();
    let name = clean_latex(raw, false);
    let mut creator = if fully_braced(raw) && !name.is_empty() {
        CreatorSnapshot {
            creator_type: role.into(),
            family: String::new(),
            given: String::new(),
            name,
        }
    } else {
        parse_creator_name(&name)?
    };
    creator.creator_type = role.to_owned();
    Some(creator)
}

/// 按字段别名优先级取值并解码排版转义。
fn field(fields: &Fields, names: &[&str]) -> String {
    names
        .iter()
        .find_map(|name| fields.get(*name))
        .map_or_else(String::new, |v| {
            clean_latex(v, matches!(names[0], "doi" | "url"))
        })
}

/// 获取未经文本清洗的原始字段值。
fn raw_field<'a>(fields: &'a Fields, name: &str) -> &'a str {
    fields.get(name).map_or("", String::as_str)
}

/// 将引文条目映射为规范化文献快照。
pub(super) fn paper_from_bib(entry: Entry<'_>, seq: usize) -> PaperSnapshot {
    let f = &entry.fields;
    let id = PaperId::new(format!("p_bib_{}", seq + 1)).expect("bib id");
    let mut paper: PaperSnapshot =
        serde_json::from_value(serde_json::json!({"id": id.as_str()})).expect("base");
    paper.key = entry.key.to_owned();
    paper.entry_type = entry.kind.to_ascii_lowercase();
    paper.original_type = paper.entry_type.clone();
    if ["journaltitle", "date", "urldate"]
        .iter()
        .any(|name| f.contains_key(*name))
    {
        paper.bibtex_flavor = "biblatex".to_owned();
    }
    paper.title = field(f, &["title"]);
    paper.creators = creators(raw_field(f, "author"), "author");
    paper
        .creators
        .extend(creators(raw_field(f, "editor"), "editor"));
    map_publication(&mut paper, f);
    map_dates_and_extras(&mut paper, f);
    paper.attachments = file_attachments(raw_field(f, "file"));
    normalize_paper(&mut paper);
    paper
}

/// 按条目类型映射期刊或书名及出版元数据。
fn map_publication(paper: &mut PaperSnapshot, f: &Fields) {
    paper.venue = match paper.entry_type.as_str() {
        "book" => String::new(),
        "article" => field(f, &["journal", "journaltitle"]),
        "inproceedings" | "incollection" => field(f, &["booktitle"]),
        _ => field(f, &["journal", "journaltitle", "booktitle"]),
    };
    paper.volume = field(f, &["volume"]);
    paper.issue = field(f, &["number", "issue"]);
    paper.pages = field(f, &["pages"]);
    paper.publisher = field(f, &["publisher"]);
    paper.place = field(f, &["location", "address"]);
    paper.series = field(f, &["series"]);
    paper.issn = field(f, &["issn"]);
    paper.isbn = field(f, &["isbn"]);
    paper.edition = field(f, &["edition"]);
    paper.language = field(f, &["language"]);
    paper.doi = field(f, &["doi"]);
    paper.url = field(f, &["url"]);
    paper.abstract_text = field(f, &["abstract"]);
}

/// 提取日期、年份并保留未映射字段和无效日期。
fn map_dates_and_extras(paper: &mut PaperSnapshot, f: &Fields) {
    let raw_date = field(f, &["date"]);
    paper.date = normalize_date(&raw_date);
    let year = field(f, &["year", "date"]);
    let digits: String = year.chars().take_while(char::is_ascii_digit).collect();
    paper.year = digits.parse().ok();
    paper.access_date = field(f, &["urldate", "accessdate", "lastchecked"]);
    paper.bibtex_extra = f
        .iter()
        .filter(|(name, _)| !MAPPED_FIELDS.contains(&name.as_str()))
        .map(|(name, value)| (name.clone(), clean_latex(value, false)))
        .collect();
    if !raw_date.is_empty() && paper.date.is_empty() {
        paper.bibtex_extra.insert("date_raw".into(), raw_date);
    }
}
