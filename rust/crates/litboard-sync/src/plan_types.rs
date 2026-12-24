//! 同步计划核心数据结构：集合枚举、状态、冲突、批量删除保护与计划载体。

use crate::pins::PinMap;
use litboard_protocol::WorkspaceSnapshot;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 同步模式：常规双向同步或以远端为准的恢复模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncMode {
    /// 常规双向三方同步。
    #[default]
    Sync,
    /// 以远端为准的恢复模式。
    Restore,
}

/// 参与同步的五类实体集合。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EntityCollection {
    /// 文献集合。
    Papers,
    /// 独立笔记集合。
    Notes,
    /// 文件夹集合。
    Folders,
    /// 智能检索集合。
    SavedSearches,
    /// 标签颜色记录集合。
    TagColorRecords,
}

impl EntityCollection {
    /// 五类集合的固定遍历顺序。
    pub const ALL: [Self; 5] = [
        Self::Papers,
        Self::Notes,
        Self::Folders,
        Self::SavedSearches,
        Self::TagColorRecords,
    ];

    /// 返回与 JS `COLLECTIONS` 一致的集合名。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Papers => "papers",
            Self::Notes => "notes",
            Self::Folders => "folders",
            Self::SavedSearches => "savedSearches",
            Self::TagColorRecords => "tagColorRecords",
        }
    }
}

/// 单个实体的三方合并判定状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EntityStatus {
    /// 双侧均不存在。
    Absent,
    /// 双侧内容一致。
    Unchanged,
    /// 无冲突自动合并。
    Merged,
    /// 存在需人工决议的字段或实体冲突。
    Conflict,
    /// 仅本机存在。
    LocalOnly,
    /// 仅远端存在。
    RemoteOnly,
    /// 本机删除且远端未改动。
    DeletedLocal,
    /// 远端删除且本机未改动。
    DeletedRemote,
    /// 本机删除但远端已修改。
    DeletedLocalConflict,
    /// 远端删除但本机已修改。
    DeletedRemoteConflict,
}

/// 冲突决议方向。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConflictChoice {
    /// 采用本机版本。
    Local,
    /// 采用远端版本。
    Remote,
}

/// 单条同步冲突记录。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConflict {
    /// 冲突唯一键（`"<collection>:<id>:<field|entity>"`）。
    pub conflict_id: String,
    /// 所属实体集合。
    pub collection: EntityCollection,
    /// 实体主键。
    pub entity_id: String,
    /// 冲突字段名（列表项用 `field#id`，实体删除为 `None`）。
    pub field: Option<String>,
    /// 删除方标记（`"local"` 或 `"remote"`）。
    pub deleted_by: Option<String>,
    /// 默认建议选项。
    pub default_choice: ConflictChoice,
    /// 基线快照值。
    pub base: Option<Value>,
    /// 本机快照值。
    pub local: Option<Value>,
    /// 远端快照值。
    pub remote: Option<Value>,
}

/// 单个实体的计划详情。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityPlan {
    /// 所属实体集合。
    pub collection: EntityCollection,
    /// 实体主键。
    pub id: String,
    /// 判定状态。
    pub status: EntityStatus,
    /// 基线侧云端形态快照。
    pub base: Option<Value>,
    /// 本机侧原始快照（保留本机路径供回填）。
    pub local: Option<Value>,
    /// 本机侧云端形态快照。
    pub cloud_local: Option<Value>,
    /// 远端侧云端形态快照。
    pub cloud_remote: Option<Value>,
    /// 预合并结果快照（冲突时为默认基态）。
    pub merged: Option<Value>,
    /// 该实体产生的冲突列表。
    pub conflicts: Vec<SyncConflict>,
}

/// 批量删除安全保护状态（远端有效文献减少 `>= max(3, 10%)` 时触发暂停确认）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkDeleteGuard {
    /// 是否命中批量删除保护。
    pub triggered: bool,
    /// 远端有效文献总数。
    pub remote_active_count: usize,
    /// 合并后有效文献总数。
    pub merged_active_count: usize,
    /// 净减少的有效文献数量。
    pub removed_count: usize,
    /// 触发阈值 `max(3, ceil(10%))`。
    pub threshold: usize,
}

/// 创建同步计划的输入参数。
#[derive(Debug, Clone)]
pub struct SyncPlanInput {
    /// 上次同步基线工作区（首次同步为 `None`）。
    pub base: Option<WorkspaceSnapshot>,
    /// 当前本机工作区。
    pub local: WorkspaceSnapshot,
    /// 当前远端工作区。
    pub remote: WorkspaceSnapshot,
    /// 同步模式。
    pub mode: SyncMode,
    /// 计划生成时间戳（毫秒）。
    pub now: i64,
    /// 远端库文件 ETag。
    pub remote_etag: Option<String>,
    /// 上次保存的本机保留登记表。
    pub pins: PinMap,
}

/// 可审阅的实体级同步计划。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPlan {
    /// 首次上传或集合异常清空时展示的确认说明。
    #[serde(default)]
    pub review_warning: Option<String>,
    /// 同步协议版本。
    pub version: u16,
    /// 同步模式。
    pub mode: SyncMode,
    /// 计划生成时间戳（毫秒）。
    pub now: i64,
    /// 远端库 ETag。
    pub remote_etag: Option<String>,
    /// 生成计划时的远端工作区摘要。
    #[serde(default)]
    pub remote_hash: String,
    /// 所有实体计划项。
    pub entities: Vec<EntityPlan>,
    /// 汇总的待决议冲突列表。
    pub conflicts: Vec<SyncConflict>,
    /// 批量删除安全保护评估结果。
    pub bulk_delete_guard: BulkDeleteGuard,
    /// 仍维持有效的本机保留登记表。
    pub active_pins: PinMap,
    /// 是否需要用户介入确认（冲突或批量删除保护命中）。
    pub requires_resolution: bool,
}
