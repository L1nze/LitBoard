//! 设置中心运行时上下文与「数据与备份」动作分发器。

use crate::actions_library::now_millis;
use crate::app_settings::{
    appearance_from_str, language_from_id, load_settings, preset_from_theme_id,
    save_settings_atomic,
};
use crate::settings_bg::BgRuntime;
use crate::settings_ops::{
    build_fulltext_index_op, create_backup_op, detect_zotero_dir, fulltext_stats_op,
    generate_mcp_config_json, import_zotero_op, list_backups_op, open_folder_in_explorer,
    research_stats_op, restore_backup_op, validate_and_move_data_dirs,
};
use crate::settings_probes::ServiceEndpoints;
use crate::settings_projection::{project_settings_view, sync_view_to_settings};
use crate::state::{AppState, DispatchEffects};
use litboard_agent::PermissionMode;
use litboard_model::WorkspaceSnapshot;
use litboard_sync::{CloudMirrorPlan, PinMap, SyncPlan, WebDavTransport};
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
    /// 上次同步基线工作区快照。
    pub sync_base: Option<WorkspaceSnapshot>,
    /// 持久化本机保留登记表。
    pub sync_pins: PinMap,
    /// 可选自定义 WebDAV 传输器（默认走真实 `WebDavClient`，测试可注入）。
    pub webdav_override: Option<Arc<Mutex<Box<dyn WebDavTransport + Send>>>>,
    /// 非阻塞后台同步与探测调度器。
    pub bg: BgRuntime,
    /// 外部学术与集成服务基址配置（测试可指向 `127.0.0.1` 桩）。
    pub endpoints: ServiceEndpoints,
}

impl SettingsRuntime {
    /// 按配置目录与文献库目录构造运行时上下文，并从磁盘加载持久化的同步基线与保留表。
    pub fn new(config_dir: PathBuf, library_dir: PathBuf) -> Self {
        let sync_base = litboard_sync::load_sync_base(&config_dir);
        let sync_pins = litboard_sync::load_sync_pins(&config_dir);
        Self {
            config_dir, library_dir, active_sync_plan: None, active_mirror_plan: None,
            sync_base, sync_pins, webdav_override: None,
            bg: BgRuntime::new(), endpoints: ServiceEndpoints::default(),
        }
    }
}

impl AppState {
    /// 启动时从磁盘加载 `settings.json` 并同步到视图、主题、语言、AI 配置与 MCP 预览。
    pub(crate) fn hydrate_settings_from_disk(&mut self) {
        self.settings = load_settings(&self.settings_rt.config_dir, &self.settings_rt.library_dir);
        self.view.settings = project_settings_view(&self.settings, self.credentials.as_ref(), &self.view.settings);
        self.view.settings.mcp_config_json = generate_mcp_config_json(&self.settings_rt.library_dir);
        self.view.settings.pdf_index_stats = self.fulltext_stats_text();
        self.view.settings.research_stats_text = research_stats_op(&self.settings_rt.config_dir);
        if let Some(svc) = &self.library
            && !self.settings.backup_dir.trim().is_empty()
            && let Ok(list) = list_backups_op(svc, Path::new(&self.settings.backup_dir))
        {
            self.view.settings.backups = list;
        }
        self.apply_loaded_prefs_to_view();
    }

    /// 将持久化偏好与 AI 默认模型投影到主界面状态。
    fn apply_loaded_prefs_to_view(&mut self) {
        self.view.update_status_text = format!("v{}", crate::live_update::APP_CURRENT_VERSION);
        self.sync_session_root();
        self.view.theme_preset = preset_from_theme_id(&self.settings.theme_preset);
        self.view.appearance = if self.settings.theme_preset == "auto" { litboard_ui::UiAppearance::System }
            else { appearance_from_str(&self.settings.appearance) };
        self.view.language = language_from_id(&self.settings.language);
        self.sync_settings_ai_to_agent_bridge();
        self.sync_settings_integrations_to_runtime();
        self.permission_mode = match self.settings.permission_mode.as_str() {
            "ask" => PermissionMode::Ask,
            "full" => PermissionMode::Full,
            _ => PermissionMode::Auto,
        };
        self.view.agent.permission_mode = crate::tools_bridge::permission_mode_label(self.permission_mode).into();
        self.refresh_embed_source_hint();
    }

