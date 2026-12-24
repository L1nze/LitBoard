//! 领域工具的真实主库提交结果。
use crate::actions_library::now_millis;
use crate::state::{AppState, DispatchEffects};
use litboard_model::{PaperSnapshot, normalize_paper};
use litboard_protocol::CommandEnvelope;
use litboard_net::CancelToken;
use serde_json::{Value, json};

impl AppState {
    /// 执行领域命令，只有持久化成功才生成成功回执。
    pub(crate) fn apply_agent_domain_command(&mut self, envelope: CommandEnvelope, session_id: &str, cancel: &CancelToken) -> Result<Value, String> {
        self.apply_agent_domain_command_with_target(envelope, session_id, cancel, None)
    }

    /// 独立于模型参数传入已批准的文件夹，Some(None) 表示明确收入全部文献。
    pub(crate) fn apply_agent_domain_command_with_target(&mut self, envelope: CommandEnvelope, session_id: &str, cancel: &CancelToken, target: Option<Option<String>>) -> Result<Value, String> {
        self.ensure_agent_write_ready()?;
        let payload: Value = serde_json::from_str(envelope.payload.as_str()).map_err(|e| e.to_string())?;
        let args = payload.get("args").ok_or("缺少工具参数")?;
        let channel = envelope.channel.clone();
        if channel == "library:save-web-snapshot" {
            return self.save_web_snapshot(&payload, session_id, cancel);
        }
        self.command_log.push(envelope);
        match channel.as_str() {
            "library:update-paper-tags" => self.exec_update_paper_tags(args),
            "library:append-paper-note" => self.exec_append_paper_note(args),
            "library:set-paper-status" => self.exec_set_paper_status(args),
            "library:collect-papers" => {
                let folder = self.resolve_agent_collection_folder(args, target, false)?;
                self.exec_collect_papers(args, folder.as_deref(), cancel)
            }
            "library:add-pdfs-to-folder" => {
                let folder = self.resolve_agent_collection_folder(args, target, args.get("files").is_none())?;
                self.exec_add_pdfs_to_folder(args, session_id, folder.as_deref(), cancel)
            }
            _ => Err(format!("未知领域命令：{channel}")),
        }
    }

    /// 解析默认目标或复核已冻结目标，禁止根据当前目录补写空快照。
    pub(crate) fn resolve_agent_collection_folder(&self, args: &Value, target: Option<Option<String>>, requires_explicit: bool) -> Result<Option<String>, String> {
        let folder = match target {
            Some(folder) => folder,
            None if requires_explicit => Some(required_text(args, "folderId")?.to_owned()),
            None => self.agent_target_folder(args)?,
        };
        if requires_explicit && folder.is_none() { return Err("缺少或无效参数：folderId".into()); }
        if let Some(id) = &folder { self.validate_agent_folder(id)?; }
        Ok(folder)
    }

    /// 避免将先前保存失败的草稿误作已提交记录。
    pub(crate) fn ensure_agent_write_ready(&self) -> Result<(), String> {
        if self.has_unsaved_library_changes() { return Err("主库存在未保存更改，请先处理保存失败或冲突".into()); }
        Ok(())
    }

    /// 仅对仍存在的正式库文献执行写入。
    pub(crate) fn agent_paper(&self, id: &str) -> Result<PaperSnapshot, String> {
        self.workspace_ref().papers.iter().find(|p| p.id.as_str() == id && p.deleted_at.is_none())
            .cloned().ok_or_else(|| format!("文献不存在：{id}"))
    }

    /// 按增删或替换参数更新文献标签，保存后返回回执。
    fn exec_update_paper_tags(&mut self, args: &Value) -> Result<Value, String> {
        let mut paper = self.agent_paper(extract_paper_id(args)?)?;
        if let Some(tags) = args.get("setTags").and_then(Value::as_array) {
            paper.tags = tags.iter().filter_map(Value::as_str).map(str::to_owned).collect();
        }
        if let Some(tags) = args.get("addTags").and_then(Value::as_array) {
            for tag in tags.iter().filter_map(Value::as_str) {
                if !paper.tags.iter().any(|t| t == tag) { paper.tags.push(tag.to_owned()); }
            }
        }
        if let Some(tags) = args.get("removeTags").and_then(Value::as_array) {
            paper.tags.retain(|tag| !tags.iter().any(|t| t.as_str() == Some(tag)));
        }
        paper.updated_at = now_millis();
        normalize_paper(&mut paper);
        let result = json!({"ok":true,"paperId":paper.id.as_str(),"tags":paper.tags,"summary":format!("AI 已更新标签：{}",paper.title)});
        self.persist_paper(paper)?;
        Ok(result)
    }

