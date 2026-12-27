//! 验证侧栏与助手并开时仍可排序题名和横滚至评分。

use super::Desktop;
use cpui::accesskit::{Rect, Role};

/// 题名可点击排序，横滚后评分完整显示。
#[test]
fn title_is_legible_beside_the_assistant() {
    let mut desktop = Desktop::open(true);
    let papers = [desktop.pdf("A paper with a long title"), desktop.pdf("Another paper with details")];
    desktop.drop_at(&papers, Some((500., 500.)));
    let title = table_rect(&desktop, Role::ColumnHeader, Some("标题"));
    assert!(title.width() >= 150.0, "narrow title: {title:?}");
    sort_by_title(&mut desktop, title);
    let table = table_rect(&desktop, Role::Table, None);
    desktop.ctx.input.pointer = Some((((table.x0 + table.x1) * 0.5) as f32, (title.y1 + 10.0) as f32));
    for _ in 0..4 {
        desktop.ctx.input.scroll_x = 600.;
        desktop.ctx.frame(&mut desktop.target, &mut desktop.app);
    }
    desktop.ctx.input.scroll_x = 0.;
    desktop.render();
    let rating = table_rect(&desktop, Role::ColumnHeader, Some("评分"));
    assert!(rating.width() > 0.0 && rating.x0 >= table.x0 && rating.x1 <= table.x1,
        "rating outside table: {rating:?} {table:?}");
    assert!(rating.y0 >= table.y0 && (rating.y0 - title.y0).abs() <= 1.0 && rating.y1 <= title.y1 + 1.0,
        "rating outside header band: {rating:?} {title:?}");
}

/// 从真实的无障碍表格控件获取边界。
fn table_rect(desktop: &Desktop, role: Role, label: Option<&str>) -> Rect {
    desktop.ctx.accessibility().nodes.iter().filter_map(|(_, node)| {
        (node.role() == role && label.is_none_or(|label| node.label() == Some(label))).then(|| node.bounds()).flatten()
    }).next().unwrap_or_else(|| panic!("missing {role:?} {label:?}"))
}

/// 在题名表头的中心执行实际排序点击。
fn sort_by_title(desktop: &mut Desktop, title: Rect) {
    desktop.ctx.input.pointer = Some((((title.x0 + title.x1) * 0.5) as f32, ((title.y0 + title.y1) * 0.5) as f32));
    let previous = desktop.app.state.view.table_sort;
    desktop.ctx.input.pressed = true;
    desktop.ctx.input.down = true;
    desktop.ctx.frame(&mut desktop.target, &mut desktop.app);
    desktop.ctx.input.released = true;
    desktop.ctx.input.down = false;
    desktop.render();
    assert_ne!(desktop.app.state.view.table_sort, previous);
}
