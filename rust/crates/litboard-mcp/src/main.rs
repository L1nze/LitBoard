//! `litboard-mcp` 命令行入口：以只读模式打开指定 SQLite 并运行 stdio JSON-RPC 2.0 服务。

#![forbid(unsafe_code)]

use litboard_mcp::{McpServer, SqliteLibraryStore, serve_stdio};
use std::io;
use std::path::PathBuf;

/// 解析 `--db <path>` 参数，支持直接传入 LitBoard SQLite 文件路径。
fn parse_db_path(args: &[String]) -> Option<PathBuf> {
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if arg == "--db"
            && let Some(val) = iter.next()
        {
            return Some(PathBuf::from(val));
        }
    }
    None
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(db_path) = parse_db_path(&args) else {
        eprintln!("用法：litboard-mcp --db <library.sqlite>");
        std::process::exit(2);
    };
    let store = match SqliteLibraryStore::open(&db_path) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("无法打开文献库：{err}");
            std::process::exit(1);
        }
    };
    let server = McpServer::new(store);
    let stdin = io::stdin();
    let stdout = io::stdout();
    if let Err(err) = serve_stdio(&server, stdin.lock(), stdout.lock()) {
        eprintln!("stdio 循环异常：{err}");
        std::process::exit(1);
    }
}
