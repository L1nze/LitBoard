# 架构与模块契约

LitBoard `v2.0.0` 为纯 Rust 单文件原生应用（`rust/Cargo.toml`），全工作区默认 `#![forbid(unsafe_code)]`（FFI 严格隔离在第三方 crate 内）。同步与 AI 契约见[同步](sync.md)和[AI 调研助手](agent.md)。

## Workspace 分层

| 层级 | 核心 Crates | 职责 |
|---|---|---|
| 领域与查询 | `litboard-types`、`litboard-model`、`litboard-core`、`litboard-query`、`litboard-citation` | 强类型 ID、归一化模型、查询 AST、CSL/BibTeX/RIS 格式化 |
| 存储与检索 | `litboard-db`、`litboard-assets`、`litboard-library`、`litboard-import`、`litboard-search` | SQLite WAL 增量落盘、受管附件去重、导入合并、FTS5 trigram + CJK 全文检索 |
| 阅读与 OCR | `litboard-reader-core`、`litboard-pdf-sys`、`litboard-reader-pdf`、`litboard-reader-epub`、`litboard-ocr` | 内嵌压缩 `pdfium.dll` 渲染与双栏选区、富文本插图 EPUB、按需动态加载 ONNX Runtime + PP-OCRv5 |
| 网络与外联 | `litboard-net`、`litboard-sync`、`litboard-integrations`、`litboard-bridge`、`litboard-mcp` | SSRF/代理安全网络、WebDAV 同步、翻译/分区/Zotero/Word COM、浏览器扩展桥接、只读 stdio MCP |
| AI 与调研 | `litboard-research`、`litboard-agent` | 独立调研 SQLite、多源学术检索与引文图、三协议流式 Agent 与会话持久化 |
| 应用与界面 | `litboard-platform`、`litboard-ui`、`litboard-app` | 窗口/文件框抽象、CPUI 原生双语界面（默认 1600×900，100%=1.2× 基线）、状态机与后台调度器 |

## 核心数据与运行契约

- **主库兼容**：沿用 `litboard.sqlite`（WAL 模式、兼容 1.x 数据与旧配置迁移），按内容签名增量提交；关闭前校验未落盘变更，避免静默丢数据。
- **全文索引**：`pdf_text`（gzip 页数组）+ `pdf_fts`（FTS5 trigram）；后台线程单次抽字构建、按指纹增量跳过未变更文件及已有 OCR，单条短锁写入，支持实时进度与独立取消。
- **阅读器**：PDFium 动态库在 Release 中经 `flate2` 压缩内嵌，首次运行按完整摘要校验释放；文本选区按水平栏间距切分，避免双栏跨栏误选；EPUB 资源解压与位图解码均设严格内存上限。
- **网络边界**：`litboard-net` 统一校验 URL、连接期复核 DNS 阻断内网/回环 SSRF，仅对内置受信任域名放行系统代理与限定 Fake-IP 隧道。
- **长任务调度**：云同步、全文建库、学术检索、翻译、更新下载与复核均运行在 `BgRuntime` 后台线程，通过 `SharedWaker` 唤醒 UI 刷新，主线程零阻塞。
- 桌面启动时，主线程先显示窗口，后台读取文献库与当前用户的凭据。初始化完成后，同一窗口接管工作台和排队的深链。
- **凭据安全**：API Key、WebDAV 密码等保存在 Windows DPAPI 加密本机凭据库，并兼容读取旧 Electron 加密配置。
