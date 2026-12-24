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

- **主库兼容** 沿用 `litboard.sqlite`（WAL 模式），兼容 1.x 数据与旧配置迁移。按内容签名增量提交，关闭前检查未保存的变更。
- **Zotero 导入** 个人库用来源库和条目键确认身份，保留源字段、原笔记 HTML 和批注位置。附件按来源键和指纹核对。主库提交失败时，只回滚该次独占创建的受管副本。
- **富文本笔记** 首次编辑正文时，原 HTML 存入 `sourceHtml`。若此字段已有不同来源，另存至 `sourceMeta.litboardOriginalHtml`，重名时追加下划线。后续 Markdown 编辑保留这些字段。
- **归类与改名** 新建目录并归入文献使用同一个增量事务，冲突时两者一起回滚。PDF 改名先核实身份和引用，保存新路径后才清理旧文件。撤销或重做时同时核对文件和主库路径。
- **旧版回收站** Windows 在内存副本中读取旧版的当前记录，按文献 ID、添加时间和删除时间核对首次升级备份与现库。每个库只迁移一次。恢复文献后，旧标记不会影响下次删除。
- **PDF 阅读状态** 按文献和附件累计前台时间，手动修改优先。自动标为在读前，先确认没有本篇草稿，再在写事务中复核文献版本、未读状态和附件。提交后更新内存和同步记录，保留阅读时间与无关编辑。
- **引文排版** `litboard-citation` 使用 Hayagriva，在同一文档内按出现顺序处理全部引文。重复引用按文献 ID 识别。APA 和芝加哥著者出版年样式按书目顺序为同一作者同年的著作区分字母后缀。内置样式和中英文语言资源在首次使用时解析并缓存。
- **数据位置** 文献库和调研库使用同一数据目录下的 `litboard.sqlite` 和 `research.db`。旧版调研库从配置目录或文献库内的 research 子目录校验后复制，保留原件。双方数据不同则停止合并。LitMCP 的 .ai_cache 和 .AI-CACHE 独立保留，旧向量文件、密钥和模型设置不再使用。
- **全文索引** 主库用 pdf_text 保存压缩页数组，pdf_fts 维护 FTS5 检索。窗口出现后分批检查受管 PDF 和 EPUB。增量处理读取成功提交的主键，复核附件身份、取消状态和数据库版本，保留已有 OCR。
- **阅读器** 发布版用 `flate2` 压缩内嵌 PDFium，首次运行校验完整摘要后释放。文本选区按栏间距切分，避免跨栏误选。EPUB 资源解压与位图解码均设内存上限。
- **标签与窗口** 同一文献库的窗口共用应用状态、数据库连接与后台任务。每个窗口独立记录分栏和焦点，库标签分别保存检索和选区。移动阅读标签时会移交窗口归属，沿用已经打开的阅读资源。
- **重启恢复** 正常退出将各窗口的标签顺序、分栏、焦点和固定状态写入当前库的 `workspace-session.json`，没有标签的窗口恢复为欢迎页。按实际库目录核对会话，按附件身份与内容验证受管阅读项，按稳定笔记 ID 和归属读取笔记。旧记录中可识别的主窗默认固定在升级时取消。
- **独立笔记** 草稿与已保存版本按笔记 ID 和文献归属核对。提交仍走现有笔记保存和富文本迁移流程。拖入文献生成现有 Markdown 预览和 Word 导出均可识别的内部链接。
- **网络边界** `litboard-net` 统一校验 URL，在连接时复核 DNS。公网请求阻止访问内网和回环地址，仅对内置受信任域名放行系统代理与限定 Fake-IP 隧道。
- **后台任务** 云同步、全文补建、调研登记、学术检索、翻译和更新均可独立处理。自动登记只追加缺失题录，重查按主键和外部标识走索引。数据目录切换和 JSON 恢复使旧任务失效。
- 桌面启动时，主线程先显示窗口，后台读取文献库与当前用户的凭据。初始化完成后，同一窗口接管工作台和排队的深链。
- **凭据与配置**使用 Windows DPAPI 加密的本机凭据库保存 API Key、WebDAV 密码和旧版兼容扩展字段。同步配置有独立修改版本。处理旧 Electron 配置时保留模型选择和同源凭据，设置保存失败会尝试回滚已写的凭据。跨设备合并规则见[同步](sync.md)。
