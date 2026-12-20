//! 工作区、文献与附件快照 DTO，与 JS `db.loadState()` 字段同构。

use crate::snapshot_entities::{
    AnnotationSnapshot, AttachmentSnapshot, FolderSnapshot, NoteSnapshot, SavedSearchSnapshot,
    TagColorRecordSnapshot,
};
use litboard_types::PaperId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// 完整工作区快照（对应 `LitModel.normalizeWorkspace` 输出）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSnapshot {
    /// 文献列表（含墓碑条目）。
    #[serde(default)]
    pub papers: Vec<PaperSnapshot>,
    /// 顶层独立笔记列表（含墓碑条目）。
    #[serde(default)]
    pub notes: Vec<NoteSnapshot>,
    /// 文件夹列表（含墓碑条目）。
    #[serde(default)]
    pub folders: Vec<FolderSnapshot>,
    /// 智能检索列表（含墓碑条目）。
    #[serde(default)]
    pub saved_searches: Vec<SavedSearchSnapshot>,
    /// 有效标签颜色映射。
    #[serde(default)]
    pub tag_colors: BTreeMap<String, String>,
    /// 标签颜色完整记录（含墓碑）。
    #[serde(default)]
    pub tag_color_records: Vec<TagColorRecordSnapshot>,
}

/// 文献条目快照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaperSnapshot {
    /// 文献唯一标识。
    pub id: PaperId,
    /// 引用键。
    #[serde(default)]
    pub key: String,
    /// 是否钉住引用键。
    #[serde(default)]
    pub key_pinned: bool,
    /// 规范化条目类型。
    #[serde(default = "default_entry_type")]
    pub entry_type: String,
    /// 原始自定义类型。
    #[serde(default)]
    pub source_type: String,
    /// 导入源类型。
    #[serde(default)]
    pub original_type: String,
    /// BibTeX 风格。
    #[serde(default = "default_bibtex_flavor")]
    pub bibtex_flavor: String,
    /// 标题。
    #[serde(default)]
    pub title: String,
    /// 结构化创作者列表。
    #[serde(default)]
    pub creators: Vec<CreatorSnapshot>,
    /// 作者兼容投影。
    #[serde(default)]
    pub authors: Vec<String>,
    /// 完整或部分出版日期。
    #[serde(default)]
    pub date: String,
    /// 访问日期。
    #[serde(default)]
    pub access_date: String,
    /// 出版年份投影。
    #[serde(default)]
    pub year: Option<i64>,
    /// 期刊或会议名。
    #[serde(default)]
    pub venue: String,
    /// 卷号。
    #[serde(default)]
    pub volume: String,
    /// 期号。
    #[serde(default)]
    pub issue: String,
    /// 页码范围。
    #[serde(default)]
    pub pages: String,
    /// 出版商。
    #[serde(default)]
    pub publisher: String,
    /// 出版地。
    #[serde(default)]
    pub place: String,
    /// 丛书名。
    #[serde(default)]
    pub series: String,
    /// 期刊缩写。
    #[serde(default)]
    pub journal_abbreviation: String,
    /// ISSN。
    #[serde(default)]
    pub issn: String,
    /// ISBN。
    #[serde(default)]
    pub isbn: String,
    /// 版次。
    #[serde(default)]
    pub edition: String,
    /// 语种。
    #[serde(default)]
    pub language: String,
    /// 额外 BibTeX 字段。
    #[serde(default)]
    pub bibtex_extra: BTreeMap<String, String>,
    /// DOI。
    #[serde(default)]
    pub doi: String,
    /// 链接。
    #[serde(default)]
    pub url: String,
    /// 摘要。
    #[serde(rename = "abstract", default)]
    pub abstract_text: String,
    /// 被引次数。
    #[serde(default)]
    pub citations: Option<i64>,
    /// 引文数据来源。
    #[serde(default)]
    pub citation_source: String,
    /// 引文更新时间。
    #[serde(default)]
    pub citation_updated_at: String,
    /// 开放获取链接。
    #[serde(default)]
    pub oa_url: String,
    /// OpenAlex 标识链接。
    #[serde(default)]
    pub openalex_id: String,
    /// 主 PDF 文件名投影。
    #[serde(default)]
    pub pdf_file_name: String,
    /// 主 PDF 路径投影。
    #[serde(default)]
    pub pdf_path: String,
    /// 主 PDF 指纹投影。
    #[serde(default)]
    pub pdf_fingerprint: String,
    /// 主 PDF 云端对象名投影。
    #[serde(default)]
    pub pdf_cloud_name: String,
    /// 主 PDF 同步签名投影。
    #[serde(default)]
    pub pdf_sync_signature: String,
    /// 附件列表。
    #[serde(default)]
    pub attachments: Vec<AttachmentSnapshot>,
    /// 来源库标识。
    #[serde(default)]
    pub source_library_id: String,
    /// 来源扩展元数据。
    #[serde(default)]
    pub source_meta: BTreeMap<String, Value>,
    /// Zotero 条目键。
    #[serde(default)]
    pub zotero_key: String,
    /// Zotero 附件键。
    #[serde(default)]
    pub zotero_attachment_key: String,
    /// 所属有效目录 ID 列表。
    #[serde(default)]
    pub folder_ids: Vec<String>,
    /// 关联文献 ID 列表。
    #[serde(default)]
    pub related_ids: Vec<String>,
    /// 调研库关联 ID 列表。
    #[serde(default)]
    pub research_ids: Vec<String>,
    /// 标签列表。
    #[serde(default)]
    pub tags: Vec<String>,
    /// 阅读状态。
    #[serde(default = "default_status")]
    pub status: String,
    /// 评分（0-5）。
    #[serde(default)]
    pub rating: i64,
    /// 首条未删笔记内容投影。
    #[serde(default)]
    pub notes: String,
    /// 批注列表。
    #[serde(default)]
    pub pdf_annotations: Vec<AnnotationSnapshot>,
    /// 期刊分区信息。
    #[serde(default)]
    pub journal_rank: Option<JournalRankSnapshot>,
    /// 期刊分区核验时间戳。
    #[serde(default)]
    pub journal_rank_checked_at: Option<i64>,
    /// 入库时间戳。
    #[serde(default)]
    pub added_at: i64,
    /// 更新时间戳。
    #[serde(default)]
    pub updated_at: i64,
    /// 最近阅读时间戳。
    #[serde(default)]
    pub last_read_at: Option<i64>,
    /// 软删除时间戳。
    #[serde(default)]
    pub deleted_at: Option<i64>,
}

