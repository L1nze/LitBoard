//! 阅读标签页、多格式引文导出、AI 会话入口与离线更新动作分发实现。

use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::{
    format_citation, next_permission_mode,
    open_real_reader_tab, open_synthetic_reader_tab, permission_mode_label,
};
use litboard_model::{AttachmentSnapshot, PaperSnapshot};
use litboard_platform::ClipboardAction;
use litboard_types::PaperId;
use litboard_ui::CitationStyle;
use std::path::Path;

/// 生成按 `(paper_id, attachment_id)` 隔离的阅读标签页唯一键。
pub(crate) fn reader_tab_key(paper_id: &PaperId, attachment_id: &str) -> String {
    format!("tab_{}::{attachment_id}", paper_id.as_str())
}

impl AppState {
    /// 写入剪贴板副作用与轻提示。
    pub(crate) fn copy_text_effect(&mut self, channel: &str, text: String, fx: &mut DispatchEffects) {
        self.record_command(channel, &text);
        fx.clipboard = Some(ClipboardAction::CopyText(text));
        fx.toast = Some("已复制到剪贴板".into());
    }

    /// 复制指定样式的格式化引文。
    pub(crate) fn copy_formatted_citation(
        &mut self,
        pid: &PaperId,
        style: CitationStyle,
        fx: &mut DispatchEffects,
    ) {
        if let Some(paper) = self.workspace_ref().papers.iter().find(|p| &p.id == pid) {
            match format_citation(paper, style) {
                Ok(text) if !text.is_empty() => self.copy_text_effect("citation:copy", text, fx),
                Ok(_) => fx.toast = Some("此样式没有生成书目条目。".into()),
                Err(error) => fx.toast = Some(format!("CSL 渲染失败：{error}")),
            }
        }
    }

    /// 按 PDF、EPUB 或可用样本打开文献。
    pub(crate) fn open_paper_reader(&mut self, pid: &PaperId, fx: &mut DispatchEffects) {
        let Some(paper) = self.workspace_ref().papers.iter()
            .find(|p| &p.id == pid && p.deleted_at.is_none()) else { return };
        let attachment = self.preferred_reader_attachment(paper).or_else(|| paper.attachments.first());
        if let Some(att) = attachment {
            let id = att.id.as_str().to_owned();
            self.handle_open_attachment(pid, &id, fx);
        } else if self.is_reader_sample(paper) {
            let paper = paper.clone();
            self.activate_or_open_synthetic_tab(&paper, &reader_tab_key(pid, ""), &paper.title, fx);
        } else {
            fx.toast = Some("该文献暂无本地附件，请先添加或获取 PDF".into());
        }
    }

