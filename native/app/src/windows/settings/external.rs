use super::actions::job;
use crate::{app::App, SCalendarDraft, SExternal, SelectOption, SetState, SettingsWindow, Severity};
use fluentcal_core::cloud::{ErrKind, SyncError};
use fluentcal_core::external::{self, profiles, shared, Choice, Collision, Direction, Draft, Options, Policy, Provider, Report, Request, Summary, SyncProgress};
use fluentcal_core::i18n::{tr, trf};
use fluentcal_core::{date, groups};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::collections::BTreeMap;
use std::path::Path;

fn open_authorization(url: String) {
    crate::app::post(move |_| crate::webcmd::open_url(&url));
}

#[derive(Default)]
struct ChangeCounts {
    uploaded: usize,
    downloaded: usize,
    deleted: usize,
}

impl ChangeCounts {
    fn total(&self) -> usize { self.uploaded + self.downloaded + self.deleted }
}

#[derive(Default)]
struct SyncMeter {
    stage: String,
    done: usize,
    total: usize,
}

impl SyncMeter {
    fn display(&self) -> (String, f32) {
        if self.total == 0 { return (self.stage.clone(), -1.0); }
        let percent = self.done * 100 / self.total;
        let text = trf("{0} · {1} / {2} 条 · {3}% · 剩余 {4} 条", &[
            self.stage.clone(), self.done.to_string(), self.total.to_string(), percent.to_string(), (self.total - self.done).to_string(),
        ]);
        (text, percent as f32)
    }
}

#[derive(Default)]
struct Progress {
    busy: bool,
    status: String,
    meter: SyncMeter,
    batch: ChangeCounts,
    generation: u64,
    next: i64,
    retry_not_before: i64,
    failures: u32,
    reauthorize: bool,
    review: Option<(usize, String)>,
    remove_here: usize,
    collision: Option<Collision>,
}

impl Progress {
    fn start(&mut self, request: &Request) {
        if !matches!(request, Request::Sync(None)) {
            self.batch = ChangeCounts::default();
            self.meter = SyncMeter::default();
        }
        self.busy = true;
        self.meter.stage = tr("正在准备同步…").into();
    }

    fn update(&mut self, update: SyncProgress) {
        self.meter.stage = match update {
            SyncProgress::Reading(0) => tr("正在读取外部日历…").into(),
            SyncProgress::Reading(count) => trf("已读取 {0} 条日程", &[count.to_string()]),
            SyncProgress::Saving(count) => trf("正在保存 {0} 条变更到本机…", &[count.to_string()]),
            SyncProgress::Applying { done, total } => {
                let previous = self.batch.total();
                self.meter.done = previous + done;
                self.meter.total = previous + total;
                tr("同步进度").into()
            }
        };
    }

    fn sync_status(&mut self, report: &Report, now: i64) -> String {
        let mut meter = std::mem::take(&mut self.meter);
        let mut counts = std::mem::take(&mut self.batch);
        if let Some((count, _)) = &report.review {
            return trf("等待确认删除：本机 {0}，外部日历 {1}", &[report.remove_here.to_string(), count.to_string()]);
        }
        if report.conflicts > 0 {
            return trf("已跳过 {0} 条有冲突的日程，请检查远端修改", &[report.conflicts.to_string()]);
        }
        counts.uploaded += report.written;
        counts.downloaded += report.downloaded;
        counts.deleted += report.deleted + report.remove_here;
        if report.more {
            self.batch = counts;
            meter.stage = tr("等待下一批").into();
            self.meter = meter;
            return String::new();
        }
        let (day, minutes) = date::local_of_ms(now, date::utc_offset_minutes());
        let mut parts = vec![format!("{day} {:02}:{:02}", minutes / 60, minutes % 60)];
        if counts.uploaded == 0 && counts.downloaded == 0 && counts.deleted == 0 {
            parts.push(tr("本轮无变更").to_owned());
        } else {
            parts.push(trf("上传 {0}，下载 {1}，删除 {2}", &[counts.uploaded.to_string(), counts.downloaded.to_string(), counts.deleted.to_string()]));
        }
        if report.skipped > 0 {
            parts.push(if report.undated == report.skipped {
                trf("跳过 {0} 条不定日待办", &[report.skipped.to_string()])
            } else {
                trf("跳过 {0} 条", &[report.skipped.to_string()])
            });
        }
        parts.join(" · ")
    }

    fn failed(&mut self, now: i64, error: SyncError, configuring: bool) {
        self.batch = ChangeCounts::default();
        self.meter = SyncMeter::default();
        self.failures = (self.failures + 1).min(7);
        self.next = i64::MAX;
        self.retry_not_before = 0;
        self.status = error.message;
        if let ErrKind::RateLimited { retry_after_secs } = error.kind {
            let delay = 60_000_i64 << (self.failures - 1).min(4);
            let jitter = i64::from(getrandom::u32().unwrap_or_default() % 30_000);
            self.retry_not_before = now + delay.max(i64::from(retry_after_secs) * 1000) + jitter;
            let (day, minutes) = date::local_of_ms(self.retry_not_before, date::utc_offset_minutes());
            let when = format!("{day} {:02}:{:02}", minutes / 60, minutes % 60);
            if self.failures <= 5 {
                self.next = self.retry_not_before;
                self.status = trf("日历请求过于频繁，预计 {0} 自动重试。", &[when]);
            } else {
                self.status = trf("日历服务多次限制请求，已停止自动重试。请在 {0} 后手动同步。", &[when]);
            }
        } else if matches!(error.kind, ErrKind::Network | ErrKind::Server | ErrKind::Conflict) || configuring {
            self.next = now + 15_000 * (1 << self.failures);
        }
    }
}

