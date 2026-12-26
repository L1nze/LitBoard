//! 设置中心运行时上下文与「数据管理」动作分发器。

use crate::app_settings::{
    appearance_for_theme_id, language_from_id, load_settings, preset_from_theme_id,
};
use crate::settings_bg::BgRuntime;
use crate::settings_ops::{
    detect_zotero_dir, fulltext_stats_op,
    open_folder_in_explorer,
    research_stats_op, validate_and_move_data_dirs,
};
use crate::settings_probes::ServiceEndpoints;
use crate::settings_projection::{project_settings_view, save_view_settings};
use crate::state::{AppState, DispatchEffects};
#[path = "settings_secrets.rs"]
pub(crate) mod secrets;
use litboard_agent::PermissionMode;
use litboard_sync::{CloudMirrorPlan, SyncPlan, WebDavTransport, ledger_store::{SyncState, load_sync_state}};
use litboard_ui::SettingsAction;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// 应用层持有的设置路径、同步计划缓存与可选自定义 WebDAV 传输桩。
pub struct SettingsRuntime {
    /// 当前配置目录（用于落盘 `settings.json` 与调研库）。
    pub config_dir: PathBuf,
    /// 当前文献库目录（用于 `litboard.sqlite` 与 MCP 生成）。
    pub library_dir: PathBuf,
    /// 当前打开的双向同步/恢复计划。
    pub active_sync_plan: Option<SyncPlan>,
    /// 当前打开的云端整理计划。
    pub active_mirror_plan: Option<CloudMirrorPlan>,
    /// 上次同步的远端身份、基线与保留登记。
    pub sync_state: Option<SyncState>,
    /// 可选自定义 WebDAV 传输器（默认走真实 `WebDavClient`，测试可注入）。
    pub webdav_override: Option<Arc<Mutex<Box<dyn WebDavTransport + Send>>>>,
    /// 非阻塞后台同步与探测调度器。
    pub bg: BgRuntime,
    /// 后台云同步实时进度文本槽位。
    pub sync_progress: Arc<Mutex<Option<String>>>,
    /// 外部学术与集成服务基址配置（测试可指向 `127.0.0.1` 桩）。
    pub endpoints: ServiceEndpoints,
}

impl SettingsRuntime {
    /// 构造运行时并加载带身份的同步状态。
    pub fn new(config_dir: PathBuf, library_dir: PathBuf) -> Self {
        let sync_state = load_sync_state(&config_dir);
        Self {
            config_dir, library_dir, active_sync_plan: None, active_mirror_plan: None,
            sync_state, webdav_override: None,
            bg: BgRuntime::new(), sync_progress: Arc::new(Mutex::new(None)), endpoints: ServiceEndpoints::default(),
        }
    }
}

impl AppState {
    /// 启动时从磁盘加载 `settings.json` 并同步到视图、主题、语言、AI 配置与 MCP 预览。
    pub(crate) fn hydrate_settings_from_disk(&mut self) {
        self.hydrate_settings(None, None);
    }

    /// 装载偏好并保护迁移或读取失败的配置。
    pub(crate) fn hydrate_settings(&mut self, temporary: Option<crate::app_settings::AppSettings>, error: Option<&String>) {
        self.settings = temporary.unwrap_or_else(|| load_settings(&self.settings_rt.config_dir, &self.settings_rt.library_dir));
        if let Some(err) = error && !self.settings_rt.config_dir.join("settings.json").is_file() {
            self.settings.write_block = Some(format!("旧版设置迁移失败，请重启重试：{err}"));
        }
        self.settings.layout.restore(&mut self.view);
        if let Some(err) = &self.settings.write_block {
            self.view.status_banner = Some(err.clone());
            self.view.settings.save_status = err.clone();
        }
        self.view.settings = project_settings_view(&self.settings, self.credentials.as_ref(), &self.view.settings);
        self.acknowledge_sync_edits();
        self.view.settings.mcp_config_json = self.current_mcp_config();
        self.view.settings.pdf_index_stats = self.fulltext_stats_text();
        self.view.settings.research_stats_text = "打开数据管理时统计调研库".into();
        self.apply_loaded_prefs_to_view();
    }

    /// 将持久化偏好与 AI 默认模型投影到主界面状态。
    fn apply_loaded_prefs_to_view(&mut self) {
        self.view.update_status_text = format!("v{}", crate::live_update::APP_CURRENT_VERSION);
        self.sync_session_root();
        let theme_id = &self.view.settings.theme_id;
        self.view.theme_preset = preset_from_theme_id(theme_id);
        self.view.appearance = appearance_for_theme_id(theme_id);
        self.view.language = language_from_id(&self.settings.language);
        self.sync_settings_ai_to_agent_bridge();
        self.sync_settings_integrations_to_runtime_quiet();
        self.permission_mode = match self.settings.permission_mode.as_str() {
            "ask" => PermissionMode::Ask,
            "full" => PermissionMode::Full,
            _ => PermissionMode::Auto,
        };
        self.view.agent.permission_mode = crate::tools_bridge::permission_mode_label(self.permission_mode).into();
    }

