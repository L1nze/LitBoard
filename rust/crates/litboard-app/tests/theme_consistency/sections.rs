//! 通过离屏点击验证详情分组的折叠、空间和记忆。

use super::{Desktop, Rect, Role, ThemePreset, UiLanguage, detail_window};
use std::collections::BTreeSet;
use std::path::Path;

const SECTIONS: [(&str, &str); 7] = [
    ("info", "文献信息"),
    ("attachments", "附件与阅读"),
    ("tags", "标签"),
    ("folders", "所在文件夹"),
    ("related", "相关文献"),
    ("abstract", "摘要"),
    ("notes", "阅读笔记"),
];

impl Desktop {
    /// 点击左侧箭头或分组标题的文字区域。
    fn click_section(&mut self, title: &str, arrow: bool) {
        let expanded = self.section_expanded(title);
        let bounds = self.detail_bounds(title, true);
        let x = if arrow { bounds.x0 + 13.0 } else { bounds.x0 + 30.0 };
        assert!(x < bounds.x1, "missing section target: {title}, {bounds:?}");
        self.click(Rect::new(x - 0.5, bounds.y0, x + 0.5, bounds.y1));
        assert_eq!(self.section_expanded(title), !expanded, "{title} disclosure did not change");
    }

    /// 读取分组按钮的可访问展开状态。
    fn section_expanded(&self, title: &str) -> bool {
        self.ctx.accessibility().nodes.iter().map(|(_, node)| node)
            .filter(|node| node.role() == Role::Button && node.label() == Some(title))
            .find_map(|node| node.is_expanded()).unwrap_or_else(|| panic!("missing disclosure button: {title}"))
    }

    /// 返回当前窗口折叠分组的稳定键。
    fn folded(&self) -> &BTreeSet<String> {
        &self.app.inner.state.view.collapsed_detail_sections
    }

    /// 判断文献详情的指定操作是否仍在布局中。
    fn has_detail(&self, text: &str) -> bool {
        self.ctx.accessibility().nodes.iter().map(|(_, node)| node).any(|node| {
            [node.value(), node.label(), node.description()].into_iter().flatten().any(|label| label == text)
                && node.bounds().is_some_and(|rect| rect.x0 > f64::from(self.size.0) / 2.0)
        })
    }
}

/// 折叠正文让下面的附件上移，且两组能各自恢复。
#[test]
fn chinese_sections_collapse_independently_and_release_space() {
    let (_dir, mut desk) = detail_window(
        ThemePreset::EverforestLight, UiLanguage::ZhCn, 100, (1600.0, 900.0), false,
    );
    assert!(desk.folded().is_empty());
    assert!(desk.has_detail("复制 DOI"));
    let expanded = desk.detail_bounds("附件与阅读", true);
    desk.capture("detail-all-expanded-zh");
    desk.click_section("文献信息", true);
    assert_eq!(desk.folded(), &BTreeSet::from(["info".to_owned()]));
    assert!(!desk.has_detail("复制 DOI"));
    assert!(desk.has_detail("复制标题"));
    let folded = desk.detail_bounds("附件与阅读", true);
    assert!(folded.y0 + 32.0 < expanded.y0, "{folded:?} did not move up from {expanded:?}");
    desk.click_section("标签", false);
    assert_eq!(desk.folded(), &BTreeSet::from(["info".to_owned(), "tags".to_owned()]));
    desk.capture("detail-partially-folded-zh");
    desk.click_section("标签", true);
    assert_eq!(desk.folded(), &BTreeSet::from(["info".to_owned()]));
    desk.click_section("文献信息", false);
    assert!(desk.folded().is_empty());
    assert!(desk.has_detail("复制 DOI"));
}

