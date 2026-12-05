# 第三方组件（THIRD-PARTY）

记录随包组件的版本、来源、许可与声明；哈希见 `vendor/SHA256SUMS`。新增或升级组件同步更新本表与哈希。根目录 MIT 仅适用于自有代码。

## 运行时随应用分发的组件

| 组件 | 版本 | 来源 | 许可证 | 主要文件（SHA-256 前 16 位） |
|---|---|---|---|---|
| ripgrep | 16.0.0 | [官方 Windows x64 MSVC 发行包](https://github.com/BurntSushi/ripgrep/releases/tag/16.0.0) | MIT 或 Unlicense，见 `vendor/ripgrep/` | `rg.exe` a140ac0ec5346e6a |
| MuPDF.js | 1.28.1 | https://github.com/ArtifexSoftware/mupdf.js （官方 npm 产物） | AGPL-3.0-or-later | `mupdf.js` / `mupdf-wasm.js` / `mupdf-wasm.wasm`（完整值见 SHA256SUMS） |
| PaddleOCR.js SDK（@paddleocr/paddleocr-js，esbuild 0.25.12 构建；内含 OpenCV.js 4.10 与 clipper-lib / js-yaml） | 0.4.2 | 源码 scripts/ocr-bundle/（复现构建见其注释）；上游 https://github.com/PaddlePaddle/PaddleOCR（paddleocr-js） | Apache-2.0（钉版信息见 `vendor/paddleocr/package.paddleocr-js.json`） | `paddleocr.js`（主线程驱动，OpenCV 已 stub 剥离）；`worker-entry.js`（module worker，含 OpenCV；已 patch 浏览器 file: 守卫，见构建脚本） |
| onnxruntime-web（OCR 推理 wasm） | 1.24.3 | https://github.com/microsoft/onnxruntime | MIT（指津见 `vendor/paddleocr/LICENSE.onnxruntime-web.txt`） | `ort/ort-wasm-simd-threaded{,.jsep}.{mjs,wasm}`（完整值见 SHA256SUMS） |
| PP-OCRv5 mobile 模型（det/rec，运行时下载） | paddle3.0.0 官方导出 | https://paddle-model-ecology.bj.bcebos.com/paddlex/official_inference_model/paddle3.0.0/ | Apache-2.0（tar 内 README 声明） | 不随安装包分发；运行时下载到用户配置目录 `ocr/paddle/` |
| foliate-js（EPUB 内核；esbuild 0.25.12 构建，内含上游 vendor 的 zip.js 与 fflate） | 钉 commit 78914aef4466eb960965702401634c2cb348e9b1（2026-05-01） | 源码 scripts/foliate-bundle/（复现构建见其 build.js）；上游 https://github.com/johnfactotum/foliate-js | MIT（© John Factotum，完整文本见 `vendor/foliate/LICENSE.foliate-js`）；vendored deps：@zip.js/zip.js BSD-3、fflate MIT（随 bundle 内联，版本见 scripts/foliate-bundle/package.json） | `foliate.min.js`（完整值见 SHA256SUMS） |
| JSZip | 3.10.1 | https://github.com/Stuk/jszip | MIT 或 GPLv3（本项目以 MIT 使用） | `vendor/jszip/jszip.min.js` 8d2c73c115c5b5c8（docx 与网页快照 ZIP） |
| citeproc-js | 1.4.61 | https://github.com/Juris-M/citeproc-js | CPAL-1.0 / AGPL-3.0 双许可（本项目以 CPAL 使用，完整文本见 `vendor/citeproc/LICENSE.CPAL`，署名 © Frank Bennett） | `citeproc.js` 55abba1a8b8b48c1 |
| CSL 样式 / 语言环境 | 随仓库快照 | https://github.com/citation-style-language/styles 、 /locales | CC BY-SA 3.0（完整文本见 `vendor/citeproc/LICENSE.CC-BY-SA-3.0`） | `vendor/citeproc/styles/*.csl`、`locales/*.xml` |
| sax（学术检索 XML 解析） | 1.6.1 | [npm 官方发行包](https://registry.npmjs.org/sax/-/sax-1.6.1.tgz) | BlueOak-1.0.0，见 `vendor/sax/LICENSE` | `vendor/sax/sax.js` 1cdc1270d987cb0f |
| bibtex-parse | 上游版（未在文件头标注） | https://github.com/noahfalk/ （PEG.js 生成解析器，MIT） | MIT | `bibtex-parse.js` 041dc7977d34e890 |
| assistant-ui 对话层 bundle（react 18.3.1 + react-dom 18.3.1 + @assistant-ui/react 0.11.58，esbuild 0.25.12 构建） | 0.11.58 | 源码 scripts/agent-ui-bundle/（含消息分叉与运行中补充要求队列，复现构建见其 README）；上游 https://github.com/assistant-ui/assistant-ui 、 https://github.com/facebook/react | react / react-dom：MIT；@assistant-ui/react：MIT（内嵌许可声明已随 legalComments:inline 保留在产物内） | `agent-chat.js`（完整值见 SHA256SUMS） |
| vis-network | 9.1.9（standalone UMD） | https://github.com/visjs/vis-network （官方 standalone 产物） | MIT（完整文本见 `vendor/vis-network/LICENSE`；上游亦提供 Apache-2.0） | `vis-network.min.js` f53f833ddb9bf97e |
| MathJax（tex-svg 组件及 boldsymbol 扩展） | 3.2.2 | https://github.com/mathjax/MathJax （官方 es5 产物） | Apache-2.0（完整文本随 `vendor/mathjax/LICENSE`） | `tex-svg.js` d4295dc337448369；`input/tex/extensions/boldsymbol.js` d6771fee0772db26 |
| pinyin-pro（中文转拼音） | 3.29.4 | https://github.com/zh-lx/pinyin-pro （npm 官方发布产物） | MIT（完整文本随 `vendor/pinyin-pro/LICENSE`） | `pinyin-pro.js` 1f660d2a52b762a |
| markdown-it | 14.3.2 | https://github.com/markdown-it/markdown-it （官方 npm 产物 `dist/markdown-it.min.js`） | MIT（完整文本见 `vendor/markdown-it/LICENSE`） | `markdown-it.min.js` e32488403e2e565a |
| mermaid（AI 助手聊天内的 ```mermaid 图表渲染，懒加载） | 11.12.2 | https://github.com/mermaid-js/mermaid （官方 npm 产物 `dist/mermaid.min.js`，classic script 末尾挂 globalThis.mermaid；内联 dagre-d3-es、cytoscape、dompurify 等上游依赖，许可随 bundle 内声明） | MIT（完整文本见 `vendor/mermaid/LICENSE.mermaid`；内联依赖许可见 NOTICE 第 5 条） | `mermaid.min.js` d0830a6c05546e9e（完整值见 SHA256SUMS） |
| LitGraph 图谱计算内核（**自研**，非第三方：Rust/napi-rs 预编译，源码随仓库） | 0.1.0 | 源码 `scripts/litgraph-bundle/rust/`（复现构建：`node scripts/litgraph-bundle/build.js`，需 Rust stable-msvc 工具链） | 本项目许可证（同仓库 LICENSE） | `litgraph.win32-x64-msvc.node`（完整值见 SHA256SUMS；构建期引入 napi-rs（MIT/Apache-2.0），产物静态自包含） |

## 界面图标（内嵌于 index.html 的 SVG sprite）

左侧边栏等处的部分 `lb-i-*` 图标（folder / folder-new / inbox / trash / search / books / history）采用 [Tabler Icons](https://github.com/tabler/tabler-icons) 的 outline 路径（v3.35.0，MIT 许可证，© Paweł Kuna）。图标以 `<symbol>` 形式直接内嵌在 `index.html` 中，不是独立 vendor 文件，因此无 SHA-256 条目；其余 `lb-i-*` 图标为项目手绘（同风格）。

## 文献调研模块的设计来源（不随应用分发）

LitBoard 文献Agent调研模块的核心工作流以 [PAPER-SQL](https://github.com/galois-yan/PAPER-SQL) 为设计基础，包括检索结果写入本地调研库、缺失摘要回填、语义检索和引文关系分析。感谢该项目作者，我的导师严寅中老师（Yinzhong Yan，西北工业大学）。PAPER-SQL 的[许可证为 MIT](https://github.com/galois-yan/PAPER-SQL/blob/master/LICENSE)，版权声明为 © 2026 严寅中。

arXiv、PubMed 与 Europe PMC 预印本的检索流程参考 litMCP（`literature-mcp`，MIT，© 2026 L1nze，部分来源适配器 © 2025 OPENAGS）。LitBoard 在 Electron 主进程中实现这三条路线。

此处仅登记设计来源，Python 包不随应用分发；若引入源代码，保留其版权与许可并登记文件。

## 构建工具（不随应用分发，装在 %LOCALAPPDATA%\LitBoardBuildTools）

| 组件 | 版本（唯一真源：package.json devDependencies） | 来源 | 许可证 |
|---|---|---|---|
| Electron | 见 package.json | https://www.electronjs.org/ | MIT |
| electron-builder | 见 package.json | https://www.electron.build/ | MIT |
| ESLint | 见 package.json | https://eslint.org/ | MIT |

## NOTICE 汇总

当前打包配置包含根目录 `LICENSE`、`vendor/**/*` 和本清单；各组件的许可证与声明按上表和仓库实际文件分别核对：

1. **MuPDF.js**：`vendor/mupdf/LICENSE` 为 AGPL-3.0 文本；根目录的 MIT 许可证不改变 MuPDF.js 的许可条款。
2. **PaddleOCR.js SDK / PP-OCRv5 模型**：SDK 的 Apache-2.0 标识见 `vendor/paddleocr/package.paddleocr-js.json`；模型运行时下载，不在安装包中。
3. **citeproc-js**：CPAL-1.0 文本与 Frank Bennett 署名见 `vendor/citeproc/LICENSE.CPAL`。
4. **其他随包组件**：MIT、BSD-3-Clause、Apache-2.0 和 CC BY-SA 3.0 等许可分别适用；对应声明和文件位置见上表。
5. **mermaid**：`vendor/mermaid/LICENSE.mermaid` 为 MIT 文本（© Knut Sveidqvist）。`mermaid.min.js` 为官方单文件产物，内联打包了 dagre-d3-es、cytoscape、dompurify、khroma 等上游依赖，各依赖的许可声明以注释形式保留在产物内；若需逐项核对，以 bundle 内嵌声明为准。

## 版本漂移与升级流程

- 上游有安全修复时，替换对应 vendor 文件后**必须**重跑 `node scripts/vendor-hashes.js` 刷新
  `SHA256SUMS`，并更新本表版本列；CI 不自动检查上游（ vendored 策略有意的取舍）。
- 上游 translator 漂移检查：`npm run check-translators`（手动）。
