//! 后台服务探测结果。
#![forbid(unsafe_code)]

use super::{AppState, BackfillReport, BgJobResult, DispatchEffects};
use crate::settings_ops::research_stats_op;

impl AppState {
    /// 更新服务探测结果。
    pub(super) fn apply_probe_bg_result(&mut self, msg: BgJobResult, fx: &mut DispatchEffects) {
        use BgJobResult::*;
        let view = &mut self.view.settings;
        match msg {
            WebDavTest(res) => match res {
                Ok(m) => { view.webdav_test_status = m.clone(); fx.toast = Some(m); }
                Err(e) => view.webdav_test_status = format!("登录失败：{e}"),
            },
            RemoteInspect(res) => match res {
                Ok(m) => { view.remote_status = m.clone(); fx.toast = Some(m); }
                Err(e) => view.remote_status = format!("查看失败：{e}"),
            },
            TranslatorTest(res) => view.translator_test_status = res.unwrap_or_else(|e| format!("翻译连接失败：{e}")),
            JournalRankTest(res) => view.rank_test_status = res.unwrap_or_else(|e| format!("分区测试失败：{e}")),
            ResearchSourcesTest(res) => view.sources_test_status = res.unwrap_or_else(|e| format!("探测失败：{e}")),
            AbstractBackfillDone(res) => self.finish_backfill(res, fx),
            AiModelsFetched { provider_idx, result } => self.on_ai_models_fetched(provider_idx, result, fx),
            AiProviderTested(res) => {
                view.ai_test_status = res.unwrap_or_else(|e| format!("模型测试失败：{e}"));
                fx.toast = Some(view.ai_test_status.clone());
            }
            ReaderTranslateDone { tab_id, request, provider_label, result } => self.finish_reader_translation(&tab_id, request, &provider_label, result, fx),
            FulltextProgress(p) => self.on_fulltext_progress(p),
            FulltextDone(s) => self.on_fulltext_done(s, fx),
            Discovery(report, from, to, abstracts) => self.finish_discovery(report, from, to, abstracts),
            InstallerFinished(msg) => self.finish_installer(msg, fx),
            UpdateDownloaded(res) => self.finish_update_download(res, fx),
            _ => {}
        }
    }

    /// 报告摘要回填统计。
    fn finish_backfill(&mut self, res: Result<BackfillReport, String>, fx: &mut DispatchEffects) {
        match res {
            Ok(rep) => {
                self.view.settings.research_stats_text = research_stats_op(self.research_db.as_deref());
                let mut notices = Vec::new();
                if rep.rate_limited { notices.push("遇 429 限流已暂停"); }
                if rep.cancelled { notices.push("已取消"); }
                if rep.timed_out { notices.push("达到本批时限"); }
                let suffix = if notices.is_empty() { String::new() } else { format!("（{}）", notices.join("，")) };
                let remaining = rep.scanned.saturating_sub(rep.updated + rep.failed + rep.skipped);
                let msg = format!("摘要回填完成：扫描 {} 篇，尝试 {} 篇，补全 {} 篇，失败 {} 篇，保留 {} 篇，未完成 {} 篇{suffix}",
                    rep.scanned, rep.attempted, rep.updated, rep.failed, rep.skipped, remaining);
                self.view.settings.research_status = msg.clone();
                fx.toast = Some(msg);
            }
            Err(e) => { self.view.settings.research_status = format!("摘要回填失败：{e}"); }
        }
    }
}
