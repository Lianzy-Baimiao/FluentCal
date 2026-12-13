# FluentCal 0.3.38 — 外部日历同步（测试功能）

作者：lianzy

在 Windows 版 **设置 → 外部日历（测试功能）** 中，可以把选定分组的任务同步到邮箱日历。功能默认关闭，连接前可预览范围，备注和提醒按需勾选。已有连接保留原来的同步方向。

- **QQ 邮箱和其他 CalDAV 服务**支持仅上传、仅下载和双向同步。双向模式下，同一条任务在两端都改过时，可选择保留哪个版本。
- **Google 日历和 Outlook** 支持在浏览器中授权后自动上传，也可以用 ICS 一次性导入。邮箱端的修改暂时不会同步回 FluentCal。账号可用范围取决于服务商的授权状态和组织策略。
- **自动上传间隔**可选 10 秒、30 秒、1 分钟和 5 分钟。默认每 10 秒检查一次，有改动才上传。每个连接都能查看关联数量和最近一次同步结果。
- **多台电脑共用日历**可通过配对码开启。各台电脑先合并任务，再轮流更新同一本日历。连接设置随设备同步，邮箱授权留在各自电脑上。

## 多机使用提示

先把参与的电脑升级到本版并使用相同的 Windows 时区。设备同步须指向同一处支持条件写入的 HTTPS WebDAV，或同一 GitHub / Gitee 私有仓库、分支和文件。在原电脑点「开启多机同步」，其他电脑收到配置后点「在本机开启」并配对。普通共享文件夹只支持共享配置。

多机写入中断时，请在中断的电脑上恢复联网并点「立即同步」。为降低重复创建日程的风险，其他电脑会等待它完成核对。原设备永久丢失时暂不支持自动接管。多机并发与断网恢复已通过模拟测试，尚未用两台实体电脑连接真实邮箱联调。

[外部日历使用说明](https://github.com/Lianzy-Baimiao/FluentCal/blob/v0.3.38/docs/EXTERNAL-CALENDARS.md) · [隐私政策](https://github.com/Lianzy-Baimiao/FluentCal/blob/v0.3.38/docs/PRIVACY.md)

## Windows 下载

- [覆盖安装包（推荐）](https://github.com/Lianzy-Baimiao/FluentCal/releases/download/v0.3.38/FluentCal_0.3.38_x64-setup.exe) 包含 Google 日历和 Outlook 的桌面登录配置。
- [独立 EXE](https://github.com/Lianzy-Baimiao/FluentCal/releases/download/v0.3.38/FluentCal-Desktop-0.3.38.exe) 单独运行时不含 Google 登录配置。需要 Google 自动上传时，请使用安装包或商店版。

适用于 Windows 10 1809 及以上版本的 x64 电脑。微软商店包版本为 `0.3.38.0`。本次未更新 Android 客户端。

| 文件 | SHA-256 |
|---|---|
| `FluentCal_0.3.38_x64-setup.exe` | `816eefa17483dedb4ba1bd3d0abdb744b920a04c3515d32e33fbe8092dbf24c1` |
| `FluentCal-Desktop-0.3.38.exe` | `a3c850fcb0afbba83a1f3278b4392e54fb985066c52a8ac46ec136d09d69181b` |
| `FluentCal_0.3.38.0_x64.msix`（送审包） | `90b843e0ec1e65f54824537deba320a371528c87514634a2dd74a090d1ab4944` |

## 发布记录

[GitHub Release v0.3.38](https://github.com/Lianzy-Baimiao/FluentCal/releases/tag/v0.3.38) 对应提交 `6409a26`。安装包、独立 EXE 和两份校验文件均已核对 GitHub 返回的 SHA-256。原生与同步相关测试通过 99 项，另有 2 项真实云服务测试按默认设置跳过。前端 238 项测试、类型检查和三语言翻译检查通过。

2026 年 12 月 13 日，微软商店接受 `0.3.38.0` 的认证提交，编号为 Submission 23（`1152921505702695983`）。程序包已通过验证，简体中文、繁体中文和英文更新说明已经保存并回读核对。提交时处于预处理阶段，沿用通过认证后立即发布的设置。上架状态以 [Microsoft Store](https://apps.microsoft.com/detail/9NTT06453DG5) 为准。
