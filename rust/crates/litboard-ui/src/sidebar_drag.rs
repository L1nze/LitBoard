//! 侧栏内部文献及目录拖放落点。

use crate::state::{UiAction, UiViewState};
use crate::state_actions::{FolderDropMode, SelectionAction};
use crate::state_types::FolderItemView;
use crate::{DragFolder, DragPaper};
use cpui::{Response, Ui};
use std::time::Duration;

/// 接收拖到标题或底部空区的文件夹，移回根目录末尾。
pub(super) fn handle_root_folder_drop(
    ui: &mut Ui<'_>,
    resp: &Response,
    actions: &mut Vec<UiAction>,
) -> bool {
    let (hovered, dropped) = {
        let mut drop = ui.drop_target::<DragFolder>(resp);
        (drop.hovered(), drop.drop())
    };
    if let Some(drag) = dropped {
        actions.push(UiAction::Selection(SelectionAction::MoveFolders {
            source_ids: drag.folder_ids,
            target_id: None,
            mode: FolderDropMode::RootEnd,
        }));
        return false;
    }
    hovered
}

/// 接收行上的文献或目录并返回预览区。
pub(super) fn attach_folder_drop_targets(
    ui: &mut Ui<'_>,
    resp: &Response,
    folders: &[FolderItemView],
    folder: &FolderItemView,
    actions: &mut Vec<UiAction>,
) -> Option<FolderDropMode> {
    let paper = attach_paper_drop(ui, resp, folder, actions);
    match folder_drop(ui, resp, folders, &folder.id) {
        Some((mode, Some(drag))) => {
            actions.push(UiAction::Selection(SelectionAction::MoveFolders {
                source_ids: drag.folder_ids, target_id: Some(folder.id.clone()), mode,
            }));
            None
        }
        Some((mode, None)) => Some(mode),
        None => paper.then_some(FolderDropMode::Inside),
    }
}

/// 在有效嵌套区停留六百毫秒后展开。
pub(super) fn expand_after_hover(ui: &mut Ui<'_>, state: &mut UiViewState, id: &str, hovering: bool) {
    let threshold = Duration::from_millis(600);
    let now = ui.elapsed();
    let start = ui.local_mut(("folder-expand-hover", id), || None::<Duration>, |start| {
        if hovering { Some(*start.get_or_insert(now)) } else { *start = None; None }
    });
    if let Some(start) = start {
        let remaining = threshold.saturating_sub(now.saturating_sub(start));
        if remaining.is_zero() {
            state.expanded_folders.insert(id.to_owned());
            ui.request_repaint();
        } else {
            ui.request_repaint_after(remaining);
        }
    }
}

/// 读取落区及拖放结果，保存当前行的滞回状态。
fn folder_drop(
    ui: &mut Ui<'_>,
    resp: &Response,
    folders: &[FolderItemView],
    id: &str,
) -> Option<(FolderDropMode, Option<DragFolder>)> {
    let key = ("folder-drop-zone", id);
    let prev = ui.local(key, || None::<FolderDropMode>);
    let result = {
        let mut target = ui.drop_target::<DragFolder>(resp);
        let allowed = target.payload().is_some_and(|drag| {
            !drag.folder_ids.iter().any(|source| is_self_or_descendant(folders, source, id))
        });
        target.pointer_relative().filter(|_| allowed)
            .map(|(_, y)| (drop_mode(y, prev, resp.rect().h), target.drop()))
    };
    let remembered = result.as_ref().and_then(|(mode, drag)| drag.is_none().then_some(*mode));
    ui.local_mut(
        key,
        || None::<FolderDropMode>,
        |stored| *stored = remembered,
    );
    result
}

/// 文献载荷固定来源目录，Shift 仅移动该单一来源的归属。
fn attach_paper_drop(
    ui: &mut Ui<'_>,
    resp: &Response,
    folder: &FolderItemView,
    actions: &mut Vec<UiAction>,
) -> bool {
    let (hovered, dropped) = {
        let mut target = ui.drop_target::<DragPaper>(resp);
        (target.hovered(), target.drop())
    };
    if let Some(drag) = dropped {
        let remove_from = ui.input().shift.then_some(drag.source_folder).flatten();
        actions.push(UiAction::Selection(SelectionAction::DropPapersToFolder {
            ids: drag.paper_ids,
            folder: folder.id.clone(),
            remove_from,
        }));
        return false;
    }
    hovered
}

/// 对齐旧版四分位落区，保留同一行两像素的边界容差。
fn drop_mode(ratio: f32, previous: Option<FolderDropMode>, row_height: f32) -> FolderDropMode {
    let slack = (2.0 / row_height.max(1.0)).min(0.1);
    let (mut top, mut bottom) = (0.25, 0.75);
    match previous {
        Some(FolderDropMode::Before) => top += slack,
        Some(FolderDropMode::After) => bottom -= slack,
        Some(FolderDropMode::Inside) => {
            top -= slack;
            bottom += slack;
        }
        _ => {}
    }
    if ratio < top {
        FolderDropMode::Before
    } else if ratio > bottom {
        FolderDropMode::After
    } else {
        FolderDropMode::Inside
    }
}

/// 检测 `candidate_id` 是否等于 `source_id` 或位于其后代子树中（防止循环嵌套）。
pub(super) fn is_self_or_descendant(
    folders: &[FolderItemView],
    source_id: &str,
    candidate_id: &str,
) -> bool {
    let (mut cur, mut hops) = (candidate_id, 0usize);
    while !cur.is_empty() && hops <= folders.len() {
        if cur == source_id {
            return true;
        }
        cur = folders
            .iter()
            .find(|f| f.id == cur)
            .map(|f| f.parent_id.as_str())
            .unwrap_or("");
        hops += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{FolderDropMode::*, drop_mode};
    /// 验证三区四分位阈值及滞回边界。
    #[test]
    fn legacy_zone_hysteresis() {
        for (ratio, prev, expected) in [
            (0.24, None, Before),
            (0.25, None, Inside),
            (0.75, None, Inside),
            (0.76, None, After),
            (0.28, Some(Before), Before),
            (0.22, Some(Inside), Inside),
            (0.72, Some(After), After),
            (0.78, Some(Inside), Inside),
            (0.5, Some(After), Inside),
            (0.9, Some(Inside), After),
        ] {
            assert_eq!(drop_mode(ratio, prev, 32.0), expected);
        }
    }
}
