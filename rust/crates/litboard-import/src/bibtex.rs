//! 题录文件解码与目标目录归属。

use crate::{BatchImportStats, add_references_deduped};
use litboard_citation::{JsonImportPayload, parse_bibtex, parse_json_import, parse_ris};
use litboard_model::{WorkspaceSnapshot, valid_id};

/// 从 BibTeX 文本去重导入，新条目与命中条目均加入有效目标目录。
pub fn import_bibtex_into_folder(
    workspace: &mut WorkspaceSnapshot,
    text: &str,
    folder_id: Option<&str>,
) -> BatchImportStats {
    append(workspace, parse_bibtex(text), folder_id)
}

/// 普通题录仅允许追加，整库恢复使用独立入口。
pub fn import_references_into_folder(
    workspace: &mut WorkspaceSnapshot, format: &str, text: &str, folder: Option<&str>,
) -> Result<BatchImportStats, String> {
    let papers = match format {
        "bib" => parse_bibtex(text),
        "ris" => parse_ris(text),
        "json" => match parse_json_import(text)? {
            JsonImportPayload::AppendPapers(papers) => papers,
            JsonImportPayload::ReplaceWorkspace(_) => return Err("请单独选择并确认恢复备份".into()),
        },
        _ => return Err("不支持的导入格式".into()),
    };
    Ok(append(workspace, papers, folder))
}

/// 归入选定目录后再按文献身份统一匹配。
fn append(workspace: &mut WorkspaceSnapshot, mut papers: Vec<litboard_model::PaperSnapshot>,
    folder_id: Option<&str>) -> BatchImportStats {
    if papers.is_empty() {
        return BatchImportStats::default();
    }
    if let Some(id) = folder_id.filter(|id| {
        valid_id(id)
            && workspace
                .folders
                .iter()
                .any(|f| f.id == *id && f.deleted_at.is_none() && !f.name.trim().is_empty())
    }) {
        for paper in &mut papers {
            paper.folder_ids.push(id.to_owned());
        }
    }
    add_references_deduped(workspace, papers)
}

/// 解码 BibTeX 文件并保留既有错误提示。
pub fn decode_bibtex(bytes: &[u8]) -> Result<String, String> {
    decode_import_text(bytes).map_err(|error| format!("BibTeX {error}"))
}

/// 解码UTF-8与带BOM的UTF-16文本。
pub fn decode_import_text(bytes: &[u8]) -> Result<String, String> {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let little_endian = bytes[0] == 0xff;
        let (chunks, remainder) = bytes[2..].as_chunks::<2>();
        if !remainder.is_empty() {
            return Err("文件的 UTF-16 字节数不完整".into());
        }
        let units: Vec<u16> = chunks
            .iter()
            .map(|b| {
                if little_endian {
                    u16::from_le_bytes(*b)
                } else {
                    u16::from_be_bytes(*b)
                }
            })
            .collect();
        return String::from_utf16(&units).map_err(|e| format!("UTF-16 解码失败：{e}"));
    }
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    String::from_utf8(bytes.to_vec()).map_err(|e| format!("UTF-8 解码失败：{e}"))
}
