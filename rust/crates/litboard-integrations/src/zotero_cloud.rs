//! Zotero 云端 WebDAV ZIP 解包与 PDF 附件迁移适配（单项失败不中止整批）。

use crate::{HttpRequest, HttpTransport, IntegrationError, ZoteroIssue};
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
    /// 单项恢复、跳过、缺失和失败明细。
    pub issues: Vec<ZoteroIssue>,
    /// 服务端限流后停止发起新的下载。
    pub rate_limited: bool,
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
    migrate_with_progress(transport, cloud_folder_url, headers, workspace, dest_dir, |_, _| {})
}

/// 按附件来源键迁移 PDF 并报告逐项进度。
pub fn migrate_with_progress<T: HttpTransport>(transport: &mut T, folder: &str, headers: &BTreeMap<String, String>,
    workspace: &mut WorkspaceSnapshot, dest: &Path, mut progress: impl FnMut(usize, usize)) -> Result<ZoteroCloudMigrationReport, IntegrationError> {
    fs::create_dir_all(dest).map_err(|e| IntegrationError::InvalidInput(e.to_string()))?;
    let total = workspace.papers.iter().filter(|p| p.deleted_at.is_none()).map(|p| pdf_keys(p).len()).sum();
    let mut report = ZoteroCloudMigrationReport::default();
    let mut done = 0;
    progress(done, total);
    for (index, paper) in workspace.papers.iter_mut().enumerate().filter(|(_, p)| p.deleted_at.is_none()) {
        let keys = pdf_keys(paper);
        report_other_attachments(paper, &keys, &mut report);
        for (seq, key) in keys.iter().enumerate() {
            let (category, detail) = if report.rate_limited { ("not_migrated", "限流暂停，等待下次迁移".into()) }
                else { migrate_one_pdf(transport, folder, headers, paper, key, &dest.join(format!("{index}-{seq}.pdf"))) };
            match category {
                "restored" => report.downloaded += 1, "missing" => report.missing += 1, "skipped" => report.existing += 1,
                "rate_limited" => report.rate_limited = true, "not_migrated" => (), _ => report.failed += 1,
            }
            report.issues.push(cloud_issue(paper, key, category, detail));
            done += 1;
            progress(done, total);
        }
    }
    Ok(report)
}

/// 获取每份 PDF 的独立来源键。
fn pdf_keys(paper: &PaperSnapshot) -> Vec<String> {
    let mut keys = Vec::new();
    if !paper.zotero_attachment_key.is_empty() { keys.push(paper.zotero_attachment_key.clone()); }
    for key in paper.attachments.iter().filter(|a| a.kind == "pdf").filter_map(|a| a.zotero_key.as_ref()) {
        if !key.is_empty() && !keys.contains(key) { keys.push(key.clone()); }
    }
    keys
}

/// 报告迁移范围外的缺失附件。
fn report_other_attachments(paper: &PaperSnapshot, keys: &[String], report: &mut ZoteroCloudMigrationReport) {
    if keys.is_empty() && !paper.zotero_key.is_empty() && !Path::new(&paper.pdf_path).is_file() {
        report.issues.push(cloud_issue(paper, "", "not_migrated", "缺少 Zotero PDF 附件键"));
    }
    for asset in &paper.attachments {
        let Some(key) = asset.zotero_key.as_deref() else { continue };
        if keys.iter().any(|k| k == key) || Path::new(&asset.path).exists() { continue; }
        report.issues.push(cloud_issue(paper, key, "not_migrated", "当前云迁移只处理 PDF，该附件未恢复"));
    }
}

/// 记录云附件迁移结果。
fn cloud_issue(paper: &PaperSnapshot, key: &str, category: &str, detail: impl Into<String>) -> ZoteroIssue {
    let parent = if paper.zotero_key.is_empty() { paper.id.as_str() } else { &paper.zotero_key };
    ZoteroIssue::new(category, "attachment", key, parent, detail)
}

