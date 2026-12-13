# FluentCal 日程同步到邮箱日历的方案调研

2026-12-12 调研，2026-12-13 补充 · 调研基线 Windows 0.3.27 · `main` 的 `d9bc43b`

本文保留实施前的调研结论。Windows 0.3.31 的 Gmail 免配置导入、自动同步向导、QQ 专用日历核验及双向同步步骤见[外部日历使用说明](EXTERNAL-CALENDARS.md)。

## 结论和选择

建议先让 **FluentCal 单向更新用户的 Google 日历和 Outlook 日历**，同时用测试账号验证个人 QQ 邮箱的 CalDAV 写入和跨端显示。用户在 FluentCal 把周三的任务拖到周五，手机日历里原来的那一条应随之移动。用户在 FluentCal 删除任务，对应事件也应消失。邮箱里原有的约会保持不变。手机上改期再传回 FluentCal 属于双向同步，需要另行设计冲突处理。

这条路线可以保留项目现有的离线使用方式。开发者负责注册 Google 和 Microsoft 应用，用户在系统浏览器中授权。电脑关机时，已经传到云端的日程仍能在手机上查看。其他设备对 FluentCal 任务的修改，要等负责发布的电脑重新运行、取得最新任务并联网后才会传到邮箱日历。

| 需求 | 方案 | 本地修改后 | 准备和限制 |
|---|---|---|---|
| 现在就拷贝一份 | 导出 `.ics`，在目标日历导入 | 不再更新 | 现有功能。Google、Outlook 和 Mac 日历有导入入口，建议导入新建的空日历，方便整体移除 |
| 看公开排期或节假日 | 订阅一个持续更新的 `.ics` 网址 | 服务商按自己的时间表刷新 | 需在线托管，已知支持 Google、Outlook 和 Apple。刷新可能很慢，链接不适合默认承载私人备注 |
| 私人日程随本地编辑更新 | Google Calendar API、Microsoft Graph | FluentCal 运行且联网时主动增改删 | 桌面端可直连，开发者需注册应用，用户在各家授权。优先推荐 |
| 对接 QQ 邮箱或其他日历服务器 | 标准 CalDAV | 按事件读写，取决于服务实际权限 | 已确认 QQ 公布了服务入口，个人账号的写入与跨端显示尚待验证。可用 Nextcloud 校验通用实现 |
| 只需在收件箱接收安排 | 分享一份日程、邮件邀请或摘要 | 附件和摘要不会自行变化，邀请的更新依赖收件端处理 | 适合单个会议或每日清单，无法保证整本日历自动同步 |

下文区分官方资料、仓库中已实现的行为和开发建议。此次没有登录邮箱、创建云日历、上传日程或实测各客户端的刷新时间。

## 今天能用什么