#[derive(Default)]
pub struct State {
    accounts: Vec<Summary>,
    progress: BTreeMap<String, Progress>,
    last_check: Option<i64>,
    connecting: bool,
    error: String,
    pub recovered: bool,
}

impl State {
    fn busy(&self) -> bool {
        self.connecting || self.progress.values().any(|progress| progress.busy)
    }

    fn check_changes(&mut self, now: i64, seconds: u64) -> bool {
        if let Some(previous) = self.last_check {
            if now >= previous && now - previous + 500 < seconds as i64 * 1000 { return false; }
        }
        self.last_check = Some(now);
        true
    }

    pub fn load(dir: &Path) -> Self {
        let mut state = Self::default();
        state.reload(dir);
        state
    }

    fn reload(&mut self, dir: &Path) {
        match external::accounts(dir) {
            Ok(accounts) => {
                self.error.clear();
                self.accounts = accounts;
                self.progress.retain(|id, _| self.accounts.iter().any(|info| info.id == *id));
            }
            Err(error) => self.error = error.message,
        }
    }
}

fn status(info: &Summary, progress: Option<&Progress>) -> String {
    if !info.enabled { return tr("同步已暂停").into(); }
    if let Some(progress) = progress {
        if progress.busy { return tr("正在同步…").into(); }
        if !progress.status.is_empty() { return progress.status.clone(); }
    }
    if info.configure_first { return tr("请选择同步方向").into(); }
    if info.last_success == 0 { return tr("等待同步").into(); }
    let (day, minutes) = date::local_of_ms(info.last_success, date::utc_offset_minutes());
    trf("上次同步 {0}", &[format!("{day} {:02}:{:02}", minutes / 60, minutes % 60)])
}

fn direction(mode: Direction) -> (&'static str, &'static str) {
    match mode {
        Direction::Upload => ("upload", tr("仅上传")),
        Direction::Download => ("download", tr("仅下载")),
        Direction::Both => ("both", tr("双向同步")),
    }
}

fn details(policy: &Policy, options: &Options, pending: bool, group: &str) -> String {
    let mut fields = Vec::new();
    if !pending { fields.push(direction(policy.direction).1.to_owned()); }
    fields.push(group.to_owned());
    if options.notes { fields.push(tr("包含任务备注").to_owned()); }
    if options.reminders { fields.push(tr("包含提醒").to_owned()); }
    if !pending && policy.direction != Direction::Upload {
        fields.push(trf("每 {0} 分钟检查外部日历", &[policy.minutes.to_string()]));
        if policy.deletions { fields.push(tr("同步删除").to_owned()); }
    }
    fields.join(" · ")
}

fn share_label(id: &str) -> String {
    trf("共享编号 {0}", &[id.chars().take(6).collect()])
}

impl App {
    fn calendar_sharing(&self) -> bool {
        self.sync.enabled || self.data_dir.custom
    }

    pub(crate) fn publish_calendars(&self) {
        if !self.external.connecting && self.calendar_sharing() && self.external_error().is_empty() {
            profiles::publish(&self.store, &self.external.accounts);
        }
    }

    fn reload_calendars(&mut self) {
        self.external.reload(&self.local_dir);
        self.publish_calendars();
    }

    fn external_error(&self) -> &str {
        if self.external.recovered || self.data_dir.missing.is_some() || self.save_error.is_some() {
            return tr("本机数据异常，外部同步已暂停。请检查数据并重启应用。");
        }
        &self.external.error
    }

