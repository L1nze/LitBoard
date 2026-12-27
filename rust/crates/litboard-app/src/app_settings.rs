//! 应用 4 分组设置持久化数据结构与 `<config_dir>/settings.json` 原子读写引擎。

use crate::cred_vault::atomic_write_bytes;
use litboard_ui::{ThemePreset, UiAppearance, UiLanguage};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[path = "settings_guard.rs"]
mod guard;
#[path = "settings_layout.rs"]
mod layout;
pub use layout::LayoutPreferences;
pub(crate) use guard::check_writable;
use std::path::Path;

/// 单个 AI 助手服务商持久化配置（不含 API Key，凭据独立隔离保存）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AiProviderConfig {
    /// 服务商唯一标识。
    pub id: String,
    /// 显示名称。
    pub name: String,
    /// 接口协议（`openai_chat` / `openai_responses` / `anthropic`）。
    pub protocol: String,
    /// API Base URL。
    pub base_url: String,
    /// 可选模型名列表。
    pub models: Vec<String>,
}

impl Default for AiProviderConfig {
    fn default() -> Self {
        Self {
            id: "openai".into(),
            name: "OpenAI 兼容".into(),
            protocol: "openai_chat".into(),
            base_url: "https://api.openai.com/v1".into(),
            models: vec!["gpt-4.1-mini".into()],
        }
    }
}

/// 持久化至 `<config_dir>/settings.json` 的全部非敏感应用设置（4 大分组）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AppSettings {
    /// 配置与缓存目录。
    pub config_dir: String,
    /// 文献库目录。
    pub library_dir: String,
    /// AI 助手会话根目录。
    pub agent_session_root: String,
    /// Zotero 本机数据目录。
    pub zotero_dir: String,
    /// Zotero 云附件子目录。
    pub zotero_webdav_folder: String,
    /// 旧版完整备份目录，仅用于损坏库恢复。
    #[serde(rename = "backupDir", skip_serializing_if = "String::is_empty")]
    pub legacy_backup_dir: String,
    /// WebDAV 地址。
    pub webdav_url: String,
    /// WebDAV 账号。
    pub webdav_user: String,
    /// WebDAV 同步目录名。
    pub webdav_folder: String,
    /// WebDAV 限流档位（`free` / `pro` / `unlimited`）。
    pub webdav_pacing: String,
    /// 内容变化时自动同步。
    pub auto_sync: bool,
    /// BibTeX 自动导出路径。
    pub bib_export_path: String,
    /// PDF 重命名模板。
    pub pdf_rename_template: String,
    /// 导入后自动重命名 PDF。
    pub auto_rename_on_import: bool,
    /// 划词翻译服务商。
    pub translator_provider: String,
    /// 划词翻译目标语言。
    pub translator_target: String,
    /// 划词翻译模型。
    pub translator_model: String,
    /// 划选自动翻译开关。
    pub auto_translate: bool,
    /// PDF 文内查找区分大小写。
    pub pdf_find_case_sensitive: bool,
    /// PDF 文内查找仅匹配完整单词。
    pub pdf_find_whole_word: bool,
    /// 期刊分区服务商（`scigreat` / `easyscholar`）。
    pub rank_provider: String,
    /// AI 助手多服务商配置列表。
    pub providers: Vec<AiProviderConfig>,
    /// 当前激活 AI 服务商 ID。
    pub active_provider_id: String,
    /// 便携配置最近一次变更或同步的版本。
    pub config_updated_at: i64,
    /// 尚未选择便携偏好时优先首次拉取。
    pub portable_first_pull: bool,
    /// 当前激活 AI 模型名。
    pub active_model: String,
    /// AI 助手权限模式（`auto` / `ask` / `full`）。
    pub permission_mode: String,
    /// 自动压缩上下文。
    pub auto_compact: bool,
    /// 空会话显示引导建议。
    pub show_suggestions: bool,
    /// 生成中允许排队补充要求。
    pub allow_steering: bool,
    /// 模型上下文 token 上限。
    pub context_tokens: u32,
    /// 最大输出 token 上限。
    pub max_output_tokens: u32,
    /// OpenAlex / Crossref polite pool 邮箱。
    pub openalex_email: String,
    /// 亮暗主题风格 ID（兼容多套主题）。
    pub theme_preset: String,
    /// 从主题 ID 派生的兼容外观字段。
    pub appearance: String,
    /// 界面语言（`auto` / `zh-CN` / `en`）。
    pub language: String,
    /// 界面字体缩放百分比（85–150，100 为 1.2 倍基线）。
    pub font_scale_pct: u16,
    /// 关闭界面装饰性动效。
    pub reduce_motion: bool,
    /// 字体缩放基线版本（100 为旧基线，120 为当前基线，用于自动迁移旧配置）。
    #[serde(default = "legacy_font_scale_baseline")]
    pub font_scale_baseline: u16,
    /// 全局快捷键：切换仅搜索含 PDF 附件（默认 `Ctrl+Shift+P`）。
    pub shortcut_pdf_only: String,
    /// 全局快捷键：打开按 bibkey 检索弹窗（默认 `Ctrl+Shift+B`）。
    pub shortcut_bibkey: String,
    /// 全局 CSL 样式键，作为引用弹窗及新 Word 文档默认值。
    pub citation_style: String,
    /// 已导入及下载的 CSL 样式键与标题。
    pub custom_csl_styles: BTreeMap<String, String>,
    /// Word 写作按文档路径记忆的 CSL 样式标识。
    pub word_doc_styles: BTreeMap<String, String>,
    /// 用户主动选择跳过提醒的新版本号（如 `v2.1.0`）。
    pub ignored_update_version: String,
    /// 侧栏、目录树、统计及列设置。
    pub layout: LayoutPreferences,
    #[doc = "新库标签的初始位置。"] pub new_library_tab_location: litboard_ui::settings_state::NewLibraryTabLocation,
    #[doc = "阅读标签的标题格式。"] pub tab_title_format: litboard_ui::settings_state::TabTitleFormat,
    #[doc = "默认在独立窗口打开阅读器。"] pub open_reader_in_window: bool,
    #[doc = "默认在独立窗口打开笔记。"] pub open_note_in_window: bool,
    /// 当前会话禁止覆盖的原因。
    #[serde(skip)]
    pub write_block: Option<String>,
}

