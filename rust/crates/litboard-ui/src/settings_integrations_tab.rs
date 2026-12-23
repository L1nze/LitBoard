//! 设置中心「集成与服务」分组：BibTeX、MCP、划词翻译、期刊分区、AI 助手与检索服务。

use crate::settings_ai_tab::render_ai_assistant_card;
use crate::settings_dialog::{
    inline_status, setting_check_row, setting_secret_field, setting_text_field, settings_card,
};
use crate::settings_actions::SettingsAction;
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
    key_placeholder: &'static str,
    help_note: &'static str,
}

/// 根据服务商标识计算模型与凭据控件的启用态、标签及说明文案。
fn translator_field_meta(provider: &str, has_saved_key: bool) -> TranslatorFieldMeta {
    match provider {
        "volc" | "tencent" | "cnki" | "google" | "mymemory" => TranslatorFieldMeta {
            is_free: true, uses_model: false, cred_label: "凭据",
            model_placeholder: "免费接口无需模型", key_placeholder: "免费接口无需凭据",
            help_note: match provider {
                "volc" => "火山翻译：免费接口，无需凭据与模型即可直接划词翻译。",
                "tencent" => "腾讯交互翻译：免费接口，无需凭据与模型。",
                "cnki" => "CNKI 学术翻译：免费学术词典与句段翻译，无需凭据与模型。",
                "google" => "谷歌翻译：免费接口，无需凭据与模型（需可直连或系统代理）。",
                _ => "MyMemory：免费公开翻译接口，无需凭据与模型。",
            },
        },
        "aliyun" => TranslatorFieldMeta {
            is_free: false, uses_model: false, cred_label: "AccessKey ID@AccessKey Secret",
            model_placeholder: "机器翻译无需模型",
            key_placeholder: if has_saved_key { "已保存（留空则保持原 AK/SK）" } else { "输入 AccessKey ID@AccessKey Secret" },
            help_note: "阿里云机器翻译：使用 AccessKey ID@AccessKey Secret 鉴权，机器翻译无需模型名。",
        },
        _ => TranslatorFieldMeta {
            is_free: false, uses_model: true, cred_label: "API Key",
            model_placeholder: "留空使用服务商默认模型",
            key_placeholder: if has_saved_key { "已保存（留空则保持原 Key）" } else { "输入服务商 API Key" },
            help_note: match provider {
                "deepseek" => "DeepSeek：大模型学术翻译，留空模型名使用服务商默认模型。",
                "qwen" => "Qwen (DashScope)：通义千问翻译，留空模型名使用服务商默认模型。",
                _ => "OpenAI：大模型学术翻译，留空模型名使用服务商默认模型。",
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
    settings_card(ui, "划词翻译", palette, |ui| {
        let providers = [
            ("volc".to_owned(), "火山翻译（免费）"), ("tencent".to_owned(), "腾讯交互翻译（免费）"),
            ("google".to_owned(), "谷歌翻译（免费）"), ("cnki".to_owned(), "CNKI 学术翻译（免费）"),
            ("mymemory".to_owned(), "MyMemory（免费）"), ("qwen".to_owned(), "Qwen (DashScope Key)"),
            ("aliyun".to_owned(), "阿里云机器翻译 (AK/SK)"), ("openai".to_owned(), "OpenAI"),
            ("deepseek".to_owned(), "DeepSeek"),
        ];
        let targets = [("zh".to_owned(), "简体中文"), ("en".to_owned(), "English")];
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            ui.text("服务商").text_sm().muted();
            if ui.select(&mut state.settings.translator_provider, &providers).w(182).small().changed() {
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
            ui.text("目标").text_sm().muted();
            if ui.select(&mut state.settings.translator_target, &targets).w(96).small().changed() {
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
        });
        let meta = translator_field_meta(&state.settings.translator_provider, state.settings.has_translator_key);
        render_translator_dynamic_inputs(ui, state, &meta, actions);
        ui.text(meta.help_note).text_sm().muted();
        setting_check_row(ui, &mut state.settings.translator_auto, "划选内容后自动翻译", "在阅读器划选文本后立即翻译。", actions);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui.button("测试连接").outline().small().clicked() { actions.push(UiAction::Settings(SettingsAction::TestTranslator)); }
            inline_status(ui, &state.settings.translator_test_status, palette);
        });
    });
}

/// 渲染划词翻译动态启用/禁用的模型与凭据输入框行。
fn render_translator_dynamic_inputs(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    meta: &TranslatorFieldMeta,
    actions: &mut Vec<UiAction>,
) {
    ui.row().w_fill().gap(8).children(|ui| {
        ui.column().w_fill().gap(3).children(|ui| {
            ui.text("模型（可选）").text_sm().muted();
            if ui.text_input(&mut state.settings.translator_model)
                .placeholder(meta.model_placeholder).disabled(!meta.uses_model).w_fill().small().changed()
            {
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
        });
        ui.column().w_fill().gap(3).children(|ui| {
            let tag = if meta.is_free { "免凭据" } else if state.settings.has_translator_key { "已加密保存" } else { "未配置" };
            ui.row().w_fill().items_center().children(|ui| {
                ui.text(meta.cred_label).text_sm().muted();
                ui.spacer();
                ui.text(tag).text_sm().muted();
            });
            if ui.text_input(&mut state.settings.translator_key_draft)
                .password().revealable().placeholder(meta.key_placeholder).disabled(meta.is_free).w_fill().small().changed()
            {
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
        });
    });
}

/// 渲染期刊分区（OneScholar / SciGreat 与 EasyScholar）卡片。
fn render_journal_rank_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, "期刊分区", palette, |ui| {
        let providers = [
            ("scigreat".to_owned(), "OneScholar / SciGreat"),
            ("easyscholar".to_owned(), "EasyScholar 会员 API（免费）"),
        ];
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text("数据服务商").text_sm().muted();
            if ui.select(&mut state.settings.rank_provider, &providers).w(240).small().changed() {
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
        });
        let (key_label, saved) = if state.settings.rank_provider == "easyscholar" {
            ("EasyScholar SecretKey", state.settings.has_easyscholar_key)
        } else {
            ("OneScholar / SciGreat API Key", state.settings.has_scigreat_key)
        };
        setting_secret_field(ui, key_label, &mut state.settings.rank_key_draft, saved, actions);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui.button("测试 API").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::TestJournalRank));
            }
            inline_status(ui, &state.settings.rank_test_status, palette);
        });
    });
}

