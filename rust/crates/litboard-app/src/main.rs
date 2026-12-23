//! LitBoard 原生桌面入口（支持 `--mcp`、`--demo`、`--smoke`、`--screenshot`、`--config-dir`、`--library-dir`）。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

mod startup;

use litboard_app::data_bootstrap::{default_user_data_dir, resolve_startup_data_paths};
use litboard_app::{LitBoardApp, export_visual_screenshots, run_headless_smoke};
use litboard_platform::{AcquireOutcome, WindowConfig, acquire_or_forward, parse_litboard_url};
use litboard_ui::install_translations;
use std::env;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, mpsc};

/// 计算单实例锁文件所在的隔离运行目录。
fn runtime_lock_dir() -> PathBuf {
    env::var_os("LOCALAPPDATA")
        .or_else(|| env::var_os("XDG_RUNTIME_DIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir)
        .join("LitBoardRust")
}

/// 运行桌面主窗口并接入单实例锁、唤醒器与深链参数。
fn run_desktop(args: &[String]) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    let waker_slot: litboard_app::runner::SharedWaker = Arc::new(Mutex::new(None));
    let wake_ref = Arc::clone(&waker_slot);
    let outcome = acquire_or_forward(&runtime_lock_dir(), args, move |msg| {
        let _ = tx.send(msg);
        if let Ok(guard) = wake_ref.lock() && let Some(waker) = guard.as_ref() {
            waker.wake();
        }
    })
    .map_err(|e| e.to_string())?;
    let _guard = match outcome {
        AcquireOutcome::Primary(guard) => guard,
        AcquireOutcome::ForwardedToPrimary => return Ok(()),
    };
    install_translations();
    let args = args.to_owned();
    let app = startup::Startup::start(move || {
        let mut app = open_desktop_app(&args)?.with_second_instance_bridge(rx, waker_slot);
        if !args.iter().any(|a| a == "--demo") { app.state.schedule_startup_update_check(3); }
        for target in args.iter().filter_map(|a| parse_litboard_url(a)) {
            app.state.apply_deep_link(&target);
        }
        Ok(app)
    })?;
    let options = LitBoardApp::window_options(&WindowConfig::default());
    cpui::run(options, app).map_err(|e| format!("{e:?}"))
}

/// 按命令行参数打开演示工作区、指定目录或默认 Electron 数据目录。
fn open_desktop_app(args: &[String]) -> Result<LitBoardApp, String> {
    if args.iter().any(|a| a == "--demo") {
        return Ok(LitBoardApp::with_synthetic_count(36));
    }
    let cfg_arg = parse_flag_value(args, "--config-dir");
    let lib_arg = parse_flag_value(args, "--library-dir");
    match (cfg_arg, lib_arg) {
        (Some(cfg), Some(lib)) => LitBoardApp::open_library(Path::new(&cfg), Path::new(&lib)),
        (None, Some(lib)) => LitBoardApp::open_library(Path::new(&lib), Path::new(&lib)),
        (Some(cfg), None) => LitBoardApp::open_library(Path::new(&cfg), Path::new(&cfg)),
        (None, None) => {
            let default_dir = default_user_data_dir();
            let paths = resolve_startup_data_paths(&default_dir);
            let _ = std::fs::create_dir_all(&paths.config_dir);
            let _ = std::fs::create_dir_all(&paths.library_dir);
            LitBoardApp::open_library_with_bootstrap(
                &paths.config_dir,
                &paths.library_dir,
                Some(&paths.bootstrap_dir),
            )
        }
    }
}

/// 读取命令行 `--flag <value>` 对应参数值。
fn parse_flag_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

/// 判断命令行是否请求运行内置只读 MCP stdio 服务。
fn is_mcp_mode(args: &[String]) -> bool {
    args.get(1).is_some_and(|a| a == "mcp" || a == "--mcp")
        || args.iter().skip(1).any(|a| a == "--mcp")
}

/// 运行内置只读 MCP stdio 服务（不锁桌面单实例、不初始化 GUI 或 PDFium）。
fn run_mcp_server(args: &[String]) -> Result<(), String> {
    let db_path = parse_flag_value(args, "--db")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            resolve_startup_data_paths(&default_user_data_dir())
                .library_dir
                .join("litboard.sqlite")
        });
    let store = litboard_mcp::SqliteLibraryStore::open(&db_path)
        .map_err(|e| format!("无法打开文献库（{}）：{e}", db_path.display()))?;
    let server = litboard_mcp::McpServer::new(store);
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    litboard_mcp::serve_stdio(&server, stdin.lock(), stdout.lock())
        .map_err(|e| format!("MCP stdio 循环异常：{e}"))
}

/// 程序主入口：优先分发 `--mcp`、`--screenshot`、`--smoke`，否则启动桌面 GUI。
fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    if is_mcp_mode(&args) {
        return match run_mcp_server(&args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => { eprintln!("litboard-app --mcp error: {err}"); ExitCode::FAILURE }
        };
    }
    if let Some(dir) = parse_flag_value(&args, "--screenshot") {
        return match export_visual_screenshots(Path::new(&dir)) {
            Ok(paths) => { paths.iter().for_each(|p| println!("{}", p.display())); ExitCode::SUCCESS }
            Err(err) => { eprintln!("screenshot failed: {err}"); ExitCode::FAILURE }
        };
    }
    if args.iter().any(|a| a == "--smoke") {
        return match run_headless_smoke() {
            Ok(rep) => { println!("{}", serde_json::to_string_pretty(&rep).unwrap_or_default()); ExitCode::SUCCESS }
            Err(err) => { eprintln!("smoke failed: {err}"); ExitCode::FAILURE }
        };
    }
    match run_desktop(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => { eprintln!("litboard-app error: {err}"); ExitCode::FAILURE }
    }
}
