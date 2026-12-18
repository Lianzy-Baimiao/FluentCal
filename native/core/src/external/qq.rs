use super::{conflict, dav::{self, CAL, DAV}, digest, ical, incoming::Inventory, remote_error, Account, Http, Link, Result, SyncError};
use crate::i18n::tr;
use std::collections::{BTreeMap, BTreeSet};
use url::Url;

fn request(http: &Http, auth: &str, method: &str, base: &str, body: &str) -> Result<crate::cloud::http::Resp> {
    let headers = [("Authorization", auth.to_owned()), ("Depth", "1".into()), ("Content-Type", "application/xml; charset=utf-8".into())];
    http.send(method, base, &headers, Some(body.as_bytes().to_vec()))
}

fn status<'a>(item: roxmltree::Node<'a, '_>) -> Option<&'a str> {
    item.children().find(|node| node.has_tag_name((DAV, "status")))?.text()?.split_whitespace().nth(1)
}

pub(super) fn calendars(http: &Http, auth: &str, home: &Url) -> Result<BTreeMap<String, String>> {
    let body = r#"<d:propfind xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:prop><d:resourcetype/><d:displayname/></d:prop></d:propfind>"#;
    let response = request(http, auth, "PROPFIND", home.as_str(), body)?;
    let xml = dav::multistatus(&response)?;
    let mut calendars = BTreeMap::new();
    for item in xml.root_element().children().filter(|node| node.has_tag_name((DAV, "response"))) {
        let mut calendar = false;
        let mut name = "";
        for stat in item.children().filter(|node| node.has_tag_name((DAV, "propstat")) && status(*node) == Some("200")) {
            for node in stat.descendants() {
                if node.has_tag_name((CAL, "calendar")) { calendar = true; }
                if node.has_tag_name((DAV, "displayname")) { name = node.text().unwrap_or_default(); }
            }
        }
        if !calendar { continue; }
        let href = item.children().find(|node| node.has_tag_name((DAV, "href"))).and_then(|node| node.text()).ok_or_else(remote_error)?;
        let url = dav::resource(home.as_str(), href.trim().trim_end_matches('/'))?;
        if calendars.insert(format!("{url}/"), name.into()).is_some() { return Err(remote_error()); }
    }
    Ok(calendars)
}

pub(super) fn resolve(http: &Http, auth: &str, account: &mut Account) -> Result<()> {
    let root = dav::address(&format!("{}/", account.calendar.trim_end_matches('/')), None)?;
    let home = dav::address("../", Some(&root))?;
    let available = calendars(http, auth, &home)?;
    let unclear = || SyncError::config(tr("无法核实 QQ 专用日历，已暂停读写。请检查原日历是否存在或重名。"));
    if !available.contains_key(root.as_str()) {
        if !root.path().ends_with(&format!("/fluentcal-{}/", account.info.id)) { return Err(unclear()); }
        let mut candidates = available.into_iter().filter(|(_, name)| name == "FluentCal");
        let (url, _) = candidates.next().ok_or_else(unclear)?;
        if candidates.next().is_some() || account.links.is_empty() { return Err(unclear()); }
        let files = dav::list(http, auth, &url, true)?;
        if !account.links.values().any(|link| link.uid.len() == 32 && link.uid.bytes().all(|ch| ch.is_ascii_hexdigit())
            && files.contains_key(&format!("{url}{}.ics", link.uid))) { return Err(unclear()); }
        account.calendar = url;
    }
    for link in account.links.values_mut() {
        if link.original_uid.is_empty() { link.original_uid = link.uid.clone(); }
    }
    Ok(())
}

pub(super) fn etag(raw: &str) -> Result<String> {
    let tag = raw.trim();
    if !tag.is_empty() && tag.len() <= 32 && tag.bytes().all(|ch| ch.is_ascii_digit()) { return Ok(format!("\"{tag}\"")); }
    if tag.len() > 2 && tag.starts_with('"') && tag.ends_with('"') && tag[1..tag.len() - 1].bytes().all(|ch| ch.is_ascii_graphic() && ch != b'"') {
        return Ok(tag.to_owned());
    }
    Err(remote_error())
}

pub(super) struct Item {
    tag: String,
    pub body: Vec<u8>,
}

impl Item {
    pub fn version(&self) -> String { format!("{}:{}", self.tag, digest(&self.body)) }
}

pub(super) fn condition(version: &str) -> Result<String> {
    let (tag, hash) = version.rsplit_once(':').ok_or_else(conflict)?;
    if hash.len() != 64 || !hash.bytes().all(|ch| ch.is_ascii_hexdigit()) { return Err(conflict()); }
    etag(tag)
}