/// 渲染科研检索与元数据服务（OpenAlex/万方/S2/Elsevier/TinyFish）卡片。
fn render_research_sources_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, "检索与元数据服务", palette, |ui| {
        setting_text_field(ui, "OpenAlex / Crossref 邮箱（polite pool）", &mut state.settings.openalex_email, "you@example.com", actions);
        ui.row().w_fill().gap(8).children(|ui| {
            ui.column().w_fill().children(|ui| {
                setting_secret_field(ui, "OpenAlex API Key", &mut state.settings.openalex_key_draft, state.settings.has_openalex_key, actions);
            });
            ui.column().w_fill().children(|ui| {
                setting_secret_field(ui, "万方 APPKEY", &mut state.settings.wanfang_key_draft, state.settings.has_wanfang_key, actions);
            });
        });
        ui.row().w_fill().gap(8).children(|ui| {
            ui.column().w_fill().children(|ui| {
                setting_secret_field(ui, "Semantic Scholar Key", &mut state.settings.s2_key_draft, state.settings.has_s2_key, actions);
            });
            ui.column().w_fill().children(|ui| {
                setting_secret_field(ui, "Elsevier API Key", &mut state.settings.elsevier_key_draft, state.settings.has_elsevier_key, actions);
            });
        });
        setting_check_row(ui, &mut state.settings.web_search_enabled, "科研网页检索（TinyFish，实验）", "抓取公开学术域白名单正文入全文检索。", actions);
        setting_secret_field(ui, "TinyFish API Key", &mut state.settings.tinyfish_key_draft, state.settings.has_tinyfish_key, actions);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui.button("测试全部服务").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::TestResearchSources));
            }
            inline_status(ui, &state.settings.sources_test_status, palette);
        });
    });
}
