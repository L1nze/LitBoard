//! 设置中心扩展后端执行器：BibTeX 自动导出、MCP 配置生成、调研库统计关联与目录打开。

use crate::cred_vault::atomic_write_bytes;
use litboard_citation::export_bibtex;
use litboard_integrations::read_zotero_sqlite;
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_research::{AuthorEntry, ResearchDb, ResearchWork};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// 按配置路径原子导出全库 `.bib` 文件。
pub fn export_bibtex_to_path_op(ws: &WorkspaceSnapshot, target: &Path) -> Result<String, String> {
    if target.as_os_str().is_empty() {
        return Err("请先设置自动同步 .bib 路径".into());
    }
    let bib = export_bibtex(&ws.papers);
    atomic_write_bytes(target, bib.as_bytes())?;
    Ok(format!("已导出 {} 篇文献到 {}", ws.papers.len(), target.display()))
}

/// 动态生成指向当前 `litboard-mcp.exe` 与 `litboard.sqlite` 的标准 MCP JSON 配置。
pub fn generate_mcp_config_json(library_dir: &Path) -> String {
    let exe_name = if cfg!(windows) { "litboard-mcp.exe" } else { "litboard-mcp" };
    let mcp_bin = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(exe_name)))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from(exe_name));
    let db_path = library_dir.join("litboard.sqlite");
    let val = serde_json::json!({
        "mcpServers": {
            "litboard": {
                "command": mcp_bin.to_string_lossy(),
                "args": ["--db", db_path.to_string_lossy()]
            }
        }
    });
    serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".into())
}

/// 读取 `<config_dir>/research` 调研库统计摘要。
pub fn research_stats_op(config_dir: &Path) -> String {
    let dir = config_dir.join("research");
    match ResearchDb::open(&dir).and_then(|db| db.stats()) {
        Ok(st) => format!(
            "调研库共 {} 篇文献（含摘要 {} 篇 · 向量 {} 条 · 来源 {} 个）",
            st.total, st.with_abstract, st.vectors, st.sources
        ),
        Err(e) => format!("调研库统计读取失败：{e}"),
    }
}

/// 将当前文献库中的活跃文献注册关联到 `<config_dir>/research` 调研库。
pub fn register_library_to_research_op(config_dir: &Path, ws: &WorkspaceSnapshot) -> Result<String, String> {
    let mut db = ResearchDb::open(&config_dir.join("research")).map_err(|e| e.to_string())?;
    let works: Vec<ResearchWork> = ws.papers.iter().filter(|p| p.deleted_at.is_none()).map(|p| ResearchWork {
        id: format!("local:{}", p.id.as_str()),
        doi: p.doi.clone(),
        title: p.title.clone(),
        year: p.year.map(|y| y as i32),
        source_name: p.venue.clone(),
        abstract_text: p.abstract_text.clone(),
        authors: p.authors.iter().map(|a| AuthorEntry { name: a.clone(), orcid: None }).collect(),
        ..ResearchWork::default()
    }).collect();
    let outcome = db.upsert_works(&works).map_err(|e| e.to_string())?;
    Ok(format!("已关联 {} 篇文献库记录至调研库", outcome.count))
}

/// 在系统文件管理器中打开指定本地目录。
pub fn open_folder_in_explorer(path: &Path) -> Result<(), String> {
    if !path.exists() {
        fs::create_dir_all(path).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    #[cfg(windows)]
    let status = std::process::Command::new("explorer").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let status = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let status = std::process::Command::new("xdg-open").arg(path).spawn();
    status.map(|_| ()).map_err(|e| format!("打开目录失败：{e}"))
}

/// 计算字节切片的 64 位小写 SHA-256 十六进制指纹。
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// 消毒 PDF 文件名以防路径穿越与非法字符，保证 `.pdf` 后缀。
pub fn sanitize_pdf_filename(raw: &str, fallback_stem: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .trim();
    let mut clean: String = base
        .chars()
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { '_' } else { c })
        .collect();
    clean = clean.trim_matches('.').trim().to_owned();
    if clean.is_empty() {
        clean = format!("{fallback_stem}.pdf");
    } else if !clean.to_ascii_lowercase().ends_with(".pdf") {
        clean.push_str(".pdf");
    }
    clean
}

