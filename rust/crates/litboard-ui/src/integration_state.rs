//! 外部集成视图状态与意图动作定义（浏览器扩展桥、Word 写作、在线补全与引文网络图）。

#[path = "citation_style_state.rs"]
mod citation_style_state;
pub use citation_style_state::{CitationPreviewView, CslAction, CslTarget, WordStyleOption};

/// 浏览器扩展回环接收服务视图状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeViewState {
    #[doc = "是否启用扩展接收服务。"] pub enabled: bool,
    #[doc = "服务是否正在监听本机回环端口。"] pub running: bool,
    #[doc = "实际监听端口。"] pub port: u16,
    #[doc = "完整本机端点 URL。"] pub endpoint: String,
    #[doc = "脱敏后的访问令牌展示。"] pub masked_token: String,
    #[doc = "当前会话已接收的文献计数。"] pub received_count: usize,
    #[doc = "实时运行状态或错误提示。"] pub status_text: String,
}

impl Default for BridgeViewState {
    fn default() -> Self {
        Self {
            enabled: false, running: false, port: 24117,
            endpoint: "http://127.0.0.1:24117".into(), masked_token: "未生成".into(),
            received_count: 0, status_text: "已停止（勾选上方开关即可启动 127.0.0.1 接收服务）".into(),
        }
    }
}

/// 已检测到的 Word 文档项视图。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordDocView {
    #[doc = "文档完整路径或标识。"] pub id: String,
    #[doc = "文档文件名。"] pub name: String,
    #[doc = "是否只读或受保护。"] pub read_only: bool,
}

/// Word 写作弹窗视图状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordViewState {
    #[doc = "是否打开 Word 写作弹窗。"] pub open: bool,
    #[doc = "是否已连接到运行中的 Word 实例。"] pub connected: bool,
    #[doc = "检测到的已打开文档列表。"] pub docs: Vec<WordDocView>,
    #[doc = "当前选中的目标文档标识。"] pub selected_doc_id: String,
    #[doc = "当前选中的引文格式。"] pub style: WordStyleOption,
    #[doc = "当前选中的完整 CSL 样式键。"] pub style_key: String,
    #[doc = "可选自定义 CSL 样式路径。"] pub custom_csl_path: String,
    #[doc = "实时状态或错误回显文案。"] pub status_text: String,
    #[doc = "状态文案是否表示错误告警。"] pub is_error: bool,
    #[doc = "在线获取 Zotero CSL 样式 ID 输入草稿。"] pub online_csl_id_draft: String,
    #[doc = "在线获取 CSL 样式状态回显。"] pub online_csl_status: String,
    #[doc = "多选引文文献选择器检索词。"] pub cite_picker_filter: String,
    #[doc = "多选引文文献选择器按勾选顺序保存的文献 ID。"] pub cite_picker_selected: Vec<litboard_types::PaperId>,
    #[doc = "全库检索匹配的文献标识与显示文字。"] pub cite_picker_rows: Vec<(litboard_types::PaperId, String)>,
    #[doc = "无效查询的搜索提示。"] pub cite_picker_hint: String,
}

impl Default for WordViewState {
    /// 初始化 Word 写作面板。
    fn default() -> Self {
        Self {
            open: false, connected: false, docs: Vec::new(), selected_doc_id: String::new(),
            style: WordStyleOption::Gbt7714, style_key: WordStyleOption::Gbt7714.id().into(), custom_csl_path: String::new(),
            status_text: "未连接。打开 Word（2016 及以上桌面版）后点「检测 Word」。".into(),
            is_error: false, online_csl_id_draft: String::new(),
            online_csl_status: String::new(), cite_picker_filter: String::new(),
            cite_picker_selected: Vec::new(), cite_picker_rows: Vec::new(), cite_picker_hint: String::new(),
        }
    }
}

/// 在线元数据检索与批量补全视图状态。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EnrichViewState {
    #[doc = "是否暂停补全。"] pub paused: bool,
    #[doc = "是否仅查询期刊分区。"] pub ranks_only: bool,
    #[doc = "是否正在后台执行批量补全。"] pub running: bool,
    #[doc = "当前批次已处理篇数。"] pub done: usize,
    #[doc = "当前批次总待补篇数。"] pub total: usize,
    #[doc = "本批已成功更新的篇数。"] pub updated: usize,
    #[doc = "实时进度摘要。"] pub status_text: String,
    #[doc = "添加弹窗是否正在执行单篇在线检索。"] pub add_lookup_busy: bool,
    #[doc = "添加弹窗在线检索回显文案。"] pub add_lookup_status: String,
    #[doc = "添加弹窗摘要输入/回填内容。"] pub add_abstract: String,
    #[doc = "正在后台下载 OA PDF 的文献 ID。"] pub pdf_fetching_id: Option<String>,
}

