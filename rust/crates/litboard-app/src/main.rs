//! LitBoard 原生桌面、内置 MCP 与隔离启动入口。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod startup;
mod startup_paths;
use litboard_app::{LitBoardApp, export_visual_screenshots, run_headless_smoke};
use litboard_app::runner::DesktopInstance;
use litboard_platform::WindowConfig;
use litboard_ui::install_translations;
use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// 计算单实例锁文件所在的隔离运行目录。
fn runtime_lock_dir() -> PathBuf {
    env::var_os("LOCALAPPDATA")
        .or_else(|| env::var_os("XDG_RUNTIME_DIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir)
        .join("LitBoardRust")
}

/// 启动主窗口并接收次实例参数。
fn run_desktop(args: &[String]) -> Result<(), String> {
    let paths = startup_paths::desktop(args)?;
    let trash = startup_paths::value(args, "--import-legacy-trash")?;
    let lock_dir = runtime_lock_dir().join(startup_paths::domain(paths.as_ref())?);
    let Some(instance) = DesktopInstance::start(lock_dir, args)? else { return Ok(()) };
    install_translations();
    let options = startup_window_options(paths.as_ref());
    let args = args.to_owned();
    let app = startup::Startup::start_with_confirmation(move |requests| {
        let app = if let Some(paths) = paths {
            startup::Startup::confirm(&paths, requests)?;
            LitBoardApp::open_confirmed_library(&paths)?
        } else { LitBoardApp::open_demo()? };
        let mut app = app.with_desktop_instance(instance);
        initialize_desktop(&args, trash.as_deref(), &mut app);
        Ok(app)
    })?;
    cpui::run(options, app).map_err(|e| format!("{e:?}"))
}

/// 使用现有偏好绘制原生加载窗口。
fn startup_window_options(paths: Option<&litboard_app::data_bootstrap::StartupDataPaths>) -> cpui::Options {
    let config = WindowConfig::default();
    let Some(paths) = paths else { return LitBoardApp::window_options(&config) };
    let settings = litboard_app::app_settings::load_settings(&paths.config_dir, &paths.library_dir);
    LitBoardApp::window_options_for_preferences(&config, &settings.theme_preset, settings.reduce_motion)
}

/// 初始化桌面集成及用户明确选取的导入。
fn initialize_desktop(args: &[String], trash: Option<&str>, app: &mut LitBoardApp) {
    apply_selected_legacy_trash(trash, app);
    if !args.iter().any(|a| a == "--demo") {
        app.state.enable_pdf_import_enrichment();
        app.state.schedule_startup_update_check(8);
    }
    app.apply_startup_links(args);
}

/// 处理用户明确选取的旧版标记导出。
fn apply_selected_legacy_trash(path: Option<&str>, app: &mut LitBoardApp) {
    if let Some(path) = path {
        let result = app.state.import_legacy_trash_export(Path::new(path));
        let notice = match result {
            Ok(count) => format!("已导入 {count} 个旧版回收站标记"),
            Err(error) => format!("旧版回收站标记未导入。{error}"),
        };
        let previous = app.state.view.status_banner.take().unwrap_or_default();
        app.state.view.status_banner = Some(format!("{notice}\n{previous}"));
    }
}

/// 判断命令行是否请求运行内置只读 MCP stdio 服务。
fn is_mcp_mode(args: &[String]) -> bool {
    args.get(1).is_some_and(|a| a == "mcp" || a == "--mcp")
        || args.iter().skip(1).any(|a| a == "--mcp")
}

/// 运行内置只读 MCP stdio 服务（不锁桌面单实例、不初始化 GUI 或 PDFium）。
fn run_mcp_server(args: &[String]) -> Result<(), String> {
    let db_path = startup_paths::mcp(args)?;
    let store = litboard_mcp::SqliteLibraryStore::open(&db_path)
        .map_err(|e| format!("无法打开文献库（{}）：{e}", db_path.display()))?;
    let server = litboard_mcp::McpServer::new(store);
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    litboard_mcp::serve_stdio(&server, stdin.lock(), stdout.lock())
        .map_err(|e| format!("MCP stdio 循环异常：{e}"))
}

/// 注册全局 panic 钩子，将线程名与位置写入本机诊断日志便于事后排障。
fn install_panic_log_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("unnamed").to_owned();
        let loc = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_else(|| "unknown".into());
        let msg = info.payload().downcast_ref::<&str>().copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("non-string panic payload");
        litboard_pdf_sys::append_crash_log("panic", &format!("thread={thread} at={loc} msg={msg}"));
        prev(info);
    }));
}