    /// 处理设置中心与云同步弹窗全部意图动作。
    pub(crate) fn dispatch_settings_action(&mut self, action: SettingsAction, fx: &mut DispatchEffects) {
        match action {
            SettingsAction::SaveNow => self.save_settings_now(fx),
            SettingsAction::CopySecret(field) => self.copy_secret(field, fx),
            SettingsAction::SelectTranslator(provider) => self.select_secret_provider(provider, false, fx),
            SettingsAction::SelectRankProvider(provider) => self.select_secret_provider(provider, true, fx),
            SettingsAction::PickPath(key) => { fx.settings_file_dialog = Some(key); }
            SettingsAction::ApplyDataDirs => self.handle_apply_data_dirs(fx),
            SettingsAction::OpenFolder(key) => self.handle_open_folder(&key, fx),
            SettingsAction::DetectZotero => self.handle_detect_zotero(fx),
            SettingsAction::ImportZotero => self.handle_direct_zotero_import(fx),
            SettingsAction::ExportZoteroReport => self.request_zotero_report_export(fx),
            SettingsAction::MigrateZoteroCloud => self.start_zotero_cloud_migration(fx),
            SettingsAction::RefreshFulltextStats => self.handle_refresh_fulltext(),
            SettingsAction::BuildFulltextIndex => self.start_fulltext_build_job(None, false, true, fx),
            SettingsAction::CancelFulltextIndex => self.handle_cancel_fulltext(fx),
            SettingsAction::ClearFulltextIndex => self.handle_clear_fulltext(fx),
            SettingsAction::RefreshResearchStats => { self.view.settings.research_stats_text = research_stats_op(self.research_db.as_deref()); }
            other => self.dispatch_integ_prefs_action(other, fx),
        }
    }

    /// 保存设置和凭据，失败时向调用者报告。
    pub(crate) fn save_settings_checked(&mut self, fx: &mut DispatchEffects) -> bool {
        if let Err(err) = self.validate_session_root(&self.view.settings.agent_session_root) {
            self.view.settings.agent_session_root.clone_from(&self.settings.agent_session_root);
            self.view.settings.save_status = err.clone();
            fx.toast = Some(err);
            return false;
        }
        let sync_identity = self.sync_settings_identity();
        let result = save_view_settings(&self.settings_rt.config_dir, &mut self.settings, &mut self.view, self.credentials.as_ref());
        if let Err(err) = result {
            self.view.settings.save_status = err.clone();
            fx.toast = Some(err);
            return false;
        }
        self.sync_settings_changed(sync_identity);
        self.view.settings.save_status = "设置已自动保存".into();
        if !self.settings.allow_steering { self.view.agent.pending_steering.clear(); }
        if !self.view.settings_open { self.sync_session_root(); }
        self.sync_settings_ai_to_agent_bridge();
        self.sync_settings_integrations_to_runtime();
        true
    }

    /// 仅提交布局变化，保留未提交的服务配置。
    pub(crate) fn save_layout(&mut self, fx: &mut DispatchEffects) -> bool {
        if self.library.is_none() || self.view.workspace_window_id != 0 || !self.settings.layout.changed(&self.view) { return true; }
        let mut next = self.settings.clone();
        next.capture_layout(&self.view);
        if let Err(err) = crate::app_settings::save_settings_atomic(&self.settings_rt.config_dir, &next) {
            self.view.settings.save_status = err.clone();
            fx.toast = Some(err);
            return false;
        }
        self.settings = next;
        true
    }

    /// 关窗前冲刷设置草稿及布局。
    pub(crate) fn flush_preferences(&mut self, fx: &mut DispatchEffects) -> bool {
        let v = &self.view.settings;
        let has_secret = [&v.webdav_password_draft, &v.translator_key_draft, &v.rank_key_draft,
            &v.openalex_key_draft, &v.wanfang_key_draft, &v.s2_key_draft, &v.elsevier_key_draft]
            .iter().any(|s| !s.is_empty()) || v.providers.iter().any(|p| !p.api_key_draft.is_empty());
        if self.view.settings_open || has_secret { self.save_settings_checked(fx) } else { self.save_layout(fx) }
    }

    /// 将设置草稿立即落盘。
    pub(crate) fn save_settings_now(&mut self, fx: &mut DispatchEffects) { self.save_settings_checked(fx); }

    /// 应用目录或文件选择结果并保存。
    pub fn apply_picked_settings_path(&mut self, key: &str, path: &Path) -> DispatchEffects {
        let s = path.to_string_lossy().into_owned();
        match key {
            "data" => {
                self.view.settings.data_dir_draft = s;
                self.view.settings.data_path_status = "确认后将复制并核对数据，原目录保留".into();
                return DispatchEffects::default();
            }
            "agent" => {
                if let Err(err) = self.validate_session_root(&s) {
                    self.view.settings.save_status = err.clone();
                    return DispatchEffects { toast: Some(err), ..Default::default() };
                }
                self.view.settings.agent_session_root = s;
            }
            "zotero" => self.view.settings.zotero_dir = s,
            "bib" => self.view.settings.bib_export_path = s,
            _ => {}
        }
        let mut fx = DispatchEffects::default();
        if self.save_settings_checked(&mut fx) && key == "agent" { self.sync_session_root(); }
        fx
    }

