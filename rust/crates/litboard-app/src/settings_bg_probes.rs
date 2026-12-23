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
            ReaderTranslateDone { tab_id, selection, provider_label, result } => self.finish_translation(&tab_id, selection, &provider_label, result, fx),
            FulltextProgress(p) => self.on_fulltext_progress(p),
            FulltextDone(s) => self.on_fulltext_done(s, fx),
            Discovery(report, from, to, abstracts) => self.finish_discovery(report, from, to, abstracts),
            InstallerFinished(msg) => self.finish_installer(msg, fx),
            UpdateDownloaded(res) => self.finish_update_download(res, fx),
            _ => {}
        }
    }

    /// 忽略已切换选区或语种的旧译文。
    fn finish_translation(&mut self, id: &str, selection: (String, String), label: &str,
        result: Result<(String, String), String>, fx: &mut DispatchEffects) {
        if self.view.reader_tabs.iter().any(|t| t.id == id && t.excerpt_text == selection.0 && t.translate_target_lang == selection.1) {
            self.apply_reader_translate_result(id, label, result, fx);
        }
    }

    /// 恢复更新控件并显示安装结果。
    fn finish_installer(&mut self, msg: String, fx: &mut DispatchEffects) {
        self.view.integrations.download_busy = false;
        self.view.integrations.download_status = msg.clone();
        fx.toast = Some(msg);
    }

    /// 报告摘要回填统计。
    fn finish_backfill(&mut self, res: Result<BackfillReport, String>, fx: &mut DispatchEffects) {
        match res {
            Ok(rep) => {
                self.view.settings.research_stats_text = research_stats_op(&self.settings_rt.config_dir);
                let suffix = if rep.rate_limited { "（遇 429 限流已暂停）" } else if rep.cancelled { "（已取消）" } else { "" };
                let msg = format!("摘要回填完成：扫描 {} 篇，补全 {} 篇{suffix}", rep.scanned, rep.updated);
                self.view.settings.research_status = msg.clone();
                fx.toast = Some(msg);
            }
            Err(e) => { self.view.settings.research_status = format!("摘要回填失败：{e}"); }
        }
    }
}
