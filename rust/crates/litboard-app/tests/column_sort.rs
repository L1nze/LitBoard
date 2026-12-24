//! 离屏点击文献表头及切换检索排序的回归测试。
#![forbid(unsafe_code)]

use cpui::accesskit::{Rect, Role};
use cpui::{Context, Offscreen};
use litboard_app::LitBoardApp;
use litboard_library::WorkspaceService;
use litboard_search::{FulltextEntry, FulltextStore};
use litboard_ui::{UiAction, UiLanguage, install_translations, litboard_light_theme};
use serde_json::json;

struct Desktop {
    app: LitBoardApp,
    ctx: Context,
    target: Offscreen,
    root: tempfile::TempDir,
}

impl Desktop {
    /// 以隔离的合成数据启动离屏应用。
    fn open() -> Self {
        let evidence = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../.tmp/solFix20261224/evidence/columnsort");
        std::fs::create_dir_all(&evidence).unwrap();
        let root = tempfile::tempdir_in(&evidence).unwrap();
        seed_library(root.path());
        install_translations();
        let mut app = LitBoardApp::open_library(root.path(), root.path()).unwrap();
        app.state.view.right_sidebar_collapsed = true;
        let mut desktop = Self {
            app,
            ctx: Context::new(litboard_light_theme()),
            target: Offscreen::new(1870., 800., 1.).unwrap(),
            root,
        };
        desktop.render();
        desktop
    }

    /// 推进界面的布局和点击响应。
    fn render(&mut self) {
        for _ in 0..3 {
            self.ctx.frame(&mut self.target, &mut self.app);
        }
    }

    /// 调整可见扩展列组合。
    fn show(&mut self, [tags, added, updated, doi]: [bool; 4]) {
        let state = &mut self.app.state.view.gov;
        state.show_col_tags = tags;
        state.show_col_added = added;
        state.show_col_updated = updated;
        state.show_col_doi = doi;
        self.render();
    }

    /// 切换离屏界面语言。
    fn set_language(&mut self, lang: UiLanguage) {
        self.app.state.view.language = lang;
        self.app.state.view.settings.language_id = lang.tag().into();
        self.render();
    }

    /// 在实际表头中心按下并释放鼠标。
    fn click_header(&mut self, label: &str) {
        let rect = self.header(label);
        self.ctx.input.pointer = Some(((rect.x0 + rect.x1) as f32 / 2., (rect.y0 + rect.y1) as f32 / 2.));
        self.ctx.input.pressed = true;
        self.ctx.input.down = true;
        self.ctx.frame(&mut self.target, &mut self.app);
        self.ctx.input.pressed = false;
        self.ctx.input.down = false;
        self.ctx.input.released = true;
        self.ctx.frame(&mut self.target, &mut self.app);
        self.ctx.input.released = false;
        self.render();
    }

    /// 从可访问性树定位可见表头。
    fn header(&self, label: &str) -> Rect {
        let tree = self.ctx.accessibility();
        let table = tree.nodes.iter().map(|(_, n)| n).find(|n| n.role() == Role::Table).unwrap();
        let bounds = table.bounds().unwrap();
        tree.nodes.iter().map(|(_, n)| n).filter(|n| n.label() == Some(label))
            .filter_map(|n| n.bounds())
            .find(|r| r.width() > 0. && r.x0 >= bounds.x0 && r.x1 <= bounds.x1 && r.y0 < bounds.y0 + 45.)
            .unwrap_or_else(|| panic!("missing table header: {label}"))
    }

    /// 校验当前表格的文献 ID 顺序。
    fn order(&self) -> Vec<&str> {
        self.app.state.view.visible_papers.iter().map(|p| p.id.as_str()).collect()
    }

    /// 断言当前各行次序。
    fn expect_order(&self, expected: &[&str]) {
        assert_eq!(self.order(), expected, "sort {:?}", self.app.state.view.table_sort);
    }

    /// 通过桌面动作应用检索词。
    fn search(&mut self, query: &str) {
        self.app.state.dispatch(UiAction::SearchChanged(query.into()));
        self.render();
    }
}

/// 写入合成库并保留旧行缺失的修改时间。
fn seed_library(root: &std::path::Path) {
    let mut library = WorkspaceService::open(root, root).unwrap();
    library.replace_all(serde_json::from_value(fixture()).unwrap()).unwrap();
    drop(library);
    let db = rusqlite::Connection::open(root.join("litboard.sqlite")).unwrap();
    db.execute("UPDATE papers SET updated_at = 0, data = json_remove(data, '$.updatedAt') WHERE id = 'd'", []).unwrap();
}

/// 构造同日异时、等值和缺值的中英双语文献。
fn fixture() -> serde_json::Value {
    json!({"papers": [
        {"id":"a", "title":"Z Signal Evidence", "tags":["alpha", "研究"], "doi":"10.4321/z", "date":"2025",
         "addedAt":1735689600001_i64, "updatedAt":1735776000002_i64},
        {"id":"b", "title":"A Secondary", "abstract":"Signal Evidence", "tags":["Alpha", "Zeta"],
         "doi":"10.4321/a", "date":"2024-10", "addedAt":1735689600002_i64, "updatedAt":1735776000001_i64},
        {"id":"c", "title":"M Secondary", "abstract":"Signal Evidence", "tags":["中文"], "doi":"10.4321/m",
         "date":"2020/05/03", "addedAt":10_000_000_000_000_i64, "updatedAt":1735776000002_i64},
        {"id":"d", "title":"B Secondary", "abstract":"Signal Evidence"}
    ]})
}