/// 从附件 ID、云端名或存储路径中提取 8 位 Zotero 条目键。
pub fn extract_zotero_key_from_str(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if is_zotero_key(trimmed) {
        return Some(trimmed.to_ascii_uppercase());
    }
    for token in trimmed.split(['/', '\\', ':', '_', '.', '-', ' ']) {
        if is_zotero_key(token) {
            return Some(token.to_ascii_uppercase());
        }
    }
    None
}

/// 校验是否为标准 8 位 ASCII 字母数字 Zotero 键（含至少 1 个大写字母或数字）。
fn is_zotero_key(s: &str) -> bool {
    s.len() == 8
        && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && s.bytes().any(|b| b.is_ascii_alphabetic())
}

/// 使用系统默认外部程序打开本地文件（Windows 下无黑框静默拉起）。
pub fn open_path_with_system(path: &Path) -> Result<(), String> {
    #[cfg(windows)]
    let status = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("cmd")
            .args(["/c", "start", ""])
            .arg(path)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
    };
    #[cfg(target_os = "macos")]
    let status = std::process::Command::new("open").arg(path).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let status = std::process::Command::new("xdg-open").arg(path).spawn();
    status.map(|_| ()).map_err(|e| format!("外部打开失败：{e}"))
}

/// 从工作区附件字段与可选 `zotero.sqlite` 中补齐缺本地 PDF 文献的 8 位 Zotero 键。
pub fn enrich_zotero_attachment_keys(ws: &mut WorkspaceSnapshot, zotero_dir: &Path) {
    let sqlite_map = scan_zotero_sqlite_keys(zotero_dir);
    for paper in &mut ws.papers {
        if paper.deleted_at.is_some() || (!paper.pdf_path.is_empty() && Path::new(&paper.pdf_path).is_file()) {
            continue;
        }
        if !paper.zotero_attachment_key.trim().is_empty() {
            continue;
        }
        if let Some(key) = find_attachment_zotero_key(paper)
            .or_else(|| lookup_sqlite_attachment_key(paper, &sqlite_map))
        {
            paper.zotero_attachment_key = key;
        }
    }
}

/// 扫描 `<zotero_dir>/zotero.sqlite` 构建条目键/DOI/标题到 PDF 附件键映射。
fn scan_zotero_sqlite_keys(zotero_dir: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if zotero_dir.as_os_str().is_empty() { return map; }
    let sqlite = if zotero_dir.is_file() { zotero_dir.to_path_buf() } else { zotero_dir.join("zotero.sqlite") };
    let Ok(batch) = read_zotero_sqlite(&sqlite) else { return map };
    for item in batch.items {
        let Some(att) = item.attachments.iter().find(|a| a.kind == "pdf" && !a.zotero_key.is_empty()) else { continue };
        if !item.zotero_key.is_empty() { map.insert(format!("zk:{}", item.zotero_key.to_ascii_uppercase()), att.zotero_key.clone()); }
        if !item.doi.trim().is_empty() { map.insert(format!("doi:{}", item.doi.trim().to_ascii_lowercase()), att.zotero_key.clone()); }
        if !item.title.trim().is_empty() { map.insert(format!("title:{}", item.title.trim().to_ascii_lowercase()), att.zotero_key.clone()); }
    }
    map
}

/// 从单篇文献的附件元数据中提取 8 位 Zotero 附件键。
fn find_attachment_zotero_key(paper: &PaperSnapshot) -> Option<String> {
    for att in &paper.attachments {
        if let Some(zk) = &att.zotero_key && let Some(k) = extract_zotero_key_from_str(zk) { return Some(k); }
        for field in [att.id.as_str(), att.cloud_name.as_str(), att.path.as_str()] {
            if let Some(k) = extract_zotero_key_from_str(field) { return Some(k); }
        }
    }
    extract_zotero_key_from_str(&paper.pdf_cloud_name)
}

/// 按 Zotero 键、DOI 或标题匹配 `zotero.sqlite` 扫描出的 PDF 附件键。
fn lookup_sqlite_attachment_key(paper: &PaperSnapshot, map: &HashMap<String, String>) -> Option<String> {
    if !paper.zotero_key.trim().is_empty() && let Some(k) = map.get(&format!("zk:{}", paper.zotero_key.trim().to_ascii_uppercase())) {
        return Some(k.clone());
    }
    if !paper.doi.trim().is_empty() && let Some(k) = map.get(&format!("doi:{}", paper.doi.trim().to_ascii_lowercase())) {
        return Some(k.clone());
    }
    map.get(&format!("title:{}", paper.title.trim().to_ascii_lowercase())).cloned()
}
