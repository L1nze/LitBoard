//! 仅为查看或展开的文献探测附件可用性。

use crate::state::AppState;

impl AppState {
    /// 列表重建时刷新查看或展开的附件。
    pub(super) fn refresh_view_attachment_flags(&mut self) {
        self.refresh_attachment_local_flags();
        self.refresh_expanded_attachment_flags();
    }
    /// 刷新当前查看文献的附件状态。
    pub(crate) fn refresh_attachment_local_flags(&mut self) {
        if let Some(row) = self.view.reader_paper.as_mut() {
            refresh_attachment_flags(row);
        }
        if let Some(row) = self.view.selected_row.and_then(|idx| self.view.visible_papers.get_mut(idx)) {
            refresh_attachment_flags(row);
        }
    }

    /// 展开时只探测该文献的附件。
    pub(crate) fn refresh_paper_attachment_flags(&mut self, id: &litboard_types::PaperId) {
        if let Some(row) = self.view.visible_papers.iter_mut().find(|row| &row.id == id) {
            refresh_attachment_flags(row);
        }
    }

    /// 重建列表后补齐已展开附件的状态。
    fn refresh_expanded_attachment_flags(&mut self) {
        if self.view.expanded_paper_ids.is_empty() { return; }
        for (idx, row) in self.view.visible_papers.iter_mut().enumerate() {
            if self.view.selected_row != Some(idx) && self.view.expanded_paper_ids.contains(&row.id) {
                refresh_attachment_flags(row);
            }
        }
    }
}

/// 检查一篇文献各附件的可用性。
fn refresh_attachment_flags(row: &mut litboard_ui::PaperRowView) {
    for attachment in &mut row.attachments {
        let path = std::path::Path::new(&attachment.path);
        attachment.is_local = if attachment.kind == "snapshot" { path.exists() } else { path.is_file() };
    }
}
