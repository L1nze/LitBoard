//! 用合成文献和离屏坐标检查窄窗三栏操作。
#![forbid(unsafe_code)]

use cpui::accesskit::{Node, Rect, Role};
use cpui::{Appearance, Context, Offscreen};
use litboard_app::LitBoardApp;
use litboard_ui::{RightPanelTab, ThemePreset, UiAction, UiLanguage, UiPalette, install_translations, litboard_light_theme, theme_for_preset};

struct Desktop {
    app: LitBoardApp,
    ctx: Context,
    target: Offscreen,
    size: (f32, f32),
}

impl Desktop {
    /// 用指定窗口和字号构造离屏工作区。
    fn open(size: (f32, f32), scale: u16, lang: UiLanguage, count: usize) -> Self {
        install_translations();
        let mut app = LitBoardApp::with_synthetic_count(count);
        let view = &mut app.state.view;
        view.language = lang;
        view.settings.language_id = lang.tag().into();
        view.settings.font_scale_pct = scale;
        view.right_panel = RightPanelTab::AiAssistant;
        let ctx = Context::new(litboard_light_theme());
        let target = Offscreen::new(size.0, size.1, 1.0).unwrap();
        let mut desk = Self { app, ctx, target, size };
        desk.render();
        desk
    }

    /// 推进离屏布局和动画。
    fn render(&mut self) {
        let start = self.ctx.input.time.unwrap_or_else(std::time::Instant::now);
        for i in 1..=3 {
            self.ctx.input.time = Some(start + std::time::Duration::from_millis(i * 400));
            self.ctx.frame(&mut self.target, &mut self.app);
        }
    }

    /// 找到标签对应的控件边界。
    fn control(&self, role: Role, label: &str) -> Rect {
        self.bounds(label, |n| n.role() == role && n.label() == Some(label))
    }

    /// 按控件属性查找其边界。
    fn bounds(&self, label: &str, matches: impl Fn(&Node) -> bool) -> Rect {
        self.ctx.accessibility().nodes.iter().map(|(_, n)| n).filter(|n| matches(n))
            .find_map(Node::bounds).unwrap_or_else(|| panic!("missing {label} at {:?}", self.size))
    }

    /// 更换窗口大小后保留同一应用状态。
    fn resize(&mut self, size: (f32, f32)) {
        self.size = size;
        self.target = Offscreen::new(size.0, size.1, 1.0).unwrap();
        self.render();
    }

    /// 按需保存离屏截图作为布局证据。
    fn capture(&self, label: &str) {
        let Some(folder) = std::env::var_os("LITBOARD_WORKSPACE_LAYOUT_SHOTS") else { return; };
        let folder = std::path::PathBuf::from(folder);
        std::fs::create_dir_all(&folder).unwrap();
        let snap = self.target.snapshot();
        let file = std::fs::File::create(folder.join(format!("{label}.png"))).unwrap();
        let mut encoder = png::Encoder::new(file, snap.width, snap.height);
        encoder.set_color(png::ColorType::Rgba);
        let pixels: Vec<_> = snap.pixels.iter().flat_map(|p| [(*p >> 16) as u8, (*p >> 8) as u8, *p as u8, (*p >> 24) as u8]).collect();
        encoder.write_header().unwrap().write_image_data(&pixels).unwrap();
    }

