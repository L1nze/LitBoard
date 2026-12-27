//! 云同步对照弹窗状态 DTO 与设置中心纯意图动作枚举。

use std::collections::{BTreeMap, BTreeSet};

/// 远端同步对照弹窗模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SyncDialogMode {
    /// 双向对比合并。
    #[default]
    Merge,
    /// 从云端恢复。
    Restore,
    /// 以本机为准整理云端。
    Mirror,
}

/// 单条同步冲突的 UI 对照行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncConflictItemView {
    /// 冲突唯一键。
    pub conflict_id: String,
    /// 所属集合显示名。
    pub collection: String,
    /// 实体 ID。
    pub entity_id: String,
    /// 冲突字段（实体级冲突为 `"整条记录"`）。
    pub field: String,
    /// 本机值摘要。
    pub local_preview: String,
    /// 云端值摘要。
    pub remote_preview: String,
    /// 用户决议：`Some(true)` 采用本机，`Some(false)` 采用云端，`None` 未决。
    pub choice_local: Option<bool>,
}

/// 单条同步冲突项的附加展示元数据（标题、本机/云端更新时间与差异字段列表）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncItemMetaView {
    #[doc = "条目可读标题。"] pub title: String,
    #[doc = "本机最近更新时间文本。"] pub local_updated_at: String,
    #[doc = "云端最近更新时间文本。"] pub remote_updated_at: String,
    #[doc = "差异字段列表。"] pub diff_fields: Vec<String>,
}

/// 云端同步对照与冲突报告双弹窗的纯视图状态。
#[derive(Debug, Clone, Default)]
pub struct SyncDialogsState {
    /// 是否打开远端同步对照弹窗。
    pub remote_plan_open: bool,
    /// 当前对照模式。
    pub mode: SyncDialogMode,
    /// 弹窗标题。
    pub title: String,
    /// 顶部摘要文案。
    pub summary: String,
    /// 英文对照摘要，由同一份计划生成。
    pub summary_en: String,
    /// 搜索过滤词。
    pub filter: String,
    /// 冲突条目列表。
    pub conflicts: Vec<SyncConflictItemView>,
    /// 是否已暂停并等待同源额度恢复。
    pub resume_pending: bool,
    /// 被用户显式选择「跳过」的冲突唯一键集合。
    pub skipped_ids: BTreeSet<String>,
    /// 按冲突唯一键索引的条目元数据（标题、更新时间与差异字段）。
    pub item_meta: BTreeMap<String, SyncItemMetaView>,
    /// Mirror 模式云端多余文件列表。
    pub mirror_extras: Vec<String>,
    /// Mirror 模式缺失附件列表。
    pub mirror_missing: Vec<String>,
    /// Mirror 模式用户确认以本机为准。
    pub mirror_confirm: bool,
    /// Mirror 模式将多余文件移入云端备份目录。
    pub mirror_cleanup: bool,
    /// Mirror 模式服务端是否支持强 ETag 归档。
    pub mirror_cleanup_supported: bool,
    /// 批量删除保护提示。
    pub bulk_delete_warning: Option<String>,
    /// 云端有效文献减少数量及安全阈值。
    pub bulk_delete_counts: Option<(usize, usize)>,
    /// 用户确认放行批量删除保护。
    pub allow_bulk_delete: bool,
    /// 对照弹窗操作状态。
    pub plan_status: String,
    /// 是否打开同步冲突报告弹窗。
    pub conflict_report_open: bool,
    /// 冲突报告列表。
    pub report_items: Vec<SyncConflictItemView>,
    /// 冲突报告状态提示。
    pub report_status: String,
}

/// 只传递凭据类型与服务商标识，动作不携带密钥。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SecretField {
    #[doc = "AI 服务商。"] Ai(String),
    #[doc = "翻译服务商。"] Translator(String),
    #[doc = "云同步应用密码。"] WebDav,
    #[doc = "SciGreat。"] SciGreat,
    #[doc = "EasyScholar。"] EasyScholar,
    #[doc = "OpenAlex。"] OpenAlex,
    #[doc = "万方。"] Wanfang,
    #[doc = "Semantic Scholar。"] SemanticScholar,
    #[doc = "Elsevier。"] Elsevier,
}

