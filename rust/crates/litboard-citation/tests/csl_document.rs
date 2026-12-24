//! 对照 Electron v1.1.0 的真实样式输出并覆盖文档上下文。

use litboard_citation::{
    CslCite, CslRendered, export_csl_json, html_or_csl_to_rtf, parse_csl_xml, parse_json_import,
    preset_csl_style, render_csl_document, JsonImportPayload,
};
use litboard_model::PaperSnapshot;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Baseline {
    style_id: String,
    first: String,
    located: String,
    bib: Vec<String>,
    ref_text: Vec<String>,
}

/// 构造合成题录并沿用快照默认值。
fn paper(id: &str, title: &str, author: &str) -> PaperSnapshot {
    serde_json::from_value(json!({"id": id, "title": title, "authors": [author], "year": 2024, "venue": "Archive"})).expect("synthetic paper")
}

/// 忽略旧包装标签和排版换行以比对内容。
fn visible_html(html: &str) -> String {
    html.trim().replace("</div><div class=\"csl-right-inline\">", " ")
        .replace("<div class=\"csl-left-margin\">", "")
        .replace("<div class=\"csl-entry\">", "")
        .replace("</div>", "").replace('\n', "").trim().to_owned()
}

/// 逐一锁定十一种样式的引文、页码和书目格式。
#[test]
fn old_styles_match_citations_pages_and_rich_bibliography() {
    let fixture = include_str!("fixtures/csl/v1-rendered.json");
    let rows: Vec<Baseline> = serde_json::from_str(fixture).expect("v1.1.0 citeproc evidence");
    assert_eq!(rows.len(), 11);
    let paper = paper("paper", "Source", "Chen, San");
    let plain = CslCite::new(&paper);
    let located = CslCite { locator: "12", label: "page", ..plain };
    for row in rows {
        let style = preset_csl_style(&row.style_id);
        let result = render_csl_document(&style, &[vec![plain], vec![located]])
            .unwrap_or_else(|err| panic!("{}: {err}", row.style_id));
        assert_eq!(result.citations, [row.first, row.located], "{} citations", row.style_id);
        let html: Vec<_> = result.bibliography.iter().map(|s| visible_html(s)).collect();
        assert_eq!(html, row.bib.iter().map(|s| visible_html(s)).collect::<Vec<_>>(), "{} bibliography", row.style_id);
        let plain: Vec<_> = html.iter().map(|s| s.replace("<i>", "").replace("</i>", "")).collect();
        assert_eq!(plain, row.ref_text, "{} plain bibliography", row.style_id);
    }
}

/// 同姓同年条目跨簇消歧且按标题排序。
#[test]
fn author_year_suffixes_and_bibliography_are_document_scoped() {
    let alpha = paper("alpha", "Alpha", "Chen, San");
    let beta = paper("beta", "Beta", "Chen, San");
    let alpha = CslCite::new(&alpha);
    let beta = CslCite::new(&beta);
    let result = render_csl_document(&preset_csl_style("apa"), &[vec![beta], vec![alpha], vec![beta]])
        .expect("APA document");
    assert_eq!(result.citations, ["(Chen, 2024b)", "(Chen, 2024a)", "(Chen, 2024b)"]);
    assert!(result.bibliography[0].contains("(2024a). Alpha."));
    assert!(result.bibliography[1].contains("(2024b). Beta."));
}

