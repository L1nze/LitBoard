//! 调研库领域模型：文献行、外部标识、查询参数、向量条目与统计信息。

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// 文献作者结构。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthorEntry {
    /// 作者显示名。
    pub name: String,
    /// 可选 ORCID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orcid: Option<String>,
}

/// 外部标识键值对（写入 `ext_ids` 唯一索引）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ExtId {
    /// 标识种类（如 `doi`/`openalex`/`arxiv`/`pmid`/`cnki`/`wanfang`/`cqvip`/`pubscholar`/`url`）。
    pub kind: String,
    /// 规范化后的标识值。
    pub value: String,
}

/// 摘要与片段各自的来源记录（写入 `field_provenance`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceProviders {
    /// 提供真实摘要的渠道名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abstract_provider: Option<String>,
    /// 提供网页片段或 TL;DR 的渠道名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet_provider: Option<String>,
}

/// 调研库核心文献记录（代理键 `W...` 或 `local:<hex>`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResearchWork {
    /// 代理主键（如 `W12345` 或 `local:...`）。
    pub id: String,
    /// 规范化 DOI。
    #[serde(default)]
    pub doi: String,
    /// 文献标题。
    #[serde(default)]
    pub title: String,
    /// 发表年份。
    #[serde(default)]
    pub year: Option<i32>,
    /// 发表日期（YYYY-MM-DD）。
    #[serde(default)]
    pub pubdate: String,
    /// 文献类型（如 `article`/`preprint`/`master-thesis`/`doctoral-thesis`）。
    #[serde(default)]
    pub work_type: String,
    /// 出版源 ID。
    #[serde(default)]
    pub source_id: String,
    /// 期刊或会议名称。
    #[serde(default)]
    pub source_name: String,
    /// 真实摘要正文（不与网页片段混淆）。
    #[serde(default)]
    pub abstract_text: String,
    /// 非摘要的网页片段或机器摘要。
    #[serde(default)]
    pub snippet: String,
    /// 官方落地页地址。
    #[serde(default)]
    pub page_url: String,
    /// 语种代码。
    #[serde(default)]
    pub lang: String,
    /// 被引次数。
    #[serde(default)]
    pub cited_by: i64,
    /// 是否开放获取。
    #[serde(default)]
    pub is_oa: bool,
    /// 开放获取 PDF 直链。
    #[serde(default)]
    pub oa_url: String,
    /// 作者列表。
    #[serde(default)]
    pub authors: Vec<AuthorEntry>,
    /// 引用的文献 ID 列表。
    #[serde(default)]
    pub refs: Vec<String>,
    /// 概念标签。
    #[serde(default)]
    pub concepts: Vec<String>,
    /// 关键词列表。
    #[serde(default)]
    pub keywords: Vec<String>,
    /// 附加外部标识（如中文来源原生编号、arXiv/PMID/S2 ID）。
    #[serde(default)]
    pub extra_ids: Vec<ExtId>,
    /// 摘要与片段的来源标记。
    #[serde(default)]
    pub evidence_providers: EvidenceProviders,
    /// 侧表中的全文字符数。
    #[serde(default)]
    pub fulltext_chars: usize,
}

/// 调研库查询条件。
#[derive(Debug, Clone, Default)]
pub struct WorkQuery {
    /// 检索词（支持 DOI、OpenAlex ID、空格分词 AND 检索）。
    pub q: String,
    /// 年份下限（含）。
    pub year_from: Option<i32>,
    /// 年份上限（含）。
    pub year_to: Option<i32>,
    /// 返回条数上限（默认 20，最大 100）。
    pub limit: usize,
    /// 偏移量。
    pub offset: usize,
}

/// `query_works` 返回结果（不做全量 COUNT(*)）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueryResult {
    /// 已知命中数（当 `total_is_lower_bound == true` 时表示下界）。
    pub total: usize,
    /// 是否因为取满一页而只返回下界。
    pub total_is_lower_bound: bool,
    /// 当前页命中的文献列表。
    pub works: Vec<ResearchWork>,
}

/// 批量 upsert 返回结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpsertOutcome {
    /// 处理条数。
    pub count: usize,
    /// 旧请求 ID 到最终存活 ID 的重定向映射。
    pub redirects: HashMap<String, String>,
    /// 本批被实际重建 `works_fts` 的文献 ID 列表。
    pub fts_rebuilt_ids: Vec<String>,
    /// 本批因内容变化而失效向量的文献 ID 列表。
    pub invalidated_vec_ids: Vec<String>,
}

/// 文本回填补丁（空字段不覆盖已有值）。
#[derive(Debug, Clone, Default)]
pub struct WorkTextPatch {
    /// 可选新标题。
    pub title: Option<String>,
    /// 可选新摘要。
    pub abstract_text: Option<String>,
}

/// 全文窗口读取结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FulltextWindow {
    /// 文献 ID。
    pub work_id: String,
    /// 全文总字符数。
    pub char_total: usize,
    /// 起始字符偏移。
    pub from_char: usize,
    /// 窗口正文文本。
    pub text: String,
}

/// 调研库与向量库统计摘要。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResearchStats {
    /// 文献总数。
    pub total: usize,
    /// 含非空摘要的文献数。
    pub with_abstract: usize,
    /// 不同出版源数量。
    pub sources: usize,
    /// 最早年份。
    pub min_year: Option<i32>,
    /// 最晚年份。
    pub max_year: Option<i32>,
    /// 检索历史条数。
    pub searches: usize,
    /// 向量条目数。
    pub vectors: usize,
}

/// 写入 `vec.db` 的单条向量记录。
#[derive(Debug, Clone)]
pub struct VecEntry {
    /// 文献 ID。
    pub work_id: String,
    /// 嵌入模型名。
    pub model: String,
    /// 嵌入配方版本号。
    pub recipe: i32,
    /// 嵌入内容指纹。
    pub content_hash: String,
    /// 浮点向量数据。
    pub vector: Vec<f32>,
}

/// 待嵌入队列项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingEmbedding {
    /// 文献 ID。
    pub work_id: String,
    /// 待嵌入配方文本。
    pub text: String,
    /// 内容指纹。
    pub content_hash: String,
}

/// 向量空间覆盖度。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VecCoverage {
    /// 向量表总行数。
    pub total: usize,
    /// 匹配当前 model + recipe 的向量行数。
    pub matched: usize,
}

/// 语义检索就绪状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VectorReadiness {
    /// 当前模型与配方已有可用向量。
    Ready,
    /// 未配置模型或尚无向量。
    Unconfigured,
    /// 仅存旧模型/旧配方向量，当前空间尚未构建。
    StaleModel,
}

/// 余弦相似度命中结果。
#[derive(Debug, Clone, PartialEq)]
pub struct VecHit {
    /// 命中的文献 ID。
    pub work_id: String,
    /// 余弦相似度得分（-1.0..=1.0）。
    pub score: f32,
}
