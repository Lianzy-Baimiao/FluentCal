use super::{check, conflict, dav, events::Event, google, ical, incoming, oauth, qq, remote_error, Account, Http, Link, Options, Provider, Remote, Result, SyncProgress};
use crate::cloud::http::{enc, Resp};
use crate::{cloud::{ErrKind, SyncError}, i18n::tr};
use serde_json::{json, Value};
use std::time::{Duration, Instant, SystemTime};

const GOOGLE: &str = "https://www.googleapis.com/calendar/v3/calendars";
const GRAPH: &str = "https://graph.microsoft.com/v1.0/me/calendars";

fn send(provider: Provider, http: &Http, method: &str, url: &str, headers: &[(&str, String)], body: Option<Vec<u8>>) -> Result<Resp> {
    if provider == Provider::Google {
        static LAST: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
        let mut last = LAST.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(previous) = *last {
            std::thread::sleep(Duration::from_millis(500).saturating_sub(previous.elapsed()));
        }
        *last = Some(Instant::now());
    }
    http.send(method, url, headers, body)
}

fn retry_after_secs(response: &Resp) -> u32 {
    let Some(value) = response.header("Retry-After") else { return 0 };
    if let Ok(seconds) = value.parse() { return seconds; }
    httpdate::parse_http_date(value).ok().and_then(|date| date.duration_since(SystemTime::now()).ok())
        .map_or(0, |delay| u32::try_from(delay.as_secs() + 1).unwrap_or(u32::MAX))
}

fn identifier(response: &Resp) -> Result<String> {
    let data = response.json().ok_or_else(remote_error)?;
    data["id"].as_str().filter(|id| !id.is_empty() && !matches!(*id, "." | "..")).map(str::to_owned).ok_or_else(remote_error)
}

fn check_response(provider: Provider, response: &Resp) -> Result<()> {
    if provider == Provider::Outlook && response.status == 429 {
        return Err(SyncError::new(ErrKind::RateLimited { retry_after_secs: retry_after_secs(response) },
            tr("Outlook 暂时限制了请求次数。请稍后重试。")));
    }
    if provider == Provider::Google && matches!(response.status, 403 | 429) {
        let data = response.json().unwrap_or_default();
        let error = &data["error"];
        let reason = error["errors"][0]["reason"].as_str();
        if matches!(reason, Some("quotaExceeded" | "dailyLimitExceeded")) {
            return Err(SyncError::new(ErrKind::Remote, tr("Google 日历已达到使用上限，已停止自动重试。请稍后手动重试。")));
        }
        if response.status == 429 || error["status"] == "RESOURCE_EXHAUSTED"
            || matches!(reason, Some("rateLimitExceeded" | "userRateLimitExceeded")) {
            return Err(SyncError::new(ErrKind::RateLimited { retry_after_secs: retry_after_secs(response) },
                tr("Google 日历暂时限制了请求次数。请稍后重试。")));
        }
        if reason == Some("accessNotConfigured")
            || error["details"].as_array().is_some_and(|details| details.iter().any(|entry| entry["reason"] == "SERVICE_DISABLED")) {
            return Err(SyncError::config(tr("应用的 Google Calendar API 尚未生效。请稍后重试，如仍失败，请联系应用开发者。")));
        }
    }
    check(response.status)
}

fn check_calendar(provider: Provider, calendar: &str, response: &Resp) -> Result<()> {
    if response.status == 404 || (response.status == 200 && identifier(response)? != calendar) {
        let message = if provider == Provider::Outlook {
            tr("找不到原来的 FluentCal 日历。请用最初连接的 Microsoft 账号重新授权。")
        } else {
            tr("找不到原来的 FluentCal 日历。请用最初连接的 Google 账号重新授权。")
        };
        return Err(SyncError::auth(message));
    }
    check_response(provider, response)?;
    if response.status != 200 { return Err(remote_error()); }
    Ok(())
}

pub(super) fn verify_calendar(http: &Http, account: &Account, token: &str) -> Result<()> {
    let provider = account.info.provider;
    let base = match provider {
        Provider::Google => GOOGLE,
        Provider::Outlook => GRAPH,
        _ => return Err(remote_error()),
    };
    let url = format!("{base}/{}", enc(&account.calendar));
    let response = send(provider, http, "GET", &url, &[("Authorization", format!("Bearer {token}"))], None)?;
    check_calendar(provider, &account.calendar, &response)
}