    /// 处理设置中心与云同步弹窗全部意图动作。
    pub(crate) fn dispatch_settings_action(&mut self, action: SettingsAction, fx: &mut DispatchEffects) {
        match action {
            SettingsAction::SaveNow => self.save_settings_now(fx),
            SettingsAction::PickPath(key) => { fx.settings_file_dialog = Some(key); }
            SettingsAction::ApplyDataDirs => self.handle_apply_data_dirs(fx),
            SettingsAction::OpenFolder(key) => self.handle_open_folder(&key, fx),
            SettingsAction::DetectZotero => self.handle_detect_zotero(fx),
            SettingsAction::ImportZotero => self.handle_import_zotero(fx),
            SettingsAction::MigrateZoteroCloud => self.start_zotero_cloud_migration(fx),
            SettingsAction::CreateBackup => self.handle_create_backup(fx),
            SettingsAction::RefreshBackups => self.handle_refresh_backups(),
            SettingsAction::RestoreBackup(id) => self.handle_restore_backup(&id, fx),
            SettingsAction::RefreshFulltextStats => self.handle_refresh_fulltext(),
            SettingsAction::BuildFulltextIndex => self.handle_build_fulltext(fx),
            SettingsAction::ClearFulltextIndex => self.handle_clear_fulltext(fx),
            SettingsAction::RefreshResearchStats => { self.view.settings.research_stats_text = research_stats_op(&self.settings_rt.config_dir); }
            other => self.dispatch_integ_prefs_action(other, fx),
        }
    }

    /// 保存设置和凭据，失败时向调用者报告。
    pub(crate) fn save_settings_checked(&mut self, fx: &mut DispatchEffects) -> bool {
        let result = sync_view_to_settings(&mut self.settings, &mut self.view.settings, self.credentials.as_ref())
            .map_err(|err| format!("凭据保存失败：{err}"))
            .and_then(|_| save_settings_atomic(&self.settings_rt.config_dir, &self.settings).map_err(|e| format!("保存失败：{e}")));
        if let Err(err) = result {
            self.view.settings.save_status = err.clone();
            fx.toast = Some(err);
            return false;
        }
        self.view.settings.save_status = "设置已自动保存".into();
        if !self.settings.allow_steering { self.view.agent.pending_steering.clear(); }
        if !self.view.settings_open { self.sync_session_root(); }
        self.sync_settings_ai_to_agent_bridge();
        self.sync_settings_integrations_to_runtime();
        self.refresh_embed_source_hint();
        true
    }

    /// 将设置草稿立即落盘。
    pub(crate) fn save_settings_now(&mut self, fx: &mut DispatchEffects) { self.save_settings_checked(fx); }

    /// 应用目录或文件选择结果并保存。
    pub fn apply_picked_settings_path(&mut self, key: &str, path: &Path) -> DispatchEffects {
        let s = path.to_string_lossy().into_owned();
        match key {
            "config" => self.view.settings.config_dir = s,
            "library" => self.view.settings.library_dir = s,
            "agent" => self.view.settings.agent_session_root = s,
            "zotero" => self.view.settings.zotero_dir = s,
            "backup" => { self.view.settings.backup_dir = s; self.handle_refresh_backups(); }
            "bib" => self.view.settings.bib_export_path = s,
            _ => {}
        }
        let mut fx = DispatchEffects::default();
        if self.save_settings_checked(&mut fx) && key == "agent" { self.sync_session_root(); }
        fx
    }

