//! 顶层交互式 PDF / EPUB 阅读器视图投影与意图动作定义（支持连续多页滚动、两段式缩放与悬浮划词弹层）。

use crate::state_types::PaperAnnotationView;
use cpui::Bitmap;
use litboard_types::PaperId;
use std::collections::BTreeMap;
use std::sync::Arc;
#[path = "reader_pdf_page.rs"] mod page;
pub use page::{ReaderImageSource, ReaderLinkTarget, ReaderPdfLink, ReaderPdfPage};

#[path = "reader_modes.rs"]
mod reader_modes;
pub use reader_modes::{ReaderPaperTheme, ReaderToolMode};

/// 当前 PDF 页面叠加绘制的单条批注几何投影（PDF 坐标系左下原点）。
#[derive(Debug, Clone, PartialEq)]
pub struct ReaderAnnotOverlay {
    /// 批注类型（`highlight` / `underline` / `note`）。
    pub kind: String,
    /// 批注 RGB 色值。
    pub color_hex: u32,
    /// 该批注在当前页的 PDF 矩形列表 `[x0, y0, x1, y1]`。
    pub rects: Vec<[f64; 4]>,
    /// 手写轨迹。
    pub points: Arc<[[f64; 2]]>,
    /// 当前批注登记的截图。
    pub image: Option<ReaderImageSource>,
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
#[path = "reader_translation_state.rs"] mod translation_state;
pub use translation_state::{ReaderTranslationRequest, ReaderTranslationSource};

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
    /// 与位图同步淘汰的单页交互数据。
    pub pdf_pages: BTreeMap<usize, Arc<ReaderPdfPage>>,
    /// 目标页与页内坐标。
    pub pending_pdf_link: Option<(usize, [Option<f64>; 2])>,
    /// 本次按压是否发生过拖动。
    pub pdf_dragged: bool,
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
    /// PDF 画布上次使用的滚动容器。
    pub pdf_scroll_area: Option<cpui::Id>,
    /// PDF 画布的横向滚动偏移。
    pub pdf_scroll_x: f32,
    /// 是否显示该阅读标签的页面导航。
    pub pdf_outline_open: bool,
    /// 该阅读标签当前的页面导航视图。
    pub pdf_outline_tab: crate::reader_sidebar::ReaderSidebarTab,
    /// EPUB 上一次显示时所在的窗口和窗格。
    pub epub_viewport: Option<(u64, u64)>,
    /// 等待画布恢复的滚动偏移。
    pub pending_pdf_scroll: Option<f32>,
    /// 等待持久化的滚动变化时间。
    pub pdf_scroll_changed_at: Option<f64>,
    /// PDF 批注或翻译控件正在接收键盘输入。
    pub pdf_input_focused: bool,
    /// 待执行程序化滚页目标（点击翻页/跳转/快捷键触发后由 UI 消费）。
    pub pending_scroll_to_page: Option<usize>,
    /// 当前出处批注的页面和区域。
    pub source_focus: Option<ReaderSourceFocus>,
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
    /// 待用户确认导入的内嵌批注条数。
    pub embedded_annotation_count: usize,
    /// 当前附件后台批注发现尚未完成。
    pub embedded_annotation_scanning: bool,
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
    /// 当前译文及在途请求的来源身份。
    pub translation_request: Option<ReaderTranslationRequest>,
    /// 请求正在等待后台回执。
    pub translation_pending: bool,
    /// 是否正在执行 OCR 任务。
    pub ocr_running: bool,
    /// OCR 进度百分比（0–100）。
    pub ocr_progress_pct: u8,
    /// OCR 状态文案。
    pub ocr_status: String,
    /// 当前文献全部批注列表（实时同步 SQLite）。
    pub annotations: Vec<PaperAnnotationView>,
}

/// PDF 出处批注的精确定位。
#[derive(Debug, Clone, PartialEq)]
pub struct ReaderSourceFocus {
    /// 定位批注标识。
    pub annotation_id: String,
    /// 零基批注页码。
    pub page_index: usize,
    /// PDF 坐标系中的批注区域。
    pub rects: Vec<[f64; 4]>,
}

#[path = "reader_actions.rs"]
mod actions;
pub use actions::ReaderAction;
