//! 设置中心「集成与服务」分组：BibTeX、MCP、划词翻译、期刊分区、AI 助手与检索服务。

use crate::settings_ai_tab::render_ai_assistant_card;
use crate::settings_dialog::{
    inline_status, setting_check_row, setting_secret_field, setting_text_field, settings_card,
};
use crate::settings_actions::{SecretField, SettingsAction};
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

/// 渲染「集成与服务」分组全部 6 张卡片。
pub(crate) fn render_integrations_tab(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    render_bib_rename_card(ui, state, palette, actions);
    render_mcp_card(ui, state, palette, actions);
    render_translator_card(ui, state, palette, actions);
    render_journal_rank_card(ui, state, palette, actions);
    render_ai_assistant_card(ui, state, palette, actions);
    render_research_sources_card(ui, state, palette, actions);
}

/// 渲染 BibTeX 自动导出与 PDF 重命名模板卡片。
fn render_bib_rename_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, palette.t("BibTeX 自动同步与附件重命名", "BibTeX sync and file names"), palette, |ui| {
        setting_text_field(ui, palette.t("自动同步 .bib 路径", "Automatic .bib export path"), &mut state.settings.bib_export_path, palette.t("留空不自动导出；例如 D:\\Paper\\refs.bib", "Leave blank to disable automatic export"), actions);
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            if ui.button(palette.t("选择 .bib 文件…", "Choose .bib file…")).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::PickPath("bib".into())));
            }
            if ui.button(palette.t("立即导出", "Export now")).primary().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::ExportBibNow));
            }
            if ui.button(palette.t("清除", "Clear")).ghost().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::ClearBibPath));
            }
            inline_status(ui, &state.settings.bib_export_status, palette);
        });
        setting_text_field(ui, palette.t("PDF 重命名模板", "PDF name template"), &mut state.settings.pdf_rename_template, "{author} - {year} - {title}", actions);
        setting_check_row(
            ui,
            &mut state.settings.auto_rename_on_import,
            palette.t("导入或元数据补全后自动按模板重命名 PDF", "Rename PDFs on import or metadata updates"),
            palette.t("可用占位符：{author} {authors3} {year} {title} {venue} {citekey}", "Fields include {author} {authors3} {year} {title} {venue} {citekey}"),
            actions,
        );
    });
}

/// 渲染本地只读 MCP JSON 配置生成与一键复制卡片。
fn render_mcp_card(
    ui: &mut Ui<'_>,
    state: &UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, palette.t("本地只读 MCP（外部智能体接入）", "Local read-only MCP"), palette, |ui| {
        ui.text(palette.t("粘贴到 Claude Desktop / Cursor MCP 配置即可只读检索文献库、读取全文及导出 BibTeX。", "Paste into Claude Desktop or Cursor to search, read and export BibTeX.")).text_sm().muted();
        ui.scroll().w_fill().h(112).p(8).rounded(6).bg(palette.surface_2).children(|ui| {
            let preview = if state.settings.mcp_config_json.is_empty() { "{}" } else { &state.settings.mcp_config_json };
            ui.text(preview).text_sm().mono();
        });
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui.button(palette.t("复制 MCP 配置", "Copy MCP configuration")).icon(IconName::Copy).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::CopyMcpConfig));
            }
            inline_status(ui, &state.settings.mcp_status, palette);
        });
    });
}

/// 划词翻译服务商动态表单元数据（严格对齐 Electron `js/app/settings-sections.js`）。
struct TranslatorFieldMeta {
    is_free: bool,
    uses_model: bool,
    cred_label: &'static str,
    model_placeholder: &'static str,
    help_note: &'static str,
}

