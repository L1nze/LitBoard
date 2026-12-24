//! 真实设置动作和 SQLite 重开验证单目录合并、凭据、会话、同步台账与失败回滚。
use litboard_agent::SessionStore;
use litboard_app::{AppState, data_bootstrap::{resolve_startup_data_paths,write_locator_file}};
use litboard_library::WorkspaceService;
use litboard_research::{ResearchDb, ResearchWork};
use litboard_ui::{SettingsAction, UiAction};
use serde_json::json;
use std::fs;
use std::path::{Path,PathBuf};

struct Fixture {
    temp: tempfile::TempDir,
    config: PathBuf,
    library: PathBuf,
    target: PathBuf,
}

impl Fixture {
    /// 为旧部署建立独立两目录和两份数据库。
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("配置目录");
        let library = temp.path().join("旧文献库");
        let target = temp.path().join("LitBoard 资料");
        let mut svc = WorkspaceService::open(&config, &library).unwrap();
        svc.upsert_paper(serde_json::from_value(json!({"id":"P1","title":"Original paper"})).unwrap());
        svc.save_incremental().unwrap().into_result().unwrap();
        let mut catalog = ResearchDb::open(&config.join("research")).unwrap();
        catalog.upsert_works(&[ResearchWork{id:"W4285".into(),title:"Research article".into(),..Default::default()}]).unwrap();
        fs::create_dir_all(config.join(".ai_cache")).unwrap();
        fs::write(config.join(".ai_cache/research.db"),b"unrelated").unwrap();
        fs::write(config.join("research/vec.db"),b"disabled").unwrap();
        fs::write(config.join("sync-pins.json"),b"{}").unwrap();
        fs::write(config.join("sync-asset-ledger.json.bak"),b"{}").unwrap();
        write_locator_file(temp.path(), &config,&library).unwrap();
        Self {temp,config,library,target}
    }

    /// 只根据引导文件选择打开的库。
    fn open(&self) -> AppState {
        let p = resolve_startup_data_paths(self.temp.path());
        AppState::open_library_with_bootstrap(&p.config_dir,&p.library_dir,Some(self.temp.path())).unwrap()
    }

    /// 验证新旧数据的边界。
    fn check(&self, sid: &str) {
        let next = &self.target;
        for path in ["litboard.sqlite","research.db","settings.json","sync-pins.json",
            "sync-asset-ledger.json.bak",".litboard-credentials.vault"] {
            assert!(next.join(path).is_file(), "missing {path}");
        }
        assert!(!next.join("research/research.db").exists());
        assert!(!next.join("research/vec.db").exists());
        assert!(!next.join(".ai_cache").exists());
        assert_eq!(fs::read(self.config.join(".ai_cache/research.db")).unwrap(),b"unrelated");
        assert!(self.config.join("research/research.db").is_file());
        assert!(self.library.join("litboard.sqlite").is_file());
        assert!(SessionStore::at_workspace_root(next).read(sid).is_ok());
        let app = self.open();
        assert_eq!(Path::new(&app.settings.config_dir),next);
        assert_eq!(Path::new(&app.settings.library_dir),next);
        assert_eq!(app.view.visible_papers[0].title,"Original paper");
        assert_eq!(app.research_db.as_ref().unwrap().with_db(|d| d.stats().unwrap().total),1);
        assert_eq!(app.view.agent.active_session_id.as_deref(),Some(sid));
        assert_eq!(app.credentials.get(litboard_app::cred_vault::CRED_OPENALEX).unwrap().as_deref(),Some("ab-test-key-xy"));
        assert!(!fs::read_to_string(next.join("settings.json")).unwrap().contains("ab-test-key-xy"));
    }
}

/// 选择但未确认时保存其他偏好，不改变打开位置。
#[test]
fn selection_is_only_a_draft_until_single_destination_confirmed() {
    let f = Fixture::new();
    let mut app = f.open();
    let sid = app.view.agent.active_session_id.clone().unwrap();
    app.apply_picked_settings_path("data",&f.target);
    app.view.settings.openalex_key_draft = "ab-test-key-xy".into();
    app.dispatch(UiAction::Settings(SettingsAction::SaveNow));
    assert!(!f.target.exists());
    assert_eq!(resolve_startup_data_paths(f.temp.path()).library_dir,f.library);
    assert_eq!(Path::new(&app.settings.config_dir),f.config);
    app.dispatch(UiAction::Settings(SettingsAction::ApplyDataDirs));
    assert!(app.view.settings.data_path_status.contains("完成"),"{}",app.view.settings.data_path_status);
    assert_eq!(app.view.settings.config_dir,app.view.settings.library_dir);
    assert!(app.view.settings.data_dir_draft.is_empty());
    drop(app);
    f.check(&sid);
}