/// 重复引用同编号，相同引用键可独立编号。
#[test]
fn reuse_numeric_citations_by_internal_identity() {
    let mut one = paper("one", "Beta", "Smith, Ada");
    let mut two = paper("two", "Alpha", "Chen, San");
    one.key = "shared".into();
    two.key = one.key.clone();
    let one = CslCite::new(&one);
    let two = CslCite::new(&two);
    let doc = render_csl_document(&preset_csl_style("gbt7714"), &[vec![one], vec![two, one], vec![], vec![two]])
        .expect("GB/T document");
    assert_eq!(doc.citations, ["<sup>[1]</sup>", "<sup>[1,2]</sup>", "", "<sup>[2]</sup>"]);
    assert_eq!(doc.bibliography.len(), 2);
    assert!(doc.bibliography[0].contains("Beta[J]"));
    assert!(html_or_csl_to_rtf(&doc.citations[0]).contains(r"\super [1]\nosupersub"));
    assert!(html_or_csl_to_rtf(&doc.bibliography[0]).contains(r"[1]\tab "));
    assert_eq!(render_csl_document(&preset_csl_style("gbt7714"), &[]), Ok(CslRendered::default()));
}

/// 引文附加文字与作者抑制随相应条目输出。
#[test]
fn citation_affixes_locator_labels_and_suppression_follow_sorted_items() {
    let alpha = paper("alpha", "Alpha", "Chen, San");
    let beta = paper("beta", "Beta", "Smith, Ada");
    let first = CslCite { locator: "12–14", label: "page", prefix: "see", suffix: ", <b>& test", suppress_author: true, ..CslCite::new(&alpha) };
    let second = CslCite { locator: "2", label: "chapter", prefix: "also ", ..CslCite::new(&beta) };
    let result = render_csl_document(&preset_csl_style("apa"), &[vec![second, first]])
        .expect("annotated APA document");
    assert_eq!(result.citations, ["(see 2024, pp. 12–14, &lt;b&gt;&amp; test; also Smith, 2024, Chapter 2)"]);
    assert!(result.bibliography[0].starts_with("Chen, S."));
    let bad_label = CslCite { label: "imaginary", ..first };
    assert!(render_csl_document(&preset_csl_style("apa"), &[vec![bad_label]]).is_err());
}

/// 保留 IEEE 前后缀与编号括号的位置。
#[test]
fn ieee_affix_punctuation_matches_legacy() {
    let source = paper("paper", "Alpha", "Chen, San");
    let item = CslCite { locator: "12", prefix: "e.g.", suffix: "(important)", ..CslCite::new(&source) };
    let chinese = CslCite { prefix: "例", ..item };
    let rendered = render_csl_document(&preset_csl_style("ieee"), &[vec![item], vec![chinese]])
        .expect("IEEE affixes");
    assert_eq!(rendered.citations, ["e.g. [1, p. 12] (important)", "例[1, p. 12] (important)"]);
}

/// 国标保留姓名原序、卷期页及论文类型。
#[test]
fn chinese_mixed_names_thesis_and_journal_fields() {
    let mut article = paper("mixed", "合成条目", "张三");
    article.authors.extend(["Smith, Ada".into(), "李四".into(), "Chen, San".into()]);
    article.language = "zh-CN".into();
    article.venue = "合成学刊".into();
    article.volume = "7".into();
    article.issue = "2".into();
    article.pages = "10-19".into();
    let mut thesis = paper("thesis", "合成博士论文", "王小明");
    thesis.entry_type = "phdthesis".into();
    thesis.venue = "合成大学".into();
    thesis.place = "北京".into();
    let clusters = [vec![CslCite::new(&article), CslCite::new(&thesis)]];
    let gb = render_csl_document(&preset_csl_style("gbt7714"), &clusters).expect("GB/T");
    assert!(gb.bibliography[0].contains("张三, Smith A, 李四"), "{:?}", gb.bibliography);
    assert!(gb.bibliography[0].contains("等"), "{:?}", gb.bibliography);
    assert!(gb.bibliography[0].contains("7(2): 10-19"), "{:?}", gb.bibliography);
    assert!(gb.bibliography[1].contains("王小明"));
    assert!(gb.bibliography[1].contains("合成博士论文[D]. 北京: 合成大学, 2024."), "{:?}", gb.bibliography);
    let mla = render_csl_document(&preset_csl_style("mla"), &clusters).expect("MLA alias");
    assert!(mla.citations[0].contains("张三"));
    assert!(!mla.citations[0].contains("2024"));
}

