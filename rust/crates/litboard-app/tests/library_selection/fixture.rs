//! 多选测试的独立 SQLite 样本与操作辅助。

use litboard_app::AppState;
use litboard_library::WorkspaceService;
use litboard_model::WorkspaceSnapshot;
use litboard_types::PaperId;
use litboard_ui::{SelectionAction, UiAction};
use serde_json::json;
use std::collections::BTreeSet;
use tempfile::TempDir;

pub(super) struct Fixture(pub(super) TempDir);

impl Fixture {
    /// 初始化独立目录树、直接和交叉归属的文献样本。
    pub(super) fn new() -> Self {
        let f = Self(tempfile::tempdir().unwrap());
        let ws = serde_json::from_value(json!({"folders":[
            {"id":"A","name":"Folder A","sortIndex":0},{"id":"B","name":"Folder B","sortIndex":1},
            {"id":"C","name":"Folder C","sortIndex":2},{"id":"A1","name":"Folder A1","parentId":"A","sortIndex":0},
            {"id":"A2","name":"Folder A2","parentId":"A","sortIndex":1}
        ],"papers":[
            {"id":"pA","title":"Paper Alpha","folderIds":["A"],"addedAt":1},
            {"id":"pA1","title":"Paper Child","folderIds":["A1"],"addedAt":2},
            {"id":"pB","title":"Paper Beta","folderIds":["B"],"addedAt":3},
            {"id":"pC","title":"Paper Gamma","folderIds":["C"],"addedAt":4},
            {"id":"pBoth","title":"Paper Both","folderIds":["A2","B"],"addedAt":5},
            {"id":"pUnfiled","title":"Paper Unfiled","addedAt":6}
        ]})).unwrap();
        f.service().replace_all(ws).unwrap();
        f
    }
    /// 打开样本的独立工作区服务。
    pub(super) fn service(&self) -> WorkspaceService {
        WorkspaceService::open(self.0.path(), self.0.path()).unwrap()
    }
    /// 通过正常入口打开样本文献库。
    pub(super) fn app(&self) -> AppState {
        AppState::open_library(self.0.path(), self.0.path()).unwrap()
    }
    /// 重新打开数据库读取实际持久化快照。
    pub(super) fn snapshot(&self) -> WorkspaceSnapshot {
        self.service().workspace().clone()
    }
}

/// 发出普通单选目录操作。
pub(super) fn single(app: &mut AppState, id: &str) {
    app.dispatch(UiAction::SelectFolder(Some(id.into())));
}
/// 发出带修饰键的目录选择操作。
pub(super) fn folder(app: &mut AppState, id: &str, additive: bool, range: bool) {
    app.dispatch(UiAction::Selection(SelectionAction::Folder {
        id: id.into(),
        additive,
        range,
    }));
}
/// 发出带修饰键的文献行选择操作。
pub(super) fn paper(app: &mut AppState, id: &PaperId, additive: bool, range: bool) {
    app.dispatch(UiAction::Selection(SelectionAction::Paper {
        id: id.clone(),
        additive,
        range,
    }));
}
/// 获取实际选中的目录 ID 集合。
pub(super) fn selected(app: &AppState) -> BTreeSet<&str> {
    app.view
        .selected_folders
        .iter()
        .map(String::as_str)
        .collect()
}
/// 获取当前可见文献 ID 集合。
pub(super) fn visible(app: &AppState) -> BTreeSet<&str> {
    app.view
        .visible_papers
        .iter()
        .map(|p| p.id.as_str())
        .collect()
}
/// 构造用于比较的有序 ID 集合。
pub(super) fn set(items: &[&'static str]) -> BTreeSet<&'static str> {
    items.iter().copied().collect()
}