pub(super) fn create_calendar(http: &Http, account: &Account, token: &str) -> Result<String> {
    let (url, body) = if account.info.provider == Provider::Google {
        (GOOGLE, json!({"summary":"FluentCal"}))
    } else {
        (GRAPH, json!({"name":format!("FluentCal {}", &account.info.id[..6])}))
    };
    let headers = [("Authorization", format!("Bearer {token}")), ("Content-Type", "application/json".into())];
    let response = send(account.info.provider, http, "POST", url, &headers, Some(body.to_string().into_bytes()))?;
    check_response(account.info.provider, &response)?;
    identifier(&response)
}

pub(super) struct Client<'a> {
    notify: &'a dyn Fn(SyncProgress),
    provider: Provider,
    base: String,
    auth: String,
    http: Http,
    options: Options,
}

impl<'progress> Client<'progress> {
    pub fn new(account: &Account, notify: &'progress dyn Fn(SyncProgress)) -> Self {
        let provider = account.info.provider;
        let base = match provider {
            Provider::Qq | Provider::CalDav => account.calendar.trim_end_matches('/').to_owned(),
            Provider::Google => format!("{GOOGLE}/{}/events", enc(&account.calendar)),
            Provider::Outlook => format!("{GRAPH}/{}/events", enc(&account.calendar)),
        };
        Self { notify, provider, base, http: Http::calendar(), auth: String::new(), options: account.info.options.clone() }
    }

    pub fn authorize(&mut self, account: &mut Account) -> Result<()> {
        self.auth = match self.provider {
            Provider::Qq | Provider::CalDav => dav::basic(account),
            _ => format!("Bearer {}", oauth::refresh(&self.http, account)?),
        };
        if self.provider == Provider::Qq {
            qq::resolve(&self.http, &self.auth, account)?;
            self.base = account.calendar.trim_end_matches('/').to_owned();
        }
        Ok(())
    }

    fn known<'a>(&self, account: &'a Account) -> Result<std::collections::BTreeMap<String, &'a Link>> {
        let mut known = std::collections::BTreeMap::new();
        for link in account.links.values() {
            if known.insert(self.url(link)?, link).is_some() { return Err(conflict()); }
        }
        Ok(known)
    }

    fn is_dav(&self) -> bool {
        self.provider.is_dav()
    }

    fn url(&self, link: &Link) -> Result<String> {
        let name = match self.provider {
            Provider::Google => enc(google::event_id(link)?),
            Provider::Outlook => enc(&link.remote),
            _ if !link.remote.is_empty() => return dav::resource(&self.base, &link.remote),
            _ => format!("{}.ics", link.uid),
        };
        Ok(format!("{}/{name}", self.base))
    }

    fn version(&self, response: &Resp) -> Option<String> {
        let value = response.json().unwrap_or_default();
        let key = if self.provider == Provider::Outlook { "@odata.etag" } else { "etag" };
        response.header("ETag").or_else(|| value[key].as_str()).filter(|version| {
            let tag = version.strip_prefix("W/").unwrap_or(version);
            tag.len() > 2 && tag.starts_with('"') && tag.ends_with('"') && (!self.is_dav() || tag == *version)
        }).map(str::to_owned)
    }

    fn read(&self, link: &Link) -> Result<Option<(String, Vec<u8>)>> {
        if self.provider == Provider::Outlook && link.remote.is_empty() { return Err(conflict()); }
        let mut url = self.url(link)?;
        if self.provider == Provider::Qq {
            let item = qq::get(&self.http, &self.auth, &self.base, &url)?.ok_or_else(conflict)?;
            dav::verify(&item.body, link)?;
            let version = item.version();
            if !link.etag.is_empty() && link.etag != version { return Err(conflict()); }
            return Ok(Some((version, item.body)));
        }
        if self.provider == Provider::Outlook { url.push_str("?$select=id,transactionId,attendees,type,isCancelled"); }
        if self.provider == Provider::Google { url.push_str(&format!("?fields={}", enc(&google::fields(&self.options)))); }
        let response = send(self.provider, &self.http, "GET", &url, &[("Authorization", self.auth.clone())], None)?;
        if matches!(response.status, 404 | 410) { return Ok(None); }
        check_response(self.provider, &response)?;
        if self.is_dav() {
            dav::verify(&response.body, link)?;
        } else {
            let data = response.json().ok_or_else(remote_error)?;
            let owned = match self.provider {
                Provider::Google => google::matches_link(&data, link),
                Provider::Outlook => data["transactionId"] == link.uid && data["id"] == link.remote && data["type"] == "singleInstance" && data["isCancelled"] == false,
                _ => false,
            };
            if !owned || data["attendees"].as_array().is_some_and(|people| !people.is_empty()) { return Err(conflict()); }
        }
        let version = self.version(&response).ok_or_else(conflict)?;
        if !link.etag.is_empty() && link.etag != version { return Err(conflict()); }
        Ok(Some((version, response.body)))
    }

    fn payload(&self, event: &Event, link: &Link) -> Vec<u8> {
        if self.provider == Provider::Qq { return event.calendar(&link.calendar_uid()); }
        if self.is_dav() { return event.ics(&link.uid); }
        let mut body = if self.provider == Provider::Google { event.google(&link.uid) } else { event.graph() };
        if link.pending {
            let key = if self.provider == Provider::Google { "id" } else { "transactionId" };
            body[key] = Value::String(link.uid.clone());
        }
        body.to_string().into_bytes()
    }
}

