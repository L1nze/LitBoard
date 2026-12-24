//! 主线程消费后台事件，提交实际领域回执。
use super::{AgentRunEvent, AppState, PreparedDownloads, check_write_allowed, project_citation_graph, project_graph_summary, project_plan_to_view};
#[path = "agent_approval_text.rs"]
mod approval_text;
use litboard_ui::research_view::t;
use litboard_ui::{AgentApprovalView, AgentToolCallView};
use serde_json::Value;

/// 主线程生成的审批快照。空文件夹与尚未解析目标独立表示。
pub(super) struct CollectionApproval {
    id: String,
    channel: &'static str,
    folder: Result<Option<String>, String>,
}

/// 收录工具对应的领域通道。
fn collection_channel(tool: &str) -> Option<&'static str> {
    match tool {
        "collect_papers" => Some("library:collect-papers"),
        "add_pdfs_to_folder" => Some("library:add-pdfs-to-folder"),
        _ => None,
    }
}

/// 根据实际参数分支说明数量与写入性质。
fn collection_description(lang: litboard_ui::UiLanguage, tool: &str, args: &Value) -> String {
    let count = |key: &str| args.get(key).and_then(Value::as_array).map_or(0, Vec::len);
    if tool == "collect_papers" {
        let n = count("workIds");
        if lang == litboard_ui::UiLanguage::EnUs { return format!("Save {n} papers to the library and merge duplicates. "); }
        format!("收藏 {n} 篇文献到文献库（重复项自动合并）。")
    } else if args.get("files").is_some() {
        let n = count("files");
        if lang == litboard_ui::UiLanguage::EnUs {
            return format!("Copy {n} session PDFs to app storage, save them to the library and merge duplicates. ");
        }
        format!("将 {n} 个会话附件 PDF 复制到应用数据目录并收入文献库（重复项自动合并）。")
    } else {
        let n = count("paperIds");
        if lang == litboard_ui::UiLanguage::EnUs { return format!("Add {n} existing papers to the folder. "); }
        format!("将 {n} 篇已有文献归入文件夹。")
    }
}

impl AppState {
    /// 先取得终态再排空队列，避免丢失末尾事件。
    pub fn poll_agent_events(&mut self) -> Option<String> {
        let outcome = self.agent_bridge.active_run.as_ref().and_then(|r| r.outcome_rx.try_recv().ok());
        let mut drained = Vec::new();
        if let Some(run) = &self.agent_bridge.active_run {
            while let Ok(ev) = run.events_rx.try_recv() { drained.push(ev); }
        }
        let mut toast = None;
        for (ev, ack, prepared) in drained {
            if let Some(t) = self.apply_single_run_event(ev, prepared) { toast = Some(t); }
            if let Some(tx) = ack { let _ = tx.send(()); }
        }
        self.poll_summary_save();
        if let Some(out) = outcome { self.finalize_active_run(out, &mut toast); }
        toast
    }

    /// 投影流式事件并同步领域命令。
    fn apply_single_run_event(&mut self, ev: AgentRunEvent, prepared: Option<PreparedDownloads>) -> Option<String> {
        match ev {
            AgentRunEvent::TextDelta(text) => {
                self.view.agent.streaming_text.push_str(&text);
                self.view.agent.status_text = t(self.view.language, "流式生成中…", "Generating…").into();
            }
            AgentRunEvent::ReasoningDelta(r) => {
                self.view.agent.streaming_reasoning.push_str(&r);
                self.view.agent.status_text = t(self.view.language, "推理思考中…", "Thinking…").into();
            }
            AgentRunEvent::ToolCallStarted { id, name, args } => self.show_tool_call(id, name, args),
            AgentRunEvent::ToolCallFinished { id, summary, .. } => self.mark_tool_finished(&id, summary),
            AgentRunEvent::ApprovalRequired { id, tool, summary, diff, args } => self.show_agent_approval(id, tool, summary, diff, &args),
            AgentRunEvent::DomainCommandEmitted { id, command, approved, receipt, .. } => {
                return self.complete_agent_command(&id, command, prepared, approved, receipt);
            }
            AgentRunEvent::UsageUpdate { prompt_tokens, completion_tokens, total_tokens } => {
                let panel = &mut self.view.agent;
                (panel.prompt_tokens, panel.completion_tokens, panel.total_tokens) = (prompt_tokens, completion_tokens, total_tokens);
            }
            AgentRunEvent::PlanUpdated(plan) => self.view.agent.plan = Some(project_plan_to_view(&plan)),
            AgentRunEvent::CitationGraphBuilt(graph) => self.show_agent_graph(&graph),
            AgentRunEvent::Finished | AgentRunEvent::Cancelled => {}
            AgentRunEvent::Failed(err) => self.view.agent.status_text = format!("{}{err}", t(self.view.language, "失败：", "Failed: ")),
        }
        None
    }

    /// 展示工具名称和原始参数。
    fn show_tool_call(&mut self, id: String, name: String, args: String) {
        self.view.agent.status_text = format!("{}{name}", t(self.view.language, "调用工具：", "Running: "));
        self.view.agent.streaming_tools.push(AgentToolCallView {
            id, name, args, summary: String::new(), finished: false, interrupted: false, saved_files: Vec::new(),
        });
    }

