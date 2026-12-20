# LitBoard 纯 Rust 迁移架构与路线图

## 目标与边界

目标是在保持当前功能基本等价的前提下，使用 Winc 的 workspace 分层和 CPUI 原生界面思路，移除 Electron、Chromium 和 Node 运行时。LitBoard 自有业务层重新实现，现有 SQLite 数据、附件、备份、同步和会话格式保持兼容。

Winc 的应用层代码使用 GPL-3.0-or-later，CPUI 使用 Apache-2.0。迁移实现以 CPUI 和 Winc 的架构方法为参考，不直接复制 Winc 的产品代码。MuPDF.js 的现有 AGPL-3.0-or-later 许可仍需在阅读器内核迁移时单独处理。

本文只描述目标架构、兼容性边界和验收顺序。阶段 0 的协议基线由 `scripts/rust-migration-baseline.js` 生成，快照位于 `docs/rust-migration/protocol-baseline.json`。

## 目标 workspace

```text
rust/
├── Cargo.toml
├── crates/
│   ├── litboard-types
│   ├── litboard-protocol
│   ├── litboard-model
│   ├── litboard-core
│   ├── litboard-query
│   ├── litboard-citation
│   ├── litboard-db
│   ├── litboard-assets
│   ├── litboard-library
│   ├── litboard-import
│   ├── litboard-reader-core
│   ├── litboard-pdf-sys
│   ├── litboard-reader-pdf
│   ├── litboard-reader-epub
│   ├── litboard-ocr
│   ├── litboard-search
│   ├── litboard-net
│   ├── litboard-sync
│   ├── litboard-research
│   ├── litboard-agent
│   ├── litboard-integrations
│   ├── litboard-platform
│   ├── litboard-ui
│   ├── litboard-app
│   ├── litboard-mcp
│   └── litboard-bridge
└── xtask
```

阶段 0 只创建 `litboard-types`、`litboard-protocol` 和用于样本对拍的 `xtask`。其余业务与界面 crate 在对应阶段建立，避免先搭出无法验证的空壳。

## crate 依赖图

```text
litboard-types
    ↓
litboard-model ─────→ litboard-core ─────→ litboard-query
    │                       │                    │
    ├───────────────────────┴──────────────┐     │
    ↓                                      ↓     ↓
litboard-db ←──────────── litboard-assets  litboard-citation
    │                       │
    ├──────────────→ litboard-library ←── litboard-import
    └───────────────────────────────┘

litboard-reader-core ──→ litboard-reader-pdf
          │             → litboard-reader-epub
          └────────────→ litboard-ocr
                ↓
          litboard-search

litboard-net ──→ litboard-sync
       │      ├→ litboard-research
       │      ├→ litboard-agent
       │      └→ litboard-integrations
       │
litboard-protocol ──→ litboard-ui
        │                  ↑
        └────────────→ litboard-app ←── litboard-platform
                            │
                            ├→ litboard-mcp
                            └→ litboard-bridge
```

依赖方向有四条硬约束。

- `litboard-model`、`litboard-core`、`litboard-query` 不依赖 CPUI、winit、网络和文件系统。
- `litboard-db` 只负责 SQLite、迁移和查询，不直接修改界面状态。
- `litboard-ui` 只接收状态投影和用户动作，不直接访问数据库、网络和附件目录。
- `litboard-app` 是唯一组合根，负责服务装配、命令分发、后台任务和生命周期。

## crate 职责

| crate | 主要职责 | 阶段 |
|---|---|---|
| `litboard-types` | 文献、附件、会话、请求、任务等 opaque ID 和通用错误 | 0 |
| `litboard-protocol` | 协议版本、命令事件信封、错误码和取消语义 | 0 |
| `litboard-model` | 文献、附件、创作者、笔记、批注、文件夹、工作区归一化 | 2 |
| `litboard-core` | ChangeSet、签名、去重、合并、撤销和冲突基础逻辑 | 2 |
| `litboard-query` | 版本化查询 AST、智能文件夹和匹配器 | 2 |
| `litboard-citation` | CSL、BibTeX、RIS、DOCX 引用数据和格式化 | 2 |
| `litboard-db` | 主库、调研库、迁移、WAL、FTS5 和全文页数据 | 2 |
| `litboard-assets` | 受管附件、数据目录、快照、备份、恢复和回收 | 2 |
| `litboard-library` | 工作区服务、ChangeSet 提交、附件挂载和库级命令 | 2 |
| `litboard-import` | 文件夹、PDF、CSL、BibTeX、RIS 和 Zotero 导入 | 2 |
| `litboard-reader-core` | ReaderDocument、阅读位置、文本几何和批注抽象 | 3 |
| `litboard-pdf-sys` | MuPDF 或系统 PDF API 的 unsafe FFI 封装 | 3 |
| `litboard-reader-pdf` | PDF 渲染、文本、搜索、批注、写回和截图 | 3 |
| `litboard-reader-epub` | EPUB ZIP/XML/CSS、CFI、章节搜索和批注恢复 | 3 |
| `litboard-ocr` | 模型管理、OCR worker、取消、页码进度和索引回写 | 3 |
| `litboard-search` | 元数据检索、全文检索、片段、排序和覆盖率 | 3 |
| `litboard-net` | 安全请求、主机白名单、节流、超时和取消 | 4 |
| `litboard-sync` | WebDAV、ETag、同步基线、冲突计划和资产上传 | 5 |
| `litboard-research` | 来源发现、调研库、语义检索、图谱和研究任务 | 4 |
| `litboard-agent` | 模型协议、流式响应、工具、会话、权限和 checkpoint | 4 |
| `litboard-integrations` | Zotero、翻译、期刊、Word、系统 bridge 适配 | 5 |
| `litboard-platform` | winit、文件对话框、剪贴板、凭据、深链、更新和系统打开 | 1 |
| `litboard-ui` | CPUI 视图、交互、主题、局部状态和无障碍语义 | 1–6 |
| `litboard-app` | 事件循环、AppState、命令总线、任务监督和生命周期 | 1–6 |
| `litboard-mcp` | 本地 MCP stdio 服务和分页协议 | 5 |
| `litboard-bridge` | 浏览器扩展 HTTP 服务、token 和来源校验 | 5 |