    pub(super) fn external_push(&self, window: &SettingsWindow) {
        let ui = window.global::<SetState>();
        ui.set_upload_seconds(profiles::upload_seconds(&self.store).to_string().into());
        ui.set_external_forwarding(external::forwarding_enabled(&self.local_dir));
        ui.set_external_busy(self.external.busy());
        let groups = groups::summaries(&self.doc);
        let all = tr("全部分组");
        let mut choices = vec![SelectOption { value: "*".into(), label: all.into(), ..Default::default() }];
        choices.extend(groups.iter().map(|group| SelectOption { value: format!("g:{}", group.id).into(), label: group.name.as_str().into(), ..Default::default() }));
        let group_name = |options: &Options| match &options.group {
            None => all,
            Some(id) => groups.iter().find(|group| &group.id == id).map(|group| group.name.as_str()).unwrap_or_else(|| tr("分组已删除")),
        };
        let mut rows: Vec<_> = self.external.accounts.iter().map(|info| {
            let progress = self.external.progress.get(&info.id);
            let policy = &info.policy;
            let mode = direction(policy.direction).0;
            let mut description = details(policy, &info.options, info.configure_first, group_name(&info.options));
            if !info.calendar_hint.is_empty() {
                let hint = std::slice::from_ref(&info.calendar_hint);
                let label = match info.provider {
                    Provider::Google => trf("日历 ID 前缀 {0}", hint),
                    Provider::Outlook => trf("创建时名称 FluentCal {0}", hint),
                    _ => trf("日历编号 {0}", hint),
                };
                description.push_str(&format!(" · {label}"));
            }
            if info.channel.is_some() {
                description.push_str(&format!(" · {}", share_label(&info.id)));
            }
            let collision = progress.and_then(|state| state.collision.as_ref());
            let problem = collision.map(|item| trf("本机：{0}\n外部日历：{1}", &[item.local.clone(), item.mailbox.clone()])).unwrap_or_default();
            let mut title = vec![info.provider.name()];
            if info.label != info.provider.name() { title.push(&info.label); }
            if info.channel.is_some() { title.push(tr("多机同步")); }
            let disabled = info.channel.is_some() && !self.sync.enabled;
            let (progress_text, progress_value) = progress.filter(|_| info.enabled && !disabled)
                .map(|p| p.meter.display()).unwrap_or_default();
            let linked = trf("已关联 {0} 条", &[info.linked.to_string()]);
            if progress_text.is_empty() {
                if !info.configure_first { title.push(&linked); }
                let message = if disabled { tr("请先开启 WebDAV、GitHub 或 Gitee 设备同步。").to_owned() } else { status(info, progress) };
                description.push('\n');
                description.push_str(&message);
            }
            SExternal {
                id: info.id.as_str().into(), name: title.join(" · ").into(),
                status: description.into(), shared: false, progress_text: progress_text.into(), progress_value,
                multi: info.channel.is_some(), joined: info.joined, custom_dav: info.provider == Provider::CalDav,
                busy: progress.is_some_and(|progress| progress.busy), enabled: info.enabled,
                reauthorize: progress.is_some_and(|progress| progress.reauthorize),
                review: progress.is_some_and(|progress| progress.review.is_some()),
                dav: info.provider.is_dav(), supports_download: info.provider.supports_download(), pending: info.configure_first, direction: mode.into(),
                target: format!("g:{}", info.options.group.as_ref().unwrap_or(&policy.target)).into(), fixed: info.options.group.is_some(),
                interval: policy.minutes.to_string().into(), deletions: policy.deletions, conflict: problem.into(),
                duplicate: collision.is_some_and(|item| item.can_duplicate), upload: collision.is_some_and(|item| item.can_upload),
            }
        }).collect();
        let mut google_shares = Vec::new();
        let mut outlook_shares = Vec::new();
        let mut qq_shares = Vec::new();
        let mut dav_shares = Vec::new();
        for (id, profile) in profiles::other_devices(&self.store, &self.external.accounts) {
            let multi = profile.channel.is_some();
            let mut description = details(&profile.policy, &profile.options, profile.configure_first, group_name(&profile.options));
            if multi {
                let share = share_label(&id);
                description.push_str(&format!(" · {share}"));
                let shares = match profile.provider {
                    Provider::Google => &mut google_shares,
                    Provider::Outlook => &mut outlook_shares,
                    Provider::Qq => &mut qq_shares,
                    Provider::CalDav => &mut dav_shares,
                };
                shares.push(SelectOption {
                    value: id.as_str().into(),
                    label: format!("{} · {}", profile.device, group_name(&profile.options)).into(),
                    detail: share.into(),
                    ..Default::default()
                });
            }
            let title = if multi { trf("{0} · 来自 {1} 的共享日历", &[profile.provider.name().to_owned(), profile.device]) }
                else { trf("{0} · 由 {1} 同步", &[profile.provider.name().to_owned(), profile.device]) };
            if !profile.enabled { description.push_str(&format!(" · {}", tr("同步已暂停"))); }
            else if profile.configure_first { description.push_str(&format!(" · {}", tr("请选择同步方向"))); }
            else if !multi && self.sync.enabled { description.push_str(&format!("\n{}", tr("可在原电脑开启多机同步，再在这里加入。"))); }
            rows.push(SExternal { id: id.into(), name: title.into(), status: description.into(), shared: true, multi,
                dav: profile.provider.is_dav(), custom_dav: profile.provider == Provider::CalDav, ..Default::default() });
        }
        ui.set_google_shares(ModelRc::new(VecModel::from(google_shares)));
        ui.set_outlook_shares(ModelRc::new(VecModel::from(outlook_shares)));
        ui.set_qq_shares(ModelRc::new(VecModel::from(qq_shares)));
        ui.set_dav_shares(ModelRc::new(VecModel::from(dav_shares)));
        ui.set_external_accounts(ModelRc::new(VecModel::from(rows)));
        ui.set_calendar_targets(ModelRc::new(VecModel::from(choices[1..].to_vec())));
        ui.set_external_groups(ModelRc::new(VecModel::from(choices)));
        ui.set_external_connecting(self.external.connecting);
        ui.set_external_error(self.external_error().into());
    }

    pub(super) fn external_preview(&mut self, input: SCalendarDraft) {
        if self.external.connecting || !self.external_error().is_empty() { return; }
        let provider = match input.provider.as_str() {
            "qq" => Provider::Qq, "dav" => Provider::CalDav, "google" => Provider::Google,
            "outlook" => Provider::Outlook, _ => return,
        };
        let group = match input.group.as_str() {
            "*" => None,
            value => match value.strip_prefix("g:") {
                Some(id) if id.is_empty() || self.doc.groups.contains_key(id) => Some(id.to_owned()),
                _ => return self.settings_say(Severity::Error, tr("分组已删除")),
            },
        };
        let options = Options { group, notes: input.notes, reminders: input.reminders };
        if provider == Provider::Google {
            if input.google_once { return self.google_export(options); }
            if !external::google_client_ready() {
                return self.settings_say(Severity::Error, tr("此版本未提供 Google 日历自动同步。"));
            }
            return self.external_confirm(Draft {
                provider, options, configure_first: input.configure_first, label: "Gmail".into(),
                address: String::new(), login: provider.client_id().to_owned(), secret: String::new(),
            });
        }
        if provider == Provider::Outlook {
            if input.google_once { return self.outlook_export(options); }
            if !external::microsoft_client_ready() {
                return self.settings_say(Severity::Error, tr("此版本未提供 Outlook 自动同步，请选择一次性导入或使用正式安装包。"));
            }
            return self.external_confirm(Draft {
                provider, options, configure_first: false, label: "Outlook".into(),
                address: String::new(), login: provider.client_id().to_owned(), secret: String::new(),
            });
        }
        let draft = Draft {
            provider, options, configure_first: input.configure_first && provider.supports_download(), label: input.label.trim().to_owned(),
            address: if provider.is_dav() { input.address.to_string() } else { String::new() },
            login: input.login.trim().to_owned(), secret: input.secret.trim().to_owned(),
        };
        if draft.label.is_empty() || draft.login.is_empty() {
            return self.settings_say(Severity::Error, tr("请填写连接名称和账号或客户端 ID"));
        }
        if matches!(provider, Provider::Qq | Provider::CalDav) && input.secret.trim().is_empty() {
            return self.settings_say(Severity::Error, tr("请填写邮箱授权码或应用专用密码"));
        }
        if provider == Provider::CalDav && input.address.trim().is_empty() {
            return self.settings_say(Severity::Error, tr("请使用同一站点的 HTTPS 日历集合地址"));
        }
        self.external_confirm(draft);
    }

