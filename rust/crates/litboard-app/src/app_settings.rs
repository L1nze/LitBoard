//! 应用 4 分组设置持久化数据结构与 `<config_dir>/settings.json` 原子读写引擎。

use crate::cred_vault::atomic_write_bytes;
use litboard_ui::{ThemePreset, UiAppearance, UiLanguage};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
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
    /// 期刊分区服务商（`scigreat` / `easyscholar`）。
    pub rank_provider: String,
    /// AI 助手多服务商配置列表。
    pub providers: Vec<AiProviderConfig>,
    /// 当前激活 AI 服务商 ID。
    pub active_provider_id: String,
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
    /// 科研网页检索开关。
    pub web_search_enabled: bool,
    /// 向量嵌入服务商。
    pub embed_provider: String,
    /// 向量嵌入 Base URL。
    pub embed_base_url: String,
    /// 向量嵌入模型名。
    pub embed_model: String,
    /// 亮暗主题风格 ID（兼容多套主题）。
    pub theme_preset: String,
    /// 外观模式（`system` / `light` / `dark`）。
    pub appearance: String,
    /// 界面语言（`auto` / `zh-CN` / `en`）。
    pub language: String,
    /// 界面字体缩放百分比（85–150，100 为 1.2 倍基线）。
    pub font_scale_pct: u16,
    /// 字体缩放基线版本（100 为旧基线，120 为当前基线，用于自动迁移旧配置）。
    #[serde(default = "legacy_font_scale_baseline")]
    pub font_scale_baseline: u16,
    /// 全局快捷键：切换仅搜索含 PDF 附件（默认 `Ctrl+Shift+P`）。
    pub shortcut_pdf_only: String,
    /// 全局快捷键：打开按 bibkey 检索弹窗（默认 `Ctrl+Shift+B`）。
    pub shortcut_bibkey: String,
    /// Word 写作按文档路径记忆的 CSL 样式标识。
    pub word_doc_styles: BTreeMap<String, String>,
    /// 用户主动选择跳过提醒的新版本号（如 `v2.1.0`）。
    pub ignored_update_version: String,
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
            rank_provider: "scigreat".into(), active_provider_id: p.id.clone(),
            active_model: "gpt-4.1-mini".into(), providers: vec![p],
            permission_mode: "auto".into(), auto_compact: true, show_suggestions: true,
            allow_steering: true, context_tokens: 256_000, max_output_tokens: 12_800,
            openalex_email: String::new(), web_search_enabled: false,
            embed_provider: String::new(), embed_base_url: String::new(), embed_model: String::new(),
            theme_preset: "light-linear".into(), appearance: "light".into(),
            language: "zh-CN".into(), font_scale_pct: litboard_ui::settings_state::DEFAULT_FONT_SCALE,
            font_scale_baseline: 120,
            shortcut_pdf_only: "Ctrl+Shift+P".into(), shortcut_bibkey: "Ctrl+Shift+B".into(),
            word_doc_styles: BTreeMap::new(), ignored_update_version: String::new(),
        }
    }
}

/// 加载设置，补全缺失值并校验缩放。
pub fn load_settings(config_dir: &Path, library_dir: &Path) -> AppSettings {
    let path = config_dir.join("settings.json");
    let mut cfg: AppSettings = fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    if cfg.config_dir.trim().is_empty() {
        cfg.config_dir = config_dir.to_string_lossy().into_owned();
    }
    if cfg.library_dir.trim().is_empty() {
        cfg.library_dir = library_dir.to_string_lossy().into_owned();
    }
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
    if cfg.shortcut_pdf_only.trim().is_empty() { cfg.shortcut_pdf_only = "Ctrl+Shift+P".into(); }
    if cfg.shortcut_bibkey.trim().is_empty() { cfg.shortcut_bibkey = "Ctrl+Shift+B".into(); }
    cfg
}

/// 使用 temp + rename 原子保存非敏感设置至 `<config_dir>/settings.json`。
pub fn save_settings_atomic(config_dir: &Path, settings: &AppSettings) -> Result<(), String> {
    let path = config_dir.join("settings.json");
    let json = serde_json::to_vec_pretty(settings).map_err(|e| format!("serialize settings: {e}"))?;
    atomic_write_bytes(&path, &json)
}

/// 将主题 ID 1 对 1 映射为真实独立的 `ThemePreset`。
pub fn preset_from_theme_id(id: &str) -> ThemePreset {
    match id {
        "light-linear" => ThemePreset::LinearLight,
        "dark-obsidian" => ThemePreset::ObsidianDark,
        "light-everforest" => ThemePreset::EverforestLight,
        "light-rosepine" => ThemePreset::RosePineDawn,
        "dark-rosepine" => ThemePreset::RosePineMoon,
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
        _ => ThemePreset::LinearLight,
    }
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
    if id.eq_ignore_ascii_case("en") || id.eq_ignore_ascii_case("en-us") {
        UiLanguage::EnUs
    } else {
        UiLanguage::ZhCn
    }
}