fn batch(http: &Http, auth: &str, base: &str, urls: &[String]) -> Result<BTreeMap<String, Option<Item>>> {
    let base = format!("{}/", base.trim_end_matches('/'));
    let mut refs = String::new();
    let mut requested = BTreeSet::new();
    for url in urls {
        let url = dav::resource(&base, url)?;
        let path = dav::address(&url, None)?.path().replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        refs.push_str(&format!("<d:href>{path}</d:href>"));
        requested.insert(url);
    }
    let body = format!(r#"<?xml version="1.0" encoding="utf-8"?><c:calendar-multiget xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:prop><d:getetag/><c:calendar-data/></d:prop>{refs}</c:calendar-multiget>"#);
    let response = request(http, auth, "REPORT", &base, &body)?;
    let xml = dav::multistatus(&response)?;
    let mut items = BTreeMap::new();
    for item in xml.root_element().children().filter(|node| node.has_tag_name((DAV, "response"))) {
        let href = item.children().find(|node| node.has_tag_name((DAV, "href"))).and_then(|node| node.text()).ok_or_else(remote_error)?;
        let url = dav::resource(&base, href.trim())?;
        if !requested.remove(&url) { return Err(remote_error()); }
        if matches!(status(item), Some("404" | "410")) {
            if item.children().any(|node| node.has_tag_name((DAV, "propstat"))) { return Err(remote_error()); }
            items.insert(url, None);
            continue;
        }
        if status(item).is_some() { return Err(remote_error()); }
        let (mut tag, mut data) = (None, None);
        for stat in item.children().filter(|node| node.has_tag_name((DAV, "propstat"))) {
            if status(stat) == Some("404") && !stat.descendants().any(|node| node.has_tag_name((DAV, "getetag")) || node.has_tag_name((CAL, "calendar-data"))) { continue; }
            if status(stat) != Some("200") { return Err(remote_error()); }
            for node in stat.descendants() {
                if node.has_tag_name((DAV, "getetag")) {
                    if tag.is_some() { return Err(remote_error()); }
                    tag = Some(etag(node.text().ok_or_else(remote_error)?)?);
                }
                if node.has_tag_name((CAL, "calendar-data")) {
                    if data.is_some() { return Err(remote_error()); }
                    data = node.text().filter(|text| !text.is_empty()).map(|text| text.as_bytes().to_vec());
                }
            }
        }
        items.insert(url, Some(Item { tag: tag.ok_or_else(remote_error)?, body: data.ok_or_else(remote_error)? }));
    }
    if !requested.is_empty() { return Err(remote_error()); }
    Ok(items)
}

pub(super) fn get(http: &Http, auth: &str, base: &str, url: &str) -> Result<Option<Item>> {
    batch(http, auth, base, &[url.into()])?.remove(url).ok_or_else(remote_error)
}

pub(super) fn scan(http: &Http, auth: &str, base: &str, account: &Account, known: BTreeMap<String, &Link>,
                   pending_only: bool, reading: impl Fn(usize)) -> Result<Inventory> {
    let files = dav::list(http, auth, base, true)?;
    let mut found = Inventory::default();
    let mut total = 0;
    let urls: Vec<_> = files.keys().filter(|url| !pending_only || known.get(*url).is_some_and(|link| link.pending)).cloned().collect();
    let mut scanned = 0;
    for chunk in urls.chunks(100) {
        for (url, item) in batch(http, auth, base, chunk)? {
            let item = item.ok_or_else(remote_error)?;
            total += item.body.len();
            if total > 32 * 1024 * 1024 || files[&url] != item.tag { return Err(remote_error()); }
            let previous = known.get(&url);
            let version = item.version();
            if let Some(link) = previous.filter(|link| !link.pending && link.etag == version) {
                found.insert(link.calendar_uid(), &url, &version, None)?;
            } else if let Some(entry) = ical::parse(&item.body, &account.info.options) {
                if previous.is_some_and(|link| link.calendar_uid() != entry.uid) { return Err(conflict()); }
                found.insert(entry.uid.clone(), &url, &version, Some(entry))?;
            } else {
                found.skipped += 1;
                if let Some(link) = previous { found.blocked.insert(link.calendar_uid()); }
            }
        }
        scanned += chunk.len();
        reading(scanned);
    }
    for (url, link) in known {
        let uid = link.calendar_uid();
        if files.contains_key(&url) || found.entries.contains_key(&uid) || (pending_only && !link.pending) { continue; }
        if link.pending || !link.occurrence.is_empty() || found.skipped > 0 || !account.info.policy.deletions
            || !matches!(get(http, auth, base, &url), Ok(None)) {
            found.blocked.insert(uid);
        }
    }
    Ok(found)
}
