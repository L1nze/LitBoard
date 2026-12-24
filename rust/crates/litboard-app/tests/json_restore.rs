//! JSON 备份恢复与普通文献导入的隔离回归测试。

#[path = "json_restore/support.rs"]
mod support;
#[path = "json_restore/selection.rs"]
mod selection;
#[path = "json_restore/persistence.rs"]
mod persistence;
#[path = "json_restore/fulltext.rs"]
mod fulltext;
#[path = "json_restore/folder.rs"]
mod folder;
#[path = "json_restore/dialog.rs"]
mod dialog;