    /// 为文献创建关联笔记并核验实际保存结果。
    fn exec_append_paper_note(&mut self, args: &Value) -> Result<Value, String> {
        let paper = self.agent_paper(extract_paper_id(args)?)?;
        let content = required_text(args, "content")?;
        let title = args.get("title").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).unwrap_or("AI 研读笔记");
        let previous_ids: std::collections::HashSet<_> = self.workspace_ref().notes.iter().map(|n| n.id.clone()).collect();
        let mut fx = DispatchEffects::default();
        self.handle_create_note(paper.id.clone(), title.to_owned(), content.to_owned(), &mut fx);
        if self.has_unsaved_library_changes() || fx.toast.as_deref() != Some("已保存关联笔记") {
            return Err(fx.toast.unwrap_or_else(|| "笔记保存失败".into()));
        }
        let note = self.workspace_ref().notes.iter().find(|n| !previous_ids.contains(&n.id) && n.paper_id == paper.id.as_str() && n.deleted_at.is_none())
            .ok_or("未找到提交的笔记")?;
        Ok(json!({"ok":true,"paperId":paper.id.as_str(),"noteId":note.id,"summary":format!("AI 已追加笔记：{title}")}))
    }

    /// 校验并保存文献阅读状态，返回更新回执。
    fn exec_set_paper_status(&mut self, args: &Value) -> Result<Value, String> {
        let mut paper = self.agent_paper(extract_paper_id(args)?)?;
        let status = required_text(args, "status")?;
        if !matches!(status, "unread" | "read" | "reading") { return Err(format!("无效阅读状态：{status}")); }
        paper.status = status.to_owned();
        paper.updated_at = now_millis();
        normalize_paper(&mut paper);
        let receipt = json!({"ok":true,"paperId":paper.id.as_str(),"status":paper.status,"summary":format!("AI 已更新阅读状态为 {}",paper.status)});
        self.persist_paper(paper)?;
        Ok(receipt)
    }

    /// 按宿主已解析的文件夹收藏，保留逐项真实回执。
    fn exec_collect_papers(&mut self, args: &Value, folder: Option<&str>, cancel: &CancelToken) -> Result<Value, String> {
        let ids = required_ids(args, "workIds")?;
        if ids.len() > 50 { return Err("每次最多收藏 50 篇".into()); }
        Ok(self.collect_work_receipts(&ids, folder, cancel))
    }

    /// 验证助手指定的目标文件夹仍然存在且未删除。
    pub(crate) fn validate_agent_folder(&self, folder: &str) -> Result<(), String> {
        if self.workspace_ref().folders.iter().any(|f| f.id == folder && f.deleted_at.is_none()) { return Ok(()); }
        Err(format!("文件夹不存在：{folder}"))
    }

    /// 会话 PDF 收纳或已有文献归档均使用宿主解析后的目标。
    fn exec_add_pdfs_to_folder(&mut self, args: &Value, session_id: &str, folder: Option<&str>, cancel: &CancelToken) -> Result<Value, String> {
        if args.get("files").is_some() {
            if args.get("paperIds").is_some() { return Err("files 与 paperIds 只能选择一种".into()); }
            return self.import_agent_session_pdfs(session_id, args, folder, cancel);
        }
        let folder = folder.ok_or("缺少或无效参数：folderId")?;
        let ids = required_ids(args, "paperIds")?;
        let mut items = Vec::new();
        for id in ids {
            let result = self.assign_agent_folder(&id, folder, cancel);
            items.push(result.unwrap_or_else(|error| json!({"ok":false,"paperId":id,"error":error})));
        }
        let count = items.iter().filter(|r| r["ok"] == true).count();
        let failed = items.len() - count;
        Ok(json!({"ok":failed==0,"count":count,"folderId":folder,"items":items,"summary":format!("AI 已将 {count} 篇文献归入文件夹，失败 {failed} 篇")}))
    }

    /// 将文献归入指定文件夹，避免重复归属。
    fn assign_agent_folder(&mut self, id: &str, folder: &str, cancel: &CancelToken) -> Result<Value, String> {
        cancel.check().map_err(|e| e.to_string())?;
        self.ensure_agent_write_ready()?;
        let mut paper = self.agent_paper(id)?;
        if !paper.folder_ids.iter().any(|f| f == folder) {
            paper.folder_ids.push(folder.to_owned());
            paper.updated_at = now_millis();
            self.persist_paper(paper)?;
        }
        Ok(json!({"ok":true,"paperId":id}))
    }
}

/// 兼容多种参数名称提取非空文献标识。
fn extract_paper_id(args: &Value) -> Result<&str, String> {
    ["paperId", "paper_id", "id"].iter().find_map(|k| args.get(*k).and_then(Value::as_str)).map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| "缺少 paperId".into())
}

/// 读取必填字符串参数并拒绝空白值。
fn required_text<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| format!("缺少或无效参数：{key}"))
}

/// 校验必填标识数组并按原顺序去重。
fn required_ids(args: &Value, key: &str) -> Result<Vec<String>, String> {
    let arr = args.get(key).and_then(Value::as_array).filter(|arr| !arr.is_empty()).ok_or_else(|| format!("缺少或无效参数：{key}"))?;
    let mut ids = Vec::new();
    for id in arr {
        let id = id.as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(|| format!("无效 {key} 元素"))?;
        if !ids.iter().any(|s| s == id) { ids.push(id.to_owned()); }
    }
    Ok(ids)
}
