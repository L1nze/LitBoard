//! 设置中心「AI 助手（多服务商与模型列表）」配置卡片渲染。

use crate::settings_dialog::{
    inline_status, setting_check_row, setting_secret_field, setting_text_field, settings_card,
};
use crate::settings_actions::SettingsAction;
use crate::settings_state::AiProviderView;
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

/// 渲染 AI 助手多服务商管理、模型选择及共享会话参数卡片。
pub(crate) fn render_ai_assistant_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, "AI 助手（模型与服务商）", palette, |ui| {
        ui.text("为各服务商配置 Base URL、协议、API Key 与模型列表；凭据加密保存于本机。").text_sm().muted();
        render_provider_split(ui, state, palette, actions);
        ui.separator();
        render_ai_shared_knobs(ui, state, actions);
    });
}

/// 渲染紧凑横向服务商切换胶囊与下方服务商详情编辑器。
fn render_provider_split(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let border = ui.theme().border;
    ui.flow().w_fill().gap(5).children(|ui| {
        for (idx, p) in state.settings.providers.iter().enumerate() {
            let active = state.settings.selected_provider_idx == idx;
            let label = if p.name.is_empty() { p.id.as_str() } else { p.name.as_str() };
            let btn = if active { ui.button(label).primary().small() } else { ui.button(label).outline().small() };
            if btn.clicked() {
                state.settings.selected_provider_idx = idx;
            }
        }
        if ui.button("+ 添加服务商").ghost().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::AddAiProvider));
        }
    });
    ui.column().w_fill().p(8).gap(7).rounded(6).bg(palette.surface_2).border(1, border).children(|ui| {
        render_selected_provider_editor(ui, state, palette, actions);
    });
}

/// 渲染当前选中 AI 服务商的字段、API Key 与模型增删列表。
fn render_selected_provider_editor(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    let count = state.settings.providers.len();
    if count == 0 {
        ui.text("尚未配置服务商，请点击左侧「+ 添加服务商」。").text_sm().muted();
        return;
    }
    let idx = state.settings.selected_provider_idx.min(count - 1);
    state.settings.selected_provider_idx = idx;
    let active_pid = state.settings.active_provider_id.clone();
    let active_model = state.settings.active_model.clone();
    let ai_status = state.settings.ai_test_status.clone();
    let prov = &mut state.settings.providers[idx];
    render_provider_basic_fields(ui, prov, idx, count > 1, actions);
    setting_secret_field(ui, "API Key", &mut prov.api_key_draft, prov.has_api_key, actions);
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        if ui.button("拉取模型").icon(IconName::Refresh).outline().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::FetchAiModels(idx)));
        }
        if ui.button("测试模型").icon(IconName::Sparkle).outline().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::TestAiProvider(idx)));
        }
    });
    inline_status(ui, &ai_status, palette);
    render_provider_models(ui, prov, idx, &active_pid, &active_model, palette, actions);
}

/// 渲染服务商名称、协议与 Base URL 编辑区。
fn render_provider_basic_fields(
    ui: &mut Ui<'_>,
    prov: &mut AiProviderView,
    idx: usize,
    can_delete: bool,
    actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text(format_args!("ID: {}", prov.id)).text_sm().mono().muted();
        ui.spacer();
        if can_delete && ui.button("删除服务商").icon(IconName::Trash).danger().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::RemoveAiProvider(idx)));
        }
    });
    let protocols = [
        ("openai_chat".to_owned(), "OpenAI Chat Completions"),
        ("openai_responses".to_owned(), "OpenAI Responses"),
        ("anthropic".to_owned(), "Anthropic Messages"),
    ];
    ui.row().w_fill().gap(8).children(|ui| {
        ui.column().w_fill().children(|ui| {
            setting_text_field(ui, "服务商名称", &mut prov.name, "如 OpenAI / DeepSeek", actions);
        });
        ui.column().gap(3).children(|ui| {
            ui.text("接口协议").text_sm().muted();
            if ui.select(&mut prov.protocol, &protocols).w(195).small().changed() {
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
        });
    });
    setting_text_field(ui, "Base URL", &mut prov.base_url, "https://api.openai.com/v1", actions);
}

/// 渲染单个服务商下属模型列表、设为默认及新增模型输入。
fn render_provider_models(
    ui: &mut Ui<'_>,
    prov: &mut AiProviderView,
    prov_idx: usize,
    active_pid: &str,
    active_model: &str,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.text("已配置模型").text_sm().font_semibold();
    for (m_idx, model) in prov.models.iter().enumerate() {
        let is_active = prov.id == active_pid && model == active_model;
        ui.row().w_fill().px(6).py(3).gap(6).items_center().rounded(5).bg(palette.card_bg).children(|ui| {
            ui.text(model).text_sm().mono();
            ui.spacer();
            if is_active {
                ui.text("当前默认").text_sm().text_color(palette.green_text);
            } else if ui.button("设为默认").ghost().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::SetActiveAiModel {
                    provider_id: prov.id.clone(),
                    model: model.clone(),
                }));
            }
            if ui.button("×").ghost().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::RemoveAiModel {
                    provider_idx: prov_idx,
                    model_idx: m_idx,
                }));
            }
        });
    }
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text_input(&mut prov.new_model_draft).placeholder("输入模型名，如 gpt-4.1-mini").w_fill().small();
        if ui.button("添加模型").outline().small().clicked() {
            actions.push(UiAction::Settings(SettingsAction::AddAiModel(prov_idx)));
        }
    });
}

/// 渲染助手权限、自动压缩、引导建议、排队补充与上下文/输出上限配置。
fn render_ai_shared_knobs(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    let modes = [
        ("auto".to_owned(), "自动批准（只读工具自动执行）"),
        ("ask".to_owned(), "询问确认（每次工具调用前确认）"),
        ("full".to_owned(), "完全访问（自动执行全部工具）"),
    ];
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text("助手权限").text_sm().muted();
        if ui.select(&mut state.settings.permission_mode, &modes).w(260).small().changed() {
            actions.push(UiAction::Settings(SettingsAction::SaveNow));
        }
    });
    setting_check_row(ui, &mut state.settings.auto_compact, "自动压缩上下文", "接近上下文上限时将较旧对话摘要为一条继续。", actions);
    setting_check_row(ui, &mut state.settings.show_suggestions, "空会话显示引导建议", "新会话空白页展示可点击的示例提问。", actions);
    setting_check_row(ui, &mut state.settings.allow_steering, "生成中允许排队补充要求", "生成期间可直接输入补充要求并排队发送。", actions);
    ui.row().w_fill().gap(8).children(|ui| {
        ui.column().w_fill().children(|ui| {
            setting_text_field(ui, "模型上下文（tokens）", &mut state.settings.context_tokens, "256000", actions);
        });
        ui.column().w_fill().children(|ui| {
            setting_text_field(ui, "最大输出（tokens）", &mut state.settings.max_output_tokens, "12800", actions);
        });
    });
}
