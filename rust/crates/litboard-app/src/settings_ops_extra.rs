//! 设置中心扩展后端执行器：BibTeX 自动导出、MCP 配置生成、调研库统计关联与目录打开。

use crate::cred_vault::atomic_write_bytes;
use litboard_citation::export_bibtex;
use litboard_model::WorkspaceSnapshot;
use litboard_research::{AuthorEntry, ResearchDb, ResearchWork};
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
