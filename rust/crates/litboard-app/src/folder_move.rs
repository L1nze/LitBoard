//! 多目录拖动按整树顺序插入连续块，维护新旧同级组编号。

use super::{FolderDropMode, FolderSnapshot};
use std::collections::BTreeSet;

/// 在工作副本应用拖放，非法与无变化落点不产生写入。
pub(super) fn apply_move(
    folders: &mut [FolderSnapshot],
    source_ids: &[String],
    target: Option<&str>,
    mode: FolderDropMode,
    now: i64,
) -> Result<bool, &'static str> {
    let roots = ordered_roots(folders, source_ids);
    if roots.is_empty() {
        return Ok(false);
    }
    let parent = destination(folders, &roots, target, mode)?;
    if name_collision(folders, &roots, &parent) {
        return Err("目标位置已存在同名文件夹");
    }
    let old_parents: BTreeSet<_> = folders
        .iter()
        .filter(|f| roots.contains(&f.id) && f.parent_id != parent)
        .map(|f| f.parent_id.clone())
        .collect();
    let order = destination_order(folders, &roots, &parent, target, mode)?;
    let mut changed = apply_order(folders, &parent, &order, now);
    for old in old_parents {
        let order = sibling_ids(folders, &old, &[]);
        changed |= apply_order(folders, &old, &order, now);
    }
    Ok(changed)
}

/// 先从目标同级组移除源节点，再按前插/后插/末尾放置连续块。
fn destination_order(folders: &[FolderSnapshot], roots: &[String], parent: &str, target: Option<&str>, mode: FolderDropMode) -> Result<Vec<String>, &'static str> {
    let mut order = sibling_ids(folders, parent, roots);
    let index = match mode {
        FolderDropMode::Before | FolderDropMode::After => {
            let idx = order.iter().position(|id| Some(id.as_str()) == target).ok_or("目标文件夹已不存在")?;
            idx + usize::from(mode == FolderDropMode::After)
        }
        _ => order.len(),
    };
    order.splice(index..index, roots.iter().cloned());
    Ok(order)
}

/// 忽略无效 ID，剔除被选祖先的后代，保持整树展开时的顺序。
fn ordered_roots(folders: &[FolderSnapshot], source_ids: &[String]) -> Vec<String> {
    let selected: BTreeSet<_> = folders
        .iter()
        .filter(|f| f.deleted_at.is_none() && source_ids.contains(&f.id))
        .map(|f| f.id.clone())
        .collect();
    let roots: BTreeSet<_> = selected
        .iter()
        .filter(|id| {
            !selected
                .iter()
                .any(|other| other != *id && is_descendant(folders, other, id))
        })
        .cloned()
        .collect();
    let mut order = Vec::new();
    collect_roots(folders, "", &roots, &mut order);
    order
}

/// 递归按文件夹树顺序收集待拖动的根节点。
fn collect_roots(
    folders: &[FolderSnapshot],
    parent: &str,
    roots: &BTreeSet<String>,
    order: &mut Vec<String>,
) {
    for id in sibling_ids(folders, parent, &[]) {
        if roots.contains(&id) {
            order.push(id);
        } else {
            collect_roots(folders, &id, roots, order);
        }
    }
}

/// 沿父链检测自身和后代。
fn is_descendant(folders: &[FolderSnapshot], source: &str, candidate: &str) -> bool {
    let mut current = candidate;
    for _ in 0..=folders.len() {
        if current.is_empty() { break; }
        if current == source { return true; }
        current = folders.iter().find(|f| f.id == current).map_or("", |f| f.parent_id.as_str());
    }
    false
}

/// 确定拖放落点的父目录并拒绝移入自身或后代。
fn destination(
    folders: &[FolderSnapshot],
    roots: &[String],
    target: Option<&str>,
    mode: FolderDropMode,
) -> Result<String, &'static str> {
    if mode == FolderDropMode::RootEnd {
        return Ok(String::new());
    }
    let target = folders
        .iter()
        .find(|f| f.deleted_at.is_none() && Some(f.id.as_str()) == target)
        .ok_or("目标文件夹已不存在")?;
    if roots
        .iter()
        .any(|root| is_descendant(folders, root, &target.id))
    {
        return Err("不能将文件夹移入自身或子文件夹中");
    }
    Ok(if mode == FolderDropMode::Inside {
        target.id.clone()
    } else {
        target.parent_id.clone()
    })
}

/// 保留既有同级重排能力，拒绝跨父级移动引入同名碰撞。
fn name_collision(folders: &[FolderSnapshot], roots: &[String], parent: &str) -> bool {
    folders
        .iter()
        .filter(|f| roots.contains(&f.id) && f.parent_id != parent)
        .any(|source| {
            folders.iter().any(|other| {
                other.deleted_at.is_none()
                    && other.id != source.id
                    && (other.parent_id == parent || roots.contains(&other.id))
                    && other.name.to_lowercase() == source.name.to_lowercase()
            })
        })
}

/// 返回排除指定节点后的有序有效同级目录标识。
fn sibling_ids(folders: &[FolderSnapshot], parent: &str, exclude: &[String]) -> Vec<String> {
    let mut siblings: Vec<_> = folders
        .iter()
        .filter(|f| f.deleted_at.is_none() && f.parent_id == parent && !exclude.contains(&f.id))
        .collect();
    siblings.sort_by(|a, b| {
        a.sort_index
            .cmp(&b.sort_index)
            .then_with(|| a.name.cmp(&b.name))
    });
    siblings.into_iter().map(|f| f.id.clone()).collect()
}

/// 只有父级或顺序真正变化时更新时间，避免空撤销项。
fn apply_order(folders: &mut [FolderSnapshot], parent: &str, order: &[String], now: i64) -> bool {
    let mut changed = false;
    for (index, id) in order.iter().enumerate() {
        let Some(folder) = folders.iter_mut().find(|f| &f.id == id) else {
            continue;
        };
        if folder.parent_id != parent || folder.sort_index != index as i64 {
            folder.parent_id = parent.to_owned();
            folder.sort_index = index as i64;
            folder.updated_at = now;
            changed = true;
        }
    }
    changed
}