    fn google_export(&mut self, options: Options) {
        let (count, bytes) = match external::google_ics(&self.store.snapshot(), &options) {
            Ok(result) => result,
            Err(error) => return self.settings_say(Severity::Error, &error.message),
        };
        let text = trf("保存 {0} 条日程到本机 ICS 文件，随后打开 Google 日历。请在网页选择此文件和目标日历，再点“导入”。不会自动上传或持续同步，重复导入可能产生重复日程。", &[count.to_string()]);
        self.settings_confirm(tr("一次性导入 Google 日历"), &text, tr("保存并打开导入页"), "", false, move |app, answer| {
            if answer != "primary" { return; }
            app.settings_save_then("FluentCal-Google", tr("iCalendar 日历"), "ics", bytes, |app, result| match result {
                Ok(path) => {
                    app.settings_say(Severity::Success, &trf("已保存 {0}。请在 Google 日历网页选择此文件并导入。", &[path]));
                    crate::webcmd::open_url("https://calendar.google.com/calendar/u/0/r/settings/export");
                }
                Err(error) => app.settings_say(Severity::Error, &trf("导出失败：{0}", &[error])),
            });
        });
    }

    fn outlook_export(&mut self, options: Options) {
        let (count, bytes) = match external::google_ics(&self.store.snapshot(), &options) {
            Ok(result) => result,
            Err(error) => return self.settings_say(Severity::Error, &error.message),
        };
        let text = trf("保存 {0} 条日程到本机 ICS 文件，随后打开 Outlook 日历。请在网页选择此文件和目标日历，再点“导入”。不会自动上传或持续同步。", &[count.to_string()]);
        self.settings_confirm(tr("一次性导入 Outlook 日历"), &text, tr("保存并打开导入页"), "", false, move |app, answer| {
            if answer != "primary" { return; }
            app.settings_save_then("FluentCal-Outlook", tr("iCalendar 日历"), "ics", bytes, |app, result| match result {
                Ok(path) => {
                    app.settings_say(Severity::Success, &trf("已保存 {0}。请在 Outlook 网页选择此文件并导入。", &[path]));
                    crate::webcmd::open_url("https://outlook.office.com/calendar/");
                }
                Err(error) => app.settings_say(Severity::Error, &trf("导出失败：{0}", &[error])),
            });
        });
    }

    fn external_confirm(&mut self, draft: Draft) {
        let provider = draft.provider;
        let configure_first = draft.configure_first;
        let forwarding = external::forwarding_enabled(&self.local_dir);
        let count = match external::preview_with_forwarding(&self.store.snapshot(), draft.options.clone(), forwarding) {
            Ok(count) => count,
            Err(error) => return self.settings_say(Severity::Error, &error.message),
        };
        let target = if draft.address.trim().is_empty() { provider.name() } else { draft.address.trim() };
        let mut text = if configure_first && provider == Provider::Google {
            tr("将在 Google 日历中新建一本 FluentCal 日历。连接后请点击“同步方向”预览变更，确认后才开始同步。").to_owned()
        } else if configure_first {
            trf("仅连接 {0}，不会上传或下载任务。连接后请点击“同步方向”预览变更。", &[target.into()])
        } else if provider == Provider::Google {
            let mut fields = vec![tr("标题"), tr("日期"), tr("时间")];
            if draft.options.notes { fields.push(tr("备注")); }
            if draft.options.reminders { fields.push(tr("提醒")); }
            trf("新建 FluentCal 日历并上传 {0} 条日程。双向同步包括 {1}。\n在这本 Google 日历中新增或修改的普通日程会同步到本机，进入备份和已开启的设备同步。默认不同步删除。", &[count.to_string(), fields.join(" · ")])
        } else if provider == Provider::Outlook {
            trf("授权后将在 Outlook 新建 FluentCal 日历，上传 {0} 条日程。以后在本机新增、修改和删除日程也会同步到这个日历。", &[count.to_string()])
        } else { trf("将向 {0} 同步 {1} 条日程的标题、日期和所选详情。以后新增、改期和删除会自动同步。是否继续？", &[target.into(), count.to_string()]) };
        if forwarding && !configure_first {
            text.push('\n');
            text.push_str(tr("本机已开启跨日历转发，上传范围包括从其他日历下载的日程。"));
        }
        if let Some((_, profile)) = profiles::other_devices(&self.store, &self.external.accounts).into_iter().find(|(_, profile)| profile.provider == provider) {
            let notice = trf("{0} 已连接 {1}。要使用同一本日历，请取消并在已有连接上开启多机同步。另建连接可能产生重复日程。", &[profile.device, provider.name().to_owned()]);
            text = format!("{notice}\n\n{text}");
        }
        let confirm = if provider == Provider::Google { tr("登录并新建日历") } else if configure_first { tr("仅连接") }
            else if provider == Provider::Outlook { tr("用 Microsoft 登录") } else { tr("连接并同步") };
        self.settings_confirm(tr("连接外部日历"), &text, confirm, "", false, move |app, answer| {
            if answer != "primary" || app.external.connecting || !app.external_error().is_empty() { return; }
            app.external.connecting = true;
            let dir = app.local_dir.clone();
            app.settings_say(Severity::Info, if matches!(provider, Provider::Google | Provider::Outlook) { tr("请在浏览器中完成授权，等待时间为 3 分钟。") } else { tr("正在连接…") });
            job(move || external::connect(&dir, draft, open_authorization), move |app, result| {
                app.external.connecting = false;
                app.reload_calendars();
                if app.settings_win.as_ref().is_some_and(|win| win.local.page == "external") {
                    match result {
                        Ok(()) => app.settings_say(Severity::Success, tr("日历已连接")),
                        Err(error) => app.settings_say(Severity::Error, &error.message),
                    }
                }
                app.external_tick();
            });
        });
    }

