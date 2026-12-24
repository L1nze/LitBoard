//! 外部集成弹窗集合：浏览器扩展接收桥、Word 写作（COM 协议 + 多选引文选择器 + 在线 CSL）与引文网络图。
//! 每个弹窗均以 `ui.key("overlay-<name>", ...)` 独立隔离，避免 CPUI Overlay ID 漂移。

use crate::citation_style_picker::{StylePicker, show_status};
use crate::dialogs::sync_dialog_flag;
use crate::integration_graph::render_graph_body;
use crate::integration_state::{CslTarget, IntegrationAction};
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
        ui.dialog("bridge-info").title(palette.t("浏览器扩展连接桥", "Browser extension bridge")).children(|ui| {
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
        let label = palette.t("启用浏览器扩展接收服务（仅监听 127.0.0.1）", "Accept browser imports on 127.0.0.1 only");
        if ui.checkbox(&mut enabled, label).changed() {
            state.integrations.bridge.enabled = enabled;
            actions.push(UiAction::Integration(IntegrationAction::ToggleBridgeEnabled(enabled)));
        }
        render_bridge_status_card(ui, state, palette, actions);
        ui.column().w_fill().p(8).gap(4).rounded(8).bg(palette.surface_2).children(|ui| {
            ui.text(palette.t("Chrome / Edge 安装指南", "Install in Chrome or Edge")).text_sm().font_semibold();
            ui.text(palette.t("1. 打开 chrome://extensions 或 edge://extensions 并开启「开发者模式」。",
                "1. Open chrome://extensions or edge://extensions and enable Developer mode.")).text_sm().muted();
            ui.text(palette.t("2. 点击「加载已解压的扩展程序」，选择 resources/extension（开发版为 extension）。",
                "2. Click Load unpacked and select resources/extension (extension in development builds).")).text_sm().muted();
            ui.text(palette.t("3. 在扩展选项页粘贴上方端口与访问令牌，即可在文献页一键抓取并同步入库。",
                "3. Paste the port and token into the extension options to import papers from their web pages.")).text_sm().muted();
        });
        ui.row().w_fill().justify_end().children(|ui| {
            if ui.button(palette.t("关闭", "Close")).primary().small().clicked() { ui.close_dialog("bridge-info"); state.bridge_dialog_open = false; }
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
                let label = if b.running { palette.t("运行中", "Running") } else { palette.t("已停止", "Stopped") };
                ui.text(label).text_sm().font_semibold().text_color(badge_fg);
            });
            ui.text(&b.endpoint).text_sm().mono();
            ui.spacer();
            let received = palette.t("已收", "Received");
            ui.text(format_args!("{received} {}{}", b.received_count, palette.t(" 篇", ""))).text_sm().muted();
        });
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            ui.text(format_args!("{}{}", palette.t("访问令牌：", "Token: "), b.masked_token)).text_sm().mono();
            ui.spacer();
            if ui.button(palette.t("复制令牌", "Copy token")).icon(IconName::Copy).outline().small().clicked() { actions.push(UiAction::Integration(IntegrationAction::CopyBridgeToken)); }
            if ui.button(palette.t("重置", "Reset")).icon(IconName::Refresh).ghost().small().clicked() { actions.push(UiAction::Integration(IntegrationAction::RegenerateBridgeToken)); }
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
        let title = palette.t("Word 写作（COM 自动化，免安装免宏）", "Word writing (COM, no add-in or macros)");
        ui.dialog("word-writing").title(title).children(|ui| {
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
        render_word_doc_row(ui, state, palette, actions);
        render_word_style_row(ui, state, palette, actions);
        render_word_cite_picker(ui, state, palette, actions);
        render_word_action_bar(ui, palette, actions);
        render_word_status_box(ui, state, palette);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui.button(palette.t("快速复制格式化引文…", "Copy formatted citation…")).icon(IconName::Copy).ghost().small().clicked() {
                ui.close_dialog("word-writing"); state.integrations.word.open = false; state.cite_dialog_open = true;
            }
            ui.spacer();
            if ui.button(palette.t("关闭", "Close")).primary().small().clicked() { ui.close_dialog("word-writing"); state.integrations.word.open = false; }
        });
    });
}

