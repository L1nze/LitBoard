//! 顶层交互式 PDF / EPUB 阅读器视图投影与意图动作定义（支持连续多页滚动、两段式缩放与悬浮划词弹层）。

use crate::state_types::PaperAnnotationView;
use cpui::Bitmap;
use litboard_types::PaperId;
use std::collections::BTreeMap;

/// 阅读器画布鼠标交互工具模式（划词选字 / 框选识公式与图表）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReaderToolMode {
    /// 在 PDF 渲染画布上拖拽划词，按 PDFium 字符级 Quad 命中精确文本。
    #[default]
    TextSelect,
    /// 在 PDF 页面上框选区域截图，发送至多模态 VLM 识别公式与图表。
    FormulaCrop,
}

/// 阅读器纸面底色主题（保留原色 / 护眼羊皮纸 / 夜间柔和反相）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReaderPaperTheme {
    /// 保留 PDF 原始纸面与图文色彩。
    #[default]
    Original,
    /// 护眼羊皮纸暖色纸面。
    Sepia,
    /// 夜间柔和反相深色纸面。
    NightInvert,
}

impl ReaderPaperTheme {
    /// 循环切换下一档阅读纸面底色。
    pub const fn next(self) -> Self {
        match self {
            Self::Original => Self::Sepia,
            Self::Sepia => Self::NightInvert,
            Self::NightInvert => Self::Original,
        }
    }

    /// 返回阅读底色按钮展示文案。
    pub const fn label(self) -> &'static str {
        match self {
            Self::Original => "保留原色",
            Self::Sepia => "羊皮纸",
            Self::NightInvert => "夜间",
        }
    }

    /// 返回纸面外框底色十六进制 RGB。
    pub const fn paper_bg_hex(self) -> u32 {
        match self {
            Self::Original => 0xffffff,
            Self::Sepia => 0xf6eedb,
            Self::NightInvert => 0x1e2028,
        }
    }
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

/// 悬浮划词批注与翻译弹层状态（严格对齐 Electron `#pdf-translation-popover`）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReaderPopoverState {
    /// 弹层是否处于打开状态。
    pub open: bool,
    /// 锚定在 PDF 视口内的逻辑坐标 `[x, y]`（左上原点）。
    pub anchor_vp: [f32; 2],
    /// 触发该选区的 0 基页码。
    pub page_index: usize,
    /// 是否展开内联批注输入面板。
    pub note_open: bool,
}

#[path = "reader_ocr_mailbox.rs"]
mod reader_ocr_mailbox;
pub use reader_ocr_mailbox::{ReaderOcrMailbox, ReaderOcrUpdate};

