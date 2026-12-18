mod dav;
mod desktop;
mod events;
mod google;
mod ical;
mod incoming;
mod oauth;
mod provider;
pub mod profiles;
mod qq;
pub mod shared;
mod vault;

pub use desktop::validate_google_desktop;
pub use oauth::{google_client_ready, microsoft_client_ready};
pub use events::google_ics;
pub use vault::{forwarding_enabled, set_forwarding};

use crate::cloud::{http::Http, ErrKind, SyncError};
use crate::i18n::tr;
use crate::{date, tasks};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

type Result<T> = std::result::Result<T, SyncError>;

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn invalid() -> SyncError {
    SyncError::config(tr("日程数据或时间无效，已停止同步"))
}

fn conflict() -> SyncError {
    SyncError::new(ErrKind::Conflict, tr("远端日程发生变化，已跳过以免覆盖"))
}

fn remote_error() -> SyncError {
    SyncError::new(ErrKind::Remote, tr("无法确认目标日历或日程版本，请检查连接"))
}

fn check(status: u16) -> Result<()> {
    match status {
        200..=299 => Ok(()),
        401 | 403 => Err(SyncError::auth(tr("日历授权无效或权限不足，请检查授权"))),
        409 | 412 => Err(conflict()),
        408 | 429 | 500..=599 => Err(SyncError::status(status)),
        _ => Err(remote_error()),
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Qq,
    CalDav,
    Google,
    Outlook,
}

impl Provider {
    pub fn supports_download(self) -> bool {
        self.is_dav() || self == Self::Google
    }

    pub fn is_dav(self) -> bool {
        matches!(self, Self::Qq | Self::CalDav)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Qq => "QQ",
            Self::CalDav => "CalDAV",
            Self::Google => "Google Calendar",
            Self::Outlook => "Outlook",
        }
    }

    pub fn client_id(self) -> &'static str {
        match self {
            Self::Google => desktop::bundled().map_or("", |client| &client.client_id),
            Self::Outlook => option_env!("FLUENTCAL_MICROSOFT_CLIENT_ID").unwrap_or_default(),
            _ => "",
        }
    }
}

#[derive(Default, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct Options {
    pub group: Option<String>,
    pub notes: bool,
    pub reminders: bool,
}

pub struct Draft {
    pub provider: Provider,
    pub label: String,
    pub address: String,
    pub login: String,
    pub secret: String,
    pub options: Options,
    pub configure_first: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    #[default]
    Upload,
    Download,
    Both,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Policy {
    pub direction: Direction,
    pub target: String,
    pub minutes: u32,
    pub deletions: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self { direction: Direction::Upload, target: String::new(), minutes: 5, deletions: false }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Summary {
    pub id: String,
    pub provider: Provider,
    pub label: String,
    pub options: Options,
    pub enabled: bool,
    pub last_success: i64,
    #[serde(skip)]
    pub linked: usize,
    #[serde(skip)]
    pub calendar_hint: String,
    #[serde(default)]
    pub policy: Policy,
    #[serde(default)]
    pub configure_first: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default)]
    pub joined: bool,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Eq)]
struct Link {
    task: String,
    occurrence: String,
    uid: String,
    remote: String,
    etag: String,
    hash: String,
    pending: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    forwarded_from: Option<String>,
    #[serde(default)]
    original_uid: String,
    #[serde(default)]
    base: Option<events::Event>,
}

impl Link {
    fn calendar_uid(&self) -> String {
        if self.original_uid.is_empty() { format!("{}@fluentcal", self.uid) } else { self.original_uid.clone() }
    }

    fn accept(&mut self, event: &events::Event) {
        self.hash = event.signature();
        self.base = Some(event.clone());
        self.pending = false;
    }
}

#[derive(Serialize, Deserialize, Clone)]
struct Account {
    info: Summary,
    calendar: String,
    login: String,
    secret: String,
    refresh: String,
    links: BTreeMap<String, Link>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    google_sync_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    membership: Option<shared::Membership>,
}

