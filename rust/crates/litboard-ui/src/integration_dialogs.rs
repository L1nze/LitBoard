//! 外部集成弹窗集合：浏览器扩展接收桥、Word 写作（COM 协议 + 多选引文选择器 + 在线 CSL）与引文网络图。
//! 每个弹窗均以 `ui.key("overlay-<name>", ...)` 独立隔离，避免 CPUI Overlay ID 漂移。

use crate::dialogs::sync_dialog_flag;
use crate::integration_graph::render_graph_body;
use crate::integration_state::{IntegrationAction, WordStyleOption};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

/// 渲染全部外部集成弹窗（浏览器扩展、Word 写作、引文网络图）。
pub(crate) fn render_integration_dialogs(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    render_live_bridge_dialog(ui, state, palette, actions);
    render_word_writing_dialog(ui, state, palette, actions);
    render_citation_graph_dialog(ui, state, palette, actions);
}

/// 渲染浏览器扩展真实回环接收服务弹窗。
fn render_live_bridge_dialog(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-bridge-dialog", |ui| {
        sync_dialog_flag(ui, "bridge-info", state.bridge_dialog_open);
        ui.dialog("bridge-info").title("浏览器扩展连接桥").children(|ui| {
            render_bridge_dialog_body(ui, state, palette, actions);
        });
        if ui.dialog_dismissed("bridge-info") { state.bridge_dialog_open = false; }
    });
}

/// 渲染浏览器扩展弹窗主体内容。
fn render_bridge_dialog_body(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    ui.column().w_fill().gap(10).children(|ui| {
        let mut enabled = state.integrations.bridge.enabled;
        if ui.checkbox(&mut enabled, "启用浏览器扩展接收服务（仅监听 127.0.0.1）").changed() {
            state.integrations.bridge.enabled = enabled;
            actions.push(UiAction::Integration(IntegrationAction::ToggleBridgeEnabled(enabled)));
        }
        render_bridge_status_card(ui, state, palette, actions);
        ui.column().w_fill().p(8).gap(4).rounded(8).bg(palette.surface_2).children(|ui| {
            ui.text("Chrome / Edge 安装指南").text_sm().font_semibold();
            ui.text("1. 打开 chrome://extensions 或 edge://extensions 并开启「开发者模式」。").text_sm().muted();
            ui.text("2. 点击「加载已解压的扩展程序」，选择 resources/extension（开发版为 extension）。").text_sm().muted();
            ui.text("3. 在扩展选项页粘贴上方端口与访问令牌，即可在文献页一键抓取并同步入库。").text_sm().muted();
        });
        ui.row().w_fill().justify_end().children(|ui| {
            if ui.button("关闭").primary().small().clicked() { ui.close_dialog("bridge-info"); state.bridge_dialog_open = false; }
        });
    });
}

/// 渲染浏览器扩展实时运行状态、端口端点与令牌操作卡片。
fn render_bridge_status_card(
    ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let b = &state.integrations.bridge;
    let (badge_bg, badge_fg) = if b.running { (palette.green_soft, palette.green_text) } else { (palette.surface_2, palette.text_secondary) };
    let border = ui.theme().border;
    ui.column().w_fill().p(10).gap(6).rounded(8).bg(palette.card_bg).border(1, border).children(|ui| {
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.row().px(8).py(2).rounded(999).bg(badge_bg).children(|ui| {
                ui.text(if b.running { "运行中" } else { "已停止" }).text_sm().font_semibold().text_color(badge_fg);
            });
            ui.text(&b.endpoint).text_sm().mono();
            ui.spacer();
            ui.text(format_args!("已收 {} 篇", b.received_count)).text_sm().muted();
        });
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            ui.text(format_args!("访问令牌：{}", b.masked_token)).text_sm().mono();
            ui.spacer();
            if ui.button("复制令牌").icon(IconName::Copy).outline().small().clicked() { actions.push(UiAction::Integration(IntegrationAction::CopyBridgeToken)); }
            if ui.button("重置").icon(IconName::Refresh).ghost().small().clicked() { actions.push(UiAction::Integration(IntegrationAction::RegenerateBridgeToken)); }
        });
        ui.text(&b.status_text).text_sm().muted();
    });
}

/// 渲染 Word 写作弹窗（COM 自动化、在线 CSL 获取与多选引文文献选择器）。
fn render_word_writing_dialog(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-word-dialog", |ui| {
        sync_dialog_flag(ui, "word-writing", state.integrations.word.open);
        ui.dialog("word-writing").title("Word 写作（COM 自动化，免安装免宏）").children(|ui| {
            render_word_dialog_body(ui, state, palette, actions);
        });
        if ui.dialog_dismissed("word-writing") { state.integrations.word.open = false; }
    });
}