1. 打开 Windows 版 **设置 → 数据 → 导出 → 日历文件（ICS）**。Android 版也能通过分享面板导出。入口见 [Windows 设置](../native/app/ui/settings_data.slint#L107) 和 [Android 说明](ANDROID.md#L33)。
2. 在电脑上打开 Google 日历的“设置 → 导入和导出”，或 Outlook 网页版的“添加日历 → 从文件上传”。选择 `.ics` 和目标日历。两家的官方操作说明见各自章节。
3. 上传前检查内容。当前 Windows 导出会遍历全部任务，跳过不定日待办，**包括已完成的有日期任务、非空备注和分组名**。界面上只看某个分组不会缩小导出范围。当前文件未写入 `VALARM`，不能依靠导入还原 FluentCal 的提醒。[导出命令](../native/app/src/windows/settings/commands.rs#L73) · [事件内容](../native/core/src/export.rs#L132) · [筛选与重复规则](../native/core/src/export.rs#L165)

## 个人 QQ 邮箱

**已确认 QQ 邮箱公布了 CalDAV 服务入口。** 这条路线值得优先做小范围验证。能否向普通个人账号写入、能否建独立日历、写入后在哪些客户端显示，还没有通过账号实测。

| 核对项 | 证据和结论 |
|---|---|
| 腾讯帮助 | [授权码说明](https://help.mail.qq.com/detail/106/985)明确列出 CalDAV。[服务开通指南](https://help.mail.qq.com/detail/108/1087)只列了 `POP3/IMAP/SMTP/Exchange/CardDAV`，其中 [CardDAV 用于通讯录](https://service.mail.qq.com/detail/126/103)。开关名称无法证明具体日历权限。 |
| 公开的服务地址 | 按 [RFC 6764 §6](https://www.rfc-editor.org/rfc/rfc6764.html#section-6) 从邮箱域名查询。系统 DNS 与 [QQ 域名的 SRV 记录](https://dns.google/resolve?name=_caldavs._tcp.qq.com&type=SRV)均指向 `dav.qq.com:443`。[Foxmail 邮箱域名的 SRV 记录](https://dns.google/resolve?name=_caldavs._tcp.foxmail.com&type=SRV)也指向该服务，需要单独验收。 |
| 未登录检查 | QQ 域名没有返回指定路径的 [TXT 记录](https://dns.google/resolve?name=_caldavs._tcp.qq.com&type=TXT)。访问[标准发现入口](https://dav.qq.com/.well-known/caldav)收到 `301`，跳转至 `https://dav.qq.com/calendar/`，随后收到 [HTTP 401](https://www.rfc-editor.org/rfc/rfc9110.html#section-15.5.2) 和 Basic 认证要求。检查到此为止。这个地址是服务入口，账号中每个日历的实际路径需授权后获取。 |
| 其他入口 | 腾讯帮助检索 [ICS](https://help.mail.qq.com/detail?search=ICS) 和 [iCalendar](https://help.mail.qq.com/detail?search=iCalendar) 未找到个人邮箱导入或订阅的说明。能否使用这两种方式仍需核对客户端。 |

**优先验证三件事**

1. 用个人测试账号按[腾讯第三方登录指南](https://help.mail.qq.com/detail/108/1088)在本机输入授权码，全程使用 HTTPS。授权码适用于多项服务，应明示可能涉及邮件访问。按 [CalDAV 规范](https://www.rfc-editor.org/rfc/rfc4791.html#section-6.2.1)获取账号的日历列表，查看有无可写日历、能否创建专用日历，避免默认写入主日历。
2. 用无参与人的虚构事件验证新建、改期、不重复创建、删除。分别在网页端和手机端核对结果，辨别只保存在手机的事件与写到 QQ 账号的事件。另查 `.ics` 导入和订阅网址的实际菜单，若有订阅入口再测刷新延迟。
3. 如果仅有本机显示或邀请能力，就按实际能力命名。[QQ 邮箱客户端历史更新记录](https://app.mail.qq.com/)提过同步手机系统日历和分享日程邀请，当前版本的方向、跨设备效果仍待测。[企业微信日程接口](https://developer.work.weixin.qq.com/document/path/93648)针对企业应用，不能据此推断个人 QQ 邮箱可用。

如果用户只想沿用 `@qq.com` 登录地址，[Google 允许使用已有非 Gmail 邮箱注册账号](https://support.google.com/accounts/answer/27441?hl=zh-Hans)。走这条路时日程保存在 Google 日历，QQ 邮箱日历并不会因此得到一份副本。

## Google 日历（个人 Gmail / Google Workspace）

| 方式 | 用户如何添加 | 本地改期或删除后 |
|---|---|---|
| 导入文件 | 电脑端 Google 日历 → 设置 → 导入和导出，选择 `.ics` 和目标日历。单文件不超过 1 MB。来宾和会议信息不会导入。 | 导入后得到一次性副本，后续修改不会自动更新。适合迁移。[导入说明](https://support.google.com/calendar/answer/37118?hl=en) · [文件限制](https://support.google.com/calendar/answer/45654?hl=zh-Hans) |
| 订阅网址 | 电脑端“其他日历”旁的 `+` → 通过网址添加，填入已发布的日历网址。官方明确限定为公开日历。 | 用于单向查看，不会把云端编辑写回 FluentCal。该帮助页未给出固定刷新间隔，不能承诺几分钟或几小时内更新。[通过网址添加](https://support.google.com/calendar/answer/37100?hl=zh-Hans) |
| 直接写入 | 用户在系统浏览器授权，FluentCal 在其账号下创建独立的辅助日历。 | 本地保存后可主动调用接口新建、改期、删除。手机端显示时间还取决于客户端刷新。[创建辅助日历](https://developers.google.com/workspace/calendar/api/v3/reference/calendars/insert) · [新增](https://developers.google.com/workspace/calendar/api/v3/reference/events/insert) · [修改](https://developers.google.com/workspace/calendar/api/v3/reference/events/patch) · [删除](https://developers.google.com/workspace/calendar/api/v3/reference/events/delete) |

**建议先写入名为 FluentCal 的专用日历。** 只申请 `https://www.googleapis.com/auth/calendar.app.created` 即可创建辅助日历，读写范围限于此应用创建的日历。若用户明确要写入自己已有的日历，再评估更宽的 `calendar.events.owned`。不需要读取 Gmail 邮件。[权限对照](https://developers.google.com/workspace/calendar/api/auth)

按 [Google 官方接口定义](https://www.googleapis.com/discovery/v1/apis/calendar/v3/rest)，这个最小授权**不能调用** [`CalendarList.list`](https://developers.google.com/workspace/calendar/api/v3/reference/calendarList/list)。因此创建成功后要按账号持久保存 `calendarId`。换机或重装时先尝试恢复并[核验已有 ID](https://developers.google.com/workspace/calendar/api/v3/reference/calendars/get)，丢失时让用户确认后再新建，避免多个同名日历。为防止网络超时重试产生重复事件，可在创建时指定符合 Google 格式的稳定事件 `id`，并与 `iCalUID` 分开记录。[自定义事件 ID](https://developers.google.com/workspace/calendar/api/guides/create-events) · [字段和格式](https://developers.google.com/workspace/calendar/api/v3/reference/events)

开发者注册 Desktop app 客户端，使用系统浏览器、授权码和 PKCE，通过本机回环地址接收一次性回调。桌面应用属于公开客户端，不能依靠随包分发的密钥保密。可用刷新令牌续期。外部应用处于 `Testing` 状态且请求日历权限时，刷新令牌 7 天过期，测试配置不适合长期分发。[桌面授权](https://developers.google.com/identity/protocols/oauth2/native-app) · [刷新令牌失效条件](https://developers.google.com/identity/protocols/oauth2#expiration)

发布前在 Google Cloud 控制台核对最终申请的范围类别。若仅申请非敏感范围，应用验证通常可选，展示品牌另有要求。若涉及敏感范围且不适用豁免，需准备主页、隐私政策、用途说明和演示视频。Workspace 管理员还可限制第三方应用访问日历。[验证规则](https://support.google.com/cloud/answer/13463073?hl=en) · [敏感范围审核](https://developers.google.com/identity/protocols/oauth2/production-readiness/sensitive-scope-verification) · [组织策略](https://support.google.com/a/answer/7281227?hl=en)

若以后做双向同步，每个日历首次用 `events.list` 拉取并翻完所有页，保存末页 `nextSyncToken`。下次传 `syncToken` 取变化（含删除）。增量请求不能同时带 `timeMin`、`timeMax` 等过滤条件。令牌失效返回 `410 Gone` 时重建远端缓存，保留本地原始任务。更新时可用 `ETag` 和 `If-Match` 发现并发修改，遇到 `412` 重读并处理冲突。[增量流程](https://developers.google.com/workspace/calendar/api/guides/sync) · [参数限制](https://developers.google.com/workspace/calendar/api/v3/reference/events/list) · [版本检查](https://developers.google.com/workspace/calendar/api/guides/version-resources) · [错误处理](https://developers.google.com/workspace/calendar/api/guides/errors)

## Outlook.com 个人账号 / Microsoft 365 工作或学校账号

Microsoft Graph 可操作 Outlook.com 个人日历和组织的 Exchange Online 日历。如果用户在 Outlook 客户端里收取 QQ 邮件，仍要根据日历实际存放的服务选择接口。[Outlook 日历 API 范围](https://learn.microsoft.com/en-us/graph/outlook-calendar-concept-overview)

| 方式 | 用户如何添加 | 本地改期或删除后 |
|---|---|---|
| 导入文件 | 网页端“添加日历”→ 从文件上传 `.ics`，选择目标日历。 | 一次性快照，导入的事件不会自动更新。[微软导入与订阅说明](https://support.microsoft.com/zh-cn/outlook/import-or-subscribe-to-a-calendar-in-outlook-com-or-outlook-on-the-web) |
| 订阅网址 | “添加日历”→ 从 Web 订阅，填入在线 iCal 地址。 | 单向自动刷新。微软给出的参考频率是 Outlook.com 约每 3 小时、组织网页版约每 6 小时，**两者都可能超过 24 小时**。[同页两个账号分节](https://support.microsoft.com/en-us/outlook/import-or-subscribe-to-a-calendar-in-outlook-com-or-outlook-on-the-web) |
| 直接写入 | 登录微软账号并授权，应用用 Graph `POST /me/calendars` 建专用日历。 | 在 `/me/calendars/{id}/events` 下创建事件，按事件 ID 修改或删除。[建日历](https://learn.microsoft.com/en-us/graph/api/user-post-calendars?view=graph-rest-1.0) · [新增](https://learn.microsoft.com/en-us/graph/api/calendar-post-events?view=graph-rest-1.0) · [修改](https://learn.microsoft.com/en-us/graph/api/event-update?view=graph-rest-1.0) · [删除](https://learn.microsoft.com/en-us/graph/api/event-delete?view=graph-rest-1.0) |

**授权覆盖用户的多个日历。** 个人和工作或学校账号都支持委派权限 `Calendars.ReadWrite`，足以创建日历并读写、删除用户日历中的事件。FluentCal 需自行限制操作范围，只处理已绑定的专用日历和事件 ID。无需读邮件、共享日历或全组织应用权限。创建事件可用同一个 `transactionId` 重试，成功后另存服务端事件 ID。建议只创建无参会人的个人事件。删除组织者日历中的会议会给参会人发取消通知。[权限表](https://learn.microsoft.com/en-us/graph/permissions-reference#calendarsreadwrite) · [事件字段](https://learn.microsoft.com/en-us/graph/api/resources/event?view=graph-rest-1.0) · [删除的通知行为](https://learn.microsoft.com/en-us/graph/api/event-delete?view=graph-rest-1.0)

在 Microsoft Entra 中选择同时支持“任何组织目录中的账号和个人 Microsoft 账号”，按桌面公开客户端注册。可用系统浏览器、授权码、PKCE 和 `http://localhost` 回调。直接使用 v2.0 协议要请求 `offline_access` 才能获得刷新令牌。委派 `Calendars.ReadWrite` 本身不强制管理员同意，但组织可限制用户自行同意，未验证发布者的多租户应用尤其可能被拦截。企业租户需单独验收。[账号类型](https://learn.microsoft.com/en-us/entra/identity-platform/howto-modify-supported-accounts) · [桌面配置](https://learn.microsoft.com/en-us/entra/identity-platform/scenario-desktop-app-configuration) · [授权码流程](https://learn.microsoft.com/en-us/entra/identity-platform/v2-oauth2-auth-code-flow) · [组织同意策略](https://learn.microsoft.com/en-us/entra/identity/enterprise-apps/configure-user-consent) · [发布者验证](https://learn.microsoft.com/en-us/entra/identity-platform/publisher-verification-overview)

以后若允许云端反向修改，可用 Graph v1.0 的 `calendarView/delta` 按日历和固定起止时间跟踪。按原样访问 `@odata.nextLink` 翻页，整轮完成后保存完整 `@odata.deltaLink`。更换时间窗或发生 `410 Gone` 等同步状态重置时，需要重新获取窗口内的事件。不限定时间范围的事件增量仍属 beta。`@removed` 也可能包含窗口外发生变化的事件，不能直接据此删除本地任务。[日历增量指南](https://learn.microsoft.com/en-us/graph/delta-query-events) · [delta 接口](https://learn.microsoft.com/en-us/graph/api/event-delta?view=graph-rest-1.0) · [失效处理](https://learn.microsoft.com/en-us/graph/delta-query-overview)

**专用日历要单独验收。** 增量指南提及指定日历，但 v1.0 的 `event: delta` 路由表只明确列出默认视图。接入前要用实际的非默认日历验证增量可用性，不把 `/me/calendarView/delta` 当作覆盖全部日历。若不支持，可在限定时间窗内用明确支持的 [`/me/calendars/{id}/calendarView`](https://learn.microsoft.com/en-us/graph/api/calendar-list-calendarview?view=graph-rest-1.0) 分页读取并比对。这个不确定性不影响单向主动写入。

## 两种直连方式是否需要自建服务器

**单向写入不需要自建服务器。** 按两家的桌面授权和写入接口，应用可在本机完成授权并直接访问云端。建议在本地保存待发送的变更，启动、恢复联网或手动同步时补发。以后做双向也可在运行时定期拉取增量。若希望由平台主动发来变更通知，两家的 Webhook 都需要服务商可访问的 HTTPS 接收端。本机登录回调只在用户授权期间临时开启。[Google 推送通知](https://developers.google.com/workspace/calendar/api/guides/push) · [Microsoft Graph Webhook](https://learn.microsoft.com/en-us/graph/change-notifications-delivery-webhooks)

**网址订阅需要在线托管。** 日历服务必须能持续访问最新的 `.ics` 文件，可以使用现有托管服务。仅在电脑上保存文件不够。即使地址很难猜，也应按“拿到链接就可能看到内容”评估泄露风险，不建议默认公开私人日程。

## 其他邮箱与日历

| 服务 | 可行入口 | 当前建议 |
|---|---|---|
| Apple 日历 / iCloud | Mac 可导入 ICS。iCloud 和 iPhone 可订阅 ICS 网址，订阅内容只读。 | 现有文件可供 Mac 导入。后续再验证 iCloud 授权及 CalDAV 行为。[Mac 导入](https://support.apple.com/zh-cn/guide/calendar/icl1023/mac) · [iCloud 订阅](https://support.apple.com/zh-cn/102301) · [iPhone 订阅日历](https://support.apple.com/zh-cn/guide/iphone/iph3d1110d4/ios) |
| Nextcloud | 支持 ICS 导入、订阅及 CalDAV 同步。 | 作为标准 CalDAV 互通测试服务器，适合验证建日历、事件读写和删除。[日历用户手册](https://docs.nextcloud.com/server/latest/user_manual/en/groupware/calendar.html) · [CalDAV 同步说明](https://docs.nextcloud.com/server/latest/user_manual/en/groupware/sync_windows10.html) |
| 网易 163 / 126 | 网易公告称旧版日程管理于 2023-05-31 下线，第三方授权说明仍提到日历。[163](https://dns.google/resolve?name=_caldavs._tcp.163.com&type=SRV) 和 [126](https://dns.google/resolve?name=_caldavs._tcp.126.com&type=SRV) 可查到 CalDAV 服务记录。 | 日历写入权限和跨设备显示仍待测试。[网易日程下线公告](https://help.mail.163.com/faqDetail.do?code=d7a5dc8471cd0c0e8b4b8f4f8e49998b374173cfe9171305fa1ce630d7f67ac2f19b1b7535ba21f7) · [第三方授权说明](https://help.mail.163.com/faqDetail.do?code=d7a5dc8471cd0c0e8b4b8f4f8e49998b374173cfe9171305fa1ce630d7f67ac2f663ae293af9b82e) |

标准 [CalDAV](https://www.rfc-editor.org/rfc/rfc4791.html) 可以接入不同厂商日历，各家仍有授权和功能差异。Google 的 CalDAV 服务要求 OAuth，且不支持 `MKCALENDAR` 建日历。这也是建议 Google 优先用自家 API 的原因。[Google CalDAV 限制](https://developers.google.com/workspace/calendar/caldav/v2/guide?hl=zh-cn)

Android 版可以单独提供“添加到手机日历”。[Android Calendar Provider](https://developer.android.google.cn/identity/providers/calendar-provider?hl=zh-cn) 支持通过 Intent 让用户确认单条事件，直接读写则需申请相应日历权限。[当前应用清单](../android/app/src/main/AndroidManifest.xml#L49)未声明日历权限。手机端事件能否上传到邮箱取决于所选日历的账号和同步适配器。

如果目标是收件箱，可以发送每日摘要、`.ics` 附件或日程邀请。会议邀请可通过 [iMIP](https://www.rfc-editor.org/rfc/rfc6047.html) 传递 [iTIP](https://www.rfc-editor.org/rfc/rfc5546.html) 定义的更新和取消信息。收件端可能要求用户接受邀请，给大量私人任务逐条发信也会干扰收件箱。

## 面向 FluentCal 的建议

建议新增默认关闭的“外部日历”设置，与现有云同步并存。[现有云同步](../需求文档.md#L179)让多台设备共享 FluentCal 数据，外部日历只把选定任务发布到用户指定的日历。[原需求](../需求文档.md#L487)将双向同步列在范围外。若要支持手机日历改期后回写，需要单独确定如何处理两端同时编辑、删除和重复任务例外。

### 接入顺序与用户体验

1. 先用一个个人 QQ 测试账号验证上文三项能力。同时在 Google 和 Microsoft 各验证一条虚构日程从创建到删除的全过程。QQ 若不能创建独立日历，只有用户明确选择可写日历后才允许发布。
2. Windows 首版优先完成 Google 和 Outlook 单向更新。用户点击“连接账号”，在系统浏览器授权，选择分组并预览将上传、跳过的任务及字段。确认后向各账号的 FluentCal 专用日历发布。QQ 通过验证后再开放对应选项。
3. 日常编辑后自动更新。提供“立即同步”，逐个账号显示上次成功时间、待发送数量和失败原因。离线时照常编辑，恢复联网后只发送最新结果。某个账号授权失效时暂停该账号，其余账号继续。
4. 只更新和删除应用创建且有映射的事件。远端事件被改动、转为会议或被手工移除时，发现冲突就暂停该条并提示用户。缩小同步范围、恢复备份或批量删除前预览受影响的事件。断开连接默认保留已发布日程，另提供显式清理选项。

**建议第一版只指定一台 Windows 电脑发布。** 其他设备可以继续通过原有云同步编辑任务。多台设备独立授权并各自建日历，可能产生多份副本。仅凭本机记录无法可靠识别其他电脑的绑定，首次连接时应说明这一点。换机时先暂停旧设备并恢复映射，找不到映射时由用户确认如何处理原有日历。

### 任务如何变成日历事件

| FluentCal 中的任务 | 建议发布方式 |
|---|---|
| 全天或多日 | [任务模型](../native/core/src/model.rs#L63)的结束日包含在内。按 [iCalendar 的约定](https://www.rfc-editor.org/rfc/rfc5545.html#section-3.6.1)，1 日至 3 日的全天任务结束边界应写成 4 日零点，显示占 3 天。 |
| 指定时间 | 本地只保存一个 `HH:mm`。现有 [ICS 生成逻辑](../native/core/src/export.rs#L132)对同日定时任务给出 1 小时的时长，未指定时区。建议首次连接时确认时区和默认时长，跨日任务在预览中显示实际起止时间。[Graph 时区字段](https://learn.microsoft.com/en-us/graph/api/resources/datetimetimezone?view=graph-rest-1.0) |
| 常见重复 | 每天、每周、周一至周五等可参考现有 [RRULE 生成](../native/core/src/export.rs#L81)及 `EXDATE`。Graph 使用[结构化重复规则](https://learn.microsoft.com/en-us/graph/api/resources/recurrencepattern?view=graph-rest-1.0)，需分别映射。月末、闰年和单次排除要逐项比对。 |
| 农历生日、法定工作日、艾宾浩斯复习 | [Windows 导出](../native/core/src/export.rs#L183)会在过去 366 天至未来 732 天间展开，每个任务最多 800 条。长期发布应复用[发生日期计算](../native/core/src/recur.rs#L163)，定期补齐未来日期，节假日调整后重算。达到上限时提示并分批处理，不能将移出时间窗视为用户删除。 |
| 不定日、完成状态、甘特图字段 | 跳过无固定日期的任务和示例数据。完成任务保留已发布日程，完成某次重复与删除某次分开处理。进度、依赖、分组名默认留在本地。只发布标题和起止时间，备注及提醒由用户单独选择。 |

### 接入现有代码

- [现有 WebDAV、GitHub、Gitee 接口](../native/core/src/cloud/mod.rs#L95)读写[整份 `fluentcal-data.json`](../native/core/src/cloud/mod.rs#L20)。CalDAV 需要按[日历对象](https://www.rfc-editor.org/rfc/rfc4791.html#section-5.3.2)分别处理创建、更新和删除。后续如需拉取变更，先确认服务端支持 [`sync-collection`](https://www.rfc-editor.org/rfc/rfc6578.html#section-3.2)。[本机和局域网网页](../native/core/src/web.rs#L1)只提供本地只读查看，无法直接供云端订阅。
- 在 [Windows 启动入口](../native/app/src/startup.rs#L103)单独启动外部日历服务，通过 [Store 监听](../native/core/src/store.rs#L178)接收 [Changed 和 Reload](../native/core/src/store.rs#L22)。本地编辑、手机变更合并、导入和恢复后，都按最新快照计算差异。沿用现有[合并连续修改与失败重试的思路](../native/core/src/cloud/service.rs#L166)，网络请求放在后台进行。
- 每个服务、账号和目标日历独立保存对照表。单个事件和原生重复系列以任务 ID 为键，逐次展开的事件再加原发生日。记录远端事件 ID 或 CalDAV `href`、远端版本、已发布内容摘要及待完成操作。首次发送前保存创建标识，超时后先核对远端。单次任务改期沿用同一映射，不按标题或新日期匹配。
- [现有凭据封装](../native/core/src/cloud/secrets.rs#L30)对单值限制为 2048 字节。单独分配凭据名称，验证实际令牌长度和续期，避免写入任务数据、导出文件、日志或配对二维码。发布前更新[隐私说明](PRIVACY.md#L13)，写明接收方、上传字段、权限范围、授权撤销办法和断开后的保留规则。
- 项目[曾因用户需自行创建 OAuth 客户端而取消 Google Drive 接入](../需求文档.md#L186)。建议由发布者注册桌面应用并完成所需审核，用户只需登录授权。若暂缓注册，保留现有 ICS 导出并优先补充分组、日期和备注筛选。这也方便控制 Google 导入文件的大小。

### 验收清单

- 用个人 Google 和 Microsoft 账号分别发布一条任务，网页和手机均只显示一次。企业账号另测管理员限制。未勾选的分组和备注不上传。
- 改标题、日期、时间和多日跨度后更新同一条事件。重复点击、超时重试、离线重启和手机编辑后合并均不产生副本。
- 删除任务只移除对应的应用事件，保留同日手工约会。远端被改为会议时暂停操作，不发取消邀请。断开连接后保留已发布事件。
- 跨时区、夏令时、月底、闰年、单次删除、调休和农历等案例逐日比对。完成某一次不影响后续重复，暂不支持的规则在预览时列出。
- 撤销授权、过期、换机、丢失映射和恢复备份均有明确提示。禁止根据空快照或丢失的映射批量删除。其他已连接账号仍可正常运行。
- QQ 和 Foxmail 分别验证能否创建专用日历、增改删事件、撤销授权码以及网页和手机端是否可见。按实测能力决定发布范围。

## 调研范围

已核对所列官方文档、标准和本项目代码。现有 ICS 测试通过 8 项，包含 [Rust 导出](../native/core/tests/misc.rs#L46) 1 项、[TypeScript 导出](../src/lib/misc.test.ts#L57)和[重复规则](../src/lib/export.test.ts#L10)共 7 项。测试覆盖文件内容与规则计算。QQ 仅检查公开资料和匿名服务入口。尚未用真实账号登录、写入或检查手机刷新，以上验收清单留待开发阶段执行。