impl Account {
    fn linked_count(&self) -> usize {
        self.links.values().filter(|link| !link.pending).count()
    }
}

/// Counts for a single batch. Scanned items may be unchanged or skipped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncProgress {
    Reading(usize),
    Saving(usize),
    Applying { done: usize, total: usize },
}

#[derive(Default)]
pub struct Report {
    pub linked: usize,
    pub written: usize,
    pub downloaded: usize,
    pub deleted: usize,
    pub remove_here: usize,
    pub conflicts: usize,
    pub collision: Option<Collision>,
    pub preview: Option<String>,
    pub applied_generation: Option<u64>,
    pub skipped: usize,
    pub undated: usize,
    pub more: bool,
    pub review: Option<(usize, String)>,
}

#[derive(Clone)]
pub struct Collision {
    pub proof: String,
    pub local: String,
    pub mailbox: String,
    pub can_duplicate: bool,
    pub can_upload: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Choice { Local, Mailbox, Both }

pub enum Request {
    Sync(Option<String>),
    Configure(Policy, Option<String>),
    Resolve(String, Choice),
}

pub fn accounts(dir: &Path) -> Result<Vec<Summary>> {
    vault::list(dir)
}

pub fn enable(dir: &Path, id: &str, enabled: bool) -> Result<()> {
    let mut account = vault::load(dir, id)?;
    account.info.enabled = enabled;
    vault::save(dir, &account)
}

pub fn disconnect(dir: &Path, id: &str) -> Result<()> {
    let account = vault::load(dir, id)?;
    if account.info.channel.is_some() && !account.info.joined { return Err(shared::stop_first()); }
    if account.membership.is_some_and(|member| member.in_flight.is_some()) { return Err(shared::busy()); }
    vault::remove(dir, id)
}

pub fn preview(doc: &Value, options: Options) -> Result<usize> {
    preview_with_forwarding(doc, options, false)
}

pub fn preview_with_forwarding(doc: &Value, options: Options, forwarding: bool) -> Result<usize> {
    Ok(events::plan(doc, &options, &BTreeMap::new(), &date::today(), "", forwarding)?.writes.len())
}

pub fn reauthorize(dir: &Path, id: &str, open: impl FnOnce(String)) -> Result<()> {
    let mut account = vault::load(dir, id)?;
    if !matches!(account.info.provider, Provider::Google | Provider::Outlook) || !account.info.enabled || account.calendar.is_empty() {
        return Err(invalid());
    }
    let http = Http::calendar();
    account.refresh.clear();
    let token = oauth::authorize(&http, &mut account, open)?;
    provider::verify_calendar(&http, &account, &token)?;
    vault::save(dir, &account)
}

fn check_duplicate(dir: &Path, account: &Account) -> Result<()> {
    for info in vault::list(dir)? {
        let comparable = info.provider == account.info.provider || (info.provider.is_dav() && account.info.provider.is_dav());
        if info.id == account.info.id || (comparable && vault::load(dir, &info.id)?.calendar == account.calendar) {
            return Err(SyncError::config(tr("本机已连接此日历，请使用原连接。")));
        }
    }
    Ok(())
}

pub fn connect(dir: &Path, draft: Draft, open: impl FnOnce(String)) -> Result<()> {
    let provider = draft.provider;
    if provider == Provider::Outlook && !microsoft_client_ready() {
        return Err(SyncError::config(tr("此版本未提供 Outlook 自动同步，请选择一次性导入或使用正式安装包。")));
    }
    let login = draft.login.trim().to_owned();
    let label = draft.label.trim();
    let policy = if provider == Provider::Google {
        Policy { direction: Direction::Both, target: draft.options.group.clone().unwrap_or_default(), ..Policy::default() }
    } else { Policy::default() };
    if login.is_empty() || login.contains(['\r', '\n', ':']) || label.is_empty() {
        return Err(SyncError::config(tr("请填写连接名称和账号或客户端 ID")));
    }
    let mut account = Account {
        info: Summary {
            id: tasks::uid(), provider, label: label.to_owned(), enabled: true,
            options: draft.options, last_success: 0, linked: 0, calendar_hint: String::new(),
            policy, configure_first: draft.configure_first && provider.supports_download(),
            channel: None, joined: false,
        },
        login, secret: draft.secret.trim().to_owned(), refresh: String::new(),
        calendar: String::new(), links: BTreeMap::new(), membership: None, google_sync_token: None,
    };
    let http = Http::calendar();
    account.calendar = match provider {
        Provider::Qq | Provider::CalDav => dav::connect(&http, &account, draft.address.trim())?,
        Provider::Google | Provider::Outlook => {
            let token = oauth::authorize(&http, &mut account, open)?;
            provider::create_calendar(&http, &account, &token)?
        }
    };
    if provider.is_dav() { check_duplicate(dir, &account)?; }
    vault::save(dir, &account)
}

pub fn sync(dir: &Path, id: &str, store: &crate::store::Store, request: Request) -> Result<Report> {
    sync_with_progress(dir, id, store, request, &|_| {})
}

pub fn sync_with_progress(dir: &Path, id: &str, store: &crate::store::Store, request: Request,
                          notify: &dyn Fn(SyncProgress)) -> Result<Report> {
    let mut account = vault::load(dir, id)?;
    if account.info.channel.is_some() || account.membership.is_some() { return Err(shared::unavailable()); }
    sync_account(dir, &mut account, store, request, notify, |_| Ok(()))
}

fn sync_account(dir: &Path, account: &mut Account, store: &crate::store::Store, request: Request,
                notify: &dyn Fn(SyncProgress), begin: impl FnOnce(&mut Account) -> Result<()>) -> Result<Report> {
    if !account.info.enabled { return Err(SyncError::config(tr("同步已暂停"))); }
    if account.info.configure_first && !matches!(request, Request::Configure(..)) { return Err(invalid()); }
    if account.info.channel.is_some() && matches!(request, Request::Configure(..)) { return Err(shared::stop_first()); }
    let generation = store.data_gen();
    let doc = store.snapshot();
    let mut plan = events::plan(&doc, &account.info.options, &account.links, &date::today(), &account.info.id, forwarding_enabled(dir))?;
    let mut client = provider::Client::new(account, notify);
    if !matches!(request, Request::Sync(_)) || account.info.policy.direction != Direction::Upload {
        if !account.info.provider.supports_download() { return Err(invalid()); }
        client.authorize(account)?;
        return incoming::run(account, store, &doc, plan, &client, request, |account| vault::save(dir, account), begin);
    }
    let Request::Sync(approval) = request else { return Err(invalid()) };
    if plan.writes.is_empty() && plan.removals.is_empty() {
        return Ok(Report { linked: account.linked_count(), skipped: plan.skipped, undated: plan.undated, ..Default::default() });
    }
    if account.info.channel.is_some() && plan.writes.is_empty() && !account.links.values().any(|link| link.pending) {
        if let Some(review) = removal_review(account, &plan, approval.as_deref()) {
            return Ok(Report { review: Some(review), linked: account.linked_count(), skipped: plan.skipped, undated: plan.undated, ..Default::default() });
        }
    }
    client.authorize(account)?;
    let mut report = Report::default();
    let mut recovered = false;
    if account.info.provider == Provider::Qq && account.links.values().any(|link| link.pending) {
        let before = account.linked_count();
        let inventory = incoming::Reader::scan(&client, account)?;
        incoming::recover_uploads(account, &mut plan, &mut report, inventory)?;
        recovered = account.linked_count() != before;
    }
    if account.info.channel.is_some() && !recovered && plan.removals.is_empty()
        && plan.writes.keys().all(|key| account.links.get(key).is_some_and(|link| link.pending)) {
        return Ok(Report { conflicts: report.conflicts + plan.writes.len(), linked: account.linked_count(), skipped: plan.skipped,
            undated: plan.undated, ..Default::default() });
    }
    begin(account)?;
    vault::save(dir, account)?;
    apply(account, plan, report, approval.as_deref(), &client, |account| vault::save(dir, account), || store.data_gen() == generation)
}

trait Remote {
    fn progress(&self, _update: SyncProgress) {}
    fn write(&self, event: &events::Event, link: &mut Link) -> Result<()>;
    fn delete(&self, link: &Link) -> Result<()>;
}

fn removal_review(account: &Account, plan: &events::Plan, approval: Option<&str>) -> Option<(usize, String)> {
    if plan.removals.is_empty() || !(plan.review || (account.info.channel.is_some() && account.info.policy.direction == Direction::Upload)) {
        return None;
    }
    let removed: Vec<_> = plan.removals.iter().map(|key| (key, &account.links[key])).collect();
    let fingerprint = digest(&serde_json::to_vec(&(&account.info.id, removed)).unwrap());
    (approval != Some(&fingerprint)).then_some((plan.removals.len(), fingerprint))
}

fn apply(account: &mut Account, plan: events::Plan, mut report: Report, approval: Option<&str>, remote: &impl Remote,
         save: impl Fn(&Account) -> Result<()>, current: impl Fn() -> bool) -> Result<Report> {
    report.skipped += plan.skipped;
    report.undated = plan.undated;
    if let Some(review) = removal_review(account, &plan, approval) { report.review = Some(review); }
    // Local edits have been flushed. Pending deletion approvals are not work we can perform yet.
    let local = report.downloaded + if report.review.is_none() { report.remove_here } else { 0 };
    let total = local + plan.writes.len() + if report.review.is_none() { plan.removals.len() } else { 0 };
    let publish = |report: &Report| {
        let done = local + report.written + report.deleted;
        remote.progress(SyncProgress::Applying { done, total });
    };
    if total > 0 { publish(&report); }
    for (key, event) in plan.writes {
        if report.written >= 50 || !current() {
            report.more = true;
            break;
        }
        let new_entry = !account.links.contains_key(&key);
        let mut link = match account.links.get(&key) {
            Some(link) if account.info.channel.is_some() && link.pending => {
                report.conflicts += 1;
                continue;
            }
            Some(link) => link.clone(),
            None => {
                let uid = tasks::uid().replace('-', "");
                let original_uid = if account.info.provider == Provider::Qq { uid.clone() } else { String::new() };
                let pending = Link { uid, original_uid, task: event.task.clone(),
                    forwarded_from: plan.forwarded_sources.get(&event.task).cloned(),
                    occurrence: event.occurrence.clone(), pending: true, hash: event.signature(), ..Link::default() };
                account.links.insert(key.clone(), pending.clone());
                save(account)?;
                pending
            }
        };
        match remote.write(&event, &mut link) {
            Ok(()) => {
                link.accept(&event);
                account.links.insert(key, link);
                save(account)?;
                report.written += 1;
                publish(&report);
            }
            Err(error) => {
                if new_entry && account.info.channel.is_some() && !account.info.provider.is_dav() && matches!(error.kind, ErrKind::RateLimited { .. } | ErrKind::Auth) {
                    account.links.remove(&key);
                    save(account)?;
                }
                if account.info.provider == Provider::Qq && link.pending && !account.links[&key].pending {
                    account.links.insert(key, link);
                    save(account)?;
                }
                if error.kind != ErrKind::Conflict { return Err(error); }
                report.conflicts += 1;
            }
        }
    }
    if !report.more && report.review.is_none() {
        for key in plan.removals {
            if !current() { report.more = true; break; }
            match remote.delete(&account.links[&key]) {
                Ok(()) => {
                    account.links.remove(&key);
                    save(account)?;
                    report.deleted += 1;
                    publish(&report);
                }
                Err(error) if error.kind == ErrKind::Conflict => report.conflicts += 1,
                Err(error) => return Err(error),
            }
        }
    }
    if !report.more && report.conflicts == 0 && report.review.is_none() {
        account.info.last_success = date::now_ms();
        save(account)?;
    }
    report.linked = account.linked_count();
    Ok(report)
}

#[cfg(test)]
mod tests;
