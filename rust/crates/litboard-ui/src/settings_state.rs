//! 设置中心纯 UI 视图状态 DTO（4 大分组字段与 AI 服务商草稿）。

#[path = "settings_window_preferences.rs"]
mod window_preferences;
pub use window_preferences::{NewLibraryTabLocation, TabTitleFormat};

/// 设置中心左侧导航分组。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    /// 数据管理。
    #[default]
    Storage,
    /// 云同步。
    Cloud,
    /// 集成与服务。
    Integrations,
    /// 偏好。
    Prefs,
}

/// 单个 AI 服务商的 UI 视图投影与草稿。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiProviderView {
    /// 服务商唯一标识。
    pub id: String,
    /// 显示名称。
    pub name: String,
    /// 协议类型（`openai_chat` / `openai_responses` / `anthropic`）。
    pub protocol: String,
    /// API Base URL。
    pub base_url: String,
    /// 已配置模型名列表。
    pub models: Vec<String>,
    /// 本机凭据库中是否已存 API Key。
    pub has_api_key: bool,
    /// 新 API Key 输入草稿（留空保持原值）。
    pub api_key_draft: String,
    /// 新增模型名输入框草稿。
    pub new_model_draft: String,
}

/// Zotero 两步导入向导的只读扫描预览结果与导入选项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoteroPreviewView {
    #[doc = "扫描预览对应的数据目录。"] pub source_dir: String,
    #[doc = "预计新增文献篇数。"] pub new_count: usize,
    #[doc = "预计与库内重复（补全）篇数。"] pub dup_count: usize,
    #[doc = "发现的附件总数。"] pub att_count: usize,
    #[doc = "发现的 Zotero 集合（文件夹）数。"] pub folder_count: usize,
    #[doc = "发现的笔记总数。"] pub note_count: usize,
    #[doc = "缺失或未下载的附件数。"] pub missing_count: usize,
    #[doc = "需要核对的读取或转换问题数。"] pub issue_count: usize,
    #[doc = "示例文献标题（最多 5 条）。"] pub sample_titles: Vec<String>,
    #[doc = "是否导入标签。"] pub import_tags: bool,
    #[doc = "是否导入文件夹结构。"] pub import_folders: bool,
    #[doc = "是否导入独立笔记。"] pub import_notes: bool,
}

/// Zotero 导入或迁移的一条可核对记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoteroReportRow {
    #[doc = "明细分类。"] pub category: String,
    #[doc = "条目类型。"] pub entity: String,
    #[doc = "原始条目键。"] pub key: String,
    #[doc = "所属文献键。"] pub parent_key: String,
    #[doc = "具体问题或处理结果。"] pub detail: String,
}

/// 本次导入或迁移的最终处理报告。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoteroReportView {
    #[doc = "本地导入或云附件迁移。"] pub operation: String,
    #[doc = "实际提交状态。"] pub status: String,
    #[doc = "处理统计，使用稳定字段名。"] pub counts: Vec<(String, usize)>,
    #[doc = "完整逐项明细。"] pub rows: Vec<ZoteroReportRow>,
}

