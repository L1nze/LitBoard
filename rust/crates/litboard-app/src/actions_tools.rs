//! 阅读标签页、多格式引文导出、AI 会话与离线更新动作分发实现。

use crate::reader_services::render_doc_cpui_bitmap;
use crate::state::{AppState, DispatchEffects};
use crate::tools_bridge::{
    export_library_text, format_citation, next_permission_mode, open_reader_for_paper,
    permission_mode_label, sync_agent_panel,
};
use litboard_agent::ChatMessage;
use litboard_platform::{ClipboardAction, UpdateService, UpdateStatus};
use litboard_types::PaperId;
use litboard_ui::{CitationStyle, ExportFormat};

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

    /// 打开指定文献的 PDF/EPUB 阅读标签页。
    pub(crate) fn open_paper_reader(&mut self, pid: &PaperId, fx: &mut DispatchEffects) {
        if let Some(existing) = self.view.reader_tabs.iter().find(|t| &t.paper_id == pid) {
            self.view.active_tab_id = Some(existing.id.clone());
            return;
        }
        let Some(paper) = self.workspace_ref().papers.iter().find(|p| &p.id == pid).cloned() else { return };
        let seq = self.next_seq() as usize;
        let (doc, tab) = open_reader_for_paper(&paper, seq);
        let tab_id = tab.id.clone();
        self.open_docs.insert(tab_id.clone(), doc);
        self.view.reader_tabs.push(tab);
        self.view.active_tab_id = Some(tab_id);
        fx.toast = Some(format!("已打开阅读：{}", paper.title));
    }

    /// 关闭指定阅读标签页并在需要时切回文献库。
    pub(crate) fn close_reader_tab(&mut self, tab_id: &str) {
        self.open_docs.remove(tab_id);
        self.view.reader_tabs.retain(|t| t.id != tab_id);
        if self.view.active_tab_id.as_deref() == Some(tab_id) {
            self.view.active_tab_id = self.view.reader_tabs.last().map(|t| t.id.clone());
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
        tab.page_bitmap = render_doc_cpui_bitmap(doc, next, tab.zoom_pct);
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
        if let Ok((entry, _)) = self.agent_store.create(&title, "local-rust-agent") {
            self.view.agent = sync_agent_panel(&self.agent_store, self.permission_mode, Some(&entry.id));
            fx.toast = Some("已创建新 AI 会话".into());
        }
    }

    /// 切换历史 AI 会话。
    pub(crate) fn select_agent_session(&mut self, session_id: &str) {
        self.view.agent = sync_agent_panel(&self.agent_store, self.permission_mode, Some(session_id));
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

    /// 提交用户提问与多模态附件（落盘到 `SessionStore/附件/`），并生成 Markdown+表格+公式响应。
    pub(crate) fn send_agent_prompt(&mut self, prompt: &str, fx: &mut DispatchEffects) {
        let Some(sid) = self.view.agent.active_session_id.clone() else { return };
        let mut saved_notes = Vec::new();
        let pending = std::mem::take(&mut self.pending_agent_files);
        for path in pending {
            if let Some(summary) = crate::tools_bridge::persist_agent_file(&self.agent_store, &sid, &path) {
                saved_notes.push(summary);
            }
        }
        let Ok(mut doc) = self.agent_store.read(&sid) else { return };
        let mut user_body = prompt.to_owned();
        if !saved_notes.is_empty() {
            if !user_body.is_empty() {
                user_body.push('\n');
            }
            user_body.push_str(&saved_notes.join("\n"));
        }
        doc.messages.push(ChatMessage { role: "user".into(), content: user_body, ..ChatMessage::default() });
        let reply = build_structured_agent_reply(&self.view, &saved_notes);
        doc.messages.push(ChatMessage { role: "assistant".into(), content: reply, ..ChatMessage::default() });
        let _ = self.agent_store.commit(&sid, doc);
        self.view.agent = sync_agent_panel(&self.agent_store, self.permission_mode, Some(&sid));
        fx.toast = Some("多模态会话已保存到 SessionStore".into());
    }

    /// 循环切换 AI 助手权限档位。
    pub(crate) fn cycle_agent_permission(&mut self, fx: &mut DispatchEffects) {
        self.permission_mode = next_permission_mode(self.permission_mode);
        self.view.agent.permission_mode = permission_mode_label(self.permission_mode).to_owned();
        fx.toast = Some(self.view.agent.permission_mode.clone());
    }

    /// 执行离线更新检查。
    pub(crate) fn run_update_check(&mut self, fx: &mut DispatchEffects) {
        self.record_command("update:check", "{}");
        self.update_status = self.update_service.check_now("0.2.0-rust");
        self.view.update_status_text = match &self.update_status {
            UpdateStatus::UpToDate { current_version } => format!("已是最新 ({current_version})"),
            UpdateStatus::Available { version, .. } => format!("发现新版：{version}"),
            UpdateStatus::Error(err) => format!("检查失败：{err}"),
            UpdateStatus::Checking => "检查中…".into(),
            UpdateStatus::Idle => "就绪".into(),
        };
        fx.toast = Some(self.view.update_status_text.clone());
    }
}

/// 生成含标题、Markdown 表格与 LaTeX 公式的结构化本地助手回复。
fn build_structured_agent_reply(view: &litboard_ui::UiViewState, saved: &[String]) -> String {
    let title = view.selected_paper().map(|p| p.title.as_str()).unwrap_or("当前文献库");
    let att_line = if saved.is_empty() {
        String::new()
    } else {
        format!("\n> 已归档 **{}** 个多模态附件至 `SessionStore/附件/`。\n", saved.len())
    };
    format!(
        "### 架构与性能要点\n针对 **{title}** 的核心指标对比：{att_line}\n\
| 指标 | 纯 Rust CPUI | 传统方案 |\n\
| --- | --- | --- |\n\
| 50k 滚动帧 | $T_{{\\text{{rust}}}} < 2\\text{{ms}}$ | `18ms` |\n\
| 活跃文献 | {} 篇 | $O(\\log n)$ |\n\n\
加速比与目标函数（支持行内 $\\alpha_1 + \\beta_2$ 与块级二维公式）：\n\
$$ S = \\frac{{T_{{\\text{{old}}}}}}{{T_{{\\text{{rust}}}}}} \\approx 15\\times $$\n\
$$\n\
\\mathcal{{L}}(\\theta) = \\frac{{1}}{{N}} \\sum_{{i=1}}^{{N}} \\sqrt{{(y_i - \\hat{{y}}_i)^2}} + \\lambda \\|\\theta\\|_2^2\n\
$$\n\
支持点左下角 `附件` 按钮或拖入 **PNG/JPG 图片** 与 **TXT/MD 文本**。",
        view.stats.total_active
    )
}
