# 开发约定

LitBoard 是 Windows 优先、本地优先的 Electron 文献管理应用。主界面采用原生 JavaScript；AI 对话组件独立构建为 vendor bundle。

## 环境与命令

Node 下限、应用与工具版本以 [package.json](../package.json) 为准。仓库保持零 `node_modules`；构建工具由 `scripts/ensure-tools.ps1` 安装到 `%LOCALAPPDATA%\LitBoardBuildTools`。

| 命令 | 用途 |
|---|---|
| `npm start` | 开发启动 |
| `npm test` / `npm run lint` | Node 测试 / 静态检查 |
| `npm run smoke` | 自动创建隔离目录的功能冒烟 |
| `npm run smoke:lifecycle` | 写入、真实关闭、重启校验 |
| `npm run perf -- --rounds 5 --size 10000` | 每轮在新建隔离库测启动、读取和保存 |
| `npm run diag:word` | Word 桥诊断 |
| `npm run dist:nobump` | 按当前版本打包，安装与升级验收见[发布工作流](../.github/workflows/ci.yml) |
| `npm run pack-extension` | 打包浏览器扩展 |
| `npm run check-translators` | 手动检查 translator 漂移 |

## 本地只读 MCP

ZCode 等客户端通过 `node scripts/mcp-server.js` 连接 stdio，CLI 示例为 `node scripts/mcp-server.js --cli search_papers`。开发验证用 `--data-dir` 指向已建好的隔离库。SQLite 在 WAL 模式下可能产生 `-wal`、`-shm` 协调文件。

| 工具 | 使用约定 |
|---|---|
| `search_papers` | 保留筛选条件，按 `nextOffset` 翻至 `null`。`summaryTruncated` 表示可按 ID 取完整详情。 |
| `get_paper` | 支持 ID 和 citekey。`metadataIssues` 标明缺作者、缺摘要或预览。超长字段列在 `deferredFields` 中，传 `field` 并按 `nextFromChar` 续读。`encoding=json` 的字段须拼完再解析。 |
| `search_fulltext` | `AI` 等一至两个英文字母默认按整词查，可选 `matchMode=word` 或 `substring`。`total` 按附件自身的 SHA-256 合并计数，缺哈希的挂载分别计数。`matchedAttachments` 统计全部命中挂载。按 `nextOffset` 翻页，有 `nextPositionOffset` 时同时传入 `positionOffset`。`locations` 给出各挂载可回读的页码。 |
| `read_paper_pages` | PDF 页和 EPUB spine 章节均从 1 起。传回 `next` 可连续阅读。`nextFromChar` 非空时，拼接原文须去掉该段末尾的 `…[截断]`。正数 `fromChar` 默认仅读当前页，显式 `toPage` 可接读后页。 |
| `export_bibtex` | `ids` 可混用 ID 与 citekey，省略时遍历可见文献，空数组导出零条。保持原选择，回传 `nextOffset` 与 `nextFromChar` 至 `complete=true`，顺序拼接 `bibtex`。未找到的标识见 `missing`，超长标识按原输入下标列入 `missingIndices`。 |

全文结果中的 `coverage` 给出索引行数和可索引附件数。顶层 `truncated=true` 表示仍有候选页未经核验，此时 `totalIsExact=false`，零命中也可能漏检。每次对前 24 个命中各取最多 3 个片段，`snippetStatus` 说明片段是否完整。遇到 `group_limit` 可传该命中的 `offset` 重查，其余命中页可按 `locations` 回读。

单篇详情按 ID 或引文键读取关联笔记，旧数据缺键时回退到完整目录。列表和导出按 SQLite `data_version` 更新只读缓存。响应按序列化后的 UTF-8 字节数分段。按同一库状态续取，字符游标使用服务端返回的 UTF-16 偏移。

## 实现边界

- 共享可测逻辑采用 UMD 双出口，放 `js/`，配 `test/*.test.js`；前端域模块放 `js/app/`，依赖通过 `create(options)` 注入。
- 第三方库放 `vendor/`；需要打包时依赖装到仓库外，产物回存 vendor。更新[第三方清单](THIRD-PARTY.md)与 `vendor/SHA256SUMS`。
- 固定网络服务走 `electron/ipc/api.js` 主机白名单或 integrations 固定 URL；新增主机同步核对 CSP `connect-src`。不可信 OA 直链走 `electron/safe-fetch.js`。
- 主进程长任务分批让出或交给 Worker，避免阻塞窗口消息泵；性能契约见[架构](architecture.md)。
- 新界面文案用中文键经 `T()` 包裹并补词典；存库与导出数据不翻译。新增前端模块登记 i18n 扫描清单。
- 文件使用 LF；PowerShell 脚本使用 UTF-8 BOM。代码规模、命名和说明遵循全局约束。

## 验证

- 开发和测试使用隔离目录，真实数据目录 `%APPDATA%\LitBoard` 不用于验证。
- UI 结构改动同步更新 `electron/smoke/` 中的冒烟断言；生命周期改动运行关闭、重启冒烟。
- 标准冒烟可用 `LITBOARD_SMOKE_PDF` / `LITBOARD_SMOKE_EPUB` 指定样本，`LITBOARD_SMOKE_SHOT` 指定截图，`LITBOARD_SMOKE_SCALE` 指定缩放。
- 手动启动冒烟时同时设置 `LITBOARD_SMOKE_TEST=1`、`LITBOARD_SMOKE_RESULT`，并传 `--user-data-dir=<隔离目录>`。
- 文档修改检查链接、路径、命令与事实来源；产品代码提交前运行全量测试和 lint。
