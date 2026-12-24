//! 将成功提交的主库变更分给两个独立后台任务。首帧不查库，普通编辑不扫描全库。
#[path = "auto_catalog_work.rs"]
mod work;
#[path = "auto_catalog_stats.rs"]
mod stats;

use crate::state::AppState;
use litboard_library::PaperChanges;
use litboard_net::CancelToken;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

const IDLE: Duration = Duration::from_millis(200);
const STARTUP: Duration = Duration::from_millis(750);

#[derive(Default)]
pub(super) struct Maintenance {
    catalog: Queue,
    index: Queue,
    ready: Option<Instant>,
    started: bool,
    stats: stats::Stats,
}

#[derive(Default)]
struct Queue {
    pending: Option<Batch>,
    running: Option<Job>,
    retry: Option<Instant>,
    errors: u8,
}

#[derive(Clone)]
enum Batch {
    Initial,
    Ids(BTreeSet<String>),
}

#[derive(Default)]
struct Report {
    checked: usize,
    added: usize,
    failures: usize,
}

struct Job {
    batch:Arc<Batch>,
    cancel: CancelToken,
    result: Receiver<Result<Report, String>>,
}

impl Drop for Job {
    /// 换库、退出和手动清空均废弃旧代次。
    fn drop(&mut self) { self.cancel.cancel(); }
}

impl Queue {
    /// 将快速连续的多次保存合为一次检查。
    fn push(&mut self, id: String) {
        let batch = self.pending.get_or_insert_with(|| Batch::Ids(BTreeSet::new()));
        if let Batch::Ids(ids) = batch { ids.insert(id); }
    }

    /// 中断时保留未完成的增量任务，不升级成全量检查。
    fn stop(&mut self, resume:bool)->bool {
        let Some(job)=self.running.take() else {return false};
        job.cancel.cancel();
        if resume {
            match job.batch.as_ref() {
                Batch::Initial=>self.pending=Some(Batch::Initial),
                Batch::Ids(ids)=>for id in ids {self.push(id.clone());}
            }
        }
        true
    }

    /// 每类最多一个任务，失败后有界重试。
    fn launch(&mut self, name: &str, run: impl FnOnce(&Batch, &CancelToken) -> Result<Report,String> + Send + 'static) {
        if self.running.is_some() || self.retry.is_some_and(|t|Instant::now()<t) { return; }
        let Some(batch) = self.pending.take().map(Arc::new) else { return };
        self.retry=None;
        let cancel = CancelToken::new();
        let (send, result) = mpsc::channel();
        self.running = Some(Job { batch:batch.clone(),cancel: cancel.clone(), result });
        let _ = std::thread::Builder::new().name(name.into()).spawn(move || {
            let _ = send.send(run(&batch, &cancel));
        });
    }

    /// 非阻塞读取结果，不在渲染线程等待文件解析。
    fn finish(&mut self) -> Option<Result<Report,String>> {
        let result = match self.running.as_ref()?.result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("后台任务中断，可手动重试".into()),
        };
        if result.is_err() && self.errors < 2 {
            self.stop(true);
            self.errors+=1;
            self.retry=Some(Instant::now()+Duration::from_millis(350*u64::from(self.errors)));
            return None;
        }
        self.running = None;
        self.errors=0;
        Some(result)
    }

    /// 等待中的批次也需要一次窗口唤醒。
    fn waiting(&self) -> bool { self.running.is_some() || self.pending.is_some() }
}

impl Maintenance {
    /// 按实际写入回执分类，首次检查覆盖先前变更。
    fn collect(&mut self, changes: PaperChanges) {
        match changes {
            PaperChanges::Initial => {
                self.catalog.pending = Some(Batch::Initial);
                self.index.pending = Some(Batch::Initial);
            }
            PaperChanges::Saved(ids) => {
                for (id, new) in ids {
                    if new { self.catalog.push(id.clone()); }
                    self.index.push(id);
                }
            }
        }
    }
}

impl AppState {
    /// 每帧只检查变动标志和回执，不同步遍历文献。
    pub fn poll_library_maintenance(&mut self) -> Option<Duration> {
        self.library.as_ref()?;
        let repaint = self.finish_maintenance();
        if self.pending_json_restore.is_some() { return None; }
        let now = Instant::now();
        let queue = &mut self.housekeeping.maintenance;
        if let Some(svc) = &mut self.library && svc.has_paper_changes() {
            let delay = if queue.started { IDLE } else { STARTUP };
            queue.ready.get_or_insert(now + delay);
            if queue.ready.is_some_and(|t| now >= t) {
                queue.collect(svc.take_paper_changes());
                queue.started = true;
                queue.ready = None;
            }
        }
        self.launch_maintenance();
        let queue = &self.housekeeping.maintenance;
        if repaint || queue.stats.waiting() || queue.catalog.waiting() || queue.index.waiting() { return Some(IDLE); }
        queue.ready.map(|when| when.saturating_duration_since(now))
    }