/// 渲染 Word 目标文档选择行与「检测 Word」按钮。
fn render_word_doc_row(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text(palette.t("目标文档", "Document")).text_sm().font_semibold();
        let options: Vec<(String, String)> = if state.integrations.word.docs.is_empty() {
            vec![(String::new(), palette.t("（尚未检测到已打开的 Word 文档）", "No open Word documents detected").into())]
        } else {
            let suffix = palette.t(" [只读/受保护]", " [Read-only/protected]");
            state.integrations.word.docs.iter().map(|d| (d.id.clone(), format!("{}{}", d.name, if d.read_only { suffix } else { "" }))).collect()
        };
        let mut selected = state.integrations.word.selected_doc_id.clone();
        if ui.select(&mut selected, &options).w_fill().small().changed() {
            state.integrations.word.selected_doc_id = selected.clone();
            actions.push(UiAction::Integration(IntegrationAction::SelectWordDoc(selected)));
        }
        if ui.button(palette.t("检测 Word", "Detect Word")).icon(IconName::Search).outline().small().clicked() {
            actions.push(UiAction::Integration(IntegrationAction::DetectWordDocs));
        }
    });
}

/// 渲染 Word 共用样式选择器。
fn render_word_style_row(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let word = &mut state.integrations.word;
    StylePicker {
        selected: &word.style_key, custom: &state.integrations.custom_csl_styles, online_id: &mut word.online_csl_id_draft,
    }.render(ui, CslTarget::Word, palette.language, actions);
    show_status(ui, palette, &word.online_csl_status);
}

/// 渲染全库引文检索和多选操作。
fn render_word_cite_picker(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    let selected_n = state.integrations.word.cite_picker_selected.len();
    ui.column().w_fill().p(8).gap(6).rounded(8).bg(palette.surface_2).border(1, border).children(|ui| {
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text(palette.t("多选引文文献选择器", "Select papers")).text_sm().font_semibold();
            let selected = palette.t("已选", "Selected");
            ui.text(format_args!("{selected} {selected_n}{}", palette.t(" 篇", ""))).text_sm().text_color(palette.accent_text).font_semibold();
            ui.spacer();
            if ui.button(palette.t("插入所选引文", "Cite selected")).icon(IconName::Quote).primary().small().disabled(selected_n == 0).clicked() {
                actions.push(UiAction::Integration(IntegrationAction::WordInsertSelectedCitations(state.integrations.word.cite_picker_selected.clone())));
            }
        });
        let word = &mut state.integrations.word;
        if ui.text_input(&mut word.cite_picker_filter).icon(IconName::Search).clearable()
            .placeholder(palette.t("搜索全库文献，例如 tag:综述 year>=2024", "Search the library, e.g. tag:review year>=2024")).w_fill().small().changed()
        {
            actions.push(UiAction::Integration(IntegrationAction::WordSearchCitations(word.cite_picker_filter.clone())));
        }
        if !word.cite_picker_hint.is_empty() { ui.text(&word.cite_picker_hint).text_sm().muted(); }
        render_word_cite_picker_rows(ui, state, palette);
    });
}

/// 渲染全库匹配的引文勾选项。
fn render_word_cite_picker_rows(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette) {
    let word = &mut state.integrations.word;
    ui.scroll().w_fill().max_h(150).gap(4).children(|ui| {
        if word.cite_picker_rows.is_empty() { ui.text(palette.t("没有匹配的活跃文献。", "No matching active papers.")).text_sm().muted(); return; }
        for (id, label) in &word.cite_picker_rows {
            let mut checked = word.cite_picker_selected.contains(id);
            let bg = if checked { palette.accent_soft } else { palette.card_bg };
            ui.row().w_fill().px(6).py(3).rounded(5).bg(bg).children(|ui| {
                if ui.checkbox(&mut checked, label.as_str()).changed() {
                    if checked { word.cite_picker_selected.push(id.clone()); }
                    else { word.cite_picker_selected.retain(|selected| selected != id); }
                }
            });
        }
    });
}

