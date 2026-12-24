//! 工作区引文图动作与离线快照导出。

use crate::live_graph::{build_workspace_citation_graph, export_research_view_html};
use crate::state::{AppState, DispatchEffects};
use litboard_ui::IntegrationAction;

impl AppState {
    /// 分发显式引文图操作。
    pub(super) fn dispatch_graph(&mut self, action: IntegrationAction, fx: &mut DispatchEffects) {
        match action {
            IntegrationAction::OpenCitationGraph => {
                let ids = self.workspace_ref().papers.iter().filter(|p| p.deleted_at.is_none())
                    .map(|p| p.id.as_str().to_owned()).collect();
                self.open_graph_for_papers(ids, fx);
            }
            IntegrationAction::OpenCitationGraphForPapers(ids) => self.open_graph_for_papers(ids, fx),
            IntegrationAction::OpenCitationGraphForFolder(id) => self.open_graph_for_folder(&id, fx),
            IntegrationAction::RebuildCitationGraph { depth, max_nodes } => self.rebuild_citation_graph(depth, max_nodes),
            IntegrationAction::SelectGraphNode(id) => self.view.integrations.graph.selected_node_id = id,
            IntegrationAction::RequestExportGraphHtml => fx.open_graph_export_dialog = true,
            IntegrationAction::ExportGraphHtmlTo(path) => self.export_active_graph(&path, fx),
            _ => unreachable!("非引文图动作"),
        }
    }

    /// 从显式种子重建真实引文网络。
    fn rebuild_citation_graph(&mut self, depth: usize, max_nodes: usize) {
        let ids = &self.view.integrations.graph.seed_paper_ids;
        let ws = self.workspace_ref();
        self.view.integrations.graph = if let Some(db) = &self.research_db {
            db.with_db(|d| build_workspace_citation_graph(ws, ids, Some(d), depth, max_nodes))
        } else {
            build_workspace_citation_graph(ws, ids, None, depth, max_nodes)
        };
    }

    /// 校验正式库种子并打开图。
    fn open_graph_for_papers(&mut self, ids: Vec<String>, fx: &mut DispatchEffects) {
        let active: std::collections::HashSet<_> = self.workspace_ref().papers.iter()
            .filter(|p| p.deleted_at.is_none()).map(|p| p.id.as_str()).collect();
        let mut seen = std::collections::HashSet::new();
        let ids: Vec<_> = ids.into_iter().filter(|id| active.contains(id.as_str()) && seen.insert(id.clone())).collect();
        if ids.is_empty() { fx.toast = Some("没有可作为种子的正式库文献".into()); }
        let graph = &mut self.view.integrations.graph;
        graph.seed_paper_ids = ids;
        let (depth, max_nodes) = (graph.depth, graph.max_nodes);
        self.rebuild_citation_graph(depth, max_nodes);
    }

    /// 以目录直属活跃文献为种子构图。
    fn open_graph_for_folder(&mut self, id: &str, fx: &mut DispatchEffects) {
        let ws = self.workspace_ref();
        if !ws.folders.iter().any(|f| f.id==id && f.deleted_at.is_none()) {
            fx.toast = Some("文件夹不存在".into()); return;
        }
        let ids = ws.papers.iter().filter(|p| p.deleted_at.is_none() && p.folder_ids.iter().any(|f| f==id))
            .map(|p| p.id.as_str().to_owned()).collect();
        self.open_graph_for_papers(ids, fx);
    }

    /// 导出当前交互图对应的离线快照。
    fn export_active_graph(&mut self, path: &str, fx: &mut DispatchEffects) {
        if self.view.graph_view.open && !self.view.integrations.graph.open {
            let html = export_research_view_html(&self.view.graph_view);
            fx.toast = Some(match std::fs::write(path, html) {
                Ok(()) => format!("已导出离线引文网络 HTML：{path}"),
                Err(e) => format!("导出 HTML 失败：{e}"),
            });
        } else { self.handle_export_graph_html(path, fx); }
    }
}