/// 处理非桌面命令行子模式，若应启动桌面窗口则返回 `None`。
fn dispatch_cli_mode(args: &[String]) -> Option<ExitCode> {
    if args.get(1).is_some_and(|a| a == "--pdf-worker") {
        return Some(match litboard_pdf_sys::run_pdf_worker_stdio() {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => { eprintln!("litboard-app --pdf-worker error: {err}"); ExitCode::FAILURE }
        });
    }
    install_panic_log_hook();
    if is_mcp_mode(args) {
        return Some(match run_mcp_server(args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => { eprintln!("litboard-app --mcp error: {err}"); ExitCode::FAILURE }
        });
    }
    if let Some(code) = dispatch_screenshot_or_smoke(args) {
        return Some(code);
    }
    None
}

/// 分发 `--screenshot` 与 `--smoke` 离线验证子模式。
fn dispatch_screenshot_or_smoke(args: &[String]) -> Option<ExitCode> {
    match startup_paths::value(args, "--screenshot") {
        Ok(Some(dir)) => return Some(match export_visual_screenshots(Path::new(&dir)) {
            Ok(paths) => { paths.iter().for_each(|p| println!("{}", p.display())); ExitCode::SUCCESS }
            Err(err) => { eprintln!("screenshot failed: {err}"); ExitCode::FAILURE }
        }),
        Ok(None) => {}
        Err(err) => { eprintln!("{err}"); return Some(ExitCode::FAILURE); }
    }
    if args.iter().any(|a| a == "--smoke") {
        return Some(match run_headless_smoke() {
            Ok(rep) => { println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default()); ExitCode::SUCCESS }
            Err(err) => { eprintln!("smoke failed: {err}"); ExitCode::FAILURE }
        });
    }
    None
}

/// 程序主入口：优先分发命令行子模式，否则启用 PDFium 隔离并启动桌面 GUI。
fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    if let Some(code) = dispatch_cli_mode(&args) {
        return code;
    }
    litboard_pdf_sys::enable_isolated_pdfium_worker();
    match run_desktop(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            litboard_pdf_sys::append_crash_log("startup-error", &err);
            eprintln!("litboard-app error: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod theme_tests {
    use super::*;
    use litboard_app::data_bootstrap::StartupDataPaths;
    use litboard_ui::{ThemePreset, theme_for_preset};

    /// 加载窗口只读偏好并采用保存的固定主题。
    #[test]
    fn startup_window_reads_theme_without_opening_library() {
        let root = tempfile::tempdir().unwrap();
        let settings = root.path().join("settings.json");
        let bytes = br#"{"themePreset":"light-everforest","appearance":"dark"}"#;
        std::fs::write(&settings, bytes).unwrap();
        let paths = StartupDataPaths {
            bootstrap_dir: PathBuf::new(),
            config_dir: root.path().to_owned(),
            library_dir: root.path().join("unopened"),
            legacy_backup_dir: None,
        };
        let options = startup_window_options(Some(&paths));
        assert_eq!(options.appearance, cpui::Appearance::Light);
        assert_eq!(options.themes.0.background, theme_for_preset(ThemePreset::DEFAULT_LIGHT).background);
        assert!(options.themes.0.motion > 0.0 && options.themes.1.motion > 0.0);
        assert_eq!(std::fs::read(settings).unwrap(), bytes);
        assert!(!paths.library_dir.exists());
    }

    /// 原生窗口首帧即采用减少动态效果偏好。
    #[test]
    fn startup_window_reads_reduce_motion_for_both_appearances() {
        let root = tempfile::tempdir().unwrap();
        let paths = StartupDataPaths {
            bootstrap_dir: PathBuf::new(), config_dir: root.path().to_owned(),
            library_dir: root.path().join("unopened"), legacy_backup_dir: None,
        };
        std::fs::write(root.path().join("settings.json"), br#"{"themePreset":"auto","reduceMotion":true}"#).unwrap();
        let options = startup_window_options(Some(&paths));
        assert_eq!(options.appearance, cpui::Appearance::System);
        assert_eq!((options.themes.0.motion, options.themes.1.motion), (0.0, 0.0));
        assert!(!paths.library_dir.exists());
    }
}
