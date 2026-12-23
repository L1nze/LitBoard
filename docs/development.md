# 开发约定

桌面端为纯 Rust + CPUI（Windows x64），需 Rust stable MSVC、Visual Studio C++ 构建工具与 Windows SDK；打安装包另需 NSIS。

## 常用命令（仓库根目录执行）

| 命令 | 用途 |
|---|---|
| `cargo run --manifest-path rust/Cargo.toml -p litboard-app -- --demo` | 启动合成示例库 |
| `cargo clippy --manifest-path rust/Cargo.toml --workspace --all-targets -- -D warnings` | 全目标静态检查 |
| `cargo test --manifest-path rust/Cargo.toml --workspace` | 全工作区测试 |
| `cargo build --release --manifest-path rust/Cargo.toml -p litboard-app` | 构建内嵌 PDFium 与 MCP 的 Release 主程序 |
| `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\test-nsis-upgrade.ps1` | 隔离验证 NSIS 升级、残留清理与数据保护 |
| `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\rust-build-release.ps1` | 生成安装包与 `SHA256SUMS.txt`，自动执行 `--smoke` 与 target 清理 |
| `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\pack-extension.ps1` | 按当前版本号打包 `extension/` |

## 扩展桥接协议

- `POST /save` 仅监听本机回环并校验令牌；`year` 兼容 `1000..=2999` 整数、四位年份字符串与含四位年份的日期（缺省/无效视为未知）。
- 重复收藏仅追加未归属的目标文件夹，保留已有年份和其他归类；回归见 [extension_save.rs](../rust/crates/litboard-app/tests/extension_save.rs)。

## 本地只读 MCP

通过 `LitBoard.exe --mcp --db <litboard.sqlite 完整路径>` 以 stdio 模式运行（独立进程，无需启动桌面窗口；WAL 模式可能产生 `-wal`/`-shm` 协调文件）。

| 工具 | 关键约定 |
|---|---|
| `search_papers` | 按 `nextOffset` 翻至 `null`；`summaryTruncated` 表示需按 ID 读完整详情 |
| `get_paper` | 支持 ID 与 citekey；超长字段列于 `deferredFields`，传 `field` 与 `nextFromChar` 续读 |
| `search_fulltext` | 1–2 字母英文默认整词查；`total` 按附件 SHA-256 合并计数；`truncated=true` 时表示候选页超限 |
| `read_paper_pages` | PDF 页与 EPUB 章节均为 1 基；`nextFromChar` 非空续拼时去掉段尾 `…[截断]` |
| `export_bibtex` | `ids` 可混用 ID/citekey；按 `nextOffset` 与 `nextFromChar` 续读至 `complete=true` |

## 开发与验证规则

- 业务实现与单测放对应 `rust/crates/*`，跨模块回归放 `litboard-app/tests/`；严禁读写真实用户库。
- 界面改动须补充隔离 `--smoke`；长任务放后台线程，出网统一经 `litboard-net` 安全校验。
- 源码用 LF，含中文的 PowerShell 5.1 脚本用 UTF-8 BOM；`rust/target` 通过 `scripts/rust-prune-target.ps1` 控制在 8 GB 内。
