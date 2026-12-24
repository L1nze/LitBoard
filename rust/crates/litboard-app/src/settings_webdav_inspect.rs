//! 云端设置页只读对账，核对馆藏登记与实际附件对象。

use litboard_sync::{
    RemoteLibraryState, SyncError, WebDavOptions, WebDavTransport, read_remote_library,
    safe_cloud_name, walk_remote_assets,
};
use std::collections::{BTreeMap, BTreeSet};

/// 读库及严格清单，保留原摘要的计数和版本。
pub(super) fn summarize<T: WebDavTransport>(
    transport: &mut T, opts: &WebDavOptions,
) -> Result<String, SyncError> {
    let mut opts = opts.clone();
    opts.headers.insert("Cache-Control".into(), "no-cache".into());
    let state = read_remote_library(transport, &opts)?;
    let listing = if state.path_conflict {
        None
    } else {
        match walk_remote_assets(transport, &opts, true, None) {
            Ok(listing) => listing,
            Err(SyncError::InvalidPayload(_)) => None,
            Err(error) => return Err(error),
        }
    };
    Ok(format_summary(&state, listing.as_ref()))
}

/// 区分空库、未登记和清单未知。
fn format_summary(state: &RemoteLibraryState, actual: Option<&BTreeMap<String, String>>) -> String {
    let papers_known = state.exists && !state.omitted.iter().any(|key| key == "papers");
    let notes_known = state.exists && !state.omitted.iter().any(|key| key == "notes");
    let registered = registered_assets(state);
    let papers = papers_known.then_some(registered.papers);
    let notes = notes_known.then_some(registered.notes);
    let attachments = count(actual.map(BTreeMap::len), "个");
    let etag = state.etag.as_deref().unwrap_or("无");
    let audit = audit_counts(&registered, actual, papers_known, notes_known);
    let status = if state.path_conflict {
        "；库文件路径冲突"
    } else if !state.exists {
        "；尚无远端库文件"
    } else { "" };
    let papers = collection_count(papers, "篇文献", "文献数量未知");
    let notes = collection_count(notes, "条笔记", "笔记数量未知");
    format!("云端：{papers} / {notes} / 附件 {attachments}（ETag: {etag}）{status}；{audit}")
}

#[derive(Default)]
struct RegisteredAssets {
    papers: usize,
    notes: usize,
    attachments: BTreeSet<String>,
    other_objects: BTreeSet<String>,
}

/// 收集有效文献及笔记登记的唯一对象名。
fn registered_assets(state: &RemoteLibraryState) -> RegisteredAssets {
    let mut registered = RegisteredAssets::default();
    let mut paper_ids = BTreeSet::new();
    for paper in state.envelope.papers.iter().filter(|p| p.deleted_at.is_none()) {
        paper_ids.insert(paper.id.as_str());
        for attachment in &paper.attachments {
            registered.attachments.extend(safe_cloud_name(&attachment.cloud_name));
        }
        if !paper.attachments.iter().any(|attachment| attachment.kind == "pdf") {
            registered.attachments.extend(safe_cloud_name(&paper.pdf_cloud_name));
        }
        for snapshot in paper.pdf_annotations.iter().filter(|a| a.kind == "snapshot") {
            registered.other_objects.extend(snapshot.cloud_name.as_deref().and_then(safe_cloud_name));
        }
    }
    registered.papers = paper_ids.len();
    for note in state.envelope.notes.iter().filter(|n| n.deleted_at.is_none()
        && (n.paper_id.is_empty() || paper_ids.contains(n.paper_id.as_str()))) {
        registered.notes += 1;
        for asset in note.assets.as_deref().unwrap_or(&[]) {
            registered.other_objects.extend(safe_cloud_name(&asset.cloud_name));
        }
    }
    registered
}

/// 核对缺失和孤立对象，未知来源不推断。
fn audit_counts(
    registered: &RegisteredAssets, actual: Option<&BTreeMap<String, String>>,
    papers_known: bool, notes_known: bool,
) -> String {
    let declared = count(papers_known.then_some(registered.attachments.len()), "个");
    let (missing, orphaned) = actual.filter(|_| papers_known && notes_known).map_or((None, None), |files| {
        let claimed = &registered.attachments | &registered.other_objects;
        let missing = claimed.iter().filter(|name| !files.contains_key(*name)).count();
        let orphaned = files.keys().filter(|name| !claimed.contains(*name)).count();
        (Some(missing), Some(orphaned))
    });
    let attachment_missing = actual.filter(|_| papers_known).map(|files| {
        registered.attachments.iter().filter(|name| !files.contains_key(*name)).count()
    });
    format!("附件登记 {declared}（缺失 {}） / 缺失对象 {} / 孤立对象 {}",
        count(attachment_missing, "个"), count(missing, "个"), count(orphaned, "个"))
}

/// 显示已知的题录或笔记数量。
fn collection_count(value: Option<usize>, unit: &str, unknown: &str) -> String {
    value.map_or_else(|| unknown.into(), |number| format!("{number} {unit}"))
}

/// 区分未知数量和核实后的零。
fn count(value: Option<usize>, unit: &str) -> String {
    collection_count(value, unit, "未知")
}
