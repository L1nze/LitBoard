//! 引用弹窗、Word 和本机文件对话框共用的样式动作。

use crate::app_settings::save_settings_atomic;
use crate::live_word::StyleSelection;
use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::{build_citation_previews, citation_bibliography};
use litboard_types::PaperId;
use litboard_ui::integration_state::{CslAction, CslTarget};
use litboard_ui::WordStyleOption;
use std::path::Path;

impl AppState {
    /// 处理样式选择、显式下载和复制。
    pub(super) fn dispatch_csl(&mut self, target: CslTarget, action: CslAction, fx: &mut DispatchEffects) {
        let source = &self.integrations.word.csl_source;
        let (selection, register) = match action {
            CslAction::Select(key) => (source.load(&key), false),
            CslAction::FilePicked(path) => (source.import(Path::new(&path)), true),
            CslAction::Fetch(id) => (source.fetch(&id), true),
            CslAction::Import => { fx.csl_dialog_target = Some(target); return; }
            CslAction::Preview => { self.refresh_citation_preview(); return; }
            CslAction::Copy(id) => { self.copy_csl_preview(&id, fx); return; }
        };
        match selection {
            Ok(selection) => self.apply_csl_choice(target, selection, register, fx),
            Err(error) => self.show_csl_error(target, error, fx),
        }
    }

    /// 保存全局值或文档覆盖值并更新投影。
    fn apply_csl_choice(&mut self, target: CslTarget, choice: StyleSelection, register: bool, fx: &mut DispatchEffects) {
        let key = choice.key.clone();
        if register {
            self.settings.custom_csl_styles.insert(key.clone(), choice.style.title.clone());
            fx.toast = Some(format!("已载入 CSL 样式「{}」", choice.style.title));
        }
        let word = &mut self.integrations.word;
        let update_default = target == CslTarget::Citation || word.selected_doc_id().is_empty();
        if update_default {
            self.settings.citation_style = key;
        } else {
            self.settings.word_doc_styles.insert(word.selected_doc_id().into(), key);
        }
        if target == CslTarget::Word {
            word.set_ok(format!("已选择 CSL 样式「{}」", choice.style.title));
            word.apply_choice(choice);
        } else if !self.settings.word_doc_styles.contains_key(word.selected_doc_id()) {
            self.restore_word_doc_style();
        }
        self.sync_csl_choices();
        self.sync_word_view();
        self.refresh_citation_preview();
        if let Err(error) = save_settings_atomic(&self.settings_rt.config_dir, &self.settings) {
            fx.toast = Some(format!("保存 CSL 样式选择失败：{error}"));
        }
    }

    /// 保留可用预览并展示样式源错误。
    fn show_csl_error(&mut self, target: CslTarget, error: String, fx: &mut DispatchEffects) {
        let message = format!("载入 CSL 失败：{error}");
        if target == CslTarget::Word {
            self.integrations.word.set_err(message.clone());
            self.sync_word_view();
        } else {
            self.view.integrations.citation.status = message.clone();
        }
        fx.toast = Some(message);
    }

    /// 投影已保存的样式列表和默认值。
    pub(crate) fn sync_csl_choices(&mut self) {
        let custom = self.settings.custom_csl_styles.iter().map(|(key, title)| (key.clone(), title.clone())).collect();
        self.view.integrations.custom_csl_styles = custom;
        let selected = WordStyleOption::from_id(&self.settings.citation_style)
            .map_or_else(|| self.settings.citation_style.clone(), |style| style.id().to_owned());
        self.view.integrations.citation.style_key = selected;
    }

    /// 只在引用弹窗打开时计算当前文献。
    pub(crate) fn refresh_citation_preview(&mut self) {
        if !self.view.cite_dialog_open { return; }
        let id = self.view.focused_paper().map(|paper| paper.id.clone());
        let paper = id.as_ref().and_then(|id| self.workspace_ref().papers.iter()
            .find(|paper| &paper.id == id));
        let (fixed, selected) = paper.map_or_else(|| (Vec::new(), Ok(String::new())), |paper| {
            let rendered = self.integrations.word.csl_source.load(&self.settings.citation_style)
                .and_then(|choice| citation_bibliography(paper, &choice.style));
            (build_citation_previews(paper), rendered)
        });
        self.view.citation_previews = fixed;
        let view = &mut self.view.integrations.citation;
        view.paper_id = id;
        (view.bibliography, view.status) = match selected {
            Ok(text) if text.is_empty() => (text, "此样式没有生成书目条目。".into()),
            Ok(text) => (text, String::new()),
            Err(error) => (String::new(), format!("CSL 渲染失败：{error}")),
        };
    }

    /// 复制当前已显示的条目并核对文献。
    fn copy_csl_preview(&mut self, id: &PaperId, fx: &mut DispatchEffects) {
        let preview = &self.view.integrations.citation;
        if preview.paper_id.as_ref() == Some(id) && !preview.bibliography.is_empty()
            && self.view.focused_paper().is_some_and(|paper| &paper.id == id)
        {
            self.copy_text_effect("citation:copy", preview.bibliography.clone(), fx);
        }
    }
}
