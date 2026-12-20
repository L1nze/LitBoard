//! 设置中心运行时上下文与「数据与备份」动作分发器。

use crate::actions_library::now_millis;
use crate::app_settings::{
    appearance_from_str, language_from_id, load_settings, preset_from_theme_id,
    save_settings_atomic,
};
use crate::settings_ops::{
    build_fulltext_index_op, create_backup_op, detect_zotero_dir, fulltext_stats_op,
    generate_mcp_config_json, import_zotero_op, list_backups_op, open_folder_in_explorer,
    register_library_to_research_op, research_stats_op, restore_backup_op,
    validate_and_move_data_dirs,
};
use crate::settings_projection::{project_settings_view, sync_view_to_settings};
use crate::state::{AppState, DispatchEffects};
use litboard_agent::PermissionMode;
use litboard_model::WorkspaceSnapshot;
use litboard_sync::{CloudMirrorPlan, PinMap, SyncPlan, WebDavTransport};
use litboard_ui::SettingsAction;
use std::path::{Path, PathBuf};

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
    pub webdav_override: Option<Box<dyn WebDavTransport + Send>>,
}

impl SettingsRuntime {
    /// 按配置目录与文献库目录构造运行时上下文。
    pub fn new(config_dir: PathBuf, library_dir: PathBuf) -> Self {
        Self {
            config_dir, library_dir, active_sync_plan: None, active_mirror_plan: None,
            sync_base: None, sync_pins: PinMap::new(), webdav_override: None,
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
        self.view.theme_preset = preset_from_theme_id(&self.settings.theme_preset);
        self.view.appearance = appearance_from_str(&self.settings.appearance);
        self.view.language = language_from_id(&self.settings.language);
        if !self.settings.active_model.is_empty() {
            self.view.agent.model_name = self.settings.active_model.clone();
        }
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
            SettingsAction::MigrateZoteroCloud => self.handle_migrate_zotero_cloud(fx),
            SettingsAction::CreateBackup => self.handle_create_backup(fx),
            SettingsAction::RefreshBackups => self.handle_refresh_backups(),
            SettingsAction::RestoreBackup(id) => self.handle_restore_backup(&id, fx),
            SettingsAction::RefreshFulltextStats => self.handle_refresh_fulltext(),
            SettingsAction::BuildFulltextIndex => self.handle_build_fulltext(fx),
            SettingsAction::ClearFulltextIndex => self.handle_clear_fulltext(fx),
            SettingsAction::RefreshResearchStats => { self.view.settings.research_stats_text = research_stats_op(&self.settings_rt.config_dir); }
            SettingsAction::BackfillResearchAbstracts => { self.view.settings.research_status = "已登记摘要回填任务（Crossref → Elsevier）".into(); }
            SettingsAction::RegisterLibraryResearch => self.handle_register_research(fx),
            other => self.dispatch_integ_prefs_action(other, fx),
        }
    }

    /// 将当前视图设置与非空凭据草稿立即落盘。
    pub(crate) fn save_settings_now(&mut self, fx: &mut DispatchEffects) {
        if let Err(err) = sync_view_to_settings(&mut self.settings, &mut self.view.settings, self.credentials.as_ref()) {
            self.view.settings.save_status = format!("凭据保存失败：{err}");
            return;
        }
        match save_settings_atomic(&self.settings_rt.config_dir, &self.settings) {
            Ok(()) => {
                self.view.settings.save_status = "设置已自动保存".into();
                self.refresh_embed_source_hint();
            }
            Err(err) => {
                self.view.settings.save_status = format!("保存失败：{err}");
                fx.toast = Some(self.view.settings.save_status.clone());
            }
        }
    }

