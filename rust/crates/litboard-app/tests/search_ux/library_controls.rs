//! 验证文献库检索菜单和空态。

use super::*;

/// 检索菜单点击一次即可打开每种帮助。
#[test]
fn search_tools_open_from_the_menu() {
    let mut board = Desktop::sample();
    board.button("检索工具");
    board.button("按引用键检索");
    assert!(board.app.state.view.gov.bibkey_search_open);
    board.key(Key::Escape);
    board.button("检索工具");
    board.button("检索语法");
    assert!(board.app.state.view.search_help_open);
    board.key(Key::Escape);
    board.button("检索工具");
    board.button("键盘快捷键");
    assert!(board.app.state.view.gov.shortcuts_open);
    board.key(Key::Escape);
    board.button("检索工具");
    board.button("全选当前筛选文献");
    assert_eq!(board.app.state.view.gov.checked_ids.len(), 3);
}

/// 旧选区仍存在时也可选择当前检索结果。
#[test]
fn search_tools_select_matching_rows_with_previous_selection() {
    let mut board = Desktop::sample();
    board.app.state.dispatch(UiAction::Governance(litboard_ui::GovAction::SelectAllVisible));
    board.app.state.dispatch(UiAction::SearchChanged("title:Alpha".into()));
    board.render();
    board.button("检索工具");
    board.button("全选当前筛选文献");
    let checked = &board.app.state.view.gov.checked_ids;
    assert_eq!(checked.iter().map(|id| id.as_str()).collect::<Vec<_>>(), ["a"]);
    board.button("检索工具");
    board.button("清空选择");
    assert!(board.app.state.view.gov.checked_ids.is_empty());
}

/// 区分空目录、筛选无匹配和空的批注视图。
#[test]
fn empty_views_explain_the_current_scope() {
    let mut board = Desktop::sample();
    board.app.state.dispatch(UiAction::SelectFolder(Some("empty".into())));
    board.render();
    board.rect("此文件夹暂无文献");
    board.rect("导入文献文件");
    board.app.state.dispatch(UiAction::SearchChanged("unmatched".into()));
    board.render();
    board.rect("未找到匹配的文献");
    board.button("清除全部筛选");
    assert!(board.app.state.view.search_query.is_empty());
    board.app.state.dispatch(UiAction::SetResultView(ResultViewMode::Annotations));
    board.render();
    let empty = board.rect("暂无批注");
    assert!(empty.width() > 30.0 && empty.height() > 10.0, "{empty:?}");
}

/// 缺失字段菜单在不同栏宽下各自打开与关闭。
#[test]
fn metadata_and_search_menus_have_independent_focus() {
    let mut wide = Desktop::sample();
    check_metadata_menu(&mut wide, "缺失字段", "缺 DOI 3", "检索工具", "检索语法");
    let mut narrow = Desktop::sample();
    narrow.target = Offscreen::new(1120., 640., 1.).unwrap();
    narrow.app.state.dispatch(UiAction::SetLanguage(litboard_ui::UiLanguage::EnUs));
    narrow.render();
    let label = format!("Metadata {}%", narrow.app.state.view.stats.metadata_completeness_pct);
    check_metadata_menu(&mut narrow, &label, "No DOI 3", "Search tools", "Search syntax");
}

/// 逐个点击实际菜单并检查 Esc 和检索动作。
fn check_metadata_menu(board: &mut Desktop, metadata: &str, field: &str, tools: &str, syntax: &str) {
    board.button(metadata);
    board.rect(field);
    board.key(Key::Escape);
    assert!(!menu_item_visible(board, field));
    board.button(tools);
    board.rect(syntax);
    assert!(!menu_item_visible(board, field));
    board.key(Key::Escape);
    assert!(!menu_item_visible(board, syntax));
    board.button(metadata);
    board.button(field);
    assert_eq!(board.app.state.view.search_query, "missing:doi");
    assert!(!menu_item_visible(board, syntax));
}

/// 查询当前无障碍树中已展开的菜单项。
fn menu_item_visible(board: &Desktop, label: &str) -> bool {
    board.ctx.accessibility().nodes.iter().any(|(_, node)| {
        node.role() == cpui::accesskit::Role::MenuItem && node.label() == Some(label)
    })
}