    /// 题录和全文互不等待，遇同步及 OCR 暂停索引。
    fn launch_maintenance(&mut self) {
        let q = &self.housekeeping.maintenance;
        if q.catalog.pending.is_some() && q.catalog.running.is_none() {
            let waiting = self.pending_pdf_lookup_ids();
            let dir = self.settings_rt.library_dir.clone();
            if let Some(db) = self.research_db.clone() {
                self.housekeeping.maintenance.catalog.launch("research-register", move |batch, cancel| {
                    work::register(&dir, &db, batch, waiting, cancel)
                });
            } else { self.housekeeping.maintenance.catalog.pending = None; }
        }
        let bg = &self.settings_rt.bg;
        let index = &self.housekeeping.maintenance.index;
        if index.pending.is_none() || index.running.is_some() || bg.fulltext_busy || bg.sync_revision.is_some()
            || self.zotero_cloud.in_flight || self.ocr_cancel_token.is_some()
            || self.view.sync_dialogs.remote_plan_open || self.integrations.folder_import.is_some() { return; }
        self.ensure_fulltext_loaded();
        let Some(store) = self.fulltext.clone() else {
            self.housekeeping.maintenance.index.pending = None;
            self.view.settings.pdf_index_status = "无法打开全文索引，请检查文献库".into();
            return;
        };
        let dir = self.settings_rt.library_dir.clone();
        let cfg = self.settings_rt.config_dir.clone();
        self.housekeeping.maintenance.index.launch("attachment-index", move |batch, cancel| {
            work::index(&cfg, &dir, &store, batch, cancel)
        });
    }

    /// 只在打开设置时刷新统计，不为每次新增全表计数。
    fn finish_maintenance(&mut self) -> bool {
        let queue = &mut self.housekeeping.maintenance;
        if let Some(result) = queue.catalog.finish() {
            match result {
                Ok(r) => if r.added>0 {queue.stats.invalidate();},
                Err(e) => self.view.settings.research_status = format!("自动关联失败：{e}"),
            }
        }
        let mut refresh = false;
        if let Some(result) = queue.index.finish() {
            match result {
                Ok(r) => {
                    if r.added>0 {queue.stats.invalidate();}
                    refresh = r.added > 0 && self.view.fulltext_enabled;
                    if r.failures > 0 {
                        self.view.settings.pdf_index_status = format!("检查 {} 项，{} 份附件索引失败", r.checked, r.failures);
                    }
                }
                Err(e) => self.view.settings.pdf_index_status = format!("自动索引失败：{e}"),
            }
        }
        if refresh { self.rebuild_projection(); }
        self.refresh_data_stats() || refresh
    }

    /// 打开数据设置后按需统计。
    fn refresh_data_stats(&mut self) -> bool {
        let visible = self.view.settings_open && self.view.settings.active_tab == litboard_ui::SettingsTab::Storage;
        let stats=&mut self.housekeeping.maintenance.stats;
        let Some((catalog,body))=stats.poll(visible,&self.settings_rt.library_dir,self.research_db.is_some()) else {
            return false;
        };
        self.view.settings.research_stats_text=catalog;
        self.view.settings.pdf_index_stats=body;
        true
    }

    /// 停止索引写入，已开始的短事务在版本采样前结束。
    pub(crate) fn pause_auto_index(&mut self, resume: bool) {
        let index = &mut self.housekeeping.maintenance.index;
        if index.stop(resume) && let Some(store) = &self.fulltext { store.with_store(|_| ()); }
        if !resume {
            if let Some(svc) = &mut self.library {
                self.housekeeping.maintenance.collect(svc.take_paper_changes());
            }
            self.housekeeping.maintenance.index = Queue::default();
            self.housekeeping.maintenance.stats = stats::Stats::default();
            self.housekeeping.maintenance.ready = None;
        }
    }

    /// 整库操作前终止两类后台任务，之后重查新基线。
    pub(crate) fn suspend_library_maintenance(&mut self) {
        self.pause_auto_index(true);
        self.housekeeping.maintenance = Maintenance::default();
        if let Some(db) = &self.research_db { db.with_db(|_| ()); }
        if let Some(svc) = &mut self.library { svc.recheck_papers(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 临时失败只重试失败批次，期间的新提交也保留。
    #[test]
    fn retry_keeps_pending_changes_without_a_full_scan() {
        let mut queue=Queue::default();
        queue.push("first".into());
        queue.launch("failure",|_,_|Err("busy".into()));
        queue.push("second".into());
        let until=Instant::now()+Duration::from_secs(5);
        while queue.running.is_some() {
            assert!(Instant::now()<until);
            assert!(queue.finish().is_none());
            std::thread::yield_now();
        }
        let Some(Batch::Ids(ids))=queue.pending.as_ref() else {panic!("unexpected full scan");};
        assert_eq!(ids.len(),2);
        assert!(ids.contains("first") && ids.contains("second"));
        assert!(queue.retry.is_some());
    }
}