impl incoming::Reader for Client<'_> {
    fn scan(&self, account: &Account) -> Result<incoming::Inventory> {
        let reading = |count| self.progress(SyncProgress::Reading(count));
        reading(0);
        if self.provider == Provider::Google {
            return google::scan(account, &self.base, reading, |url| {
                let response = send(self.provider, &self.http, "GET", url, &[("Authorization", self.auth.clone())], None)?;
                if !matches!(response.status, 404 | 410) { check_response(self.provider, &response)?; }
                Ok(response)
            });
        }
        let known = self.known(account)?;
        if self.provider == Provider::Qq {
            let pending_only = account.info.policy.direction == super::Direction::Upload;
            return qq::scan(&self.http, &self.auth, &self.base, account, known, pending_only, reading);
        }
        let files = dav::list(&self.http, &self.auth, &self.base, false)?;
        let mut found = incoming::Inventory::default();
        let mut total = 0usize;
        for (index, (url, etag)) in files.iter().enumerate() {
            let previous = known.get(url);
            if let Some(link) = previous.filter(|link| !link.pending && link.etag == *etag) {
                found.insert(link.calendar_uid(), url, etag, None)?;
                if (index + 1) % 100 == 0 || index + 1 == files.len() { reading(index + 1); }
                continue;
            }
            let response = self.http.send("GET", url, &[("Authorization", self.auth.clone())], None)?;
            check(response.status)?;
            total += response.body.len();
            if response.status != 200 || self.version(&response).as_ref() != Some(etag) || total > 32 * 1024 * 1024 { return Err(remote_error()); }
            if let Some(entry) = ical::parse(&response.body, &self.options) {
                if previous.is_some_and(|link| link.calendar_uid() != entry.uid) { return Err(conflict()); }
                found.insert(entry.uid.clone(), url, etag, Some(entry))?;
            } else {
                found.skipped += 1;
                if let Some(link) = previous { found.blocked.insert(link.calendar_uid()); }
            }
            reading(index + 1);
        }
        for (url, link) in known {
            if files.contains_key(&url) || found.entries.contains_key(&link.calendar_uid()) || link.pending { continue; }
            if found.skipped > 0 || !link.occurrence.is_empty() {
                found.blocked.insert(link.calendar_uid());
                continue;
            }
            let response = self.http.send("GET", &url, &[("Authorization", self.auth.clone())], None)?;
            if !matches!(response.status, 404 | 410) { check(response.status)?; return Err(remote_error()); }
        }
        Ok(found)
    }
}

