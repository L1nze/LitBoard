//! 用替身验证更新的关闭条件和失败重试。
use super::*;
use crate::attachment_ops::OsAttachmentLauncher;
use std::sync::{Arc, Mutex};

/// 创建隔离的已验证回执。
fn ready(name: &str) -> (AppState, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut state = AppState::with_synthetic_count(0);
    let path = dir.path().join(name);
    std::fs::write(&path, b"update").unwrap();
    state.integrations.updater.verified = Some(Receipt::test_receipt(path));
    (state, dir)
}

/// 保留回执且仅在启动成功后退出。
#[test]
fn update_installer_retries_after_failure() {
    let (mut state, _dir) = ready("LitBoard-Setup-2.1.0-x64.exe");
    let mut fx = DispatchEffects::default();
    state.view.integrations.folder_import_running = true;
    assert!(state.apply_verified_update(&mut fx, |_| panic!()).is_err());
    state.view.integrations.folder_import_running = false;
    state.lifecycle.dirty = true;
    assert!(state.apply_verified_update(&mut fx, |_| panic!()).is_err());
    state.lifecycle.dirty = false;
    assert!(state.apply_verified_update(&mut fx, |_| Err("启动失败".into())).is_err());
    assert!(!fx.should_quit);
    assert!(state.integrations.updater.verified.is_some());
    state.apply_verified_update(&mut fx, |_| Ok(())).unwrap();
    assert!(fx.should_quit);
}

struct Locator(Mutex<Option<std::path::PathBuf>>);
impl OsAttachmentLauncher for Locator {
    /// 禁止执行便携文件。
    fn open_path(&self, _: &Path) -> Result<(), String> { panic!() }
    /// 记录定位目标。
    fn reveal_in_folder(&self, path: &Path) -> Result<(), String> {
        *self.0.lock().unwrap() = Some(path.to_owned());
        Ok(())
    }
}

/// 便携版只定位校验后的目标文件。
#[test]
fn update_portable_reveals_without_exit() {
    let name = "LitBoard-Portable-2.1.0-x64.exe";
    let (mut state, dir) = ready(name);
    let locator = Arc::new(Locator(Mutex::new(None)));
    state.set_os_launcher(locator.clone());
    let mut fx = DispatchEffects::default();
    state.apply_verified_update(&mut fx, |_| panic!()).unwrap();
    assert_eq!(*locator.0.lock().unwrap(), Some(dir.path().join(name)));
    assert!(!fx.should_quit);
}
