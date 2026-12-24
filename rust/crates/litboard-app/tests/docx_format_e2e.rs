//! 通过桌面导出动作验证 DOCX 富文本、域、离线样式与媒体。
#![forbid(unsafe_code)]

#[path = "docx_format_e2e/package.rs"]
mod package;

use base64::{Engine, engine::general_purpose::STANDARD};
use litboard_app::AppState;
use litboard_integrations::{parse_bibliography_field_code, parse_citation_field_code};
use litboard_library::WorkspaceService;
use litboard_model::PaperSnapshot;
use litboard_pdf_sys::{SamplePageSpec, build_sample_pdf};
use litboard_types::PaperId;
use litboard_ui::integration_state::{CslAction, CslTarget};
use litboard_ui::{IntegrationAction, ReaderAction, UiAction, WordStyleOption};
use package::{fields, unpack};
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

const TITLE: &str = "Zulu <b> & \"study\" 'A'";
const MARGIN_STYLE: &str = r#"<style xmlns="http://purl.org/net/xbiblio/csl" version="1.0" class="in-text">
<info><title>Synthetic margin</title><id>https://example.invalid/synthetic-margin</id></info>
<citation><layout prefix="(" suffix=")"><group delimiter=" " font-weight="bold">
<text variable="citation-number" vertical-align="sup"/><text variable="locator" font-style="italic" vertical-align="sub"/>
</group></layout></citation>
<bibliography second-field-align="margin" line-spacing="3" entry-spacing="2">
<sort><key variable="title" sort="descending"/></sort>
<layout suffix="."><text variable="citation-number" prefix="[" suffix="]"/>
<group delimiter=", "><text variable="title" font-style="italic"/><text variable="container-title" font-weight="bold"/></group></layout>
</bibliography></style>"#;

/// 准备合成文献、缺失资料和未安装的本地附件。
fn seed(root: &Path, count: usize, with_note: bool) -> AppState {
    let pdf = root.join("source.pdf");
    let page = SamplePageSpec::new(400.0, 300.0, &["Synthetic source"]);
    fs::write(&pdf, build_sample_pdf("Synthetic source", &[page], &[])).unwrap();
    let mut service = WorkspaceService::open(root, root).unwrap();
    let source: PaperSnapshot = serde_json::from_value(json!({
        "id":"source", "title":TITLE, "authors":["Chen, San"], "year":2024, "venue":"Archive & Lab",
        "entryType":"article", "language":"en", "attachments":[{"id":"pdf", "kind":"pdf", "path":pdf}]
    })).unwrap();
    service.upsert_paper(source);
    if count >= 2 {
        service.upsert_paper(serde_json::from_value(json!({"id":"zh", "title":"合成资料", "language":"zh-CN"})).unwrap());
    }
    for n in 2..count {
        service.upsert_paper(serde_json::from_value(json!({"id": format!("paper-{n}"), "title":format!("Synthetic {n}"),
            "authors":["Lin, Yan"], "year": 2000 + n, "venue":"Sample Archive", "entryType":"article"})).unwrap());
    }
    if with_note { attach_note(root, &mut service); }
    service.save_incremental().unwrap().into_result().unwrap();
    drop(service);
    let mut app = AppState::open_library(root, root).unwrap();
    if with_note {
        app.dispatch(UiAction::OpenAttachment { paper_id: PaperId::new("source").unwrap(), attachment_id: "pdf".into() });
    }
    app
}