impl Default for AppSettings {
    /// 建立应用默认偏好。
    fn default() -> Self {
        let p = AiProviderConfig::default();
        Self {
            config_dir: String::new(), library_dir: String::new(), agent_session_root: String::new(),
            zotero_dir: String::new(), zotero_webdav_folder: "zotero".into(),
            legacy_backup_dir: String::new(),
            webdav_url: "https://dav.jianguoyun.com/dav/".into(), webdav_user: String::new(),
            webdav_folder: "LitBoard".into(), webdav_pacing: "free".into(), auto_sync: true,
            bib_export_path: String::new(), pdf_rename_template: "{author} - {year} - {title}".into(),
            auto_rename_on_import: false, translator_provider: "volc".into(),
            translator_target: "zh".into(), translator_model: String::new(), auto_translate: false,
            pdf_find_case_sensitive: false, pdf_find_whole_word: false,
            rank_provider: "scigreat".into(), active_provider_id: p.id.clone(),
            active_model: "gpt-4.1-mini".into(), providers: vec![p], config_updated_at: 0, portable_first_pull: true,
            permission_mode: "auto".into(), auto_compact: true, show_suggestions: true,
            allow_steering: true, context_tokens: 256_000, max_output_tokens: 12_800,
            openalex_email: String::new(),
            theme_preset: ThemePreset::DEFAULT_LIGHT.theme_id().into(), appearance: "light".into(),
            language: "zh-CN".into(), font_scale_pct: litboard_ui::settings_state::DEFAULT_FONT_SCALE, reduce_motion: false,
            font_scale_baseline: 120,
            shortcut_pdf_only: "Ctrl+Shift+P".into(), shortcut_bibkey: "Ctrl+Shift+B".into(),
            citation_style: litboard_ui::WordStyleOption::Gbt7714.id().into(), custom_csl_styles: BTreeMap::new(),
            word_doc_styles: BTreeMap::new(), ignored_update_version: String::new(),
            layout: LayoutPreferences::default(), write_block: None,
            new_library_tab_location: Default::default(), tab_title_format: Default::default(),
            open_reader_in_window: false, open_note_in_window: false,
        }
    }
}

/// 加载设置，补全缺失值并校验缩放。
pub fn load_settings(config_dir: &Path, library_dir: &Path) -> AppSettings {
    let path = config_dir.join("settings.json");
    let mut cfg = match guard::read_settings(&path) {
        Ok(value) => value.unwrap_or_default(),
        Err(error) => AppSettings { permission_mode: "ask".into(), write_block: Some(error), ..Default::default() },
    };
    // 已打开的路径为准，旧设置可能保存了上次未应用的输入。
    cfg.config_dir = config_dir.to_string_lossy().into_owned();
    cfg.library_dir = library_dir.to_string_lossy().into_owned();
    if cfg.providers.is_empty() {
        cfg.providers.push(AiProviderConfig::default());
    }
    if cfg.font_scale_baseline < 120 {
        let ratio = f32::from(cfg.font_scale_pct) / litboard_ui::settings_state::BASE_FONT_SCALE_FACTOR;
        cfg.font_scale_pct = litboard_ui::settings_state::font_scale(ratio.round() as u16);
        cfg.font_scale_baseline = 120;
    } else {
        cfg.font_scale_pct = litboard_ui::settings_state::font_scale(cfg.font_scale_pct);
    }
    (cfg.shortcut_pdf_only, cfg.shortcut_bibkey) = litboard_ui::shortcuts_handler::safe_shortcuts(
        &cfg.shortcut_pdf_only, &cfg.shortcut_bibkey,
    );
    cfg.set_theme_id(canonical_theme_id(&cfg.theme_preset));
    cfg
}