/// 渲染 Word 写作弹窗主体内容（文档选择、CSL 样式与在线拉取、多选引文器、操作条与状态栏）。
fn render_word_dialog_body(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    ui.column().w_fill().gap(8).children(|ui| {
        render_word_doc_row(ui, state, actions);
        render_word_style_row(ui, state, palette, actions);
        render_word_cite_picker(ui, state, palette, actions);
        render_word_action_bar(ui, actions);
        render_word_status_box(ui, state, palette);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui.button("快速复制格式化引文…").icon(IconName::Copy).ghost().small().clicked() {
                ui.close_dialog("word-writing"); state.integrations.word.open = false; state.cite_dialog_open = true;
            }
            ui.spacer();
            if ui.button("关闭").primary().small().clicked() { ui.close_dialog("word-writing"); state.integrations.word.open = false; }
        });
    });
}

/// 渲染 Word 目标文档选择行与「检测 Word」按钮。
fn render_word_doc_row(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text("目标文档").text_sm().font_semibold().w(58);
        let options: Vec<(String, String)> = if state.integrations.word.docs.is_empty() {
            vec![(String::new(), "（尚未检测到已打开的 Word 文档）".into())]
        } else {
            state.integrations.word.docs.iter().map(|d| (d.id.clone(), format!("{}{}", d.name, if d.read_only { " [只读/受保护]" } else { "" }))).collect()
        };
        let mut selected = state.integrations.word.selected_doc_id.clone();
        if ui.select(&mut selected, &options).w_fill().small().changed() {
            state.integrations.word.selected_doc_id = selected.clone();
            actions.push(UiAction::Integration(IntegrationAction::SelectWordDoc(selected)));
        }
        if ui.button("检测 Word").icon(IconName::Search).outline().small().clicked() {
            actions.push(UiAction::Integration(IntegrationAction::DetectWordDocs));
        }
    });
}

/// 渲染 Word 引文格式选择、本地导入与「从 Zotero 样式库获取…」行。
fn render_word_style_row(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    ui.column().w_fill().gap(5).children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text("引文格式").text_sm().font_semibold().w(58);
            let opts: Vec<(WordStyleOption, &str)> = WordStyleOption::ALL.iter().map(|&s| (s, s.label())).collect();
            let mut style = state.integrations.word.style;
            if ui.select(&mut style, &opts).w(150).small().changed() {
                state.integrations.word.style = style;
                actions.push(UiAction::Integration(IntegrationAction::SelectWordStyle(style)));
            }
            if ui.button("导入本地 .csl…").icon(IconName::FolderOpen).outline().small().clicked() {
                actions.push(UiAction::Integration(IntegrationAction::RequestImportCslDialog));
            }
            if !state.integrations.word.custom_csl_path.is_empty() {
                ui.text(&state.integrations.word.custom_csl_path).text_sm().muted().truncate();
            }
        });
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text("在线样式").text_sm().muted().w(58);
            ui.text_input(&mut state.integrations.word.online_csl_id_draft).placeholder("从 Zotero 样式库获取… 如 nature / ieee").w_fill().small();
            let id = state.integrations.word.online_csl_id_draft.trim().to_owned();
            if ui.button("获取样式").icon(IconName::Download).outline().small().disabled(id.is_empty()).clicked() {
                actions.push(UiAction::Integration(IntegrationAction::FetchOnlineCslStyle(id)));
            }
        });
        if !state.integrations.word.online_csl_status.is_empty() {
            ui.text(&state.integrations.word.online_csl_status).text_sm().text_color(palette.accent_text);
        }
    });
}

/// 渲染内联可搜索多选引文文献选择器（搜索过滤 + 复选框 + 计数 + 插入所选引文）。
fn render_word_cite_picker(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let selected_n = state.integrations.word.cite_picker_selected.len();
    ui.column().w_fill().p(8).gap(6).rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text("多选引文文献选择器").text_sm().font_semibold();
            ui.text(format_args!("已选 {selected_n} 篇")).text_sm().text_color(palette.accent_text).font_semibold();
            ui.spacer();
            if ui.button("插入所选引文").icon(IconName::Quote).primary().small().disabled(selected_n == 0).clicked() {
                actions.push(UiAction::Integration(IntegrationAction::WordInsertSelectedCitations(state.integrations.word.cite_picker_selected.clone())));
            }
        });
        ui.text_input(&mut state.integrations.word.cite_picker_filter).icon(IconName::Search).clearable().placeholder("按标题 / 作者 / 年份筛选活跃文献…").w_fill().small();
        render_word_cite_picker_rows(ui, state, palette);
    });
}

