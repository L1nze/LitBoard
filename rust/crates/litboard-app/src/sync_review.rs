//! 旧库未提供的集合不参与删除推断，首次上传或意外清空须确认。

use super::{SyncMode, SyncPlan, SyncPlanInput, create_sync_plan};
use litboard_model::WorkspaceSnapshot;
use litboard_sync::webdav::RemoteLibraryState;

use litboard_sync::{ConflictChoice, EntityStatus};
use litboard_ui::SyncConflictItemView;
use std::collections::{BTreeMap, BTreeSet};

const RESET_ID: &str = "__litboard_local_empty_reset__";
const RESET_WARNING: &str = "本机文献库为空，但上次同步基线非空";
const RESET_INCOMPLETE: &str = "云端库文件或基线涉及的集合缺失，无法确认清空影响。请核对同步目标和云端库后重新同步。";

/// 恢复后禁用删除推断，整库清空仍需决议。
pub(super) fn review_with_restore(mut input: SyncPlanInput, remote: &RemoteLibraryState, restored: bool) -> SyncPlan {
    let base_nonempty = input.base.as_ref().is_some_and(|b| !b.papers.is_empty());
    if input.mode == SyncMode::Sync && base_nonempty && input.local.papers.is_empty()
        && let Some(base) = input.base.take()
    {
        return reset_plan(input, base, remote);
    }
    let remote_empty_reset = input.mode == SyncMode::Sync && base_nonempty && remote.exists && input.remote.papers.is_empty();
    if restored {
        input.base = None;
        input.pins.clear();
    }
    let mut plan = reviewed_plan(input, remote);
    if remote_empty_reset && plan.review_warning.is_none() {
        plan.requires_resolution = true;
        plan.review_warning = Some("云端文献库为空。继续将用本机内容恢复，请先核对。".into());
    }
    plan
}

/// 换端先展示新目标及文献数量，等待明确确认。
pub(super) fn target_switch_warning(key: &str, input: &SyncPlanInput) -> String {
    let (account, raw_url) = key.split_once('\n').unwrap_or(("", key));
    let url = litboard_net::parse_url(raw_url).ok()
        .map(|p| p.raw.split(['?', '#']).next().unwrap_or_default().to_owned())
        .unwrap_or_else(|| "地址格式异常，请核对设置".into());
    let local = input.local.papers.iter().filter(|p| p.deleted_at.is_none()).count();
    let remote = input.remote.papers.iter().filter(|p| p.deleted_at.is_none()).count();
    let effect = if input.mode == SyncMode::Restore { "恢复会改变本机文献库" } else { "同步会合并两边数据，并可能上传本机文献到新目标" };
    format!("同步目标已更换：账号 {account}，库文件 {url}。本机 {local} 篇，云端 {remote} 篇。{effect}，请确认目标正确。")
}

/// 换端确认与既有其他保护同时生效。
pub(super) fn require_target_confirmation(plan: &mut SyncPlan, warning: String) {
    plan.requires_resolution = true;
    plan.review_warning = Some(match plan.review_warning.take() {
        Some(other) => format!("{other} {warning}"),
        None => warning,
    });
}

/// 生成保留云端和确认删除的待决议计划。
fn reset_plan(mut input: SyncPlanInput, base: WorkspaceSnapshot, remote: &RemoteLibraryState) -> SyncPlan {
    let both_empty = input.remote.papers.is_empty();
    input.pins.clear();
    let mut plan = create_sync_plan(&input);
    let incomplete = reset_incomplete(remote, &base);
    let mut comparison = SyncPlanInput { base: Some(base), ..input };
    retain_reset_baseline(&mut plan, create_sync_plan(&comparison));
    if both_empty && let Some(base) = comparison.base.take() {
        add_reset_recovery(&mut plan, SyncPlanInput { remote: base, ..comparison });
    }
    plan.remote_hash = remote.remote_hash.clone();
    plan.requires_resolution = true;
    let from = if both_empty { "从上次同步基线恢复" } else { "保留云端并恢复到本机" };
    plan.review_warning = Some(if incomplete {
        format!("{RESET_WARNING}。可选择{from}。{RESET_INCOMPLETE}")
    } else {
        format!("{RESET_WARNING}。请选择{from}，或确认移除本机缺失且云端未变化的基线记录。")
    });
    plan
}