/// 校验并原子保存非敏感设置。
pub fn save_settings_atomic(config_dir: &Path, settings: &AppSettings) -> Result<(), String> {
    let path = config_dir.join("settings.json");
    check_writable(config_dir, settings)?;
    let json = serde_json::to_vec_pretty(settings).map_err(|e| format!("serialize settings: {e}"))?;
    atomic_write_bytes(&path, &json)
}

/// 由主题标识还原预设。
pub fn preset_from_theme_id(id: &str) -> ThemePreset {
    match id {
        "light-linear" => ThemePreset::LinearLight,
        "dark-obsidian" => ThemePreset::ObsidianDark,
        "light-everforest" => ThemePreset::EverforestLight,
        "light-rosepine" => ThemePreset::RosePineDawn,
        "dark-rosepine" => ThemePreset::RosePineMoon,
        "academic-slate" => ThemePreset::AcademicSlate,
        "light-github" => ThemePreset::GithubLight,
        "light-catppuccin" => ThemePreset::CatppuccinLatte,
        "light-solarized" => ThemePreset::SolarizedLight,
        "light-onelight" => ThemePreset::OneLight,
        "light-gruvbox" => ThemePreset::GruvboxLight,
        "warm-editorial" => ThemePreset::WarmEditorial,
        "dark-catppuccin" | "catppuccin-mocha" => ThemePreset::CatppuccinMocha,
        "dark-dracula" => ThemePreset::Dracula,
        "dark-tokyonight" => ThemePreset::TokyoNight,
        "dark-nord" => ThemePreset::Nord,
        "dark-onedark" => ThemePreset::OneDark,
        _ => ThemePreset::DEFAULT_LIGHT,
    }
}

impl AppSettings {
    /// 设置规范的主题 ID 并写回兼容外观字段。
    pub(crate) fn set_theme_id(&mut self, id: &str) {
        self.theme_preset = canonical_theme_id(id).into();
        self.appearance = match appearance_for_theme_id(id) {
            UiAppearance::System => "system",
            UiAppearance::Light => "light",
            UiAppearance::Dark => "dark",
        }.into();
    }
}

/// 保留跟随系统选项并规范化固定主题 ID。
pub(crate) fn canonical_theme_id(id: &str) -> &'static str {
    if id == "auto" { "auto" } else { preset_from_theme_id(id).theme_id() }
}

/// 从主题 ID 推导外观，不依赖旧的兼容字段。
pub(crate) fn appearance_for_theme_id(id: &str) -> UiAppearance {
    if id == "auto" { UiAppearance::System } else { appearance_for_preset(preset_from_theme_id(id)) }
}

/// 将固定主题映射到其原生外观。
pub(crate) fn appearance_for_preset(preset: ThemePreset) -> UiAppearance {
    if preset.is_dark() { UiAppearance::Dark } else { UiAppearance::Light }
}

/// 将设置中的外观字符串还原为 `UiAppearance`。
pub fn appearance_from_str(s: &str) -> UiAppearance {
    match s {
        "dark" => UiAppearance::Dark,
        "light" => UiAppearance::Light,
        _ => UiAppearance::System,
    }
}

/// 反序列化缺失基线字段的旧配置时返回旧基线 100。
fn legacy_font_scale_baseline() -> u16 { 100 }

/// 将语言 ID 还原为 CPUI `UiLanguage`。
pub fn language_from_id(id: &str) -> UiLanguage {
    language_with_system(id, || cpui::preferred_languages().into_iter().next())
}

/// 按系统首选语言解析自动选项。
pub fn language_with_system(id: &str, system: impl FnOnce() -> Option<String>) -> UiLanguage {
    let tag = if id.eq_ignore_ascii_case("auto") { system().unwrap_or_default() } else { id.to_owned() };
    if tag.split(['-', '_']).next().is_some_and(|s| s.eq_ignore_ascii_case("en")) {
        UiLanguage::EnUs
    } else { UiLanguage::ZhCn }
}
