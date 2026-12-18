use super::{dav, digest, oauth, profiles, provider, sync_account, vault, Account, Http, Link, Options, Policy, Provider, Report, Request, Result, Summary, SyncProgress};
use crate::{cloud::{self, service::{calendar_remote, Cloud, Config}, ErrKind, Fetched, Remote, Rev, SyncError}, i18n::tr, store::Store, tasks};
use aes_gcm::{aead::{Aead, KeyInit, Payload}, Aes256Gcm, Nonce};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};
use windows::Win32::System::Time::{GetDynamicTimeZoneInformation, DYNAMIC_TIME_ZONE_INFORMATION, TIME_ZONE_ID_INVALID};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Membership {
    code: String,
    location: String,
    pub in_flight: Option<String>,
    revision: u64,
}

#[derive(Serialize, Deserialize)]
struct Ledger {
    id: String,
    calendar: String,
    timezone: String,
    provider: Provider,
    options: Options,
    policy: Policy,
    links: BTreeMap<String, Link>,
    revision: u64,
    writing: Option<String>,
    closed: bool,
}

impl Ledger {
    fn from_account(account: &Account, revision: u64) -> Result<Self> {
        let mut links = account.links.clone();
        for link in links.values_mut() {
            if let Some(base) = &mut link.base {
                base.title.clear();
                base.notes.clear();
            }
        }
        Ok(Self {
            id: account.info.id.clone(), calendar: account.calendar.clone(), provider: account.info.provider,
            options: account.info.options.clone(), policy: account.info.policy.clone(), links,
            revision, writing: None, closed: false, timezone: timezone()?,
        })
    }

    fn check_timezone(&self) -> Result<()> {
        if self.timezone != timezone()? {
            return Err(SyncError::config(tr("电脑时区与共享日历不一致。请使用与发起共享时相同的 Windows 时区，避免日程时间被改动。")));
        }
        Ok(())
    }

    fn validate(&self, account: &Account) -> Result<()> {
        let member = account.membership.as_ref().ok_or_else(unavailable)?;
        if self.id != account.info.id || self.calendar != account.calendar || self.provider != account.info.provider
            || self.options != account.info.options || self.policy != account.info.policy || self.revision < member.revision {
            return Err(unavailable());
        }
        self.check_timezone()
    }
}

fn timezone() -> Result<String> {
    let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
    if unsafe { GetDynamicTimeZoneInformation(&mut zone) } == TIME_ZONE_ID_INVALID { return Err(unavailable()); }
    let length = zone.TimeZoneKeyName.iter().position(|&ch| ch == 0).unwrap_or(zone.TimeZoneKeyName.len());
    if length == 0 { return Err(unavailable()); }
    Ok(format!("{}:{}", String::from_utf16_lossy(&zone.TimeZoneKeyName[..length]), zone.DynamicDaylightTimeDisabled))
}

pub(super) fn unavailable() -> SyncError {
    SyncError::config(tr("无法核实多机同步记录，已停止读写外部日历。请检查设备同步位置和原连接。"))
}

pub(super) fn busy() -> SyncError {
    SyncError::new(ErrKind::Conflict, tr("另一台电脑正在同步，稍后会重试。如同步中断，请在原电脑重新运行 FluentCal。"))
}

pub(super) fn stop_first() -> SyncError {
    SyncError::config(tr("请先在发起共享的电脑上结束多机同步。"))
}

fn wrong_code() -> SyncError {
    SyncError::config(tr("配对码不正确或共享记录已损坏，请核对原电脑上的配对码。"))
}

fn cloud_error(error: SyncError) -> SyncError {
    match error.kind {
        ErrKind::Auth => SyncError::config(tr("设备同步授权失败，请检查设备同步设置。")),
        ErrKind::Conflict => busy(),
        _ => error,
    }
}

fn merge_cloud(cloud: &Cloud) -> Result<()> {
    cloud.sync_now().map_err(cloud_error)?;
    if cloud.status().pending { return Err(busy()); }
    Ok(())
}

fn location(store: &Store) -> Result<(Config, String)> {
    let cfg = Config::from_settings(&store.snapshot()["settings"]);
    if !cfg.active() { return Err(SyncError::config(tr("请先开启 WebDAV、GitHub 或 Gitee 设备同步。"))); }
    let fingerprint = digest(cfg.fingerprint().as_bytes());
    Ok((cfg, fingerprint))
}

fn check_location(store: &Store, member: &Membership) -> Result<()> {
    if location(store)?.1 != member.location { return Err(unavailable()); }
    Ok(())
}

struct Journal<'a> {
    remote: &'a mut dyn Remote,
    channel: &'a str,
    cipher: Aes256Gcm,
}

