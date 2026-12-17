# FluentCal 隐私政策 / Privacy Policy

生效日期 / Effective date: 2026-12-17

## 中文

FluentCal 桌面日历是钉在 Windows 桌面上的日历和甘特图工具。Microsoft Store 的发布者显示名称为“白描ice”，项目维护地址为 https://github.com/Lianzy-Baimiao/FluentCal 。

### 你的任务和设置

- FluentCal 不要求登录，不包含广告、用户行为分析或自动上传崩溃报告的服务。应用不向开发者发送你的任务、设置、使用记录或设备标识。
- 任务、分组、设置保存在本机的 `data.json`，每天自动备份一份到同一文件夹的 `backups`。独立安装版的文件夹是 `%APPDATA%\com.fluentcal.desktop`；Microsoft Store 版写在该应用包自己的数据目录里。你可以在“设置 › 数据”里把数据文件夹改到别的位置（例如 OneDrive 等同步盘），这时数据由该位置的服务按你的设置处理。
- 导出（JSON、CSV、ICS、甘特图图片）只写到你选择的文件。卸载独立安装版不会删除你的数据；Store 版卸载时 Windows 通常会删除该包的数据。

### Google 日历权限与数据保护

在 Windows 版主动选择 Google 日历自动上传时，FluentCal 请求 `calendar.app.created` 权限，用于在独立日历中维护你选定的日程。应用通过 HTTPS 直接与 Google Calendar API 通信。写入前会预览所选范围，更新和删除时会读取已关联日程的标识、版本和内容，避免覆盖其他改动。

FluentCal 使用 Windows DPAPI 在本机加密保存刷新令牌、日历及日程标识和同步记录，保留到你断开连接。若启用多机日历同步，还会向你指定的同步服务写入加密映射。请在每台已加入的电脑上断开连接，并按需清理共享记录、备份及服务商的历史版本。撤销 Google 访问权限会阻止后续访问，已写入的日程可在 Google 日历中删除。

