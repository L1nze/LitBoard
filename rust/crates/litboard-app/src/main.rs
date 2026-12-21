//! LitBoard 原生桌面应用可执行入口（支持 `--smoke`、`--screenshot <dir>` 与 `--library-dir <dir>`）。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![forbid(unsafe_code)]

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
    let base_app = match parse_flag_value(args, "--library-dir") {
        Some(dir) => LitBoardApp::open_library(Path::new(&dir), Path::new(&dir))?,
        None => LitBoardApp::with_synthetic_count(36),
    };
    let mut app = base_app.with_second_instance_bridge(rx, waker_slot);
    for target in args.iter().filter_map(|a| parse_litboard_url(a)) {
        app.state.apply_deep_link(&target);
    }
    let options = LitBoardApp::window_options(&WindowConfig::default());
    cpui::run(options, app).map_err(|e| format!("{e:?}"))
}

/// 读取命令行 `--flag <value>` 对应参数值。
fn parse_flag_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    if let Some(dir) = parse_flag_value(&args, "--screenshot") {
        return match export_visual_screenshots(Path::new(&dir)) {
            Ok(paths) => {
                for p in paths {
                    println!("{}", p.display());
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("screenshot failed: {err}");
                ExitCode::FAILURE
            }
        };
    }
    if args.iter().any(|a| a == "--smoke") {
        return match run_headless_smoke() {
            Ok(report) => {
                println!("{}", serde_json::to_string_pretty(&report).unwrap_or_default());
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("smoke failed: {err}");
                ExitCode::FAILURE
            }
        };
    }
    match run_desktop(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("litboard-app error: {err}");
            ExitCode::FAILURE
        }
    }
}
