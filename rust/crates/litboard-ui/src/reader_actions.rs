//! 阅读器界面发给应用层的交互动作。

use super::ReaderTranslationSource;
use litboard_types::PaperId;

/// 阅读器的交互动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReaderAction {
    /// 按方向跳到上一个或下一个命中。
    StepFind { #[doc = "标签标识。"] tab_id: String, #[doc = "向后查找。"] forward: bool },
    /// 接收后台朗读与识别状态。
    PollReaderJobs,
    /// 同步设置中心翻译服务商、目标语种与阅读进度。
    SyncSettings { #[doc = "标签 ID。"] tab_id: String },
    /// 跟随当前页的链接。
    FollowPdfLink { #[doc = "标签 ID。"] tab_id: String, #[doc = "来源页。"] page_index: usize, #[doc = "链接索引。"] link_index: usize },
    /// 跳转到指定 1 基页码、按需光栅化并触发连续滚页定位。
    JumpToPage { #[doc = "标签 ID。"] tab_id: String, #[doc = "目标 1 基页码。"] page_1based: usize },
    /// 连续滚动跨页后轻量同步当前页元信息与进度（不触发滚页跳转）。
    SyncCurrentPage { #[doc = "标签 ID。"] tab_id: String, #[doc = "新当前 0 基页码。"] page_index: usize },
    /// 保存已停止滚动的 PDF 视口。
    SavePdfScroll { #[doc = "标签 ID。"] tab_id: String },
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
    SelectTextStream {
        #[doc = "标签 ID。"] tab_id: String,
        #[doc = "实际零基页码。"] page_index: usize,
        #[doc = "起点万分比。"] start_norm_bp: [u16; 2],
        #[doc = "终点万分比。"] end_norm_bp: [u16; 2],
        #[doc = "是否定稿。"] finalize: bool,
    },
    /// 在 PDF 渲染画布上拖拽框选划词（万分比坐标）。
    SelectRectOnPage { #[doc = "标签 ID。"] tab_id: String, #[doc = "归一化矩形。"] norm_rect_bp: [u16; 4] },
    /// 框选 PDF 页面区域并调用多模态 VLM 识别公式与图表。
    CropRecognizeFormula { #[doc = "标签 ID。"] tab_id: String, #[doc = "归一化矩形。"] norm_rect_bp: [u16; 4] },
    /// 可见的其他页面框选，坐标已还原为未旋转页面。
    CropRecognizeFormulaOnPage {
        #[doc = "标签 ID。"] tab_id: String,
        #[doc = "实际 0 基页码。"] page_index: usize,
        #[doc = "归一化矩形。"] norm_rect_bp: [u16; 4],
    },
    /// 切换划词自动翻译开关并同步到应用设置。
    ToggleAutoTranslate { #[doc = "标签 ID。"] tab_id: String, #[doc = "是否启用自动翻译。"] enabled: bool },
    /// 在当前页创建批注并持久化到 SQLite（可选写回 PDF）。
    CreateAnnotation { #[doc = "标签 ID。"] tab_id: String, #[doc = "批注类型。"] kind: String, #[doc = "色值。"] color_hex: u32, #[doc = "摘录。"] text: String, #[doc = "备注。"] comment: String, #[doc = "写回 PDF。"] write_back_pdf: bool },
    /// 将选中段落或批注一键摘录进当前文献笔记。
    ExcerptToNote { #[doc = "文献 ID。"] paper_id: PaperId, #[doc = "摘录正文。"] text: String, #[doc = "附加评论。"] comment: String, #[doc = "新建笔记。"] create_new_note: bool },
    /// 将当前附件批注汇总为独立笔记。
    AllAnnotationsToNote { #[doc = "标签 ID。"] tab_id: String },
    /// 请求导出当前笔记。
    RequestExportNoteDocx { #[doc = "标签 ID。"] tab_id: String },
    /// 请求导出当前 PDF 附件的批注。
    RequestExportAnnotationsDocx { #[doc = "标签 ID。"] tab_id: String },
    /// 将保存框确定的目标导出为 Word 文档。
    ExportNoteDocxTo { #[doc = "标签 ID。"] tab_id: String, #[doc = "目标文件路径。"] path: String },
    /// 调用设置中心打通的翻译服务翻译选中文本。
    TranslateSelection { #[doc = "标签 ID。"] tab_id: String, #[doc = "待翻译文本。"] text: String, #[doc = "目标语言。"] target_lang: String, #[doc = "可选密钥。"] api_key: String },
    /// 显式按来源翻译当前正文。
    TranslateFrom { #[doc = "标签 ID。"] tab_id: String, #[doc = "正文来源。"] source: ReaderTranslationSource, #[doc = "目标语言。"] target_lang: String, #[doc = "可选密钥。"] api_key: String },
    /// 确认或关闭内嵌批注导入提示。
    ConfirmEmbeddedAnnotations { #[doc = "标签 ID。"] tab_id: String, #[doc = "确认导入。"] import: bool },
    /// 复制译文、公式或摘录文本到剪贴板。
    CopyText(String),
    /// 触发本页或全文 OCR 识别并回写 `FulltextStore`。
    RunOcr { #[doc = "标签 ID。"] tab_id: String, #[doc = "是否识别全文。"] full_document: bool },
    /// 取消当前正在运行的 OCR 任务。
    CancelOcr { #[doc = "标签 ID。"] tab_id: String },
}
