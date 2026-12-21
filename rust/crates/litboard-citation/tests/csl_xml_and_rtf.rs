//! 纯 Rust CSL 1.0 XML 解析与 RTF 富文本输出测试（覆盖真实 Nature / APA / GB/T 7714 样式）。

#![forbid(unsafe_code)]

use litboard_citation::{
    CslCitationFormat, format_csl_bibliography, format_csl_bibliography_rtf, format_csl_citation,
    format_csl_citation_rtf, html_or_csl_to_rtf, parse_csl_xml,
};
use litboard_model::PaperSnapshot;
use std::path::PathBuf;

/// 构造测试用文献快照。
fn sample_paper(id: &str, title: &str, authors: &[&str], year: i64, venue: &str) -> PaperSnapshot {
    let mut p: PaperSnapshot = serde_json::from_str(&format!(r#"{{"id":"{id}"}}"#)).expect("paper");
    p.title = title.into();
    p.authors = authors.iter().map(|s| (*s).into()).collect();
    p.year = Some(year);
    p.venue = venue.into();
    p.pages = "10-20".into();
    p
}

/// 读取仓库内置真实 `.csl` 样式文件。
fn load_vendor_csl(name: &str) -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join("vendor/citeproc/styles")
        .join(name);
    std::fs::read_to_string(&root).unwrap_or_else(|e| panic!("read {}: {e}", root.display()))
}

#[test]
fn parses_real_nature_gbt_and_apa_csl_styles() {
    let nature = parse_csl_xml(&load_vendor_csl("nature.csl")).expect("nature.csl");
    assert_eq!(nature.title, "Nature");
    assert!(nature.id.contains("nature"));
    assert_eq!(nature.format, CslCitationFormat::Numeric);
    assert!(nature.citation_superscript);
    assert!(nature.italic_container);
    assert!(nature.italic_et_al);
    assert_eq!(nature.et_al_min, 6);
    assert_eq!(nature.et_al_use_first, 1);

    let gbt = parse_csl_xml(&load_vendor_csl("china-national-standard-gb-t-7714-2015-numeric.csl"))
        .expect("gbt numeric");
    assert_eq!(gbt.format, CslCitationFormat::Numeric);
    assert!(gbt.citation_superscript);
    assert_eq!(gbt.citation_prefix, "[");
    assert_eq!(gbt.citation_suffix, "]");

    let apa = parse_csl_xml(&load_vendor_csl("apa.csl")).expect("apa.csl");
    assert_eq!(apa.format, CslCitationFormat::AuthorDate);
    assert_eq!(apa.citation_prefix, "(");
    assert_eq!(apa.citation_suffix, ")");
    assert!(apa.sort_by_author);
}

#[test]
fn formats_numeric_superscript_and_author_date_with_rtf() {
    let gbt = parse_csl_xml(&load_vendor_csl("china-national-standard-gb-t-7714-2015-numeric.csl"))
        .expect("gbt");
    let apa = parse_csl_xml(&load_vendor_csl("apa.csl")).expect("apa");
    let p1 = sample_paper("p1", "Zero Copy PDF", &["Zhang, Wei", "Smith, Alice"], 2025, "Nature");
    let p2 = sample_paper("p2", "Attention Systems", &["Chen, Li"], 2024, "Science");

    let cite_html = format_csl_citation(&gbt, &[&p1, &p2], &[1, 2]);
    assert_eq!(cite_html, "<sup>[1,2]</sup>");
    let cite_rtf = format_csl_citation_rtf(&gbt, &[&p1, &p2], &[1, 2]);
    assert!(cite_rtf.starts_with(r"{\rtf1\ansi"));
    assert!(cite_rtf.contains(r"\super [1,2]\nosupersub"));

    let apa_cite = format_csl_citation(&apa, &[&p1, &p2], &[1, 2]);
    assert_eq!(apa_cite, "(Zhang & Smith, 2025; Chen, 2024)");

    let apa_bib = format_csl_bibliography(&apa, &[&p1, &p2]);
    assert_eq!(apa_bib.len(), 2);
    assert!(apa_bib[0].starts_with("Chen, Li"), "APA must sort by author: {:?}", apa_bib);
    assert!(apa_bib[0].contains("<i>Science</i>"));

    let bib_rtf = format_csl_bibliography_rtf(&apa, &[&p1, &p2]);
    assert!(bib_rtf[0].contains(r"\i Science\i0 "));
}

#[test]
fn rtf_converter_escapes_specials_entities_and_cjk() {
    let rtf = html_or_csl_to_rtf(
        r#"<sup>[1]</sup> <i>自然 &amp; Science</i> {test}\path"#,
    );
    assert!(rtf.starts_with(r"{\rtf1\ansi"));
    assert!(rtf.contains(r"\super [1]\nosupersub "));
    assert!(rtf.contains(r"\i "));
    assert!(rtf.contains(r"\i0 "));
    assert!(rtf.contains(r"\uc0\u"));
    assert!(rtf.contains(r"\{test\}\\path"));
    assert!(rtf.contains("& Science"));
    assert!(parse_csl_xml("<not-csl/>").is_err());
}
