//! LitBoard 平台能力抽象层：单实例、窗口生命周期、深链、凭据与系统入口。

#![forbid(unsafe_code)]

pub mod credentials;
pub mod deep_link;
pub mod services;
pub mod single_instance;
pub mod window;

pub use credentials::{CredentialStore, MemoryCredentialStore};
pub use deep_link::{DeepLinkTarget, open_external_url, parse_litboard_url, safe_external_url};
pub use services::{
    ClipboardAction, DialogRequest, OfflineUpdateService, PlatformError, UpdateService,
    UpdateStatus,
};
pub use single_instance::{
    AcquireOutcome, SecondInstanceMessage, SingleInstanceGuard, acquire_or_forward,
};
pub use window::{CloseDecision, WindowConfig, WindowLifecycleState};

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    /// 验证协议解析和网页安全边界。
    #[test]
    fn parses_valid_litboard_deep_links_and_blocks_unsafe_urls() {
        let parsed = parse_litboard_url("LITBOARD://open/paper/p_active_1?attachment=att_1&annotation=ann_2&page=3#top");
        assert_eq!(parsed, Some(DeepLinkTarget::Paper {
            paper_id: litboard_types::PaperId::new("p_active_1").expect("id"),
            attachment_id: "att_1".into(), annotation_id: "ann_2".into(), page: 3, epubcfi: String::new(),
        }));
        assert!(parse_litboard_url("litboard://open/output/s123/o0123456789abcdef0123456789abcdef").is_some());
        assert!(parse_litboard_url("litboard://open/item-file/p_1/att_1").is_some());
        assert!(parse_litboard_url("litboard://open/session-file/s123/notes.md").is_some());
        assert!(parse_litboard_url("litboard://open/session-file/s123/..").is_none());
        assert!(parse_litboard_url("litboard://output/bad_old_prefix").is_none());
        assert!(parse_litboard_url("litboard://open/paper/../evil").is_none());
        assert_eq!(safe_external_url("https://example.org/search?a=1&b=2"), Some("https://example.org/search?a=1&b=2".into()));
        assert!(safe_external_url("https://").is_none());
        assert!(safe_external_url("https://example.org/\"calc\"").is_none());
        assert!(safe_external_url("javascript:alert(1)").is_none());
        assert!(safe_external_url("file:///C:/Windows/win.ini").is_none());
    }

    #[test]
    fn single_instance_forwards_deep_link_to_primary() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).expect("time").as_nanos();
        let dir = std::env::temp_dir().join(format!("litboard-si-{stamp}"));
        let received: Arc<Mutex<Vec<SecondInstanceMessage>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&received);
        let primary = acquire_or_forward(&dir, &[], move |msg| sink.lock().expect("lock").push(msg))
            .expect("primary acquire");
        let _guard = match primary {
            AcquireOutcome::Primary(g) => g,
            AcquireOutcome::ForwardedToPrimary => panic!("expected primary"),
        };
        let args = vec!["litboard".into(), "litboard://open/paper/p_01?page=5".into()];
        let second = acquire_or_forward(&dir, &args, |_| {}).expect("second forward");
        assert!(matches!(second, AcquireOutcome::ForwardedToPrimary));
        std::thread::sleep(Duration::from_millis(80));
        let msgs = received.lock().expect("lock");
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].deep_links.len(), 1);
        drop(msgs);
        drop(_guard);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn window_lifecycle_and_credentials_enforce_contracts() {
        let win = WindowConfig::default();
        assert_eq!((win.width, win.height), (1600, 900));
        let mut life = WindowLifecycleState { dirty: true, ..WindowLifecycleState::default() };
        assert_eq!(life.on_close_requested(), CloseDecision::ConfirmDiscard);
        assert!(life.confirming_close);
        life.confirm_discard();
        assert_eq!(life.on_close_requested(), CloseDecision::AllowClose);

        let store = MemoryCredentialStore::new();
        store.set("webdav:pass", "secret").expect("set");
        assert_eq!(store.get("webdav:pass").expect("get").as_deref(), Some("secret"));
        store.delete("webdav:pass").expect("delete");
        assert_eq!(store.get("webdav:pass").expect("get"), None);
    }
}
