//! 助手历史记录筛选、切换、重命名、分支与回收站操作。

use super::{AgentAction, AgentSessionSummaryView, CursorIcon, IconName, Ui, UiAction, UiPalette, UiViewState, t};

/// 按标题筛选，列表可滚动查看较早的会话。
pub(super) fn render(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let border = ui.theme().border;
    let height = (ui.window_size().1 - 500.0).clamp(92.0, 210.0);
    ui.column().w_fill().p(8).gap(6).bg(palette.page_bg).border(1, border).children(|ui| {
        render_filter(ui, state);
        let q = state.agent.history_filter.trim().to_lowercase();
        let filtered: Vec<_> = state.agent.sessions.iter()
            .filter(|s| q.is_empty() || s.title.to_lowercase().contains(&q)).cloned().collect();
        if filtered.is_empty() {
            ui.text(t(state.language, "没有匹配的历史会话", "No matching chats")).text_sm().muted();
        }
        ui.scroll().w_fill().max_h(height).gap(2).children(|ui| {
            for sess in &filtered {
                ui.key(&sess.id, |ui| render_row(ui, state, sess, palette, actions));
            }
        });
        if state.agent.history_select_mode {
            if state.agent.pending_history_delete.is_empty() {
                render_bulk(ui, state, &filtered);
            } else {
                render_confirm(ui, state, None, actions);
            }
        }
    });
}

/// 切换模式和筛选时清除待确认操作。
fn render_filter(ui: &mut Ui<'_>, state: &mut UiViewState) {
    let agent = &mut state.agent;
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        let hint = t(state.language, "按标题过滤会话…", "Filter chats…");
        let old = agent.history_filter.clone();
        ui.text_input(&mut agent.history_filter).placeholder(hint).w_fill().small();
        let label = if agent.history_select_mode { t(state.language, "完成", "Done") }
            else { t(state.language, "多选", "Select") };
        let toggle = ui.button(label).ghost().small().clicked();
        if toggle || old != agent.history_filter {
            agent.selected_history_ids.clear();
            agent.pending_history_delete.clear();
            agent.renaming_session_id = None;
        }
        if toggle { agent.history_select_mode = !agent.history_select_mode; }
    });
}

/// 分开处理操作按钮和整行点击。
fn render_row(ui: &mut Ui<'_>, state: &mut UiViewState, sess: &AgentSessionSummaryView, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let agent = &state.agent;
    if agent.renaming_session_id.as_ref() == Some(&sess.id) {
        return render_history_rename_row(ui, state, &sess.id, actions);
    }
    let multi = agent.history_select_mode;
    if !multi && agent.pending_history_delete.contains(&sess.id) {
        return render_confirm(ui, state, Some(&sess.title), actions);
    }
    let active = !multi && agent.active_session_id.as_ref() == Some(&sess.id);
    let checked = agent.selected_history_ids.contains(&sess.id);
    let bg = if active { palette.accent_soft } else { palette.page_bg };
    let (handled, row) = ui.row().w_fill().px(6).py(4).gap(3).items_center().rounded(6)
        .bg(bg).hover(|s| s.bg(palette.surface_2)).children_with_response(|ui| {
            if multi { ui.text(if checked { "☑" } else { "☐" }).text_sm(); }
            if active {
                ui.text(&sess.title).text_sm().w_fill().truncate().font_semibold().text_color(palette.accent_text);
            } else {
                ui.text(&sess.title).text_sm().w_fill().truncate();
            }
            ui.text(format_args!("{}{}", sess.msg_count, t(state.language, "条", " msgs"))).text_sm().muted();
            !multi && render_buttons(ui, state, sess, actions)
        });
    if row.hovered() { ui.set_cursor(CursorIcon::Pointer); }
    if !handled && row.clicked() { select_row(state, sess, actions); }
}

/// 选中当前行，或在多选模式下切换勾选。
fn select_row(state: &mut UiViewState, sess: &AgentSessionSummaryView, actions: &mut Vec<UiAction>) {
    let agent = &mut state.agent;
    agent.pending_history_delete.clear();
    if agent.history_select_mode {
        if !agent.selected_history_ids.remove(&sess.id) { agent.selected_history_ids.insert(sess.id.clone()); }
    } else {
        actions.push(UiAction::SelectAgentSession(sess.id.clone()));
        agent.history_open = false;
    }
}

