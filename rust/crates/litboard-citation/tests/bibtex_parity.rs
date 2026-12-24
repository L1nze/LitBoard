//! BibTeX / BibLaTeX 语法、字段与附件兼容性回归测试。

use litboard_citation::{export_bibtex, parse_bibtex};
use litboard_model::PaperSnapshot;

const BIBLATEX_SAMPLE: &str = r#"
        @string{jn = "Journal of " # {Synthetic Research}}
        % @article{ignored, title={Comment}}
        @comment{ @book{ignored, title={Comment}} }
        @article(sample,
          title = "An {\"{O}}verview of {Rust} (with \"quotes\")" # { \& Data},
          author = {M\'{u}ller, Jane AND {Research and Development Group}},
          editor = {Lin, Kai}, date={2024-02-29}, journaltitle=jn,
          issue=3, language={en}, issn={1234-5678}, isbn={978-0-123},
          location={Berlin}, series={Synthetic series}, edition={2},
          publisher={Synthetic Press}, urldate={2025-01-02},
          eprint={1234.5678}, file={accepted:C:\docs\one.pdf:PDF;
            notes:/tmp/two.pdf:PDF;relative.pdf:PDF}
        )
        @book{book, title={A Book}, editor={Doe, Jane}, year=2020}
    "#;

/// 验证嵌套字段、创作者及扩展元数据往返保留。
#[test]
fn biblatex_fields_and_nested_values_survive_import_and_export() {
    let papers = parse_bibtex(BIBLATEX_SAMPLE);
    assert_eq!(papers.len(), 2);
    let paper = &papers[0];
    assert_biblatex_creators_and_files(paper);
    assert_biblatex_metadata(paper);
    assert!(papers[1].authors.is_empty());
    assert_eq!(papers[1].creators[0].creator_type, "editor");
    let exported = export_bibtex(&papers);
    let reparsed = parse_bibtex(&exported);
    assert_eq!(reparsed[0].creators, paper.creators);
    assert_eq!(reparsed[0].date, paper.date);
    assert_eq!(reparsed[0].bibtex_extra, paper.bibtex_extra);
    assert_eq!(reparsed[0].issn, paper.issn);
}

/// 验证复杂姓名、标题转义及本地附件路径解析。
fn assert_biblatex_creators_and_files(paper: &PaperSnapshot) {
    assert_eq!(paper.title, "An Överview of Rust (with \"quotes\") & Data");
    assert_eq!(
        paper.authors,
        ["Múller, Jane", "Research and Development Group"]
    );
    assert_eq!(paper.creators.len(), 3);
    assert_eq!(paper.creators[2].creator_type, "editor");
    assert_eq!(paper.attachments.len(), 2);
    assert_eq!(paper.pdf_path, r"C:\docs\one.pdf");
    assert_eq!(paper.attachments[1].path, "/tmp/two.pdf");
}

/// 核验宏展开、日期和出版扩展元数据映射。
fn assert_biblatex_metadata(paper: &PaperSnapshot) {
    assert_eq!(paper.date, "2024-02-29");
    assert_eq!(paper.year, Some(2024));
    assert_eq!(paper.venue, "Journal of Synthetic Research");
    assert_eq!(paper.issue, "3");
    assert_eq!(paper.language, "en");
    assert_eq!(paper.issn, "1234-5678");
    assert_eq!(paper.isbn, "978-0-123");
    assert_eq!(paper.place, "Berlin");
    assert_eq!(paper.series, "Synthetic series");
    assert_eq!(paper.edition, "2");
    assert_eq!(paper.publisher, "Synthetic Press");
    assert_eq!(paper.access_date, "2025-01-02");
    assert_eq!(paper.bibtex_flavor, "biblatex");
    assert_eq!(paper.original_type, "article");
    assert_eq!(
        paper.bibtex_extra.get("eprint").map(String::as_str),
        Some("1234.5678")
    );
}

/// 验证残缺及注释条目被忽略，无效日期原样保留。
#[test]
fn malformed_or_non_entry_text_does_not_create_placeholder_papers() {
    assert!(
        parse_bibtex("mail@example.org {something} @article{broken, title={missing}").is_empty()
    );
    assert!(parse_bibtex(r#"@comment(@article{ignored,title={Comment}})"#).is_empty());
    let paper = parse_bibtex(r#"@article{x, title={Date}, date={2023 Spring}}"#).remove(0);
    assert_eq!(paper.year, Some(2023));
    assert_eq!(
        paper.bibtex_extra.get("date_raw").map(String::as_str),
        Some("2023 Spring")
    );
}

/// 验证标识符不受排版转义影响且仅提取本地附件。
#[test]
fn identifier_and_attachment_paths_do_not_undergo_latex_text_rewrites() {
    let paper = parse_bibtex(
        r#"@article(key,
        title={A literal \{brace\} and a (parenthesis)},
        doi={10.1234/a~b}, url={https://example.invalid/~sample},
        file={https://example.invalid/remote.pdf;local:/tmp/with spaces.pdf:PDF;
            file:///C:/docs/third.pdf;\\server\share\fourth.pdf;accepted:C\:\\docs\\escaped.pdf:PDF}
    )"#,
    )
    .remove(0);
    assert_eq!(paper.title, "A literal {brace} and a (parenthesis)");
    assert_eq!(paper.doi, "10.1234/a~b");
    assert_eq!(paper.url, "https://example.invalid/~sample");
    let paths: Vec<_> = paper.attachments.iter().map(|a| a.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "/tmp/with spaces.pdf",
            "C:/docs/third.pdf",
            r"\\server\share\fourth.pdf",
            r"C:\docs\escaped.pdf"
        ]
    );
}