impl Remote for Client<'_> {
    fn progress(&self, update: SyncProgress) { (self.notify)(update); }

    fn write(&self, event: &Event, link: &mut Link) -> Result<()> {
        let mime = if self.is_dav() { "text/calendar; charset=utf-8" } else { "application/json" };
        let mut headers = vec![("Authorization", self.auth.clone()), ("Content-Type", mime.to_owned())];
        let mut url = self.url(link)?;
        let mut payload = self.payload(event, link);
        let method = if link.pending {
            if self.is_dav() {
                headers.push(("If-None-Match", "*".into()));
                "PUT"
            } else {
                url = self.base.clone();
                "POST"
            }
        } else {
            let (version, body) = self.read(link)?.ok_or_else(conflict)?;
            if self.is_dav() { payload = ical::patch(&body, link, event, &self.options)?; }
            if self.provider == Provider::Google { payload = google::patch(&body, link, event, &self.options)?; }
            headers.push(("If-Match", if self.provider == Provider::Qq { qq::condition(&version)? } else { version }));
            if self.is_dav() { "PUT" } else { "PATCH" }
        };
        let response = send(self.provider, &self.http, method, &url, &headers, Some(payload))?;
        if self.provider == Provider::Qq {
            check(response.status)?;
            link.pending = true;
            link.etag.clear();
            let (version, body) = self.read(link)?.ok_or_else(conflict)?;
            let actual = ical::parse(&body, &self.options).ok_or_else(conflict)?;
            if !actual.matches(event, &self.options)? { return Err(conflict()); }
            link.etag = version;
            link.remote = url;
            return Ok(());
        }
        if link.pending && matches!(response.status, 409 | 412) && self.provider != Provider::Outlook {
            if link.hash != event.signature() { return Err(conflict()); }
            let (version, body) = self.read(link)?.ok_or_else(conflict)?;
            if self.provider == Provider::Google && !google::matches_upload(&body, link, event, &self.options)? { return Err(conflict()); }
            link.etag = version;
            return Ok(());
        }
        check_response(self.provider, &response)?;
        if self.provider == Provider::Outlook && link.pending { link.remote = identifier(&response)?; }
        link.etag.clear();
        link.etag = match self.version(&response) {
            Some(version) => version,
            None => self.read(link)?.ok_or_else(conflict)?.0,
        };
        Ok(())
    }

    fn delete(&self, link: &Link) -> Result<()> {
        let Some((version, _)) = self.read(link)? else { return Ok(()) };
        if link.pending || link.etag.is_empty() { return Err(conflict()); }
        let version = if self.provider == Provider::Qq { qq::condition(&version)? } else { version };
        let response = send(self.provider, &self.http, "DELETE", &self.url(link)?, &[("Authorization", self.auth.clone()), ("If-Match", version)], None)?;
        if self.provider == Provider::Qq {
            check(response.status)?;
            if dav::list(&self.http, &self.auth, &self.base, true)?.contains_key(&self.url(link)?) { return Err(conflict()); }
            return Ok(());
        }
        if matches!(response.status, 404 | 410) { return Ok(()); }
        check_response(self.provider, &response)
    }
}

