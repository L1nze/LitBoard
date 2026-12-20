//! 批注与文档内搜索命中类型，兼容既有 PDF 与 EPUB 批注格式及指纹规则。

use serde::{Deserialize, Serialize};

/// 批注类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnnotationKind {
    /// 文本高亮。
    Highlight,
    /// 下划线。
    Underline,
    /// 便签批注。
    Note,
    /// 区域截图批注。
    Snapshot,
    /// 手写墨迹批注。
    Ink,
}

impl AnnotationKind {
    /// 返回小写类型标识串。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Highlight => "highlight",
            Self::Underline => "underline",
            Self::Note => "note",
            Self::Snapshot => "snapshot",
            Self::Ink => "ink",
        }
    }
}

/// EPUB 文本上下文锚点（CFI 失效时的回退定位依据）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextAnchor {
    /// 精确匹配文本。
    pub exact: String,
    /// 前文上下文。
    #[serde(default)]
    pub prefix: String,
    /// 后文上下文。
    #[serde(default)]
    pub suffix: String,
    /// 可选章内字符偏移提示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<usize>,
}

/// 批注定位与几何信息。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationPosition {
    /// 0 基物理页索引（EPUB 可为 None）。
    pub page_index: Option<usize>,
    /// PDF 坐标系矩形集合 `[x0, y0, x1, y1]`。
    #[serde(default)]
    pub rects: Vec<[f64; 4]>,
    /// EPUB CFI 定位串。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfi: Option<String>,
    /// EPUB 文本锚点。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_anchor: Option<TextAnchor>,
    /// 手写批注轨迹点列 `[x, y]`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<Vec<[f64; 2]>>,
}

/// 统一阅读器批注结构。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderAnnotation {
    /// 批注唯一标识。
    pub id: String,
    /// 批注类型。
    #[serde(rename = "type")]
    pub kind: AnnotationKind,
    /// 十六进制颜色（如 `#ffd400`）。
    pub color: String,
    /// 关联附件标识。
    #[serde(default)]
    pub attachment_id: String,
    /// 批注标签列表。
    #[serde(default)]
    pub tags: Vec<String>,
    /// 摘录正文。
    #[serde(default)]
    pub text: String,
    /// 评论备注。
    #[serde(default)]
    pub comment: String,
    /// 批注位置与几何信息。
    pub position: AnnotationPosition,
    /// 创建时间戳（毫秒）。
    pub created_at: i64,
    /// 更新时间戳（毫秒）。
    pub updated_at: i64,
    /// 截图批注本地路径。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_path: Option<String>,
    /// 来源库标识。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_library_id: Option<String>,
    /// Zotero 批注键。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zotero_key: Option<String>,
    /// 来源解析状态。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_status: Option<String>,
}

impl ReaderAnnotation {
    /// 生成与既有基线一致的批注去重指纹。
    pub fn fingerprint(&self) -> String {
        let page = self
            .position
            .page_index
            .map(|p| p.to_string())
            .unwrap_or_default();
        let rect_str = self
            .position
            .rects
            .first()
            .map(|r| {
                format!(
                    "{},{},{},{}",
                    js_round(r[0]),
                    js_round(r[1]),
                    js_round(r[2]),
                    js_round(r[3])
                )
            })
            .unwrap_or_default();
        format!(
            "{}|{}|{}|{}",
            self.kind.as_str(),
            page,
            rect_str,
            self.text.trim()
        )
    }
}

/// 对齐 JavaScript `Math.round`（半数向正无穷舍入）。
fn js_round(v: f64) -> i64 {
    (v + 0.5).floor() as i64
}

/// 搜索命中在单个文本项中的字符区间。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchFragment {
    /// 对应 `TextGeometry.items` 的下标。
    pub item_index: usize,
    /// 起始字符索引（含）。
    pub start: usize,
    /// 结束字符索引（不含）。
    pub end: usize,
}

/// 文档内搜索单条命中。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentSearchHit {
    /// 0 基页索引或 EPUB spine 章节索引。
    pub page_index: usize,
    /// 1 基展示页码。
    pub page: usize,
    /// 该页或本条包含的命中次数。
    pub count: usize,
    /// 命中的原文片段。
    pub text: String,
    /// 上下文摘要。
    #[serde(default)]
    pub excerpt: String,
    /// 对应的文本项定位片段列表。
    #[serde(default)]
    pub fragments: Vec<SearchFragment>,
    /// EPUB 命中对应的 CFI。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfi: Option<String>,
    /// EPUB 命中对应的文本锚点。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_anchor: Option<TextAnchor>,
}

/// 文档内搜索选项。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchOptions {
    /// 是否区分大小写。
    pub case_sensitive: bool,
    /// 是否全字匹配。
    pub whole_word: bool,
    /// 最大返回命中条数。
    pub limit: usize,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            case_sensitive: false,
            whole_word: false,
            limit: 500,
        }
    }
}
