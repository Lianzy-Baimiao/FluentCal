# FluentCal 0.3.42 — 任务标题智能换行与分组设置优化

作者：lianzy

- **长标题自动换行**。月视图和多周视图会根据日期格宽度、字号和剩余高度，让长标题最多显示两行，保留原先可见的任务数量。悬停可查看完整标题，也可在「设置 → 日历 → 任务标题显示」切回单行。
- **按分组显示倒计时**。在「设置 → 分组」的名称后勾选「计入桌面倒计时」，即可将该组任务纳入倒计时。「未分组」也可以单独选择。已手工标记的任务不会重复显示。
- **分组设置布局修复**。名称、倒计时选项和任务数放在第一行，颜色与删除按钮放在第二行。使用自定义颜色时输入框不再错位。长名称悬停可查看全文，改名时按 Enter 保存、Esc 取消。
- **开机启动修复**。登录 Windows 时直接显示桌面日历，重复的开机启动请求不再弹出设置窗口。手动再次启动仍可打开设置。

## Windows 下载

- [覆盖安装包（推荐）](https://github.com/Lianzy-Baimiao/FluentCal/releases/download/v0.3.42/FluentCal_0.3.42_x64-setup.exe) 包含 Google 日历和 Outlook 的桌面登录配置，覆盖安装会保留原有数据。
- [独立 EXE](https://github.com/Lianzy-Baimiao/FluentCal/releases/download/v0.3.42/FluentCal-Desktop-0.3.42.exe) 单独运行时不含 Google 登录配置。需要 Google 日历自动上传时，请使用安装包或商店版。

适用于 Windows 10 1809 及以上版本的 x64 电脑。微软商店包版本为 `0.3.42.0`。本次未更新 Android 客户端。

| 文件 | SHA-256 |
|---|---|
| `FluentCal_0.3.42_x64-setup.exe` | `a48c3530285f9d4fd5cd3a444bb1e80f18f36adc3c32514c2a3a7b238662bd53` |
| `FluentCal-Desktop-0.3.42.exe` | `8cc111f95b4d4dacf5746078a9da5616bb8e9b3b9651d5f9fa3b33f2ca43b153` |
| `FluentCal_0.3.42.0_x64.msix`（商店送审包） | `ad9bd5461c2e941550e9d04f07ecdab6de6a9c3be012792ec73bbeb510fc9631` |
