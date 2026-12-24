//! 隔离库及合成导入文件。

use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_search::FulltextStore;
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) struct TestLibrary(pub(super) PathBuf);

impl TestLibrary {
    /// 生成唯一的隔离恢复测试目录。
    pub(super) fn new() -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!(
            "lb-restore-{stamp}-{}", SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    /// 打开隔离目录对应的应用状态。
    pub(super) fn open(&self) -> AppState {
        AppState::open_library(&self.0.join("cfg"), &self.0.join("lib")).unwrap()
    }

    /// 打开隔离配置和文献库的服务连接。
    pub(super) fn reopen_service(&self) -> WorkspaceService {
        WorkspaceService::open(&self.0.join("cfg"), &self.0.join("lib")).unwrap()
    }

    /// 初始化含单篇原始文献的持久化快照。
    pub(super) fn seed(&self) {
        let mut svc = self.reopen_service();
        let snapshot = serde_json::from_str(
            r#"{"papers":[{"id":"original","title":"Original research paper"}]}"#
        ).unwrap();
        svc.replace_all(snapshot).unwrap();
    }

    /// 在测试目录写入文本文件并返回路径。
    pub(super) fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, text).unwrap();
        path
    }

    /// 生成用于整库恢复的JSON快照文件。
    pub(super) fn backup(&self) -> PathBuf {
        self.file("backup.json", r#"{"papers":[{"id":"restored","title":"Recovered research paper"}]}"#)
    }

    /// 生成用于追加导入的CSL文献数组文件。
    pub(super) fn csl(&self) -> PathBuf {
        self.file("csl.json", r#"[{"id":"new","type":"article-journal","title":"Additional research paper"}]"#)
    }

    /// 生成指定名称和正文的PDF文件。
    pub(super) fn pdf(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        let page = litboard_pdf_sys::SamplePageSpec::new(595.0, 842.0, &[text]);
        fs::write(&path, litboard_pdf_sys::build_sample_pdf(text, &[page], &[])).unwrap();
        path
    }

    /// 打开隔离文献库的全文索引存储。
    pub(super) fn fulltext(&self) -> FulltextStore {
        FulltextStore::open_library(&self.0.join("lib")).unwrap()
    }

    /// 将指定工作区快照序列化至JSON文件。
    pub(super) fn snapshot_file(&self, name: &str, value: &Value) -> PathBuf {
        self.file(name, &value.to_string())
    }
}

impl Drop for TestLibrary {
    /// 释放测试库时删除整个临时目录。
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

/// 核对界面仍只显示恢复之前的原始文献。
pub(super) fn assert_original(app: &AppState) {
    assert_eq!(app.view.visible_papers.len(), 1);
    assert_eq!(app.view.visible_papers[0].id.as_str(), "original");
}