/// 硕博学位名称与学校可由旧条目类型恢复。
#[test]
fn apa_projects_thesis_degree_and_school() {
    let mut doctoral = paper("doctoral", "Doctoral Study", "Chen, San");
    doctoral.entry_type = "phdthesis".into();
    doctoral.venue = "Sample University".into();
    let mut masters = paper("masters", "Graduate Study", "Smith, Ada");
    masters.entry_type = "mastersthesis".into();
    masters.publisher = "Test University".into();
    masters.venue.clone_from(&masters.publisher);
    let clusters = [vec![CslCite::new(&doctoral), CslCite::new(&masters)]];
    let apa = render_csl_document(&preset_csl_style("apa"), &clusters).expect("APA thesis");
    assert!(apa.bibliography[0].contains("[Doctoral dissertation]. Sample University."), "{:?}", apa.bibliography);
    assert!(apa.bibliography[1].contains("[Master’s thesis]. Test University."), "{:?}", apa.bibliography);
}

/// 纯拉丁国标书目不形成重复的句点。
#[test]
fn gbt_latin_et_al_punctuation() {
    let mut record = paper("latin", "Article", "ZHANG, Wei");
    record.authors.extend(["Smith, Ada".into(), "Chen, San".into(), "Li, Bao".into()]);
    let result = render_csl_document(&preset_csl_style("gbt7714"), &[vec![CslCite::new(&record)]])
        .expect("GB/T bibliography");
    assert!(result.bibliography[0].contains("Zhang W, Smith A, Chen S, et al. Article[J]"), "{:?}", result.bibliography);
}

/// 短刊名从旧快照和 CSL 数据往返到渲染。
#[test]
fn abbreviation_doi_and_publication_fields_roundtrip() {
    let source = json!({"id": "source", "type": "article-journal", "title": "Source", "container-title": "Archive of Examples",
        "container-title-short": "Arch. Ex.", "author": [{"family": "Chen", "given": "San"}], "volume": "7", "issue": "2",
        "page": "10-19", "DOI": "10.1234/example", "issued": {"date-parts": [[2024]]}});
    let Ok(JsonImportPayload::AppendPapers(papers)) = parse_json_import(&source.to_string()) else { panic!("CSL import") };
    let exported: Value = serde_json::from_str(&export_csl_json(&papers)).expect("CSL export");
    assert_eq!(exported[0]["container-title-short"], "Arch. Ex.");
    let cluster = [vec![CslCite::new(&papers[0])]];
    let ieee = render_csl_document(&preset_csl_style("ieee"), &cluster).expect("IEEE");
    assert!(ieee.bibliography[0].contains("<i>Arch. Ex.</i>"), "{:?}", ieee.bibliography);
    assert!(ieee.bibliography[0].contains("vol. 7, no. 2, pp. 10–19"));
    assert!(ieee.bibliography[0].contains("doi: 10.1234/example"));
    let apa = render_csl_document(&preset_csl_style("apa"), &cluster).expect("APA");
    assert!(apa.bibliography[0].contains("<i>Archive of Examples"));
    assert!(apa.bibliography[0].contains("https://doi.org/10.1234/example"));
}

