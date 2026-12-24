//! 远端身份绑定的同步基线及旧版状态兼容。

use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

/// 单次成功同步的基线与保留表，同文件原子提交。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncState {
    /// 账号及库文件 URL，兼容旧版 remoteKey。
    #[serde(default)]
    pub remote_key: String,
    /// 已核对的云端工作区。
    pub workspace: WorkspaceSnapshot,
    /// 与基线同源的保留登记。
    #[serde(default)]
    pub pins: PinMap,
    /// 恢复本机后仅用旧基线防止整库清空。
    #[serde(default)]
    pub restored: bool,
}

/// 从认证选项提取账号，密码不进入同步状态。
pub fn remote_key(opts: &WebDavOptions) -> String {
    let user = opts.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("Authorization"))
        .and_then(|(_, v)| v.strip_prefix("Basic "))
        .and_then(|v| STANDARD.decode(v).ok())
        .and_then(|v| String::from_utf8(v).ok())
        .and_then(|v| v.split_once(':').map(|(user, _)| user.to_owned()))
        .unwrap_or_default();
    format!("{user}\n{}", opts.file_url)
}

/// 读取身份封装或无身份的旧 Rust 裸基线。
pub fn load_sync_state(dir: &Path) -> Option<SyncState> {
    let path = dir.join(SYNC_BASE_FILE);
    let primary = read_state(&path);
    let fallback = primary.is_none();
    let mut state = primary.or_else(|| read_state(&bak_path(&path)))?;
    if fallback { state.restored = true; state.pins.clear(); }
    state.pins.retain(|key, pin| {
        let Some((collection, _)) = key.split_once(':') else { return false };
        normalize_pin_value(collection, &mut pin.local) && normalize_pin_value(collection, &mut pin.remote)
    });
    Some(state)
}

/// 严格区分旧裸快照和身份封装，损坏时回退。
fn read_state(path: &Path) -> Option<SyncState> {
    let raw: serde_json::Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    if raw.get("workspace").is_some() { return serde_json::from_value(raw).ok(); }
    if !raw.get("papers").is_some_and(serde_json::Value::is_array) { return None; }
    let workspace = serde_json::from_value(raw).ok()?;
    Some(SyncState { remote_key: String::new(), workspace, pins: PinMap::new(), restored: false })
}

/// 将旧版稀疏保留快照转成 Rust 云端形态。
fn normalize_pin_value(collection: &str, value: &mut Option<serde_json::Value>) -> bool {
    use litboard_protocol::{FolderSnapshot, NoteSnapshot, PaperSnapshot, SavedSearchSnapshot, TagColorRecordSnapshot};
    let Some(raw) = value.as_ref() else { return true };
    let normalized = match collection {
        "papers" => serde_json::from_value::<PaperSnapshot>(raw.clone()).and_then(|p| serde_json::to_value(crate::envelope::strip_local_paper_fields(&p))),
        "notes" => serde_json::from_value::<NoteSnapshot>(raw.clone()).and_then(|n| serde_json::to_value(crate::envelope::strip_local_note_fields(&n))),
        "folders" => serde_json::from_value::<FolderSnapshot>(raw.clone()).and_then(serde_json::to_value),
        "savedSearches" => serde_json::from_value::<SavedSearchSnapshot>(raw.clone()).and_then(serde_json::to_value),
        "tagColorRecords" => serde_json::from_value::<TagColorRecordSnapshot>(raw.clone()).and_then(serde_json::to_value),
        _ => return false,
    };
    if let Ok(next) = normalized { *value = Some(next); true } else { false }
}

/// 将同源基线和保留表作为单个状态持久化。
pub fn save_sync_state(dir: &Path, state: &SyncState) -> Result<(), SyncError> {
    let bytes = serde_json::to_vec(state).map_err(|e| SyncError::InvalidPayload(e.to_string()))?;
    atomic_write_with_bak(&dir.join(SYNC_BASE_FILE), &bytes)
}

/// 恢复前废止删除推断，保留旧基线供整库保护。
pub fn invalidate_sync_state(dir: &Path) -> Result<(), SyncError> {
    if let Some(mut state) = load_sync_state(dir) {
        state.restored = true;
        state.pins.clear();
        save_sync_state(dir, &state)?;
    }
    Ok(())
}

/// 加载同一远端的附件台账，未知来源不复用。
pub fn load_remote_ledger(dir: &Path, opts: &WebDavOptions) -> AssetLedgerStore {
    let key = remote_key(opts);
    let stored = load_asset_ledger(dir);
    if stored.version >= 2 && stored.remote_key.as_deref() == Some(key.as_str()) { return stored; }
    let mut next = AssetLedgerStore { version: 2, remote_key: Some(key.clone()), ..Default::default() };
    if let Some(bucket) = legacy_ledger(dir, &key) {
        next.folders.insert(normalize_folder_key(&opts.folder_url), bucket);
    }
    next
}

