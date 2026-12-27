//! 使用 LitBoard 标志和常用命令填充无标签的窗格。

use crate::{UiAction, UiPalette, UiViewState, WorkspaceAction};
use cpui::{Align, Bitmap, IconName, Ui};
use std::sync::OnceLock;

/// 居中呈现标志及工作区入口。
pub(super) fn render(ui: &mut Ui<'_>, state: &UiViewState, palette: &UiPalette, actions: &mut Vec<UiAction>) {
    let width = (ui.available_width() - 24.0).clamp(0.0, 344.0);
    let height = ui.window_size().1;
    let compact = height < 560.0;
    let mark_width = ((height - 245.0) * 0.35).clamp(0.0, 104.0).min(width * 0.55);
    let can_reopen = state.workspace.can_reopen() || state.workspace_has_closed_window;
    let dark = ui.theme().is_dark();
    ui.column().fill().center().overflow_hidden().children(|ui| {
        ui.column().w(width).items_center().gap(if compact { 10 } else { 19 }).children(|ui| {
            if mark_width >= 48.0 && let Some(mark) = silhouette(dark) {
                let (w, h) = mark.size();
                ui.image(mark).size(mark_width, mark_width * h as f32 / w as f32);
            }
            let key_width = 288.0 + f32::from(state.settings.font_scale_pct.saturating_sub(100)) * 2.0;
            render_commands(ui, palette, can_reopen, width >= key_width, actions);
            ui.text(palette.t("将文件或文件夹拖到这里导入", "Drop files or folders here to import"))
                .text_sm().text_align(Align::Center).w_fill().text_color(palette.text_secondary);
        });
    });
}

/// 显示新建、导入与可用的恢复命令。
fn render_commands(ui: &mut Ui<'_>, palette: &UiPalette, can_reopen: bool, keys_visible: bool, actions: &mut Vec<UiAction>) {
    let commands = [
        (IconName::Plus, palette.t("新建文献库标签页", "New library tab"), &["Ctrl", "T"][..], UiAction::Workspace(WorkspaceAction::NewLibrary)),
        (IconName::FileOpen, palette.t("导入文件", "Import files"), &["Ctrl", "O"][..], UiAction::RequestImportDialog),
        (IconName::FolderOpen, palette.t("导入文件夹", "Import folder"), &[][..], UiAction::RequestImportFolderDialog),
    ];
    ui.column().w_fill().gap(3).children(|ui| {
        for (index, (icon, label, keys, action)) in commands.into_iter().enumerate() {
            if render_command(ui, palette, icon, label, keys, keys_visible, index == 0) { actions.push(action); }
        }
        if can_reopen {
            let label = palette.t("恢复已关闭的标签页或窗口", "Reopen closed tab or window");
            if render_command(ui, palette, IconName::RotateCcw, label, &["Ctrl", "Shift", "T"], keys_visible, false) {
                actions.push(UiAction::Workspace(WorkspaceAction::ReopenClosed));
            }
        }
    });
}

/// 绘制可聚焦命令和低对比按键提示。
fn render_command(ui: &mut Ui<'_>, palette: &UiPalette, icon: IconName, label: &str, keys: &[&str], keys_visible: bool, primary: bool) -> bool {
    ui.row().w_fill().items_center().gap(6).children(|ui| {
        let button = ui.button(label).icon(icon).small();
        let button = if primary { button.primary() } else { button.ghost() };
        let activated = if !keys_visible && !keys.is_empty() { button.tooltip(keys.join("+")).clicked() }
            else { button.clicked() };
        if keys_visible {
            ui.spacer();
            for key in keys {
                ui.row().px(5).py(2).rounded(4).bg(palette.surface_2).children(|ui| {
                    ui.text(key).text_size(11).text_color(palette.text_secondary);
                });
            }
        }
        activated
    })
}

/// 按界面明暗缓存两种单色标志。
fn silhouette(dark: bool) -> Option<&'static Bitmap> {
    static LIGHT: OnceLock<Option<Bitmap>> = OnceLock::new();
    static DARK: OnceLock<Option<Bitmap>> = OnceLock::new();
    let (cache, tone, alpha) = if dark { (&DARK, 242, 54) } else { (&LIGHT, 21, 48) };
    cache.get_or_init(|| make_silhouette(tone, alpha)).as_ref()
}

/// 从现有应用图标提取白色字标，滤除蓝底。
fn make_silhouette(tone: u8, alpha: u8) -> Option<Bitmap> {
    let icon = Bitmap::from_png(include_bytes!("../../../../build/icon-256.png")).ok()?;
    let (width, _) = icon.size();
    // 白色字标的边缘带少量蓝色，用红蓝差保留平滑边缘。
    let rgba: Vec<_> = (44..214).flat_map(|y| (46..216).map(move |x| (y * width + x) as usize * 4))
        .flat_map(|index| {
            let [red, _, blue, opacity]: [u8; 4] = icon.rgba()[index..index + 4].try_into().expect("RGBA pixel");
            let white = red.saturating_sub(blue.saturating_sub(red).saturating_mul(2));
            let mask = u32::from(white.saturating_sub(28)).min(210);
            let opacity = (mask * u32::from(opacity) * u32::from(alpha) / (210 * 255)) as u8;
            [tone, tone, tone, opacity]
        }).collect();
    Bitmap::from_rgba(170, 170, rgba)
}