/// 右侧常驻重命名、分支和删除。
fn render_buttons(ui: &mut Ui<'_>, state: &mut UiViewState, sess: &AgentSessionSummaryView, actions: &mut Vec<UiAction>) -> bool {
    let lang = state.language;
    let agent = &mut state.agent;
    let rename = t(lang, "重命名", "Rename");
    let fork = t(lang, "分支", "Fork");
    let delete = t(lang, "删除会话", "Delete chat");
    if ui.button(rename).icon(IconName::Edit).icon_only().ghost().small().tooltip(rename).clicked() {
        agent.pending_history_delete.clear();
        agent.renaming_session_id = Some(sess.id.clone());
        agent.rename_draft = sess.title.clone();
    } else if ui.button(fork).icon(IconName::Copy).icon_only().ghost().small().tooltip(fork).clicked() {
        agent.pending_history_delete.clear();
        actions.push(UiAction::Agent(AgentAction::ForkSession(sess.id.clone())));
        agent.history_open = false;
    } else if ui.button(delete).icon(IconName::Trash).icon_only().ghost().small().tooltip(delete).clicked() {
        agent.renaming_session_id = None;
        agent.pending_history_delete = vec![sess.id.clone()];
    } else { return false; }
    true
}

/// 确认目标固定为发起删除时的会话。
fn render_confirm(ui: &mut Ui<'_>, state: &mut UiViewState, title: Option<&str>, actions: &mut Vec<UiAction>) {
    let agent = &mut state.agent;
    let count = agent.pending_history_delete.len();
    let label = match title {
        Some(title) => title.to_owned(),
        None => format!("{count} {}", t(state.language, "个会话", "chats")),
    };
    ui.row().w_fill().gap(4).px(4).py(4).items_center().children(|ui| {
        ui.text(label).text_sm().w_fill().truncate();
        if ui.button(t(state.language, "移入回收站", "Move to trash")).danger().small().clicked() {
            let ids = std::mem::take(&mut agent.pending_history_delete);
            actions.push(UiAction::Agent(AgentAction::DeleteSessions(ids)));
            agent.selected_history_ids.clear();
            agent.history_select_mode = false;
        }
        if ui.button(t(state.language, "取消", "Cancel")).ghost().small().clicked() {
            agent.pending_history_delete.clear();
        }
    });
}

/// 批量操作仅作用于已勾选的会话。
fn render_bulk(ui: &mut Ui<'_>, state: &mut UiViewState, filtered: &[AgentSessionSummaryView]) {
    let agent = &mut state.agent;
    let count = agent.selected_history_ids.len();
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        ui.text(format!("{} {count}", t(state.language, "已选", "Selected"))).text_sm().muted();
        ui.spacer();
        if ui.button(t(state.language, "全选", "All")).ghost().small().clicked() {
            agent.selected_history_ids.extend(filtered.iter().map(|s| s.id.clone()));
        }
        if ui.button(t(state.language, "取消", "Cancel")).ghost().small().clicked() {
            agent.selected_history_ids.clear();
            agent.history_select_mode = false;
        }
        if count > 0 && ui.button(t(state.language, "删除所选", "Delete")).icon(IconName::Trash).danger().small().clicked() {
            agent.pending_history_delete = agent.selected_history_ids.iter().cloned().collect();
        }
    });
}

/// 渲染单条历史会话的行内重命名输入框与确认/取消按钮。
fn render_history_rename_row(ui: &mut Ui<'_>, state: &mut UiViewState, sid: &str, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(4).items_center().children(|ui| {
        let hint = t(state.language, "输入新会话标题…", "Enter a new chat title…");
        let resp = ui.text_input(&mut state.agent.rename_draft).placeholder(hint).w_fill().small().response();
        let commit = resp.submitted() || ui.button(t(state.language, "保存", "Save")).icon(IconName::Check).icon_only().primary().small().tooltip(t(state.language, "确认重命名", "Confirm rename")).clicked();
        if commit {
            let next = state.agent.rename_draft.trim().to_owned();
            if !next.is_empty() {
                actions.push(UiAction::Agent(AgentAction::RenameSession { session_id: sid.to_owned(), new_title: next }));
            }
            state.agent.renaming_session_id = None;
        } else if ui.button(t(state.language, "取消", "Cancel")).icon(IconName::Close).icon_only().ghost().small().tooltip(t(state.language, "取消", "Cancel")).clicked() {
            state.agent.renaming_session_id = None;
        }
    });
}
