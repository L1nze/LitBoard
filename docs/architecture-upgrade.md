# 架构升级计划与验收

目标：保留 Electron、SQLite 和阅读内核，分四阶段改进数据一致性、万篇库保存、模块边界和调研任务。

| 阶段 | 实现 | 本地验收 |
|---|---|---|
| 1 · 可靠性 | [保存队列](../js/app/workspace-store.js)与恢复提交顺序、CSL 导入、收藏索引失效 | [一致性测试](../test/workspace-consistency.test.js)覆盖 5 个原始缺陷、在途编辑和失败重试 |
| 2 · 增量读写 | [变更批次](../js/app/workspace-changes.js)携带必要关联实体及基线 | [万篇库基准](../scripts/qa/workspace-save.cjs)单篇编辑 20 次，P95 33 ms，目标 ≤100 ms |
| 3 · 模块拆分 | [界面](../js/app/)、[集成](../electron/integrations/)、[冒烟](../electron/smoke/)按域装配 | 主界面入口 5,993 行，Windows 打包后双 PDF、EPUB、保存与重启冒烟通过 |
| 4 · 科研任务 | [来源调度](../electron/research-tasks.js)、原文归属、[MCP 只读查询](../electron/mcp-core.js) | 离线覆盖单源重试、停止后无迟到写入、重启回读、跨站合并及分页 |

基准用 `node scripts/qa/workspace-save.cjs` 复测。Node 直连隔离 SQLite，预热一次，不计防抖和 IPC。真实前台性能与发布验收见[任务台账](task-ledger.md)。
