//! 自动 BibTeX 同步只使用已提交的条目，合并在途请求并显示失败。

use crate::settings_bg::BgJobResult;
use crate::state::{AppState, DispatchEffects};
use litboard_model::PaperSnapshot;
use litboard_ui::ExportFormat;
use rusqlite::{Connection, OpenFlags};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}};

#[derive(Clone, PartialEq, Eq)]
struct Revision {
    library: PathBuf,
    target: PathBuf,
    commit: u64,
}

/// 将同一库的写入串行化，防止启动检查覆盖新提交。
#[derive(Default)]
pub(super) struct AutoBib {
    requested: Option<Revision>,
    epoch: Arc<AtomicU64>,
    publishing: Arc<Mutex<()>>,
    running: bool,
}

impl Drop for AutoBib {
    /// 关闭后丢弃仍在准备的快照。
    fn drop(&mut self) { self.epoch.fetch_add(1, Ordering::Relaxed); }
}

struct Job {
    revision: Revision,
    ids: Vec<String>,
    epoch: Arc<AtomicU64>,
    generation: u64,
    publishing: Arc<Mutex<()>>,
    startup: bool,
}

impl Job {
    /// 只读已提交文献，按工作区顺序校验身份和完整性。
    fn load(&self) -> Result<Vec<PaperSnapshot>, String> {
        let path = self.revision.library.join("litboard.sqlite");
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e| e.to_string())?;
        let mut stmt = db.prepare("SELECT id, data FROM papers").map_err(|e| e.to_string())?;
        let mut rows = stmt.query([]).map_err(|e| e.to_string())?;
        let mut papers = HashMap::new();
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            let id: String = row.get(0).map_err(|e| e.to_string())?;
            let raw: String = row.get(1).map_err(|e| e.to_string())?;
            let mut paper: PaperSnapshot = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            if paper.id.as_str() != id { return Err("文献身份与数据库不符".into()); }
            litboard_model::normalize_paper(&mut paper);
            papers.insert(id, paper);
        }
        if papers.len() != self.ids.len() { return Err("文献库已变化，请重新打开后再同步".into()); }
        self.ids.iter().map(|id| papers.remove(id).ok_or_else(|| "文献库条目已变化".into())).collect()
    }

    /// 在后台序列化并仅发布仍有效的快照。
    fn write(&self) -> Result<String, String> {
        let mut papers = self.load()?;
        litboard_model::assign_citation_keys(&mut papers);
        let text = litboard_citation::export_bibtex(&papers);
        let path = &self.revision.target;
        let _guard = self.publishing.lock().map_err(|_| "自动导出写入锁异常")?;
        if self.startup && text.is_empty() && path.symlink_metadata().is_ok_and(|m| m.len() > 0) {
            return Err("当前库为空，已保留原文件。请核对文献库后手动导出".into());
        }
        let changed = crate::export_file::publish(path, ExportFormat::Bibtex, text.as_bytes(), || {
            self.epoch.load(Ordering::Acquire) == self.generation
        })?;
        let status = if changed { "已同步" } else { "内容一致" };
        Ok(format!("{status} · {}", path.display()))
    }
}

impl AppState {
    /// 启动时检查既有目标，运行时按提交版本跟踪。
    pub(super) fn check_auto_bib(&mut self, startup: bool) -> bool {
        let Some(svc) = &self.library else { return false };
        let target = self.settings.bib_export_path.trim();
        let state = &mut self.housekeeping.bib;
        if target.is_empty() || svc.has_unsaved_changes() {
            if state.requested.take().is_some() { state.epoch.fetch_add(1, Ordering::Release); }
            if target.is_empty() { self.view.settings.bib_export_status.clear(); }
            return false;
        }
        let Ok(commit) = svc.commit_revision() else {
            self.view.settings.bib_export_status = "自动同步失败：文献库不可用".into();
            return false;
        };
        let revision = Revision { library: self.settings_rt.library_dir.clone(), target: target.into(), commit };
        if state.requested.as_ref() == Some(&revision) { return false; }
        let live = self.settings_rt.bg.waker.as_ref().is_some_and(|s| s.lock().is_ok_and(|w| w.is_some()));
        if live && state.running {
            state.epoch.fetch_add(1, Ordering::Release);
            return false;
        }
        self.start_bib_job(revision, startup, live)
    }

    /// 桌面合并连续修改，直接调用者保留即时写入契约。
    fn start_bib_job(&mut self, revision: Revision, startup: bool, live: bool) -> bool {
        let state = &mut self.housekeeping.bib;
        state.requested = Some(revision.clone());
        let generation = state.epoch.fetch_add(1, Ordering::AcqRel) + 1;
        let job = Job {
            revision, generation, startup, epoch: state.epoch.clone(), publishing: state.publishing.clone(),
            ids: self.workspace_ref().papers.iter().map(|p| p.id.to_string()).collect(),
        };
        if startup || live {
            self.housekeeping.bib.running = true;
            self.view.settings.bib_export_status = "正在检查 .bib…".into();
            self.settings_rt.bg.spawn(move |_| BgJobResult::BibSynced(generation, job.write()));
            return true;
        }
        let result = job.write();
        let success = result.is_ok();
        self.show_bib_result(result, &mut DispatchEffects::default());
        success
    }

    /// 旧任务完成时检查是否有新的提交待处理。
    pub(crate) fn finish_auto_bib(&mut self, generation: u64, result: Result<String, String>, fx: &mut DispatchEffects) {
        let state = &mut self.housekeeping.bib;
        state.running = false;
        if state.epoch.load(Ordering::Acquire) == generation { self.show_bib_result(result, fx); }
        self.sync_auto_bib_if_needed();
    }

    /// 错误保留在设置页和通知中，避免每帧重复报错。
    fn show_bib_result(&mut self, result: Result<String, String>, fx: &mut DispatchEffects) {
        match result {
            Ok(status) => self.view.settings.bib_export_status = status,
            Err(e) => {
                let message = format!("自动同步 .bib 失败：{e}");
                self.view.settings.bib_export_status = message.clone();
                self.push_issue("error", message.clone());
                fx.toast = Some(message);
            }
        }
    }

    /// 手动导出复用路径保护并使旧的自动任务失效。
    pub(crate) fn export_bib_now(&mut self, path: &Path) -> Result<String, String> {
        if self.has_unsaved_library_changes() { return Err("请先保存文献库修改".into()); }
        let state = &mut self.housekeeping.bib;
        state.epoch.fetch_add(1, Ordering::Release);
        let publishing = state.publishing.clone();
        let _guard = publishing.lock().map_err(|_| "自动导出写入锁异常")?;
        crate::settings_ops::export_bibtex_to_path_op(self.workspace_ref(), path)
    }
}
