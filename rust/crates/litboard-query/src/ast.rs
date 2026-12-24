//! 版本化查询 AST 节点与错误类型定义（对齐 `js/query.js`）。

use serde::{Deserialize, Serialize};
use std::fmt;

pub use crate::parser::parse_query;

/// 当前查询 AST 协议版本。
pub const QUERY_AST_VERSION: u32 = 1;

/// 数值与日期比较运算符。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CmpOp {
    /// 等于或子串匹配。
    Eq,
    /// 大于。
    Gt,
    /// 大于等于。
    Ge,
    /// 小于。
    Lt,
    /// 小于等于。
    Le,
}

/// 跨层级子条件（`ann(...)` 或 `note(...)` 组内单条约束）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubCond {
    /// 目标子字段名（为空表示全文子串匹配）。
    pub field: String,
    /// 比较运算符。
    pub op: CmpOp,
    /// 匹配值。
    pub value: String,
    /// 是否对该子条件取反（`!field:value`）。
    #[serde(default)]
    pub negated: bool,
}

/// 组内条件的目标对象类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ObjectScope {
    /// 批注。
    Annotation,
    /// 笔记。
    Note,
    /// 附件。
    Attachment,
}

/// 版本化查询表达式树节点。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum QueryExpr {
    /// 逻辑与。
    And {
        /// 子表达式列表。
        children: Vec<QueryExpr>,
    },
    /// 逻辑或。
    Or {
        /// 子表达式列表。
        children: Vec<QueryExpr>,
    },
    /// 逻辑非。
    Not {
        /// 取反目标表达式。
        child: Box<QueryExpr>,
    },
    /// 跨字段自由词或短语搜索。
    Term {
        /// 检索词。
        value: String,
    },
    /// 正则表达式（不折叠 Unicode 原文）。
    Regex {
        /// 已验证的正则模式。
        pattern: crate::QueryRegex,
    },
    /// 字段条件（支持 `:` / `>=` / `>` / `<=` / `<`）。
    Field {
        /// 规范化字段名。
        field: String,
        /// 比较符。
        op: CmpOp,
        /// 目标值。
        value: String,
    },
    /// 数量比较。
    Count {
        /// 对象集合。
        target: String,
        /// 比较符。
        op: CmpOp,
        /// 目标数量。
        value: i64,
    },
    /// 存在性判断（`has:pdf|notes|doi|abstract|annotations|epub`）。
    Has {
        /// 目标维度。
        target: String,
    },
    /// 缺失判断（`missing:doi|venue|abstract|lastread`）。
    Missing {
        /// 目标维度。
        target: String,
    },
    /// 状态快捷过滤（`is:unread|reading|read|trash`）。
    Is {
        /// 目标状态。
        state: String,
    },
    /// 文件夹名称过滤（含子文件夹）。
    Folder {
        /// 文件夹名称或 ID。
        name: String,
    },
    /// 按稳定文件夹 ID 匹配其子树。
    FolderId {
        /// 文件夹 ID。
        id: String,
    },
    /// 批注跨层级条件组（组内所有条件须由同一批注满足）。
    AnnGroup {
        /// 批注子条件集合。
        conds: Vec<SubCond>,
    },
    /// 笔记跨层级条件组（组内所有条件须由同一笔记满足）。
    NoteGroup {
        /// 笔记子条件集合。
        conds: Vec<SubCond>,
    },
    /// 同一对象内执行任意布尔表达式。
    ObjectGroup {
        /// 对象类型。
        scope: ObjectScope,
        /// 组内表达式。
        child: Box<QueryExpr>,
    },
}

/// 版本化查询 AST 顶层封装。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryAst {
    /// AST 版本号。
    pub version: u32,
    /// 根表达式（空查询为 `None`）。
    pub root: Option<QueryExpr>,
}

/// 查询解析错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryError(pub String);

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for QueryError {}