/// 渲染多选引文文献选择器的可滚动文献勾选列表。
fn render_word_cite_picker_rows(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    let q = state.integrations.word.cite_picker_filter.trim().to_ascii_lowercase();
    let rows: Vec<_> = state.visible_papers.iter()
        .filter(|p| {
            let yr = p.year.map(|y| y.to_string()).unwrap_or_default();
            q.is_empty() || p.title.to_ascii_lowercase().contains(&q) || p.authors.to_ascii_lowercase().contains(&q) || yr.contains(&q)
        })
        .map(|p| (p.id.clone(), p.title.clone(), p.authors.clone(), p.year)).collect();
    ui.scroll().w_fill().max_h(150).gap(4).children(|ui| {
        if rows.is_empty() { ui.text("没有匹配的活跃文献。").text_sm().muted(); return; }
        for (id, title, authors, year) in rows {
            let mut checked = state.integrations.word.cite_picker_selected.contains(&id);
            let lead = authors.split([',', ';']).next().unwrap_or("匿名").trim();
            let yr = year.map_or_else(String::new, |y| format!(", {y}"));
            let bg = if checked { palette.accent_soft } else { palette.card_bg };
            ui.row().w_fill().px(6).py(3).rounded(5).bg(bg).children(|ui| {
                if ui.checkbox(&mut checked, format!("{lead}{yr} · {title}")).changed() {
                    if checked {
                        if !state.integrations.word.cite_picker_selected.contains(&id) { state.integrations.word.cite_picker_selected.push(id.clone()); }
                    } else {
                        state.integrations.word.cite_picker_selected.retain(|x| x != &id);
                    }
                }
            });
        }
    });
}

/// 渲染 Word 核心写作动作按钮条。
fn render_word_action_bar(ui: &mut Ui<'_>, actions: &mut Vec<UiAction>) {
    ui.flow().w_fill().gap(6).children(|ui| {
        if ui.button("插入当前行引文").icon(IconName::Quote).outline().small().clicked() { actions.push(UiAction::Integration(IntegrationAction::WordInsertCitation)); }
        if ui.button("刷新引文与参考文献表").icon(IconName::Refresh).outline().small().clicked() { actions.push(UiAction::Integration(IntegrationAction::WordRefreshCitations)); }
        if ui.button("插入参考文献表").icon(IconName::FileText).outline().small().clicked() { actions.push(UiAction::Integration(IntegrationAction::WordInsertBibliography)); }
        if ui.button("解除关联（存副本）").icon(IconName::Unlink).outline().small().clicked() { actions.push(UiAction::Integration(IntegrationAction::WordUnlinkCopy)); }
        if ui.button("转换 Zotero 引文文档").icon(IconName::Link).outline().small().clicked() { actions.push(UiAction::Integration(IntegrationAction::WordConvertZotero)); }
    });
}

/// 渲染 Word 实时状态与错误回显框。
fn render_word_status_box(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette) {
    let w = &state.integrations.word;
    let bg = if w.is_error { palette.danger_soft } else if w.connected { palette.green_soft } else { palette.surface_2 };
    let fg = if w.is_error { ui.theme().danger } else if w.connected { palette.green_text } else { palette.text_secondary };
    ui.row().w_fill().p(7).rounded(7).bg(bg).children(|ui| { ui.text(&w.status_text).text_sm().text_color(fg); });
}

/// 渲染引文网络图宽幅抽屉弹窗。
fn render_citation_graph_dialog(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-graph-dialog", |ui| {
        sync_dialog_flag(ui, "citation-graph", state.integrations.graph.open);
        ui.drawer("citation-graph").title("引文网络图（度 / PageRank / 关键桥 / 社区）").w(1060).children(|ui| {
            ui.column().w_fill().gap(10).children(|ui| {
                render_graph_toolbar(ui, state, actions);
                render_graph_body(ui, &mut state.integrations.graph, palette, actions);
                ui.row().w_fill().items_center().children(|ui| {
                    ui.text(&state.integrations.graph.status_text).text_sm().muted().truncate();
                    ui.spacer();
                    if ui.button("关闭").primary().small().clicked() { ui.close_dialog("citation-graph"); state.integrations.graph.open = false; }
                });
            });
        });
        if ui.dialog_dismissed("citation-graph") { state.integrations.graph.open = false; }
    });
}

/// 渲染引文网络图顶部控制栏。
fn render_graph_toolbar(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        let g = &mut state.integrations.graph;
        ui.text(format_args!("深度 {}", g.depth)).text_sm().font_semibold();
        if ui.button("-").outline().small().disabled(g.depth == 0).clicked() { g.depth = g.depth.saturating_sub(1); }
        if ui.button("+").outline().small().disabled(g.depth >= 3).clicked() { g.depth = (g.depth + 1).min(3); }
        ui.vertical_separator();
        ui.text(format_args!("节点上限 {}", g.max_nodes)).text_sm().font_semibold();
        if ui.button("-20").outline().small().disabled(g.max_nodes <= 20).clicked() { g.max_nodes = g.max_nodes.saturating_sub(20).max(10); }
        if ui.button("+20").outline().small().disabled(g.max_nodes >= 500).clicked() { g.max_nodes = (g.max_nodes + 20).min(500); }
        ui.spacer();
        if ui.button("重新构建").icon(IconName::Refresh).outline().small().clicked() {
            actions.push(UiAction::Integration(IntegrationAction::RebuildCitationGraph { depth: g.depth, max_nodes: g.max_nodes }));
        }
        if ui.button("导出 HTML 快照").icon(IconName::Download).primary().small().clicked() {
            actions.push(UiAction::Integration(IntegrationAction::RequestExportGraphHtml));
        }
    });
}
