//! 真实 SQLite 与 CPUI 离屏检索入口回归。
#![forbid(unsafe_code)]

use cpui::{Context, Key, Offscreen, Shortcut, accesskit::Rect};
use litboard_app::LitBoardApp;
use litboard_library::WorkspaceService;
use litboard_ui::{LibraryScope, ResultViewMode, StatusFilter, UiAction, install_translations, litboard_light_theme};
use serde_json::json;

#[path = "search_ux/queries.rs"]
mod queries;

struct Desktop {
    app: LitBoardApp,
    ctx: Context,
    target: Offscreen,
    root: tempfile::TempDir,
}

impl Desktop {
    /// 创建证据目录内的临时库。
    fn temp() -> tempfile::TempDir {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../.tmp/solFix20261224/evidence/searchux");
        std::fs::create_dir_all(&path).unwrap();
        tempfile::tempdir_in(path.canonicalize().unwrap()).unwrap()
    }

    /// 建立隔离的数据库及离屏桌面。
    fn new(data: serde_json::Value) -> Self {
        Self::open(Self::temp(), data)
    }

    /// 加载依赖临时目录路径的合成附件。
    fn open(root: tempfile::TempDir, data: serde_json::Value) -> Self {
        WorkspaceService::open(root.path(), root.path()).unwrap()
            .replace_all(serde_json::from_value(data).unwrap()).unwrap();
        install_translations();
        let mut board = Self {
            app: LitBoardApp::open_library(root.path(), root.path()).unwrap(),
            ctx: Context::new(litboard_light_theme()),
            target: Offscreen::new(1600., 900., 1.).unwrap(),
            root,
        };
        board.render();
        board
    }

    /// 准备同前缀引用键与一处空目录。
    fn sample() -> Self {
        Self::new(json!({"folders":[{"id":"empty","name":"Empty"}],"papers":[
            {"id":"a","title":"Alpha","key":"Alpha24","keyPinned":true,"year":2024,
             "attachments":[{"id":"pdf","kind":"pdf","fileName":"alpha.pdf"}]},
            {"id":"b","title":"Beta","key":"Alpha24b","keyPinned":true,"year":2024},
            {"id":"c","title":"Gamma","key":"Gamma24","keyPinned":true,"year":2024}
        ]}))
    }

    /// 推进离屏控件的布局及动作。
    fn render(&mut self) {
        for _ in 0..4 { self.ctx.frame(&mut self.target, &mut self.app); }
    }

    /// 通过无障碍树找到真实控件。
    fn rect(&self, label: &str) -> Rect {
        self.ctx.accessibility().nodes.iter().map(|(_, node)| node)
            .filter(|n| n.label() == Some(label) || n.value() == Some(label))
            .filter_map(|n| n.bounds()).find(|r| r.width() > 0. && r.height() > 0.)
            .unwrap_or_else(|| panic!("未找到控件 {label}"))
    }

    /// 发送鼠标按下和释放事件。
    fn click(&mut self, position: (f32, f32)) {
        self.ctx.input.pointer = Some(position);
        self.ctx.input.down = true;
        self.ctx.input.pressed = true;
        self.ctx.frame(&mut self.target, &mut self.app);
        self.ctx.input.down = false;
        self.ctx.input.released = true;
        self.render();
    }

    /// 点击指定按钮的中心。
    fn button(&mut self, label: &str) {
        let r = self.rect(label);
        self.click(((r.x0 + r.x1) as f32 / 2., (r.y0 + r.y1) as f32 / 2.));
    }

    /// 从标题和范围按钮定位年份画布。
    fn chart(&mut self, ratio: f32) {
        let title = self.rect("发表年份分布");
        let header = if self.app.state.view.stats.year_buckets.len() == 1 {
            self.rect("峰值 2024 (3)")
        } else if self.app.state.view.chart_all_years {
            self.rect("只看近 20 年")
        } else { self.rect("查看全部年份") };
        let x = title.x0 as f32 + ratio * (header.x1 - title.x0) as f32;
        self.click((x, header.y1 as f32 + 14.));
    }

    /// 触发快捷键后等待动作处理。
    fn shortcut(&mut self, key: Shortcut) {
        self.ctx.input.push_shortcut(key);
        self.render();
    }

