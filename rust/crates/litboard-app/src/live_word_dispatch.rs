//! Word 集成动作、视图投影与文档样式记忆。

#[path = "citation_style_actions.rs"]
mod citation_styles;
use crate::live_word::PendingWordCopy;
use crate::state::{AppState, DispatchEffects};
use litboard_model::WorkspaceSnapshot;
use litboard_query::{QueryContext, matches_query, parse_query, plain_score, plain_terms};
use litboard_types::PaperId;
use std::path::PathBuf;
use litboard_ui::{IntegrationAction, WordStyleOption};
use litboard_ui::integration_state::{CslAction, CslTarget};

impl AppState {
    /// 分发Word文档选择、引文样式及在线样式获取动作。
    pub(super) fn dispatch_word_or_online(&mut self, action: IntegrationAction, fx: &mut DispatchEffects) {
        match action {
            IntegrationAction::OpenWordDialog => {
                self.view.integrations.word.open = true;
                let query = self.view.integrations.word.cite_picker_filter.clone();
                self.search_word_citations(query);
                let _ = self.detect_word_documents();
            }
            IntegrationAction::DetectWordDocs => {
                if let Err(err) = self.detect_word_documents() {
                    fx.toast = Some(err);
                }
            }
            IntegrationAction::SelectWordDoc(id) => self.select_word_doc(id),
            IntegrationAction::SelectWordStyle(style) if style != WordStyleOption::CustomCsl => {
                self.dispatch_csl(CslTarget::Word, CslAction::Select(style.id().into()), fx);
            }
            IntegrationAction::SelectWordStyle(_) => fx.open_csl_dialog = true,
            IntegrationAction::RequestImportCslDialog => fx.open_csl_dialog = true,
            IntegrationAction::SetCustomCslPath(path) => self.dispatch_csl(CslTarget::Word, CslAction::FilePicked(path), fx),
            IntegrationAction::FetchOnlineCslStyle(id) => self.dispatch_csl(CslTarget::Word, CslAction::Fetch(id), fx),
            IntegrationAction::Csl(target, action) => self.dispatch_csl(target, action, fx),
            other => self.dispatch_word_operations(other, fx),
        }
    }

    /// 分发Word引文插入、刷新、参考文献及转换动作。
    fn dispatch_word_operations(&mut self, action: IntegrationAction, fx: &mut DispatchEffects) {
        match action {
            IntegrationAction::WordInsertCitation => self.handle_word_insert(fx),
            IntegrationAction::WordInsertSelectedCitations(ids) => self.handle_word_insert_selected(&ids, fx),
            IntegrationAction::WordRefreshCitations => self.handle_word_op(WordOp::Refresh, fx),
            IntegrationAction::WordInsertBibliography => self.handle_word_op(WordOp::Bibliography, fx),
            IntegrationAction::WordUnlinkCopy => self.request_word_unlink(fx),
            IntegrationAction::WordSearchCitations(query) => self.search_word_citations(query),
            IntegrationAction::WordConvertZotero => {
                fx.word_file_dialog = Some(self.integrations.word.begin_zotero_selection());
            }
            IntegrationAction::WordZoteroSourcePicked(path) => {
                fx.word_file_dialog = self.integrations.word.finish_zotero_selection(path);
            }
            IntegrationAction::WordCopyTargetPicked(path) => self.finish_word_copy(path, fx),
            other => self.dispatch_online_or_export(other, fx),
        }
    }

    /// 检测打开的Word文档，恢复样式并同步界面。
    fn detect_word_documents(&mut self) -> Result<(), String> {
        let result = self.integrations.word.detect_documents();
        self.restore_word_doc_style();
        self.sync_word_view();
        result.map(|_| ())
    }

    /// 选择Word目标文档并恢复对应引文样式。
    fn select_word_doc(&mut self, id: String) {
        self.integrations.word.select_doc(id);
        self.restore_word_doc_style();
        self.sync_word_view();
    }

    /// 同步 Word 投影并保留弹窗草稿。
    pub(super) fn sync_word_view(&mut self) {
        self.view.integrations.word = self.integrations.word.to_view_state(&self.view.integrations.word);
    }

    /// 恢复文档样式或全局默认值。
    pub(crate) fn restore_word_doc_style(&mut self) {
        let word = &mut self.integrations.word;
        let key = self.settings.word_doc_styles.get(word.selected_doc_id()).unwrap_or(&self.settings.citation_style);
        word.apply_style_key(key);
    }