/// 4 分组设置中心持有的完整纯视图状态。
#[derive(Debug, Clone)]
pub struct SettingsViewState {
    #[doc = "新库标签的初始位置。"] pub new_library_tab_location: NewLibraryTabLocation,
    #[doc = "阅读标签标题顺序。"] pub tab_title_format: TabTitleFormat,
    #[doc = "默认在独立窗口打开阅读器。"] pub open_reader_in_window: bool,
    #[doc = "默认在独立窗口打开笔记。"] pub open_note_in_window: bool,
    /// 仅保留脱敏后的显示内容。
    pub secret_hints: std::collections::BTreeMap<crate::settings_actions::SecretField, String>,
    /// 当前选中左侧分组。
    pub active_tab: SettingsTab,
    /// 底部保存状态提示。
    pub save_status: String,
    /// 配置与缓存目录。
    pub config_dir: String,
    /// 文献库目录。
    pub library_dir: String,
    /// 单一目标目录草稿，确认搬移前不写配置。
    pub data_dir_draft: String,
    /// 目录搬移状态提示。
    pub data_path_status: String,
    /// AI 助手会话根目录。
    pub agent_session_root: String,
    /// Zotero 云附件子目录。
    pub zotero_webdav_folder: String,
    /// Zotero 本机数据目录。
    pub zotero_dir: String,
    /// Zotero 导入状态。
    pub zotero_status: String,
    /// 默认将 Zotero 附件复制到本机受管目录。
    pub zotero_copy_files: bool,
    /// Zotero 两步向导扫描预览卡片状态（`None` 表示尚未扫描预览）。
    pub zotero_preview: Option<ZoteroPreviewView>,
    /// 最近一次确认导入或云迁移的核对报告。
    pub zotero_report: Option<ZoteroReportView>,
    /// 是否展开报告明细。
    pub zotero_report_open: bool,
    /// 明细页码（0 基）。
    pub zotero_report_page: usize,
    /// 全文索引统计文本。
    pub pdf_index_stats: String,
    /// 全文索引操作状态。
    pub pdf_index_status: String,
    /// 全文索引是否正在后台构建。
    pub pdf_index_running: bool,
    /// 后台全文索引已完成附件数。
    pub pdf_index_done: usize,
    /// 后台全文索引待处理附件总数。
    pub pdf_index_total: usize,
    /// 调研库统计文本。
    pub research_stats_text: String,
    /// 调研库操作状态。
    pub research_status: String,
    /// WebDAV 地址。
    pub webdav_url: String,
    /// WebDAV 账号。
    pub webdav_user: String,
    /// WebDAV 是否已保存应用密码。
    pub has_webdav_password: bool,
    /// WebDAV 密码输入草稿。
    pub webdav_password_draft: String,
    /// LitBoard 同步目录名。
    pub webdav_folder: String,
    /// 限流档位（`free` / `pro` / `unlimited`）。
    pub webdav_pacing: String,
    /// 内容变化时自动同步。
    pub auto_sync: bool,
    /// 同步是否正在运行。
    pub sync_running: bool,
    /// WebDAV 登录测试状态。
    pub webdav_test_status: String,
    /// 远端检查与同步操作状态。
    pub remote_status: String,
    /// BibTeX 自动导出路径。
    pub bib_export_path: String,
    /// BibTeX 导出状态。
    pub bib_export_status: String,
    /// PDF 重命名模板。
    pub pdf_rename_template: String,
    /// 导入后自动按模板重命名 PDF。
    pub auto_rename_on_import: bool,
    /// 动态生成的本地只读 MCP JSON 配置。
    pub mcp_config_json: String,
    /// MCP 复制状态提示。
    pub mcp_status: String,
    /// 划词翻译服务商。
    pub translator_provider: String,
    /// 翻译目标语言（`zh` / `en`）。
    pub translator_target: String,
    /// 翻译模型名。
    pub translator_model: String,
    /// 划选文本后自动翻译。
    pub translator_auto: bool,
    /// 当前翻译服务商是否已存凭据。
    pub has_translator_key: bool,
    /// 翻译凭据输入草稿。
    pub translator_key_draft: String,
    /// 翻译测试连接状态。
    pub translator_test_status: String,
    /// 期刊分区服务商（`scigreat` / `easyscholar`）。
    pub rank_provider: String,
    /// SciGreat Key 是否已保存。
    pub has_scigreat_key: bool,
    /// EasyScholar Key 是否已保存。
    pub has_easyscholar_key: bool,
    /// 期刊分区 Key 输入草稿。
    pub rank_key_draft: String,
    /// 期刊分区测试状态。
    pub rank_test_status: String,
    /// AI 助手服务商列表。
    pub providers: Vec<AiProviderView>,
    /// 当前在设置界面选中的服务商下标。
    pub selected_provider_idx: usize,
    /// 全局激活服务商 ID。
    pub active_provider_id: String,
    /// 全局激活模型名。
    pub active_model: String,
    /// AI 服务商拉取模型 / 测试模型状态提示。
    pub ai_test_status: String,
    /// AI 助手权限模式（`auto` / `ask` / `full`）。
    pub permission_mode: String,
    /// 自动压缩上下文。
    pub auto_compact: bool,
    /// 空会话显示引导建议。
    pub show_suggestions: bool,
    /// 生成中允许排队补充要求。
    pub allow_steering: bool,
    /// 模型上下文上限（tokens 字符串草稿）。
    pub context_tokens: String,
    /// 最大输出上限（tokens 字符串草稿）。
    pub max_output_tokens: String,
    /// OpenAlex / Crossref polite pool 邮箱。
    pub openalex_email: String,
    /// OpenAlex API Key 是否已保存。
    pub has_openalex_key: bool,
    /// OpenAlex API Key 输入草稿。
    pub openalex_key_draft: String,
    /// 万方 APPKEY 是否已保存。
    pub has_wanfang_key: bool,
    /// 万方 APPKEY 输入草稿。
    pub wanfang_key_draft: String,
    /// Semantic Scholar Key 是否已保存。
    pub has_s2_key: bool,
    /// Semantic Scholar Key 输入草稿。
    pub s2_key_draft: String,
    /// Elsevier Key 是否已保存。
    pub has_elsevier_key: bool,
    /// Elsevier Key 输入草稿。
    pub elsevier_key_draft: String,
    /// 检索服务测试状态。
    pub sources_test_status: String,
    /// 兼容亮暗多套主题风格 ID。
    pub theme_id: String,
    /// 界面语言设置（`auto` / `zh-CN` / `en`）。
    pub language_id: String,
    /// 界面字体缩放百分比（85–150）。
    pub font_scale_pct: u16,
    /// 关闭界面装饰性动效。
    pub reduce_motion: bool,
    /// 全局快捷键：切换仅搜索含 PDF 附件。
    pub shortcut_pdf_only: String,
    /// 全局快捷键：打开按 bibkey 检索弹窗。
    pub shortcut_bibkey: String,
}