    pub(super) fn calendar_preview(&mut self, id: &str, mode: &str, target: &str, interval: &str, deletions: bool) {
        let Some(info) = self.external.accounts.iter().find(|info| info.id == id && info.enabled && info.channel.is_none() && info.provider.supports_download()) else { return };
        let direction = match mode { "upload" => Direction::Upload, "download" => Direction::Download, "both" => Direction::Both, _ => return };
        let Some(target) = target.strip_prefix("g:") else { return };
        let target = info.options.group.clone().unwrap_or_else(|| target.to_owned());
        let Ok(minutes @ (5 | 15 | 30)) = interval.parse::<u32>() else { return };
        let policy = Policy { direction, target, minutes, deletions };
        self.external_start(id.to_owned(), Request::Configure(policy, None));
    }

    fn show_calendar_code(&mut self, id: &str) {
        match shared::code(&self.local_dir, id) {
            Ok(code) => {
                let text = trf("在其他电脑上找到这本日历，点“在本机开启”，输入配对码并授权原账号。配对码用于解密共享记录，请妥善保管。\n\n{0}", &[code.clone()]);
                self.settings_confirm(tr("日历配对码"), &text, tr("复制配对码"), "", false, move |app, answer| {
                    if answer != "primary" { return; }
                    match crate::platform::clipboard::set_text(&code) {
                        Ok(()) => app.settings_say(Severity::Success, tr("已复制配对码，请只在自己的电脑上使用。")),
                        Err(_) => app.settings_say(Severity::Error, tr("无法复制配对码，请重试。")),
                    }
                });
            }
            Err(error) => self.settings_say(Severity::Error, &error.message),
        }
    }

    pub(super) fn calendar_join(&mut self, input: shared::Join) {
        if self.external.connecting || !self.sync.enabled || !self.external_error().is_empty() { return; }
        let Some((_, profile)) = profiles::other_devices(&self.store, &self.external.accounts).into_iter()
            .find(|(id, profile)| *id == input.id && profile.channel.is_some()) else { return };
        let id = input.id.clone();
        let mut text = trf("本机将使用原来的 {0} 日历和同步范围，不会新建日历。授权信息仅保存在本机。请确认要加入共享。", &[profile.provider.name().to_owned()]);
        if profile.policy.direction != Direction::Upload {
            text.push_str(tr("\n下载内容会作为任务进入本机备份和已开启的设备同步。删除另行确认。"));
        }
        self.settings_confirm(tr("在本机开启"), &text, tr("授权并加入"), "", false, move |app, answer| {
            if answer == "primary" { app.calendar_sharing_job(id, Some(input), false); }
        });
    }

    fn calendar_sharing_job(&mut self, id: String, join: Option<shared::Join>, start: bool) {
        if self.external.connecting || !self.external_error().is_empty() || self.external.progress.get(&id).is_some_and(|state| state.busy) { return; }
        let joining = join.is_some();
        self.external.connecting = true;
        self.external.progress.insert(id.clone(), Progress { busy: true, ..Default::default() });
        let dir = self.local_dir.clone();
        let store = self.store.clone();
        let cloud = self.cloud.clone();
        let target = id.clone();
        self.settings_say(Severity::Info, tr("正在核对共享日历…"));
        job(move || {
            if let Some(input) = join { shared::join(&dir, &store, &cloud, input, open_authorization) }
            else if start { shared::start(&dir, &target, &store, &cloud) }
            else { shared::stop(&dir, &target, &store, &cloud) }
        }, move |app, result| {
            app.external.connecting = false;
            app.external.progress.remove(&id);
            app.reload_calendars();
            if app.settings_win.as_ref().is_some_and(|win| win.local.page == "external") {
                match result {
                    Ok(()) => {
                        app.settings_say(Severity::Success, if start || joining { tr("已开启多机同步") } else { tr("已结束共享") });
                        if start { app.show_calendar_code(&id); }
                    }
                    Err(error) => app.settings_say(Severity::Error, &error.message),
                }
            }
            app.external_tick();
        });
    }

    fn save_forwarding(&mut self, enabled: bool) {
        if self.external.busy() { return self.settings_say(Severity::Info, tr("请等本轮同步结束后再切换。")); }
        if let Err(error) = external::set_forwarding(&self.local_dir, enabled) {
            return self.settings_say(Severity::Error, &error.message);
        }
        // Recheck the new scope without bypassing retry delays or authorization errors.
        for progress in self.external.progress.values_mut().filter(|state| state.failures == 0) {
            *progress = Progress::default();
        }
        self.settings_refresh();
        self.external_tick();
    }