    /// 校验并搬移本地配置与文献库目录。
    fn handle_apply_data_dirs(&mut self, fx: &mut DispatchEffects) {
        self.release_reader_storage();
        let next_cfg = PathBuf::from(self.view.settings.config_dir.trim());
        let next_lib = PathBuf::from(self.view.settings.library_dir.trim());
        let res = validate_and_move_data_dirs(
            &self.settings_rt.config_dir, &self.settings_rt.library_dir,
            &next_cfg, &next_lib, self.library.as_mut(),
        );
        match res {
            Ok(msg) => {
                if let Some(cfg) = &mut self.config_dir { cfg.clone_from(&next_cfg); }
                if let Some(lib) = &mut self.library_dir { lib.clone_from(&next_lib); }
                self.settings_rt.config_dir = next_cfg;
                self.settings_rt.library_dir = next_lib;
                self.view.settings.mcp_config_json = generate_mcp_config_json(&self.settings_rt.library_dir);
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

    /// 打开会话或备份目录。
    fn handle_open_folder(&mut self, key: &str, fx: &mut DispatchEffects) {
        let path = if key == "backup" {
            PathBuf::from(self.view.settings.backup_dir.trim())
        } else {
            self.sync_session_root();
            self.agent_store.sessions_root().to_owned()
        };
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

    /// 导入 Zotero 本地文献库并刷新界面投影。
    fn handle_import_zotero(&mut self, fx: &mut DispatchEffects) {
        let dir = PathBuf::from(self.view.settings.zotero_dir.trim());
        match import_zotero_op(&dir, self.library.as_mut(), &mut self.memory_ws, now_millis()) {
            Ok(msg) => { self.rebuild_projection(); self.view.settings.zotero_status = msg.clone(); fx.toast = Some(msg); }
            Err(err) => { self.view.settings.zotero_status = format!("导入失败：{err}"); }
        }
    }

    /// 执行完整备份（带路径防嵌套校验）。
    fn handle_create_backup(&mut self, fx: &mut DispatchEffects) {
        self.save_settings_now(fx);
        let Some(svc) = &self.library else {
            self.view.settings.backup_status = "演示模式无本地 SQLite 库，请打开真实文献库后再备份".into();
            return;
        };
        let bak = PathBuf::from(self.settings.backup_dir.trim());
        match create_backup_op(svc, &bak, &self.settings_rt.config_dir, &self.settings_rt.library_dir, self.settings.backup_keep_limit) {
            Ok((msg, list)) => { self.view.settings.backups = list; self.view.settings.backup_status = msg.clone(); fx.toast = Some(msg); }
            Err(err) => { self.view.settings.backup_status = format!("备份失败：{err}"); }
        }
    }

    /// 刷新备份快照列表。
    fn handle_refresh_backups(&mut self) {
        let Some(svc) = &self.library else { return };
        if let Ok(list) = list_backups_op(svc, Path::new(self.view.settings.backup_dir.trim())) {
            self.view.settings.backups = list;
        }
    }

    /// 从选定备份快照恢复文献库。
    fn handle_restore_backup(&mut self, snapshot_id: &str, fx: &mut DispatchEffects) {
        self.release_reader_storage();
        let Some(svc) = &mut self.library else { return };
        let bak = PathBuf::from(self.settings.backup_dir.trim());
        match restore_backup_op(svc, &bak, snapshot_id) {
            Ok(msg) => { self.rebuild_projection(); self.view.settings.backup_status = msg.clone(); fx.toast = Some(msg); }
            Err(err) => { self.view.settings.backup_status = format!("恢复失败：{err}"); }
        }
    }

    /// 计算全文索引统计文案（未加载内存索引时直接查 `litboard.sqlite` 轻量行数，零启动开销）。
    fn fulltext_stats_text(&self) -> String {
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

    /// 构建全库 PDF/EPUB FTS 全文索引。
    fn handle_build_fulltext(&mut self, fx: &mut DispatchEffects) {
        self.ensure_fulltext_loaded();
        let Some(shared) = &self.fulltext else { self.view.settings.pdf_index_status = "全文存储初始化失败".into(); return; };
        match shared.with_store(|s| build_fulltext_index_op(s, self.workspace_ref(), now_millis())) {
            Ok(n) => {
                self.view.settings.pdf_index_stats = self.fulltext_stats_text();
                let msg = format!("全文索引构建完成：处理 {n} 份附件");
                self.view.settings.pdf_index_status = msg.clone();
                fx.toast = Some(msg);
            }
            Err(err) => { self.view.settings.pdf_index_status = format!("构建失败：{err}"); }
        }
    }

    /// 清空全部全文索引并刷新统计。
    fn handle_clear_fulltext(&mut self, fx: &mut DispatchEffects) {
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