impl<'a> Journal<'a> {
    fn new(remote: &'a mut dyn Remote, channel: &'a str, code: &str) -> Result<Self> {
        if !profiles::valid_id(channel) { return Err(unavailable()); }
        let key = URL_SAFE_NO_PAD.decode(code.trim()).map_err(|_| wrong_code())?;
        let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| wrong_code())?;
        remote.check().map_err(cloud_error)?;
        Ok(Self { remote, channel, cipher })
    }

    fn sealed(&self, ledger: &Ledger) -> Result<Vec<u8>> {
        let mut nonce = [0u8; 12];
        getrandom::fill(&mut nonce).map_err(|_| unavailable())?;
        let plain = serde_json::to_vec(ledger).map_err(|_| unavailable())?;
        let encrypted = self.cipher.encrypt(Nonce::from_slice(&nonce), Payload { msg: &plain, aad: self.channel.as_bytes() }).map_err(|_| unavailable())?;
        let mut bytes = nonce.to_vec();
        bytes.extend(encrypted);
        Ok(bytes)
    }

    fn read(&mut self) -> Result<(Ledger, Rev)> {
        let Fetched::File(bytes, rev) = self.remote.fetch(None).map_err(cloud_error)? else { return Err(unavailable()) };
        if bytes.len() < 28 || !(rev.sha.as_ref().is_some_and(|sha| !sha.is_empty()) || rev.etag.as_deref().is_some_and(cloud::webdav::strong)) {
            return Err(unavailable());
        }
        let (nonce, encrypted) = bytes.split_at(12);
        let plain = self.cipher.decrypt(Nonce::from_slice(nonce), Payload { msg: encrypted, aad: self.channel.as_bytes() }).map_err(|_| wrong_code())?;
        let ledger: Ledger = serde_json::from_slice(&plain).map_err(|_| unavailable())?;
        if ledger.revision == 0 || !profiles::valid_id(&ledger.id) || ledger.calendar.is_empty() { return Err(unavailable()); }
        Ok((ledger, rev))
    }

    fn write(&mut self, ledger: &Ledger, base: Option<&Rev>) -> Result<()> {
        let bytes = self.sealed(ledger)?;
        self.remote.put(&bytes, base).map_err(cloud_error)?;
        Ok(())
    }

    fn start(&mut self, account: &Account) -> Result<()> {
        let ledger = Ledger::from_account(account, 1)?;
        self.write(&ledger, None)?;
        let (created, rev) = self.read()?;
        created.validate(account)?;
        if created.writing.is_some() || created.closed || created.links != ledger.links { return Err(unavailable()); }
        if rev.sha.is_none() {
            let stale = Rev { etag: Some(format!("\"{}\"", tasks::uid())), sha: None };
            if !matches!(self.write(&ledger, Some(&stale)), Err(error) if error.kind == ErrKind::Conflict) {
                return Err(SyncError::config(tr("多机日历同步需要 HTTPS 和支持条件写入的 WebDAV 服务。")));
            }
        }
        Ok(())
    }

    fn round(&mut self, dir: &Path, account: &mut Account, store: &Store, request: Request,
             notify: &dyn Fn(SyncProgress), merge: impl Fn() -> Result<()>) -> Result<Report> {
        let (mut ledger, rev) = self.read()?;
        ledger.validate(account)?;
        if ledger.closed { return Err(unavailable()); }
        let member = account.membership.as_ref().ok_or_else(unavailable)?;
        check_location(store, member)?;
        if let Some(writer) = &ledger.writing {
            if member.in_flight.as_ref() != Some(writer) { return Err(busy()); }
            if member.revision != ledger.revision { return Err(unavailable()); }
            self.finish(dir, account, store, &rev, &merge)?;
            return Ok(Report { more: true, linked: account.linked_count(), ..Default::default() });
        }
        merge()?;
        check_location(store, member)?;
        let generation = store.data_gen();
        let profile = profiles::get(store, &account.info.id).ok_or_else(unavailable)?;
        if profile.channel != account.info.channel || profile.provider != ledger.provider || profile.options != ledger.options
            || profile.policy != ledger.policy { return Err(unavailable()); }
        let member = account.membership.as_mut().unwrap();
        let changed = member.in_flight.is_some() || member.revision != ledger.revision || account.links != ledger.links;
        if changed { account.google_sync_token = None; }
        member.in_flight = None;
        member.revision = ledger.revision;
        account.links.clone_from(&ledger.links);
        if changed { vault::save(dir, account)?; }
        let mut writing = None;
        let mut original = account.clone();
        let result = sync_account(dir, account, store, request, notify, |active| {
            if store.data_gen() != generation || active.calendar != ledger.calendar { return Err(busy()); }
            check_location(store, original.membership.as_ref().unwrap())?;
            let ticket = tasks::uid();
            original.membership.as_mut().unwrap().in_flight = Some(ticket.clone());
            original.refresh.clone_from(&active.refresh);
            vault::save(dir, &original)?;
            ledger.writing = Some(ticket.clone());
            if let Err(error) = self.write(&ledger, Some(&rev)) {
                if error.kind == ErrKind::Conflict {
                    original.membership.as_mut().unwrap().in_flight = None;
                    vault::save(dir, &original)?;
                }
                return Err(error);
            }
            let (claimed, version) = self.read()?;
            claimed.validate(&original)?;
            if claimed.closed || claimed.writing != ledger.writing || claimed.revision != ledger.revision || claimed.links != ledger.links || version == rev {
                return Err(unavailable());
            }
            active.membership.as_mut().unwrap().in_flight = Some(ticket);
            writing = Some(version);
            check_location(store, active.membership.as_ref().unwrap())?;
            if store.data_gen() != generation { return Err(busy()); }
            Ok(())
        });
        if let Some(version) = writing {
            let mut saved = vault::load(dir, &account.info.id)?;
            self.finish(dir, &mut saved, store, &version, &merge)?;
        } else if original.refresh != account.refresh {
            original.refresh.clone_from(&account.refresh);
            vault::save(dir, &original)?;
        }
        result
    }

    fn finish(&mut self, dir: &Path, account: &mut Account, store: &Store, rev: &Rev, merge: &impl Fn() -> Result<()>) -> Result<()> {
        let member = account.membership.as_ref().ok_or_else(unavailable)?;
        if member.in_flight.is_none() || !store.flush() { return Err(unavailable()); }
        check_location(store, member)?;
        merge()?;
        check_location(store, member)?;
        let revision = member.revision.checked_add(1).ok_or_else(unavailable)?;
        let ledger = Ledger::from_account(account, revision)?;
        self.write(&ledger, Some(rev))?;
        account.links = ledger.links;
        let member = account.membership.as_mut().unwrap();
        member.in_flight = None;
        member.revision = revision;
        vault::save(dir, account)
    }
}