/// 构造独立 CSL 样式供规则和拒绝场景使用。
fn custom(body: &str) -> String {
    format!(r#"<style xmlns="http://purl.org/net/xbiblio/csl" version="1.0" class="in-text">
        <info><title>Custom &amp; Local</title><id>urn:example:custom</id></info>{body}</style>"#)
}

/// 自定义宏、分支和富文本只转义实际数据。
#[test]
fn custom_style_formats_macros_and_escapes_untrusted_data() {
    let xml = custom(r#"<macro name="title"><choose><if type="article-journal"><text variable="title" font-style="italic"/></if></choose></macro>
      <citation><layout prefix="&lt;" suffix="&gt;"><text macro="title"/></layout></citation>
      <bibliography><layout suffix="."><text variable="title" font-weight="bold" vertical-align="sub"/></layout></bibliography>"#);
    let style = parse_csl_xml(&xml).expect("custom style");
    assert_eq!(style.title, "Custom & Local");
    let paper = paper("sample", "<script> & \"样本\" {x}\\ path", "Chen, San");
    let result = render_csl_document(&style, &[vec![CslCite::new(&paper)]]).expect("custom document");
    assert_eq!(result.citations, ["&lt;<i>&lt;script&gt; &amp; &quot;样本&quot; {x}\\ path</i>&gt;"]);
    assert_eq!(result.bibliography, ["<b><sub>&lt;script&gt; &amp; &quot;样本&quot; {x}\\ path</sub></b>."]);
    let rtf = html_or_csl_to_rtf(&result.bibliography[0]);
    assert!(rtf.contains(r"\b \sub <script> & "));
    assert!(rtf.contains(r"\{x\}\\ path\nosupersub \b0 "));
}

/// 无效、外联、缺失和递归样式应明确失败。
#[test]
fn reject_unsupported_and_unsafe_styles() {
    assert!(render_csl_document(&preset_csl_style("not-installed"), &[]).is_err());
    let citation = r#"<citation><layout><text value="content"/></layout></citation>"#;
    for invalid in ["<style/>", "<style>", "prefix<style/>", "<not-style/>"] {
        assert!(parse_csl_xml(invalid).is_err());
    }
    for bad in [
        r#"<macro name="a"><text macro="a"/></macro>"#,
        r#"<macro name="a"><text macro="b"/></macro><macro name="b"><text macro="a"/></macro>"#,
        r#"<macro name="a"><text macro="missing"/></macro>"#,
        r#"<macro name="a"><text value="x"/></macro><macro name="a"><text value="x"/></macro>"#,
        r#"<locale xml:base="file:///synthetic"/>"#,
        r#"<xi:include href="file:///synthetic"/>"#,
        r#"<info><link rel="independent-parent" href="https://example.invalid/style"/></info>"#,
        r#"<!DOCTYPE style SYSTEM "file:///synthetic">"#,
        r#"<?xml-stylesheet href="https://example.invalid/style"?>"#,
    ] {
        assert!(parse_csl_xml(&custom(&format!("{bad}{citation}"))).is_err(), "{bad}");
    }
    assert!(parse_csl_xml(&custom(&format!("<!--{}-->{citation}", "x".repeat(512 * 1024)))).is_err());
    assert!(parse_csl_xml(&custom("<citation><layout/></citation>")).is_err());
}

/// 宏调用较少时仍限制实际展开的文字长度。
#[test]
fn reject_expanded_literal_text() {
    let body = format!(r#"<macro name="text"><text value="{}"/></macro><citation><layout>{}</layout></citation>"#,
        "x".repeat(256 * 1024), r#"<text macro="text"/>"#.repeat(9));
    let error = parse_csl_xml(&custom(&body)).expect_err("expanded text");
    assert!(error.contains("宏展开复杂度"), "{error}");
}

/// 自定义样式冒用内置 ID 仍受宏展开限制。
#[test]
fn builtin_id_does_not_grant_custom_macro_budget() {
    let mut body = String::from(r#"<macro name="m0"><text value="x"/></macro>"#);
    for depth in 1..18 {
        let previous = depth - 1;
        body.push_str(&format!(r#"<macro name="m{depth}"><text macro="m{previous}"/><text macro="m{previous}"/></macro>"#));
    }
    body.push_str(r#"<citation><layout><text macro="m17"/></layout></citation>"#);
    let xml = custom(&body).replace("urn:example:custom", "http://www.zotero.org/styles/apa");
    let error = parse_csl_xml(&xml).expect_err("spoofed APA");
    assert!(error.contains("宏展开复杂度"), "{error}");
}