    /// 校验并搬移本地配置与文献库目录。
    fn handle_apply_data_dirs(&mut self, fx: &mut DispatchEffects) {
        if self.settings_rt.bg.fulltext_busy {
            let msg = "请先取消正在进行的全文索引构建".to_owned();
            self.view.settings.data_path_status = msg.clone();
            fx.toast = Some(msg);
            return;
        }
        self.release_reader_storage();
        let next_cfg = PathBuf::from(self.view.settings.config_dir.trim());
        let next_lib = PathBuf::from(self.view.settings.library_dir.trim());
        let rt=&self.settings_rt;
        let res = validate_and_move_data_dirs(&rt.config_dir, &rt.library_dir, &next_cfg, &next_lib, self.library.as_mut());
        match res {
            Ok(msg) => {
                if let Some(cfg) = &mut self.config_dir { cfg.clone_from(&next_cfg); }
                if let Some(lib) = &mut self.library_dir { lib.clone_from(&next_lib); }
                self.settings_rt.config_dir = next_cfg;
                self.settings_rt.library_dir = next_lib;
                self.view.settings.mcp_config_json = self.current_mcp_config();
                self.view.settings.data_path_status = msg.clone();
                self.save_settings_now(fx);
                fx.toast = Some(msg);
            }
            Err(err) => {
                self.view.settings.data_path_status = format!("校验未通过：{err}");
                fx.toast = Some(self.view.settings.data_path_status.clone());
            }
        }
    }

    /// 打开会话目录。
    fn handle_open_folder(&mut self, key: &str, fx: &mut DispatchEffects) {
        if key != "agent" { return; }
        self.sync_session_root();
        let path = self.agent_store.sessions_root().to_owned();
        if let Err(err) = open_folder_in_explorer(&path) { fx.toast = Some(err); }
    }

    /// 自动检测本机 Zotero 路径。
    fn handle_detect_zotero(&mut self, fx: &mut DispatchEffects) {
        if let Some(dir) = detect_zotero_dir() {
            self.view.settings.zotero_dir = dir.to_string_lossy().into_owned();
            self.view.settings.zotero_status = format!("已检测到 Zotero 目录：{}", dir.display());
            self.save_settings_now(fx);
        } else {
            self.view.settings.zotero_status = "未自动检测到本机 zotero.sqlite，请手动选择目录".into();
        }
    }

    /// 计算全文索引统计文案（未加载内存索引时直接查 `litboard.sqlite` 轻量行数，零启动开销）。
    pub(crate) fn fulltext_stats_text(&self) -> String {
        let ws = self.workspace_ref();
        if let Some(s) = &self.fulltext {
            return s.with_store(|f| fulltext_stats_op(Some(f), ws));
        }
        if let Some(dir) = &self.library_dir
            && let Ok(conn) = rusqlite::Connection::open_with_flags(dir.join("litboard.sqlite"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            && let Ok(indexed) = conn.query_row("SELECT COUNT(*) FROM pdf_text", [], |r| r.get::<_, i64>(0))
        {
            let total = ws.papers.iter().filter(|p| p.deleted_at.is_none()).count();
            return format!("已索引 {indexed} 份附件（库内活跃文献 {total} 篇，按需载入）");
        }
        fulltext_stats_op(None, ws)
    }

    /// 刷新全文索引统计数字。
    fn handle_refresh_fulltext(&mut self) {
        self.view.settings.pdf_index_stats = self.fulltext_stats_text();
        self.view.settings.pdf_index_status = "统计已更新".into();
    }

    /// 清空全部全文索引并刷新统计。
    fn handle_clear_fulltext(&mut self, fx: &mut DispatchEffects) {
        if self.settings_rt.bg.fulltext_busy {
            let msg = "请先取消正在进行的全文索引构建".to_owned();
            self.view.settings.pdf_index_status = msg.clone();
            fx.toast = Some(msg);
            return;
        }
        self.pause_auto_index(false);
        self.ensure_fulltext_loaded();
        let Some(shared) = &self.fulltext else { self.view.settings.pdf_index_status = "全文存储初始化失败".into(); return; };
        match shared.with_store(|s| s.clear()) {
            Ok(()) => {
                self.view.settings.pdf_index_stats = self.fulltext_stats_text();
                self.view.settings.pdf_index_status = "已清除全部全文索引".into();
                fx.toast = Some("已清除全部全文索引".into());
            }
            Err(err) => { self.view.settings.pdf_index_status = format!("清除失败：{err}"); }
        }
    }
}