/// 写入合成图片以及带旧定位和重复引用的笔记。
fn attach_note(root: &Path, service: &mut WorkspaceService) {
    let assets = root.join("note-assets/example");
    fs::create_dir_all(&assets).unwrap();
    let file = fs::File::create(assets.join("pic.png")).unwrap();
    png::Encoder::new(file, 1, 1).write_header().unwrap().write_image_data(&[128]).unwrap();
    let gif = STANDARD.decode("R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7").unwrap();
    fs::write(assets.join("pic.gif"), &gif).unwrap();
    fs::write(root.join("outside.gif"), &gif).unwrap();
    fs::write(assets.join("active.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(0)</script><image href="https://example.invalid/source.png"/></svg>"#).unwrap();
    let webp = STANDARD.decode("UklGRiIAAABXRUJQVlA4IBYAAAAwAQCdASoBAAEAAUAmJaQAA3AA/vuUAAA=").unwrap();
    fs::write(assets.join("pic.webp"), webp).unwrap();
    let content = "# Synthetic note\n\
        First [Chen](litboard://open/paper/source?locator=p.%2012).\n\
        Again [Chen](litboard://paper/source?page=14&prefix=see&suffix=%2C%20%3Ci%3E%26&suppressAuthor=1).\n\
        Next [合成资料](litboard://paper/zh) and [missing source](litboard://paper/absent).\n\
        ![safe PNG](note-assets/example/pic.png)\n![safe GIF](note-assets/example/pic.gif)\n\
        ![unsafe SVG](note-assets/example/active.svg)\n![WebP](note-assets/example/pic.webp)\n\
        ![path traversal](note-assets/../outside.gif)\n![external](https://example.invalid/outside.gif)";
    service.upsert_note(serde_json::from_value(json!({"id":"note", "paperId":"source", "title":"Synthetic note",
        "content":content, "createdAt":1, "updatedAt":1})).unwrap());
}

/// 调用相应的笔记或整库导出动作。
fn export(app: &mut AppState, path: &Path, note: bool) -> String {
    let path = path.to_string_lossy().into_owned();
    let action = if note {
        let tab_id = app.view.active_tab_id.clone().unwrap();
        UiAction::Reader(ReaderAction::ExportNoteDocxTo { tab_id, path })
    } else {
        UiAction::Integration(IntegrationAction::ExportWordDocxTo(path))
    };
    app.dispatch(action).toast.unwrap()
}

/// 启用内置样式并检查成功状态。
fn select(app: &mut AppState, style: WordStyleOption) {
    app.dispatch(UiAction::Integration(IntegrationAction::SelectWordStyle(style)));
    assert_eq!(app.view.integrations.word.style, style);
}

/// 仅在请求时留下供实机重开核对的样本。
fn sample(path: &Path, name: &str) {
    if let Some(root) = std::env::var_os("LITBOARD_DOCX_SAMPLE_DIR") {
        fs::copy(path, PathBuf::from(root).join(name)).unwrap();
    }
}

/// 对照笔记 APA、MLA 和国标的结果及引用身份。
#[test]
fn reader_docx_renders_locations_rich_text_and_media() {
    let root = tempfile::tempdir().unwrap();
    let mut app = seed(root.path(), 2, true);
    for (style, name, first) in [
        (WordStyleOption::Apa7, "note-apa.docx", "(Chen, 2024, p. 12)"),
        (WordStyleOption::Mla9, "note-mla.docx", "(Chen 12)"),
        (WordStyleOption::Gbt7714, "note-gbt.docx", "[1]"),
    ] {
        select(&mut app, style);
        let path = root.path().join(name);
        let receipt = export(&mut app, &path, true);
        assert!(receipt.contains("已导出"), "{receipt}");
        let (xml, mut zip) = unpack(&path);
        assert_note_fields(&xml, style, first);
        assert_note_media(&xml, &mut zip);
        sample(&path, name);
    }
}

/// 检查域载荷、转义一次、书目段落及样式差异。
fn assert_note_fields(xml: &str, style: WordStyleOption, first: &str) {
    let items = fields(xml);
    assert_eq!(items.len(), 4, "{items:?}");
    assert_eq!(items[0].result, first, "{items:?}");
    let payloads: Vec<_> = items[..3].iter().map(|field| parse_citation_field_code(&field.code).unwrap()).collect();
    assert_eq!(payloads[0].items[0].paper_id, "source");
    assert_eq!(payloads[0].items[0].locator, "p. 12");
    let second = &payloads[1].items[0];
    assert_eq!((&*second.paper_id, &*second.locator, &*second.prefix, &*second.suffix), ("source", "14", "see", ", <i>&"));
    assert!(second.suppress_author && items[1].result.contains("<i>&"));
    assert_eq!(payloads[2].items[0].paper_id, "zh");
    let bib = parse_bibliography_field_code(&items[3].code).unwrap();
    assert_eq!(bib.entries.len(), 2);
    assert_eq!(items[3].paragraphs, 1);
    assert!(items[3].result.contains(expected_title(style)) && items[3].result.contains("合成资料"), "{items:?}");
    assert!(xml.contains("missing source") && xml.contains("<w:b/>"));
    if style == WordStyleOption::Gbt7714 {
        assert!(xml.contains(r#"<w:vertAlign w:val="superscript"/>"#) && items[1].result == "[see 1, <i>&]", "{items:?}");
        assert!(items[3].result.contains("[2]\t") && xml.contains(r#"w:hanging="384""#));
    } else {
        assert!(xml.contains("<w:i/>") && xml.contains(r#"w:left="720" w:hanging="720""#));
        assert!(xml.contains(r#"w:line="480""#) && items[1].result.contains("14"));
        assert!(!items[3].result.contains("<i>"));
    }
}

/// 确认媒体只包含受管 PNG 和 GIF，拒绝项目均标出。
fn assert_note_media(xml: &str, zip: &mut zip::ZipArchive<fs::File>) {
    let media: Vec<_> = zip.file_names().map(Result::unwrap).filter(|name| name.starts_with("word/media/")).collect();
    assert_eq!(media, ["word/media/image1.png", "word/media/image2.gif"]);
    let rels = package::read_xml(zip, "word/_rels/document.xml.rels");
    for (id, target) in [("rIdImg1", "media/image1.png"), ("rIdImg2", "media/image2.gif")] {
        assert!(rels.contains(&format!(r#"Id="{id}""#)) && rels.contains(&format!(r#"Target="{target}""#)));
        assert!(xml.contains(&format!(r#"r:embed="{id}""#)));
    }
    assert!(xml.contains("SVG 未嵌入") && xml.contains("WebP 未嵌入"));
    assert!(xml.contains("path traversal · 无法读取受管图片") && xml.contains("external · 无法读取受管图片"));
    assert!(!xml.contains("example.invalid") && !xml.contains("alert(0)"));
}

/// 对照旧版十一种样式在一条和十二条书目下的布局。
#[test]
fn library_docx_matches_all_old_bibliography_layouts() {
    for count in [1, 12] {
        let root = tempfile::tempdir().unwrap();
        let mut app = seed(root.path(), count, false);
        for style in WordStyleOption::ALL.into_iter().filter(|s| *s != WordStyleOption::CustomCsl) {
            select(&mut app, style);
            let name = format!("library-{}.docx", style.id());
            let path = root.path().join(&name);
            let receipt = export(&mut app, &path, false);
            assert!(receipt.contains("已导出"), "{}: {receipt}", style.id());
            let (xml, _) = unpack(&path);
            assert_library_layout(&xml, style, count);
            if count == 12 && matches!(style, WordStyleOption::Apa7 | WordStyleOption::Mla9 | WordStyleOption::Nature) {
                sample(&path, &name);
            }
        }
    }
}

/// 核对段落属性、完整引文域和书目分段。
fn assert_library_layout(xml: &str, style: WordStyleOption, count: usize) {
    use WordStyleOption::*;
    let items = fields(xml);
    assert_eq!(items.len(), count + 1);
    for field in &items[..count] { assert_eq!(parse_citation_field_code(&field.code).unwrap().items.len(), 1); }
    let bib = items.last().unwrap();
    assert_eq!(parse_bibliography_field_code(&bib.code).unwrap().entries.len(), count);
    assert_eq!(bib.paragraphs, count - 1);
    assert!(bib.result.contains(expected_title(style)), "{}: {bib:?}", style.id());
    let aligned = matches!(style, Gbt7714 | ElsevierTitles | ElsevierVancouver | Nature | Ieee | Vancouver);
    let indent = if aligned { if count == 1 { 384 } else { 504 } } else { 720 };
    let line = if matches!(style, Apa7 | Mla9 | Nature) { 480 } else { 240 };
    let after = if matches!(style, ChicagoAuthorDate | ChicagoNotes) { 240 } else { 0 };
    let ppr = format!(r#"<w:spacing w:after="{after}" w:line="{line}" w:lineRule="auto"/><w:ind w:left="{indent}" w:hanging="{indent}"/>"#);
    assert_eq!(xml.matches(&ppr).count(), count, "{}: {bib:?}\n{xml}", style.id());
    assert_eq!(xml.matches(&format!(r#"<w:tab w:val="left" w:pos="{indent}"/>"#)).count(), if aligned { count } else { 0 });
}

/// 返回各样式指定的英文题名大小写。
fn expected_title(style: WordStyleOption) -> &'static str {
    if matches!(style, WordStyleOption::Mla9 | WordStyleOption::ChicagoAuthorDate | WordStyleOption::ChicagoNotes) {
        "Zulu <b> & \"Study\" 'A'"
    } else { TITLE }
}

/// 验证本地缓存复用、自定义段落和错误不覆盖已有文件。
#[test]
fn docx_custom_caches_and_failed_styles_preserve_target() {
    let root = tempfile::tempdir().unwrap();
    let mut app = seed(root.path(), 2, true);
    let source = root.path().join("synthetic.csl");
    fs::write(&source, MARGIN_STYLE).unwrap();
    app.dispatch(UiAction::Integration(IntegrationAction::SetCustomCslPath(source.to_string_lossy().into_owned())));
    assert!(app.view.integrations.word.style_key.starts_with("local:"));
    fs::remove_file(source).unwrap();
    let note = root.path().join("custom-note.docx");
    let receipt = export(&mut app, &note, true);
    assert!(receipt.contains("已导出"), "{receipt}");
    assert_custom_style(&note);
    sample(&note, "note-custom-margin.docx");
    let cache = root.path().join("csl-styles/synthetic.csl");
    fs::create_dir(cache.parent().unwrap()).unwrap();
    fs::write(&cache, MARGIN_STYLE).unwrap();
    app.dispatch(UiAction::Integration(IntegrationAction::Csl(CslTarget::Word, CslAction::Select("online:synthetic".into()))));
    let library = root.path().join("custom-library.docx");
    let receipt = export(&mut app, &library, false);
    assert!(receipt.contains("已导出"), "{receipt}");
    assert_custom_style(&library);
    sample(&library, "library-custom-margin.docx");
    fs::write(&cache, "malformed CSL").unwrap();
    for (path, is_note) in [(&note, true), (&library, false)] {
        let original = fs::read(path).unwrap();
        assert!(export(&mut app, path, is_note).contains("导出 Word 失败"));
        assert_eq!(fs::read(path).unwrap(), original);
    }
}

/// 核对自定义 margin、上下标、粗斜体和排序。
fn assert_custom_style(path: &Path) {
    let (xml, _) = unpack(path);
    let items = fields(&xml);
    assert!(xml.contains(r#"<w:b/><w:vertAlign w:val="superscript"/>"#));
    if items.len() > 3 { assert!(xml.contains(r#"<w:b/><w:i/><w:vertAlign w:val="subscript"/>"#)); }
    assert!(xml.contains(r#"<w:tab w:val="left" w:pos="0"/>"#));
    assert!(xml.contains(r#"<w:spacing w:after="480" w:line="720" w:lineRule="auto"/><w:ind w:left="0" w:hanging="384"/>"#));
    let bib = items.last().unwrap();
    assert_eq!(parse_bibliography_field_code(&bib.code).unwrap().entries.len(), 2);
    assert!(bib.result.starts_with("[1]\t合成资料.") && bib.result.contains("\n[2]\t"), "{bib:?}");
    assert!(bib.result.contains(TITLE) && bib.result.contains("Archive & Lab"));
    assert!(xml.contains("&lt;b&gt; &amp; &quot;study&quot; &apos;A&apos;"));
    assert!(xml.contains("<w:i/>") && !xml.contains("&amp;lt;b&amp;gt;"));
}