/// 结构化创作者快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatorSnapshot {
    /// 创作者角色。
    pub creator_type: String,
    /// 姓氏或中文全名。
    pub family: String,
    /// 名字。
    pub given: String,
    /// 机构全名。
    pub name: String,
}

/// 期刊分区快照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalRankSnapshot {
    /// 期刊缩写。
    #[serde(default)]
    pub abbr: String,
    /// JCR 分区。
    #[serde(default)]
    pub jcr: String,
    /// 中科院分区。
    #[serde(default)]
    pub cas: String,
    /// 中科院 Top 标记。
    #[serde(default)]
    pub cas_top: String,
    /// 学科评估/自定义分区。
    #[serde(default)]
    pub xr: String,
    /// Top 标记。
    #[serde(default)]
    pub xr_top: String,
    /// 北核标记。
    #[serde(default)]
    pub beihe: String,
    /// 影响因子。
    #[serde(default)]
    pub imf: Option<f64>,
    /// JCI 指数。
    #[serde(default)]
    pub jci: Option<f64>,
    /// 更新时间戳。
    #[serde(default)]
    pub updated_at: Option<i64>,
}

fn default_entry_type() -> String {
    "article".to_owned()
}

fn default_bibtex_flavor() -> String {
    "bibtex".to_owned()
}

fn default_status() -> String {
    "unread".to_owned()
}