    /// 优先选用真实阅读附件，PDF 优先于 EPUB。
    pub(crate) fn preferred_reader_attachment<'a>(&self, paper: &'a PaperSnapshot) -> Option<&'a AttachmentSnapshot> {
        paper.attachments.iter().filter(|att| matches!(att.kind.as_str(), "pdf" | "epub"))
            .min_by_key(|att| (self.is_reader_sample_attachment(paper, att), att.kind != "pdf"))
    }

    /// 判断文献是否属于内置演示样本。
    pub(crate) fn is_reader_sample(&self, paper: &PaperSnapshot) -> bool {
        self.library.is_none() && paper.id.as_str().starts_with("p_syn_")
    }

    /// 识别原始示例附件，避免读取其占位路径。
    pub(crate) fn is_reader_sample_attachment(&self, paper: &PaperSnapshot, att: &AttachmentSnapshot) -> bool {
        self.is_reader_sample(paper)
            && att.id.as_str().strip_prefix("att_") == paper.id.as_str().strip_prefix("p_syn_")
            && att.fingerprint.is_empty() && Path::new(&att.path).starts_with("pdfs")
    }

    /// 打开指定文献阅读标签并立即跳转到指定 0 基页码（供全文命中页徽标直达）。
    pub(crate) fn handle_open_paper_at_page(&mut self, pid: &PaperId, page_index: usize, fx: &mut DispatchEffects) {
        let attachment = self.view.visible_papers.iter()
            .find(|row| &row.id == pid && row.fulltext_hit_pages.contains(&page_index.saturating_add(1)))
            .and_then(|row| row.fulltext_attachment_id.clone());
        let query = attachment.as_ref().filter(|_| self.view.fulltext_enabled).map(|_| self.view.search_query.clone());
        if let Some(id) = &attachment { self.handle_open_attachment(pid, id, fx); }
        else { self.open_paper_reader(pid, fx); }
        let active = self.view.active_tab_id.as_ref();
        let Some(tab) = self.view.reader_tabs.iter().find(|tab| {
            Some(&tab.id) == active && &tab.paper_id == pid
                && attachment.as_ref().is_none_or(|id| id == &tab.attachment_id)
        }) else { return };
        let id = tab.id.clone();
        if tab.kind == "EPUB" && let Some(query) = query {
            self.open_epub_fulltext_hit(&id, page_index, &query);
        } else {
            self.on_reader_opened(pid);
            self.reader_jump_page(&id, page_index.saturating_add(1));
        }
    }

    /// 关闭阅读标签并保留恢复记录。
    pub(crate) fn close_reader_tab(&mut self, tab_id: &str) {
        self.close_workspace_tab(&litboard_ui::WorkspaceTab::Reader(tab_id.to_owned()), &mut DispatchEffects::default());
    }

    /// 释放关闭标签对应的阅读资源。
    pub(crate) fn release_reader_tab(&mut self, tab_id: &str) {
        self.save_pdf_scroll(tab_id);
        self.reader_cancel_ocr(tab_id, &mut DispatchEffects::default());
        self.pdf_jobs.remove(tab_id);
        self.embedded_scans.remove(tab_id);
        self.open_docs.remove(tab_id);
        self.view.reader_workbench.sidebar_outline.remove(tab_id);
        self.view.reader_workbench.sidebar_thumbs.remove(tab_id);
        self.view.reader_workbench.epub_views.remove(tab_id);
        self.view.workspace_reader_labels.remove(tab_id);
        self.epub_tts.stop_if_owner(tab_id);
        self.view.reader_tabs.retain(|t| t.id != tab_id);
    }

    /// 打开附件，桌面阅读器异步加载 PDF。
    pub(crate) fn open_real_reader_attachment(
        &mut self, paper: &PaperSnapshot, path: &Path, tab_id: &str, title: &str, fx: &mut DispatchEffects,
    ) {
        if self.view.reader_tabs.iter().any(|t| t.id == tab_id) {
            self.activate_reader(tab_id.to_owned());
            self.view.right_panel = litboard_ui::RightPanelTab::AnnotationsNotes;
            return;
        }
        if self.begin_pdf_open(paper, path, tab_id, title, fx) { return; }
        match open_real_reader_tab(paper, path, tab_id, title) {
            Ok((doc, tab)) => {
                self.open_docs.insert(tab_id.to_owned(), doc);
                self.populate_reader_sidebar_and_epub(paper, tab_id);
                self.view.reader_tabs.push(tab);
                self.activate_reader(tab_id.to_owned());
                self.view.right_panel = litboard_ui::RightPanelTab::AnnotationsNotes;
                self.restore_readpos_and_touch_recent(tab_id);
                self.start_embedded_scan(tab_id);
                self.suppress_indexed_ocr_banner(tab_id);
                fx.toast = Some(format!("已打开阅读：{title}"));
            }
            Err(err) => fx.toast = Some(err),
        }
    }

    /// 合成演示模式兜底打开示例 PDF 标签页（不影响真实库严格校验）。
    pub(crate) fn activate_or_open_synthetic_tab(
        &mut self,
        paper: &PaperSnapshot,
        tab_id: &str,
        title: &str,
        fx: &mut DispatchEffects,
    ) {
        if self.view.reader_tabs.iter().any(|t| t.id == tab_id) {
            self.activate_reader(tab_id.to_owned());
            self.view.right_panel = litboard_ui::RightPanelTab::AnnotationsNotes;
            return;
        }
        let (doc, tab) = open_synthetic_reader_tab(paper, tab_id, title);
        self.open_docs.insert(tab_id.to_owned(), doc);
        self.populate_reader_sidebar_and_epub(paper, tab_id);
        self.view.reader_tabs.push(tab);
        self.activate_reader(tab_id.to_owned());
        self.view.right_panel = litboard_ui::RightPanelTab::AnnotationsNotes;
        self.restore_readpos_and_touch_recent(tab_id);
        fx.toast = Some(format!("已打开阅读：{title}"));
    }

    /// 初始化 PDF 侧栏占位图或 EPUB 视图。
    pub(crate) fn populate_reader_sidebar_and_epub(&mut self, paper: &PaperSnapshot, tab_id: &str) {
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        match doc {
            crate::tools_bridge::LoadedReaderDoc::Pdf(pdf, _) => {
                let outline = pdf.outline_items().into_iter().map(|i| litboard_ui::OutlineNodeView {
                    title: i.title, page_index: i.page_index, depth: i.depth,
                }).collect();
                let count = litboard_reader_core::ReaderDocument::page_count(pdf);
                let thumbs = (0..count).map(|page_index| litboard_ui::PageThumbView {
                    page_index, bitmap: None,
                }).collect();
                self.view.reader_workbench.sidebar_outline.insert(tab_id.to_owned(), outline);
                self.view.reader_workbench.sidebar_thumbs.insert(tab_id.to_owned(), thumbs);
            }
            crate::tools_bridge::LoadedReaderDoc::Epub(epub) => {
                let view = crate::epub_ops::build_epub_view_state(epub, paper, tab_id);
                self.view.reader_workbench.epub_views.insert(tab_id.to_owned(), view);
            }
        }
    }

    /// 设置旧版翻页目标，统一由页面刷新处理渲染。
    pub(crate) fn step_reader_page(&mut self, tab_id: &str, delta: isize) {
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) else { return };
        let max_idx = doc.page_count().saturating_sub(1) as isize;
        let next = (tab.page_index as isize + delta).clamp(0, max_idx) as usize;
        tab.page_index = next;
        tab.page_jump_input = (next + 1).to_string();
        tab.pending_scroll_to_page = Some(next);
    }

    /// 在当前阅读器句柄内执行文内搜索。
    pub(crate) fn search_in_reader(&mut self, tab_id: &str, query: &str) {
        self.reader_search_in_page(tab_id, query);
    }

    /// 新建 AI 助手磁盘会话。
    pub(crate) fn create_agent_session(&mut self, fx: &mut DispatchEffects) {
        let title = self
            .view
            .focused_paper()
            .map(|p| format!("研读：{}", p.title))
            .unwrap_or_else(|| "新调研会话".into());
        let model = self.agent_bridge.provider.model.clone();
        if let Ok((entry, _)) = self.agent_store.create(&title, &model) {
            self.refresh_agent_panel(Some(&entry.id));
            fx.toast = Some("已创建新 AI 会话".into());
        }
    }

    /// 切换历史 AI 会话。
    pub(crate) fn select_agent_session(&mut self, session_id: &str) {
        self.refresh_agent_panel(Some(session_id));
    }

    /// 接收多模态文件路径（图片/TXT/MD/PDF）加入待发送附件队列。
    pub(crate) fn attach_agent_paths(&mut self, paths: &[String], fx: &mut DispatchEffects) {
        let mut added = 0usize;
        for raw in paths {
            let path = std::path::PathBuf::from(raw);
            if !path.is_file() {
                continue;
            }
            if !self.pending_agent_files.contains(&path) {
                self.pending_agent_files.push(path);
                added += 1;
            }
        }
        self.refresh_pending_agent_chips();
        if added > 0 {
            fx.toast = Some(format!("已添加 {added} 个多模态附件"));
        }
    }

    /// 移除待发送的多模态附件。
    pub(crate) fn remove_pending_agent_attachment(&mut self, idx: usize) {
        if idx < self.pending_agent_files.len() {
            self.pending_agent_files.remove(idx);
            self.refresh_pending_agent_chips();
        }
    }

    /// 刷新 UI 侧多模态附件胶囊列表。
    fn refresh_pending_agent_chips(&mut self) {
        self.view.agent.pending_attachments = self
            .pending_agent_files
            .iter()
            .map(|p| crate::tools_bridge::describe_agent_attachment(p))
            .collect();
    }

    /// 提交用户提问与多模态附件，交由真实非阻塞流式运行时执行（严禁伪造本地回复）。
    pub(crate) fn send_agent_prompt(&mut self, prompt: &str, fx: &mut DispatchEffects) {
        self.start_agent_turn(prompt, fx);
    }

    /// 循环切换 AI 助手权限档位并双向同步至设置中心与磁盘配置。
    pub(crate) fn cycle_agent_permission(&mut self) {
        self.permission_mode = next_permission_mode(self.permission_mode);
        self.agent_bridge.update_permission(self.permission_mode);
        let code = match self.permission_mode {
            litboard_agent::PermissionMode::Ask => "ask",
            litboard_agent::PermissionMode::Full => "full",
            litboard_agent::PermissionMode::Auto => "auto",
        };
        self.settings.permission_mode = code.to_owned();
        self.view.settings.permission_mode = code.to_owned();
        let _ = crate::app_settings::save_settings_atomic(&self.settings_rt.config_dir, &self.settings);
        self.view.agent.permission_mode = permission_mode_label(self.permission_mode).to_owned();
    }

    /// 发起非阻塞 GitHub Releases 在线更新检查。
    pub(crate) fn run_update_check(&mut self, fx: &mut DispatchEffects) {
        self.record_command("update:check", "{}");
        self.start_live_update_check(fx);
    }
}
