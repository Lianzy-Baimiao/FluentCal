use super::{check, conflict, qq, remote_error, Account, Http, Link, Provider, Result, SyncError};
use crate::{cloud::http::Resp, i18n::tr};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::collections::BTreeMap;
use url::Url;

const QQ: &str = "https://dav.qq.com/calendar/";
pub(super) const DAV: &str = "DAV:";
pub(super) const CAL: &str = "urn:ietf:params:xml:ns:caldav";

pub(super) fn basic(account: &Account) -> String {
    format!("Basic {}", STANDARD.encode(format!("{}:{}", account.login, account.secret)))
}

pub(super) fn address(raw: &str, parent: Option<&Url>) -> Result<Url> {
    let url = match parent {
        Some(base) => base.join(raw),
        None => Url::parse(raw),
    }.map_err(|_| remote_error())?;
    let testing = cfg!(test) && url.scheme() == "http" && url.host_str() == Some("127.0.0.1");
    if (!testing && url.scheme() != "https") || !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some()
        || parent.is_some_and(|base| base.origin() != url.origin()) {
        return Err(SyncError::config(tr("请使用同一站点的 HTTPS 日历集合地址")));
    }
    Ok(url)
}

fn propfind(http: &Http, auth: &str, url: &Url) -> Result<Resp> {
    let body = br#"<d:propfind xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:prop><d:current-user-principal/><c:calendar-home-set/><d:resourcetype/></d:prop></d:propfind>"#;
    let response = http.send("PROPFIND", url.as_str(), &[("Authorization", auth.to_owned()), ("Depth", "0".into()), ("Content-Type", "application/xml; charset=utf-8".into())], Some(body.to_vec()))?;
    check(response.status)?;
    Ok(response)
}

fn properties(response: &Resp, url: &Url) -> Result<(Option<Url>, Option<Url>, bool)> {
    let text = std::str::from_utf8(&response.body).map_err(|_| remote_error())?;
    let xml = roxmltree::Document::parse(text).map_err(|_| remote_error())?;
    let mut principal = None;
    let mut home = None;
    let mut calendar = false;
    for stat in xml.descendants().filter(|node| node.has_tag_name((DAV, "propstat"))) {
        let status = stat.children().find(|node| node.has_tag_name((DAV, "status"))).and_then(|node| node.text()).unwrap_or_default();
        if status.split_whitespace().nth(1) != Some("200") { continue; }
        for node in stat.descendants() {
            let href = || node.children().find(|child| child.has_tag_name((DAV, "href"))).and_then(|child| child.text()).map(|path| address(path.trim(), Some(url))).transpose();
            if node.has_tag_name((DAV, "current-user-principal")) { principal = href()?; }
            if node.has_tag_name((CAL, "calendar-home-set")) { home = href()?; }
            if node.has_tag_name((DAV, "resourcetype")) { calendar = node.children().any(|child| child.has_tag_name((CAL, "calendar"))); }
        }
    }
    Ok((principal, home, calendar))
}

pub(super) fn connect(http: &Http, account: &Account, raw: &str) -> Result<String> {
    if account.secret.is_empty() { return Err(SyncError::config(tr("请填写邮箱授权码或应用专用密码"))); }
    let qq = account.info.provider == Provider::Qq;
    let base = address(QQ, None)?;
    let mut url = if qq && raw.is_empty() { base.clone() } else { address(raw, qq.then_some(&base))? };
    if !url.path().ends_with('/') { url.path_segments_mut().map_err(|_| remote_error())?.push(""); }
    let auth = basic(account);
    if qq && !raw.is_empty() {
        let home = address("../", Some(&url))?;
        if !qq::calendars(http, &auth, &home)?.contains_key(url.as_str()) { return Err(remote_error()); }
        return Ok(url.into());
    }
    let (principal, mut home, calendar) = properties(&propfind(http, &auth, &url)?, &url)?;
    if !qq {
        if !calendar { return Err(remote_error()); }
        return Ok(url.into());
    }
    if home.is_none() {
        let principal = principal.ok_or_else(remote_error)?;
        home = properties(&propfind(http, &auth, &principal)?, &principal)?.1;
    }
    let home = home.ok_or_else(remote_error)?;
    let before = qq::calendars(http, &auth, &home)?;
    let mut target = home.clone();
    target.path_segments_mut().map_err(|_| remote_error())?.pop_if_empty().push(&format!("fluentcal-{}", account.info.id)).push("");
    let body = br#"<c:mkcalendar xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:set><d:prop><d:displayname>FluentCal</d:displayname></d:prop></d:set></c:mkcalendar>"#;
    let response = http.send("MKCALENDAR", target.as_str(), &[("Authorization", auth.clone()), ("Content-Type", "application/xml; charset=utf-8".into())], Some(body.to_vec()))?;
    if matches!(response.status, 403 | 405 | 409 | 501) {
        return Err(SyncError::config(tr("服务端不允许新建日历，请手动创建专用日历并填写集合地址")));
    }
    check(response.status)?;
    let after = qq::calendars(http, &auth, &home)?;
    let mut created = after.into_iter().filter(|(url, name)| name == "FluentCal" && !before.contains_key(url));
    let (url, _) = created.next().ok_or_else(remote_error)?;
    if created.next().is_some() { return Err(remote_error()); }
    Ok(url)
}

