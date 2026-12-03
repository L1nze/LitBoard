# LitBoard 本地验收测试方案

目标是用当前工作树构建的 Windows x64 包，回答[任务台账](task-ledger.md)中的剩余问题。测试使用新建隔离库、自制或许可明确的样本、本地固定响应。付费服务及账号配额评估已退出本轮范围。

## 先准备被测包

记录版本、Git HEAD、未提交差异、`app.asar` 的 SHA256，以及 Windows 版本、CPU、内存、磁盘。万篇正式基线使用 Windows 11、至少 4 核 8 线程、16 GB 内存、SSD。相同工作树可引用已有 `npm test` 和 `npm run lint` 结果。源码变动后重跑。手动启动也须指定本轮新建的 `--user-data-dir`。

从仓库根目录运行 PowerShell。命令用项目已有外置工具，把当前工作树打包到独立输出目录并保留逐轮日志。基准驱动用 `--output` 归档原始 JSON 和退出码，预热失败即停止热组。发布包的独立界面测试见[补测入口](../scripts/qa/README.md)。

```powershell
$out = Join-Path (Get-Location).Path ('test\artifacts\qa-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $out -Force
$modules = Join-Path $env:LOCALAPPDATA 'LitBoardBuildTools\node_modules'
$builder = Join-Path $modules 'electron-builder\out\cli\cli.js'
node $builder --win --x64 --dir --publish never "--config.electronDist=$modules\electron\dist" "--config.directories.output=$out\pkg"
if ($LASTEXITCODE -ne 0) { throw '打包失败' }
$exe = (Resolve-Path (Join-Path $out 'pkg\win-unpacked\LitBoard.exe')).Path
Get-FileHash (Join-Path $out 'pkg\win-unpacked\resources\app.asar') | Out-File (Join-Path $out 'build.txt') -Width 300
foreach ($script in 'smoke','smoke-lifecycle') {
  node "scripts/$script.js" $exe 2>&1 | Tee-Object -FilePath (Join-Path $out "$script.log")
  if ($LASTEXITCODE -ne 0) { throw "冒烟失败，见 $script.log" }
}
foreach ($mode in 'cold','warm') {
  $perfArgs = @('scripts/perf-baseline.js','--size','10000','--rounds','20','--electron',$exe,'--output',(Join-Path $out "$mode-raw"))
  if ($mode -eq 'warm') { $perfArgs += '--warm' }
  node @perfArgs 2>&1 | Tee-Object -FilePath (Join-Path $out "$mode.log")
  if ($LASTEXITCODE -ne 0) { Write-Warning "$mode 有失败轮次，保留日志并查因" }
}
```

## 发布版性能（M0-4、M4-1）

| 场景 | 做法及通过条件 |
|---|---|
| 启动 | 冷组每轮新进程、新配置。热组共用隔离库，单独核实预热成功。各组保留至少 20 个有效样本，复核每轮四项数值和失败数。另用同一时钟测启动 EXE 到首屏列表可操作，冷启动 ≤4 s、热启动 P95 ≤2 s，分段指标分别报告。 |
| 搜索与保存 | 万篇库固定关键词和预期命中，计入实际结果显示。合成库的 200 篇全文索引用于 DB 微基准。UI 全文用挂有真实本地附件的隔离样本，记录索引数。切文件夹、翻页、编辑后保存并重启核对字段。分别记录交互 P95 ≤100 ms、元数据检索 ≤200 ms、全文检索 ≤500 ms。原样保存与改动保存分列。 |
| 阅读、关闭 | 登记 20 页普通 PDF、扫描 PDF、EPUB 的来源或生成命令、页数或章数和 SHA256。点击 PDF 到第一页正文绘出 ≤1 s。空闲关闭 ≤1 s，有待保存编辑时 ≤3 s。重启核对末次修改。在隔离夹具中模拟保存失败，验证可重试。 |
| 资源、五万篇 | 采样整个进程树。空闲 60 s 的 CPU 均值 ≤单逻辑核 1%，空闲内存 ≤500 MiB，固定阅读 ≤1 GiB。同文档开关 20 次，按相同等待时间比较回落曲线。五万篇库里浏览、筛选、取消进行中的批量导入，再重启核对条目、附件路径与 SQLite `quick_check`。 |

正式压力库可用 `node scripts/gen-synthetic-lib.js --dir <新空目录> --count 50000` 生成。为 PDF 首屏、交互和进程退出补测试侧计时。现有冒烟的布尔断言验证功能。每组独立排序，20 个有效值的 P50、P95 分别取第 10、19 个。失败、中断和缺值逐轮列出。

## 其余验收

| 台账项 | 操作与判定 |
|---|---|
| M2-6、M3-5 | 在隔离副本测试缺入口的快照、损坏或缺件的 EPUB/ZIP，并用测试夹具模拟读取中断、容量不足、库加载失败和断网。核对错误可见、原条目和原件完整、局部失败可恢复。断网时本地阅读可用，加载失败时空工作区不能覆盖已存数据。 |
| M3-6/7、M6/M7、M9-2 | 用同一批 10 篇公开或自制文献贯通采集、批注、主题笔记、Word 引用及备份恢复。同一 PDF 经调研收藏入口重复收入，核对文献和附件均无重复。核对标识、批注出处、引文和附件。插入一次单项失败。按路线图的 1080/1280/1920 宽、100%/125%/150% 缩放检查布局，并用纯键盘、NVDA 验证焦点、朗读与弹窗返回。逐项对照[功能导览](feature-tour.md)。Word 在已有本地安装上验。 |
| M8、阅读迁移 | 给扫描页预标一段可辨识文本，OCR 后检索该句并打开正确页。取迁移前保存的 EPUB 批注和原书，核对标记原文、章节、重启后跳转。 |
| M9-1/5 | 用本地固定流式响应模拟中断、停止和重试，切换两会话、两附件并重启，核对消息、长页续读、物理页码及图像引用归属。复用已有会话、向量增量和取页回归。 |
| M9-3/4 | 在已知 A 引 B 的小图上用固定邻居响应扩边，核对方向与去重，导出 HTML 后断网打开。回放一次抓取失败和一次成功，分别核对错误提示及第二隔离库中同步后的 `page.md`。双库使用项目已有的模拟 WebDAV。真实端点范围仅坚果云，目录连通已有证据。 |
| M5-1/2 | 核对同一候选构建的打包冒烟和安装步骤结果。安装、升级读旧库、卸载保留数据、Portable 按[安装验收脚本](../scripts/smoke-installer.ps1)核对一次性托管 Windows 环境的免费 CI 记录。逐项检查是否执行、是否通过。 |

## 交付与清账

在本轮输出目录保存 `report.md` 和原始日志。每项一行写清 **ID、被测版本/样本、实测值或实际行为、通过/失败/待条件、证据路径**。失败写最短复现。缺 Word、NVDA、免费 CI 或旧批注样本时，写明缺项，继续其余测试。

仅将有对应证据的子项移入台账完成摘要。合并项留原 ID，超出免费范围的项目记为撤项。M4-3 与 M5-5 是开发需求，另列待开发。
