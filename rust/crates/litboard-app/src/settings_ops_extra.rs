//! 设置中心扩展后端执行器：BibTeX 自动导出、MCP 配置生成、调研库统计关联与目录打开。

use litboard_citation::export_bibtex;
use litboard_integrations::read_zotero_sqlite_with_report;
use litboard_model::{PaperSnapshot, WorkspaceSnapshot};
use litboard_research::SharedResearchDb;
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
    crate::export_file::publish(target, litboard_ui::ExportFormat::Bibtex, bib.as_bytes(), || true)?;
    let count = ws.papers.iter().filter(|paper| paper.deleted_at.is_none()).count();
    Ok(format!("已导出 {count} 篇文献到 {}", target.display()))
}

/// 生成只读 MCP 配置，定位库随应用搬移。
pub fn generate_mcp_config_json(library_dir: &Path) -> String {
    mcp_config(&crate::data_bootstrap::default_user_data_dir(), library_dir)
}

/// 显式启动时固定当前库，避免探测其他定位文件。
pub(crate) fn mcp_config_for_launch(bootstrap: Option<&Path>, library_dir: &Path) -> String {
    let default = crate::data_bootstrap::default_user_data_dir();
    let root = bootstrap.filter(|root| *root == default).unwrap_or_else(|| Path::new(""));
    mcp_config(root, library_dir)
}

/// 按当前定位域生成 MCP 参数。
fn mcp_config(bootstrap: &Path, library_dir: &Path) -> String {
    let fallback = if cfg!(windows) { "litboard-app.exe" } else { "litboard-app" };
    let app_bin = std::env::current_exe().unwrap_or_else(|_| PathBuf::from(fallback));
    let Some(args) = mcp_library_args(bootstrap, library_dir) else {
        return "{}".into();
    };
    let val = serde_json::json!({
        "mcpServers": {
            "litboard": {
                "command": app_bin.to_string_lossy(),
                "args": args
            }
        }
    });
    serde_json::to_string_pretty(&val).unwrap_or_else(|_| "{}".into())
}

/// 仅已确认的默认定位库使用动态参数。
fn mcp_library_args(bootstrap_dir: &Path, library_dir: &Path) -> Option<Vec<String>> {
    if library_dir.as_os_str().is_empty() {
        return None;
    }
    let mut args = vec!["--mcp".to_owned()];
    let follows_locator = !bootstrap_dir.as_os_str().is_empty() && library_dir.is_absolute()
        && crate::data_bootstrap::resolve_startup_data_paths_checked(bootstrap_dir)
            .is_ok_and(|paths| paths.library_dir == library_dir);
    if !follows_locator {
        let db = std::path::absolute(library_dir).ok()?.join("litboard.sqlite");
        args.extend(["--db".to_owned(), db.to_string_lossy().into_owned()]);
    }
    Some(args)
}

/// 统计当前连接，避免在旧位置意外新建空库。
pub fn research_stats_op(db: Option<&SharedResearchDb>) -> String {
    let Some(db) = db else { return "调研库不可用".into() };
    match db.with_db(|d| d.stats()) {
        Ok(st) => format!("调研库共 {} 篇文献（含摘要 {} 篇 · 来源 {} 个）", st.total, st.with_abstract, st.sources),
        Err(e) => format!("调研库统计读取失败：{e}"),
    }
}

/// 手动检查沿用后台登记的只补缺策略。
pub fn register_library_to_research_op(db: Option<&SharedResearchDb>, ws: &WorkspaceSnapshot) -> Result<String, String> {
    let db = db.ok_or("调研库不可用")?;
    let mut added = 0;
    let mut known = 0;
    for batch in ws.papers.chunks(64) {
        let result = db.with_db_mut(|db| db.register_missing(batch)).map_err(|e| e.to_string())?;
        added += result.added;
        known += result.known;
    }
    Ok(format!("已关联 {added} 篇文献，跳过已有 {known} 篇"))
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
    let Ok(scanned) = read_zotero_sqlite_with_report(&sqlite) else { return map };
    for item in scanned.batch.items {
        let Some(att) = item.attachments.iter().find(|a| a.kind == "pdf" && !a.zotero_key.is_empty()) else { continue };
        for (prefix, value) in [("zk", item.zotero_key.trim().to_ascii_uppercase()), ("doi", item.doi.trim().to_ascii_lowercase()), ("title", item.title.trim().to_ascii_lowercase())] {
            if value.is_empty() { continue; }
            map.entry(format!("{prefix}:{value}")).and_modify(|key| { if *key != att.zotero_key { key.clear(); } }).or_insert_with(|| att.zotero_key.clone());
        }
    }
    map
}

/// 从单篇文献的附件元数据中提取 8 位 Zotero 附件键。
fn find_attachment_zotero_key(paper: &PaperSnapshot) -> Option<String> {
    for att in paper.attachments.iter().filter(|a| a.kind == "pdf") {
        if let Some(zk) = &att.zotero_key && let Some(k) = extract_zotero_key_from_str(zk) { return Some(k); }
        for field in [att.id.as_str(), att.cloud_name.as_str(), att.path.as_str()] {
            if let Some(k) = extract_zotero_key_from_str(field) { return Some(k); }
        }
    }
    extract_zotero_key_from_str(&paper.pdf_cloud_name)
}

/// 按 Zotero 键、DOI 或标题匹配 `zotero.sqlite` 扫描出的 PDF 附件键。
fn lookup_sqlite_attachment_key(paper: &PaperSnapshot, map: &HashMap<String, String>) -> Option<String> {
    for (prefix, value) in [("zk", paper.zotero_key.trim().to_ascii_uppercase()), ("doi", paper.doi.trim().to_ascii_lowercase()), ("title", paper.title.trim().to_ascii_lowercase())] {
        if value.is_empty() { continue; }
        if let Some(key) = map.get(&format!("{prefix}:{value}")) { return (!key.is_empty()).then(|| key.clone()); }
    }
    None
}

#[cfg(test)]
mod mcp_template_tests {
    use super::mcp_library_args;

    #[test]
    /// 合成定位文件确认动态配置及失败回退。
    fn template_tracks_verified_locator_only() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("旧文献");
        let moved = root.path().join("新文献");
        let write = |library: &std::path::Path| {
            let locator = serde_json::json!({"version":1, "libraryDir":library});
            std::fs::write(root.path().join("data-paths.json"), locator.to_string()).unwrap();
        };
        assert!(mcp_library_args(root.path(), std::path::Path::new("")).is_none());
        assert_eq!(mcp_library_args(root.path(), root.path()).unwrap(), ["--mcp"]);
        write(&old);
        assert_eq!(mcp_library_args(root.path(), &old).unwrap(), ["--mcp"]);
        write(&moved);
        assert_eq!(mcp_library_args(root.path(), &moved).unwrap(), ["--mcp"]);
        let fixed = mcp_library_args(root.path(), &old).unwrap();
        assert_eq!(&fixed[..2], ["--mcp", "--db"]);
        assert_eq!(fixed[2], old.join("litboard.sqlite").to_string_lossy());
        std::fs::write(root.path().join("data-paths.json"), "{").unwrap();
        assert_eq!(mcp_library_args(root.path(), &old).unwrap(), fixed);
    }
}