pub(super) fn verify(body: &[u8], link: &Link) -> Result<()> {
    let entry = super::ical::parse(body, &Default::default()).ok_or_else(conflict)?;
    if entry.uid == link.calendar_uid() { Ok(()) } else { Err(conflict()) }
}

pub(super) fn resource(base: &str, href: &str) -> Result<String> {
    let root = address(&format!("{}/", base.trim_end_matches('/')), None)?;
    let url = address(href, Some(&root))?;
    let name = url.path().strip_prefix(root.path()).ok_or_else(remote_error)?;
    let decoded = crate::cloud::http::dec(name);
    if name.is_empty() || decoded.contains(['/', '\\', '\0']) || matches!(decoded.as_str(), "." | "..") { return Err(remote_error()); }
    Ok(url.into())
}

pub(super) fn multistatus(response: &Resp) -> Result<roxmltree::Document<'_>> {
    check(response.status)?;
    if response.status != 207 || response.header("Content-Range").is_some() || response.header("Link").is_some() { return Err(remote_error()); }
    let text = std::str::from_utf8(&response.body).map_err(|_| remote_error())?;
    let xml = roxmltree::Document::parse(text).map_err(|_| remote_error())?;
    if !xml.root_element().has_tag_name((DAV, "multistatus")) || xml.descendants().any(|node| node.has_tag_name((DAV, "error")) || node.has_tag_name((DAV, "number-of-matches-within-limits"))) { return Err(remote_error()); }
    Ok(xml)
}

pub(super) fn list(http: &Http, auth: &str, base: &str, qq: bool) -> Result<BTreeMap<String, String>> {
    let root = address(&format!("{}/", base.trim_end_matches('/')), None)?;
    let headers = [("Authorization", auth.to_owned()), ("Depth", "1".into()), ("Content-Type", "application/xml; charset=utf-8".into())];
    let body = br#"<d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getetag/></d:prop></d:propfind>"#;
    let mut response = http.send("PROPFIND", root.as_str(), &headers, Some(body.to_vec()))?;
    let report = matches!(response.status, 405 | 501);
    if report {
        let query = br#"<c:calendar-query xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:prop><d:getetag/></d:prop><c:filter><c:comp-filter name="VCALENDAR"><c:comp-filter name="VEVENT"/></c:comp-filter></c:filter></c:calendar-query>"#;
        response = http.send("REPORT", root.as_str(), &headers, Some(query.to_vec()))?;
    }
    let xml = multistatus(&response)?;
    let multi = xml.root_element();
    let mut files = BTreeMap::new();
    let mut found_calendar = false;
    for item in multi.children().filter(|node| node.has_tag_name((DAV, "response"))) {
        let child = |tag: &str| item.children().find(|node| node.has_tag_name((DAV, tag)));
        let href = child("href").and_then(|node| node.text()).ok_or_else(remote_error)?.trim();
        if href.is_empty() || child("status").is_some() { return Err(remote_error()); }
        let url = address(href, Some(&root))?;
        let collection = url.path().trim_end_matches('/') == root.path().trim_end_matches('/');
        let mut etag = None;
        for stat in item.children().filter(|node| node.has_tag_name((DAV, "propstat"))) {
            let status = stat.children().find(|node| node.has_tag_name((DAV, "status"))).and_then(|node| node.text()).ok_or_else(remote_error)?;
            match status.split_whitespace().nth(1) {
                Some("200") => {}
                Some("404") if collection => continue,
                _ => return Err(remote_error()),
            }
            for node in stat.descendants() {
                if collection && node.has_tag_name((CAL, "calendar")) { found_calendar = true; }
                if node.has_tag_name((DAV, "getetag")) { etag = node.text().map(str::trim); }
            }
        }
        if collection { continue; }
        let etag = etag.ok_or_else(remote_error)?;
        let tag = if qq { qq::etag(etag)? } else if etag.starts_with('"') && etag.ends_with('"') && etag.len() > 2 { etag.to_owned() } else { return Err(remote_error()); };
        if files.insert(resource(base, url.as_str())?, tag).is_some() || files.len() > 20000 { return Err(remote_error()); }
    }
    if !qq && !report && !found_calendar && files.is_empty() { return Err(remote_error()); }
    Ok(files)
}

#[test]
fn discovery_rejects_cross_origin_and_non_calendar_collections() {
    let base = address(QQ, None).unwrap();
    assert!(address("//other.invalid/path/", Some(&base)).is_err());
    assert!(address("http://dav.qq.com/", Some(&base)).is_err());
    let response = Resp { status: 207, headers: Default::default(), body: br#"<multistatus xmlns="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><propstat><prop><c:calendar-home-set><href>/home/</href></c:calendar-home-set></prop><status>HTTP/1.1 200 OK</status></propstat><propstat><prop><resourcetype><c:calendar/></resourcetype></prop><status>HTTP/1.1 404 missing</status></propstat></multistatus>"#.to_vec() };
    let (_, home, calendar) = properties(&response, &base).unwrap();
    assert_eq!(home.unwrap().as_str(), "https://dav.qq.com/home/");
    assert!(!calendar);
}