/// 核对云端是否提供了涉及删除判断的集合。
fn reset_incomplete(remote: &RemoteLibraryState, base: &WorkspaceSnapshot) -> bool {
    !remote.exists || [
        ("papers", base.papers.is_empty()),
        ("notes", base.notes.is_empty()),
        ("folders", base.folders.is_empty()),
        ("savedSearches", base.saved_searches.is_empty()),
        ("tagColorRecords", base.tag_color_records.is_empty()),
    ].into_iter().any(|(name, empty)| !empty && remote.omitted.iter().any(|key| key == name))
}

/// 记录基线身份与可确认删除的实体。
fn retain_reset_baseline(plan: &mut SyncPlan, comparison: SyncPlan) {
    let mut rows: BTreeMap<_, _> = comparison.entities.into_iter()
        .map(|row| ((row.collection, row.id), (row.base, row.status)))
        .collect();
    for row in &mut plan.entities {
        let Some((base, status)) = rows.remove(&(row.collection, row.id.clone())) else { continue };
        row.base = base;
        if status == EntityStatus::DeletedLocal {
            row.status = status;
        }
    }
}

/// 双方无文献时保留仅存于基线的恢复项。
fn add_reset_recovery(plan: &mut SyncPlan, source: SyncPlanInput) {
    let present: BTreeSet<_> = plan.entities.iter().map(|row| (row.collection, row.id.clone())).collect();
    for mut row in create_sync_plan(&source).entities {
        if !present.contains(&(row.collection, row.id.clone())) {
            row.base = row.cloud_remote.take();
            row.status = EntityStatus::DeletedLocal;
            plan.entities.push(row);
        }
    }
}

/// 将空库决议显示为必须选择的独立确认项。
pub(super) fn reset_choice_view(plan: &SyncPlan) -> Option<SyncConflictItemView> {
    if !is_reset(plan) { return None; }
    Some(SyncConflictItemView {
        conflict_id: RESET_ID.into(), collection: "整库保护".into(), entity_id: "疑似空库重置".into(),
        field: "整库确认".into(),
        local_preview: "移除本机缺失且云端未变化的基线记录。云端新增、修改和本机现有记录仍按对照结果处理。".into(),
        remote_preview: "保留云端记录。两端都没有文献时，可从上次同步基线恢复。".into(), choice_local: None,
    })
}

/// 应用空库决议并保留其他冲突。
pub(super) fn resolve_reset(plan: &SyncPlan, choices: &BTreeMap<String, ConflictChoice>) -> Result<Option<SyncPlan>, String> {
    if !is_reset(plan) { return Ok(None); }
    let choice = choices.get(RESET_ID).ok_or("空库保护：请先选择恢复或确认移除基线记录")?;
    if *choice == ConflictChoice::Local && plan.review_warning.as_ref().is_some_and(|w| w.contains(RESET_INCOMPLETE)) {
        return Err(RESET_INCOMPLETE.into());
    }
    let mut selected = plan.clone();
    for row in &mut selected.entities {
        if row.status != EntityStatus::DeletedLocal || row.local.is_some() || !row.conflicts.is_empty() {
            continue;
        }
        if *choice == ConflictChoice::Local {
            row.merged = None;
        } else {
            row.status = EntityStatus::RemoteOnly;
        }
    }
    Ok(Some(selected))
}

/// 识别需单独决议的整库空库保护。
fn is_reset(plan: &SyncPlan) -> bool {
    plan.review_warning.as_ref().is_some_and(|w| w.starts_with(RESET_WARNING))
}

/// 按服务器实际响应区分初次上传、旧协议与意外清空。
fn reviewed_plan(mut input: SyncPlanInput, remote: &RemoteLibraryState) -> SyncPlan {
    let mut warning = None;
    if !remote.exists {
        let count = input.local.papers.iter().filter(|p| p.deleted_at.is_none()).count();
        if input.mode == SyncMode::Sync && (!input.local.papers.is_empty() || !input.local.notes.is_empty()) {
            let stage = if input.base.is_none() { "首次上传" } else { "云端库文件已不存在" };
            warning = Some(format!("{stage}：将上传本机文献库（{count} 篇）。请核对账号和云端目录。"));
        }
        input.base = None;
    } else {
        let cleared = protect_collections(&mut input, &remote.omitted);
        if !cleared.is_empty() {
            warning = Some(format!("云端{}为空。继续将用本机内容恢复这些集合，请先核对。", cleared.join("、")));
        }
    }
    let mut plan = create_sync_plan(&input);
    plan.requires_resolution |= warning.is_some();
    plan.review_warning = warning;
    plan
}

