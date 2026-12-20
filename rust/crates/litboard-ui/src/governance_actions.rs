//! 治理工具与批量操作意图动作枚举及可视化查询表达式编译函数。

use crate::governance_types::{BulkEditDraft, QueryCondRow, QueryField, QueryJoin};
use crate::state_types::ExportFormat;
use litboard_types::PaperId;

/// 治理工具与批量操作意图动作集合。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GovAction {
    /// 勾选或取消勾选单篇文献。
    ToggleCheckPaper(PaperId),
    /// 全选当前筛选结果中的所有文献。
    SelectAllVisible,
    /// 清空全部多选勾选。
    ClearChecked,
    /// 批量向已选文献追加单个标签。
    BulkAddTag(String),
    /// 批量将已选文献移入指定文件夹。
    BulkAddToFolder(String),
    /// 应用批量字段编辑草稿到全部已选文献。
    ApplyBulkEdit(BulkEditDraft),
    /// 导出已选文献集合为指定格式并复制到剪贴板。
    BulkExport(ExportFormat),
    /// 批量软删除已选文献至回收站。
    BulkSoftDelete,
    /// 回收站内批量恢复已选文献。
    BulkRestore,
    /// 回收站内批量彻底永久删除已选文献。
    BulkPurge,
    /// 打开并扫描库内重复文献分组。
    OpenDedupe,
    /// 合并单个重复分组并软删除其余重复项。
    MergeDedupeGroup {
        /// 保留主条目 ID。
        keep_id: PaperId,
        /// 待并入并软删除的重复条目 ID 列表。
        dup_ids: Vec<PaperId>,
    },
    /// 一键合并全部查重分组。
    MergeAllDedupe,
    /// 打开并扫描全库作者变体分组。
    OpenAuthorMerge,
    /// 将多个作者变体统一合并为规范作者名。
    MergeAuthors {
        /// 待替换的作者变体列表。
        variants: Vec<String>,
        /// 目标规范作者名。
        canonical: String,
    },
    /// 打开标签管理弹窗。
    OpenTagManager,
    /// 重命名全库指定标签并迁移颜色记录。
    RenameTag {
        /// 原标签名。
        from: String,
        /// 新标签名。
        to: String,
    },
    /// 将多个源标签合并为一个目标标签。
    MergeTags {
        /// 待合并源标签列表。
        sources: Vec<String>,
        /// 目标标签名。
        target: String,
    },
    /// 修改指定标签颜色并持久化到 `tag_color_records`。
    SetTagColor {
        /// 标签名。
        tag: String,
        /// 十六进制 RGB 颜色值。
        color_hex: u32,
    },
    /// 删除全库中的指定标签及其颜色记录。
    DeleteTag(String),
    /// 添加两篇文献之间的双向 `related_ids` 互链。
    LinkRelatedPaper {
        /// 当前文献 ID。
        source_id: PaperId,
        /// 目标关联文献 ID。
        target_id: PaperId,
    },
    /// 解除两篇文献之间的双向 `related_ids` 互链。
    UnlinkRelatedPaper {
        /// 当前文献 ID。
        source_id: PaperId,
        /// 目标关联文献 ID。
        target_id: PaperId,
    },
    /// 复制单条通知记录详情到剪贴板。
    CopyIssue(String),
    /// 清空通知中心全部记录。
    ClearIssues,
    /// 将当前搜索表达式保存为命名智能检索（持久化 SQLite `saved_searches`）。
    SaveCurrentSearch {
        /// 智能检索名称。
        name: String,
        /// 查询表达式。
        query: String,
    },
    /// 删除指定已保存智能检索。
    DeleteSavedSearch(String),
    /// 按模板批量重命名选中含本地 PDF 的磁盘文件并同步 SQLite 附件路径。
    BulkRenamePdfs {
        /// 重命名模板（默认 `{author} - {year} - {title}`）。
        template: String,
    },
    /// 二次确认后清空当前 SQLite 文献库全部数据。
    ClearAllData,
}

/// 将查询构建器多行条件实时编译为合法 `litboard-query` 检索表达式。
pub fn build_query_expression(rows: &[QueryCondRow]) -> String {
    let mut out = String::new();
    for row in rows {
        let Some(atom) = format_query_atom(row) else { continue };
        let term = if row.join == QueryJoin::Not { format!("!{atom}") } else { atom };
        if out.is_empty() {
            out.push_str(&term);
        } else if row.join == QueryJoin::Or {
            out.push_str(" OR ");
            out.push_str(&term);
        } else {
            out.push_str(" AND ");
            out.push_str(&term);
        }
    }
    out
}

/// 格式化单行条件为 `litboard-query` 原子片段。
fn format_query_atom(row: &QueryCondRow) -> Option<String> {
    let val = row.value.trim();
    if val.is_empty() {
        return None;
    }
    let quoted = if val.chars().any(char::is_whitespace) { format!("\"{val}\"") } else { val.to_owned() };
    let atom = match row.field {
        QueryField::Title => format!("title:{quoted}"),
        QueryField::Author => format!("author:{quoted}"),
        QueryField::Year => {
            let op = match row.op.as_str() {
                ">=" | "<=" | ">" | "<" => row.op.as_str(),
                _ => ":",
            };
            format!("year{op}{val}")
        }
        QueryField::Venue => format!("venue:{quoted}"),
        QueryField::Tag => format!("tag:{quoted}"),
        QueryField::Status => format!("status:{val}"),
        QueryField::Missing => format!("missing:{val}"),
        QueryField::Annotation => format!("ann(text:{quoted})"),
        QueryField::Note => format!("note({quoted})"),
    };
    Some(atom)
}