/// 设置中心与云同步弹窗发出的纯意图动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsAction {
    /// 即时落盘当前设置视图与非空凭据草稿。
    SaveNow,
    /// 切换并保存减少动态效果的偏好。
    SetReduceMotion(bool),
    /// 按标识复制已保存的本机凭据。
    CopySecret(SecretField),
    /// 先提交原服务商的凭据再切换翻译服务。
    SelectTranslator(String),
    /// 先提交原服务商的凭据再切换期刊服务。
    SelectRankProvider(String),
    /// 请求打开目录或文件选择框（键名如 `config`/`library`/`agent`/`zotero`/`bib`）。
    PickPath(String),
    /// 校验并应用本地数据目录搬移。
    ApplyDataDirs,
    /// 在系统文件管理器中打开会话目录（`agent`）。
    OpenFolder(String),
    /// 自动检测本机 Zotero 数据目录。
    DetectZotero,
    /// 导入 Zotero 本地 SQLite 文献库。
    ImportZotero,
    /// 两步向导第 1 步：只读扫描 Zotero SQLite 生成预览卡片。
    ScanZoteroPreview,
    /// 两步向导第 2 步：按用户勾选选项确认导入 Zotero 文献库。
    ConfirmZoteroImport {
        #[doc = "是否导入标签。"] import_tags: bool,
        #[doc = "是否导入文件夹。"] import_folders: bool,
        #[doc = "是否导入笔记。"] import_notes: bool,
    },
    /// 取消并清空当前 Zotero 扫描预览卡片。
    CancelZoteroPreview,
    /// 导入 Zotero 云端 PDF。
    MigrateZoteroCloud,
    /// 从当前 Zotero 核对报告打开 JSON 保存对话框。
    ExportZoteroReport,
    /// 更新全文索引统计。
    RefreshFulltextStats,
    /// 构建全文索引。
    BuildFulltextIndex,
    /// 取消后台全文索引构建。
    CancelFulltextIndex,
    /// 清除全文索引。
    ClearFulltextIndex,
    /// 刷新调研库统计。
    RefreshResearchStats,
    /// 补全调研库摘要。
    BackfillResearchAbstracts,
    /// 文献库关联调研库。
    RegisterLibraryResearch,
    /// 测试 WebDAV 登录。
    TestWebDav,
    /// 立即双向同步。
    RunSyncNow,
    /// 停止同步。
    StopSync,
    /// 只读查看云端内容。
    InspectRemote,
    /// 打开「从云端恢复」对照计划。
    PrepareRemoteRestore,
    /// 打开「对比本机与云端」对照计划。
    PrepareRemoteMerge,
    /// 打开「以本机为准整理云端」计划。
    PrepareRemoteMirror,
    /// 单条冲突选择本机或云端。
    SetConflictChoice {
        /// 冲突唯一键。
        conflict_id: String,
        /// `true` 采用本机，`false` 采用云端。
        use_local: bool,
    },
    /// 单条冲突选择「跳过」（本次保留双方原状）。
    SetConflictSkip {
        /// 冲突唯一键。
        conflict_id: String,
    },
    /// 批量将全部冲突项设为本机或云端。
    SetAllConflicts {
        /// `true` 全部采用本机，`false` 全部采用云端。
        use_local: bool,
    },
    /// 批量设置未决项为本机或云端。
    ResolveAllUnresolved {
        /// `true` 全部采用本机，`false` 全部采用云端。
        use_local: bool,
    },
    /// 应用同步对照选择并提交。
    ApplyRemotePlan,
    /// 导出冲突记录 JSON 到剪贴板与报告。
    ExportConflictsJson,
    /// 立即导出全库 `.bib`。
    ExportBibNow,
    /// 清除 BibTeX 导出路径。
    ClearBibPath,
    /// 复制本地只读 MCP JSON 配置。
    CopyMcpConfig,
    /// 测试划词翻译连接。
    TestTranslator,
    /// 测试期刊分区 API。
    TestJournalRank,
    /// 添加一个新 AI 服务商。
    AddAiProvider,
    /// 删除指定下标的 AI 服务商。
    RemoveAiProvider(usize),
    /// 为当前选中服务商添加模型。
    AddAiModel(usize),
    /// 删除指定服务商的指定模型。
    RemoveAiModel {
        /// 服务商下标。
        provider_idx: usize,
        /// 模型下标。
        model_idx: usize,
    },
    /// 将某服务商与模型设为当前默认。
    SetActiveAiModel {
        /// 服务商 ID。
        provider_id: String,
        /// 模型名。
        model: String,
    },
    /// 从指定服务商的 `/models` 接口拉取可用模型列表。
    FetchAiModels(usize),
    /// 测试指定服务商与当前模型的实时连通性。
    TestAiProvider(usize),
    /// 测试全部科研检索服务。
    TestResearchSources,
    /// 选择亮暗主题风格 ID。
    SelectThemeId(String),
    /// 选择界面语言 ID（`auto` / `zh-CN` / `en`）。
    SelectLanguageId(String),
    /// 调整界面字体缩放（85–150）。
    SetFontScale(u16),
}