/// 兼容带身份的旧附件登记及限流窗口。
fn legacy_ledger(dir: &Path, key: &str) -> Option<FolderAssetLedger> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Legacy {
        remote_key: String,
        assets: BTreeMap<String, serde_json::Value>,
        #[serde(default)]
        pacing: PacerState,
    }
    let old: Legacy = read_json_with_bak(&dir.join(ASSET_LEDGER_FILE))?;
    if old.remote_key != key { return None; }
    let objects = old.assets.into_iter().filter_map(|(name, value)| {
        let obj: LedgerObject = serde_json::from_value(value).ok()?;
        (obj.hash.len() == 64 && obj.hash.bytes().all(|b| b.is_ascii_hexdigit())).then_some((name, obj))
    }).collect();
    Some(FolderAssetLedger { objects, pacing: old.pacing })
}

/// 检查同源台账的暂停时间，不写磁盘。
pub fn assert_remote_not_rate_limited(dir: &Path, opts: &WebDavOptions, now_ms: u64) -> Result<(), SyncError> {
    let resume_at = get_folder_pacer_state(&load_remote_ledger(dir, opts), &opts.folder_url).resume_at;
    check_pause(resume_at, now_ms)
}

/// 保存同源限流暂停状态。
pub fn persist_remote_pause(dir: &Path, opts: &WebDavOptions, pause: &RateLimitPause) {
    let mut store = load_remote_ledger(dir, opts);
    let entry = store.folders.entry(normalize_folder_key(&opts.folder_url)).or_default();
    entry.pacing.resume_at = entry.pacing.resume_at.max(pause.resume_at);
    let _ = save_asset_ledger(dir, &store);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 构造身份不同但目录完全相同的认证选项。
    fn opts(user: &str) -> WebDavOptions {
        let folder_url = "https://dav.example.test/Library".to_owned();
        WebDavOptions {
            file_url: format!("{folder_url}/litboard-library.json"),
            attachments_url: format!("{folder_url}/attachments"), folder_url,
            headers: BTreeMap::from([("Authorization".into(), format!("Basic {}", STANDARD.encode(format!("{user}:fixture"))))]),
            pacing: crate::PacingProfile::Unlimited,
        }
    }

    /// 旧版身份及保留登记可读，恢复废止删除推断。
    #[test]
    fn legacy_state_and_restore_marker() {
        let dir = tempfile::tempdir().unwrap();
        let row = json!({"id":"one","title":"Existing"});
        let ws = json!({"papers":[row]});
        let raw = json!({"version":1,"remoteKey":remote_key(&opts("qa")),"workspace":ws,
            "pins":{"papers:one":{"savedAt":1,"local":null,"remote":row}}});
        fs::write(dir.path().join(SYNC_BASE_FILE), serde_json::to_vec(&raw).unwrap()).unwrap();
        let state = load_sync_state(dir.path()).unwrap();
        assert_eq!(state.remote_key, remote_key(&opts("qa")));
        assert_eq!(state.workspace.papers.len(), 1);
        assert!(state.pins.contains_key("papers:one"));
        invalidate_sync_state(dir.path()).unwrap();
        let state = load_sync_state(dir.path()).unwrap();
        assert!(state.restored && state.pins.is_empty());
        assert_eq!(state.workspace.papers.len(), 1);
        fs::write(dir.path().join(SYNC_BASE_FILE), b"broken").unwrap();
        let fallback = load_sync_state(dir.path()).unwrap();
        assert!(fallback.restored && fallback.pins.is_empty());
    }

    /// 只有同账号同目录可以读取旧台账及暂停窗口。
    #[test]
    fn legacy_ledger_isolation() {
        let dir = tempfile::tempdir().unwrap();
        let a = opts("a");
        let b = opts("b");
        let raw = json!({"version":1,"remoteKey":remote_key(&a),"assets":{"pdf":{"hash":"a".repeat(64),"size":8}},"pacing":{"resumeAt":100}});
        fs::write(dir.path().join(ASSET_LEDGER_FILE), serde_json::to_vec(&raw).unwrap()).unwrap();
        assert!(assert_remote_not_rate_limited(dir.path(), &a, 1).is_err());
        assert!(assert_remote_not_rate_limited(dir.path(), &b, 1).is_ok());
        let ledger = load_remote_ledger(dir.path(), &a);
        assert!(has_ledger_proof(&ledger, &a.folder_url, "pdf", &"a".repeat(64), 8, None));
        save_asset_ledger(dir.path(), &ledger).unwrap();
        assert_eq!(load_remote_ledger(dir.path(), &a), ledger);
        assert!(load_remote_ledger(dir.path(), &b).folders.is_empty());
    }
}
