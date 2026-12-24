//! 仅在新 DOCX 副本中改写可匹配的 Zotero 域指令。

#[path = "word_zotero_xml.rs"]
mod xml;

use litboard_integrations::{convert_zotero_field_code, format_citation_field_code};
use litboard_model::WorkspaceSnapshot;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::path::Path;
use zip::{ZipArchive, ZipWriter};

const STORIES: [&str; 3] = ["word/document.xml", "word/footnotes.xml", "word/endnotes.xml"];
const MAX_STORY_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Default)]
pub(super) struct ConversionReport {
    pub(super) converted: usize,
    pub(super) unmatched: usize,
    pub(super) missing_keys: BTreeSet<String>,
}

/// 检查路径并发布排他转换副本。
pub(super) fn convert_copy(source: &Path, target: &Path, ws: &WorkspaceSnapshot) -> Result<ConversionReport, String> {
    validate_paths(source, target)?;
    let input = File::open(source).map_err(|e| format!("无法读取源文档：{e}"))?;
    let original = input.metadata().map_err(package_error)?;
    let parent = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut stage = tempfile::NamedTempFile::new_in(parent).map_err(|e| format!("无法创建临时副本：{e}"))?;
    let report = rewrite_package(input, stage.as_file_mut(), ws)?;
    let latest = fs::metadata(source).map_err(package_error)?;
    if latest.len() != original.len() || latest.modified().ok() != original.modified().ok() {
        return Err("源文档在转换期间已变化，请确认后重新选择源文件。".into());
    }
    stage.as_file().sync_all().map_err(|e| format!("无法同步临时副本：{e}"))?;
    stage.persist_noclobber(target).map_err(|e| target_error(e.error))?;
    Ok(report)
}

/// 拒绝无效路径和既有目标。
fn validate_paths(source: &Path, target: &Path) -> Result<(), String> {
    let is_docx = |path: &Path| path.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("docx"));
    if !is_docx(source) || !is_docx(target) || target.file_name().is_some_and(|n| n.to_string_lossy().contains(':')) {
        return Err("请选择有效的 .docx 源文件和副本路径。".into());
    }
    match fs::symlink_metadata(target) {
        Ok(_) => Err("目标文件已存在，请选择新的副本路径。".into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(target_error(e)),
    }
}

/// 保留包条目，仅替换发生变化的正文或注释。
fn rewrite_package(source: File, stage: &mut File, ws: &WorkspaceSnapshot) -> Result<ConversionReport, String> {
    let mut archive = ZipArchive::new(source).map_err(package_error)?;
    if archive.index_for_name(STORIES[0]).is_none() {
        return Err("DOCX 缺少正文部件 word/document.xml。".into());
    }
    for name in archive.file_names() {
        if name.map_err(package_error)?.starts_with("_xmlsignatures/") {
            return Err("该 DOCX 包含数字签名，转换会破坏签名，已取消。".into());
        }
    }
    let mut converter = Converter::new(ws);
    let changes = read_stories(&mut archive, &mut converter)?;
    if changes.is_empty() {
        let mut source = archive.into_inner();
        source.rewind().map_err(package_error)?;
        io::copy(&mut source, stage).map_err(package_error)?;
    } else {
        write_package(&mut archive, stage, changes).map_err(package_error)?;
    }
    Ok(converter.report)
}

/// 读取三个故事并记录实际改动。
fn read_stories(archive: &mut ZipArchive<File>, converter: &mut Converter<'_>) -> Result<BTreeMap<usize, String>, String> {
    let mut changes = BTreeMap::new();
    for (story, name) in STORIES.iter().enumerate() {
        let Some(index) = archive.index_for_name(name) else { continue };
        let entry = archive.by_index(index).map_err(package_error)?;
        let mut source = String::new();
        entry.take(MAX_STORY_BYTES + 1).read_to_string(&mut source).map_err(package_error)?;
        if source.len() as u64 > MAX_STORY_BYTES {
            return Err(format!("DOCX 部件超过安全读取上限：{name}"));
        }
        if let Some(changed) = xml::convert_story(&source, story, converter).map_err(|e| format!("无法转换 {name}：{e}"))? {
            changes.insert(index, changed);
        }
    }
    Ok(changes)
}

/// 原样复制无关归档数据并完成中央目录。
fn write_package(archive: &mut ZipArchive<File>, stage: &mut File, mut changes: BTreeMap<usize, String>) -> zip::result::ZipResult<()> {
    let mut out = ZipWriter::new(stage);
    out.set_raw_comment(archive.comment().into())?;
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index)?;
        if let Some(changed) = changes.remove(&index) {
            out.start_file(entry.name()?, entry.options())?;
            out.write_all(changed.as_bytes())?;
        } else {
            out.raw_copy_file(entry)?;
        }
    }
    out.finish()?;
    Ok(())
}

struct Converter<'a> {
    keys: BTreeMap<&'a str, Option<&'a str>>,
    report: ConversionReport,
}

impl<'a> Converter<'a> {
    /// 收集有效且无冲突的 Zotero 键。
    fn new(ws: &'a WorkspaceSnapshot) -> Self {
        let mut keys = BTreeMap::new();
        for p in ws.papers.iter().filter(|p| p.deleted_at.is_none() && !p.zotero_key.is_empty()) {
            keys.entry(p.zotero_key.as_str()).and_modify(|id| *id = None).or_insert(Some(p.id.as_str()));
        }
        Self { keys, report: ConversionReport::default() }
    }

    /// 整组都匹配才替换并记录缺失键。
    fn convert(&mut self, instruction: &str) -> Option<String> {
        let mut words = instruction.trim_start().splitn(2, char::is_whitespace);
        if !words.next()?.eq_ignore_ascii_case("ADDIN") { return None; }
        let mut words = words.next()?.trim_start().splitn(2, char::is_whitespace);
        if !words.next()?.eq_ignore_ascii_case("ZOTERO_ITEM") { return None; }
        let mut words = words.next()?.trim_start().splitn(2, char::is_whitespace);
        if !words.next()?.eq_ignore_ascii_case("CSL_CITATION") { return None; }
        let missing = std::cell::RefCell::new(BTreeSet::new());
        let payload = convert_zotero_field_code(&format!("ADDIN ZOTERO_ITEM CSL_CITATION {}", words.next().unwrap_or("")), |key| {
            let id = self.keys.get(key).copied().flatten();
            if id.is_none() { missing.borrow_mut().insert(key.to_owned()); }
            id.map(str::to_owned)
        });
        self.report.missing_keys.extend(missing.into_inner());
        if let Ok(mut payload) = payload
            && !payload.items.is_empty() && payload.items.iter().all(|item| !item.paper_id.is_empty())
        {
            for item in &mut payload.items {
                if let Some(snapshot) = item.csl_item.as_mut().and_then(serde_json::Value::as_object_mut) {
                    snapshot.insert("id".into(), item.paper_id.clone().into());
                }
            }
            self.report.converted += 1;
            return format_citation_field_code(&payload).ok();
        }
        self.report.unmatched += 1;
        None
    }
}

/// 返回可操作的文件冲突错误。
fn target_error(err: io::Error) -> String {
    if err.kind() == io::ErrorKind::AlreadyExists { "目标文件已存在，请选择新的副本路径。".into() }
    else { format!("无法发布文档副本：{err}") }
}

/// 返回带上下文的归档错误。
fn package_error(err: impl std::fmt::Display) -> String { format!("无法处理 DOCX 文档：{err}") }