/// 查找准确附件或旧版无来源键的主附件。
fn attachment_index(paper: &PaperSnapshot, key: &str) -> Option<usize> {
    paper.attachments.iter().position(|a| a.kind == "pdf" && a.zotero_key.as_deref() == Some(key)).or_else(|| {
        if key != paper.zotero_attachment_key { return None; }
        paper.attachments.iter().position(|a| a.kind == "pdf").filter(|&i| paper.attachments[i].zotero_key.as_deref().is_none_or(str::is_empty))
    })
}

/// 下载并暂存一份独立 Zotero PDF。
fn migrate_one_pdf<T: HttpTransport>(transport: &mut T, folder: &str, headers: &BTreeMap<String, String>,
    paper: &mut PaperSnapshot, key: &str, target: &Path) -> (&'static str, String) {
    let index = attachment_index(paper, key);
    if index.is_some_and(|i| Path::new(&paper.attachments[i].path).is_file()) { return ("skipped", "本地 PDF 已存在".into()); }
    if paper.attachments.is_empty() && key == paper.zotero_attachment_key && Path::new(&paper.pdf_path).is_file() { return ("skipped", "本地 PDF 已存在".into()); }
    if !key.chars().all(|c| c.is_ascii_alphanumeric()) { return ("failed", "Zotero 附件键非法".into()); }
    let url = format!("{}/{}.zip", folder.trim_end_matches('/'), key);
    let Ok(resp) = transport.send(HttpRequest { method: "GET".into(), url, headers: headers.clone(), body: Vec::new() }) else {
        return ("failed", "云端附件请求失败".into());
    };
    if let Some(reason) = rate_limit(&resp) { return ("rate_limited", reason); }
    if resp.status == 404 { return ("missing", "云端 ZIP 不存在（HTTP 404）".into()); }
    if !resp.is_success() { return ("failed", format!("云端附件下载失败（HTTP {}）", resp.status)); }
    match attach_extracted_pdf(paper, key, index, &resp.body, target) {
        Ok(()) => ("restored", "ZIP 下载并解包成功，等待本机提交".into()),
        Err(e) => ("failed", e),
    }
}

/// 识别429及坚果云限流503并提示等待。
fn rate_limit(resp: &crate::HttpResponse) -> Option<String> {
    let retry = resp.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("retry-after")).map(|(_, v)| v.as_str());
    let body = String::from_utf8_lossy(&resp.body).to_ascii_lowercase();
    let limited = resp.status == 429 || resp.status == 503 && (retry.is_some() || body.contains("too many requests") || body.contains("blocked temporarily"));
    limited.then(|| format!("HTTP {} 限流，已停止后续请求；{}", resp.status, retry.map_or("请稍后重试".into(), |v| format!("Retry-After: {v}"))))
}

/// 解包 ZIP 并更新准确附件，不覆盖其他 PDF。
fn attach_extracted_pdf(paper: &mut PaperSnapshot, key: &str, index: Option<usize>, zip_bytes: &[u8], target: &Path) -> Result<(), String> {
    let pdf = extract_first_pdf_from_zip(zip_bytes).map_err(|e| e.to_string())?;
    if !pdf.data[..pdf.data.len().min(1024)].windows(5).any(|b| b == b"%PDF-") {
        return Err("ZIP 内文件不是有效的 PDF".into());
    }
    fs::write(target, &pdf.data).map_err(|_| "暂存 PDF 失败".to_owned())?;
    let path = target.to_string_lossy().into_owned();
    if let Some(i) = index {
        let att = &mut paper.attachments[i];
        att.path = path;
        att.file_name = pdf.name;
        att.zotero_key = Some(key.into());
    } else {
        let id = AttachmentId::new(format!("at_z_{key}")).map_err(|e| e.to_string())?;
        paper.attachments.push(AttachmentSnapshot { id, kind: "pdf".into(), file_name: pdf.name, path,
            fingerprint: String::new(), cloud_name: String::new(), sync_signature: String::new(), source_library_id: paper.source_library_id.clone(),
            zotero_key: Some(key.into()), cloud_hash: None, cloud_size: None, added_at: paper.updated_at });
    }
    if let Some(primary) = paper.attachments.iter().find(|a| a.kind == "pdf") {
        paper.pdf_path.clone_from(&primary.path);
        paper.pdf_file_name.clone_from(&primary.file_name);
    }
    Ok(())
}