/// 界面字号缩放基线（将原 120% 作为新的 100% 标准比例）。
pub const BASE_FONT_SCALE_FACTOR: f32 = 1.2;

/// 默认界面字号百分比（对应 1.2 倍实际文本缩放）。
pub const DEFAULT_FONT_SCALE: u16 = 100;

/// 统一界面字号范围。
pub fn font_scale(pct: u16) -> u16 { pct.clamp(85, 150) }

/// 将设置中的字号百分比换算为实际 CPUI 文本缩放倍率。
pub fn effective_text_scale(pct: u16) -> f32 {
    BASE_FONT_SCALE_FACTOR * (f32::from(font_scale(pct)) / 100.0)
}

impl Default for SettingsViewState {
    /// 构造设置面板的初始值。
    fn default() -> Self {
        Self {
            secret_hints: Default::default(),
            active_tab: SettingsTab::Storage, save_status: String::new(), config_dir: String::new(), library_dir: String::new(), data_dir_draft: String::new(), data_path_status: String::new(),
            agent_session_root: String::new(), zotero_webdav_folder: "zotero".into(), zotero_dir: String::new(), zotero_status: String::new(), zotero_preview: None,
            zotero_report: None, zotero_report_open: false, zotero_report_page: 0, zotero_copy_files: true,
            pdf_index_stats: "点击「更新统计数字」查看当前索引状态".into(), pdf_index_status: String::new(), pdf_index_running: false, pdf_index_done: 0, pdf_index_total: 0, research_stats_text: "调研库保存在配置目录 research/ 下，随数据目录迁移。".into(),
            research_status: String::new(), webdav_url: "https://dav.jianguoyun.com/dav/".into(), webdav_user: String::new(),
            has_webdav_password: false, webdav_password_draft: String::new(), webdav_folder: "LitBoard".into(), webdav_pacing: "free".into(),
            auto_sync: true, sync_running: false, webdav_test_status: String::new(), remote_status: String::new(),
            bib_export_path: String::new(), bib_export_status: String::new(),
            pdf_rename_template: "{author} - {year} - {title}".into(), auto_rename_on_import: false, mcp_config_json: String::new(), mcp_status: String::new(),
            translator_provider: "volc".into(), translator_target: "zh".into(), translator_model: String::new(), translator_auto: false,
            has_translator_key: false, translator_key_draft: String::new(), translator_test_status: String::new(),
            rank_provider: "scigreat".into(), has_scigreat_key: false, has_easyscholar_key: false, rank_key_draft: String::new(), rank_test_status: String::new(),
            providers: Vec::new(), selected_provider_idx: 0, active_provider_id: String::new(), active_model: String::new(), ai_test_status: String::new(),
            permission_mode: "auto".into(), auto_compact: true, show_suggestions: true, allow_steering: true,
            context_tokens: "256000".into(), max_output_tokens: "12800".into(), openalex_email: String::new(),
            has_openalex_key: false, openalex_key_draft: String::new(), has_wanfang_key: false, wanfang_key_draft: String::new(),
            has_s2_key: false, s2_key_draft: String::new(), has_elsevier_key: false, elsevier_key_draft: String::new(),
            sources_test_status: String::new(),
            theme_id: crate::ThemePreset::DEFAULT_LIGHT.theme_id().into(), language_id: "zh-CN".into(), font_scale_pct: DEFAULT_FONT_SCALE, reduce_motion: false,
            new_library_tab_location: Default::default(), tab_title_format: Default::default(),
            open_reader_in_window: false, open_note_in_window: false,
            shortcut_pdf_only: "Ctrl+Shift+P".into(), shortcut_bibkey: "Ctrl+Shift+B".into(),
        }
    }
}