pub fn sync(dir: &Path, id: &str, store: &Store, cloud: &Cloud, request: Request) -> Result<Report> {
    sync_with_progress(dir, id, store, cloud, request, &|_| {})
}

pub fn sync_with_progress(dir: &Path, id: &str, store: &Store, cloud: &Cloud, request: Request,
                          notify: &dyn Fn(SyncProgress)) -> Result<Report> {
    let mut account = vault::load(dir, id)?;
    if !account.info.enabled { return Err(SyncError::config(tr("同步已暂停"))); }
    let member = account.membership.as_ref().ok_or_else(unavailable)?;
    let channel = account.info.channel.clone().ok_or_else(unavailable)?;
    let (cfg, fingerprint) = location(store)?;
    if member.location != fingerprint { return Err(unavailable()); }
    let mut remote = calendar_remote(&cfg, &channel).map_err(cloud_error)?;
    Journal::new(remote.as_mut(), &channel, &member.code)?.round(dir, &mut account, store, request, notify, || merge_cloud(cloud))
}

pub fn code(dir: &Path, id: &str) -> Result<String> {
    let account = vault::load(dir, id)?;
    if account.info.joined { return Err(unavailable()); }
    Ok(account.membership.ok_or_else(unavailable)?.code)
}

pub fn start(dir: &Path, id: &str, store: &Store, cloud: &Cloud) -> Result<()> {
    let mut account = vault::load(dir, id)?;
    if !account.info.enabled || account.info.configure_first || account.info.channel.is_some() || account.membership.is_some() { return Err(unavailable()); }
    if account.links.values().any(|link| link.pending) {
        return Err(SyncError::config(tr("还有日程未确认写入结果，请先在本机处理后再开启多机同步。")));
    }
    let (cfg, location) = location(store)?;
    merge_cloud(cloud)?;
    let channel = tasks::uid();
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).map_err(|_| unavailable())?;
    let code = URL_SAFE_NO_PAD.encode(key);
    account.info.channel = Some(channel.clone());
    account.membership = Some(Membership { code: code.clone(), location, in_flight: None, revision: 1 });
    let mut remote = calendar_remote(&cfg, &channel).map_err(cloud_error)?;
    Journal::new(remote.as_mut(), &channel, &code)?.start(&account)?;
    check_location(store, account.membership.as_ref().unwrap())?;
    vault::save(dir, &account)?;
    profiles::publish(store, &[account.info]);
    merge_cloud(cloud)
}

