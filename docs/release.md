# 下载与更新

从 [GitHub Releases](https://github.com/L1nze/LitBoard/releases) 获取 Windows x64 正式包，无需安装 Node.js 或其他运行时。

| 文件 | 用途 |
|---|---|
| `LitBoard-Setup-<版本>-x64.exe` | Windows x64 安装包（单文件原生应用 + 随包浏览器扩展，支持从 1.x 平滑覆盖升级） |
| `LitBoard-Portable-<版本>-x64.exe` | 便携版主程序，下载并校验后可直接运行 |
| `SHA256SUMS.txt` | 安装包和便携版主程序的 SHA-256 校验清单 |
| `LitBoard-Extension-<版本>.zip`（如提供） | 独立 Chrome / Edge 采集扩展压缩包 |

## 校验与数据位置

```powershell
Get-FileHash -LiteralPath '.\LitBoard-Setup-<版本>-x64.exe' -Algorithm SHA256
```

将命令中的文件名替换为实际下载的文件名，再与同版本 `SHA256SUMS.txt` 中对应文件的摘要比对。当前构建未做代码签名，Windows 可能提示未知发布者。

两种版本默认都将配置与文献库放在 `%APPDATA%\LitBoard`。如需把数据放到其他位置，请在「设置 → 数据管理」搬移。便携版请保留发布文件名，也可改名为 `LitBoard-Portable.exe`，以便应用识别更新类型。旧版启动器设置的 `PORTABLE_EXECUTABLE_FILE` 仍可用于识别便携版。

## 应用内更新

桌面版启动约 8 秒后检查更新，之后约每 6 小时复查一次。GitHub API 不可用时会自动回退官方发布页；若环境变量或系统代理不可达会自动尝试直连，本地 DNS 解析失败或返回非公网/未放行地址时会自动通过加密 DNS（IPv4 DoH）解析并校验 GitHub 官方证书。仍无法连接时，可从更新弹窗或本页顶部的发布链接手动下载并核对 `SHA256SUMS.txt`。

发现匹配当前版本类型的更新包后，应用会在后台下载并校验 SHA-256。重启后会重新核对缓存文件和官方摘要。无法核实时，请联网重新检查。

- 安装版点击「验证并安装」后会检查未完成的编辑、审批和后台任务，保存设置与笔记。仅在安装程序启动成功后退出。
- 便携版点击「定位新文件」可在资源管理器中找到下载的程序。先关闭 LitBoard，再用新文件替换旧程序。

操作示例见[功能导览](feature-tour.md)，构建与升级检查见 [CI 工作流](../.github/workflows/ci.yml)。
