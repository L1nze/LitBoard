//! 隔离的版本选择、缓存与周期回归。
use super::*;
use sha2::{Digest, Sha256};
use std::fs;

/// 重现旧版双附件及不同形态选择。
#[test]
fn update_release_selects_matching_shape() {
    let tag = "v1.1.0";
    let root = format!("https://github.com/L1nze/LitBoard/releases/download/{tag}");
    let assets = identity::packages("1.1.0").into_iter().map(|name| serde_json::json!({
        "name":name, "state":"uploaded", "browser_download_url":format!("{root}/{name}")
    })).collect::<Vec<_>>();
    let mut release = serde_json::json!({"tag_name":tag, "assets":assets});
    let pick = |mode, val: &Value| update_download::select_for(val, Some(mode)).map(|a| a.name);
    assert_eq!(pick(true, &release).unwrap(), "LitBoard-Portable-1.1.0-x64.exe");
    assert_eq!(pick(false, &release).unwrap(), "LitBoard-Setup-1.1.0-x64.exe");
    release["assets"][2]["state"] = "new".into();
    assert!(pick(true, &release).is_none());
    let html = format!(r#"<li><a href="{root}/LitBoard-Setup-1.1.0-x64.exe">Setup</a></li>
        <li><a href="{root}/LitBoard-Portable-1.1.0-x64.exe">Portable</a><span>sha256:{}</span></li>"#, "a".repeat(64));
    let setup = update_fallback::parse_for(&html, tag, Some(false)).unwrap();
    assert!(setup.digest.is_none());
    assert!(update_fallback::parse_for(&html, tag, Some(true)).unwrap().digest.is_some());
}

/// 验证重开、跨形态拒绝、篡改及旧包清理。
#[test]
fn update_cache_reopens_and_rejects_tampering() {
    let config = tempfile::tempdir().unwrap();
    let root = cache::root(config.path(), true).unwrap();
    let mut first = None;
    for tag in ["v2.1.0", "v2.2.0"] {
        let dir = root.join(tag);
        fs::create_dir(&dir).unwrap();
        let path = dir.join(format!("LitBoard-Portable-{}-x64.exe", &tag[1..]));
        fs::write(&path, b"test").unwrap();
        let receipt = Receipt { path, expected: hex::encode(Sha256::digest(b"test")), tag: tag.into(), trusted: true };
        cache::save(&root, &receipt).unwrap();
        if let Some(previous) = first.replace(receipt.path) { assert!(!previous.exists()); }
    }
    assert!(cache::restore(config.path(), false).is_none());
    let restored = cache::restore(config.path(), true).unwrap();
    assert!(!restored.trusted);
    assert!(restored.prepare().is_err());
    let name = restored.name();
    let asset = ReleaseAsset {
        url: format!("https://github.com/L1nze/LitBoard/releases/download/v2.2.0/{name}"),
        name: name.into(), digest: Some(format!("sha256:{}", restored.expected)), sums_url: String::new(),
    };
    let receipt = cache::fetch(&asset, config.path(), Some(restored), &litboard_net::CancelToken::new()).unwrap();
    assert!(receipt.prepare().is_ok());
    fs::write(receipt.path(), b"evil").unwrap();
    assert!(cache::restore(config.path(), true).is_none());
}

/// 验证周期到期与重复检查保护。
#[test]
fn update_periodic_check_uses_six_hours() {
    let mut state = crate::AppState::with_synthetic_count(0);
    let now = std::time::Instant::now();
    state.integrations.updater.next_check = Some(now + CHECK_INTERVAL);
    assert_eq!(state.next_update_delay(now), Some(std::time::Duration::from_secs(21600)));
    state.update_status = UpdateStatus::Checking;
    assert_eq!(state.next_update_delay(now), None);
}

/// 验证静默检查期间手动点击会转为显式提示，并去重相同双端错误。
#[test]
fn manual_check_promotes_in_flight_silent_check_and_dedups_errors() {
    let mut state = crate::AppState::with_synthetic_count(0);
    state.update_status = UpdateStatus::Checking;
    state.integrations.updater.silent_check = true;
    let mut fx = crate::state::DispatchEffects::default();
    state.start_live_update_check(&mut fx);
    assert!(!state.integrations.updater.silent_check);
    assert!(state.view.integrations.update_open);
    assert!(state.view.integrations.update_checking);
    assert_eq!(merge_check_errors("超时", "超时"), "超时（主接口与备用发布页均不可达）");
    assert_eq!(merge_check_errors("A", "B"), "A；备用发布页也失败：B");
}