    /// 发送非字符按键。
    fn key(&mut self, key: Key) {
        self.ctx.input.push_key(key);
        self.render();
    }

    /// 收集当前结果的文献标识。
    fn ids(&self) -> Vec<&str> {
        self.app.state.view.visible_papers.iter().map(|p| p.id.as_str()).collect()
    }

    /// 打开专用弹窗并点击检索。
    fn bibkey(&mut self, input: &str) {
        self.shortcut(Shortcut::new('b').ctrl().shift());
        assert!(self.app.state.view.gov.bibkey_search_open);
        self.app.state.view.gov.bibkey_input = input.into();
        self.render();
        self.button("检索");
        assert!(!self.app.state.view.gov.bibkey_search_open);
    }
}

/// 点击全库柱须清空相交的条件。
#[test]
fn chart_resets_empty_folder_and_fulltext() {
    let mut board = Desktop::sample();
    let app = &mut board.app.state;
    app.dispatch(UiAction::SelectFolder(Some("empty".into())));
    app.dispatch(UiAction::SetStatusFilter(StatusFilter::Reading));
    app.dispatch(UiAction::ToggleTagFilter("missing".into()));
    app.dispatch(UiAction::ToggleFulltextSearch);
    app.dispatch(UiAction::SearchChanged("old search".into()));
    app.dispatch(UiAction::SetResultView(ResultViewMode::Notes));
    board.render();
    assert!(board.ids().is_empty());
    board.chart(0.5);
    let view = &board.app.state.view;
    assert_eq!(view.selected_year, Some(2024));
    assert_eq!(view.visible_papers.len(), view.stats.year_buckets[0].count);
    assert!(view.selected_folder.is_none() && !view.fulltext_enabled);
    assert!(view.fulltext_status.is_empty() && view.search_query.is_empty());
    assert_eq!(view.result_view, ResultViewMode::Papers);
    board.app.state.rebuild_projection();
    assert_eq!(board.ids().len(), 3);
    board.app.state.dispatch(UiAction::SearchChanged("title:Alpha".into()));
    board.render();
    board.chart(0.5);
    assert_eq!(board.app.state.view.selected_year, None);
    assert_eq!(board.ids(), ["a"]);
}

/// 核对补零、更早汇总及回到近 20 年。
#[test]
fn chart_range_uses_year_span_and_drops_hidden_selection() {
    let mut board = Desktop::new(json!({"papers":[
        {"id":"old","title":"Old","year":1980}, {"id":"older","title":"Older","year":1980},
        {"id":"start","title":"Start","year":2005}, {"id":"latest","title":"Latest","year":2024}
    ]}));
    board.rect("峰值 2005 (1)");
    board.chart(0.5 / 21.0);
    assert_eq!(board.app.state.view.selected_year, None);
    board.chart(1.5 / 21.0);
    assert_eq!(board.ids(), ["start"]);
    board.chart(2.5 / 21.0);
    assert_eq!(board.app.state.view.selected_year, Some(2006));
    assert!(board.ids().is_empty());
    board.button("查看全部年份");
    board.rect("峰值 1980 (2)");
    board.chart(0.5 / 45.0);
    assert_eq!(board.app.state.view.selected_year, Some(1980));
    board.button("只看近 20 年");
    assert_eq!(board.app.state.view.selected_year, None);
    assert_eq!(board.ids().len(), 4);
}

/// 统计使用加入时间而非阅读时间。
#[test]
fn recent_additions_exclude_older_and_deleted_papers() {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as i64;
    let board = Desktop::new(json!({"papers":[
        {"id":"new","title":"New","addedAt":now - 29 * 86_400_000_i64},
        {"id":"old","title":"Old","addedAt":now - 31 * 86_400_000_i64,"lastReadAt":now},
        {"id":"trash","title":"Trash","addedAt":now,"deletedAt":now}
    ]}));
    assert_eq!(board.app.state.view.stats.added_last_30_days, 1);
    board.rect("近 30 天 +1");
}