    /// 插入有效文献并保留勾选顺序。
    fn handle_word_insert_selected(&mut self, ids: &[PaperId], fx: &mut DispatchEffects) {
        let ws = self.workspace_ref().clone();
        let papers: Vec<_> = ids.iter().filter_map(|id| {
            ws.papers.iter().find(|p| &p.id == id && p.deleted_at.is_none()).cloned()
        }).collect();
        let res = self.integrations.word.insert_citations(&papers, &ws);
        self.sync_word_view();
        fx.toast = Some(res.unwrap_or_else(|e| e));
    }

    /// 插入当前文献的引文。
    fn handle_word_insert(&mut self, fx: &mut DispatchEffects) {
        let selected: Vec<_> = self.view.selected_paper().map(|row| row.id.clone()).into_iter().collect();
        self.handle_word_insert_selected(&selected, fx);
    }

    /// 刷新引文或插入书目。
    fn handle_word_op(&mut self, op: WordOp, fx: &mut DispatchEffects) {
        let ws = self.workspace_ref().clone();
        let res = match op {
            WordOp::Refresh => self.integrations.word.refresh_citations(&ws),
            WordOp::Bibliography => self.integrations.word.insert_bibliography(&ws),
        };
        self.sync_word_view();
        fx.toast = Some(res.unwrap_or_else(|e| e));
    }

    /// 锁定解除关联的文档标识。
    fn request_word_unlink(&mut self, fx: &mut DispatchEffects) {
        match self.integrations.word.ensure_writable_doc() {
            Ok(id) => {
                let request = PendingWordCopy::Unlink(id);
                fx.word_file_dialog = Some(request.target_dialog());
                self.integrations.word.pending_copy = Some(request);
            }
            Err(err) => { self.sync_word_view(); fx.toast = Some(err); }
        }
    }

    /// 取消时清除待处理请求。
    fn finish_word_copy(&mut self, target: Option<PathBuf>, fx: &mut DispatchEffects) {
        if matches!(&self.integrations.word.pending_copy, Some(PendingWordCopy::ZoteroSource)) { return; }
        let Some(request) = self.integrations.word.pending_copy.take() else { return; };
        let Some(target) = target else { return; };
        let result = match request {
            PendingWordCopy::Unlink(id) => self.integrations.word.unlink_copy_to(&id, &target),
            PendingWordCopy::ZoteroSource => return,
            PendingWordCopy::Zotero(source) => {
                let ws = self.workspace_ref().clone();
                self.integrations.word.convert_zotero_document(&source, &target, &ws)
            }
        };
        self.sync_word_view();
        fx.toast = Some(result.unwrap_or_else(|e| e));
    }

    /// 搜索文献库全部活跃文献。
    fn search_word_citations(&mut self, query: String) {
        let (rows, hint) = word_picker_rows(self.workspace_ref(), &query);
        let word = &mut self.view.integrations.word;
        word.cite_picker_filter = query;
        word.cite_picker_rows = rows;
        word.cite_picker_hint = hint;
    }
}

enum WordOp {
    Refresh,
    Bibliography,
}

/// 复用主检索语法并支持普通年份搜索。
fn word_picker_rows(ws: &WorkspaceSnapshot, raw: &str) -> (Vec<(PaperId, String)>, String) {
    let raw = raw.trim();
    let (terms, ast, hint) = if let Some(terms) = plain_terms(raw) {
        (terms, None, String::new())
    } else if let Ok(ast) = parse_query(raw) {
        (Vec::new(), Some(ast), String::new())
    } else {
        (raw.split_whitespace().map(str::to_lowercase).collect(), None, "检索语法有误，已按普通关键词搜索。".into())
    };
    let ctx = QueryContext { folders: &ws.folders, notes: &ws.notes };
    let rows = ws.papers.iter().filter(|paper| paper.deleted_at.is_none()).filter(|paper| {
        if let Some(ast) = &ast { return matches_query(ast, paper, &ctx); }
        let year = paper.year.map(|y| y.to_string()).unwrap_or_default();
        terms.iter().all(|term| year.contains(term) || plain_score(paper, &ctx, std::slice::from_ref(term)).is_some())
    }).map(|paper| {
        let author = paper.authors.first().and_then(|s| s.split(',').next()).unwrap_or("匿名").trim();
        let year = paper.year.map(|year| format!(", {year}")).unwrap_or_default();
        (paper.id.clone(), format!("{author}{year} · {}", paper.title))
    }).collect();
    (rows, hint)
}
