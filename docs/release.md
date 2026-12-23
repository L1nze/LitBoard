# 下载与更新

从 [GitHub Releases](https://github.com/L1nze/LitBoard/releases) 获取 Windows x64 正式包，无需安装 Node.js 或其他运行时。

| 文件 | 用途 |
|---|---|
| `LitBoard-Setup-<版本>-x64.exe` | Windows x64 安装包（单文件原生应用 + 随包浏览器扩展，支持从 1.x 平滑覆盖升级） |
| `SHA256SUMS.txt` | 产物 SHA-256 校验清单 |
| `LitBoard-Extension-<版本>.zip`（如提供） | 独立 Chrome / Edge 采集扩展压缩包 |

## 校验与数据位置

```powershell
Get-FileHash -LiteralPath '.\LitBoard-Setup-<版本>-x64.exe' -Algorithm SHA256
```

- 将输出与同版本 `SHA256SUMS.txt` 比对；当前构建未做代码签名，首次安装 Windows 可能提示未知发布者。
- 默认配置与文献库位于 `%APPDATA%\LitBoard`，可在「设置 → 数据管理」迁移目录；升级与卸载均保留用户数据。
- 应用内支持启动后静默查新、展示更新日志与 SHA-256 校验后显式启动安装；当 GitHub API 触发限流（HTTP 403/429）时自动回退官方 Release 网页解析，双路失败可手动打开下载页。

操作示例见[功能导览](feature-tour.md)，构建与升级检查见 [CI 工作流](../.github/workflows/ci.yml)。
