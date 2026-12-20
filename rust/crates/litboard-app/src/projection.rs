//! 将 `litboard-library` 真实工作区快照投影为 `litboard-ui` 视图行，并支持查询筛选。

use litboard_library::WorkspaceService;
use litboard_model::{FolderSnapshot, PaperSnapshot};
use litboard_ui::{FolderItemView, PaperRowView};
use std::collections::HashMap;

/// 将领域模型文献转换为 CPUI 文献表/详情抽屉投影行。
pub fn project_paper_row(p: &PaperSnapshot) -> PaperRowView {
    PaperRowView {
        id: p.id.clone(),
        citekey: p.key.clone(),
        title: p.title.clone(),
        authors: p.authors.join(", "),
        year: p.year,
        venue: p.venue.clone(),
        status: p.status.clone(),
        doi: p.doi.clone(),
        abstract_text: p.abstract_text.clone(),
        tags: p.tags.clone(),
        folder_ids: p.folder_ids.clone(),
    }
}

/// 将领域模型目录与各目录活跃文献数投影为左侧目录树节点。
pub fn project_folders(folders: &[FolderSnapshot], papers: &[PaperSnapshot]) -> Vec<FolderItemView> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for p in papers.iter().filter(|p| p.deleted_at.is_none()) {
        for fid in &p.folder_ids {
            *counts.entry(fid.as_str()).or_insert(0) += 1;
        }
    }
    folders
        .iter()
        .filter(|f| f.deleted_at.is_none())
        .map(|f| FolderItemView {
            id: f.id.clone(),
            name: f.name.clone(),
            parent_id: f.parent_id.clone(),
            count: counts.get(f.id.as_str()).copied().unwrap_or(0),
        })
        .collect()
}

/// 从真实 `WorkspaceService` 提取全部未删除文献与目录树投影。
pub fn project_from_service(svc: &WorkspaceService) -> (Vec<PaperRowView>, Vec<FolderItemView>) {
    let ws = svc.workspace();
    let papers = ws.papers.iter().filter(|p| p.deleted_at.is_none()).map(project_paper_row).collect();
    let folders = project_folders(&ws.folders, &ws.papers);
    (papers, folders)
}
