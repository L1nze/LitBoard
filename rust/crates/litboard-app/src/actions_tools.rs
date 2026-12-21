//! 阅读标签页、多格式引文导出、AI 会话入口与离线更新动作分发实现。

use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::{
    export_library_text, format_citation, next_permission_mode, open_reader_for_paper,
    open_real_reader_tab, open_synthetic_reader_tab, permission_mode_label,
};
use litboard_model::PaperSnapshot;
use litboard_platform::ClipboardAction;
use litboard_types::PaperId;
use litboard_ui::{CitationStyle, ExportFormat};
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
        if let Some(paper) = self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned() {
            let formatted = format_citation(&paper, style);
            self.copy_text_effect("citation:copy", formatted, fx);
        }
    }

    /// 刷新导出预览文本。
    pub(crate) fn refresh_export_preview(&mut self, fmt: ExportFormat) {
        self.view.export_format = fmt;
        let full = export_library_text(self.workspace_ref(), fmt);
        self.view.export_preview = full.chars().take(1200).collect();
    }

    /// 执行多格式导出并复制到剪贴板。
    pub(crate) fn execute_export(&mut self, fmt: ExportFormat, fx: &mut DispatchEffects) {
        let text = export_library_text(self.workspace_ref(), fmt);
        self.copy_text_effect("library:export", text, fx);
    }

    /// 打开指定文献的 PDF/EPUB 阅读标签页（真实库严禁合成假 PDF）。
    pub(crate) fn open_paper_reader(&mut self, pid: &PaperId, fx: &mut DispatchEffects) {
        if self.library.is_some() {
            let Some(paper) = self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned() else { return };
            let primary = paper.attachments.iter().find(|a| a.kind == "pdf")
                .or_else(|| paper.attachments.iter().find(|a| a.kind == "epub"))
                .or_else(|| paper.attachments.first());
            if let Some(att) = primary {
                let att_id = att.id.as_str().to_owned();
                self.handle_open_attachment(pid, &att_id, fx);
            } else {
                fx.toast = Some("该文献暂无本地附件，请先添加或获取 PDF".into());
            }
            return;
        }
        if let Some(existing) = self.view.reader_tabs.iter().find(|t| &t.paper_id == pid) {
            self.view.active_tab_id = Some(existing.id.clone());
            self.view.right_panel = litboard_ui::RightPanelTab::AnnotationsNotes;
            return;
        }
        let Some(paper) = self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned() else { return };
        let seq = self.next_seq() as usize;
        let (doc, tab) = open_reader_for_paper(&paper, seq);
        let tab_id = tab.id.clone();
        self.open_docs.insert(tab_id.clone(), doc);
        self.populate_reader_sidebar_and_epub(&paper, &tab_id);
        self.view.reader_tabs.push(tab);
        self.view.active_tab_id = Some(tab_id);
        self.view.right_panel = litboard_ui::RightPanelTab::AnnotationsNotes;
        fx.toast = Some(format!("已打开阅读：{}", paper.title));
    }

    /// 打开指定文献阅读标签并立即跳转到指定 0 基页码（供全文命中页徽标直达）。
    pub(crate) fn handle_open_paper_at_page(&mut self, pid: &PaperId, page_index: usize, fx: &mut DispatchEffects) {
        self.open_paper_reader(pid, fx);
        self.on_reader_opened(pid);
        let tab_id = self
            .view
            .active_tab_id
            .clone()
            .filter(|id| self.view.reader_tabs.iter().any(|t| &t.id == id && &t.paper_id == pid))
            .or_else(|| self.view.reader_tabs.iter().find(|t| &t.paper_id == pid).map(|t| t.id.clone()));
        if let Some(tid) = tab_id {
            self.dispatch_reader(
                litboard_ui::ReaderAction::JumpToPage { tab_id: tid, page_1based: page_index + 1 },
                fx,
            );
        }
    }

    /// 关闭指定阅读标签页并在需要时切回文献库。
    pub(crate) fn close_reader_tab(&mut self, tab_id: &str) {
        self.open_docs.remove(tab_id);
        self.view.reader_workbench.sidebar_outline.remove(tab_id);
        self.view.reader_workbench.sidebar_thumbs.remove(tab_id);
        if self.view.reader_workbench.epub_views.remove(tab_id).is_some() { self.epub_tts.stop(); }
        self.view.reader_tabs.retain(|t| t.id != tab_id);
        if self.view.active_tab_id.as_deref() == Some(tab_id) {
            self.view.active_tab_id = self.view.reader_tabs.last().map(|t| t.id.clone());
        }
    }

    /// 打开真实磁盘 PDF/EPUB 到独立阅读标签页（按 `(paper_id, attachment_id)` 去重）。
    pub(crate) fn open_real_reader_attachment(
        &mut self,
        paper: &PaperSnapshot,
        path: &Path,
        tab_id: &str,
        title: &str,
        fx: &mut DispatchEffects,
    ) {
        if self.view.reader_tabs.iter().any(|t| t.id == tab_id) {
            self.view.active_tab_id = Some(tab_id.to_owned());
            self.view.right_panel = litboard_ui::RightPanelTab::AnnotationsNotes;
            return;
        }
        match open_real_reader_tab(paper, path, tab_id, title) {
            Ok((doc, tab)) => {
                self.open_docs.insert(tab_id.to_owned(), doc);
                self.populate_reader_sidebar_and_epub(paper, tab_id);
                self.view.reader_tabs.push(tab);
                self.view.active_tab_id = Some(tab_id.to_owned());
                self.view.right_panel = litboard_ui::RightPanelTab::AnnotationsNotes;
                self.restore_readpos_and_touch_recent(tab_id);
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
            self.view.active_tab_id = Some(tab_id.to_owned());
            self.view.right_panel = litboard_ui::RightPanelTab::AnnotationsNotes;
            return;
        }
        let (doc, tab) = open_synthetic_reader_tab(paper, tab_id, title);
        self.open_docs.insert(tab_id.to_owned(), doc);
        self.populate_reader_sidebar_and_epub(paper, tab_id);
        self.view.reader_tabs.push(tab);
        self.view.active_tab_id = Some(tab_id.to_owned());
        self.view.right_panel = litboard_ui::RightPanelTab::AnnotationsNotes;
        fx.toast = Some(format!("已打开阅读：{title}"));
    }

    /// 初始化 PDF 侧栏可点击大纲与缩略图列表，或初始化独立 EPUB 专属阅读状态。
    pub(crate) fn populate_reader_sidebar_and_epub(&mut self, paper: &PaperSnapshot, tab_id: &str) {
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        match doc {
            crate::tools_bridge::LoadedReaderDoc::Pdf(pdf, _) => {
                let outline = pdf.outline_items().into_iter().map(|i| litboard_ui::OutlineNodeView {
                    title: i.title, page_index: i.page_index, depth: i.depth,
                }).collect();
                let count = litboard_reader_core::ReaderDocument::page_count(pdf);
                let thumbs = (0..count).map(|p| {
                    let bmp = (p < 12).then(|| pdf.render_thumbnail(p, 96).ok().and_then(|b| cpui::Bitmap::from_rgba(b.width, b.height, b.rgba))).flatten();
                    litboard_ui::PageThumbView { page_index: p, bitmap: bmp }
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

    /// 阅读标签页翻页并刷新页面文本与位图。
    pub(crate) fn step_reader_page(&mut self, tab_id: &str, delta: isize) {
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) else { return };
        let max_idx = doc.page_count().saturating_sub(1) as isize;
        let next = (tab.page_index as isize + delta).clamp(0, max_idx) as usize;
        tab.page_index = next;
        tab.page_jump_input = (next + 1).to_string();
        tab.page_text = doc.page_text(next);
        tab.page_bitmap = crate::reader_services::render_doc_styled_bitmap_dpr(doc, next, tab.zoom_pct, tab.render_dpr_x100, tab.rotation_deg, tab.paper_theme);
    }

    /// 在当前阅读器句柄内执行文内搜索。
    pub(crate) fn search_in_reader(&mut self, tab_id: &str, query: &str) {
        let Some(doc) = self.open_docs.get(tab_id) else { return };
        if let Some(tab) = self.view.reader_tabs.iter_mut().find(|t| t.id == tab_id) {
            tab.search_hits = doc.search_hits(query);
        }
    }

    /// 新建 AI 助手磁盘会话。
    pub(crate) fn create_agent_session(&mut self, fx: &mut DispatchEffects) {
        let title = self
            .view
            .selected_paper()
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
    pub(crate) fn cycle_agent_permission(&mut self, fx: &mut DispatchEffects) {
        self.permission_mode = next_permission_mode(self.permission_mode);
        let code = match self.permission_mode {
            litboard_agent::PermissionMode::Ask => "ask",
            litboard_agent::PermissionMode::Full => "full",
            litboard_agent::PermissionMode::Auto => "auto",
        };
        self.settings.permission_mode = code.to_owned();
        self.view.settings.permission_mode = code.to_owned();
        let _ = crate::app_settings::save_settings_atomic(&self.settings_rt.config_dir, &self.settings);
        self.view.agent.permission_mode = permission_mode_label(self.permission_mode).to_owned();
        fx.toast = Some(self.view.agent.permission_mode.clone());
    }

    /// 发起非阻塞 GitHub Releases 在线更新检查。
    pub(crate) fn run_update_check(&mut self, fx: &mut DispatchEffects) {
        self.record_command("update:check", "{}");
        self.start_live_update_check(fx);
    }
}
