//! LitBoard WebDAV 同步核心：信封校验、三方合并计划、对象净化、节流器与云端整理。

#![forbid(unsafe_code)]

pub mod assets_sync;
pub mod backup;
pub mod envelope;
pub mod ledger_store;
pub mod mirror;
pub mod mirror_types;
pub mod pacer;
pub mod pins;
pub mod plan;
pub mod plan_apply;
mod plan_merge;
pub mod plan_types;
pub mod portable_config;
pub mod propfind_xml;
pub mod sanitize;
pub mod snapshot_zip;
pub mod webdav;
pub mod webdav_types;

use std::fmt;

pub use assets_sync::{
    AssetSyncContext, AssetSyncFailure, AssetSyncReport, sync_workspace_assets,
};
pub use envelope::{
    LEGACY_SYNC_VERSION, SYNC_VERSION, SyncEnvelope, create_sync_envelope,
    is_supported_sync_version, parse_sync_envelope, workspace_content_hash,
};
pub use ledger_store::{
    AssetLedgerStore, FolderAssetLedger, FullSyncCommitParams, FullSyncCommitResult, LedgerObject,
    assert_not_rate_limited, atomic_write_with_bak, commit_full_sync_to_webdav,
    commit_full_sync_to_webdav_with_progress,
    get_folder_pacer_state, has_ledger_proof, load_asset_ledger, load_sync_base, load_sync_pins,
    persist_rate_limit_pause, record_ledger_object, save_asset_ledger, save_sync_base,
    save_sync_pins, set_folder_pacer_state,
};
pub use mirror::{
    CleanupManifest, CleanupManifestObject, CloudMirrorPlan, MirrorApplyOptions,
    MirrorApplyResult, MirrorExtraObject, apply_mirror_plan, create_mirror_plan,
    restore_from_manifest,
};
pub use pacer::{
    PacedTransport, PacerState, PacerStats, PacingProfile, RateLimitPause, TAIL_RESERVE,
    WINDOW_MS, WebDavPacer, is_localhost_url, unix_now_ms,
};
pub use pins::{
    PinMap, SyncPin, apply_pins_to_workspace, evaluate_sync_pins, extract_workspace_pins,
    merge_pin_maps,
};
pub use plan::{
    BulkDeleteGuard, ConflictChoice, EntityCollection, EntityPlan, EntityStatus, SyncConflict,
    SyncMode, SyncPlan, SyncPlanInput, create_sync_plan,
};
pub use plan_apply::{AppliedSyncPlan, apply_sync_plan};
pub use portable_config::{
    PortableAgentProvider, PortableConfigMerge, PortableConfigPayload, decrypt_portable_config,
    encrypt_portable_config, merge_portable_configs, sync_portable_config,
};
pub use sanitize::{SanitizeResult, safe_cloud_name, sanitize_cloud_assets};
pub use snapshot_zip::{
    MAX_SNAPSHOT_FILES, MAX_SNAPSHOT_UNPACK_BYTES, pack_snapshot_dir, sha256_hex,
    snapshot_dir_listing_signature, unpack_snapshot_zip_atomic, validate_zip_rel_path,
};
pub use webdav::{
    BackupOutcome, PROPFIND_BODY, PropfindListing, RemoteLibraryState, WebDavMethod,
    WebDavOptions, WebDavRequest, WebDavResponse, WebDavTransport, backup_cloud_library,
    check_rate_limit, conditional_put, ensure_remote_folder_chain, is_jianguoyun_rate_limit_503,
    join_url, parse_propfind_entries, probe_base_url, probe_or_list_assets, read_remote_library,
    verify_remote_library_write, walk_remote_assets,
};

/// 同步核心统一错误类型。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncError {
    /// 不支持的同步协议版本。
    UnsupportedVersion(u16),
    /// 载荷格式或序列化错误。
    InvalidPayload(String),
    /// 存在未解决冲突或批量删除保护未确认。
    GuardBlocked(String),
    /// 远端内容在并发同步期间发生变化。
    RemoteChanged(String),
    /// 本机工作区在整理期间发生变化。
    LocalStale(String),
    /// WebDAV 限流暂停，携带恢复时间戳（毫秒）。
    RateLimited(RateLimitPause),
    /// 本地备份或持久化失败。
    Storage(String),
    /// WebDAV 传输或状态码错误。
    Transport(String),
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion(v) => write!(f, "不支持的同步版本：{v}"),
            Self::InvalidPayload(msg) => write!(f, "同步载荷无效：{msg}"),
            Self::GuardBlocked(msg) => write!(f, "同步保护拦截：{msg}"),
            Self::RemoteChanged(msg) => write!(f, "云端内容已变化：{msg}"),
            Self::LocalStale(msg) => write!(f, "本机工作区已变化：{msg}"),
            Self::RateLimited(p) => write!(f, "WebDAV 限流暂停（{}，恢复时刻 {}）", p.reason, p.resume_at),
            Self::Storage(msg) => write!(f, "本地存储失败：{msg}"),
            Self::Transport(msg) => write!(f, "WebDAV 传输错误：{msg}"),
        }
    }
}

impl std::error::Error for SyncError {}