pub fn stop(dir: &Path, id: &str, store: &Store, cloud: &Cloud) -> Result<()> {
    let mut account = vault::load(dir, id)?;
    if account.info.joined { return Err(stop_first()); }
    let member = account.membership.as_ref().ok_or_else(unavailable)?;
    let channel = account.info.channel.as_deref().ok_or_else(unavailable)?;
    let (cfg, fingerprint) = location(store)?;
    if member.location != fingerprint { return Err(unavailable()); }
    let mut remote = calendar_remote(&cfg, channel).map_err(cloud_error)?;
    let mut journal = Journal::new(remote.as_mut(), channel, &member.code)?;
    let (mut ledger, rev) = journal.read()?;
    ledger.validate(&account)?;
    if ledger.writing.is_some() { return Err(busy()); }
    merge_cloud(cloud)?;
    check_location(store, member)?;
    if !ledger.closed {
        ledger.closed = true;
        journal.write(&ledger, Some(&rev))?;
    }
    account.links = ledger.links;
    account.google_sync_token = None;
    account.info.channel = None;
    account.membership = None;
    vault::save(dir, &account)?;
    profiles::publish(store, &[account.info]);
    merge_cloud(cloud)
}

pub struct Join {
    pub id: String,
    pub code: String,
    pub login: String,
    pub secret: String,
    pub address: String,
}

pub fn join(dir: &Path, store: &Store, cloud: &Cloud, input: Join, open: impl FnOnce(String)) -> Result<()> {
    let (cfg, _) = location(store)?;
    let channel = profiles::get(store, &input.id).and_then(|profile| profile.channel).ok_or_else(unavailable)?;
    let mut remote = calendar_remote(&cfg, &channel).map_err(cloud_error)?;
    join_calendar(dir, store, input, open, remote.as_mut(), &channel, || merge_cloud(cloud))
}

fn join_calendar(dir: &Path, store: &Store, input: Join, open: impl FnOnce(String), remote: &mut dyn Remote,
                 channel: &str, merge: impl FnOnce() -> Result<()>) -> Result<()> {
    let id = &input.id;
    let (_, location) = location(store)?;
    let profile = profiles::get(store, id).ok_or_else(unavailable)?;
    if profile.channel.as_deref() != Some(channel) { return Err(unavailable()); }
    let mut journal = Journal::new(remote, channel, &input.code)?;
    let (ledger, _) = journal.read()?;
    if ledger.closed || ledger.id != *id || ledger.provider != profile.provider || ledger.options != profile.options
        || ledger.policy != profile.policy || profile.configure_first { return Err(unavailable()); }
    ledger.check_timezone()?;
    if ledger.writing.is_some() { return Err(busy()); }
    let provider = profile.provider;
    let mut account = Account {
        info: Summary {
            id: id.clone(), provider, label: provider.name().into(), options: ledger.options, policy: ledger.policy,
            last_success: 0, linked: 0, calendar_hint: String::new(), configure_first: false, enabled: true,
            channel: Some(channel.to_owned()), joined: true,
        },
        membership: Some(Membership { code: input.code.trim().into(), location, revision: ledger.revision, in_flight: None }),
        calendar: ledger.calendar, links: ledger.links, login: provider.client_id().into(), refresh: String::new(), secret: String::new(),
        google_sync_token: None,
    };
    super::check_duplicate(dir, &account)?;
    let http = Http::calendar();
    if provider.is_dav() {
        account.login = input.login.trim().into();
        account.secret = input.secret.trim().into();
        if account.login.is_empty() || account.login.contains(['\r', '\n', ':']) || account.secret.is_empty() {
            return Err(SyncError::config(tr("请填写邮箱账号和授权码。")));
        }
        if provider == Provider::CalDav && dav::address(input.address.trim(), None)?.as_str().trim_end_matches('/') != account.calendar.trim_end_matches('/') {
            return Err(unavailable());
        }
        if dav::connect(&http, &account, &account.calendar)? != account.calendar { return Err(unavailable()); }
    } else {
        let token = oauth::authorize(&http, &mut account, open)?;
        provider::verify_calendar(&http, &account, &token)?;
    }
    merge()?;
    check_location(store, account.membership.as_ref().unwrap())?;
    let (latest, _) = journal.read()?;
    latest.validate(&account)?;
    if latest.closed || profiles::get(store, id).and_then(|entry| entry.channel).as_deref() != Some(channel) { return Err(unavailable()); }
    if latest.writing.is_some() { return Err(busy()); }
    account.links = latest.links;
    account.membership.as_mut().unwrap().revision = latest.revision;
    vault::save(dir, &account)
}

#[cfg(test)]
mod tests;
