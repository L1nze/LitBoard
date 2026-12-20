//! 顶层交互式 PDF / EPUB 阅读器视图投影与意图动作定义。

use crate::state_types::PaperAnnotationView;
use cpui::Bitmap;
use litboard_types::PaperId;

/// 顶层打开的 PDF / EPUB 交互式阅读标签页投影。
#[derive(Debug, Clone, PartialEq)]
pub struct ReaderTabView {
    /// 标签唯一标识。
    pub id: String,
    /// 关联文献标识。
    pub paper_id: PaperId,
    /// 标签显示标题。
    pub title: String,
    /// 格式标识（`PDF` / `EPUB`）。
    pub kind: String,
    /// 当前 0 基页码或章节索引。
    pub page_index: usize,
    /// 总页数或总章节数。
    pub page_count: usize,
    /// 当前页抽取的纯文本内容。
    pub page_text: String,
    /// 当前页光栅化后的 RGBA 位图（`None` 时自动回退文本视图）。
    pub page_bitmap: Option<Bitmap>,
    /// 缩放百分比（50–250，默认 100）。
    pub zoom_pct: u16,
    /// 是否处于「图文画面」位图渲染模式（否则为「纯文本选词」模式）。
    pub bitmap_mode: bool,
    /// 工具栏页码跳转输入框草稿。
    pub page_jump_input: String,
    /// 大纲目录标题列表。
    pub outline: Vec<String>,
    /// 文内搜索框内容。
    pub search_query: String,
    /// 文内搜索命中摘要。
    pub search_hits: Vec<String>,
    /// 当前选区/摘录文本草稿（供新建批注、摘录进笔记或翻译共用）。
    pub excerpt_text: String,
    /// 新建批注或摘录附加评论草稿。
    pub excerpt_comment: String,
    /// 批注类型（`highlight` / `underline` / `note`）。
    pub annot_kind: String,
    /// 批注颜色十六进制 RGB。
    pub annot_color_hex: u32,
    /// 创建批注时是否同步写回本地 PDF 文件。
    pub write_back_pdf: bool,
    /// 划词翻译目标语言（`zh-CN` / `en`）。
    pub translate_target_lang: String,
    /// 可选翻译 API Key（留空走免费接口）。
    pub translate_api_key: String,
    /// 最近一次翻译结果正文。
    pub translate_result: String,
    /// 翻译状态或错误信息提示。
    pub translate_status: String,
    /// 是否正在执行 OCR 任务。
    pub ocr_running: bool,
    /// OCR 进度百分比（0–100）。
    pub ocr_progress_pct: u8,
    /// OCR 状态文案。
    pub ocr_status: String,
    /// 当前文献全部批注列表（实时同步 SQLite）。
    pub annotations: Vec<PaperAnnotationView>,
}

/// 阅读器交互动作集合（挂载于 `UiAction::Reader`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReaderAction {
    /// 跳转到指定 1 基页码。
    JumpToPage {
        /// 标签 ID。
        tab_id: String,
        /// 目标 1 基页码。
        page_1based: usize,
    },
    /// 调整缩放百分比（50–250）并重渲染页面位图。
    SetZoom {
        /// 标签 ID。
        tab_id: String,
        /// 目标缩放百分比。
        zoom_pct: u16,
    },
    /// 切换「图文画面」与「纯文本选词」视图模式。
    ToggleViewMode {
        /// 标签 ID。
        tab_id: String,
        /// `true` 为图文画面，`false` 为纯文本选词。
        bitmap_mode: bool,
    },
    /// 在当前页创建高亮/下划线/笔记批注并持久化到 SQLite（可选写回 PDF）。
    CreateAnnotation {
        /// 标签 ID。
        tab_id: String,
        /// 批注类型（`highlight` / `underline` / `note`）。
        kind: String,
        /// 批注十六进制色值。
        color_hex: u32,
        /// 摘录正文。
        text: String,
        /// 评论备注。
        comment: String,
        /// 是否尝试写回本地 PDF。
        write_back_pdf: bool,
    },
    /// 将选中段落或批注一键摘录进当前文献笔记（追加或新建关联笔记）。
    ExcerptToNote {
        /// 关联文献 ID。
        paper_id: PaperId,
        /// 摘录正文。
        text: String,
        /// 附加评论。
        comment: String,
        /// `true` 新建独立关联笔记，`false` 追加到主笔记。
        create_new_note: bool,
    },
    /// 调用纯 Rust 翻译客户端翻译选中文本。
    TranslateSelection {
        /// 标签 ID。
        tab_id: String,
        /// 待翻译文本。
        text: String,
        /// 目标语言（如 `zh-CN` / `en`）。
        target_lang: String,
        /// 可选 API Key。
        api_key: String,
    },
    /// 复制译文或摘录文本到剪贴板。
    CopyText(String),
    /// 触发本页或全文 OCR 识别并回写 `FulltextStore`。
    RunOcr {
        /// 标签 ID。
        tab_id: String,
        /// `true` 识别全文，`false` 仅识别当前页。
        full_document: bool,
    },
    /// 取消当前正在运行的 OCR 任务。
    CancelOcr {
        /// 标签 ID。
        tab_id: String,
    },
}