/// 七个分组的折叠状态随窗口保存并跨文献恢复。
#[test]
fn collapsed_sections_persist_after_selecting_another_paper_and_reopening() {
    let (dir, mut desk) = detail_window(
        ThemePreset::EverforestLight, UiLanguage::ZhCn, 100, (1600.0, 900.0), false,
    );
    let expected: BTreeSet<_> = SECTIONS.iter().map(|(key, _)| (*key).to_owned()).collect();
    for (_, title) in SECTIONS { desk.click_section(title, false); }
    assert_eq!(desk.folded(), &expected);
    select_different_paper(&mut desk);
    assert_eq!(desk.folded(), &expected);
    assert!(!desk.has_detail("复制 DOI"));
    assert_eq!(stored_sections(dir.path()), expected);
    drop(desk);
    let mut reopened = Desktop::open(dir.path(), false);
    assert_eq!(reopened.folded(), &expected);
    reopened.click_section("文献信息", false);
    assert!(reopened.has_detail("复制 DOI"));
    let remaining: BTreeSet<_> = expected.into_iter().filter(|key| key != "info").collect();
    assert_eq!(reopened.folded(), &remaining);
    assert_eq!(stored_sections(dir.path()), remaining);
}

/// 实际点击表格中的另一篇合成文献。
fn select_different_paper(desk: &mut Desktop) {
    let view = &desk.app.inner.state.view;
    let current = &view.selected_paper().unwrap().id;
    let next = view.visible_papers.iter().find(|paper| &paper.id != current).unwrap();
    let id = next.id.clone();
    desk.click(desk.bounds(&next.title));
    assert_eq!(desk.app.inner.state.view.selected_paper().unwrap().id, id);
}

/// 从已写入的设置读取窗口折叠状态。
fn stored_sections(dir: &Path) -> BTreeSet<String> {
    let raw = std::fs::read(dir.join("settings.json")).unwrap();
    let config: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    serde_json::from_value(config["layout"]["collapsedDetailSections"].clone()).unwrap()
}

/// 英文窄栏的摘要复制按钮不切换分组。
#[test]
fn narrow_english_detail_actions_do_not_toggle_their_sections() {
    let (_dir, mut desk) = detail_window(
        ThemePreset::EverforestLight, UiLanguage::EnUs, 125, (1120.0, 820.0), true,
    );
    desk.click_section("Information", true);
    assert_eq!(desk.folded(), &BTreeSet::from(["info".to_owned()]));
    let copy = desk.detail_bounds("Copy abstract", true);
    let abstract_text = desk.app.inner.state.view.selected_paper().unwrap().abstract_text.clone();
    assert_eq!(desk.click_capture(copy).as_deref(), Some(abstract_text.as_str()));
    assert_eq!(desk.folded(), &BTreeSet::from(["info".to_owned()]));
    desk.click_section("Abstract", false);
    assert_eq!(desk.folded(), &BTreeSet::from(["abstract".to_owned(), "info".to_owned()]));
    assert_eq!(desk.click_capture(desk.detail_bounds("Copy abstract", true)).as_deref(), Some(abstract_text.as_str()));
    assert_eq!(desk.folded(), &BTreeSet::from(["abstract".to_owned(), "info".to_owned()]));
    desk.click_section("Abstract", true);
    assert_eq!(desk.folded(), &BTreeSet::from(["info".to_owned()]));
}

/// 在此前滚至下部时选新文献，仍可立即查看题名。
#[test]
fn selecting_another_paper_reveals_its_title() {
    let (_dir, mut desk) = detail_window(
        ThemePreset::EverforestLight, UiLanguage::ZhCn, 100, (1280.0, 720.0), true,
    );
    desk.scroll_detail_down();
    desk.detail_bounds("阅读笔记", true);
    select_different_paper(&mut desk);
    let title = desk.app.inner.state.view.selected_paper().unwrap().title.clone();
    let copy = desk.detail_bounds("复制标题", true);
    assert!(copy.y0 < 135.0);
    assert_eq!(desk.click_capture(copy).as_deref(), Some(title.as_str()));
}