## 旧模块映射

| 当前路径 | 目标位置 |
|---|---|
| `js/model.js` | `litboard-model` |
| `js/query.js` | `litboard-query` |
| `js/merge.js`、`js/dedupe.js`、`js/app/workspace-changes.js` | `litboard-core` |
| `electron/db.js`、`electron/research-db.js` | `litboard-db` |
| `electron/backup.js`、`electron/data-paths.js`、`electron/item-storage.js` | `litboard-assets` |
| `js/bibtex.js`、`js/ris.js`、`js/csljson.js`、`js/cite.js`、`js/docx.js` | `litboard-citation` |
| `js/folderimport.js`、`js/zotero.js` | `litboard-import` |
| `js/mupdf-client.js`、`js/mupdf-worker.js`、`js/pdfimport.js` | `litboard-reader-core`、`litboard-reader-pdf` |
| `js/epub.js`、`js/app/epub-annotations.js` | `litboard-reader-epub` |
| `js/ocr.js`、`electron/ipc/ocr.js` | `litboard-ocr` |
| `electron/fulltext-search.js`、`js/pdfsearch.js`、`js/litsearch.js` | `litboard-search` |
| `electron/safe-fetch.js`、`electron/net-throttle.js`、各类 `*-net.js` | `litboard-net` |
| `js/sync.js`、`electron/integrations/cloud-library.js`、`webdav-*` | `litboard-sync` |
| `js/research.js`、`electron/research-*`、`js/graphgen.js` | `litboard-research` |
| `js/agent*.js`、`electron/agent*.js`、`electron/sessions.js` | `litboard-agent` |
| `electron/integrations/zotero-*`、`word/*`、`electron/word-bridge.js` | `litboard-integrations` |
| `electron/bridge-server.js`、`extension/*` | `litboard-bridge` |
| `scripts/mcp-server.js` | `litboard-mcp` |
| `electron/main.js`、`electron/preload.js`、`electron/ipc/*` | `litboard-app`、`litboard-platform`、`litboard-protocol` |
| `index.html`、`css/style.css`、`js/app.js`、`js/app/*` | `litboard-ui` |

## 核心数据流

### 启动与工作区

```text
winit → litboard-platform → litboard-db / litboard-assets
     → litboard-library → WorkspaceSnapshot → AppState → CPUI 首屏
```

### 编辑与保存

```text
CPUI UiAction
  → AppCommand
  → litboard-library 生成 ChangeSet
  → litboard-core 校验 baseSignatures
  → litboard-db 事务写入
  → litboard-assets 更新受管文件
  → SaveReceipt
  → AppEvent::LibraryChanged
  → CPUI 局部重绘
```

### 阅读器

```text
OpenAttachment
  → ReaderDocument
  → reader worker
  → PageBitmap / TextGeometry / Outline
  → CPUI 页面和文本层
  → AnnotationCommand
  → DB 与 PDF/EPUB 写回
```

### AI 与调研

```text
用户输入
  → litboard-agent 权限和 checkpoint
  → provider stream
  → AppEvent::AgentDelta
  → 工具调用
  → library / reader / research 服务
  → ToolResult checkpoint
  → 下一轮模型请求
```

### WebDAV 同步

```text
WorkspaceSnapshot + SyncBase
  → 远端清单与 ETag
  → SyncPlan
  → CPUI 冲突确认
  → 原子资产上传和数据库提交
  → ConfirmSyncApplied
```

## 阶段路线图与验收清单

### 阶段 0  协议与兼容性基准