#[cfg(test)]
mod google_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::external::{events, Options};
    use crate::httpd::{listen, Limits, Response};
    use std::sync::{Arc, Mutex};

    #[test]
    fn google_rate_limits_retry_without_reauthorization() {
        let response = |status, reason: &str| Resp {
            status, headers: Default::default(),
            body: json!({"error":{"errors":[{"reason":reason}]}}).to_string().into_bytes(),
        };
        for reason in ["quotaExceeded", "dailyLimitExceeded"] {
            assert_eq!(check_response(Provider::Google, &response(403, reason)).unwrap_err().kind, ErrKind::Remote);
        }
        for reason in ["rateLimitExceeded", "userRateLimitExceeded"] {
            assert_eq!(check_response(Provider::Google, &response(403, reason)).unwrap_err().kind, ErrKind::RateLimited { retry_after_secs: 0 });
        }
        let mut limited = response(429, "rateLimitExceeded");
        limited.headers.insert("Retry-After", "375".parse().unwrap());
        assert_eq!(check_response(Provider::Google, &limited).unwrap_err().kind, ErrKind::RateLimited { retry_after_secs: 375 });
        assert_eq!(check_response(Provider::Outlook, &limited).unwrap_err().kind, ErrKind::RateLimited { retry_after_secs: 375 });
        limited.headers.insert("Retry-After", httpdate::fmt_http_date(SystemTime::now() + Duration::from_secs(600)).parse().unwrap());
        assert!((598..=601).contains(&retry_after_secs(&limited)));
        assert_eq!(check_response(Provider::Google, &response(403, "forbidden")).unwrap_err().kind, ErrKind::Auth);
        assert_eq!(check_response(Provider::Google, &response(403, "accessNotConfigured")).unwrap_err().kind, ErrKind::Config);
        assert_eq!(check_response(Provider::Outlook, &response(403, "rateLimitExceeded")).unwrap_err().kind, ErrKind::Auth);
    }

    #[test]
    fn outlook_reauthorization_requires_the_original_calendar() {
        let mut response = Resp { status: 200, headers: Default::default(), body: br#"{"id":"original"}"#.to_vec() };
        check_calendar(Provider::Outlook, "original", &response).unwrap();
        assert_eq!(check_calendar(Provider::Outlook, "another", &response).unwrap_err().kind, ErrKind::Auth);
        response.status = 404;
        assert_eq!(check_calendar(Provider::Outlook, "original", &response).unwrap_err().kind, ErrKind::Auth);
        response.status = 204;
        assert!(check_calendar(Provider::Outlook, "original", &response).is_err());
    }

    #[test]
    fn providers_use_the_same_event_and_guard_changes_and_deletion() {
        for provider in [Provider::Google, Provider::Outlook, Provider::CalDav] {
            let dav = matches!(provider, Provider::Qq | Provider::CalDav);
            let seen = Arc::new(Mutex::new(Vec::new()));
            let history = seen.clone();
            let server = listen("127.0.0.1:0", "calendar-test", Limits::new(8192, 4), move |request| {
                let mut calls = history.lock().unwrap();
                calls.push((request.method.clone(), request.url.clone(), request.header("If-Match").unwrap_or_default().to_owned(),
                    request.header("If-None-Match").unwrap_or_default().to_owned(), request.body.clone()));
                let revision = match calls.len() {
                    1 | 2 => "\"one\"",
                    4 => "\"other\"",
                    _ => "\"two\"",
                };
                let mut reply = Response::new(if calls.len() == 1 { 201 } else { 200 });
                reply.headers.push(("ETag", revision.into()));
                reply.body = match provider {
                    Provider::Qq | Provider::CalDav => calls[0].4.clone(),
                    Provider::Google => {
                        let mut item: Value = serde_json::from_slice(&calls[0].4).unwrap();
                        item["status"] = json!("confirmed");
                        item.to_string().into_bytes()
                    }
                    Provider::Outlook => json!({"id":"event-id","transactionId":"123456","type":"singleInstance","isCancelled":false,"attendees":[]}).to_string().into_bytes(),
                };
                reply
            }).unwrap();
            let client = Client { notify: &|_| {}, provider, base: format!("http://{}/events", server.addr), http: Http::calendar(), auth: "test".into(), options: Options::default() };
            let mut link = Link { uid: "123456".into(), pending: true, ..Link::default() };
            let doc = json!({"tasks":{"example":{"id":"example","title":"Example","start":"2026-12-13"}}});
        let plan = events::plan(&doc, &Options::default(), &Default::default(), "2026-12-13", "", false).unwrap();
            let event = plan.writes.values().next().unwrap();
            let started = Instant::now();
            client.write(event, &mut link).unwrap();
            link.pending = false;
            client.write(event, &mut link).unwrap();
            assert_eq!(client.delete(&link).unwrap_err().kind, crate::cloud::ErrKind::Conflict);
            client.delete(&link).unwrap();
            let calls = seen.lock().unwrap();
            assert_eq!(calls.len(), 6);
            if provider == Provider::Google { assert!(started.elapsed() >= Duration::from_millis(2500)); }
            assert_eq!(calls[0].0, if dav { "PUT" } else { "POST" });
            if dav {
                assert_eq!(calls[0].3, "*");
                assert_eq!(calls[0].1, "/events/123456.ics");
            } else {
                let body: Value = serde_json::from_slice(&calls[0].4).unwrap();
                assert_eq!(body[if provider == Provider::Google { "id" } else { "transactionId" }], "123456");
            }
            assert_eq!(calls[2].0, if dav { "PUT" } else { "PATCH" });
            assert_eq!(calls[2].2, "\"one\"");
            assert_eq!(calls[5].0, "DELETE");
            assert_eq!(calls[5].1, calls[2].1);
            assert_eq!(calls[5].2, "\"two\"");
        }
    }
}