    pub(super) fn external_action(&mut self, key: &str, arg: &str) {
        if key == "external-forwarding" {
            if self.external.busy() { return; }
            if arg == "off" { return self.save_forwarding(false); }
            if arg == "on" {
                let text = tr("本机会将已下载和以后下载的日程转发到其他允许上传的日历，包括今后添加的连接。\n\n目标日历会按分组范围收到标题、日期、时间，以及你选用的备注和提醒。双向同步时，在目标日历的修改也可能传回原日历。\n\n关闭后，已转发的副本会保留。");
                self.settings_confirm(tr("开启跨日历转发？"), text, tr("确认开启"), "", false, |app, answer| {
                    if answer == "primary" { app.save_forwarding(true); }
                });
            }
            return;
        }
        if key == "external-interval" {
            if let Ok(seconds) = arg.parse() {
                profiles::set_upload_seconds(&self.store, seconds);
                self.settings_refresh();
            }
            return;
        }
        if key == "external-help" {
            return crate::webcmd::open_url(match arg {
                "qq" => "https://help.mail.qq.com/detail/106/985",
                _ => return,
            });
        }
        let Some(info) = self.external.accounts.iter().find(|info| info.id == arg) else { return };
        let id = info.id.clone();
        let progress = self.external.progress.get(&id);
        if progress.is_some_and(|progress| progress.busy) { return; }
        match key {
            "external-code" if info.channel.is_some() && !info.joined => self.show_calendar_code(&id),
            "external-share" if self.sync.enabled && info.channel.is_none() && info.enabled && !info.configure_first => {
                let text = tr("将日历标识和日程对应记录加密保存到当前设备同步位置。其他电脑须使用配对码并单独授权。多台电脑可同时开启，写入时轮流进行。云同步不可用时会暂停，使用 Git 时每批写入会增加提交记录。");
                self.settings_confirm(tr("开启多机同步"), text, tr("开启多机同步"), "", false, move |app, answer| {
                    if answer == "primary" { app.calendar_sharing_job(id, None, true); }
                });
            }
            "external-stop" if info.channel.is_some() && !info.joined => {
                let text = tr("结束后，其他电脑将停止更新这本日历。本机保留现有连接和最新对应记录，外部日历中的日程不会被删除。");
                self.settings_confirm(tr("结束共享"), text, tr("结束共享"), "", false, move |app, answer| {
                    if answer == "primary" { app.calendar_sharing_job(id, None, false); }
                });
            }
            "external-reauthorize" if info.enabled && matches!(info.provider, Provider::Google | Provider::Outlook) && progress.is_some_and(|progress| progress.reauthorize)
                && !self.external.connecting && self.external_error().is_empty() => {
                self.external.connecting = true;
                self.external.progress.entry(id.clone()).or_default().busy = true;
                let dir = self.local_dir.clone();
                self.settings_say(Severity::Info, tr("请在浏览器中完成授权，等待时间为 3 分钟。"));
                let target = id.clone();
                job(move || external::reauthorize(&dir, &target, open_authorization), move |app, result| {
                    app.external.connecting = false;
                    let progress = app.external.progress.entry(id).or_default();
                    progress.busy = false;
                    let (severity, text) = match result {
                        Ok(()) => {
                            *progress = Progress::default();
                            (Severity::Success, tr("已恢复原来的日历连接。").to_owned())
                        }
                        Err(error) => {
                            progress.status = error.message.clone();
                            (Severity::Error, error.message)
                        }
                    };
                    if app.settings_win.as_ref().is_some_and(|win| win.local.page == "external") {
                        app.settings_say(severity, &text);
                    }
                    app.external_tick();
                });
            }
            "external-toggle" => {
                if let Err(error) = external::enable(&self.local_dir, &id, !info.enabled) {
                    return self.settings_say(Severity::Error, &error.message);
                }
                self.external.progress.remove(&id);
                self.reload_calendars();
                self.settings_refresh();
                self.external_tick();
            }
            "external-disconnect" if info.channel.is_none() || info.joined => {
                let joined = info.joined;
                let text = if joined { tr("只移除本机的日历授权和对应记录。其他电脑和外部日历中的日程不受影响。").to_owned() }
                    else { trf("将移除本机的“{0}”连接和同步记录，保留远端日程。重新连接可能产生重复日程。", &[info.label.clone()]) };
                self.settings_confirm(tr("断开日历连接"), &text, tr("断开"), "", true, move |app, answer| {
                    if answer != "primary" || app.external.progress.get(&id).is_some_and(|progress| progress.busy) { return; }
                    match external::disconnect(&app.local_dir, &id) {
                        Ok(()) => {
                            if !joined { profiles::forget(&app.store, &id); }
                            app.reload_calendars();
                            app.settings_refresh();
                        }
                        Err(error) => app.settings_say(Severity::Error, &error.message),
                    }
                });
            }
            "external-sync" if info.enabled => {
                if let Some((count, proof)) = progress.and_then(|progress| progress.review.clone()) {
                    let here = progress.map_or(0, |state| state.remove_here);
                    let text = trf("“{0}”将删除本机 {1} 条、外部日历 {2} 条日程。请确认两边的删除都是预期操作。", &[info.label.clone(), here.to_string(), count.to_string()]);
                    self.settings_confirm(tr("确认删除"), &text, tr("确认删除"), "", true, move |app, answer| {
                        if answer == "primary" { app.external_start(id, Request::Sync(Some(proof))); }
                    });
                } else { self.external_start(id, Request::Sync(None)); }
            }
            "external-local" | "external-mailbox" | "external-both" if info.enabled => {
                let Some(item) = progress.and_then(|state| state.collision.clone()) else { return };
                let (choice, label) = match key {
                    "external-local" if item.can_upload => (Choice::Local, tr("保留本机")),
                    "external-mailbox" => (Choice::Mailbox, tr("保留外部日历")),
                    "external-both" if item.can_duplicate => (Choice::Both, tr("两条都保留")),
                    _ => return,
                };
                let mut text = trf("本机：{0}\n外部日历：{1}", &[item.local, item.mailbox]);
                if !item.can_duplicate { text.push_str(tr("\n选择已删除的一侧会删除另一侧的日程。")); }
                self.settings_confirm(tr("处理冲突"), &text, label, "", !item.can_duplicate, move |app, answer| {
                    if answer == "primary" { app.external_start(id, Request::Resolve(item.proof, choice)); }
                });
            }
            _ => {}
        }
    }