    /// 应用原生目录/文件选择框回传路径并立即保存。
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
        self.save_settings_now(&mut fx);
        fx
    }

    /// 校验并搬移本地配置与文献库目录。
    fn handle_apply_data_dirs(&mut self, fx: &mut DispatchEffects) {
        let next_cfg = PathBuf::from(self.view.settings.config_dir.trim());
        let next_lib = PathBuf::from(self.view.settings.library_dir.trim());
        let res = validate_and_move_data_dirs(
            &self.settings_rt.config_dir, &self.settings_rt.library_dir,
            &next_cfg, &next_lib, self.library.as_mut(),
        );
        match res {
            Ok(msg) => {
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
        } else if !self.view.settings.agent_session_root.trim().is_empty() {
            PathBuf::from(self.view.settings.agent_session_root.trim())
        } else {
            self.settings_rt.config_dir.join("sessions")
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

    /// 校验并提示 Zotero 云端 PDF 迁移入口状态。
    fn handle_migrate_zotero_cloud(&mut self, fx: &mut DispatchEffects) {
        if self.settings.webdav_user.trim().is_empty() {
            self.view.settings.zotero_status = "请先在「云同步」配置 WebDAV 凭据后再迁移云端 PDF".into();
            return;
        }
        let sub = self.view.settings.zotero_webdav_folder.trim();
        let msg = format!("已就绪 Zotero 云附件迁移（子目录：{sub}）");
        self.view.settings.zotero_status = msg.clone();
        fx.toast = Some(msg);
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
        let Some(svc) = &mut self.library else { return };
        let bak = PathBuf::from(self.settings.backup_dir.trim());
        match restore_backup_op(svc, &bak, snapshot_id) {
            Ok(msg) => { self.rebuild_projection(); self.view.settings.backup_status = msg.clone(); fx.toast = Some(msg); }
            Err(err) => { self.view.settings.backup_status = format!("恢复失败：{err}"); }
        }
    }

    /// 计算全文索引统计文案。
    fn fulltext_stats_text(&self) -> String {
        let ws = self.workspace_ref();
        self.fulltext.as_ref().map_or_else(|| fulltext_stats_op(None, ws), |s| s.with_store(|f| fulltext_stats_op(Some(f), ws)))
    }

    /// 刷新全文索引统计数字。
    fn handle_refresh_fulltext(&mut self) {
        self.view.settings.pdf_index_stats = self.fulltext_stats_text();
        self.view.settings.pdf_index_status = "统计已更新".into();
    }

    /// 构建全库 PDF/EPUB FTS 全文索引。
    fn handle_build_fulltext(&mut self, fx: &mut DispatchEffects) {
        let ws = self.workspace_ref().clone();
        if self.fulltext.is_none() {
            self.fulltext = litboard_search::FulltextStore::open_in_memory().ok().map(|s| std::sync::Arc::new(litboard_search::SharedFulltextStore::new(s)));
        }
        let Some(shared) = self.fulltext.clone() else { self.view.settings.pdf_index_status = "全文存储初始化失败".into(); return; };
        match shared.with_store(|s| build_fulltext_index_op(s, &ws, now_millis())) {
            Ok(n) => {
                self.view.settings.pdf_index_stats = shared.with_store(|s| fulltext_stats_op(Some(s), &ws));
                let msg = format!("全文索引构建完成：处理 {n} 份附件");
                self.view.settings.pdf_index_status = msg.clone();
                fx.toast = Some(msg);
            }
            Err(err) => { self.view.settings.pdf_index_status = format!("构建失败：{err}"); }
        }
    }

    /// 清空全部全文索引并刷新统计。
    fn handle_clear_fulltext(&mut self, fx: &mut DispatchEffects) {
        let ws = self.workspace_ref().clone();
        if let Some(shared) = self.fulltext.clone() {
            match shared.with_store(|s| s.clear()) {
                Ok(()) => {
                    self.view.settings.pdf_index_stats = shared.with_store(|s| fulltext_stats_op(Some(s), &ws));
                    self.view.settings.pdf_index_status = "已清除全部全文索引".into();
                    fx.toast = Some("已清除全部全文索引".into());
                }
                Err(err) => { self.view.settings.pdf_index_status = format!("清除失败：{err}"); }
            }
        }
    }

    /// 将文献库活跃文献注册关联到调研库。
    fn handle_register_research(&mut self, fx: &mut DispatchEffects) {
        let ws = self.workspace_ref().clone();
        match register_library_to_research_op(&self.settings_rt.config_dir, &ws) {
            Ok(msg) => {
                self.view.settings.research_stats_text = research_stats_op(&self.settings_rt.config_dir);
                self.view.settings.research_status = msg.clone();
                fx.toast = Some(msg);
            }
            Err(err) => { self.view.settings.research_status = format!("关联失败：{err}"); }
        }
    }
}