/// 多键全等匹配与普通字段查询并存。
#[test]
fn bibkeys_reset_scope_and_keep_key_substring_search() {
    let mut board = Desktop::sample();
    board.app.state.dispatch(UiAction::SelectScope(LibraryScope::Trash));
    board.app.state.dispatch(UiAction::SelectFolder(Some("empty".into())));
    board.bibkey("ALPHA24，alpha24 Gamma24, absent");
    assert_eq!(board.app.state.view.scope, LibraryScope::All);
    assert!(board.app.state.view.selected_folder.is_none());
    let mut ids = board.ids();
    ids.sort();
    assert_eq!(ids, ["a", "c"]);
    board.app.state.dispatch(UiAction::SearchChanged("key:alpha24".into()));
    let mut ids = board.ids();
    ids.sort();
    assert_eq!(ids, ["a", "b"]);
    board.bibkey("nonexistent");
    assert!(board.ids().is_empty());
    board.button("清除");
    assert_eq!(board.ids().len(), 3);
    let fx = board.app.state.dispatch(UiAction::SearchBibkeys(vec!["gAMMA24".into(), "unknown".into()]));
    let feedback = fx.toast.unwrap();
    assert!(feedback.contains("找到 1 篇") && feedback.contains("未找到 unknown"));
    assert_eq!(board.ids(), ["c"]);
}

/// 补全建议跨越当前目录，并可添加第二个键。
#[test]
fn bibkey_suggestion_appends_a_complete_key() {
    let mut board = Desktop::sample();
    board.app.state.dispatch(UiAction::SelectFolder(Some("empty".into())));
    board.shortcut(Shortcut::new('b').ctrl().shift());
    board.app.state.view.gov.bibkey_input = "Alpha24, Gam".into();
    board.render();
    board.button("Gamma24");
    assert_eq!(board.app.state.view.gov.bibkey_input, "Alpha24, Gamma24, ");
    board.button("检索");
    assert_eq!(board.ids().len(), 2);
}

/// 文献表按左右键展开和收回附件。
#[test]
fn arrows_expand_and_collapse_attachments() {
    let mut board = Desktop::sample();
    let id = board.app.state.view.visible_papers.iter().find(|p| !p.attachments.is_empty()).unwrap().id.clone();
    board.app.state.dispatch(UiAction::SelectPaper(Some(id.clone())));
    board.render();
    board.key(Key::Right);
    assert!(board.app.state.view.expanded_paper_ids.contains(&id));
    board.key(Key::Left);
    assert!(!board.app.state.view.expanded_paper_ids.contains(&id));
    board.key(Key::Enter);
    assert!(board.app.state.view.detail_drawer_open);
}

/// 问号只打开语法速查并保留关键词。
#[test]
fn focused_question_mark_preserves_query() {
    let mut board = Desktop::sample();
    board.app.state.dispatch(UiAction::SearchChanged("Alpha".into()));
    board.shortcut(Shortcut::new('/'));
    assert!(board.app.state.view.search_focused);
    board.ctx.input.text.push('?');
    board.render();
    assert!(board.app.state.view.search_help_open);
    assert_eq!(board.app.state.view.search_query, "Alpha");
    board.button("year>=2024");
    assert_eq!(board.app.state.view.search_query, "year>=2024");
}

/// 详情编辑键盘取消和保存均可重开验证。
#[test]
fn edit_shortcuts_cancel_and_save() {
    let mut board = Desktop::sample();
    let id = board.app.state.view.selected_paper().unwrap().id.clone();
    board.app.state.view.begin_inline_edit();
    board.app.state.view.edit_draft.title = "Discard".into();
    board.render();
    board.key(Key::Escape);
    assert!(!board.app.state.view.detail_editing);
    assert_ne!(board.app.state.view.selected_paper().unwrap().title, "Discard");
    board.app.state.view.begin_inline_edit();
    board.app.state.view.edit_draft.title = "Save".into();
    board.render();
    board.shortcut(Shortcut::new(Key::Enter).ctrl());
    assert!(!board.app.state.view.detail_editing);
    let db = WorkspaceService::open(board.root.path(), board.root.path()).unwrap();
    assert_eq!(db.workspace().papers.iter().find(|p| p.id == id).unwrap().title, "Save");
}