/// 发布定位文件失败时撤回副本，不影响当前库和重试。
#[test]
fn invalid_locator_rolls_back_all_new_files() {
    let f = Fixture::new();
    let mut app = f.open();
    let loc = f.temp.path().join("data-paths.json");
    let bytes = fs::read(&loc).unwrap();
    fs::write(&loc,b"bad json").unwrap();
    app.apply_picked_settings_path("data",&f.target);
    app.dispatch(UiAction::Settings(SettingsAction::ApplyDataDirs));
    assert!(app.view.settings.data_path_status.contains("失败"));
    assert_eq!(fs::read(&loc).unwrap(),b"bad json");
    assert!(fs::read_dir(&f.target).unwrap().next().is_none());
    assert_eq!(app.view.visible_papers[0].title,"Original paper");
    assert!(f.config.join("sync-pins.json").is_file());
    fs::write(&loc,bytes).unwrap();
    app.dispatch(UiAction::Settings(SettingsAction::ApplyDataDirs));
    assert_eq!(resolve_startup_data_paths(f.temp.path()).config_dir,f.target);
}

/// 非空目标保持不变，不能切换至旧路径草稿。
#[test]
fn existing_folder_is_never_overwritten() {
    let f = Fixture::new();
    let mut app = f.open();
    fs::create_dir_all(&f.target).unwrap();
    fs::write(f.target.join("research.db"),b"independent").unwrap();
    app.apply_picked_settings_path("data",&f.target);
    app.dispatch(UiAction::Settings(SettingsAction::ApplyDataDirs));
    assert!(app.view.settings.data_path_status.contains("非空"));
    assert_eq!(fs::read(f.target.join("research.db")).unwrap(),b"independent");
    assert_eq!(resolve_startup_data_paths(f.temp.path()).config_dir,f.config);
    assert_eq!(resolve_startup_data_paths(f.temp.path()).library_dir,f.library);
}

/// 测试面板仅记录动作，不调用系统剪贴板。
struct Inspector {
    view: litboard_ui::UiViewState,
    actions: Vec<UiAction>,
}

impl cpui::App for Inspector {
    /// 绘制设置面板并收集真实点击动作。
    fn ui(&mut self, ui: &mut cpui::Ui<'_>) {
        self.actions.extend(litboard_ui::render_workspace(ui, &mut self.view));
    }
}

/// 验证旧分离配置出现合并入口并可派发真实动作。
#[test]
fn offscreen_legacy_merge_entry() {
    litboard_ui::install_translations();
    let f = Fixture::new();
    let mut app = f.open();
    app.apply_picked_settings_path("data",&f.target);
    let mut view = app.view;
    view.settings_open = true;
    view.settings.active_tab = litboard_ui::SettingsTab::Storage;
    let mut panel = Inspector { view, actions: Vec::new() };
    let mut theme = litboard_ui::litboard_light_theme();
    theme.motion = 0.0;
    let mut ctx = cpui::Context::new(theme);
    let mut target = cpui::Offscreen::new(1280.,820.,1.).unwrap();
    for _ in 0..4 { ctx.frame(&mut target, &mut panel); }
    save_preview(&target);
    let tree = ctx.accessibility();
    assert!(!tree.nodes.iter().any(|(_,n)| n.label() == Some("配置与缓存目录")));
    let rect = tree.nodes.iter().find(|(_,n)| n.label() == Some("合并旧目录"))
        .and_then(|(_,n)| n.bounds()).expect("merge action");
    ctx.input.pointer = Some(((rect.x0 + rect.x1) as f32/2.,(rect.y0 + rect.y1) as f32/2.));
    ctx.input.pressed = true;
    ctx.input.down = true;
    ctx.frame(&mut target, &mut panel);
    ctx.input.released = true;
    ctx.input.down = false;
    ctx.frame(&mut target, &mut panel);
    assert!(panel.actions.contains(&UiAction::Settings(SettingsAction::ApplyDataDirs)));
}

/// 按需导出单目录合并的离屏截图。
fn save_preview(target: &cpui::Offscreen) {
    let Some(file) = std::env::var_os("LITBOARD_TEST_DATA_PREVIEW") else { return };
    let snap = target.snapshot();
    let mut encoder = png::Encoder::new(std::fs::File::create(file).unwrap(), snap.width, snap.height);
    encoder.set_color(png::ColorType::Rgba);
    let pixels: Vec<u8> = snap.pixels.iter().flat_map(|p| {
        [(*p >> 16) as u8, (*p >> 8) as u8, *p as u8, (*p >> 24) as u8]
    }).collect();
    encoder.write_header().unwrap().write_image_data(&pixels).unwrap();
}

/// 启动和手动搬移都不能在 LitMCP 的缓存中建库。
#[test]
fn reject_external_cache_before_creating_files() {
    let f = Fixture::new();
    let mut app = f.open();
    for cache in [".ai_cache", ".AI-CACHE"] {
        let target = f.temp.path().join(cache).join("openalex");
        assert!(AppState::open_library(&target, &target).is_err());
        app.apply_picked_settings_path("data",&target);
        app.dispatch(UiAction::Settings(SettingsAction::ApplyDataDirs));
        assert!(app.view.settings.data_path_status.contains("LitMCP"));
        assert!(!target.exists());
    }
}