/// 点击扩展列应按其真实字段排序。
#[test]
fn clicking_visible_doi_reorders_papers() {
    let mut desktop = Desktop::open();
    desktop.show([false, false, false, true]);
    desktop.click_header("DOI");
    desktop.expect_order(&["a", "c", "b", "d"]);
}

/// 首次点击添加时间会反转默认降序。
#[test]
fn clicking_added_reverses_default_newest_first_order() {
    let mut desktop = Desktop::open();
    desktop.show([false, true, false, false]);
    desktop.expect_order(&["c", "b", "a", "d"]);
    desktop.click_header("添加时间");
    desktop.expect_order(&["a", "b", "c", "d"]);
    desktop.click_header("添加时间");
    desktop.expect_order(&["c", "b", "a", "d"]);
}

/// 检索变更恢复相关度并保留显式排序。
#[test]
fn changing_search_restores_relevance_and_retains_column_order() {
    let mut desktop = Desktop::open();
    desktop.click_header("标题");
    desktop.expect_order(&["b", "d", "c", "a"]);
    desktop.search("Signal");
    desktop.expect_order(&["a", "b", "d", "c"]);
    desktop.show([false, false, false, true]);
    desktop.click_header("DOI");
    desktop.expect_order(&["a", "c", "b", "d"]);
    desktop.click_header("DOI");
    desktop.expect_order(&["b", "c", "a", "d"]);
    desktop.search("Evidence");
    desktop.expect_order(&["a", "b", "c", "d"]);
    desktop.click_header("DOI");
    desktop.expect_order(&["a", "c", "b", "d"]);
    desktop.app.state.dispatch(UiAction::ClearAllFilters);
    desktop.expect_order(&["a", "c", "b", "d"]);
    assert!(!desktop.app.state.view.search_sort_override);
    desktop.search("Signal");
    desktop.expect_order(&["a", "c", "b", "d"]);
    desktop.search("title:Secondary");
    desktop.expect_order(&["c", "b", "d"]);
    desktop.search("");
    desktop.expect_order(&["a", "c", "b", "d"]);
}

/// 检查每种显隐组合的表头与真实字段。
#[test]
fn every_visible_combination_sorts_its_actual_columns() {
    let mut desktop = Desktop::open();
    let ascending = [["b", "a", "c", "d"], ["a", "b", "c", "d"], ["b", "a", "c", "d"], ["b", "c", "a", "d"]];
    let descending = [["c", "a", "b", "d"], ["c", "b", "a", "d"], ["a", "c", "b", "d"], ["a", "c", "b", "d"]];
    for mask in 1_u8..16 {
        let shown = std::array::from_fn(|i| mask & (1 << i) != 0);
        let labels = if mask % 2 == 0 {
            desktop.set_language(UiLanguage::EnUs);
            ["Tags", "Added", "Modified", "DOI"]
        } else {
            desktop.set_language(UiLanguage::ZhCn);
            ["标签", "添加时间", "修改时间", "DOI"]
        };
        desktop.show(shown);
        for (i, label) in labels.iter().enumerate().filter(|(i, _)| shown[*i]) {
            desktop.click_header(label);
            let first_up = desktop.order() == ascending[i];
            if !first_up { desktop.expect_order(&descending[i]); }
            desktop.click_header(label);
            desktop.expect_order(if first_up { &descending[i] } else { &ascending[i] });
        }
    }
}

/// 隐藏已排序的列不会错用另一个字段。
#[test]
fn hidden_sort_key_survives_visibility_changes() {
    let mut desktop = Desktop::open();
    desktop.show([true; 4]);
    desktop.click_header("修改时间");
    desktop.expect_order(&["a", "c", "b", "d"]);
    desktop.show([false, false, false, true]);
    desktop.expect_order(&["a", "c", "b", "d"]);
    desktop.click_header("DOI");
    desktop.click_header("DOI");
    desktop.expect_order(&["b", "c", "a", "d"]);
    desktop.show([false, true, false, false]);
    desktop.expect_order(&["b", "c", "a", "d"]);
    desktop.click_header("添加时间");
    desktop.expect_order(&["c", "b", "a", "d"]);
    desktop.show([false; 4]);
    desktop.click_header("标题");
    desktop.expect_order(&["b", "d", "c", "a"]);
}

/// 全文排序按实际命中页数恢复优先级。
#[test]
fn new_fulltext_search_restores_hit_count_order() {
    let mut desktop = Desktop::open();
    let store = FulltextStore::open_library(desktop.root.path()).unwrap();
    for (id, page_count) in [("a", 2), ("b", 1), ("c", 1)] {
        store.put(&FulltextEntry {
            paper_id: id.into(), attachment_id: format!("att_{id}"), fingerprint: String::new(),
            method: "extract".into(), pages: vec!["BodySignal BodyEvidence".into(); page_count], updated_at: 1,
        }).unwrap();
    }
    desktop.show([false, false, false, true]);
    desktop.click_header("DOI");
    desktop.click_header("DOI");
    desktop.app.state.dispatch(UiAction::ToggleFulltextSearch);
    desktop.search("BodySignal");
    desktop.expect_order(&["a", "b", "c"]);
    desktop.click_header("DOI");
    desktop.click_header("DOI");
    desktop.expect_order(&["b", "c", "a"]);
    desktop.search("BodyEvidence");
    desktop.expect_order(&["a", "b", "c"]);
    desktop.app.state.dispatch(UiAction::ClearAllFilters);
    desktop.expect_order(&["b", "c", "a", "d"]);
}
