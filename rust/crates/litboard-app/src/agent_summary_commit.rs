//! 提交经用户批准的会话输出或主库受管附件。

use super::SaveMessage;
use crate::actions_library::now_millis;
use crate::pdf_direct_import::{build_attachment_snap, insert_attachment_ordered, sha256_hex};
use crate::state::AppState;
use litboard_agent::file_tools::summary::{FrozenTextTarget, SaveDestination, record_summary_attachment};
use litboard_model::{PaperSnapshot, attachment_kind_for_file};
use litboard_net::CancelToken;
use serde_json::{Value, json};
use std::path::PathBuf;

pub(super) enum ApprovedTarget {
    File(FrozenTextTarget),
    Paper { target: FrozenTextTarget, config: PathBuf, id: String, added_at: i64, title: String },
}

impl ApprovedTarget {
    /// 显示将要写入的文件或对应文献。
    pub(super) fn description(&self, lang: litboard_ui::UiLanguage) -> String {
        match self {
            Self::File(file) => file.display_path(),
            Self::Paper { target, title, id, .. } => match lang {
                litboard_ui::UiLanguage::ZhCn => format!("《{title}》的附件「{}」（{id}）", target.name()),
                litboard_ui::UiLanguage::EnUs => format!("Attach “{}” to “{title}” ({id})", target.name()),
            },
        }
    }
}

impl AppState {
    /// 在显示审批前解析真实会话、目录或文献。
    pub(super) fn prepare_summary_target(&self, message: &SaveMessage) -> Result<Option<ApprovedTarget>, String> {
        let store = &self.agent_store;
        let name = &message.request.name;
        let target = match &message.request.destination {
            SaveDestination::Choose => return Ok(None),
            SaveDestination::Session => FrozenTextTarget::session(store, &message.session, name),
            SaveDestination::Path(raw) => {
                let roots = crate::agent_runtime::agent_worker_tools::file_roots(self, store);
                FrozenTextTarget::explicit(&roots, raw, name, store)
            }
            SaveDestination::Paper(id) => return self.prepare_paper_summary(id, name).map(Some),
        };
        target.map(|file| Some(ApprovedTarget::File(file))).map_err(|e| e.to_string())
    }

    /// 固定实际主库文献及不重名的附件名。
    fn prepare_paper_summary(&self, id: &str, name: &str) -> Result<ApprovedTarget, String> {
        self.ensure_agent_write_ready()?;
        let config = self.config_dir.clone().ok_or("没有可写入的主库附件目录")?;
        let paper = self.agent_paper(id)?;
        let taken = paper.attachments.iter().map(|a| a.file_name.clone()).collect::<Vec<_>>();
        let target = FrozenTextTarget::managed(&config, id, name, &taken).map_err(|e| e.to_string())?;
        Ok(ApprovedTarget::Paper { target, config, id: id.into(), added_at: paper.added_at, title: paper.title })
    }

    /// 复核当前轮和目标后执行已批准快照。
    pub(super) fn commit_summary_save(&mut self, message: &SaveMessage, target: ApprovedTarget) -> Result<Value, String> {
        let cancel = self.summary_run_cancel(&message.session, &message.turn)?;
        match target {
            ApprovedTarget::File(target) => {
                let mut value = target.save_output(&self.agent_store, &message.session, &message.turn, &message.request.text, &cancel)
                    .map_err(|error| error.to_string())?;
                value["summary"] = format!("已保存「{}」", value["fileName"].as_str().unwrap_or("总结")).into();
                Ok(value)
            }
            ApprovedTarget::Paper { target, config, id, added_at, .. } => {
                self.ensure_agent_write_ready()?;
                let paper = self.agent_paper(&id)?;
                if self.config_dir.as_ref() != Some(&config) || paper.added_at != added_at
                    || paper.attachments.iter().any(|a| a.file_name.to_lowercase() == target.name().to_lowercase()) {
                    return Err("批准时的论文或附件名已失效".into());
                }
                self.commit_paper_summary(message, target, paper, &cancel)
            }
        }
    }

    /// 持久化附件后附上会话内可点开的回执。
    fn commit_paper_summary(&mut self, message: &SaveMessage, target: FrozenTextTarget, mut paper: PaperSnapshot, cancel: &CancelToken) -> Result<Value, String> {
        let body = &message.request.text;
        let path = target.save_managed(body, cancel).map_err(|e| e.to_string())?;
        let name = target.name();
        let id = format!("summary_{}", litboard_agent::session_types::generate_session_id());
        let now = now_millis();
        let attachment = build_attachment_snap(id.clone(), attachment_kind_for_file(name).into(), name.into(), path, &sha256_hex(body.as_bytes()), now);
        let paper_id = paper.id.to_string();
        insert_attachment_ordered(&mut paper, attachment);
        paper.updated_at = now;
        self.persist_paper(paper)?;
        let mut value = json!({"ok":true,"saved":true,"paperId":paper_id,"attachmentId":id,
            "fileName":name,"summary":format!("已将「{name}」保存为论文附件")});
        match record_summary_attachment(&self.agent_store, &message.session, &message.turn, &paper_id, &id) {
            Ok(link) => value["openLink"] = link.into(),
            Err(error) => {
                value["openLink"] = format!("litboard://open/item-file/{paper_id}/{id}").into();
                value["linkError"] = error.to_string().into();
            }
        }
        Ok(value)
    }
}