- [x] 建立 `litboard-types` 和 `litboard-protocol` crate 骨架。
- [x] 从当前 preload、IPC handler 和生命周期事件生成协议基线。
- [x] 固化 139 个 invoke 通道、139 个 handler、13 个 renderer event subscription 和 2 个 renderer send 通道。
- [x] 增加基线回归测试，Electron 通道变化时先显式更新协议基线。
- [x] 固化 SQLite 迁移样本、PDF/EPUB 批注样本、同步快照和 AI session fixtures。
- [x] Rust 读取旧 SQLite 并生成 `WorkspaceSnapshot` 对拍结果。

### 阶段 1  CPUI 应用骨架和平台层

- [x] 接入 CPUI、winit、主题、国际化和字体。
- [x] 完成单实例、窗口生命周期、深链、对话框、剪贴板、凭据和更新入口。
- [x] 用合成数据绘制文献表、文件夹树、详情抽屉、设置页和弹窗。
- [x] 完成 CPUI 键鼠 smoke 和首屏性能基准。

### 阶段 2  文献库、导入、备份和基础 UI

- [ ] 旧 SQLite、旧 JSON 和旧快照可以直接迁移。
- [ ] CRUD、附件、笔记、文件夹、智能检索、标签和阅读位置保持一致。
- [ ] BibTeX、RIS、CSL-JSON、文件夹和 Zotero 导入通过。
- [ ] 增量保存、冲突检测、备份恢复和数据目录迁移通过。
- [ ] 50k 文献库启动、筛选、编辑、保存和重启通过。

### 阶段 3  PDF、EPUB、OCR 和全文检索

- [ ] PDF 首页、文本层、文本选择、搜索、高亮、批注写回和截图通过。
- [ ] 扫描 PDF OCR、索引回写和正确页跳转通过。
- [ ] EPUB 章节、CFI、textAnchor、书内搜索和批注恢复通过。
- [ ] CJK、短词、跨页、附件隔离和全文续读语义保持一致。

### 阶段 4  AI 助手、调研库和引文图

- [ ] 模型协议、SSE、取消、重试、预算和 provider 选择通过。
- [ ] 会话目录、附件引用、权限、checkpoint 和恢复通过。
- [ ] 调研库、来源发现、网页抓取、语义检索和图谱通过。
- [ ] 工具写入全部经过明确的领域命令。

### 阶段 5  同步、Zotero、Word、扩展和 MCP

- [ ] WebDAV 清单、ETag、冲突计划、资产上传和恢复通过。
- [ ] Zotero 本地库、云附件和批注导入通过。
- [ ] Word 引文、参考文献表、刷新和单项失败恢复通过。
- [ ] 浏览器扩展 bridge、MCP 分页、全文续读和 BibTeX 导出通过。

### 阶段 6  发布切换

- [ ] 旧版 1.1.0 数据无需导出即可升级。
- [ ] Setup、Portable、更新、回滚、卸载保留数据通过。
- [ ] 冷启动、热启动、交互、全文、阅读和内存达到既有验收目标。
- [ ] Electron、Node runtime、preload 和旧 IPC 后端从发布包移除。

## 阶段 0 协议基线

阶段 0 采用一个稳定的协议信封，先保留旧通道名称作为兼容身份，后续再把通道映射到领域命令。

```rust
pub struct CommandEnvelope {
    pub protocol_version: u16,
    pub request_id: RequestId,
    pub channel: String,
    pub payload: JsonPayload,
}

pub struct EventEnvelope {
    pub protocol_version: u16,
    pub event: String,
    pub payload: JsonPayload,
}
```

内部 Rust 调用逐步改成枚举和结构体。`JsonPayload` 只在阶段 0 作为旧接口的过渡载荷，错误码（`ProtocolErrorCode` / `ProtocolError`）与取消指令（`CancelCommand`）已随信封一起定义在 `litboard-protocol`，领域 crate 完成后再替换为强类型 payload。

协议基线与兼容性样本对拍验证命令如下。

```powershell
node scripts/rust-migration-baseline.js --check
node scripts/rust-migration-fixtures.js --check
node --test test/rust-migration-baseline.test.js test/rust-migration-fixtures.test.js
cargo test --manifest-path rust/Cargo.toml
cargo run -q --manifest-path rust/Cargo.toml -p xtask -- check-fixtures
```

阶段 1 桌面骨架与无头键鼠烟测、首屏基准验证命令如下。

```powershell
cargo test --manifest-path rust/Cargo.toml
cargo clippy --manifest-path rust/Cargo.toml --all-targets -- -D warnings
cargo run --manifest-path rust/Cargo.toml -p litboard-app -- --smoke
```

基线生成器只读取 `electron/preload.js`、`electron/main.js` 和 `electron/ipc/*.js`，样本生成器仅在隔离临时目录运行，阶段 0–1 不修改现有 Electron 源码。