/// 只有显式空集合且两份基线均有活动内容时才警告。
fn protect_collections(input: &mut SyncPlanInput, omitted: &[String]) -> Vec<&'static str> {
    let mut warnings = Vec::new();
    let Some(base) = input.base.as_mut() else { return warnings };
    macro_rules! protect {
        ($field:ident, $name:literal, $label:literal) => {
            if omitted.iter().any(|key| key == $name) {
                base.$field.clear();
            } else if input.mode == SyncMode::Sync && input.remote.$field.is_empty()
                && (if $name == "papers" { !base.$field.is_empty() && !input.local.$field.is_empty() }
                    else { base.$field.iter().any(|v| v.deleted_at.is_none()) && input.local.$field.iter().any(|v| v.deleted_at.is_none()) })
            {
                warnings.push($label);
                base.$field.clear();
            }
        };
    }
    protect!(papers, "papers", "文献");
    protect!(notes, "notes", "笔记");
    protect!(folders, "folders", "文件夹");
    protect!(saved_searches, "savedSearches", "保存的检索");
    protect!(tag_color_records, "tagColorRecords", "标签颜色");
    warnings
}

/// 汇总首次同步和批量删除两类提示。
pub(super) fn confirmation(plan: &SyncPlan) -> Option<String> {
    let deletions = plan.bulk_delete_guard.triggered.then(|| format!(
        "批量删除保护：云端有效文献将减少 {} 篇（阈值 {}），请核对后再确认。",
        plan.bulk_delete_guard.removed_count, plan.bulk_delete_guard.threshold
    ));
    match (&plan.review_warning, deletions) {
        (Some(review), Some(drop)) => Some(format!("{review} {drop}")),
        (review, drop) => review.clone().or(drop),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use litboard_sync::{apply_sync_plan, parse_sync_envelope};

    /// 换端说明隐藏地址凭据并保留原有保护。
    #[test]
    fn target_warning_is_sanitized_and_composable() {
        let empty = serde_json::from_str("{}").unwrap();
        let input = SyncPlanInput { local: empty, remote: serde_json::from_str("{}").unwrap(),
            base: None, mode: SyncMode::Sync, now: 1, remote_etag: None, pins: Default::default() };
        let warning = target_switch_warning("qa\nhttps://dav.example.test/A?secret=fixture#fragment", &input);
        assert!(warning.contains("https://dav.example.test/A"));
        assert!(!warning.contains("secret") && !warning.contains("fragment"));
        let credential_url = format!("qa\nhttps://u:{}@dav.example.test/A", "embedded-token");
        let warning = target_switch_warning(&credential_url, &input);
        assert!(!warning.contains("embedded-token"));
        let mut plan = create_sync_plan(&input);
        plan.review_warning = Some(RESET_WARNING.into());
        require_target_confirmation(&mut plan, warning);
        assert!(plan.requires_resolution && is_reset(&plan));
    }

    /// 缺字段不推断删除，明确清空旧集合必须先确认。
    #[test]
    fn protect_catalog_collections() {
        let local = serde_json::from_str(r#"{"folders":[{"id":"folder1","name":"Local"}]}"#).unwrap();
        let mut remote = RemoteLibraryState {
            exists: true, path_conflict: false, envelope: parse_sync_envelope(r#"{"folders":[]}"#).unwrap(),
            omitted: Vec::new(), etag: None, remote_hash: String::new(),
        };
        let input = SyncPlanInput {
            local, base: None, remote: remote.envelope.to_workspace(), mode: SyncMode::Sync,
            now: 100, remote_etag: None, pins: Default::default(),
        };
        let input = SyncPlanInput { base: Some(input.local.clone()), ..input };
        let plan = reviewed_plan(input.clone(), &remote);
        assert!(plan.requires_resolution);
        assert!(confirmation(&plan).unwrap().contains("文件夹"));
        assert!(apply_sync_plan(&plan, &Default::default(), false).is_err());
        let applied = apply_sync_plan(&plan, &Default::default(), true).unwrap();
        assert_eq!(applied.cloud_workspace.folders.len(), 1);
        remote.omitted.push("folders".into());
        let legacy = reviewed_plan(input, &remote);
        assert!(!legacy.requires_resolution);
        let applied = apply_sync_plan(&legacy, &Default::default(), false).unwrap();
        assert_eq!(applied.local_workspace.folders.len(), 1);
    }
}
