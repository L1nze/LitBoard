//! 附件、批注、独立笔记、目录、智能检索与标签颜色快照 DTO。

#[path = "snapshot_annotation_source.rs"]
mod annotation_source;

use litboard_types::AttachmentId;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// 区分 JSON 键缺失（None）与显式 null（Some(None)）。
pub(crate) fn deserialize_nullable_field<'de, D, T>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Some(Option::deserialize(deserializer)?))
}

/// 附件快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentSnapshot {
    /// 附件唯一标识。
    pub id: AttachmentId,
    /// 附件类型。
    pub kind: String,
    /// 文件名。
    #[serde(default)]
    pub file_name: String,
    /// 本机路径。
    #[serde(default)]
    pub path: String,
    /// SHA-256 指纹。
    #[serde(default)]
    pub fingerprint: String,
    /// 云端对象名。
    #[serde(default)]
    pub cloud_name: String,
    /// 同步签名。
    #[serde(default)]
    pub sync_signature: String,
    /// 来源库标识。
    #[serde(default)]
    pub source_library_id: String,
    /// Zotero 附件键（旧迁移记录省略）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zotero_key: Option<String>,
    /// 云端哈希（旧迁移记录省略）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_hash: Option<String>,
    /// 云端字节数（旧迁移记录省略，存在时可为 null）。
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_nullable_field"
    )]
    pub cloud_size: Option<Option<i64>>,
    /// 添加时间戳。
    #[serde(default)]
    pub added_at: i64,
}

/// 批注快照（覆盖 PDF 与 EPUB）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationSnapshot {
    /// 批注唯一标识。
    pub id: String,
    /// 批注类型。
    #[serde(rename = "type")]
    pub kind: String,
    /// 十六进制颜色。
    pub color: String,
    /// 关联附件标识。
    #[serde(default)]
    pub attachment_id: String,
    /// 批注标签。
    #[serde(default)]
    pub tags: Vec<String>,
    /// 摘录正文。
    #[serde(default)]
    pub text: String,
    /// 批注评论。
    #[serde(default)]
    pub comment: String,
    /// 几何与定位信息。
    pub position: AnnotationPositionSnapshot,
    /// 创建时间戳。
    pub created_at: i64,
    /// 更新时间戳。
    pub updated_at: i64,
    /// 来源库标识。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_library_id: Option<String>,
    /// Zotero 批注键。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zotero_key: Option<String>,
    /// 截图本地路径。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_path: Option<String>,
    /// 截图云端名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_name: Option<String>,
    /// 截图云端哈希。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_hash: Option<String>,
    /// 截图云端字节数。
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_nullable_field"
    )]
    pub cloud_size: Option<Option<i64>>,
    /// 来源解析状态。
    #[serde(flatten, with = "annotation_source")]
    pub source_status: Option<String>,
}

impl AnnotationSnapshot {
    /// 判断批注的附件归属是否未确认。
    pub fn has_unresolved_source(&self) -> bool {
        self.source_status.as_deref() == Some("unresolved")
    }
}

/// 批注位置与几何快照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationPositionSnapshot {
    /// 0 基物理页码（EPUB 可为 null）。
    pub page_index: Option<i64>,
    /// 包围矩形集合。
    #[serde(default)]
    pub rects: Vec<[f64; 4]>,
    /// EPUB CFI 锚点。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfi: Option<String>,
    /// EPUB/网页文本锚点。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_anchor: Option<TextAnchorSnapshot>,
    /// 手写批注点列。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<Vec<[f64; 2]>>,
}

/// 文本锚点快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextAnchorSnapshot {
    /// 精确匹配片段。
    pub exact: String,
    /// 前文上下文。
    #[serde(default)]
    pub prefix: String,
    /// 后文上下文。
    #[serde(default)]
    pub suffix: String,
}

/// 独立笔记快照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteSnapshot {
    /// 笔记唯一标识。
    pub id: String,
    /// 关联文献标识（主题笔记为空串）。
    #[serde(default)]
    pub paper_id: String,
    /// 来源库标识。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_library_id: Option<String>,
    /// Zotero 笔记键。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zotero_key: Option<String>,
    /// 标题。
    #[serde(default)]
    pub title: String,
    /// 正文内容。
    #[serde(default)]
    pub content: String,
    /// 格式（markdown / richtext）。
    #[serde(default = "default_note_format")]
    pub format: String,
    /// 原始 Markdown 留存。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_markdown: Option<String>,
    /// 原始 HTML 留存。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_html: Option<String>,
    /// 来源扩展元数据。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_meta: Option<BTreeMap<String, Value>>,
    /// 笔记资产列表。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets: Option<Vec<NoteAssetSnapshot>>,
    /// 创建时间戳。
    pub created_at: i64,
    /// 更新时间戳。
    pub updated_at: i64,
    /// 软删除时间戳。
    #[serde(default)]
    pub deleted_at: Option<i64>,
}

/// 笔记图片资产快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteAssetSnapshot {
    /// 消毒后的文件名。
    pub file_name: String,
    /// 本机路径。
    #[serde(default)]
    pub path: String,
    /// 云端对象名。
    #[serde(default)]
    pub cloud_name: String,
    /// 云端 SHA-256。
    #[serde(default)]
    pub cloud_hash: String,
    /// 云端字节数。
    #[serde(default)]
    pub cloud_size: Option<i64>,
    /// 添加时间戳。
    pub added_at: i64,
}

/// 文件夹快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderSnapshot {
    /// 文件夹唯一标识。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 父文件夹标识。
    #[serde(default)]
    pub parent_id: String,
    /// 排序序号。
    #[serde(default)]
    pub sort_index: i64,
    /// 更新时间戳。
    #[serde(default)]
    pub updated_at: i64,
    /// 软删除时间戳。
    #[serde(default)]
    pub deleted_at: Option<i64>,
}

/// 智能检索快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedSearchSnapshot {
    /// 智能检索唯一标识。
    pub id: String,
    /// 名称。
    pub name: String,
    /// 原始检索串。
    pub query: String,
    /// 版本化查询 AST JSON。
    #[serde(default)]
    pub ast: String,
    /// 排序序号。
    #[serde(default)]
    pub sort_index: i64,
    /// 更新时间戳。
    #[serde(default)]
    pub updated_at: i64,
    /// 软删除时间戳。
    #[serde(default)]
    pub deleted_at: Option<i64>,
}

/// 标签颜色记录快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagColorRecordSnapshot {
    /// 标签名。
    pub tag: String,
    /// 颜色值。
    pub color: String,
    /// 更新时间戳。
    #[serde(default)]
    pub updated_at: i64,
    /// 软删除时间戳。
    #[serde(default)]
    pub deleted_at: Option<i64>,
}

fn default_note_format() -> String {
    "markdown".to_owned()
}
