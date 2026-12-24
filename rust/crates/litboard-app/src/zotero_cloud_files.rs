//! Zotero 云附件受管落盘与逐项结果。
use super::*;
use litboard_model::AttachmentSnapshot;

/// 逐份归档已下载的 PDF，并保留其他附件身份。
pub(super) fn finalize_migrated_pdfs(ws: &mut WorkspaceSnapshot, original: &WorkspaceSnapshot, staging: &Path, config: &Path, now: i64,
    report: &mut ZoteroCloudMigrationReport) -> (Vec<PaperSnapshot>, Vec<FulltextEntry>, Vec<PathBuf>) {
    let (mut updated, mut entries, mut created) = (Vec::new(), Vec::new(), Vec::new());
    for paper in &mut ws.papers {
        let Some(old) = original.papers.iter().find(|p| p.id == paper.id) else { continue };
        let mut restored = old.clone();
        restored.zotero_attachment_key.clone_from(&paper.zotero_attachment_key);
        for asset in paper.attachments.iter().filter(|a| Path::new(&a.path).starts_with(staging)) {
            match finalize_one(paper, asset, config, now, &mut created) {
                Ok((attachment, entry, fallback)) => {
                    attach_finalized(&mut restored, attachment, now);
                    if fallback { report.issues.push(issue_for_asset(paper, asset, "unconverted", "未取得完整 PDF 正文，保留可读文本或现有元数据回退")); }
                    entries.push(entry);
                }
                Err(error) => record_failed(report, paper, asset, error),
            }
        }
        if restored != *old { updated.push(restored); }
    }
    report.failed += report.downloaded.saturating_sub(entries.len());
    report.downloaded = entries.len();
    (updated, entries, created)
}

/// 精确替换来源附件并更新主 PDF 投影。
fn attach_finalized(paper: &mut PaperSnapshot, attachment: AttachmentSnapshot, now: i64) {
    if let Some(index) = paper.attachments.iter().position(|a| a.id == attachment.id) { paper.attachments[index] = attachment; }
    else { paper.attachments.push(attachment); }
    paper.updated_at = now;
    normalize_paper(paper);
}

/// 按附件来源及父项生成报表明细。
fn issue_for_asset(paper: &PaperSnapshot, asset: &AttachmentSnapshot, category: &str, detail: impl Into<String>) -> litboard_integrations::ZoteroIssue {
    let parent = if paper.zotero_key.is_empty() { paper.id.as_str() } else { &paper.zotero_key };
    litboard_integrations::ZoteroIssue::new(category, "attachment", asset.zotero_key.as_deref().unwrap_or_default(), parent, detail)
}

/// 标记归档失败的具体附件。
fn record_failed(report: &mut ZoteroCloudMigrationReport, paper: &PaperSnapshot, asset: &AttachmentSnapshot, error: String) {
    let issue = issue_for_asset(paper, asset, "failed", error);
    if let Some(row) = report.issues.iter_mut().find(|r| r.category == "restored" && r.key == issue.key && r.parent_key == issue.parent_key) { *row = issue; }
    else { report.issues.push(issue); }
}

/// 核验并归档单份云迁移 PDF 及全文。
fn finalize_one(paper: &PaperSnapshot, asset: &AttachmentSnapshot, config: &Path, now: i64,
    created: &mut Vec<PathBuf>) -> Result<(AttachmentSnapshot, FulltextEntry, bool), String> {
    let bytes = fs::read(&asset.path).map_err(|_| "暂存 PDF 无法读取".to_owned())?;
    let fp = sha256_hex(&bytes);
    if (!asset.fingerprint.is_empty() && !asset.fingerprint.eq_ignore_ascii_case(&fp)) || asset.cloud_hash.as_ref().is_some_and(|h| !h.is_empty() && !h.eq_ignore_ascii_case(&fp)) {
        return Err("云端 PDF 内容与已登记指纹不同".into());
    }
    let mut attachment = asset.clone();
    let dest = install_zotero_pdf(config, paper.id.as_str(), &fp, &bytes, now, created).ok_or("写入受管 PDF 失败")?;
    attachment.path = dest.to_string_lossy().into_owned();
    attachment.file_name = sanitize_pdf_filename(&asset.file_name, paper.id.as_str());
    attachment.fingerprint.clone_from(&fp);
    attachment.sync_signature.clear();
    let (pages, fallback) = extract_pdf_pages(&bytes, paper);
    let entry = FulltextEntry { paper_id: paper.id.as_str().to_owned(), attachment_id: attachment.id.as_str().to_owned(),
        fingerprint: fp, method: "extract".into(), pages, updated_at: now };
    Ok((attachment, entry, fallback))
}

/// 内容版本独立落盘，避免覆盖已有文件。
fn install_zotero_pdf(config: &Path, paper: &str, hash: &str, bytes: &[u8], now: i64, created: &mut Vec<PathBuf>) -> Option<PathBuf> {
    use std::io::Write;
    let dir = safe_cloud_dir(config, paper)?;
    let dest = dir.join(format!("{hash}-{}-{now}.pdf", std::process::id()));
    if dest.is_file() && dest.canonicalize().ok().as_ref() == Some(&dest) && fs::read(&dest).is_ok_and(|disk| sha256_hex(&disk) == hash) { return Some(dest); }
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&dest).ok()?;
    if file.write_all(bytes).and_then(|()| file.sync_all()).is_err() {
        drop(file);
        let _ = fs::remove_file(&dest);
        return None;
    }
    created.push(dest.clone());
    Some(dest)
}

/// 验证受管目录未被链接重定向。
fn safe_cloud_dir(config: &Path, paper: &str) -> Option<PathBuf> {
    let mut dir = config.canonicalize().ok()?;
    let folder = crate::pdf_direct_import::sanitize_item_dir_name(paper);
    for part in ["synced-attachments", "items", &folder] {
        dir.push(part);
        match fs::create_dir(&dir) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(_) => return None,
        }
        if !dir.is_dir() || dir.canonicalize().ok().as_ref() != Some(&dir) { return None; }
    }
    Some(dir)
}

/// 从迁移 PDF 抽取页文本，失败时回退元数据。
fn extract_pdf_pages(bytes: &[u8], paper: &PaperSnapshot) -> (Vec<String>, bool) {
    if let Ok(doc) = PdfTextSource::open(bytes) {
        let pages: Vec<String> = (0..doc.page_count()).filter_map(|i| doc.page_text(i).ok()).collect();
        if pages.iter().any(|p| !p.trim().is_empty()) {
            let incomplete = pages.len() != doc.page_count();
            return (pages, incomplete);
        }
    }
    (vec![format!("{} {} {}", paper.title, paper.abstract_text, paper.venue)], true)
}
