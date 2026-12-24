//! 用离屏鼠标事件验证目录拖动落区和预览。

use super::{Desktop, Fixture, children};
use cpui::Key;
use litboard_ui::{UiAction, UiPalette};
use std::time::{Duration, Instant};

impl Desktop {
    /// 推进一个具有确定时间的拖动帧。
    fn motion_frame(&mut self, millis: u64) {
        let time = self.ctx.input.time.unwrap_or_else(Instant::now);
        self.ctx.input.time = Some(time + Duration::from_millis(millis));
        self.frame();
    }

    /// 按住目录行并越过真实拖动距离。
    fn pick_up_folder(&mut self, label: &str) {
        let from = self.point(label);
        self.ctx.input.pointer = Some(from);
        self.ctx.input.pressed = true;
        self.ctx.input.down = true;
        self.motion_frame(12);
        self.ctx.input.pressed = false;
        self.ctx.input.pointer = Some((from.0 + 16.0, from.1));
        self.motion_frame(16);
    }

    /// 松开鼠标并等待落位或取消动画。
    fn release_folder(&mut self) {
        self.ctx.input.down = false;
        self.ctx.input.released = true;
        self.motion_frame(16);
        self.ctx.input.released = false;
        self.motion_frame(240);
        self.motion_frame(16);
    }

    /// 仅在指定运行中导出真实窗口画面。
    fn capture_folder_motion(&self, name: &str) {
        let Some(dir) = std::env::var_os("LITBOARD_FOLDER_MOTION_SHOTS") else { return };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let snap = self.target.snapshot();
        let file = std::fs::File::create(dir.join(format!("{name}.png"))).unwrap();
        let mut encoder = png::Encoder::new(file, snap.width, snap.height);
        encoder.set_color(png::ColorType::Rgba);
        let bytes: Vec<_> = snap.pixels.iter()
            .flat_map(|p| [(*p >> 16) as u8, (*p >> 8) as u8, *p as u8, (*p >> 24) as u8]).collect();
        encoder.write_header().unwrap().write_image_data(&bytes).unwrap();
    }

    /// 读取目录树当前可见的根行中心。
    fn folder_row_centers(&self) -> [f32; 3] {
        ["Folder A", "Folder B", "Folder C"].map(|title| self.point(title).1)
    }

    /// 旧版挡视线的提示文字应从布局中消失。
    fn assert_no_folder_drag_copy(&self) {
        let obsolete = ["插在此文件夹上方", "放入成为子文件夹", "插在此文件夹下方",
            "拖到此处移回根目录", "拖到标签栏打开，拖到目录树调整位置"];
        for (_, node) in &self.ctx.accessibility().nodes {
            for value in [node.value(), node.label(), node.description()].into_iter().flatten() {
                assert!(!obsolete.iter().any(|old| value.contains(old)), "拖动预览仍有提示文字：{value}");
            }
        }
    }

    /// 在文件夹行右半处统计插入提示的主题色像素。
    fn marker_pixels(&self, y: f32) -> usize {
        let palette = UiPalette::for_preset(self.app.state.view.theme_preset);
        let color = [palette.accent_text.r, palette.accent_text.g, palette.accent_text.b]
            .map(|channel| (channel * 255.0).round() as u8);
        let snap = self.target.snapshot();
        let row = y.round() as usize;
        (row - 5..=row + 5).map(|y| {
            (147..210).filter(|&x| pixel_near(snap.pixels[y * snap.width as usize + x], color)).count()
        }).sum()
    }

    /// 取出指针附近的空白区，方便核对没有跟手预览。
    fn empty_pointer_area(&self) -> Vec<u32> {
        let snap = self.target.snapshot();
        (490..590).flat_map(|y| {
            let start = y * snap.width as usize;
            snap.pixels[start + 450..start + 655].iter().copied()
        }).collect()
    }

    /// 读取标签右侧底色以区分整行高亮和普通悬停。
    fn folder_fill_at(&self, y: f32) -> u32 {
        let snap = self.target.snapshot();
        snap.pixels[y.round() as usize * snap.width as usize + 190]
    }

    /// 统计源目录名称中深色正文的像素。
    fn folder_label_ink(&self, title: &str) -> usize {
        let bounds = self.ctx.accessibility().nodes.iter().map(|(_, node)| node)
            .find(|node| node.value() == Some(title) || node.label() == Some(title))
            .and_then(|node| node.bounds()).expect("folder label bounds");
        let snap = self.target.snapshot();
        (bounds.y0 as usize..bounds.y1 as usize).map(|y| {
            let row = y * snap.width as usize;
            snap.pixels[row + bounds.x0 as usize..row + bounds.x1 as usize]
                .iter().filter(|&&p| ((p >> 16 & 255) + (p >> 8 & 255) + (p & 255)) < 330).count()
        }).sum()
    }
}

/// 判断像素是否接近主题强调色。
fn pixel_near(pixel: u32, color: [u8; 3]) -> bool {
    let actual = [(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8];
    actual.into_iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 10)
}

