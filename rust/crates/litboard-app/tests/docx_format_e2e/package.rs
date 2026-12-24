//! 解包 DOCX 并按 Word 复杂域边界读取指令和可见内容。

use quick_xml::{Reader, XmlVersion, events::Event};
use std::fs::File;
use std::io::Read;
use std::path::Path;
use zip::ZipArchive;

#[derive(Debug, Default)]
pub(super) struct Field {
    pub(super) code: String,
    pub(super) result: String,
    pub(super) paragraphs: usize,
    separated: bool,
}

/// 打开一个 DOCX 并检查全部部件没有外部关系或宏。
pub(super) fn unpack(path: &Path) -> (String, ZipArchive<File>) {
    let mut zip = ZipArchive::new(File::open(path).unwrap()).unwrap();
    let names: Vec<_> = zip.file_names().map(|name| name.unwrap().into_owned()).collect();
    for name in names {
        assert!(!name.to_ascii_lowercase().contains("vbaproject"));
        if name.ends_with(".rels") {
            assert!(!read_xml(&mut zip, &name).contains("TargetMode"));
        }
    }
    let types = read_xml(&mut zip, "[Content_Types].xml");
    assert!(!types.contains("macroEnabled"));
    (read_xml(&mut zip, "word/document.xml"), zip)
}

/// 从包内读取独立的 XML 部件。
pub(super) fn read_xml(zip: &mut ZipArchive<File>, name: &str) -> String {
    let mut text = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut text).unwrap();
    text
}

/// 依据事件和结果边界重组被切分的域。
pub(super) fn fields(xml: &str) -> Vec<Field> {
    let mut reader = Reader::from_str(xml);
    let mut current = None;
    let mut out = Vec::new();
    loop {
        match reader.read_event().unwrap() {
            Event::Empty(tag) if tag.name().as_ref() == "w:fldChar" => {
                let kind = tag.try_get_attribute("w:fldCharType").unwrap().unwrap();
                match kind.normalized_value(XmlVersion::Implicit1_0).unwrap().as_ref() {
                    "begin" => assert!(current.replace(Field::default()).is_none()),
                    "separate" => current.as_mut().unwrap().separated = true,
                    "end" => out.push(current.take().unwrap()),
                    other => panic!("{other}"),
                }
            }
            Event::Empty(tag) if tag.name().as_ref() == "w:tab" && tag.attributes().next().is_none() => {
                if let Some(field) = &mut current { field.result.push('\t'); }
            }
            Event::Start(tag) => capture(&mut reader, tag.name(), current.as_mut()),
            Event::Eof => break,
            _ => {},
        }
    }
    assert!(current.is_none());
    out
}

/// 收集域内文字和跨段落边界。
fn capture(reader: &mut Reader<&[u8]>, tag: quick_xml::name::QName<'_>, current: Option<&mut Field>) {
    let Some(field) = current else { return };
    match tag.as_ref() {
        "w:p" if field.separated => { field.paragraphs += 1; field.result.push('\n'); }
        "w:instrText" => field.code.push_str(&node_text(reader, tag)),
        "w:t" if field.separated => field.result.push_str(&node_text(reader, tag)),
        _ => {},
    }
}

/// 把 XML 文本节点解码成其实际文字。
fn node_text(reader: &mut Reader<&[u8]>, tag: quick_xml::name::QName<'_>) -> String {
    quick_xml::escape::unescape(&reader.read_text(tag).unwrap()).unwrap().into_owned()
}