    pub fn external_tick(&mut self) {
        if self.external.accounts.is_empty() || !self.external_error().is_empty() { return; }
        if self.settings_win.as_ref().is_some_and(|win| win.local.page == "external" && win.pending.is_some()) { return; }
        let now = date::now_ms();
        let generation = self.store.data_gen();
        let check_changes = self.external.check_changes(now, profiles::upload_seconds(&self.store));
        let due: Vec<_> = self.external.accounts.iter().filter(|info| info.enabled && !info.configure_first && (info.channel.is_none() || self.sync.enabled)).filter(|info| {
            self.external.progress.get(&info.id).is_none_or(|progress| {
                !progress.busy && (now >= progress.next || (check_changes && info.policy.direction != Direction::Download && progress.failures == 0 && generation != progress.generation))
            })
        }).map(|info| info.id.clone()).collect();
        for id in due { self.external_start(id, Request::Sync(None)); }
    }

    fn external_start(&mut self, id: String, request: Request) {
        if !self.external_error().is_empty() { return; }
        let Some(info) = self.external.accounts.iter().find(|info| info.id == id && info.enabled) else { return };
        let multi = info.channel.is_some();
        if multi && !self.sync.enabled { return self.settings_say(Severity::Error, tr("请先开启 WebDAV、GitHub 或 Gitee 设备同步。")); }
        let progress = self.external.progress.entry(id.clone()).or_default();
        if progress.busy || date::now_ms() < progress.retry_not_before { return; }
        progress.start(&request);
        progress.generation = self.store.data_gen();
        let dir = self.local_dir.clone();
        let store = self.store.clone();
        let cloud = self.cloud.clone();
        let target = id.clone();
        let configure = match &request { Request::Configure(policy, _) => Some(policy.clone()), _ => None };
        self.settings_refresh();
        job(move || {
            let notify = |update| {
                let id = target.clone();
                crate::app::post(move |app| app.external_progress(&id, update));
            };
            if multi { shared::sync_with_progress(&dir, &target, &store, &cloud, request, &notify) }
            else { external::sync_with_progress(&dir, &target, &store, request, &notify) }
        }, move |app, result| {
            app.external_finish(&id, configure, result);
        });
    }

    fn external_progress(&mut self, id: &str, update: SyncProgress) {
        let Some(progress) = self.external.progress.get_mut(id).filter(|p| p.busy) else { return };
        progress.update(update);
        let Some(win) = self.settings_win.as_ref().filter(|win| win.local.page == "external") else { return };
        let rows = win.window.global::<SetState>().get_external_accounts();
        if let Some((index, mut row)) = rows.iter().enumerate().find(|(_, row)| !row.shared && row.id == id) {
            let (text, value) = progress.meter.display();
            row.progress_text = text.into();
            row.progress_value = value;
            rows.set_row_data(index, row);
        }
    }

