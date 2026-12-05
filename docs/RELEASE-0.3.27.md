# FluentCal 0.3.27 — 备注格式与 Windows 桌面修复

作者：lianzy

- 任务备注支持加粗、斜体、行内代码、列表、编号和可勾选清单，可在编辑与预览之间切换。格式操作和文字输入支持撤销、重做；保存与同步继续使用原有备注字段。
- 鼠标悬停任务时，提示显示备注格式与清单状态。月历、列表、待办栏、甘特图和更多任务弹层统一生效；长备注显示省略提示，小窗口下避免遮住原任务，相邻任务切换和双击操作保持正常。
- 桌面单行视图完整显示带换行的任务标题，编辑和存储保留原文。
- 修复 Windows 窗口客户区失效后控件局部不重绘的问题，覆盖异步绘制和同步 `UpdateWindow` 路径。

## 验证结果

- 原生 UI 回归 104 项通过，真实 Windows 输入回归 1 项通过；2 项原有辅助测试按原设置忽略。输入回归覆盖 150% DPI、微移动、相邻任务单次移动切换、双击和移出隐藏。
- Windows 重绘回归中，异步和同步路径分别恢复 2300/2300 个静态采样点。
- 已检查备注编辑与预览的 12 个布局场景、悬停提示的 11 个场景，覆盖深浅主题、窄窗口、短窗口、长备注和清单。
- 前端 237 项测试通过；类型检查、生产构建及 1197 条三语言翻译检查通过。
- 正式程序在独立桌面成功启动，检测到 3 个可见窗口，写入隔离数据后正常退出。图标、版本和 manifest 资源已核对；安装器与商店包内的 EXE 和独立下载版 SHA-256 一致。

物理显示器热插拔、长时间锁屏和真实覆盖安装升级尚未实机验证。安装器通过静态解包检查，避免影响本机正在运行的日历。

## Windows 下载

- [覆盖安装包](https://github.com/Lianzy-Baimiao/FluentCal/releases/download/v0.3.27/FluentCal_0.3.27_x64-setup.exe)
- [独立 EXE](https://github.com/Lianzy-Baimiao/FluentCal/releases/download/v0.3.27/FluentCal-Desktop-0.3.27.exe)

本次 Windows 版本为 `0.3.27`，微软商店包版本为 `0.3.27.0`，无 Android 更新。

| 文件 | SHA-256 |
|---|---|
| `FluentCal-Desktop-0.3.27.exe` | `61fbf733fb138910bb40d3fc8d66d01ca8337cf311dac807aeeb3ddd3f88b9c1` |
| `FluentCal_0.3.27_x64-setup.exe` | `17dc79caddcd19ccdd11dd7cf8b0210b581baf8fb1afd98e5bc864c8b2effc3c` |
| `FluentCal_0.3.27.0_x64.msix`（商店包） | `fb48b0ad3e20d358e4c645287d9d53a23252fa9600d0a120b4a1af2a8704946b` |
