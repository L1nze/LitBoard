# WebDAV / 坚果云同步

核心实现在 `litboard-sync`（实体级 LWW、墓碑、三方合并与云端整理计划）与 `litboard-app/src/settings_sync_dispatch.rs`（后台调度、15 分钟自动核对与对照弹窗）。

## 云端与本地文件

| 位置 | 内容 |
|---|---|
| 云端 `litboard-library.json` / `litboard-config.enc` | 文献库快照与加密便携配置 |
| 云端 `attachments/` / `backups/` | 文献附件、笔记资产与覆盖前备份 |
| 本地 `sync-base.json` / `sync-pins.json` | 三方合并基线与本机保留登记 |
| 本地 `sync-history/` / `synced-attachments/` | 云端库历史备份与附件下载缓存 |

## 核心安全契约

- **对象先行**：附件 PUT 成功并核实后才写入 `cloudName`/`cloudHash`/`cloudSize`；写云端库前剥离未核实的悬空登记。
- **远端核验**：存在性以真实 HEAD/PROPFIND 为准（HEAD 403/405/501 自动回退 PROPFIND）；支持坚果云分页与通用 WebDAV `Depth:1` 清单。
- **防误删与备份**：覆盖云端前先写本地历史并尽力备份远端；远端有效条目净减少超过保护阈值或首传非空库时暂停并弹出对照确认。
- **限流与节流**：内置 `free` / `pro` / `unlimited` 三档限流与 `Retry-After` 退避，支持暂停后按已达基线续传，不制造冲突。
- **以本机为准整理云端**：先只读预览再由用户显式确认；仅对支持强 ETag 校验的服务端开放归档移动，中断或并发修改后废弃旧计划不自动重放。

## 常见排障

| 现象 | 处理 |
|---|---|
| 有条目无本地 PDF | 核对云端同步目录配置并执行同步拉取；缺失附件可在原设备整理补传 |
| 提示限流暂停 | 等待恢复时刻或切换为通用 WebDAV 不限速档位 |
| 提示批量删除保护 | 先确认本机数据目录无误，再决定恢复云端或放行提交 |
| 需要找回被覆盖数据 | 从云端 `backups/` 或本地 `sync-history/` 恢复 |