    fn external_finish(&mut self, id: &str, configure: Option<Policy>, result: Result<Report, SyncError>) {
        if configure.is_some() || result.is_err() { self.reload_calendars(); }
        let Some(info) = self.external.accounts.iter_mut().find(|info| info.id == id) else { return };
        let Some(progress) = self.external.progress.get_mut(id) else { return };
        let now = date::now_ms();
        progress.busy = false;
        if let (Some(policy), Ok(report)) = (configure.as_ref(), &result) {
            if let Some(token) = report.preview.clone() {
                progress.meter = SyncMeter::default();
                progress.next = now + 60_000;
                let active = self.settings_win.as_ref().is_some_and(|win| win.local.page == "external" && win.pending.is_none());
                if active {
                    let mut text = trf("{0} · {1}\n上传 {2}，下载 {3}，冲突 {4}，跳过 {5}。\n待删除：本机 {6}，外部日历 {7}。", &[info.label.clone(), direction(policy.direction).1.into(), report.written.to_string(), report.downloaded.to_string(),
                        report.conflicts.to_string(), report.skipped.to_string(), report.remove_here.to_string(), report.deleted.to_string()]);
                    if policy.direction == Direction::Upload {
                        text.push_str(tr("\n仅上传会同步本机删除，不再读取外部日历变更。"));
                    } else {
                        text.push_str(tr("\n下载内容会作为任务进入本机备份和已开启的设备同步。删除另行确认。"));
                    }
                    let target = id.to_owned();
                    let policy = policy.clone();
                    self.settings_confirm(tr("预览变更"), &text, tr("确认并同步"), "", false, move |app, answer| {
                        if answer == "primary" { app.external_start(target, Request::Configure(policy, Some(token))); }
                    });
                }
                self.settings_refresh();
                return;
            }
        }
        progress.review = None;
        progress.collision = None;
        progress.remove_here = 0;
        progress.reauthorize = false;
        match result {
            Err(error) => {
                progress.reauthorize = matches!(info.provider, Provider::Google | Provider::Outlook) && error.kind == ErrKind::Auth;
                progress.failed(now, error, configure.is_some());
            }
            Ok(report) => {
                info.linked = report.linked;
                progress.failures = 0;
                progress.retry_not_before = 0;
                if let Some(generation) = report.applied_generation { progress.generation = generation; }
                progress.next = now + if report.more { 10_000 } else if info.policy.direction == Direction::Upload { 3_600_000 } else { i64::from(info.policy.minutes) * 60_000 };
                progress.status = progress.sync_status(&report, now);
                progress.review = report.review;
                progress.remove_here = report.remove_here;
                progress.collision = report.collision;
            }
        }
        self.settings_refresh();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upload_checks_follow_the_selected_interval_without_starving_edits() {
        let mut state = State::default();
        assert!(state.check_changes(0, 60));
        for seconds in [10, 20, 30, 40, 50] { assert!(!state.check_changes(seconds * 1000, 60)); }
        assert!(state.check_changes(60_000, 60));
        assert!(state.check_changes(69_990, 10));
        assert!(!state.check_changes(79_990, 300));
        assert!(state.check_changes(369_990, 300));
        assert!(state.check_changes(1_000, 300));
    }

    #[test]
    fn sync_meter_keeps_completed_changes_across_batches_and_resets_on_finish() {
        let mut progress = Progress::default();
        let request = Request::Sync(None);
        progress.start(&request);
        progress.update(SyncProgress::Reading(250));
        assert_eq!(progress.meter.display().1, -1.0);
        progress.update(SyncProgress::Applying { done: 50, total: 91 });
        let first = Report { written: 50, more: true, ..Default::default() };
        progress.sync_status(&first, 0);
        let (text, percent) = progress.meter.display();
        assert!(text.contains("50 / 91") && text.contains("41"));
        assert_eq!(percent, 54.0);
        progress.start(&request);
        progress.update(SyncProgress::Reading(4));
        assert_eq!(progress.meter.display().1, percent);
        progress.update(SyncProgress::Applying { done: 1, total: 41 });
        assert_eq!((progress.meter.done, progress.meter.total), (51, 91));
        assert_eq!(progress.meter.display().1, 56.0);
        progress.update(SyncProgress::Applying { done: 41, total: 41 });
        assert_eq!(progress.meter.display().1, 100.0);
        progress.sync_status(&Report { written: 41, ..Default::default() }, 0);
        assert!(progress.meter.display().0.is_empty());
        progress.start(&request);
        progress.update(SyncProgress::Applying { done: 0, total: 2 });
        assert_eq!(progress.meter.display().1, 0.0);
        progress.failed(0, SyncError::new(ErrKind::Network, "offline"), false);
        assert!(progress.meter.display().0.is_empty());
    }

    #[test]
    fn batches_sum_changes_but_count_skipped_tasks_once() {
        let mut progress = Progress::default();
        let now = date::now_ms();
        let mut report = Report { written: 50, skipped: 3, undated: 3, more: true, ..Default::default() };
        progress.sync_status(&report, now);
        assert_eq!(progress.meter.stage, tr("等待下一批"));
        report.written = 41;
        report.more = false;
        let summary = progress.sync_status(&report, now);
        assert!(summary.contains(&trf("上传 {0}，下载 {1}，删除 {2}", &["91".into(), "0".into(), "0".into()])));
        assert!(summary.ends_with(&trf("跳过 {0} 条不定日待办", &["3".into()])));
        report.written = 0;
        report.undated = 1;
        let next = progress.sync_status(&report, now);
        assert!(next.contains(tr("本轮无变更")));
        assert!(next.ends_with(&trf("跳过 {0} 条", &["3".into()])));
    }

    #[test]
    fn interrupted_batches_do_not_inflate_the_next_sync() {
        let mut progress = Progress::default();
        let now = date::now_ms();
        let first = Report { written: 50, downloaded: 2, more: true, ..Default::default() };
        let last = Report { written: 1, deleted: 1, remove_here: 2, ..Default::default() };
        progress.sync_status(&first, now);
        assert!(progress.sync_status(&last, now).ends_with(&trf("上传 {0}，下载 {1}，删除 {2}", &["51".into(), "2".into(), "3".into()])));
        progress.sync_status(&first, now);
        progress.failed(now, SyncError::new(ErrKind::Network, "offline"), false);
        assert!(progress.sync_status(&last, now).ends_with(&trf("上传 {0}，下载 {1}，删除 {2}", &["1".into(), "0".into(), "3".into()])));
        for interruption in [Report { conflicts: 1, ..Default::default() }, Report { review: Some((1, String::new())), ..Default::default() }] {
            progress.sync_status(&first, now);
            progress.sync_status(&interruption, now);
            assert!(progress.sync_status(&Report::default(), now).ends_with(tr("本轮无变更")));
        }
    }

    #[test]
    fn google_throttling_respects_server_delay_and_stops_after_five_retries() {
        let mut progress = Progress::default();
        let mut now = date::now_ms();
        for (retry_after_secs, min_delay) in [(0, 60), (0, 120), (600, 600), (0, 480), (0, 960)] {
            progress.failed(now, SyncError::new(ErrKind::RateLimited { retry_after_secs }, "limited"), false);
            assert!((min_delay * 1000..min_delay * 1000 + 30_000).contains(&(progress.next - now)));
            assert_eq!(progress.next, progress.retry_not_before);
            now = progress.next;
        }
        progress.failed(now, SyncError::new(ErrKind::RateLimited { retry_after_secs: 1800 }, "limited"), false);
        assert_eq!(progress.next, i64::MAX);
        assert!(progress.retry_not_before >= now + 1_800_000);
        let mut protected = Progress::default();
        protected.failed(now, SyncError::new(ErrKind::Remote, "usage limit"), false);
        assert_eq!(protected.next, i64::MAX);
    }
}