/// 渲染 Word 核心写作动作按钮条。
fn render_word_action_bar(ui: &mut Ui<'_>, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.flow().w_fill().gap(6).children(|ui| {
        for (label, icon, action) in [
            (palette.t("插入当前行引文", "Cite current paper"), IconName::Quote, IntegrationAction::WordInsertCitation),
            (palette.t("刷新引文与参考文献表", "Refresh citations and bibliography"), IconName::Refresh, IntegrationAction::WordRefreshCitations),
            (palette.t("插入参考文献表", "Insert bibliography"), IconName::FileText, IntegrationAction::WordInsertBibliography),
            (palette.t("解除关联（存副本）", "Unlink and save a copy"), IconName::Unlink, IntegrationAction::WordUnlinkCopy),
            (palette.t("转换 Zotero 引文文档", "Convert Zotero citations"), IconName::Link, IntegrationAction::WordConvertZotero),
        ] {
            if ui.button(label).icon(icon).outline().small().clicked() { actions.push(UiAction::Integration(action)); }
        }
    });
}

/// 渲染 Word 实时状态与错误回显框。
fn render_word_status_box(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette) {
    let w = &state.integrations.word;
    let bg = if w.is_error { palette.danger_soft } else if w.connected { palette.green_soft } else { palette.surface_2 };
    let fg = if w.is_error { ui.theme().danger } else if w.connected { palette.green_text } else { palette.text_secondary };
    let status = if !w.is_error && !w.connected {
        palette.t("未连接。打开 Word（2016 及以上桌面版）后点「检测 Word」。", "Open Word 2016 or later on your desktop and click Detect Word.")
    } else { &w.status_text };
    ui.row().w_fill().p(7).rounded(7).bg(bg).children(|ui| { ui.text(status).text_sm().text_color(fg); });
}

/// 渲染引文网络图宽幅抽屉弹窗。
fn render_citation_graph_dialog(
    ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>,
) {
    ui.key("overlay-graph-dialog", |ui| {
        sync_dialog_flag(ui, "citation-graph", state.integrations.graph.open);
        let title = palette.t("引文网络图（度 / PageRank / 关键桥 / 社区）", "Citation graph (degree / PageRank / bridges / communities)");
        ui.drawer("citation-graph").title(title).w(1060).children(|ui| {
            ui.column().w_fill().gap(10).children(|ui| {
                render_graph_toolbar(ui, state, palette, actions);
                render_graph_body(ui, &mut state.integrations.graph, palette, actions);
                ui.row().w_fill().items_center().children(|ui| {
                    ui.text(&state.integrations.graph.status_text).text_sm().muted().truncate();
                    ui.spacer();
                    if ui.button(palette.t("关闭", "Close")).primary().small().clicked() { ui.close_dialog("citation-graph"); state.integrations.graph.open = false; }
                });
            });
        });
        if ui.dialog_dismissed("citation-graph") { state.integrations.graph.open = false; }
    });
}

/// 渲染引文网络图顶部控制栏。
fn render_graph_toolbar(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        let g = &mut state.integrations.graph;
        ui.text(format_args!("{} {}", palette.t("深度", "Depth"), g.depth)).text_sm().font_semibold();
        if ui.button("-").outline().small().disabled(g.depth == 0).clicked() { g.depth = g.depth.saturating_sub(1); }
        if ui.button("+").outline().small().disabled(g.depth >= 3).clicked() { g.depth = (g.depth + 1).min(3); }
        ui.vertical_separator();
        ui.text(format_args!("{} {}", palette.t("节点上限", "Max nodes"), g.max_nodes)).text_sm().font_semibold();
        if ui.button("-20").outline().small().disabled(g.max_nodes <= 20).clicked() { g.max_nodes = g.max_nodes.saturating_sub(20).max(10); }
        if ui.button("+20").outline().small().disabled(g.max_nodes >= 500).clicked() { g.max_nodes = (g.max_nodes + 20).min(500); }
        ui.spacer();
        if ui.button(palette.t("重新构建", "Rebuild")).icon(IconName::Refresh).outline().small().clicked() {
            actions.push(UiAction::Integration(IntegrationAction::RebuildCitationGraph { depth: g.depth, max_nodes: g.max_nodes }));
        }
        if ui.button(palette.t("导出 HTML 快照", "Export HTML")).icon(IconName::Download).primary().small().clicked() {
            actions.push(UiAction::Integration(IntegrationAction::RequestExportGraphHtml));
        }
    });
}