    /// 按控件中心模拟完整鼠标点击。
    fn click(&mut self, rect: Rect) {
        self.ctx.input.pointer = Some((((rect.x0 + rect.x1) / 2.0) as f32, ((rect.y0 + rect.y1) / 2.0) as f32));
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

    /// 检查控件完整落在窗口内。
    fn visible(&self, label: &str, rect: Rect) {
        assert!(rect.x0 >= 0.0 && rect.y0 >= 0.0 && rect.x1 <= f64::from(self.size.0)
            && rect.y1 <= f64::from(self.size.1) && rect.width() > 0.0 && rect.height() > 0.0,
            "{label} at {rect:?} outside {:?}", self.size);
    }
}

/// 最小合法窗口完整容纳助手与右图标轨。
#[test]
fn minimum_window_keeps_ai_controls_in_bounds() {
    let mut desk = Desktop::open((1120.0, 640.0), 125, UiLanguage::EnUs, 12);
    for label in ["Details", "AI assistant", "Notes", "History", "New chat", "Send", "Semantic"] {
        desk.visible(label, desk.control(Role::Button, label));
    }
    desk.click(desk.control(Role::Button, "History"));
    assert!(desk.app.state.view.agent.history_open);
    desk.visible("Send", desk.control(Role::Button, "Send"));
    desk.click(desk.control(Role::Button, "History"));
    assert!(!desk.app.state.view.agent.history_open);
    desk.click(desk.control(Role::Button, "Semantic"));
    assert!(desk.app.state.view.agent.semantic_next);
    let box_rect = desk.bounds("short composer prompt", |n| n.placeholder() == Some("Ask AI · Enter to send"));
    desk.visible("short composer prompt", box_rect);
    let notice = desk.bounds("No API key configured", |n| n.value() == Some("No API key configured"));
    let context = desk.bounds("Context", |n| n.value() == Some("Context"));
    assert!(notice.y0 > context.y1 && notice.y1 < box_rect.y0, "{notice:?} {context:?} {box_rect:?}");
    let count = desk.bounds("Showing 12 / 12", |n| n.value() == Some("Showing 12 / 12"));
    desk.visible("Showing 12 / 12", count);
    assert!(count.height() < 27.0 && count.width() > 98.0, "{count:?}");
    desk.capture("1120-125-en-assistant");
}

/// 检查双语空库和十二条文献的桌面尺寸矩阵。
#[test]
fn search_and_ai_controls_follow_actual_pane_width() {
    let sizes = [((1120., 640.), 100), ((1120., 640.), 125), ((1280., 720.), 100),
        ((1280., 820.), 125), ((1600., 900.), 100), ((1920., 1080.), 125)];
    for (size, scale) in sizes {
        for (lang, names) in [
            (UiLanguage::ZhCn, ["文献详情", "历史会话", "新建会话", "发送", "语义", "压缩", "搜索", "发表年份分布"]),
            (UiLanguage::EnUs, ["Details", "History", "New chat", "Send", "Semantic", "Compact", "Search", "Publications by year"]),
        ] {
            for count in [0, 12] {
                let desk = Desktop::open(size, scale, lang, count);
                check_three_panes(&desk, names, count > 0);
                if count == 12 {
                    desk.capture(&format!("{}x{}-{scale}-{}", size.0, size.1, lang.tag()));
                }
            }
        }
    }
}

/// 检查搜索栏与两侧按钮之间的边界。
fn check_three_panes(desk: &Desktop, names: [&str; 8], populated: bool) {
    let [detail, history, new_chat, send, semantic, compact, search, years] = names;
    let rail = desk.control(Role::Button, detail);
    let textarea = desk.bounds("composer", |n| n.role() == Role::MultilineTextInput);
    let search_box = desk.bounds(search, |n| n.role() == Role::TextInput && n.placeholder().is_some_and(|p| p.starts_with(search)));
    for label in [history, new_chat, send, semantic, compact] {
        let rect = desk.control(Role::Button, label);
        desk.visible(label, rect);
        assert!(rect.x0 >= textarea.x0 - 12.0 && rect.x1 < rail.x0, "{label} {rect:?} overlaps another pane");
    }
    for (label, rect) in [(detail, rail), (search, search_box), ("composer", textarea)] {
        desk.visible(label, rect);
    }
    assert!(search_box.x0 > 180.0 && search_box.width() >= 115.0 && search_box.x1 < textarea.x0, "{search_box:?}");
    assert!(textarea.x1 < rail.x0 && textarea.width() > 220.0, "{textarea:?}");
    if populated {
        let chart_title = desk.bounds(years, |n| n.value() == Some(years) || n.label() == Some(years));
        desk.visible(years, chart_title);
        assert!(chart_title.x1 < textarea.x0 && chart_title.width() > 85.0, "{chart_title:?}");
    } else {
        check_empty_library(desk, search_box, textarea);
    }
}

/// 空库显示主导入按钮且省去零值统计。
fn check_empty_library(desk: &Desktop, search_box: Rect, textarea: Rect) {
    let zh = desk.app.state.view.language == UiLanguage::ZhCn;
    let label = if zh { "导入文献文件" } else { "Import files" };
    let onboarding = desk.bounds(label, |n| n.role() == Role::Button && n.label() == Some(label)
        && n.bounds().is_some_and(|r| r.y0 > search_box.y1));
    desk.visible(label, onboarding);
    assert!(onboarding.x0 > search_box.x0 && onboarding.x1 < textarea.x0, "{onboarding:?}");
    assert!(!desk.ctx.accessibility().nodes.iter().any(|(_, n)| {
        matches!(n.value(), Some("字段齐全" | "Complete" | "发表年份分布" | "Publications by year"))
    }));
}

/// 以最大字号检查暗色窄栏与文献表首列。
#[test]
fn dark_library_at_maximum_zoom_keeps_search_and_title_usable() {
    let mut desk = Desktop::open((1120., 640.), 150, UiLanguage::EnUs, 12);
    desk.app.state.dispatch(UiAction::SetThemePreset(ThemePreset::ObsidianDark));
    desk.ctx.set_themes(litboard_light_theme(), theme_for_preset(ThemePreset::ObsidianDark));
    desk.ctx.set_appearance(Appearance::Dark);
    desk.render();
    check_dark_paint(&desk);
    let search = desk.bounds("Search papers", |n| n.placeholder() == Some("Search papers…"));
    let title = desk.control(Role::ColumnHeader, "Title");
    let table = desk.bounds("paper table", |n| n.role() == Role::Table);
    let first = desk.bounds("first paper status", |n| n.label() == Some("Reading")
        && n.bounds().is_some_and(|r| r.y0 > title.y1));
    for (label, rect) in [("Search papers", search), ("Title", title), ("Reading", first)] {
        desk.visible(label, rect);
    }
    assert!(search.width() >= 160.0 && title.width() >= 165.0 && title.x1 < table.x1);
    assert!(first.x0 >= title.x1 && first.x1 < table.x1, "{first:?}");
    desk.capture("1120x640-150-en-dark");
}

/// 检查暗色控件色板和实际绘制的窗口像素。
fn check_dark_paint(desk: &Desktop) {
    let dark = theme_for_preset(ThemePreset::ObsidianDark);
    let theme = desk.ctx.theme();
    assert!(theme.is_dark());
    assert_eq!(theme.foreground, dark.foreground);
    assert_eq!(theme.background, dark.background);
    let snapshot = desk.target.snapshot();
    let shell = UiPalette::for_preset(ThemePreset::ObsidianDark).shell_bg;
    let [r, g, b] = [shell.r, shell.g, shell.b].map(|channel| (channel * 255.0).round() as u32);
    assert_eq!(snapshot.pixels[(10 * snapshot.width + 700) as usize] & 0x00ff_ffff, (r << 16) | (g << 8) | b);
}

/// 高缩放附件入口与多选框各有独立落点。
#[test]
fn zoomed_attachment_and_check_controls_do_not_overlap() {
    for scale in [125, 150] {
        let mut desk = Desktop::open((1120., 640.), scale, UiLanguage::EnUs, 12);
        check_attachment_controls(&mut desk);
    }
}

/// 通过控件无障碍位置验证同一行的两个动作。
fn check_attachment_controls(desk: &mut Desktop) {
    let arrow = desk.control(Role::Button, "Toggle files");
    let y = (arrow.y0 + arrow.y1) / 2.0;
    let on_row = |n: &Node| n.bounds().is_some_and(|r| r.y0 <= y && y <= r.y1);
    let checkbox = desk.bounds("paper checkbox", |n| n.role() == Role::CheckBox && on_row(n));
    let icon = desk.bounds("paper PDF", |n| n.label() == Some("Local PDF") && on_row(n));
    assert!(checkbox.x1 < arrow.x0 && arrow.x1 < icon.x0, "{checkbox:?} {arrow:?} {icon:?}");
    desk.click(checkbox);
    let checked = desk.app.state.view.gov.checked_ids.clone();
    assert_eq!(checked.len(), 1);
    assert!(desk.app.state.view.expanded_paper_ids.is_empty());
    desk.click(desk.control(Role::Button, "Toggle files"));
    assert_eq!(desk.app.state.view.gov.checked_ids, checked);
    assert_eq!(desk.app.state.view.expanded_paper_ids, checked);
}

/// 折叠与恢复侧栏，窗口变化不覆盖偏好。
#[test]
fn narrow_window_does_not_replace_user_pane_widths() {
    let mut desk = Desktop::open((1600., 900.), 125, UiLanguage::EnUs, 12);
    desk.app.state.view.left_sidebar_width = 310.0;
    desk.app.state.view.right_sidebar_width = 450.0;
    desk.render();
    desk.resize((1120., 640.));
    desk.click(desk.control(Role::Button, "Hide right sidebar"));
    assert!(desk.app.state.view.right_sidebar_collapsed);
    desk.click(desk.control(Role::Button, "AI assistant"));
    assert!(!desk.app.state.view.right_sidebar_collapsed);
    desk.click(desk.control(Role::Button, "Hide library sidebar"));
    assert!(desk.app.state.view.left_sidebar_collapsed);
    desk.click(desk.control(Role::Button, "Show library sidebar"));
    assert!(!desk.app.state.view.left_sidebar_collapsed);
    desk.resize((1600., 900.));
    let view = &desk.app.state.view;
    assert_eq!((view.left_sidebar_width, view.right_sidebar_width), (310.0, 450.0));
}

/// 默认题名列响应侧栏宽度，手工值仍优先。
#[test]
fn paper_title_reflows_without_overwriting_column_preferences() {
    let mut desk = Desktop::open((1280., 820.), 100, UiLanguage::EnUs, 12);
    let title = |desktop: &Desktop| desktop.control(Role::ColumnHeader, "Title").width();
    let initial = title(&desk);
    desk.click(desk.control(Role::Button, "Hide right sidebar"));
    assert!(title(&desk) > initial + 25.0);
    desk.app.state.view.column_layout.widths.insert("title".into(), 280);
    desk.render();
    let manual = title(&desk);
    desk.click(desk.control(Role::Button, "AI assistant"));
    desk.resize((1120., 640.));
    assert!((title(&desk) - manual).abs() < 1.0);
    assert_eq!(desk.app.state.view.column_layout.widths.get("title"), Some(&280));
}

/// 核对详情、年份峰值与分区评分区域。
#[test]
fn detail_rail_year_peak_and_rank_have_room() {
    let mut desk = Desktop::open((1280., 820.), 100, UiLanguage::ZhCn, 12);
    let rail = desk.control(Role::Button, "文献详情");
    desk.click(rail);
    assert_eq!(desk.app.state.view.right_panel, RightPanelTab::Detail);
    let peak = desk.bounds("峰值", |n| n.value().is_some_and(|v| v.starts_with("峰值")));
    desk.visible("峰值", peak);
    assert!(peak.width() >= 58.0 && peak.x1 < desk.control(Role::Button, "编辑").x0, "{peak:?}");
    let divider = desk.bounds("right splitter", |n| n.role() == Role::Splitter && n.bounds().is_some_and(|r| r.x0 > 620.0));
    let rating = desk.control(Role::Button, "★");
    let rank = desk.bounds("JCR Q1", |n| n.value() == Some("JCR Q1") && n.bounds().is_some_and(|r| r.x0 > divider.x1));
    desk.visible("JCR Q1", rank);
    desk.visible("★", rating);
    assert!(rank.y1 < rating.y0 && rank.x0 > divider.x1 && rating.x0 > divider.x1
        && rank.x1 < rail.x0 && rating.x1 < rail.x0, "{rank:?} {rating:?} {rail:?}");
    desk.capture("1280x820-100-zh-detail");
    let table = desk.bounds("paper table", |n| n.role() == Role::Table);
    let table_rank = desk.bounds("visible table rank", |n| n.value() == Some("JCR Q1")
        && n.bounds().is_some_and(|r| r.x0 > peak.x0 && r.x1 < table.x1 && r.y0 > 400.0));
    desk.visible("table rank", table_rank);
}
