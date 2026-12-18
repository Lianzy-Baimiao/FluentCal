# FluentCal 桌面日历

[简体中文](README.md) · [繁體中文](README.zh-TW.md) · [English](README.en.md)

FluentCal 是一款原生 Windows 桌面日历与甘特图。任务、日历和项目计划共用一份数据，可离线使用，无需账号，没有广告。

[微软商店](https://apps.microsoft.com/store/detail/9NTT06453DG5?cid=DevShareMCLPCB) · [Windows 安装包](https://github.com/Lianzy-Baimiao/FluentCal/releases/latest) · [Android 客户端](https://github.com/Lianzy-Baimiao/FluentCal/releases/tag/android-latest)

## 截图

以下为简体中文界面。

![FluentCal 月视图](docs/screenshots/month-light.png)

![FluentCal 甘特图](docs/screenshots/gantt.png)

![FluentCal 外观设置](docs/screenshots/settings-appearance.png)

手机浏览器中的只读网页查看：

![FluentCal Android 日程](docs/screenshots/android-agenda.png)

## 功能

- **日历与待办**：月视图、多周视图和列表；“所有”列表列出不定日待办及其实际完成日期；农历、节气、节日与法定假期。
- **甘特图**：拖动排期、调整进度、查看分组和依赖，导出 PNG/SVG。
- **搜索与分组**：按分组筛选，可选列表标签；最近更改支持撤销。
- **倒计时**：新安装默认显示手工标记和普通节日。法定假期、节气和任务分组可单独选择；多日假期从首日倒数。
- **外观**：浅色、深色或跟随系统；自定义今日边框、粗细与填充；调整背景、文字、任务颜色和透明度。
- **跨设备**：可选 WebDAV、GitHub 或 Gitee 同步。网页查看为只读，可在本机或局域网打开；Android 支持离线编辑、甘特图和提醒。

- **[外部日历（测试功能）](docs/EXTERNAL-CALENDARS.md)**。Windows 版支持 Google、QQ 邮箱和其他 CalDAV 专用日历的仅上传、仅下载和双向同步。Google 和 Outlook 支持一次性 ICS 导入，自动同步需使用预置授权配置的安装包。Outlook 仅支持上传。使用同一 WebDAV、GitHub 或 Gitee 设备同步位置的多台电脑，可通过配对码加入同一本日历，各自授权、轮流更新。

云同步、外部日历、网页查看和 AI 助手连接默认关闭，启用后才会运行。跨日历转发也默认关闭。在本机确认开启后，已有和后续下载的日程会按各连接的同步范围转发到其他允许上传的日历。

## 下载

从[微软商店](https://apps.microsoft.com/store/detail/9NTT06453DG5?cid=DevShareMCLPCB)或 [GitHub Releases](https://github.com/Lianzy-Baimiao/FluentCal/releases/latest) 安装 Windows 版。覆盖升级会保留数据。要求 Windows 10 1809 或更新版本，x64。

从[Android 发布页](https://github.com/Lianzy-Baimiao/FluentCal/releases/tag/android-latest)下载正式 APK；要求 Android 7.0+ 和 Android System WebView 120+。早期测试版迁移方法见 [Android 使用说明](docs/ANDROID.md)。

## 常用操作

`Ctrl+Alt+D` 显示或收起日历 · `Ctrl+Alt+N` 新建任务 · `Ctrl+F` 搜索 · `Ctrl+Z` / `Ctrl+Y` 撤销 / 重做

双击日期可新建任务，右键任务可完成、改色、分组或删除。问题反馈与功能建议：[GitHub Issues](https://github.com/Lianzy-Baimiao/FluentCal/issues)。
