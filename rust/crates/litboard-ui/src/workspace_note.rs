//! 独立笔记标签的草稿、Markdown 编辑与文献拖放。

use crate::{DragPaper, UiAction, UiPalette, UiViewState, WorkspaceAction};
use cpui::{IconName, Ui};
use litboard_types::PaperId;

/// 捕获草稿打开时的笔记版本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceNoteVersion {
    #[doc = "创建时间。"] pub created_at: i64,
    #[doc = "上次更新时间。"] pub updated_at: i64,
    #[doc = "上次提交的标题。"] pub title: String,
    #[doc = "上次提交的 Markdown。"] pub content: String,
}

/// 按稳定笔记标识独立保存的编辑状态。
#[derive(Debug, Clone)]
pub struct WorkspaceNoteView {
    #[doc = "文献归属，空值表示主题笔记。"] pub paper_id: Option<PaperId>,
    #[doc = "正在编辑的标题。"] pub title: String,
    #[doc = "正在编辑的 Markdown。"] pub content: String,
    #[doc = "已知的上次保存版本。"] pub base: WorkspaceNoteVersion,
    #[doc = "当前是否查看 Markdown 预览。"] pub preview: bool,
    #[doc = "原正文为旧富文本。"] pub legacy_html: bool,
    #[doc = "保存冲突或笔记失效提示。"] pub problem: Option<String>,
}

impl WorkspaceNoteView {
    /// 检查标题或正文是否存在修改。
    pub fn dirty(&self) -> bool {
        self.title != self.base.title || self.content != self.base.content
    }
}

/// 渲染独立笔记和明确放入此笔记的文献。
pub(crate) fn render(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, paper_id: Option<&PaperId>,
    note_id: &str, actions: &mut Vec<UiAction>,
) {
    let Some(note) = state.workspace_notes.get_mut(note_id).filter(|note| note.paper_id.as_ref() == paper_id) else { return };
    let mut edited = false;
    let mut focused = false;
    let (_, area) = ui.column().fill().p(16).gap(10).children_with_response(|ui| {
        render_controls(ui, note, note_id, palette, actions);
        if let Some(problem) = &note.problem { ui.text(problem).text_sm().text_color(palette.amber_text); }
        if note.preview {
            ui.scroll().fill().children(|ui| {
                crate::markdown::render_markdown_interactive(ui, &note.content, palette, actions);
            });
        } else {
            (edited, focused) = render_editor(ui, note, palette);
        }
    });
    if edited { state.reader_workbench.note_input_at = Some(std::time::Instant::now()); }
    state.reader_workbench.inline_text_focused |= focused;
    if let Some(drag) = ui.drop_target::<DragPaper>(&area).drop() {
        actions.push(UiAction::Workspace(WorkspaceAction::DropPapersIntoNote {
            paper_id: paper_id.cloned(), note_id: note_id.into(), papers: drag.paper_ids,
        }));
    }
}

/// 显示保存、复制、预览和冲突处理。
fn render_controls(
    ui: &mut Ui<'_>, note: &mut WorkspaceNoteView, id: &str, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().gap(6).items_center().flex_wrap().children(|ui| {
        let mut mode = usize::from(note.preview);
        if ui.segmented(&mut mode).children(|group| {
            group.item(0, palette.t("编辑", "Edit"));
            group.item(1, palette.t("预览", "Preview"));
        }) { note.preview = mode == 1; }
        if ui.button(palette.t("复制 Markdown", "Copy Markdown")).ghost().clicked() { ui.copy_text(&note.content); }
        if ui.button(palette.t("保存笔记", "Save note")).icon(IconName::Save).primary().disabled(!note.dirty()).clicked() {
            actions.push(UiAction::Workspace(WorkspaceAction::SaveNote { paper_id: note.paper_id.clone(), note_id: id.into() }));
        }
        if note.problem.is_some() && note.dirty()
            && ui.button(palette.t("放弃草稿", "Discard draft")).ghost().clicked()
        {
            actions.push(UiAction::Workspace(WorkspaceAction::DiscardNoteDraft { paper_id: note.paper_id.clone(), note_id: id.into() }));
        }
    });
}

/// 编辑标题和正文并记录输入焦点。
fn render_editor(ui: &mut Ui<'_>, note: &mut WorkspaceNoteView, palette: &UiPalette) -> (bool, bool) {
    let title = ui.text_input(&mut note.title).placeholder(palette.t("笔记标题", "Note title")).w_fill().response();
    if note.legacy_html { crate::markdown::legacy_note_notice_in(ui, palette.language); }
    let content = ui.textarea(&mut note.content).placeholder(palette.t("写 Markdown 笔记或拖入文献", "Write Markdown or drop papers"))
        .w_fill().h_fill().response();
    (title.changed() || content.changed(), title.focused() || title.lost_focus() || content.focused() || content.lost_focus())
}