/// 根据服务商标识计算模型与凭据控件的启用态、标签及说明文案。
fn translator_field_meta(provider: &str, palette: &UiPalette) -> TranslatorFieldMeta {
    match provider {
        "volc" | "tencent" | "cnki" | "google" | "mymemory" => TranslatorFieldMeta {
            is_free: true, uses_model: false, cred_label: palette.t("凭据", "Credentials"),
            model_placeholder: palette.t("免费接口无需模型", "No model needed for free services"),
            help_note: match provider {
                "volc" => palette.t("火山翻译：免费接口，无需凭据与模型即可直接划词翻译。", "Volcengine Translation is free and needs no credentials or model."),
                "tencent" => palette.t("腾讯交互翻译：免费接口，无需凭据与模型。", "Tencent Interactive Translation is free and needs no credentials or model."),
                "cnki" => palette.t("CNKI 学术翻译：免费学术词典与句段翻译，无需凭据与模型。", "CNKI offers a free academic dictionary and translation without credentials or a model."),
                "google" => palette.t("谷歌翻译：免费接口，无需凭据与模型（需可直连或系统代理）。", "Google Translate is free and needs no credentials or model. It requires direct access or a system proxy."),
                _ => palette.t("MyMemory：免费公开翻译接口，无需凭据与模型。", "MyMemory is free and needs no credentials or model."),
            },
        },
        "aliyun" => TranslatorFieldMeta {
            is_free: false, uses_model: false, cred_label: "AccessKey ID@AccessKey Secret",
            model_placeholder: palette.t("机器翻译无需模型", "No model needed"),
            help_note: palette.t("阿里云机器翻译：使用 AccessKey ID@AccessKey Secret 鉴权，机器翻译无需模型名。", "Alibaba Cloud Machine Translation uses AccessKey ID@AccessKey Secret and needs no model."),
        },
        _ => TranslatorFieldMeta {
            is_free: false, uses_model: true, cred_label: "API Key",
            model_placeholder: palette.t("留空使用服务商默认模型", "Leave blank to use the provider default"),
            help_note: match provider {
                "deepseek" => palette.t("DeepSeek：大模型学术翻译，留空模型名使用服务商默认模型。", "DeepSeek offers academic translation. Leave the model blank to use the provider default."),
                "qwen" => palette.t("Qwen (DashScope)：通义千问翻译，留空模型名使用服务商默认模型。", "Qwen uses DashScope. Leave the model blank to use the provider default."),
                _ => palette.t("OpenAI：大模型学术翻译，留空模型名使用服务商默认模型。", "OpenAI offers academic translation. Leave the model blank to use the provider default."),
            },
        },
    }
}

/// 渲染划词翻译服务商、目标语言、动态禁用模型/凭据与帮助说明卡片。
fn render_translator_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, palette.t("划词翻译", "Selection translation"), palette, |ui| {
        render_translator_selection(ui, state, palette, actions);
        let meta = translator_field_meta(&state.settings.translator_provider, palette);
        render_translator_dynamic_inputs(ui, state, &meta, palette, actions);
        ui.text(meta.help_note).text_sm().muted();
        setting_check_row(ui, &mut state.settings.translator_auto, palette.t("划选内容后自动翻译", "Translate selected text automatically"), palette.t("在阅读器划选文本后立即翻译。", "Translate text as soon as it is selected in the reader."), actions);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui.button(palette.t("测试连接", "Test connection")).outline().small().clicked() { actions.push(UiAction::Settings(SettingsAction::TestTranslator)); }
            inline_status(ui, &state.settings.translator_test_status, palette);
        });
    });
}

/// 选择翻译服务商和目标语言，保留服务切换与即时保存动作。
fn render_translator_selection(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let providers = [
        ("volc".to_owned(), palette.t("火山翻译（免费）", "Volcengine (free)")),
        ("tencent".to_owned(), palette.t("腾讯交互翻译（免费）", "Tencent (free)")),
        ("google".to_owned(), palette.t("谷歌翻译（免费）", "Google Translate (free)")),
        ("cnki".to_owned(), palette.t("CNKI 学术翻译（免费）", "CNKI Academic (free)")),
        ("mymemory".to_owned(), palette.t("MyMemory（免费）", "MyMemory (free)")),
        ("qwen".to_owned(), "Qwen (DashScope Key)"),
        ("aliyun".to_owned(), palette.t("阿里云机器翻译 (AK/SK)", "Alibaba Cloud (AK/SK)")),
        ("openai".to_owned(), "OpenAI"),
        ("deepseek".to_owned(), "DeepSeek"),
    ];
    let targets = [("zh".to_owned(), palette.t("简体中文", "Simplified Chinese")), ("en".to_owned(), "English")];
    ui.row().w_fill().gap(6).items_center().children(|ui| {
        ui.text(palette.t("服务商", "Provider")).text_sm().muted();
        let mut provider = state.settings.translator_provider.clone();
        if ui.select(&mut provider, &providers).w(182).small().changed() {
            actions.push(UiAction::Settings(SettingsAction::SelectTranslator(provider)));
        }
        ui.text(palette.t("目标", "Target language")).text_sm().muted();
        if ui.select(&mut state.settings.translator_target, &targets).w(96).small().changed() {
            actions.push(UiAction::Settings(SettingsAction::SaveNow));
        }
    });
}

