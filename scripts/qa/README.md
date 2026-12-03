# 发布包补测

从仓库根目录运行。参数 `<archive>` 指向保留了 `pkg/win-unpacked/LitBoard.exe` 与 `samples/sample-20p.pdf` 的本次验收目录。使用新的证据子目录，每个脚本单独运行，窗口保持可见。万篇 UI 样本使用归档中的 20 页 PDF（含 citation graph benchmark）和仓库自带的公式 PDF。

| 命令 | 证据 |
|---|---|
| `node scripts/qa/packaged-clock.cjs <exe> <out> 20` | EXE 启动到实际点选首行与详情匹配。冷、热各 20 次，预热单列；分别核对空闲关闭、编辑仍待保存时关闭及落库结果。 |
| `node scripts/qa/packaged-ui.cjs <archive> <out> queries` | 同一前台窗口交替查询，20 次翻页、元数据检索、带真实附件的全文检索，从输入到正确结果绘出。 |
| `node scripts/qa/packaged-ui.cjs <archive> <out>` | 坏书、缺件书、缺入口快照报错及原件哈希，正常 EPUB 高亮跳转与清除，PDF 首绘，20 次编辑至独立 SQLite 连接可见及重启回读。 |
| `node scripts/qa/packaged-recovery.cjs <archive> <out>` | 导出路径写入失败、取消退出、修复并重试；损坏测试库停止加载且原件字节保留。 |
| `node scripts/qa/packaged-agent.cjs <archive> <out>` | 回环 SSE，两会话两附件，停止、失败重试、长页续读，重启后将会话图片与两份 PDF 的参考渲染逐一核对。 |
| `node scripts/qa/packaged-resources.cjs <archive> <out>` | 进程树空闲 60 s、PDF 开关 20 次和回收后的工作集、同文献双 PDF 标签切换。 |
| `node scripts/qa/packaged-stress.cjs <archive> <out>` | 五万篇库筛选、目录拖放和复制期取消，检查重启后的原条目、部分导入结果、附件与数据库。 |
| `node --test scripts/qa/storage-faults.cjs` | ZIP 截断、快照容量限制、复制部分字节后模拟 EIO / ENOSPC。未清理残件会产生失败退出码。 |

功能夹具使用临时库、临时会话根目录和本地合成文献。reader.epub 来自项目自制的两章 foliate 测试书。时间样本、进程退出码和资源读数均保留原值；P95 使用最近秩。