/// 引文网络图单个节点投影（含归一化画布坐标与图指标）。
#[derive(Debug, Clone, PartialEq)]
pub struct GraphNodeView {
    #[doc = "文献 ID。"] pub id: String,
    #[doc = "标题。"] pub title: String,
    #[doc = "发表年份。"] pub year: Option<i32>,
    #[doc = "全局被引次数。"] pub cited_by: i64,
    #[doc = "是否为种子文献。"] pub seed: bool,
    #[doc = "图内入度。"] pub in_deg: usize,
    #[doc = "图内出度。"] pub out_deg: usize,
    #[doc = "无向总度。"] pub degree: usize,
    #[doc = "PageRank 中心性。"] pub page_rank: f64,
    #[doc = "介数中心性桥接得分。"] pub bridge_score: f64,
    #[doc = "综合重要性得分。"] pub importance: f64,
    #[doc = "所属社区编号。"] pub community: usize,
    #[doc = "归一化 X 坐标（`0.0..=1.0`）。"] pub x: f32,
    #[doc = "归一化 Y 坐标（`0.0..=1.0`）。"] pub y: f32,
    #[doc = "是否入选关键桥节点。"] pub is_key_bridge: bool,
}

/// 引文网络图有向边索引对。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphEdgeView {
    #[doc = "施引节点下标。"] pub from_idx: usize,
    #[doc = "被引节点下标。"] pub to_idx: usize,
}

/// 引文网络图弹窗视图状态。
#[derive(Debug, Clone, PartialEq)]
pub struct CitationGraphViewState {
    #[doc = "是否打开引文网络图弹窗。"] pub open: bool,
    #[doc = "正式库显式种子 ID，用于重建。"] pub seed_paper_ids: Vec<String>,
    #[doc = "扩展跳数（0..=3）。"] pub depth: usize,
    #[doc = "节点数上限（10..=500）。"] pub max_nodes: usize,
    #[doc = "当前图节点列表。"] pub nodes: Vec<GraphNodeView>,
    #[doc = "当前图有向边列表。"] pub edges: Vec<GraphEdgeView>,
    #[doc = "当前选中的节点 ID。"] pub selected_node_id: Option<String>,
    #[doc = "检测到的社区数量。"] pub community_count: usize,
    #[doc = "截断前发现的总节点数。"] pub total_nodes: usize,
    #[doc = "被截断隐藏的节点数。"] pub hidden_nodes: usize,
    #[doc = "状态与导出结果文案。"] pub status_text: String,
}

impl Default for CitationGraphViewState {
    /// 初始化引文网络视图。
    fn default() -> Self {
        Self {
            open: false, seed_paper_ids: Vec::new(), depth: 2, max_nodes: 120, nodes: Vec::new(), edges: Vec::new(),
            selected_node_id: None, community_count: 0, total_nodes: 0, hidden_nodes: 0,
            status_text: "点击「重新构建」从当前文献库与调研库生成引文网络。".into(),
        }
    }
}

/// 外部集成聚合视图状态（挂载于 `UiViewState`）。
#[derive(Debug, Clone, Default)]
pub struct IntegrationViewState {
    /// 目录导入正在扫描或逐文件提交。
    pub folder_import_running: bool,
    /// 文献发现状态。
    pub discovery: crate::research_view::DiscoveryView,
    #[doc = "浏览器扩展接收桥状态。"] pub bridge: BridgeViewState,
    #[doc = "Word 写作面板状态。"] pub word: WordViewState,
    #[doc = "引用弹窗当前样式及预览。"] pub citation: CitationPreviewView,
    #[doc = "已下载和导入的 CSL 样式列表。"] pub custom_csl_styles: Vec<(String, String)>,
    #[doc = "在线检索与批量补全状态。"] pub enrich: EnrichViewState,
    #[doc = "引文网络图弹窗状态。"] pub graph: CitationGraphViewState,
    #[doc = "更新下载选项弹窗。"] pub update_open: bool,
    /// 正在检查更新中。
    pub update_checking: bool,
    /// 发现新版本时的语义版本号（如 `v2.1.0`）。
    pub update_available_version: Option<String>,
    /// GitHub Release 更新说明 Markdown。
    pub update_release_notes: String,
    /// 当前会话已暂时关闭顶部更新横幅。
    pub update_banner_dismissed: bool,
    /// 已有通过校验的安装包。
    pub install_ready: bool,
    #[doc = "便携更新仅定位下载文件。"] pub portable_update: bool,
    #[doc = "更新包正在下载。"] pub download_busy: bool,
    #[doc = "校验完成的安装包或错误提示。"] pub download_status: String,
    #[doc = "发现新版本时的 GitHub Release 手动下载链接。"] pub update_release_url: Option<String>,
}