/// 上沿、中部与下沿有预览，并分别落到正确位置。
#[test]
fn folder_motion_three_real_drop_zones_preserve_row_spacing() {
    for (name, source, offset, roots, nested) in [
        ("before", "Folder C", -10.0, &["A", "C", "B"][..], &[][..]),
        ("inside", "Folder C", 0.0, &["A", "B"][..], &["C"][..]),
        ("after", "Folder A", 10.0, &["B", "A", "C"][..], &[][..]),
    ] {
        assert_folder_drop(name, source, offset, roots, nested);
    }
}

/// 拖入指定位置并核对落位、预览和撤销。
fn assert_folder_drop(name: &str, source: &str, offset: f32, roots: &[&str], nested: &[&str]) {
    let fixture = Fixture::new();
    let original = fixture.snapshot();
    let mut desk = Desktop::new(&fixture);
    let rows = desk.folder_row_centers();
    let (x, y) = desk.point("Folder B");
    desk.ctx.input.pointer = Some((x, y + offset));
    desk.motion_frame(200);
    let idle_fill = desk.folder_fill_at(y);
    desk.pick_up_folder(source);
    desk.ctx.input.pointer = Some((x, y + offset));
    desk.motion_frame(16);
    desk.motion_frame(200);
    desk.capture_folder_motion(&format!("zh-{name}-drag"));
    desk.assert_no_folder_drag_copy();
    assert_eq!(desk.folder_row_centers(), rows, "{name}: preview moved a row");
    assert_zone_preview(&desk, name, y, idle_fill);
    assert_eq!(fixture.snapshot(), original);
    desk.release_folder();
    let moved = fixture.snapshot();
    assert_eq!(children(&moved, ""), roots, "{name}");
    assert_eq!(children(&moved, "B"), nested, "{name}");
    assert_eq!(children(&moved, "A"), ["A1", "A2"]);
    desk.capture_folder_motion(&format!("zh-{name}-landed"));
    desk.app.state.dispatch(UiAction::Undo);
    assert_eq!(children(&fixture.snapshot(), ""), ["A", "B", "C"]);
}

/// 核对插入线位于对应边缘，嵌套显示整行底色。
fn assert_zone_preview(desk: &Desktop, zone: &str, row_y: f32, idle_fill: u32) {
    if zone == "inside" {
        assert_ne!(desk.folder_fill_at(row_y), idle_fill, "nesting has no whole-row highlight");
    } else {
        let edge = if zone == "before" { row_y - 14.0 } else { row_y + 14.0 };
        assert!(desk.marker_pixels(edge) > 28, "{zone} has no insertion line near y={edge}");
    }
}

/// 展开父目录的后插提示在最后一个后代之后。
#[test]
fn folder_motion_after_preview_tracks_expanded_subtree_and_escape_cancels() {
    let fixture = Fixture::new();
    let original = fixture.snapshot();
    let mut desk = Desktop::new(&fixture);
    desk.app.state.view.expanded_folders.insert("A".into());
    desk.render();
    let after_children = (desk.point("Folder A2").1 + desk.point("Folder B").1) / 2.0;
    let before_children = (desk.point("Folder A").1 + desk.point("Folder A1").1) / 2.0;
    let initial = desk.marker_pixels(after_children);
    let (x, y) = desk.point("Folder A");
    desk.pick_up_folder("Folder C");
    desk.ctx.input.pointer = Some((x, y + 10.0));
    desk.motion_frame(16);
    let entering = desk.marker_pixels(after_children);
    desk.capture_folder_motion("zh-after-expanded-entering");
    desk.motion_frame(210);
    desk.capture_folder_motion("zh-after-expanded-drag");
    let settled = desk.marker_pixels(after_children);
    assert!(settled > initial + 28, "missing after marker below visible children: {settled}");
    assert!(settled > entering + 28, "after marker did not fade in: {entering} -> {settled}");
    assert!(desk.marker_pixels(before_children) < 18, "after marker is drawn immediately below the parent");
    assert_eq!(fixture.snapshot(), original);
    desk.ctx.input.push_key(Key::Escape);
    desk.motion_frame(16);
    desk.release_folder();
    assert_eq!(fixture.snapshot(), original);
    assert_eq!(desk.marker_pixels(after_children), initial);
}

/// 拖动源行淡化，指针离开目录树后不出现跟手气泡。
#[test]
fn folder_motion_fades_source_without_a_pointer_preview() {
    let fixture = Fixture::new();
    let original = fixture.snapshot();
    let mut desk = Desktop::new(&fixture);
    let blank_point = Some((460.0, 505.0));
    desk.ctx.input.pointer = blank_point;
    desk.motion_frame(240);
    let blank_before = desk.empty_pointer_area();
    let normal_ink = desk.folder_label_ink("Folder C");
    desk.pick_up_folder("Folder C");
    desk.ctx.input.pointer = blank_point;
    desk.motion_frame(16);
    desk.motion_frame(210);
    let dragged_ink = desk.folder_label_ink("Folder C");
    assert!(dragged_ink < normal_ink, "drag source is not dimmed: {normal_ink} -> {dragged_ink}");
    assert!(desk.empty_pointer_area() == blank_before, "drag preview obscures the area near the pointer");
    desk.assert_no_folder_drag_copy();
    desk.ctx.input.push_key(Key::Escape);
    desk.motion_frame(16);
    desk.release_folder();
    assert_eq!(fixture.snapshot(), original);
}
