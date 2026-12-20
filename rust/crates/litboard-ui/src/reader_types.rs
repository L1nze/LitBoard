//! 顶层交互式 PDF / EPUB 阅读器视图投影与意图动作定义。

use crate::state_types::PaperAnnotationView;
use cpui::Bitmap;
use litboard_types::PaperId;

/// 阅读器画布鼠标交互工具模式（划词选字 / 框选识公式与图表）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReaderToolMode {
    /// 在 PDF 渲染画布上拖拽划词，按 PDFium 字符级 Quad 命中精确文本。
    #[default]
    TextSelect,
    /// 在 PDF 页面上框选区域截图，发送至多模态 VLM 识别公式与图表。
    FormulaCrop,
}

/// 当前 PDF 页面叠加绘制的单条批注几何投影（PDF 坐标系左下原点）。
#[derive(Debug, Clone, PartialEq)]
pub struct ReaderAnnotOverlay {
    /// 批注类型（`highlight` / `underline` / `note`）。
    pub kind: String,
    /// 批注 RGB 色值。
    pub color_hex: u32,
    /// 该批注在当前页的 PDF 矩形列表 `[x0, y0, x1, y1]`。
    pub rects: Vec<[f64; 4]>,
}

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
    /// 当前页 PDF 逻辑边界 `[x0, y0, x1, y1]`（点单位，供画布与 PDF 坐标互转）。
    pub page_bounds: [f64; 4],
    /// 当前页抽取的纯文本内容。
    pub page_text: String,
    /// 当前页光栅化后的 RGBA 位图（`None` 时自动回退文本视图）。
    pub page_bitmap: Option<Bitmap>,
    /// 缺少 `pdfium.dll` 降级时的显式中文提示（正常加载 PDFium 时为 `None`）。
    pub pdfium_notice: Option<String>,
    /// 缩放百分比（50–250，默认 100）。
    pub zoom_pct: u16,
    /// 是否处于「图文画面」位图渲染模式（否则为「纯文本选词」模式）。
    pub bitmap_mode: bool,
    /// 画布鼠标拖拽模式（划词选字 / 框选识公式）。
    pub tool_mode: ReaderToolMode,
    /// 鼠标拖拽起点（归一化 `[0..1, 0..1]` 顶左坐标）。
    pub drag_anchor_norm: Option<[f32; 2]>,
    /// 鼠标拖拽当前点（归一化 `[0..1, 0..1]` 顶左坐标）。
    pub drag_current_norm: Option<[f32; 2]>,
    /// 当前划词命中的多行 PDF 坐标选区矩形列表。
    pub selection_rects: Vec<[f64; 4]>,
    /// 文内检索在当前页命中的 PDF 坐标高亮矩形列表。
    pub search_hit_rects: Vec<[f64; 4]>,
    /// 当前页已有批注的叠加绘制几何列表。
    pub page_ann_overlays: Vec<ReaderAnnotOverlay>,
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
    /// 框选区域多模态 VLM 识别出的 Markdown + LaTeX 结果。
    pub vlm_result: String,
    /// 框选识公式/识图状态提示文案。
    pub vlm_status: String,
    /// 从设置中心同步的当前翻译服务商显示标签。
    pub translator_provider_label: String,
    /// 划词后是否自动触发翻译（双向同步设置中心）。
    pub auto_translate: bool,
    /// 是否已完成首次设置中心同步。
    pub settings_synced: bool,
    /// 划词翻译目标语言（`zh-CN` / `en`）。
    pub translate_target_lang: String,
    /// 可选翻译 API Key 覆盖项（留空自动读取设置中心加密凭据）。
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
    /// 同步设置中心翻译服务商、目标语种与自动翻译开关到阅读器。
    SyncSettings {
        /// 标签 ID。
        tab_id: String,
    },
    /// 跳转到指定 1 基页码并刷新位图、批注与搜索高亮叠加层。
    JumpToPage {
        /// 标签 ID。
        tab_id: String,
        /// 目标 1 基页码。
        page_1based: usize,
    },
    /// 在文档中执行检索并更新摘要与当前页高亮坐标。
    SearchInPage {
        /// 标签 ID。
        tab_id: String,
        /// 检索关键词。
        query: String,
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
    /// 在 PDF 渲染画布上拖拽框选划词（归一化坐标万分比 `0..=10000`，顶左原点）。
    SelectRectOnPage {
        /// 标签 ID。
        tab_id: String,
        /// 选区归一化矩形 `[x0, y0, x1, y1]`（单位 `1/10000`）。
        norm_rect_bp: [u16; 4],
    },
    /// 框选 PDF 页面区域并调用设置中心多模态 VLM 精确识别公式与图表。
    CropRecognizeFormula {
        /// 标签 ID。
        tab_id: String,
        /// 框选归一化矩形 `[x0, y0, x1, y1]`（单位 `1/10000`）。
        norm_rect_bp: [u16; 4],
    },
    /// 切换划词自动翻译开关并同步到应用设置。
    ToggleAutoTranslate {
        /// 标签 ID。
        tab_id: String,
        /// 是否启用划词自动翻译。
        enabled: bool,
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
    /// 调用设置中心打通的翻译服务翻译选中文本。
    TranslateSelection {
        /// 标签 ID。
        tab_id: String,
        /// 待翻译文本。
        text: String,
        /// 目标语言（如 `zh-CN` / `en`）。
        target_lang: String,
        /// 可选 API Key 覆盖（留空走设置中心凭据）。
        api_key: String,
    },
    /// 复制译文、公式或摘录文本到剪贴板。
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
