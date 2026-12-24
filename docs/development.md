# 开发约定

桌面端为纯 Rust + CPUI（Windows x64），需 Rust stable MSVC、Visual Studio C++ 构建工具与 Windows SDK；打安装包另需 NSIS。

## 常用命令（仓库根目录执行）

| 命令 | 用途 |
|---|---|
| `cargo run --manifest-path rust/Cargo.toml -p litboard-app -- --demo` | 启动可试用文件夹导入的临时示例库 |
| `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\lint-rust-changes.ps1` | 检查相对 HEAD 变更的 Rust 文件长度、函数长度与说明、回收站恢复样例的删除时间，以及 Word 和 EPUB 解析代码中的 quick-xml 字符串接口 |
| `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\test-lint-rust-quick-xml.ps1` | 对照 quick-xml 的历史错误写法与当前有效写法，检查误报和漏报 |
| `cargo clippy --manifest-path rust/Cargo.toml --workspace --all-targets -- -D warnings` | 全目标静态检查 |
| `cargo test --manifest-path rust/Cargo.toml --workspace` | 全工作区测试 |
| `cargo build --release --manifest-path rust/Cargo.toml -p litboard-app` | 构建内嵌 PDFium 与 MCP 的 Release 主程序 |
| `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\test-nsis-upgrade.ps1` | 隔离验证 NSIS 升级、残留清理与数据保护 |
| `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\rust-build-release.ps1` | 生成安装包与 `SHA256SUMS.txt`，自动执行 `--smoke` 与 target 清理 |
| `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\pack-extension.ps1` | 按当前版本号打包 `extension/` |

## 启动目录

桌面与内置 MCP 的路径参数都接受空格或等号。用 `--data-dir <目录>` 直接指定库和配置目录，适合在独立目录中保留测试结果。旧版 `--user-data-dir` 会读取该目录下的 `data-paths.json`。

桌面 `--demo` 从 36 条内置示例启动。演示库优先于目录参数，文件夹导入只使用内存与本次运行独占的临时目录。

桌面按文献库的规范路径区分实例。运行中搬库时，程序保留原锁并预占目标锁。提交定位文件并切换实际库后，新库接管转发，原锁和原消息队列一同释放。搬移失败时继续使用原库。只读 MCP 独立运行。

## 旧版回收站迁移

若已有可靠的旧版隐藏标记导出，可在 LitBoard 完全退出后使用 `LitBoard.exe --import-legacy-trash "导出文件.json"`。文件需包含 `version`（整数 1）、`source`（`litboard/electron-v1.1.0/file://`）、`library_dir`（当前库绝对路径）和 `hidden_purged`（ID 对象或字符串 ID 数组）。该入口仍校验首次升级备份和原删除事件，已迁移的库不会重复导入。

## 扩展桥接协议

- 扩展服务只监听本机回环并校验令牌。首次启动会读取旧版配对状态，优先保留当前设置。配对令牌进入本机凭据存储，`bridge_config.json` 只记录开关与端口。端口占用时向后尝试，最多检查 8 个端口。
- `/check` 和 `/save` 优先按活跃文献的规范 DOI 匹配。双方都无 DOI 时只接受唯一的规范题名匹配。`year` 支持 `1000..=2999` 整数、四位年份字符串和含独立年份的日期，其他情况视为未知。
- 相同 DOI 可补齐缺失题录并追加有效目录归属。异步补全会逐字段核对请求期间的手工编辑和清空。`sourceMeta.abstractPreview` 记录与当前摘要一致的预览，取得正式摘要后移除。回归见 [extension_save.rs](../rust/crates/litboard-app/tests/extension_save.rs)。

## 本地只读 MCP

运行 `LitBoard.exe --mcp` 时，依次使用 `--db <litboard.sqlite 完整路径>`、显式目录参数、旧版环境变量 `LITBOARD_DATA_DIR`、默认库定位。桌面窗口忽略这个环境变量。独立程序 `litboard-mcp.exe` 也接受 `--db`。两者均通过 stdio 访问只读文献库，WAL 模式可能产生 `-wal` 和 `-shm` 协调文件。

设置页生成的模板只在确认当前库是默认定位库时使用 `--mcp`，搬移后重启 MCP 即可跟随新位置。其他库使用绝对路径。外部客户端已有的 `--db` 配置不会自动修改。

工具结果体含 JSON 字符串转义及内容包装，上限为 40,000 个 UTF-8 字节。字符续读使用 UTF-16 偏移量。

| 工具 | 关键约定 |
|---|---|
| `search_papers` | 按 `nextOffset` 翻至 `null`；`summaryTruncated` 表示需按 ID 读完整详情 |
| `get_paper` | 支持 ID 与 citekey。超长字段列于 `deferredFields`，传 `field` 与 `nextFromChar` 续读。`abstract_preview` 表示与来源预览一致，`possible_abstract_preview` 表示疑似截断 |
| `search_fulltext` | `matchMode` 接受 `auto`、`word`、`substring`。默认对 1–2 个英文字母按整词查找。`total` 按附件 SHA-256 合并计数。核对 `coverage`、`truncated` 和 `totalIsExact` 后再引用总量。用 `nextOffset`、`nextPositionOffset` 续读位置，`locations` 可定位原文 |
| `read_paper_pages` | PDF 页与 EPUB 章节均为 1 基；`nextFromChar` 非空续拼时去掉段尾 `…[截断]` |
| `export_bibtex` | `ids` 可混用 ID 和 citekey。按 `nextOffset` 与 `nextFromChar` 续读至 `complete=true`。无法完整回显的未命中标识以 `missingIndices` 指向输入数组，下标从 0 开始 |

## 开发与验证规则

- 业务实现与单测放对应 `rust/crates/*`，跨模块回归放 `litboard-app/tests/`；严禁读写真实用户库。
- 界面改动须补充隔离 `--smoke`；长任务放后台线程，出网统一经 `litboard-net` 安全校验。
- 源码用 LF，含中文的 PowerShell 5.1 脚本用 UTF-8 BOM；`rust/target` 通过 `scripts/rust-prune-target.ps1` 控制在 8 GB 内。
