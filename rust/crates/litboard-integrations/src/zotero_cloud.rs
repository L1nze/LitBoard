//! Zotero 云端 WebDAV ZIP 解包与 PDF 附件迁移适配（单项失败不中止整批）。

use crate::{HttpRequest, HttpTransport, IntegrationError};
use litboard_protocol::{AttachmentSnapshot, PaperSnapshot, WorkspaceSnapshot};
use litboard_types::AttachmentId;
use miniz_oxide::inflate::decompress_to_vec_with_limit;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// 单个 Zotero 云端 ZIP 内 PDF 的解压体积上限（128 MiB，防膨胀炸弹）。
const MAX_ZOTERO_PDF_BYTES: usize = 128 * 1024 * 1024;

/// 从 Zotero 云端 ZIP 中解出的首个 PDF。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedPdf {
    /// PDF 文件名。
    pub name: String,
    /// 原始 PDF 字节。
    pub data: Vec<u8>,
}

/// 云端 Zotero 附件迁移报告。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ZoteroCloudMigrationReport {
    /// 新下载并挂载的 PDF 数量。
    pub downloaded: usize,
    /// 本机已存在而跳过的数量。
    pub existing: usize,
    /// 云端 404 缺失的数量。
    pub missing: usize,
    /// 单项失败的数量（不中止整批）。
    pub failed: usize,
}

/// 从 Zotero WebDAV 的 `<key>.zip` 归档中提取首个 PDF 文件（支持 STORE 与 DEFLATE）。
pub fn extract_first_pdf_from_zip(archive: &[u8]) -> Result<ExtractedPdf, IntegrationError> {
    let mut pos = 0usize;
    while pos + 30 <= archive.len() {
        if &archive[pos..pos + 4] != b"PK\x03\x04" {
            break;
        }
        let method = u16::from_le_bytes([archive[pos + 8], archive[pos + 9]]);
        let comp_len = u32::from_le_bytes(archive[pos + 18..pos + 22].try_into().unwrap_or([0; 4])) as usize;
        let name_len = u16::from_le_bytes([archive[pos + 26], archive[pos + 27]]) as usize;
        let extra_len = u16::from_le_bytes([archive[pos + 28], archive[pos + 29]]) as usize;
        let name_start = pos + 30;
        let data_start = name_start.saturating_add(name_len).saturating_add(extra_len);
        let data_end = data_start.saturating_add(comp_len);
        if data_end > archive.len() {
            return Err(IntegrationError::Decode("ZIP 条目越界".into()));
        }
        let raw_name = String::from_utf8_lossy(&archive[name_start..name_start + name_len]).into_owned();
        if raw_name.to_ascii_lowercase().ends_with(".pdf") {
            let safe_name = Path::new(&raw_name)
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|n| !n.is_empty())
                .unwrap_or("attachment.pdf")
                .to_owned();
            let data = decode_zip_payload(method, &archive[data_start..data_end])?;
            return Ok(ExtractedPdf { name: safe_name, data });
        }
        pos = data_end;
    }
    Err(IntegrationError::Decode("ZIP 归档中未找到 PDF 文件".into()))
}

/// 按 ZIP 压缩方式解压条目数据（限制最大解压体积以防御 ZIP 炸弹）。
fn decode_zip_payload(method: u16, payload: &[u8]) -> Result<Vec<u8>, IntegrationError> {
    match method {
        0 => {
            if payload.len() > MAX_ZOTERO_PDF_BYTES {
                return Err(IntegrationError::Decode("ZIP PDF 条目超过体积上限".into()));
            }
            Ok(payload.to_vec())
        }
        8 => decompress_to_vec_with_limit(payload, MAX_ZOTERO_PDF_BYTES)
            .map_err(|e| IntegrationError::Decode(format!("DEFLATE 解压失败或超限：{e:?}"))),
        other => Err(IntegrationError::Decode(format!("不支持的 ZIP 压缩方式：{other}"))),
    }
}

/// 从 Zotero 云端 WebDAV 迁移 `<zoteroAttachmentKey>.zip` 附件至受管目录（单项失败不丢整批）。
pub fn migrate_zotero_cloud_attachments<T: HttpTransport>(
    transport: &mut T,
    cloud_folder_url: &str,
    headers: &BTreeMap<String, String>,
    workspace: &mut WorkspaceSnapshot,
    dest_dir: &Path,
) -> Result<ZoteroCloudMigrationReport, IntegrationError> {
    fs::create_dir_all(dest_dir).map_err(|e| IntegrationError::InvalidInput(e.to_string()))?;
    let mut report = ZoteroCloudMigrationReport::default();
    for paper in &mut workspace.papers {
        if paper.zotero_attachment_key.is_empty() {
            continue;
        }
        if !paper.pdf_path.is_empty() && Path::new(&paper.pdf_path).exists() {
            report.existing += 1;
            continue;
        }
        let url = format!("{}/{}.zip", cloud_folder_url.trim_end_matches('/'), paper.zotero_attachment_key);
        let Ok(resp) = transport.send(HttpRequest {
            method: "GET".into(), url, headers: headers.clone(), body: Vec::new(),
        }) else {
            report.failed += 1;
            continue;
        };
        if resp.status == 404 {
            report.missing += 1;
            continue;
        }
        if !resp.is_success() {
            report.failed += 1;
            continue;
        }
        attach_extracted_pdf(paper, &resp.body, dest_dir, &mut report);
    }
    Ok(report)
}

/// 解包 ZIP 并将 PDF 落盘挂到文献主附件。
fn attach_extracted_pdf(
    paper: &mut PaperSnapshot,
    zip_bytes: &[u8],
    dest_dir: &Path,
    report: &mut ZoteroCloudMigrationReport,
) {
    let Ok(pdf) = extract_first_pdf_from_zip(zip_bytes) else {
        report.failed += 1;
        return;
    };
    let target = dest_dir.join(format!("{}.pdf", paper.id.as_str()));
    if fs::write(&target, &pdf.data).is_err() {
        report.failed += 1;
        return;
    }
    let path_str = target.to_string_lossy().into_owned();
    if let Some(primary) = paper.attachments.iter_mut().find(|a| a.kind == "pdf") {
        primary.path = path_str.clone();
        primary.file_name = pdf.name.clone();
    } else if let Ok(att_id) = AttachmentId::new(format!("at_z_{}", paper.zotero_attachment_key)) {
        paper.attachments.insert(0, AttachmentSnapshot {
            id: att_id,
            kind: "pdf".into(),
            file_name: pdf.name.clone(),
            path: path_str.clone(),
            fingerprint: String::new(),
            cloud_name: String::new(),
            sync_signature: String::new(),
            source_library_id: paper.source_library_id.clone(),
            zotero_key: Some(paper.zotero_attachment_key.clone()),
            cloud_hash: None,
            cloud_size: None,
            added_at: paper.updated_at,
        });
    }
    paper.pdf_path = path_str;
    paper.pdf_file_name = pdf.name;
    report.downloaded += 1;
}
