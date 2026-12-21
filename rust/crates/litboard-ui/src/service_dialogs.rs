//! 更新与向量服务弹窗。
#![forbid(unsafe_code)]
use super::{IntegrationAction, Ui, UiAction, UiViewState, sync_dialog_flag};
use crate::SettingsAction;

/// 展示校验下载选项和手动发布页入口。
pub(super) fn render_update(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.key("overlay-update", |ui| {
        let view = &mut state.integrations;
        sync_dialog_flag(ui, "update", view.update_open);
        ui.dialog("update").title("应用更新").children(|ui| {
            ui.column().w(430).gap(8).children(|ui| {
                ui.text(&state.update_status_text);
                ui.text(&view.download_status).text_sm();
                if view.update_release_url.is_some() {
                    ui.text("下载后会校验 SHA-256，安装包需手动运行。").text_sm().muted();
                    if ui.button("下载并校验").primary().disabled(view.download_busy).clicked() {
                        actions.push(UiAction::Integration(IntegrationAction::DownloadUpdate));
                    }
                    if ui.button("打开 GitHub 发布页").outline().clicked() {
                        actions.push(UiAction::Integration(IntegrationAction::OpenUpdateReleaseUrl));
                    }
                }
                if ui.button("关闭").ghost().clicked() { view.update_open = false; }
            });
        });
        if ui.dialog_dismissed("update") { view.update_open = false; }
    });
}

/// 明示构建时发送的文献内容和目标端点。
pub(super) fn render_embedding(ui: &mut Ui<'_>, state: &mut UiViewState, actions: &mut Vec<UiAction>) {
    ui.key("overlay-embedding", |ui| {
        sync_dialog_flag(ui, "embedding", state.integrations.embedding_open);
        let s = &mut state.settings;
        ui.dialog("embedding").title("向量索引").children(|ui| {
            ui.column().w(440).gap(8).children(|ui| {
                ui.text("构建时将调研库标题、摘要和关键词发送至下方服务。").text_sm();
                let local = s.embed_provider == "ollama";
                if ui.button(if local { "Ollama · 切换至 HTTPS" } else { "HTTPS · 切换至本机 Ollama" }).outline().clicked() {
                    s.embed_provider = if local { "openai" } else { "ollama" }.into();
                    s.embed_base_url = if local { "" } else { "http://127.0.0.1:11434/v1" }.into();
                }
                ui.text_input(&mut s.embed_base_url).placeholder("服务地址（含 /v1）").w_fill();
                ui.text_input(&mut s.embed_model).placeholder("嵌入模型").w_fill();
                ui.text_input(&mut s.embed_key_draft).password().placeholder(if s.has_embed_key { "已保存密钥" } else { "API Key" }).w_fill();
                ui.text(&s.embed_status).text_sm();
                ui.row().gap(8).children(|ui| {
                    if ui.button("测试").outline().clicked() { actions.push(UiAction::Settings(SettingsAction::TestEmbedding)); }
                    if ui.button("构建索引").primary().clicked() { actions.push(UiAction::Settings(SettingsAction::BuildEmbeddingIndex)); }
                    if ui.button("关闭").ghost().clicked() { state.integrations.embedding_open = false; }
                });
            });
        });
        if ui.dialog_dismissed("embedding") { state.integrations.embedding_open = false; }
    });
}
