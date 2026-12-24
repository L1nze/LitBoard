//! 保存回执、冲突信息及数据库错误。

use crate::{RemovedId, WorkspaceSignatures};
use std::fmt;

/// 数据库错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DbError {
    /// 损坏或孤儿 WAL。
    Corrupt(String),
    /// 并发保存冲突。
    Conflict(Vec<SaveConflict>),
    /// 常规读写错误。
    Io(String),
}

impl fmt::Display for DbError {
    /// 保留前端可识别的错误码。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Corrupt(msg) => write!(f, "LITBOARD_DB_CORRUPT: {msg}"),
            Self::Conflict(items) => {
                let list: Vec<_> = items.iter().map(|c| format!("{}:{}", c.collection, c.id)).collect();
                write!(f, "LITBOARD_CONFLICT: {}", list.join(", "))
            }
            Self::Io(msg) => write!(f, "db error: {msg}"),
        }
    }
}

impl std::error::Error for DbError {}

/// 单条增量保存冲突记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveConflict {
    /// 集合名。
    pub collection: &'static str,
    /// 冲突实体主键。
    pub id: String,
}

/// 增量保存回执。
#[derive(Debug, Clone, Default)]
pub struct SaveReceipt {
    /// 已删除的实体主键。
    pub removed: Vec<RemovedId>,
    /// 实际落盘的文献标识，true 表示新建或从回收站恢复为活跃文献。
    pub saved_papers: Vec<(String, bool)>,
    /// 本次写入文献数。
    pub papers_written: usize,
    /// 本次写入笔记数。
    pub notes_written: usize,
    /// 本次写入目录数。
    pub folders_written: usize,
    /// 本次写入智能检索数。
    pub searches_written: usize,
    /// 本次写入标签颜色数。
    pub tag_colors_written: usize,
    /// 并发冲突列表。
    pub conflicts: Vec<SaveConflict>,
    /// 全量保存返回全集，增量返回写入子集。
    pub signatures: WorkspaceSignatures,
}

impl SaveReceipt {
    /// 返回并发冲突错误码。
    pub fn error_code(&self) -> Option<&'static str> {
        (!self.conflicts.is_empty()).then_some("LITBOARD_CONFLICT")
    }

    /// 将回执中的并发冲突转为错误。
    pub fn into_result(self) -> Result<Self, DbError> {
        if self.conflicts.is_empty() { Ok(self) } else { Err(DbError::Conflict(self.conflicts)) }
    }

    /// 避免删除与相关投影写入部分成功。
    pub(crate) fn check_deletions(&self) -> Result<(), DbError> {
        if !self.removed.is_empty() && !self.conflicts.is_empty() {
            return Err(DbError::Conflict(self.conflicts.clone()));
        }
        Ok(())
    }
}
