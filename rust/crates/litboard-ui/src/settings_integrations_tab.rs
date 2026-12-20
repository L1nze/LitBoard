//! 设置中心「集成与服务」分组：BibTeX、MCP、划词翻译、期刊分区、AI 助手、检索与嵌入。

use crate::settings_ai_tab::render_ai_assistant_card;
use crate::settings_dialog::{
    inline_status, setting_check_row, setting_secret_field, setting_text_field, settings_card,
};
use crate::settings_actions::SettingsAction;
use crate::state::{UiAction, UiViewState};
use crate::theme::UiPalette;
use cpui::{IconName, Ui};

/// 渲染「集成与服务」分组全部 7 张卡片。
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
    render_embedding_card(ui, state, palette, actions);
}

/// 渲染 BibTeX 自动导出与 PDF 重命名模板卡片。
fn render_bib_rename_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, "BibTeX 自动同步与附件重命名", palette, |ui| {
        setting_text_field(ui, "自动同步 .bib 路径", &mut state.settings.bib_export_path, "留空不自动导出；例如 D:\\Paper\\refs.bib", actions);
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            if ui.button("选择 .bib 文件…").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::PickPath("bib".into())));
            }
            if ui.button("立即导出").primary().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::ExportBibNow));
            }
            if ui.button("清除").ghost().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::ClearBibPath));
            }
            inline_status(ui, &state.settings.bib_export_status, palette);
        });
        setting_text_field(ui, "PDF 重命名模板", &mut state.settings.pdf_rename_template, "{author} - {year} - {title}", actions);
        setting_check_row(
            ui,
            &mut state.settings.auto_rename_on_import,
            "导入或元数据补全后自动按模板重命名 PDF",
            "可用占位符：{author} {authors3} {year} {title} {venue} {citekey}",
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
    settings_card(ui, "本地只读 MCP（外部智能体接入）", palette, |ui| {
        ui.text("粘贴到 Claude Desktop / Cursor MCP 配置即可只读检索文献库、读取全文及导出 BibTeX。").text_sm().muted();
        ui.scroll().w_fill().h(112).p(8).rounded(6).bg(palette.surface_2).children(|ui| {
            let preview = if state.settings.mcp_config_json.is_empty() { "{}" } else { &state.settings.mcp_config_json };
            ui.text(preview).text_sm().mono();
        });
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui.button("复制 MCP 配置").icon(IconName::Copy).outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::CopyMcpConfig));
            }
            inline_status(ui, &state.settings.mcp_status, palette);
        });
    });
}

/// 渲染划词翻译服务商、目标语言、模型与自动翻译卡片。
fn render_translator_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, "划词翻译", palette, |ui| {
        let providers = [
            ("volc".to_owned(), "火山翻译（免费）"),
            ("tencent".to_owned(), "腾讯交互翻译（免费）"),
            ("google".to_owned(), "谷歌翻译（免费）"),
            ("cnki".to_owned(), "CNKI 学术翻译（免费）"),
            ("mymemory".to_owned(), "MyMemory（免费）"),
            ("qwen".to_owned(), "Qwen (DashScope Key)"),
            ("aliyun".to_owned(), "阿里云机器翻译 (AK/SK)"),
            ("openai".to_owned(), "OpenAI"),
            ("deepseek".to_owned(), "DeepSeek"),
        ];
        let targets = [("zh".to_owned(), "简体中文"), ("en".to_owned(), "English")];
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text("服务商").text_sm().muted();
            if ui.select(&mut state.settings.translator_provider, &providers).w(210).small().changed() {
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
            ui.text("目标语言").text_sm().muted();
            if ui.select(&mut state.settings.translator_target, &targets).w(120).small().changed() {
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
        });
        ui.row().w_fill().gap(8).children(|ui| {
            ui.column().w_fill().children(|ui| {
                setting_text_field(ui, "模型（可选）", &mut state.settings.translator_model, "留空使用默认模型", actions);
            });
            ui.column().w_fill().children(|ui| {
                setting_secret_field(ui, "API Key", &mut state.settings.translator_key_draft, state.settings.has_translator_key, actions);
            });
        });
        setting_check_row(ui, &mut state.settings.translator_auto, "划选内容后自动翻译", "在阅读器划选文本后立即翻译。", actions);
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui.button("测试连接").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::TestTranslator));
            }
            inline_status(ui, &state.settings.translator_test_status, palette);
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

/// 渲染调研库向量嵌入模型与索引构建卡片。
fn render_embedding_card(
    ui: &mut Ui<'_>,
    state: &mut UiViewState,
    palette: &UiPalette,
    actions: &mut Vec<UiAction>,
) {
    settings_card(ui, "向量嵌入（调研库 · 可选）", palette, |ui| {
        let providers = [
            (String::new(), "自定义 / 不预设"),
            ("dashscope".to_owned(), "通义千问（DashScope）"),
            ("zhipu".to_owned(), "智谱 AI（Zhipu AI）"),
            ("openai".to_owned(), "OpenAI"),
            ("ollama".to_owned(), "本地 ollama"),
        ];
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text("向量模型服务商").text_sm().muted();
            if ui.select(&mut state.settings.embed_provider, &providers).w(220).small().changed() {
                actions.push(UiAction::Settings(SettingsAction::SaveNow));
            }
        });
        setting_text_field(ui, "Base URL", &mut state.settings.embed_base_url, "留空则沿用 AI 助手端点", actions);
        ui.row().w_fill().gap(8).children(|ui| {
            ui.column().w_fill().children(|ui| {
                setting_secret_field(ui, "API Key", &mut state.settings.embed_key_draft, state.settings.has_embed_key, actions);
            });
            ui.column().w_fill().children(|ui| {
                setting_text_field(ui, "向量模型名", &mut state.settings.embed_model, "如 text-embedding-v3", actions);
            });
        });
        ui.text(format_args!("端点：{} · {}", state.settings.embed_source_hint, state.settings.embed_usage_hint)).text_sm().muted();
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui.button("测试向量模型").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::TestEmbedding));
            }
            if ui.button("构建 / 更新向量索引").outline().small().clicked() {
                actions.push(UiAction::Settings(SettingsAction::BuildEmbeddingIndex));
            }
            inline_status(ui, &state.settings.embed_status, palette);
        });
    });
}