/// 外部集成专属界面意图动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntegrationAction {
    /// 将窗口拖入的本地文档、目录归入指定侧栏文件夹。
    DropFilesIntoFolder {
        /// 明确落点的目标文件夹 ID。
        folder_id: String,
        /// 系统拖放提供的本地路径。
        paths: Vec<std::path::PathBuf>,
    },
    /// 系统文件拖入助手面板，普通文件进入会话附件，目录进入文献库导入任务。
    DropFilesOnAgent(Vec<std::path::PathBuf>),
    /// 停止目录扫描或在当前文档提交后停止后续导入。
    CancelFolderImport,
    #[doc = "启用或停用浏览器扩展回环服务。"] ToggleBridgeEnabled(bool),
    #[doc = "复制完整访问令牌到剪贴板。"] CopyBridgeToken,
    #[doc = "重新生成高熵随机访问令牌。"] RegenerateBridgeToken,
    #[doc = "打开 Word 写作弹窗并尝试检测文档。"] OpenWordDialog,
    #[doc = "检测已打开的 Word 文档列表。"] DetectWordDocs,
    #[doc = "切换目标 Word 文档。"] SelectWordDoc(String),
    #[doc = "切换 Word 引文格式。"] SelectWordStyle(WordStyleOption),
    #[doc = "请求弹出原生文件框选择自定义 CSL 文件。"] RequestImportCslDialog,
    #[doc = "应用选中的自定义 CSL 路径。"] SetCustomCslPath(String),
    #[doc = "按 ID 获取并缓存官方 CSL 样式。"] FetchOnlineCslStyle(String),
    #[doc = "引用弹窗或 Word 面板的 CSL 样式动作。"] Csl(CslTarget, CslAction),
    #[doc = "在 Word 中插入当前选中文献引文。"] WordInsertCitation,
    #[doc = "在 Word 中插入多选引文选择器勾选的文献列表。"] WordInsertSelectedCitations(Vec<litboard_types::PaperId>),
    #[doc = "刷新 Word 文档引文与参考文献表。"] WordRefreshCitations,
    #[doc = "在 Word 中插入/更新参考文献表。"] WordInsertBibliography,
    #[doc = "解除 Word 引文域关联并另存副本。"] WordUnlinkCopy,
    #[doc = "更新 Word 引文选择器全库查询。"] WordSearchCitations(String),
    #[doc = "选择要转换的 Zotero DOCX 源文件。"] WordConvertZotero,
    #[doc = "回传 Zotero 源文件选择或取消。"] WordZoteroSourcePicked(Option<std::path::PathBuf>),
    #[doc = "回传文档副本路径选择或取消。"] WordCopyTargetPicked(Option<std::path::PathBuf>),
    #[doc = "在「添加文献」弹窗联网检索 DOI / arXiv / 标题并回填表单。"] LookupAddPaperOnline(String),
    #[doc = "启动可中断后台批量元数据补全。"] StartBatchEnrich,
    /// 忽略近期尝试记录，重查全库缺项。
    ForceBatchEnrich,
    /// 指定单篇或勾选文献，可显式重查。
    EnrichPapers {
        /// 待补全文献标识。
        ids: Vec<litboard_types::PaperId>,
        /// 是否忽略尝试台账。
        force: bool,
    },
    /// 暂停或继续当前批次。
    ToggleEnrichPause,
    /// 补查当前视图缺失或过期的期刊分区。
    RefreshVisibleRanks,
    #[doc = "中断正在进行的后台批量补全。"] CancelBatchEnrich,
    #[doc = "查询当前选中文献期刊分区。"] QuerySelectedJournalRank,
    #[doc = "打开并构建引文网络图弹窗。"] OpenCitationGraph,
    /// 以指定正式库文献为种子构图。
    OpenCitationGraphForPapers(Vec<String>),
    /// 以指定目录的直属文献为种子构图。
    OpenCitationGraphForFolder(String),
    /// 按指定深度与节点上限重建引文网络图。
    RebuildCitationGraph {
        #[doc = "扩展深度。"] depth: usize,
        #[doc = "节点上限。"] max_nodes: usize,
    },
    #[doc = "选中引文网络中的某个节点。"] SelectGraphNode(Option<String>),
    #[doc = "请求弹出原生保存对话框导出离线 HTML 快照。"] RequestExportGraphHtml,
    #[doc = "将引文网络导出为离线自包含 HTML 文件。"] ExportGraphHtmlTo(String),
    /// 选择选中主 PDF 的导出目录。
    RequestPdfExport,
    /// 取消时不执行复制。
    ExportPdfsTo(Option<std::path::PathBuf>),
    #[doc = "请求弹出原生保存对话框导出 Word（带可刷新引文 `.docx`）。"] RequestExportWordDocx,
    #[doc = "将带可刷新引文域的 `.docx` 写入目标路径。"] ExportWordDocxTo(String),
    #[doc = "为指定文献一键检索并下载开放获取 PDF 附件。"] FetchPaperOaPdf(litboard_types::PaperId),
    /// 用户确认启动安装包。
    InstallUpdate,
    #[doc = "下载并校验发行附件。"] DownloadUpdate,
    /// 跳过指定新版本的自动提醒并持久化。
    SkipUpdateVersion(String),
    #[doc = "弹出原生文献导出保存框。"] RequestLibraryExport(crate::ExportFormat),
    #[doc = "按指定范围导出，空格式表示复制主 PDF。"] RequestScopedExport(crate::ExportTarget, Option<crate::ExportFormat>),
    #[doc = "清理取消或失败的文献文件选择。"] CancelLibraryExport,
    #[doc = "写入选定格式的文献文件。"] ExportLibraryTo(crate::ExportFormat, std::path::PathBuf),
    #[doc = "打开或复制最新版本 GitHub Release 手动下载链接。"] OpenUpdateReleaseUrl,
}