/// 渲染划词翻译动态启用/禁用的模型与凭据输入框行。
fn render_translator_dynamic_inputs(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    meta: &TranslatorFieldMeta,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().gap(8).children(|ui| {
        ui.column().w_fill().gap(3).children(|ui| {
            ui.text(palette.t("模型（可选）", "Model (optional)")).text_sm().muted();
            if ui.text_input(&mut state.settings.translator_model)
                .placeholder(meta.model_placeholder).disabled(!meta.uses_model).w_fill().small().changed()
            {
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
        });
        if meta.is_free {
            ui.column().w_fill().gap(3).children(|ui| {
                ui.text(palette.t("凭据", "Credentials")).text_sm().muted();
                ui.text(palette.t("免费接口无需凭据", "Free services need no credentials")).text_sm().muted();
            });
        } else {
            let field = SecretField::Translator(state.settings.translator_provider.clone());
            setting_secret_field(ui, meta.cred_label, &mut state.settings.translator_key_draft,
                field, &state.settings.secret_hints, palette, actions);
        }
    });
}

/// 渲染期刊分区（OneScholar / SciGreat 与 EasyScholar）卡片。
fn render_journal_rank_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, palette.t("期刊分区", "Journal rankings"), palette, |ui| {
        render_rank_provider_selection(ui, state, palette, actions);
        let (key_label, field) = if state.settings.rank_provider == "easyscholar" {
            ("EasyScholar SecretKey", SecretField::EasyScholar)
        } else {
            ("OneScholar / SciGreat API Key", SecretField::SciGreat)
        };
        setting_secret_field(ui, key_label, &mut state.settings.rank_key_draft, field, &state.settings.secret_hints, palette, actions);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui.button(palette.t("测试 API", "Test API")).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::TestJournalRank));
            }
            inline_status(ui, &state.settings.rank_test_status, palette);
        });
    });
}

/// 选择期刊分区数据服务商，保留原服务的凭据切换动作。
fn render_rank_provider_selection(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let providers = [
        ("scigreat".to_owned(), "OneScholar / SciGreat"),
        ("easyscholar".to_owned(), palette.t("EasyScholar 会员 API（免费）", "EasyScholar membership API (free)")),
    ];
    ui.row().w_fill().gap(8).items_center().children(|ui| {
        ui.text(palette.t("数据服务商", "Data provider")).text_sm().muted();
        let mut provider = state.settings.rank_provider.clone();
        if ui.select(&mut provider, &providers).w(240).small().changed() {
            actions.push(UiAction::Settings(SettingsAction::SelectRankProvider(provider)));
        }
    });
}

/// 渲染科研检索与元数据服务（OpenAlex/万方/S2/Elsevier）卡片。
fn render_research_sources_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, palette.t("检索与元数据服务", "Search and metadata services"), palette, |ui| {
        setting_text_field(ui, palette.t("OpenAlex / Crossref 邮箱（polite pool）", "OpenAlex / Crossref email (polite pool)"), &mut state.settings.openalex_email, "you@example.com", actions);
        render_research_source_keys(ui, state, palette, actions);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui.button(palette.t("测试全部服务", "Test all services")).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::TestResearchSources));
            }
            inline_status(ui, &state.settings.sources_test_status, palette);
        });
    });
}

/// 分两行渲染四个检索服务凭据及各自的保存提示。
fn render_research_source_keys(ui: &mut Ui<'_>, state: &mut UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let view = &mut state.settings;
    ui.row().w_fill().gap(8).children(|ui| {
        ui.column().w_fill().children(|ui| {
            setting_secret_field(ui, "OpenAlex API Key", &mut view.openalex_key_draft,
                SecretField::OpenAlex, &view.secret_hints, palette, actions);
        });
        ui.column().w_fill().children(|ui| {
            setting_secret_field(ui, palette.t("万方 APPKEY", "Wanfang APPKEY"), &mut view.wanfang_key_draft,
                SecretField::Wanfang, &view.secret_hints, palette, actions);
        });
    });
    ui.row().w_fill().gap(8).children(|ui| {
        ui.column().w_fill().children(|ui| {
            setting_secret_field(ui, "Semantic Scholar Key", &mut view.s2_key_draft,
                SecretField::SemanticScholar, &view.secret_hints, palette, actions);
        });
        ui.column().w_fill().children(|ui| {
            setting_secret_field(ui, "Elsevier API Key", &mut view.elsevier_key_draft,
                SecretField::Elsevier, &view.secret_hints, palette, actions);
        });
    });
}
