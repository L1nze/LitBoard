# AI 调研助手契约

调研库与正式文献库分开；`LitAgentUi` 是界面对外门面。计划、参考文件与续接细节见[执行与参考文件](agent-zcode-upgrade.md)，用户侧边界见[已知限制](limitations.md)。

## 模块入口

| 职责 | 模块 |
|---|---|
| 状态、工具、编排 | `js/agentcore.js / agenttools.js / agentloop.js` |
| 界面、会话、快照、富文本 | `js/agentui.js / agentsessions.js / agentsnapshot.js / agentchatrich.js` |
| 协议、服务商、向量配置 | `js/agentproto.js / agentcfg.js / embedcfg.js` |
| 出网、调研存储、向量构建 | `electron/agent-net.js / research-db.js / research-build.js` |
| 会话持久化 | `electron/sessions.js` |
| 对话 UI 构建 | `scripts/agent-ui-bundle/` |

## 数据与配置

- 调研条目使用稳定的 `workId`。DOI、OpenAlex、S2、PMID、arXiv、Europe PMC 预印本编号、落地页及国内来源原生编号均可认领已有条目。`get_research_work` 返回已存的知网 `cnkiId`、万方 `wanfangId`、维普 `cqvipId` 和 PubScholar `pubscholarId` 供核对。按标题认领时须排除标识冲突。
- 修改 title/abstract 必使旧向量失效；检索按当前 model+recipe 判断覆盖并过滤，缺索引明确降级关键词。
- 正式库收藏状态与调研库已有状态分开返回；收藏经既有去重入口。
- [论文精读提示词](../js/agentpapersummary.js)约束方法、证据和阅读路线。普通总结先展示 Markdown 并单独询问是否保存。用户要求落文件或回答同意后，指定路径优先，否则挂到对应条目，默认名为 `论文总结.md`，重名自动编号。
- 保存已输出的综合调研可用 `contentFrom=previous_answer` 直接取原文。位置未指定时先选择，默认写在当前会话根目录；选择取消不写文件。成功结果附带打开链接，Markdown 等文档用系统默认程序打开，运行型文件在文件管理器中定位。
- 多服务商以 `agentcfg` 为唯一权威；扁平字段仅为镜像，saveConfig 后用 `agentMirror()` 重算；每轮冻结服务商、模型、工具与阅读上下文。
- 向量配置独立，半填报错，不静默换账号计费；未填专用端点时保留既有 AI 端点兼容路径。失败批次持久标记，后台巡检不重复提交。
- 三种模型协议集中于 `agentproto`；OpenCode 端点带 `x-opencode-session`，推理参数与回放按协议适配。

## 执行与持久化

- 工具由 REGISTRY 统一登记 schema、when、write、parallel、stepBudget 与 run。计划完成校验只证明执行依据存在。
- 文件、正式库写入和联网工具遵循全局审批档位。执行前、确认后及提交前复核取消状态。
- `search_files` 递归匹配文件名或相对路径（`glob`），也可查 1 MiB 以内的 UTF-8 正文（`pattern`），返回行号、片段和续读偏移。遵循忽略规则，默认跳过隐藏项和 `node_modules`。敏感位置可单独指定并按档位审批。结果截断时缩小目录或模式。
- 流式增量留内存；轮开始、执行工具前、每条工具结果、轮收尾均等待 checkpoint 提交。保存失败停轮；退出等待 flush。
- 会话附件由主进程登记，渲染层旧快照不能覆盖；`session.json` 是事实源，Markdown 是导出物。
- 真人提问、摘要与合成图片使用独立消息身份；编辑、重试与分支按真实轮次定位，保留可恢复历史。
- 停止阻断后续调度；已提交或状态未知的操作如实保留，不自动重放写操作。

## 阅读与网络

- 输入栏和「设置 → AI 助手」共用一个持久化权限选项。请求批准会询问写入、联网及敏感读取。自动批准为默认，普通检索和新建普通文档直接执行，覆盖、敏感位置及正式库变更需批准。完全访问直接执行已启用的工具。
- `read_file` / `edit_file` 接受本机路径，或通过 `paperId` 定位条目附件。相对路径以系统文档目录为基准。修改已有文件须先读取其版本；各档位均复核文件内容、目标身份与停止状态。单文件限 1 MiB UTF-8。

- 阅读对象按可见阅读器冻结 paperId、attachmentId 与位置；显式附件查询不得回退成另一附件。
- 文本返回结构完整、带覆盖范围与续读位置；批注保留身份和分页。截图为 1 基物理页。
- 网页抓取受开关、告知和学术域限制；解析 HTTP 200 中的 errors，落点越域丢弃正文。
- OA 下载走 safe-fetch；外部检索按主机节流。已收到文本、推理或工具片段的模型请求不自动重发。
- 网络重试限明确的 HTTP 429/502/503/504、DNS/连接拒绝，最多退避两次；Retry-After 超过 10 秒交由用户稍后续接。输出上限被明确拒绝时另有一次按报错上限降额重试。
- `search_papers` 默认查 OpenAlex、Crossref、arXiv、PubMed、Europe PMC 预印本。检索词含汉字时加查知网（`cnki`）和万方（`wanfang`）。维普（`cqvip`）和 PubScholar 公益学术平台（`pubscholar`）可显式选择。传 `sources` 时只查询所选渠道，补全也遵守该范围。例如 `sources=["cnki","wanfang"]` 配合 `documentType=master` 检索硕士论文，`journal` 和 `doctoral` 分别表示期刊论文和博士论文。
- 国内渠道在 `routes[].coverage` 给出已扫页数 `pagesScanned`、记录数 `recordsScanned`、上游总量 `upstreamTotal` 和结果页是否扫尽 `exhausted`。`null` 表示未知。`status=scan_limit` 表示已扫范围内无合格记录，`empty` 且 `exhausted=true` 表示该查询扫尽仍无合格记录。默认检索遇到 `verification_required` 时，可指定该来源重试，由用户在弹出的来源窗口完成验证。`closed`、`timeout`、`upstream_error` 分别表示窗口关闭、超时和上游错误。`busy` 表示该站已有检索窗口，`unavailable` 表示未收到报告。可把非空 `retrySources` 传回 `sources`，只重试失败或中断的来源。
- `foundIn` 为本次命中渠道。列表中的 `snippet.text` 取自来源片段，`get_research_work.abstract` 读取已存摘要，已知来源时返回 `abstractProvider`。跨站合并按实际保留的原文分别追踪摘要和片段。详情有片段时单列 `snippet`，`snippet.source` 为 `snippet`。`snippet.provider` 读取 `field_provenance` 中与保留原文对应的渠道。旧片段缺少这条来源记录时返回 `null`。工具按完整 JSON 的 11500 字符预算展示，并报告省略量。
- `find_literature` 在同一远端论点预算内为含汉字的论点加查知网和万方。`claims[].coverage` 只列出该论点实际查询的国内渠道，逐源保留状态与扫描范围。引用前核对证据原文，`evidence.source` 区分摘要、片段和标题，`evidence.provider` 标明提供该句的渠道。
- 后续翻页失败时保留已核实的题录，`search_papers` 返回 `partial=true`，对应渠道的 `status` 标明中断原因。关闭检索窗会终止该来源，停止本轮会取消全部来源。

## 回归入口

重点覆盖 `test/agent-session-checkpoint.test.js`、`test/agent-tool-cancel.test.js`、`test/agent-reference.test.js`、`test/agent-context-ui.test.js`、`test/research-semantic-search.test.js`。真实服务商、复杂文档与长任务质量另做任务级验收。