/// 顶层打开的 PDF / EPUB 交互式阅读标签页投影。
#[derive(Debug, Clone, PartialEq)]
pub struct ReaderTabView {
    /// 标签唯一标识。
    pub id: String,
    /// 关联文献标识。
    pub paper_id: PaperId,
    /// 当前附件标识。
    pub attachment_id: String,
    /// 该标签独立的查找选项与游标。
    pub find: crate::ReaderFindState,
    /// 每条命中对应的零基页码。
    pub search_pages: Vec<usize>,
    /// 后台识别进度与结果。
    pub ocr_mailbox: Option<ReaderOcrMailbox>,
    /// 标签显示标题。
    pub title: String,
    /// 格式标识（`PDF` / `EPUB`）。
    pub kind: String,
    /// 当前 0 基页码或章节索引。
    pub page_index: usize,
    /// 总页数或总章节数。
    pub page_count: usize,
    /// 当前页 PDF 逻辑边界 `[x0, y0, x1, y1]`（点单位）。
    pub page_bounds: [f64; 4],
    /// 全文档各页逻辑边界 `[x0, y0, x1, y1]`（供连续滚动精确占位）。
    pub page_bounds_list: Vec<[f64; 4]>,
    /// 当前页抽取的纯文本内容。
    pub page_text: String,
    /// 当前页光栅化后的 RGBA 位图（与 `page_bitmaps` 当前页保持同步）。
    pub page_bitmap: Option<Bitmap>,
    /// 连续滚动 LRU 页位图缓存（最多保留视口附近 ~8 页）。
    pub page_bitmaps: BTreeMap<usize, Bitmap>,
    /// 页位图 LRU 访问顺序（队尾为最近访问）。
    pub page_bitmap_lru: Vec<usize>,
    /// 缓存位图对应的光栅化缩放百分比（供两段式缩放检测过期位图）。
    pub page_bitmap_zoom: u16,
    /// 双页并排模式下的右页（`page_index + 1`）位图。
    pub second_page_bitmap: Option<Bitmap>,
    /// 缺少 `pdfium.dll` 降级时的显式中文提示。
    pub pdfium_notice: Option<String>,
    /// 缩放百分比（50–300，支持 0ms 预览与 160ms 防抖高清重绘）。
    pub zoom_pct: u16,
    /// 两段式缩放最近一次缩放时间戳（秒，`None` 表示已高清定稿）。
    pub zoom_dirty_at: Option<f64>,
    /// 当前显示器逻辑到物理像素倍率（×100，如 150 表示 1.5x HiDPI）。
    pub render_dpr_x100: u16,
    /// 当前阅读画布视口逻辑宽度（像素）。
    pub viewport_w_px: u16,
    /// 当前阅读画布视口逻辑高度（像素）。
    pub viewport_h_px: u16,
    /// 阅读画布视口左上角窗口坐标 `[x, y]`（供悬浮划词弹层精确锚定）。
    pub viewport_origin: [f32; 2],
    /// 连续滚动容器当前纵向滚动偏移（逻辑像素）。
    pub scroll_y: f32,
    /// 待执行程序化滚页目标（点击翻页/跳转/快捷键触发后由 UI 消费）。
    pub pending_scroll_to_page: Option<usize>,
    /// 是否已完成首次自动适合宽度（或已恢复持久化阅读缩放）。
    pub fit_width_applied: bool,
    /// 顺时针旋转角度（0 / 90 / 180 / 270）。
    pub rotation_deg: u16,
    /// 当前阅读纸面底色主题。
    pub paper_theme: ReaderPaperTheme,
    /// 是否启用双页并排阅读模式。
    pub spread_two_page: bool,
    /// 是否检测为疑似缺少文本层的扫描件 PDF。
    pub is_scanned_no_text: bool,
    /// 用户是否主动关闭了扫描件 OCR 提示横幅。
    pub ocr_banner_dismissed: bool,
    /// 是否处于「图文画面」位图渲染模式。
    pub bitmap_mode: bool,
    /// 画布鼠标拖拽模式（划词选字 / 框选识公式）。
    pub tool_mode: ReaderToolMode,
    /// 正在拖拽的 0 基页码。
    pub drag_page_index: Option<usize>,
    /// 鼠标拖拽起点（归一化 `[0..1, 0..1]` 顶左坐标）。
    pub drag_anchor_norm: Option<[f32; 2]>,
    /// 鼠标拖拽当前点（归一化 `[0..1, 0..1]` 顶左坐标）。
    pub drag_current_norm: Option<[f32; 2]>,
    /// 当前蓝选区所属 0 基页码。
    pub selection_page_index: usize,
    /// 当前划词命中的多行 PDF 坐标选区矩形列表。
    pub selection_rects: Vec<[f64; 4]>,
    /// 文内检索在当前页命中的 PDF 坐标高亮矩形列表。
    pub search_hit_rects: Vec<[f64; 4]>,
    /// 当前页已有批注的叠加绘制几何列表。
    pub page_ann_overlays: Vec<ReaderAnnotOverlay>,
    /// 按页索引缓存的批注叠加绘制几何（供连续滚动各可见页实时显示）。
    pub page_ann_overlays_map: BTreeMap<usize, Vec<ReaderAnnotOverlay>>,
    /// 悬浮划词批注与翻译弹层状态。
    pub popover: ReaderPopoverState,
    /// 工具栏页码跳转输入框草稿。
    pub page_jump_input: String,
    /// 大纲目录标题列表。
    pub outline: Vec<String>,
    /// 文内搜索框内容。
    pub search_query: String,
    /// 文内搜索命中摘要。
    pub search_hits: Vec<String>,
    /// 当前选区/摘录文本草稿。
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
    /// 划词后是否自动触发翻译。
    pub auto_translate: bool,
    /// 是否已完成首次设置中心同步。
    pub settings_synced: bool,
    /// 划词翻译目标语言（`zh-CN` / `en`）。
    pub translate_target_lang: String,
    /// 可选翻译 API Key 覆盖项。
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
    /// 按方向跳到上一个或下一个命中。
    StepFind { #[doc = "标签标识。"] tab_id: String, #[doc = "向后查找。"] forward: bool },
    /// 接收后台朗读与识别状态。
    PollReaderJobs,
    /// 同步设置中心翻译服务商、目标语种与阅读进度。
    SyncSettings { #[doc = "标签 ID。"] tab_id: String },
    /// 跳转到指定 1 基页码、按需光栅化并触发连续滚页定位。
    JumpToPage { #[doc = "标签 ID。"] tab_id: String, #[doc = "目标 1 基页码。"] page_1based: usize },
    /// 连续滚动跨页后轻量同步当前页元信息与进度（不触发滚页跳转）。
    SyncCurrentPage { #[doc = "标签 ID。"] tab_id: String, #[doc = "新当前 0 基页码。"] page_index: usize },
    /// 按需光栅化可见区域内尚未缓存的页位图（维护 8 页 LRU 缓存）。
    EnsurePagesRendered { #[doc = "标签 ID。"] tab_id: String, #[doc = "待渲染 0 基页码列表。"] pages: Vec<usize> },
    /// 两段式缩放定稿：淘汰旧缩放缓存，仅按 1:1 HiDPI 重绘当前可见 1–2 页。
    SettleZoom { #[doc = "标签 ID。"] tab_id: String, #[doc = "当前可见 0 基页码列表。"] pages: Vec<usize> },
    /// 在文档中执行检索并更新摘要与当前页高亮坐标。
    SearchInPage { #[doc = "标签 ID。"] tab_id: String, #[doc = "检索关键词。"] query: String },
    /// 调整缩放百分比（50–300）并立即重渲染当前页位图（程序化/单测兼容）。
    SetZoom { #[doc = "标签 ID。"] tab_id: String, #[doc = "目标缩放百分比。"] zoom_pct: u16 },
    /// 切换「图文画面」与「纯文本选词」视图模式。
    ToggleViewMode { #[doc = "标签 ID。"] tab_id: String, #[doc = "是否图文模式。"] bitmap_mode: bool },
    /// 顺时针旋转页面 90° 并重绘当前页位图。
    RotateClockwise { #[doc = "标签 ID。"] tab_id: String },
    /// 循环切换阅读底色（保留原色 / 羊皮纸 / 夜间）。
    CyclePaperTheme { #[doc = "标签 ID。"] tab_id: String },
    /// 同步阅读画布视口宽度与显示器缩放倍率，首次进入时自动适配宽度。
    SyncViewport { #[doc = "标签 ID。"] tab_id: String, #[doc = "视口逻辑宽度。"] viewport_w_px: u16, #[doc = "DPI 倍率×100。"] scale_x100: u16 },
    /// 设为适合当前视口宽度的缩放比例并按 HiDPI 重绘。
    FitWidth { #[doc = "标签 ID。"] tab_id: String },
    /// 切换单页 / 双页并排阅读模式。
    ToggleSpreadMode { #[doc = "标签 ID。"] tab_id: String },
    /// 使用系统默认外部程序打开当前文档。
    OpenExternalReader { #[doc = "标签 ID。"] tab_id: String },
    /// 关闭扫描件自动 OCR 提示横幅。
    DismissOcrBanner { #[doc = "标签 ID。"] tab_id: String },
    /// 按阅读流起止点连续划词（支持拖拽中实时高亮与松手定稿翻译）。
    SelectTextStream { #[doc = "标签 ID。"] tab_id: String, #[doc = "起点万分比。"] start_norm_bp: [u16; 2], #[doc = "终点万分比。"] end_norm_bp: [u16; 2], #[doc = "是否定稿。"] finalize: bool },
    /// 在 PDF 渲染画布上拖拽框选划词（万分比坐标）。
    SelectRectOnPage { #[doc = "标签 ID。"] tab_id: String, #[doc = "归一化矩形。"] norm_rect_bp: [u16; 4] },
    /// 框选 PDF 页面区域并调用多模态 VLM 识别公式与图表。
    CropRecognizeFormula { #[doc = "标签 ID。"] tab_id: String, #[doc = "归一化矩形。"] norm_rect_bp: [u16; 4] },
    /// 切换划词自动翻译开关并同步到应用设置。
    ToggleAutoTranslate { #[doc = "标签 ID。"] tab_id: String, #[doc = "是否启用自动翻译。"] enabled: bool },
    /// 在当前页创建批注并持久化到 SQLite（可选写回 PDF）。
    CreateAnnotation { #[doc = "标签 ID。"] tab_id: String, #[doc = "批注类型。"] kind: String, #[doc = "色值。"] color_hex: u32, #[doc = "摘录。"] text: String, #[doc = "备注。"] comment: String, #[doc = "写回 PDF。"] write_back_pdf: bool },
    /// 将选中段落或批注一键摘录进当前文献笔记。
    ExcerptToNote { #[doc = "文献 ID。"] paper_id: PaperId, #[doc = "摘录正文。"] text: String, #[doc = "附加评论。"] comment: String, #[doc = "新建笔记。"] create_new_note: bool },
    /// 将当前文献全部批注汇总生成一篇结构化 Markdown 笔记。
    AllAnnotationsToNote { #[doc = "标签 ID。"] tab_id: String },
    /// 请求弹出阅读笔记导出 Word `.docx` 保存对话框。
    RequestExportNoteDocx { #[doc = "标签 ID。"] tab_id: String },
    /// 将当前文献阅读笔记与批注导出为指定路径的 `.docx` 文档。
    ExportNoteDocxTo { #[doc = "标签 ID。"] tab_id: String, #[doc = "目标文件路径。"] path: String },
    /// 调用设置中心打通的翻译服务翻译选中文本。
    TranslateSelection { #[doc = "标签 ID。"] tab_id: String, #[doc = "待翻译文本。"] text: String, #[doc = "目标语言。"] target_lang: String, #[doc = "可选密钥。"] api_key: String },
    /// 复制译文、公式或摘录文本到剪贴板。
    CopyText(String),
    /// 触发本页或全文 OCR 识别并回写 `FulltextStore`。
    RunOcr { #[doc = "标签 ID。"] tab_id: String, #[doc = "是否识别全文。"] full_document: bool },
    /// 取消当前正在运行的 OCR 任务。
    CancelOcr { #[doc = "标签 ID。"] tab_id: String },
}