FluentCal 仅将 Google 日历数据用于你选择的日历功能，不出售这些数据，不用于广告或训练通用 AI 模型。FluentCal 使用和向其他应用传输从 Google API 获得的信息时遵守 [Google API 服务用户数据政策](https://developers.google.com/terms/api-services-user-data-policy)，包括其中的有限使用要求。

### 会联网的功能

- **Google 日历导入和授权**。一次性导入只保存所选范围的本地 ICS 文件并打开 Google 导入网页，由你选择文件上传，不建立连接。支持自动同步的安装包使用 FluentCal 已登记的桌面 OAuth 配置和 Google 的 `calendar.app.created` 权限，只管理应用创建的日历，不访问 Gmail 邮件。用户只需在系统浏览器选择 Google 账号并同意授权，不需注册 Google Cloud 项目、创建客户端、下载 JSON 或填写密钥。Google 的测试、审核和账号开放限制可能影响自动同步；未开放时可使用一次性 ICS 导入。
- **Google 日历数据的使用和删除**。首次连接时，FluentCal 在 Google 账号中创建独立日历，仅为同步所选任务而读写关联日程。重新授权或加入共享时核对日历标识，更新或删除前读取关联日程以核对归属与版本。应用不会将这些数据用于广告或发送给开发者。主动开启多机日历同步时，加密的日程对应记录会保存到你选择的设备同步位置。授权信息保存在本机，直至你断开连接。你可以在[Google 账号的第三方连接](https://myaccount.google.com/connections)中撤销访问权限，并在 Google 日历中删除远端副本。
- **外部日历**（Windows，默认关闭）：仅上传和双向模式会将选中范围的任务标题、日期、时间以及你选用的备注和提醒直接发给目标日历服务。QQ 和其他 CalDAV 的仅下载、双向预览与同步会读取所选日历的日程和版本，不经开发者服务器。QQ 会读取日历目录中的名称和地址以核实目标；仅上传也会读取已关联日程以核验版本和写入结果。确认后下载的日程会作为任务进入数据文件、备份和已开启的设备同步等功能；新导入的任务带匿名来源标记，防止自动转发给其他外部日历。已同步给多个账号的原有本机任务仍按各自范围同步。Google 和 Microsoft 使用系统浏览器授权，临时回调仅监听本机；CalDAV 使用 HTTPS 和你提供的账号及授权码。Microsoft 的授权允许读写日历，QQ 授权码还可能适用于邮箱其他服务，请只使用可信的应用和服务。连接、授权信息、日程映射和上次同步基准由 Windows DPAPI 加密，保存在本机应用目录的 `external-calendars` 下，不进入任务备份或手机配对。断开会移除本机连接，但不会删除已导入的任务、远端日程或撤销服务商授权。请按需在服务商处撤销权限、删除副本。
- **法定节假日更新**（默认开启，可在“设置 › 常规”关闭）：从 fastly.jsdelivr.net 或 raw.githubusercontent.com 下载公开的节假日数据（NateScarlet/holiday-cn）。请求里没有你的任务或设置，但这些服务能看到你的 IP 地址和请求时间。
- **跨设备日历设置**。使用设备同步或共享数据文件夹时，服务类型、连接和共享通道随机编号、发起电脑名、分组范围、同步方向、间隔、备注与提醒开关、删除选项及单机模式的暂停状态会随任务数据保存、备份和同步。上传间隔也可单独保存在任务数据中。此配置不含邮箱账号、服务器地址、连接自定义名称、邮箱凭据和日程映射。断开原连接后，配置的删除会随设备同步传递，已有备份和云端版本历史可能保留旧配置。
- **多机日历同步（测试功能，默认关闭）**。按日历开启后，FluentCal 在你的设备同步位置单独保存一份 AES-256-GCM 加密文件。内容包括日历地址或标识、时区、同步选项、任务与日程标识对应关系、版本、时间、提醒、内容摘要和写入状态。文件中没有任务标题、备注原文、邮箱登录凭据或配对码。配对码是长期有效的解密密钥，随本机连接用 Windows DPAPI 保护。复制后请注意剪贴板历史与跨设备剪贴板。每台电脑分别授权，退出共享会移除本机连接。结束共享会将加密记录标记为关闭，云端文件和历史版本可能继续保留。普通任务同步的 JSON 文件仍为明文。
- **云同步**（默认关闭）：只有你在“设置 › 同步”里填写了自己的 WebDAV 网盘或 GitHub / Gitee 仓库后才会运行。任务数据在你的电脑和你选择的服务之间直接传输，不经过开发者；云端是 JSON 明文，由该服务本身的访问控制保护。密码和令牌保存在 Windows 凭据管理器中，不写进数据文件。
- **网页查看**（默认关闭）：“在浏览器中查看”在本机启动一个只监听 127.0.0.1 的只读网页。打开“允许局域网内的设备查看”后，同一网络中的设备凭访问码可以只读查看你的日历；访问码保存在凭据管理器中，可随时重置或关闭。
- **AI 助手接入（MCP）**（默认关闭）：在“设置 › AI 助手”里开启后，FluentCal 在本机启动一个只监听 127.0.0.1 的服务，这台电脑上持有访问令牌的 AI 助手可以读取你的任务（标题、备注、日期、分组），在“允许修改日历”开启时还可以添加、修改、完成和删除任务。FluentCal 自己不把这些内容发给任何人；AI 助手读到的内容由它的提供方按其隐私政策处理，通常会发送到该公司的服务器。访问令牌保存在凭据管理器中，可随时重新生成或关闭功能。这台电脑上以你的账户运行的程序都能读到该令牌，请只连接你信任的 AI 助手。
- **安卓扫码配对**（由你主动生成）：桌面临时启动局域网配对服务，将当前云同步配置及凭据通过 AES-GCM 加密交给扫描二维码的手机。二维码携带解密密钥，有效 5 分钟，获取一次即失效；取消、刷新或离开同步页会撤销。配对信息不上传开发者服务器，不写入任务数据或日志。请只让自己的设备扫描。
- **Android 客户端**：任务与设置保存在应用私有存储，云同步凭据用 Android Keystore 加密，保存在不参与系统备份的目录中。手机直接连接你选择的云服务；相机权限仅用于扫码，不保存或上传扫码照片。导出文件由你通过系统分享面板选择接收位置或应用；卸载通常会删除本机应用数据。
- **检查更新**：桌面通过 Microsoft Store 查询更新；安卓向 GitHub 查询本项目的公开发布信息。查询不包含任务或云同步凭据，服务商可看到请求的 IP 地址和时间。下载移动端或更新会打开 GitHub 发布页。
- 你主动点击的链接（项目主页、帮助文档等）由浏览器和对应网站按各自的隐私政策处理。

### 系统功能

提醒使用 Windows 通知。开机启动使用 Windows 的启动项（Store 版使用应用的启动任务），可在设置中关闭。Microsoft Store 的账号、分发、更新和诊断由微软按其隐私声明处理，FluentCal 不控制这些服务。

### 联系与变更

隐私问题可通过 https://github.com/Lianzy-Baimiao/FluentCal/issues 联系维护者。GitHub issue 是公开的，请勿提交密码、令牌或不愿公开的任务内容。如今后数据处理方式发生变化，本政策和生效日期会同步更新。

## English

FluentCal is a calendar and Gantt chart that sits on the Windows desktop. Its Microsoft Store publisher display name is 白描ice. The project is maintained at https://github.com/Lianzy-Baimiao/FluentCal .

### Your tasks and settings

FluentCal requires no account and includes no advertising, usage analytics or automatic crash-report upload. The application does not send your tasks, settings, usage history or device identifiers to the developer.

Tasks, groups and settings are stored on this PC in `data.json`, with a daily backup in the `backups` folder beside it. The standalone installer uses `%APPDATA%\com.fluentcal.desktop`; the Microsoft Store edition writes to its package's own data folder. In Settings › Data you can move the data folder elsewhere (for example a OneDrive folder); the service behind that folder then handles the data according to your settings. Exports (JSON, CSV, ICS, Gantt images) are written only to files you choose. Uninstalling the standalone edition keeps your data; uninstalling the Store edition normally removes the package's data.

### Google Calendar access and data protection

When you enable automatic uploads to Google Calendar on Windows, FluentCal requests the `calendar.app.created` scope to manage the events you select in a separate calendar. It connects directly to the Google Calendar API over HTTPS. It previews the selected scope before upload and reads linked event identifiers, versions and content before updates or deletions to avoid overwriting changes.

FluentCal encrypts refresh tokens, calendar and event IDs and sync records locally with Windows DPAPI until you disconnect. Optional multi-PC sync also stores encrypted mappings with the sync provider you choose. To remove this data, disconnect on each participating PC and remove shared records, backups and provider version history as needed. Revoking Google access prevents future access. You can delete existing events in Google Calendar.

FluentCal uses Google Calendar data only for the calendar features you select. It does not sell this data or use it for advertising or training general-purpose AI models. FluentCal's use and transfer of information received from Google APIs to any other app adheres to the [Google API Services User Data Policy](https://developers.google.com/terms/api-services-user-data-policy), including the Limited Use requirements.

### Features that use the network

- **Google Calendar import and authorization**. One-time import saves an ICS file for the selected scope and opens Google's import page. You choose whether to upload the file. No connection is created. Installers that support automatic sync use the project's registered desktop OAuth client with the `calendar.app.created` scope. The app manages only calendars it creates and does not read Gmail messages. Users select their Google account and approve the requested access in the system browser; they do not need to create a Google Cloud project, client, or JSON file, or enter a secret. Google's testing, review, and account-access requirements may affect automatic sync availability; one-time ICS import remains available when an account is not enabled.
- **Use and deletion of Google Calendar data**. On first connection, FluentCal creates a separate calendar in your Google account. It reads and writes linked events only to sync the tasks you select. It checks the calendar ID when you reauthorize or join a shared calendar and reads linked events to check ownership and version before updating or deleting them. FluentCal does not use Google Calendar data for advertising or send it to the developer. If you enable multi-PC calendar sync, encrypted event mappings are saved in the device sync location you choose. Credentials stay on your PC until you disconnect. You can revoke access in [Google Account connections](https://myaccount.google.com/connections) and delete remote copies in Google Calendar.
- **External calendars** (Windows, off by default): upload and two-way modes send task titles, dates, times and optional notes and reminders in your chosen scope directly to the calendar service. Download and two-way previews and sync read events and versions from the selected QQ or other CalDAV calendar. QQ checks calendar names and addresses to verify the destination. Even in upload-only mode it reads linked events to check versions and confirm writes. No developer server is involved. Confirmed downloads become tasks in your data file, backups and enabled features such as device sync. Imported tasks carry a pseudonymous source marker to avoid forwarding them to other external calendars. Existing tasks shared across accounts still follow each connection's scope. Google and Microsoft authorization uses the system browser with a temporary loopback-only callback. CalDAV uses HTTPS with your username and app password. Microsoft permissions allow calendar read/write access, and QQ authorization codes can grant access to other mail services. Use only trusted apps and providers. Windows DPAPI encrypts connection details, credentials, mappings and sync baselines under `external-calendars` in the local application directory, outside task backups and phone pairing. Disconnecting removes the local connection, not imported tasks, remote events or provider grants. Remove copies or revoke access at the provider if needed.
- **Public holiday updates** (on by default; Settings › General): public holiday data (NateScarlet/holiday-cn) is downloaded from fastly.jsdelivr.net or raw.githubusercontent.com. The requests contain none of your tasks or settings, but those services can see your IP address and the time of the request.
- **Calendar settings across devices**. With device sync or a shared data folder, task data and backups include the service type, random connection and sharing IDs, originating PC name, group scope, sync direction, intervals, notes and reminder preferences, deletion preferences and pause state for single-PC connections. The upload interval can also be stored separately in task data. These settings exclude email addresses, server URLs, custom connection labels, credentials and event mappings. Disconnecting the original connection removes the shared settings on the next sync. Older backups and cloud version history may retain them.
- **Multi-PC calendar sync (Beta, off by default)**. Enabling this option for a calendar saves a separate AES-256-GCM encrypted file in your device sync location. It contains the calendar URL or ID, time zone, sync options, task-to-event mappings, versions, times, reminders, content hashes and write status. It excludes task titles, note text, login credentials and the pairing code. The pairing code is a long-lived decryption key protected locally with Windows DPAPI. When copying it, be mindful of clipboard history and clipboard sync. Each PC authorizes separately. Leaving removes that PC's connection. Ending sharing marks the encrypted record as closed. Cloud files and earlier versions may remain. The standard task sync JSON file remains unencrypted.
- **Cloud sync** (off by default): runs only after you enter your own WebDAV storage or GitHub / Gitee repository in Settings › Sync. Your data travels directly between your PC and the service you chose, never through the developer. The cloud copy is plain JSON, protected by that service's access control. Passwords and tokens are kept in Windows Credential Manager, not in the data file.
- **Web view** (off by default): "View in browser" starts a read-only page that listens on 127.0.0.1 only. If you turn on "Allow devices on the local network", devices on the same network can view your calendar read-only with an access code; the code is kept in Credential Manager and can be reset or turned off at any time.
- **AI assistants (MCP)** (off by default): when you turn it on in Settings › AI assistants, FluentCal starts a service that listens on 127.0.0.1 only. AI assistants on this PC that hold the access token can read your tasks (titles, notes, dates, groups) and, while "Allow changes to the calendar" is on, add, change, complete and delete tasks. FluentCal itself sends this content to nobody; what an assistant reads is handled by its provider under that provider's privacy policy and is normally sent to that company's servers. The access token is kept in Credential Manager and can be regenerated, or the feature turned off, at any time. Programs running under your Windows account on this PC can read that token: connect only assistants you trust.
- **Android QR pairing** (started by you): the desktop temporarily serves the selected cloud configuration and credentials over the local network, encrypted with AES-GCM for the phone that scans the code. The code contains the decryption key and expires after five minutes or one retrieval. Canceling, refreshing or leaving the Sync page revokes it. Pairing data is not sent to the developer or written to task data or logs. Only let your own devices scan the code.
- **Android client**: tasks and settings are kept in private app storage. Cloud credentials are encrypted with Android Keystore and stored outside system backups. The phone connects directly to your chosen cloud service. Camera access is used only to scan codes; camera images are not saved or uploaded. You choose where to send exported files through the system share sheet. Uninstalling normally deletes local app data.
- **Update checks**: the desktop queries Microsoft Store; Android queries this project's public releases on GitHub. Requests contain no tasks or cloud credentials, but the service can see the request IP address and time. Downloading the mobile app or an update opens the GitHub release page.
- Links you choose to open (project page, help pages) are handled by your browser and those sites under their own policies.

### System features

Reminders use Windows notifications. Start with Windows uses a Windows startup entry (the app's startup task in the Store edition) and can be turned off in Settings. Microsoft handles Store accounts, distribution, updates and diagnostics under its own privacy statement; FluentCal does not control these services.

### Contact and changes

Contact the maintainer through https://github.com/Lianzy-Baimiao/FluentCal/issues . Issues are public: do not post passwords, tokens or task content you don't want to share. This policy and its effective date will be updated if data handling changes.
