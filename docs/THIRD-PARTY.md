# 第三方组件与致谢（THIRD-PARTY）

根目录 [MIT LICENSE](../LICENSE) 仅适用于 LitBoard 自有源码；随包或按需下载的第三方组件分别遵循各自许可条款（完整 Rust 依赖锁定见 `rust/Cargo.lock`）。

## 核心随包 / 运行时组件

| 组件 | 用途 | 上游来源 | 许可证 |
|---|---|---|---|
| CPUI | 原生界面框架与渲染 | `cpui` crate | Apache-2.0 |
| PDFium / `pdfium-render` | PDF 渲染、文本层与原生批注（Release 内嵌压缩 `pdfium.dll`） | Chromium PDFium / `pdfium-render` | Apache-2.0 |
| SQLite / `rusqlite` | 主库、全文 FTS5 与调研库存储 | SQLite / `rusqlite` | Public Domain / MIT |
| Windows DPAPI | 以当前用户身份读写本地凭据 | `windows-dpapi` crate | MIT 或 Apache-2.0 |
| ONNX Runtime（按需下载） | 本地 OCR 推理运行时（`ort` 动态加载，不随主程序静链） | https://github.com/microsoft/onnxruntime | MIT |
| PP-OCRv5 mobile 模型（按需下载） | 中英文 OCR 检测与识别模型（运行时下载至用户配置目录） | https://github.com/PaddlePaddle/PaddleOCR | Apache-2.0 |
| CSL 样式与语言环境 | 引文格式化样式快照（`rust/crates/litboard-citation`） | https://github.com/citation-style-language/styles | CC BY-SA 3.0 |
| NSIS（仅构建期） | Windows 安装与升级程序打包 | https://nsis.sourceforge.io/ | zlib/libpng |

## 设计来源与致谢（不随应用分发）

- **PAPER-SQL**（https://github.com/galois-yan/PAPER-SQL ，MIT，© 2026 严寅中）：LitBoard 文献调研模块（调研库、摘要回填、语义检索与引文网络分析）的核心工作流以该项目为设计基础。感谢导师严寅中老师（Yinzhong Yan，西北工业大学）。
- **litMCP**（`literature-mcp`，MIT，© 2026 L1nze，部分来源适配器 © 2025 OPENAGS）：arXiv、PubMed 与 Europe PMC 预印本的检索流程参考该项目设计并在 Rust 中重写实现。