    /// 展示实际目标并冻结身份，切换目录不会改变已展示的审批。
    fn show_agent_approval(&mut self, id: String, tool: String, summary: String, diff: Vec<String>, args: &Value) {
        let collection = self.describe_collection_approval(&id, &tool, args);
        let (snapshot, summary) = match collection {
            Some((snapshot, description)) => (Some(snapshot), description),
            None if self.view.language == litboard_ui::UiLanguage::EnUs => (None, approval_text::describe(&tool, summary)),
            None => (None, summary),
        };
        if let Some(run) = &mut self.agent_bridge.active_run { run.collection_approval = snapshot; }
        self.view.agent.status_text = format!("{}{tool}", t(self.view.language, "等待审批：", "Awaiting approval: "));
        self.view.agent.pending_approval = Some(AgentApprovalView { id, tool, summary, diff });
    }

    /// 只从宿主工作区和正在执行的会话取得名称与目标。
    fn describe_collection_approval(&self, id: &str, tool: &str, args: &Value) -> Option<(CollectionApproval, String)> {
        let channel = collection_channel(tool)?;
        let run = self.agent_bridge.active_run.as_ref()?;
        let requires_folder = tool == "add_pdfs_to_folder" && args.get("files").is_none();
        let folder = self.resolve_agent_collection_folder(args, None, requires_folder);
        let lang = self.view.language;
        let destination = match &folder {
            Ok(Some(folder_id)) => self.workspace_ref().folders.iter().find(|f| &f.id == folder_id && f.deleted_at.is_none())
                .map(|f| format!("{}「{}」。", t(lang, "目标文件夹", "Destination: "), f.name))
                .unwrap_or_else(|| t(lang, "目标文件夹不存在。", "Destination folder not found. ").into()),
            Ok(None) => t(lang, "目标为全部文献（不新增文件夹归属）。", "Destination: All papers (no new folder assignment). ").into(),
            Err(err) => format!("{}{err}。", t(lang, "目标无效：", "Invalid destination: ")),
        };
        let title = self.agent_store.read(&run.session_id).ok().map(|doc| doc.title)
            .filter(|title| !title.trim().is_empty()).unwrap_or_else(|| run.session_id.clone());
        let source = t(lang, "来自会话", " From chat ");
        let description = format!("{}{destination}{source}「{title}」。", collection_description(lang, tool, args));
        Some((CollectionApproval { id: id.to_owned(), channel, folder }, description))
    }

    /// 投影最新引文图。
    fn show_agent_graph(&mut self, graph: &litboard_research::CitationGraph) {
        self.view.agent.latest_graph_summary = Some(project_graph_summary(graph));
        if let Some(db) = &self.research_db {
            let title = t(self.view.language, "AI 调研引文网络", "AI research citation graph");
            self.view.graph_view = project_citation_graph(graph, db, title);
        }
    }

    /// 回执填充后，后台才能继续模型请求。
    fn complete_agent_command(&mut self, id: &str, command: litboard_protocol::CommandEnvelope, prepared: Option<PreparedDownloads>, approved: bool, receipt: litboard_agent::runtime::DomainReceipt) -> Option<String> {
        let result = self.commit_agent_command(id, command, prepared, approved);
        let toast = match &result {
            Ok(value) => value.get("summary").and_then(serde_json::Value::as_str).map(str::to_owned),
            Err(err) => Some(err.clone()),
        };
        receipt.complete(result);
        toast
    }

    /// 进入主库前检查本轮取消与最新权限，拒绝尚未获批的排队写入。
    fn commit_agent_command(&mut self, id: &str, command: litboard_protocol::CommandEnvelope, prepared: Option<PreparedDownloads>, approved: bool) -> Result<Value, String> {
        let run = self.agent_bridge.active_run.as_mut().ok_or("本轮已结束")?;
        let cancel = run.cancel.clone();
        let session_id = run.session_id.clone();
        check_write_allowed(&cancel, self.permission_mode, approved)?;
        if approved && matches!(command.channel.as_str(), "library:collect-papers" | "library:add-pdfs-to-folder") {
            let target = run.collection_approval.take().filter(|a| a.id == id && a.channel == command.channel)
                .ok_or("收录审批目标已失效")?.folder?;
            return self.apply_agent_domain_command_with_target(command, &session_id, &cancel, Some(target));
        }
        if let Some(pdfs) = prepared {
            self.command_log.push(command);
            self.commit_agent_downloads(&session_id, pdfs, &cancel, approved)
        } else { self.apply_agent_domain_command(command, &session_id, &cancel) }
    }

    /// 标记指定工具卡片完成并清除其对应的待审批条。
    fn mark_tool_finished(&mut self, id: &str, summary: String) {
        if let Some(run) = &mut self.agent_bridge.active_run
            && run.collection_approval.as_ref().is_some_and(|approval| approval.id == id)
        {
            run.collection_approval = None;
        }
        if let Some(t) = self.view.agent.streaming_tools.iter_mut().find(|t| t.id == id) { (t.summary, t.finished) = (summary, true); }
        if self.view.agent.pending_approval.as_ref().is_some_and(|a| a.id == id) { self.view.agent.pending_approval = None; }
    }

}
