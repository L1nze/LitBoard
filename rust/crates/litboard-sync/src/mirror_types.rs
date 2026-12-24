//! 云端整理（以本机为准）计划、manifest 与结果数据结构定义。

use crate::SyncError;
use crate::envelope::SyncEnvelope;
use crate::webdav::RemoteLibraryState;
use litboard_protocol::WorkspaceSnapshot;
use serde::{Deserialize, Serialize};

/// 云端整理发现的单个多余对象。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MirrorExtraObject {
    /// 相对 `attachments/` 的对象路径。
    pub name: String,
    /// 强 ETag（归档前逐项复核）。
    pub etag: String,
}

/// 写入 `backups/cleanup-<planId>/manifest.json` 的可恢复归档清单。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupManifest {
    /// 清单格式版本（恒为 1）。
    pub version: u16,
    /// 创建时间戳（毫秒）。
    pub created_at: i64,
    /// 整理前云端库完整快照。
    pub library: SyncEnvelope,
    /// 归档对象源路径与目标槽位映射。
    pub objects: Vec<CleanupManifestObject>,
}

/// 归档清单中的单个对象映射。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanupManifestObject {
    /// 原 `attachments/` 相对路径。
    pub source: String,
    /// 原文件 ETag。
    pub etag: String,
    /// 归档目录内相对文件名（如 `0.asset`）。
    pub archived: String,
}

/// 以本机为准整理云端的只读计划。
#[derive(Debug, Clone, PartialEq)]
pub struct CloudMirrorPlan {
    /// 唯一计划 ID。
    pub plan_id: String,
    /// 本机工作区内容签名（执行前复核防脏写）。
    pub local_signature: String,
    /// 远端账号及库地址。
    pub remote_key: String,
    /// 附件目录地址。
    pub attachments_url: String,
    /// 远端库基线状态。
    pub baseline: RemoteLibraryState,
    /// 本机待同步工作区。
    pub workspace: WorkspaceSnapshot,
    /// 云端多余对象列表。
    pub extras: Vec<MirrorExtraObject>,
    /// 缺失云端对象的附件名称。
    pub missing_assets: Vec<String>,
    /// 所有多余对象均具强 ETag 时才允许启用归档。
    pub cleanup_supported: bool,
    /// 归档相对目录（`backups/cleanup-<planId>/`）。
    pub archive_path: String,
}

/// 执行云端整理计划的确认选项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MirrorApplyOptions {
    /// 用户已明确确认以本机为准。
    pub confirm_local_authoritative: bool,
    /// 是否将多余文件移动至归档目录（默认关闭）。
    pub archive_extras: bool,
    /// 执行时间戳（毫秒）。
    pub now_ms: i64,
}

/// 执行云端整理的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct MirrorApplyResult {
    /// 整理流程是否全部完成。
    pub complete: bool,
    /// 已移入归档的对象数量。
    pub moved: usize,
    /// 仍待补齐的附件数量，成功写库时为零。
    pub pending_attachments: usize,
    /// 已核实的本机登记及缓存路径。
    pub local_workspace: WorkspaceSnapshot,
    /// 实际写入并回读的云端基线。
    pub cloud_workspace: WorkspaceSnapshot,
    /// 写库后归档中断的具体原因。
    pub archive_error: Option<SyncError>,
    /// 归档目录路径。
    pub archive_path: String,
    /// 本次写入后的最新远端 ETag。
    pub new_remote_etag: Option<String>,
}
