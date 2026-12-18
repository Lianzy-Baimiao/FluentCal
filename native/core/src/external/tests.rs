use super::*;
use serde_json::json;
use std::cell::{Cell, RefCell};

pub(super) fn account() -> Account {
    Account {
        info: Summary { id: tasks::uid(), provider: Provider::Qq, label: "test".into(), options: Options::default(), enabled: true,
            last_success: 0, linked: 0, calendar_hint: String::new(), policy: Policy::default(), configure_first: false, channel: None, joined: false },
        calendar: "https://example.invalid/calendar/".into(), login: "example".into(), secret: "private-placeholder".into(),
        refresh: String::new(), links: BTreeMap::new(), membership: None, google_sync_token: None,
    }
}

#[test]
fn calendar_hints_distinguish_dav_collections_and_match_outlook_names() {
    let dir = std::env::temp_dir().join(format!("fluentcal-calendar-hints-{}", tasks::uid()));
    for (provider, calendar) in [
        (Provider::Qq, "https://dav.qq.com/private/work/"),
        (Provider::Qq, "https://dav.qq.com/private/home/"),
        (Provider::CalDav, "https://example.invalid/private/work/"),
        (Provider::Outlook, "AAMkAGI-private"),
    ] {
        let mut saved = account();
        saved.info.provider = provider;
        saved.calendar = calendar.into();
        vault::save(&dir, &saved).unwrap();
    }
    let rows = accounts(&dir).unwrap();
    assert_eq!(rows.len(), 4);
    let mut hints = std::collections::BTreeSet::new();
    for row in rows {
        if row.provider == Provider::Outlook {
            assert_eq!(row.calendar_hint, &row.id[..6]);
        } else {
            assert_eq!(row.calendar_hint.len(), 10);
            assert!(row.calendar_hint.bytes().all(|byte| byte.is_ascii_hexdigit()));
            assert!(!serde_json::to_string(&row).unwrap().contains(&row.calendar_hint));
            assert!(hints.insert(row.calendar_hint));
        }
    }
    let reloaded = accounts(&dir).unwrap();
    assert!(reloaded.iter().filter(|row| row.provider.is_dav()).all(|row| hints.contains(&row.calendar_hint)));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn google_calendars_show_distinct_local_ids_without_publishing_them() {
    let dir = std::env::temp_dir().join(format!("fluentcal-google-ids-{}", tasks::uid()));
    for prefix in ["1234567890", "abcdef0123"] {
        let mut saved = account();
        saved.info.provider = Provider::Google;
        saved.calendar = format!("{prefix}-calendar-id");
        vault::save(&dir, &saved).unwrap();
    }
    let rows = accounts(&dir).unwrap();
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert!(matches!(row.calendar_hint.as_str(), "1234567890" | "abcdef0123"));
        assert!(!serde_json::to_string(row).unwrap().contains(&row.calendar_hint));
    }
    assert_ne!(rows[0].calendar_hint, rows[1].calendar_hint);
    std::fs::remove_dir_all(dir).unwrap();
}

pub(super) fn document() -> Value {
    json!({"tasks":{
        "task": {"id":"task","title":"测试，task","start":"2026-12-13","end":"2026-12-14","notes":"private\rATTENDEE:bad","reminders":[20,5]},
        "sample":{"id":"sample","title":"sample","start":"2026-12-13","sample":true},
        "undated":{"id":"undated","title":"todo","start":"","flex":"someday"}
    }})
}

fn plan(account: &Account, doc: &Value) -> events::Plan {
    events::plan(doc, &account.info.options, &account.links, "2026-12-13", &account.info.id, false).unwrap()
}

#[derive(Default)]
struct Server {
    progress: RefCell<Vec<SyncProgress>>,
    offline: Cell<bool>,
    conflict: Cell<bool>,
    writes: Cell<usize>,
    deletes: Cell<usize>,
}

impl Remote for Server {
    fn progress(&self, update: SyncProgress) { self.progress.borrow_mut().push(update); }

    fn write(&self, _: &events::Event, link: &mut Link) -> Result<()> {
        if self.offline.get() { return Err(SyncError::new(ErrKind::Network, "offline")); }
        if self.conflict.get() { return Err(conflict()); }
        link.etag = "\"first\"".into();
        self.writes.set(self.writes.get() + 1);
        Ok(())
    }
    fn delete(&self, _: &Link) -> Result<()> {
        self.deletes.set(self.deletes.get() + 1);
        Ok(())
    }
}

fn run(account: &mut Account, doc: &Value, server: &Server, approval: Option<&str>) -> Result<Report> {
    let changes = plan(account, doc);
    apply(account, changes, Report::default(), approval, server, |_| Ok(()), || true)
}

#[test]
fn forwarding_requires_local_consent_and_reuses_the_same_qq_event() {
    with_provider(Provider::Qq, |store, id, calendar| {
        let source = digest(b"google-connection");
        let mut doc = document();
        doc["tasks"]["task"]["calendarSource"] = json!(source);
        store.put("tasks", doc["tasks"].as_object().unwrap());
        let round = || sync(&store.dir, id, store, Request::Sync(None)).unwrap();
        assert_eq!(activate(store, id, Direction::Both, false).written, 0);
        assert!(calendar.lock().unwrap().items.is_empty());
        set_forwarding(&store.dir, true).unwrap();
        assert_eq!(round().written, 1);
        let path = calendar.lock().unwrap().writes[0].clone();
        assert_eq!(round().written, 0);
        set_forwarding(&store.dir, false).unwrap();
        change(store, "task", "Google edit");
        let paused = round();
        assert_eq!((paused.written, paused.deleted, paused.linked), (0, 0, 1));
        set_forwarding(&store.dir, true).unwrap();
        assert_eq!(round().written, 1);
        {
            let mut server = calendar.lock().unwrap();
            assert_eq!(server.writes, [path.clone(), path.clone()]);
            assert_eq!(server.items.len(), 1);
            let text = String::from_utf8(server.items[&path].1.clone()).unwrap();
            assert!(!text.contains("private"));
            server.set(&path, "1700000001", &text.replace("Google edit", "QQ edit"));
        }
        set_forwarding(&store.dir, false).unwrap();
        assert_eq!(round().downloaded, 0);
        assert_eq!(store.snapshot()["tasks"]["task"]["title"], "Google edit");
        set_forwarding(&store.dir, true).unwrap();
        assert_eq!(round().downloaded, 1);
        assert_eq!(store.snapshot()["tasks"]["task"]["title"], "QQ edit");
        assert_eq!(store.snapshot()["tasks"]["task"]["calendarSource"], source);
        assert_eq!(round().written, 0);
    });
}

#[test]
fn forwarding_respects_target_scope_and_protects_paused_copies_after_local_deletion() {
    let mut account = account();
    account.info.provider = Provider::Outlook;
    account.info.options.group = Some("work".into());
    let mut doc = document();
    doc["tasks"]["task"]["calendarSource"] = json!(digest(b"source"));
    let changes = |account: &Account, doc: &Value, enabled| {
        events::plan(doc, &account.info.options, &account.links, "2026-12-13", &account.info.id, enabled).unwrap()
    };
    assert!(changes(&account, &doc, true).writes.is_empty());
    doc["tasks"]["task"]["groupId"] = json!("work");
    let consented = changes(&account, &doc, true);
    let event = consented.writes.values().next().unwrap();
    assert!(event.notes.is_empty() && event.alarm.is_none());
    let server = Server::default();
    apply(&mut account, consented, Report::default(), None, &server, |_| Ok(()), || true).unwrap();
    let account: Account = serde_json::from_slice(&serde_json::to_vec(&account).unwrap()).unwrap();
    doc["tasks"].as_object_mut().unwrap().remove("task");
    doc["meta"]["tasks"]["task"] = json!(123);
    let paused = changes(&account, &doc, false);
    assert!(paused.writes.is_empty() && paused.removals.is_empty());
    let resumed = changes(&account, &doc, true);
    assert_eq!(resumed.removals.len(), 1);
    assert!(resumed.review);
}

#[test]
fn forwarding_never_writes_to_a_download_only_calendar() {
    with_provider(Provider::Qq, |store, id, calendar| {
        let mut doc = document();
        doc["tasks"]["task"]["calendarSource"] = json!(digest(b"other"));
        store.put("tasks", doc["tasks"].as_object().unwrap());
        set_forwarding(&store.dir, true).unwrap();
        assert_eq!(activate(store, id, Direction::Download, false).written, 0);
        assert_eq!(sync(&store.dir, id, store, Request::Sync(None)).unwrap().written, 0);
        assert!(calendar.lock().unwrap().writes.is_empty());
        std::fs::write(store.dir.join("external-calendars/forwarding.json"), "true-broken").unwrap();
        assert!(!forwarding_enabled(&store.dir));
    });
}

#[test]
fn google_initial_upload_continues_in_batches_and_only_sends_changes() {
    let mut account = account();
    account.info.provider = Provider::Google;
    let mut doc = json!({"tasks":{}});
    for number in 1..=91 {
        let id = format!("task-{number}");
        doc["tasks"][&id] = json!({"id":id,"title":"Example","start":"2026-12-13"});
    }
    let server = Server::default();
    let first = run(&mut account, &doc, &server, None).unwrap();
    assert_eq!((first.written, first.more, first.linked), (50, true, 50));
    let expected = (0..=50).map(|done| SyncProgress::Applying { done, total: 91 }).collect::<Vec<_>>();
    assert_eq!(server.progress.take(), expected);
    let second = run(&mut account, &doc, &server, None).unwrap();
    assert_eq!((second.written, second.more, second.linked), (41, false, 91));
    let expected = (0..=41).map(|done| SyncProgress::Applying { done, total: 41 }).collect::<Vec<_>>();
    assert_eq!(server.progress.take(), expected);
    let unchanged = run(&mut account, &doc, &server, None).unwrap();
    assert!(server.progress.take().is_empty());
    assert_eq!((unchanged.written, unchanged.linked), (0, 91));
    doc["tasks"]["task-9"]["title"] = json!("Edited");
    let edited = run(&mut account, &doc, &server, None).unwrap();
    assert_eq!((edited.written, edited.linked), (1, 91));
    assert_eq!((account.links.len(), server.writes.get()), (91, 92));
}

#[test]
fn progress_only_counts_confirmed_changes_after_save() {
    let mut account = account();
    let server = Server::default();
    let doc = document();
    let changes = plan(&account, &doc);
    let save = |a: &Account| if a.linked_count() == 0 { Ok(()) } else { Err(conflict()) };
    assert!(apply(&mut account, changes, Report::default(), None, &server, save, || true).is_err());
    assert_eq!(server.progress.take(), [SyncProgress::Applying { done: 0, total: 1 }]);
    let empty = json!({"tasks":{}});
    let mut changes = plan(&account, &empty);
    changes.review = true;
    let pending = apply(&mut account, changes, Report::default(), None, &server, |_| Ok(()), || true).unwrap();
    assert!(pending.review.is_some());
    assert!(server.progress.take().is_empty());
    let changes = plan(&account, &empty);
    let saved = Report { downloaded: 2, remove_here: 1, ..Default::default() };
    apply(&mut account, changes, saved, Some(&pending.review.unwrap().1), &server, |_| Ok(()), || true).unwrap();
    assert_eq!(server.progress.take(), [SyncProgress::Applying { done: 3, total: 4 }, SyncProgress::Applying { done: 4, total: 4 }]);
}

#[test]
fn google_ics_uses_selected_scope_and_never_forwards_mailbox_imports() {
    let mut doc = document();
    doc["tasks"]["task"]["groupId"] = json!("work");
    doc["tasks"]["other"] = json!({"id":"other","start":"2026-12-11","title":"not selected"});
    doc["tasks"]["mail"] = json!({"id":"mail","start":"2026-12-11","title":"from mailbox","groupId":"work","calendarSource":"private"});
    let mut options = Options { group: Some("work".into()), ..Default::default() };
    let (count, bytes) = google_ics(&doc, &options).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert_eq!(count, 1);
    assert_eq!(text.matches("BEGIN:VEVENT").count(), 1);
    assert!(!text.contains("private") && !text.contains("from mailbox") && !text.contains("not selected"));
    assert!(text.contains("DTEND;VALUE=DATE:20261215") && !text.contains("VALARM"));
    options.group = None;
    options.notes = true;
    let (count, bytes) = google_ics(&doc, &options).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert_eq!(count, 2);
    assert_eq!(text.matches("BEGIN:VCALENDAR").count(), 1);
    assert_eq!(text.matches("END:VEVENT").count(), 2);
    assert!(text.ends_with("END:VCALENDAR\r\n"));
    assert!(text.contains("private\\nATTENDEE:bad") && !text.contains("\r\nATTENDEE:"));
    assert!(!text.contains("from mailbox"));
    doc["tasks"]["task"]["notes"] = json!("a".repeat(1_000_000));
    assert!(google_ics(&doc, &options).unwrap_err().message.contains("1 MB"));
    assert!(google_ics(&json!({"tasks":{}}), &options).is_err());
}

#[test]
fn google_missing_desktop_config_stops_before_opening_browser() {
    let dir = std::env::temp_dir().join(format!("fluentcal-google-missing-{}", tasks::uid()));
    let draft = Draft {
        provider: Provider::Google, label: "Gmail".into(), login: "123-example.apps.googleusercontent.com".into(),
        address: String::new(), secret: String::new(), options: Options::default(), configure_first: false,
    };
    let result = connect(&dir, draft, |_| panic!("opened a browser without a Google desktop client secret"));
    assert_eq!(result.unwrap_err().kind, ErrKind::Config);
    assert!(!dir.exists());
}

#[test]
fn outlook_without_publisher_configuration_never_asks_users_for_a_client_id() {
    if microsoft_client_ready() { return; }
    let dir = std::env::temp_dir().join(format!("fluentcal-outlook-missing-{}", tasks::uid()));
    let draft = Draft {
        provider: Provider::Outlook, label: "Outlook".into(), login: String::new(), address: String::new(),
        secret: String::new(), options: Options::default(), configure_first: false,
    };
    let error = connect(&dir, draft, |_| panic!("opened a browser without a Microsoft client" )).unwrap_err();
    assert_eq!(error.kind, ErrKind::Config);
    assert!(error.message.contains("Outlook"));
    assert!(!dir.exists());
}

struct CalendarExchange<'a> {
    id: &'a str,
    google_secret: Option<&'a str>,
    challenge: std::cell::RefCell<String>,
    redirect: std::cell::RefCell<String>,
    count: Cell<usize>,
}

impl oauth::TokenHttp for CalendarExchange<'_> {
    fn post_form(&self, endpoint: &str, body: String) -> Result<crate::cloud::http::Resp> {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
        let form: BTreeMap<_, _> = url::form_urlencoded::parse(body.as_bytes()).collect();
        assert!(form["client_id"] == self.id);
        if let Some(secret) = self.google_secret {
            assert_eq!(endpoint, "https://oauth2.googleapis.com/token");
            assert!(form["client_secret"] == secret);
        } else {
            assert_eq!(endpoint, "https://login.microsoftonline.com/common/oauth2/v2.0/token");
            assert!(!form.contains_key("client_secret"));
        }
        let payload = if self.count.get() == 0 {
            assert_eq!(form["grant_type"], "authorization_code");
            assert!(form["code"] == "local-test+code" && !form.contains_key("refresh_token"));
            assert_eq!(form["redirect_uri"], *self.redirect.borrow());
            let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(form["code_verifier"].as_bytes()));
            assert_eq!(challenge, *self.challenge.borrow());
            json!({"access_token":"local-first", "refresh_token":"local-renew"})
        } else {
            assert_eq!(form["grant_type"], "refresh_token");
            assert!(form["refresh_token"] == "local-renew" && !form.contains_key("code"));
            if self.google_secret.is_none() {
                json!({"access_token":"local-second", "refresh_token":"local-rotated"})
            } else {
                json!({"access_token":"local-second"})
            }
        };
        self.count.set(self.count.get() + 1);
        Ok(crate::cloud::http::Resp { status: 200, headers: Default::default(), body: payload.to_string().into_bytes() })
    }
}

fn google_exchange(id: &str, secret: &str, bundled: bool) {
    let mut account = account();
    account.info.provider = Provider::Google;
    account.login = id.into();
    account.secret = if bundled { String::new() } else { secret.to_owned() };
    let server = CalendarExchange { id, google_secret: Some(secret), challenge: Default::default(), redirect: Default::default(), count: Cell::new(0) };
    let access = oauth::authorize(&server, &mut account, |address| {
        let url = url::Url::parse(&address).unwrap();
        let query: BTreeMap<_, _> = url.query_pairs().collect();
        assert!(!address.contains(secret) && !query.contains_key("client_secret"));
        assert!(query["client_id"] == id);
        assert_eq!(query["code_challenge_method"], "S256");
        assert_eq!(query["access_type"], "offline");
        server.challenge.replace(query["code_challenge"].to_string());
        server.redirect.replace(query["redirect_uri"].to_string());
        let mut callback = url::Url::parse(&query["redirect_uri"]).unwrap();
        assert_eq!(callback.host_str(), Some("127.0.0.1"));
        callback.query_pairs_mut().append_pair("state", &query["state"]).append_pair("code", "local-test+code");
        let response = Http::calendar().send("GET", callback.as_str(), &[], None).unwrap();
        assert_eq!(response.status, 200);
    }).unwrap();
    assert!(access == "local-first");
    assert!(oauth::refresh(&server, &mut account).unwrap() == "local-second");
    assert!(account.refresh == "local-renew");
    assert_eq!(server.count.get(), 2);
    account.secret.clear();
    account.login = "different-client.apps.googleusercontent.com".into();
    assert_eq!(oauth::refresh(&server, &mut account).unwrap_err().kind, ErrKind::Config);
    assert_eq!(server.count.get(), 2);
}

#[test]
fn outlook_public_client_uses_pkce_and_rotates_its_offline_grant() {
    let mut account = account();
    let id = "12345678-1234-abcd-0000-123456789abc";
    account.info.provider = Provider::Outlook;
    account.login = id.into();
    account.secret.clear();
    let server = CalendarExchange { id, google_secret: None, challenge: Default::default(), redirect: Default::default(), count: Cell::new(0) };
    let access = oauth::authorize(&server, &mut account, |address| {
        let url = url::Url::parse(&address).unwrap();
        assert_eq!(url.host_str(), Some("login.microsoftonline.com"));
        assert_eq!(url.path(), "/common/oauth2/v2.0/authorize");
        let query: BTreeMap<_, _> = url.query_pairs().collect();
        assert!(!query.contains_key("client_secret"));
        assert_eq!(query["client_id"], id);
        assert_eq!(query["scope"], "https://graph.microsoft.com/Calendars.ReadWrite offline_access");
        assert_eq!(query["code_challenge_method"], "S256");
        assert_eq!(query["prompt"], "select_account");
        server.challenge.replace(query["code_challenge"].to_string());
        server.redirect.replace(query["redirect_uri"].to_string());
        let mut callback = url::Url::parse(&query["redirect_uri"]).unwrap();
        assert_eq!(callback.host_str(), Some("localhost"));
        callback.query_pairs_mut().append_pair("state", &query["state"]).append_pair("code", "local-test+code");
        let response = Http::calendar().send("GET", callback.as_str(), &[], None).unwrap();
        assert_eq!(response.status, 200);
    }).unwrap();
    assert_eq!(access, "local-first");
    assert_eq!(oauth::refresh(&server, &mut account).unwrap(), "local-second");
    assert_eq!(account.refresh, "local-rotated");
    assert_eq!(server.count.get(), 2);
}

#[test]
fn google_desktop_exchange_and_refresh_keep_client_configuration_out_of_browser() {
    google_exchange("123-example.apps.googleusercontent.com", "private-placeholder", false);
}

#[test]
fn google_bundled_exchange_requires_a_complete_pair() {
    let id = Provider::Google.client_id();
    let secret = desktop::bundled().map_or("", |client| client.client_secret.as_str());
    assert_eq!(google_client_ready(), oauth::check_google_client(id, secret).is_ok());
    if google_client_ready() {
        google_exchange(id, secret, true);
    } else {
        assert!(id.is_empty());
    }
}

#[test]
fn google_errors_distinguish_configuration_and_expired_grants_without_echoing_server_text() {
    struct Rejected(&'static str, &'static str);
    impl oauth::TokenHttp for Rejected {
        fn post_form(&self, _: &str, _: String) -> Result<crate::cloud::http::Resp> {
            let error = json!({"error":self.0,"error_description":format!("{} private-marker", self.1)});
            Ok(crate::cloud::http::Resp { status: 400, headers: Default::default(), body: error.to_string().into_bytes() })
        }
    }
    let mut account = account();
    account.info.provider = Provider::Google;
    account.login = "123-example.apps.googleusercontent.com".into();
    account.refresh = "local-renew".into();
    for server in [Rejected("invalid_request", "client_secret is missing."), Rejected("invalid_request", "other"),
        Rejected("invalid_client", "wrong client"), Rejected("unauthorized_client", "denied"), Rejected("redirect_uri_mismatch", "wrong redirect")] {
        let error = oauth::refresh(&server, &mut account).unwrap_err();
        assert_eq!(error.kind, ErrKind::Config);
        assert!(!error.message.contains("private-marker"));
    }
    let error = oauth::refresh(&Rejected("invalid_grant", "expired"), &mut account).unwrap_err();
    assert_eq!(error.kind, ErrKind::Auth);
    assert!(!error.message.contains("private-marker"));
    let other = oauth::refresh(&Rejected("unexpected", "provider error"), &mut account).unwrap_err();
    assert_ne!(other.message, error.message);
    assert!(!other.message.contains("private-marker"));
    assert!(account.refresh == "local-renew");
}

#[test]
fn google_cannot_confirm_automatic_sync_without_an_offline_grant() {
    struct NoRefresh;
    impl oauth::TokenHttp for NoRefresh {
        fn post_form(&self, _: &str, _: String) -> Result<crate::cloud::http::Resp> {
            Ok(crate::cloud::http::Resp { status: 200, headers: Default::default(),
                body: json!({"access_token":"temporary", "refresh_token":""}).to_string().into_bytes() })
        }
    }
    let mut account = account();
    account.info.provider = Provider::Google;
    account.login = "123-example.apps.googleusercontent.com".into();
    let error = oauth::refresh(&NoRefresh, &mut account).unwrap_err();
    assert_eq!(error.kind, ErrKind::Auth);
    assert!(!error.message.contains("temporary"));
    account.refresh = "still-valid".into();
    assert!(oauth::refresh(&NoRefresh, &mut account).is_ok());
    assert!(account.refresh == "still-valid");
}

#[test]
fn cancelled_reauthorization_preserves_the_original_connection() {
    cancelled_reauthorization(Provider::Google, "123-example.apps.googleusercontent.com", "accounts.google.com", "127.0.0.1");
    cancelled_reauthorization(Provider::Outlook, "12345678-1234-abcd-0000-123456789abc", "login.microsoftonline.com", "localhost");
}

fn cancelled_reauthorization(provider: Provider, client: &str, host: &str, loopback: &str) {
    let mut original = account();
    original.info.provider = provider;
    original.login = client.into();
    original.calendar = "original-calendar".into();
    original.refresh = "old-test-grant".into();
    original.links.insert("linked".into(), Link { uid: "original-id".into(), ..Link::default() });
    let dir = std::env::temp_dir().join(format!("fluentcal-reauth-{}", original.info.id));
    vault::save(&dir, &original).unwrap();
    let file = dir.join("external-calendars").join(format!("{}.dpapi", original.info.id));
    let before = std::fs::read(&file).unwrap();
    let result = reauthorize(&dir, &original.info.id, |address| {
        let url = url::Url::parse(&address).unwrap();
        assert_eq!(url.host_str(), Some(host));
        assert!(!address.contains(&original.secret) && !address.contains(&original.refresh));
        let query: BTreeMap<_, _> = url.query_pairs().collect();
        if provider == Provider::Google { assert_eq!(query["scope"], "https://www.googleapis.com/auth/calendar.app.created"); }
        assert_eq!(query["code_challenge_method"], "S256");
        let mut callback = url::Url::parse(&query["redirect_uri"]).unwrap();
        assert_eq!(callback.host_str(), Some(loopback));
        callback.query_pairs_mut().append_pair("state", &query["state"]).append_pair("error", "access_denied");
        let response = Http::calendar().send("GET", callback.as_str(), &[], None).unwrap();
        assert_eq!(response.status, 200);
    });
    assert_eq!(result.unwrap_err().kind, ErrKind::Auth);
    assert_eq!(before, std::fs::read(&file).unwrap());
    assert_eq!(vault::load(&dir, &original.info.id).unwrap().links["linked"].uid, "original-id");
    disconnect(&dir, &original.info.id).unwrap();
    std::fs::remove_dir(dir.join("external-calendars")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn payloads_respect_privacy_dates_and_alarms() {
    let mut account = account();
    let mut doc = document();
    let initial = plan(&account, &doc);
    assert_eq!((initial.writes.len(), initial.skipped, initial.undated), (1, 2, 1));
    let event = initial.writes.values().next().unwrap();
    assert_eq!(event.google("uid")["end"]["date"], "2026-12-15");
    assert_eq!(event.graph()["end"]["dateTime"], "2026-12-15T00:00:00");
    let text = String::from_utf8(event.ics("uid")).unwrap();
    assert!(text.contains("DTEND;VALUE=DATE:20261215"));
    assert!(!text.contains("private") && !text.contains("VALARM"));
    account.info.options = Options { group: Some(String::new()), notes: true, reminders: true };
    doc["tasks"]["task"]["time"] = json!("10:30");
    doc["tasks"]["task"]["end"] = json!("2026-12-13");
    let timed = plan(&account, &doc);
    let event = timed.writes.values().next().unwrap();
    let data = event.google("uid");
    let stamp = |field: &str| chrono::DateTime::parse_from_rfc3339(data[field]["dateTime"].as_str().unwrap()).unwrap();
    assert_eq!((stamp("end") - stamp("start")).num_minutes(), 60);
    assert_eq!(event.graph()["reminderMinutesBeforeStart"], 5);
    let bytes = event.ics("uid");
    let link = Link { uid: "uid".into(), ..Link::default() };
    assert!(dav::verify(&bytes, &link).is_ok());
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("private\\nATTENDEE:bad"));
    assert!(dav::verify(text.replace("SUMMARY:", "ATTENDEE:").as_bytes(), &link).is_err());
    account.info.options.group = Some("other".into());
    assert!(plan(&account, &doc).writes.is_empty());
}

#[test]
fn retries_preserve_ids_edits_do_not_duplicate_and_conflicts_remain() {
    let mut account = account();
    let mut doc = document();
    let server = Server::default();
    server.offline.set(true);
    assert!(run(&mut account, &doc, &server, None).is_err());
    assert_eq!(account.linked_count(), 0);
    let uid = account.links.values().next().unwrap().uid.clone();
    server.offline.set(false);
    assert_eq!(run(&mut account, &doc, &server, None).unwrap().written, 1);
    assert_eq!(run(&mut account, &doc, &server, None).unwrap().written, 0);
    doc["tasks"]["task"]["start"] = json!("2026-12-14");
    server.conflict.set(true);
    assert_eq!(run(&mut account, &doc, &server, None).unwrap().conflicts, 1);
    server.conflict.set(false);
    assert_eq!(run(&mut account, &doc, &server, None).unwrap().written, 1);
    assert_eq!(account.links.values().next().unwrap().uid, uid);
    doc["tasks"].as_object_mut().unwrap().remove("task");
    assert!(plan(&account, &doc).review);
    doc["meta"] = json!({"tasks":{"task":123}});
    let deleted = run(&mut account, &doc, &server, None).unwrap();
    assert_eq!((deleted.deleted, deleted.linked), (1, 0));
    assert!(account.links.is_empty());
}

#[test]
fn recurring_skips_exceptions_and_approval_is_bound_to_deletion_set() {
    let mut account = account();
    let mut doc = document();
    doc["tasks"]["task"]["end"] = json!("2026-12-13");
    doc["tasks"]["task"]["repeat"] = json!({"freq":"daily","count":4});
    doc["tasks"]["task"]["exDates"] = json!(["2026-12-14"]);
    let server = Server::default();
    assert_eq!(run(&mut account, &doc, &server, None).unwrap().written, 3);
    let empty = json!({"tasks":{}});
    let (count, proof) = run(&mut account, &empty, &server, None).unwrap().review.unwrap();
    assert_eq!(count, 3);
    doc["tasks"]["task"]["repeat"]["count"] = json!(1);
    assert!(run(&mut account, &doc, &server, Some(&proof)).unwrap().review.is_some());
    assert_eq!(server.deletes.get(), 0);
    assert_eq!(run(&mut account, &empty, &server, Some(&proof)).unwrap().deleted, 3);
}

#[test]
fn vault_encrypts_and_can_pause_and_disconnect() {
    let account = account();
    let dir = std::env::temp_dir().join(format!("fluentcal-external-{}", account.info.id));
    vault::save(&dir, &account).unwrap();
    let file = dir.join("external-calendars").join(format!("{}.dpapi", account.info.id));
    let raw = std::fs::read(file).unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains(&account.secret));
    assert_eq!(vault::load(&dir, &account.info.id).unwrap().secret, account.secret);
    enable(&dir, &account.info.id, false).unwrap();
    assert!(!accounts(&dir).unwrap()[0].enabled);
    let store = crate::store::Store::open(dir.clone()).unwrap();
    assert!(sync(&dir, &account.info.id, &store, Request::Sync(None)).is_err());
    assert!(disconnect(&dir, "../data").is_err());
    disconnect(&dir, &account.info.id).unwrap();
    assert!(accounts(&dir).unwrap().is_empty());
    std::fs::remove_dir(dir.join("external-calendars")).unwrap();
    std::fs::remove_dir(dir.join("backups")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

const SAMPLE: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:qq-original-9@dav\r\nSUMMARY:测试\\,会议\r\nDTSTART;VALUE=DATE:20261214\r\nDTEND;VALUE=DATE:20261216\r\nLOCATION:Room 1\r\nDESCRIPTION:original\\nnote\r\nBEGIN:VALARM\r\nTRIGGER:-PT15M\r\nACTION:DISPLAY\r\nDESCRIPTION:test\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

#[test]
fn reads_qq_dates_and_preserves_unselected_details_when_uploading() {
    let options = Options::default();
    let entry = ical::parse(SAMPLE.as_bytes(), &options).unwrap();
    assert_eq!(entry.start, "2026-12-14");
    assert_eq!(entry.end, "2026-12-15");
    assert_eq!(entry.title, "测试,会议");
    let mut task = crate::model::Task { id: "the-task".into(), notes: Some("secret".into()), ..Default::default() };
    entry.update(&mut task, &options, None);
    task.title = "新名称，测试".repeat(30);
    let event = events::Event::single(&task, &options).unwrap();
    let link = Link { original_uid: entry.uid, ..Default::default() };
    let result = ical::patch(SAMPLE.as_bytes(), &link, &event, &options).unwrap();
    let updated = ical::parse(&result, &options).unwrap();
    assert_eq!(updated.title, task.title);
    let text = String::from_utf8(result).unwrap();
    assert!(text.contains("LOCATION:Room 1") && text.contains("TRIGGER:-PT15M") && text.contains("DESCRIPTION:original\\nnote"));
    assert!(text.find("SUMMARY:").unwrap() < text.find("BEGIN:VALARM").unwrap());
    assert!(!text.contains("secret"));
    let timed = SAMPLE.replace(";VALUE=DATE:20261214", ";TZID=Asia/Shanghai:20261214T151500").replace(";VALUE=DATE:20261216", ";TZID=Asia/Shanghai:20261214T154500");
    let options = Options { notes: true, reminders: true, ..Default::default() };
    let entry = ical::parse(timed.as_bytes(), &options).unwrap();
    let mut local = crate::model::Task { id: "task".into(), ..Default::default() };
    entry.update(&mut local, &options, None);
    assert_eq!(local.notes.as_deref(), Some("original\nnote"));
    assert_eq!(local.reminders, Some(vec![15]));
    assert_eq!(events::Event::single(&local, &options).unwrap().start, "2026-12-14T07:15:00Z");
    local.start = date::add_days(&local.start, 1);
    local.end = local.start.clone();
    let body = ical::patch(timed.as_bytes(), &link, &events::Event::single(&local, &options).unwrap(), &options).unwrap();
    assert!(String::from_utf8(body).unwrap().contains("DTEND:20261215T074500Z"));
    for unsupported in ["ATTENDEE:test", "ORGANIZER:test", "RRULE:FREQ=DAILY", "RECURRENCE-ID:1", "RDATE:1", "STATUS:CANCELLED", "UID:two"] {
        assert!(ical::parse(SAMPLE.replace("LOCATION:Room 1", unsupported).as_bytes(), &options).is_none());
    }
    assert!(ical::parse(timed.replace("Asia/Shanghai", "Unknown/City").as_bytes(), &options).is_none());
}

#[test]
fn older_connections_do_not_opt_in_or_republish_existing_events() {
    let mut account = account();
    account.info.provider = Provider::CalDav;
    let server = Server::default();
    run(&mut account, &document(), &server, None).unwrap();
    let mut raw = serde_json::to_value(&account).unwrap();
    let info = raw["info"].as_object_mut().unwrap();
    info.remove("policy");
    info.remove("configure_first");
    for link in raw["links"].as_object_mut().unwrap().values_mut() {
        link.as_object_mut().unwrap().remove("base");
        link.as_object_mut().unwrap().remove("original_uid");
    }
    let mut restored: Account = serde_json::from_value(raw).unwrap();
    assert_eq!(restored.info.policy.direction, Direction::Upload);
    assert!(!restored.info.configure_first);
    assert_eq!(run(&mut restored, &document(), &server, None).unwrap().written, 0);
    assert_eq!(restored.links.values().next().unwrap().calendar_uid(), account.links.values().next().unwrap().calendar_uid());
}

#[derive(Default)]
pub(super) struct Calendar {
    pub(super) items: BTreeMap<String, (String, Vec<u8>)>,
    pub(super) writes: Vec<String>,
    error: bool,
    incomplete: bool,
    qq: bool,
    ambiguous: bool,
    truncate: bool,
}

impl Calendar {
    pub(super) fn set(&mut self, path: &str, version: &str, text: &str) {
        self.items.insert(path.into(), (format!("\"{version}\""), text.as_bytes().to_owned()));
    }

    fn qq_response(&self, request: &crate::httpd::Request) -> crate::httpd::Response {
        use crate::httpd::Response;
        if request.method == "GET" { return Response::new(404); }
        assert_eq!(request.header("Depth"), Some("1"));
        let mut body = String::from(r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav">"#);
        if request.url == "/" {
            assert_eq!(request.method, "PROPFIND");
            for path in ["/events/", "/duplicate/"].iter().take(if self.ambiguous { 2 } else { 1 }) {
                body += &format!("<d:response><d:href>{path}</d:href><d:propstat><d:prop><d:resourcetype><c:calendar/></d:resourcetype><d:displayname>FluentCal</d:displayname></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>");
            }
        } else {
            assert_eq!(request.url, "/events/");
            let report = request.method == "REPORT";
            let xml = roxmltree::Document::parse(std::str::from_utf8(&request.body).unwrap()).unwrap();
            let urls: Vec<_> = if report {
                assert!(xml.root_element().has_tag_name((dav::CAL, "calendar-multiget")));
                xml.descendants().filter(|node| node.has_tag_name((dav::DAV, "href"))).map(|node| node.text().unwrap()).collect()
            } else { self.items.keys().map(String::as_str).collect() };
            for url in urls {
                if self.incomplete { continue; }
                let Some((tag, data)) = self.items.get(url) else {
                    body += &format!("<d:response><d:href>{url}</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response>");
                    continue;
                };
                let tag = tag.trim_matches('"');
                body += &format!("<d:response><d:href>{url}</d:href><d:propstat><d:prop><d:getetag>{tag}</d:getetag>");
                if report {
                    let text = std::str::from_utf8(data).unwrap();
                    body += &format!("<c:calendar-data><![CDATA[{text}]]></c:calendar-data>");
                }
                body += "</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat>";
                if report { body += "<d:propstat><d:prop/><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>"; }
                body += "</d:response>";
            }
        }
        body += "</d:multistatus>";
        let mut response = Response::new(207);
        response.body = body.into_bytes();
        response
    }

    fn respond(&mut self, request: &crate::httpd::Request) -> crate::httpd::Response {
        use crate::httpd::Response;
        if self.error { return Response::new(503); }
        if self.qq && matches!(request.method.as_str(), "REPORT" | "PROPFIND" | "GET") { return self.qq_response(request); }
        let path = request.url.as_str();
        if request.method == "PROPFIND" {
            assert!(matches!(request.header("Depth"), Some("0" | "1")));
            let mut body = String::from(r#"<d:multistatus xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:response><d:href>/events/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/><c:calendar/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#);
            if !self.incomplete && request.header("Depth") == Some("1") {
                for (url, (tag, _)) in &self.items {
                    body += &format!("<d:response><d:href>{url}</d:href><d:propstat><d:prop><d:getetag>{tag}</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>");
                }
            }
            body += "</d:multistatus>";
            let mut reply = Response::new(207);
            reply.body = body.into_bytes();
            return reply;
        }
        if request.method == "GET" {
            let Some((tag, body)) = self.items.get(path) else { return Response::new(404) };
            let mut reply = Response::new(200);
            reply.body = body.clone();
            reply.headers.push(("ETag", tag.clone()));
            return reply;
        }
        if let Some((tag, _)) = self.items.get(path) {
            if request.header("If-Match") != Some(tag) { return Response::new(412); }
        } else if request.header("If-None-Match") != Some("*") { return Response::new(412); }
        self.writes.push(path.to_owned());
        if request.method == "DELETE" {
            self.items.remove(path);
            return Response::new(204);
        }
        assert_eq!(request.method, "PUT");
        if self.qq {
            let uid = path.trim_start_matches("/events/").trim_end_matches(".ics");
            let original = std::str::from_utf8(&request.body).unwrap();
            if request.header("If-None-Match").is_some() { assert!(original.contains(&format!("UID:{uid}\r\n"))); }
            let text = if self.truncate { original.replace("DESCRIPTION:private", "DESCRIPTION:priv") } else { original.to_owned() };
            self.set(path, "1700000000", &text);
            return Response::new(204);
        }
        let tag = format!("\"changed{}\"", self.writes.len());
        self.items.insert(path.to_owned(), (tag.clone(), request.body.clone()));
        let mut reply = Response::new(201);
        reply.headers.push(("ETag", tag));
        reply
    }
}

const QQ_PATH: &str = "/events/from-web%40qq.ics";

fn with_calendar(test: impl FnOnce(&crate::store::Store, &str, &std::sync::Mutex<Calendar>)) {
    with_provider(Provider::CalDav, test);
}

pub(super) fn with_provider(provider: Provider, test: impl FnOnce(&crate::store::Store, &str, &std::sync::Mutex<Calendar>)) {
    let mut account = account();
    account.info.provider = provider;
    let calendar = std::sync::Arc::new(std::sync::Mutex::new(Calendar::default()));
    if provider == Provider::Qq { calendar.lock().unwrap().qq = true; }
    else { calendar.lock().unwrap().set(QQ_PATH, "one", SAMPLE); }
    let handler = calendar.clone();
    let server = crate::httpd::listen("127.0.0.1:0", "two-way", crate::httpd::Limits::new(32768, 4), move |request| handler.lock().unwrap().respond(request)).unwrap();
    account.calendar = format!("http://{}/events/", server.addr);
    let dir = std::env::temp_dir().join(format!("fluentcal-two-way-{}", account.info.id));
    let store = crate::store::Store::open(dir.clone()).unwrap();
    vault::save(&dir, &account).unwrap();
    test(&store, &account.info.id, &calendar);
    assert!(store.flush());
    std::fs::remove_dir_all(dir).unwrap();
}

fn activate(store: &crate::store::Store, id: &str, direction: Direction, deletions: bool) -> Report {
    let policy = Policy { direction, deletions, ..Default::default() };
    let preview = sync(&store.dir, id, store, Request::Configure(policy.clone(), None)).unwrap();
    let token = preview.preview.unwrap();
    let result = sync(&store.dir, id, store, Request::Configure(policy, Some(token))).unwrap();
    assert!(result.preview.is_none());
    result
}

pub(super) fn change(store: &crate::store::Store, id: &str, title: &str) {
    let mut task = store.snapshot()["tasks"][id].clone();
    task["title"] = json!(title);
    task["progress"] = json!(37);
    task["color"] = json!("blue");
    task["notes"] = json!("private");
    store.put("tasks", &serde_json::Map::from_iter([(id.to_owned(), task)]));
}

#[test]
fn qq_identifies_old_collection_by_unique_name_and_known_resource_without_reuploading() {
    with_provider(Provider::Qq, |store, id, calendar| {
        let mut account = vault::load(&store.dir, id).unwrap();
        let actual = account.calendar.clone();
        account.calendar = actual.replace("/events/", &format!("/fluentcal-{id}/"));
        store.put("tasks", document()["tasks"].as_object().unwrap());
        let changes = plan(&account, &store.snapshot());
        let (key, event) = changes.writes.iter().next().unwrap();
        let uid = tasks::uid().replace('-', "");
        let path = format!("/events/{uid}.ics");
        account.links.insert(key.clone(), Link { uid: uid.clone(), task: event.task.clone(), pending: true, hash: event.signature(), ..Default::default() });
        vault::save(&store.dir, &account).unwrap();
        assert!(sync(&store.dir, id, store, Request::Sync(None)).is_err());
        calendar.lock().unwrap().set(&path, "1700000000", &String::from_utf8(event.calendar(&uid)).unwrap());
        calendar.lock().unwrap().ambiguous = true;
        assert!(sync(&store.dir, id, store, Request::Sync(None)).is_err());
        calendar.lock().unwrap().ambiguous = false;
        let preview = sync(&store.dir, id, store, Request::Configure(Policy { direction: Direction::Both, ..Default::default() }, None)).unwrap();
        assert_eq!((preview.downloaded, preview.written, preview.conflicts), (0, 0, 0));
        assert_eq!(vault::load(&store.dir, id).unwrap().calendar, account.calendar);
        let result = sync(&store.dir, id, store, Request::Sync(None)).unwrap();
        assert_eq!((result.written, result.conflicts), (0, 0));
        let stored = vault::load(&store.dir, id).unwrap();
        assert_eq!(stored.calendar, actual);
        assert_eq!(stored.info.policy.direction, Direction::Upload);
        assert!(!stored.links[key].pending);
        assert_eq!(stored.links[key].calendar_uid(), uid);
        assert_eq!(activate(store, id, Direction::Both, false).downloaded, 0);
        assert!(calendar.lock().unwrap().writes.is_empty());
    });
}

#[test]
fn qq_checks_multiget_content_even_when_the_numeric_tag_stays_the_same() {
    with_provider(Provider::Qq, |store, id, calendar| {
        calendar.lock().unwrap().set(QQ_PATH, "1700000000", SAMPLE);
        let policy = Policy { direction: Direction::Both, deletions: true, ..Default::default() };
        let preview = sync(&store.dir, id, store, Request::Configure(policy.clone(), None)).unwrap();
        calendar.lock().unwrap().set(QQ_PATH, "1700000000", &SAMPLE.replace("测试\\,会议", "New name"));
        let stale = sync(&store.dir, id, store, Request::Configure(policy, preview.preview)).unwrap();
        assert!(stale.preview.is_some());
        assert_eq!(store.snapshot()["tasks"], json!({}));
        assert_eq!(activate(store, id, Direction::Both, true).downloaded, 1);
        let account = vault::load(&store.dir, id).unwrap();
        let task = &account.links.values().next().unwrap().task;
        change(store, task, "Edited here");
        assert_eq!(sync(&store.dir, id, store, Request::Sync(None)).unwrap().written, 1);
        calendar.lock().unwrap().set(QQ_PATH, "1700000000", &SAMPLE.replace("20261214", "20261215"));
        assert_eq!(sync(&store.dir, id, store, Request::Sync(None)).unwrap().downloaded, 1);
        let state = store.snapshot();
        assert_eq!(state["tasks"][task]["start"], "2026-12-15");
        calendar.lock().unwrap().incomplete = true;
        let missing = sync(&store.dir, id, store, Request::Sync(None)).unwrap();
        assert!(missing.review.is_none());
        assert_eq!(store.snapshot(), state);
        calendar.lock().unwrap().incomplete = false;
        store.put("tasks", &serde_json::Map::from_iter([(task.clone(), Value::Null)]));
        let review = sync(&store.dir, id, store, Request::Sync(None)).unwrap().review.unwrap();
        assert_eq!(calendar.lock().unwrap().writes.len(), 1);
        assert_eq!(sync(&store.dir, id, store, Request::Sync(Some(review.1))).unwrap().deleted, 1);
        assert!(calendar.lock().unwrap().items.is_empty());
    });
}

#[test]
fn qq_transports_page_breaks_as_newlines_without_rewriting_local_notes() {
    with_provider(Provider::Qq, |store, id, calendar| {
        let mut account = vault::load(&store.dir, id).unwrap();
        account.info.options.notes = true;
        vault::save(&store.dir, &account).unwrap();
        let mut doc = document();
        let original = "第一页\u{c}第二页\r\n第三页\u{c}最后一行\t备注";
        doc["tasks"]["task"]["notes"] = json!(original);
        store.put("tasks", doc["tasks"].as_object().unwrap());
        assert_eq!(sync(&store.dir, id, store, Request::Sync(None)).unwrap().written, 1);
        {
            let mut server = calendar.lock().unwrap();
            let (path, (_, bytes)) = server.items.first_key_value().unwrap();
            let path = path.clone();
            let text = String::from_utf8(bytes.clone()).unwrap();
            assert!(!text.contains('\u{c}'));
            assert!(text.replace("\r\n ", "").contains("DESCRIPTION:第一页\\n第二页\\n第三页\\n最后一行\t备注"));
            server.set(&path, "1700000001", &text.replace("测试，task", "修改标题"));
        }
        let report = activate(store, id, Direction::Both, false);
        assert_eq!((report.conflicts, report.downloaded, report.written), (0, 1, 0));
        assert_eq!(store.snapshot()["tasks"]["task"]["notes"], original);
        assert_eq!(store.snapshot()["tasks"]["task"]["title"], "修改标题");
        assert_eq!(sync(&store.dir, id, store, Request::Sync(None)).unwrap().written, 0);
        assert_eq!(calendar.lock().unwrap().writes.len(), 1);
    });
}

#[test]
fn qq_partial_note_never_overwrites_the_desktop_or_retries_without_consent() {
    with_provider(Provider::Qq, |store, id, calendar| {
        let mut account = vault::load(&store.dir, id).unwrap();
        account.info.options.notes = true;
        vault::save(&store.dir, &account).unwrap();
        store.put("tasks", document()["tasks"].as_object().unwrap());
        change(store, "task", "Desktop");
        assert_eq!(sync(&store.dir, id, store, Request::Sync(None)).unwrap().written, 1);
        change(store, "task", "Changed");
        calendar.lock().unwrap().truncate = true;
        for _ in 0..2 {
            assert_eq!(sync(&store.dir, id, store, Request::Sync(None)).unwrap().conflicts, 1);
        }
        let conflict = activate(store, id, Direction::Both, false).collision.unwrap();
        assert_ne!(conflict.local, conflict.mailbox);
        assert_eq!(store.snapshot()["tasks"]["task"]["notes"], "private");
        assert_eq!(calendar.lock().unwrap().writes.len(), 2);
        calendar.lock().unwrap().truncate = false;
        let report = sync(&store.dir, id, store, Request::Resolve(conflict.proof, Choice::Local)).unwrap();
        assert_eq!((report.conflicts, report.written), (0, 1));
        assert_eq!(sync(&store.dir, id, store, Request::Sync(None)).unwrap().written, 0);
        assert_eq!(calendar.lock().unwrap().items.len(), 1);
    });
    for bad in ["", "W/\"1\"", "*", "one", "1,2", "\"a\"\"b\""] { assert!(qq::etag(bad).is_err()); }
    assert_eq!(qq::etag("123").unwrap(), "\"123\"");
    assert_eq!(qq::etag("\"rev-1\"").unwrap(), "\"rev-1\"");
}

#[test]
fn preview_is_read_only_rechecks_versions_and_only_download_never_writes() {
    with_calendar(|store, id, calendar| {
        let policy = Policy { direction: Direction::Download, ..Default::default() };
        let initial = std::fs::read(store.dir.join("external-calendars").join(format!("{id}.dpapi"))).unwrap();
        let preview = sync(&store.dir, id, store, Request::Configure(policy.clone(), None)).unwrap();
        assert_eq!((preview.downloaded, preview.written), (1, 0));
        assert_eq!(store.snapshot()["tasks"], json!({}));
        calendar.lock().unwrap().set(QQ_PATH, "two", SAMPLE);
        let updated = sync(&store.dir, id, store, Request::Configure(policy, preview.preview)).unwrap();
        assert!(updated.preview.is_some());
        assert_eq!(initial, std::fs::read(store.dir.join("external-calendars").join(format!("{id}.dpapi"))).unwrap());
        assert_eq!(activate(store, id, Direction::Download, false).downloaded, 1);
        let account = vault::load(&store.dir, id).unwrap();
        let task = &account.links.values().next().unwrap().task;
        let first = store.snapshot();
        assert_eq!(first["tasks"][task]["title"], "测试,会议");
        assert!(first["tasks"][task]["notes"].is_null());
        assert!(!first.to_string().contains("qq-original-9"));
        assert_eq!(super::preview(&first, Options::default()).unwrap(), 0);
        assert_eq!(sync(&store.dir, id, store, Request::Sync(None)).unwrap().downloaded, 0);
        change(store, task, "edited locally");
        assert_eq!(sync(&store.dir, id, store, Request::Sync(None)).unwrap().written, 0);
        calendar.lock().unwrap().items.clear();
        sync(&store.dir, id, store, Request::Sync(None)).unwrap();
        assert_eq!(store.snapshot()["tasks"][task]["title"], "edited locally");
        assert!(calendar.lock().unwrap().writes.is_empty());
    });
}

#[test]
fn two_way_uses_real_href_retains_metadata_and_requires_proof_for_deletion() {
    with_calendar(|store, id, calendar| {
        assert_eq!(activate(store, id, Direction::Both, true).downloaded, 1);
        let account = vault::load(&store.dir, id).unwrap();
        let task = &account.links.values().next().unwrap().task;
        change(store, task, "from desktop");
        assert_eq!(sync(&store.dir, id, store, Request::Sync(None)).unwrap().written, 1);
        {
            let mut remote = calendar.lock().unwrap();
            assert_eq!(remote.writes, vec![QQ_PATH]);
            let body = String::from_utf8(remote.items[QQ_PATH].1.clone()).unwrap();
            assert!(body.contains("SUMMARY:from desktop") && body.contains("UID:qq-original-9@dav"));
            assert!(body.contains("LOCATION:Room 1") && !body.contains("private"));
            remote.set("/events/new.ics", "moved", &body.replace("from desktop", "from web").replace("20261214", "20261215"));
            remote.items.remove(QQ_PATH);
        }
        assert_eq!(sync(&store.dir, id, store, Request::Sync(None)).unwrap().downloaded, 1);
        let doc = store.snapshot();
        assert_eq!(doc["tasks"].as_object().unwrap().len(), 1);
        assert_eq!(doc["tasks"][task]["title"], "from web");
        assert_eq!(doc["tasks"][task]["start"], "2026-12-15");
        assert_eq!(doc["tasks"][task]["color"], "blue");
        assert_eq!(doc["tasks"][task]["progress"], 37);
        assert_eq!(doc["tasks"][task]["notes"], "private");
        calendar.lock().unwrap().error = true;
        assert!(sync(&store.dir, id, store, Request::Sync(None)).is_err());
        calendar.lock().unwrap().error = false;
        calendar.lock().unwrap().incomplete = true;
        assert!(sync(&store.dir, id, store, Request::Sync(None)).is_err());
        assert_eq!(store.snapshot(), doc);
        calendar.lock().unwrap().items.clear();
        let report = sync(&store.dir, id, store, Request::Sync(None)).unwrap();
        assert_eq!(report.remove_here, 1);
        assert_eq!(store.snapshot(), doc);
        sync(&store.dir, id, store, Request::Sync(Some(report.review.unwrap().1))).unwrap();
        assert!(store.snapshot()["tasks"][task].is_null());
        assert!(store.snapshot()["meta"]["tasks"][task].is_number());
        assert!(vault::load(&store.dir, id).unwrap().links.is_empty());
    });
}

#[test]
fn simultaneous_changes_require_an_explicit_current_choice() {
    for choice in [Choice::Mailbox, Choice::Local, Choice::Both] {
        with_calendar(|store, id, calendar| {
            activate(store, id, Direction::Both, false);
            let account = vault::load(&store.dir, id).unwrap();
            let task = &account.links.values().next().unwrap().task;
            let before = store.snapshot();
            change(store, task, "desktop");
            assert!(!store.apply_calendar(&before, serde_json::Map::from_iter([(task.clone(), Value::Null)])));
            calendar.lock().unwrap().set(QQ_PATH, "two", &SAMPLE.replace("测试\\,会议", "web"));
            let report = sync(&store.dir, id, store, Request::Sync(None)).unwrap();
            assert_eq!(report.conflicts, 1);
            assert_eq!(store.snapshot()["tasks"][task]["title"], "desktop");
            calendar.lock().unwrap().set(QQ_PATH, "three", &SAMPLE.replace("测试\\,会议", "web2"));
            let stale = sync(&store.dir, id, store, Request::Resolve(report.collision.unwrap().proof, choice)).unwrap();
            assert_eq!(stale.conflicts, 1);
            assert!(calendar.lock().unwrap().writes.is_empty());
            let resolved = sync(&store.dir, id, store, Request::Resolve(stale.collision.unwrap().proof, choice)).unwrap();
            assert_eq!(resolved.conflicts, 0);
            assert_eq!(store.snapshot()["tasks"][task]["title"], if choice == Choice::Local { "desktop" } else { "web2" });
            assert_eq!(store.snapshot()["tasks"].as_object().unwrap().len(), if choice == Choice::Both { 2 } else { 1 });
            assert_eq!(calendar.lock().unwrap().writes.len(), usize::from(choice == Choice::Local));
        });
    }
}

#[test]
fn existing_upload_changes_in_place_and_both_deletion_directions_are_guarded() {
    with_calendar(|store, id, calendar| {
        calendar.lock().unwrap().items.clear();
        store.put("tasks", document()["tasks"].as_object().unwrap());
        assert_eq!(sync(&store.dir, id, store, Request::Sync(None)).unwrap().written, 1);
        assert_eq!(accounts(&store.dir).unwrap()[0].linked, 1);
        let unchanged = sync(&store.dir, id, store, Request::Sync(None)).unwrap();
        assert_eq!((unchanged.written, unchanged.linked, unchanged.skipped, unchanged.undated), (0, 1, 2, 1));
        let mut original = vault::load(&store.dir, id).unwrap();
        let link = original.links.values_mut().next().unwrap();
        link.base = None;
        let url = format!("/events/{}.ics", link.uid);
        vault::save(&store.dir, &original).unwrap();
        {
            let mut mailbox = calendar.lock().unwrap();
            let text = String::from_utf8(mailbox.items[&url].1.clone()).unwrap();
            mailbox.set(&url, "second", &text.replace("20261213", "20261214"));
        }
        let activated = activate(store, id, Direction::Both, true);
        assert_eq!((activated.downloaded, activated.written), (1, 0));
        assert_eq!(store.snapshot()["tasks"]["task"]["start"], "2026-12-14");
        assert_eq!(store.snapshot()["tasks"].as_object().unwrap().len(), 3);
        assert_eq!(calendar.lock().unwrap().writes.len(), 1);
        store.put("tasks", &serde_json::Map::from_iter([("task".to_owned(), Value::Null)]));
        let review = sync(&store.dir, id, store, Request::Sync(None)).unwrap().review.unwrap();
        assert_eq!(review.0, 1);
        assert!(calendar.lock().unwrap().items.contains_key(&url));
        sync(&store.dir, id, store, Request::Sync(Some(review.1))).unwrap();
        assert!(calendar.lock().unwrap().items.is_empty());
        assert!(vault::load(&store.dir, id).unwrap().links.is_empty());
    });
}

#[test]
fn changed_event_after_deletion_requires_fresh_resolution() {
    with_calendar(|store, id, calendar| {
        activate(store, id, Direction::Both, true);
        let account = vault::load(&store.dir, id).unwrap();
        let task = &account.links.values().next().unwrap().task;
        store.put("tasks", &serde_json::Map::from_iter([(task.clone(), Value::Null)]));
        let review = sync(&store.dir, id, store, Request::Sync(None)).unwrap().review.unwrap();
        calendar.lock().unwrap().set(QQ_PATH, "two", &SAMPLE.replace("测试\\,会议", "revision"));
        let conflict = sync(&store.dir, id, store, Request::Sync(Some(review.1))).unwrap().collision.unwrap();
        assert!(!conflict.can_duplicate);
        assert!(calendar.lock().unwrap().writes.is_empty());
        let report = sync(&store.dir, id, store, Request::Resolve(conflict.proof, Choice::Mailbox)).unwrap();
        assert_eq!(report.downloaded, 1);
        assert_eq!(store.snapshot()["tasks"][task]["title"], "revision");
        change(store, task, "local edit");
        calendar.lock().unwrap().items.clear();
        let conflict = sync(&store.dir, id, store, Request::Sync(None)).unwrap().collision.unwrap();
        let report = sync(&store.dir, id, store, Request::Resolve(conflict.proof, Choice::Mailbox)).unwrap();
        assert_eq!(report.remove_here, 1);
        assert!(report.review.is_none());
        assert!(store.snapshot()["tasks"][task].is_null());
    });
}

#[test]
fn address_scope_and_group_validation_limit_imports() {
    let root = "https://dav.qq.com/calendar/me/";
    for path in ["/outside/test.ics", "//other.invalid/calendar/me/one.ics", "../outside", "bad%2fpath.ics", "bad%5Cpath.ics", "test.ics?account=1"] {
        assert!(dav::resource(root, path).is_err());
    }
    with_calendar(|store, id, _| {
        let mut account = vault::load(&store.dir, id).unwrap();
        account.info.options.group = Some("work".into());
        account.info.configure_first = true;
        vault::save(&store.dir, &account).unwrap();
        assert!(sync(&store.dir, id, store, Request::Sync(None)).is_err());
        let policy = Policy { direction: Direction::Both, target: "work".into(), ..Policy::default() };
        assert!(sync(&store.dir, id, store, Request::Configure(policy.clone(), None)).is_err());
        store.put("groups", &serde_json::Map::from_iter([("work".to_owned(), json!({"id":"work", "name":"work"}))]));
        let preview = sync(&store.dir, id, store, Request::Configure(policy.clone(), None)).unwrap();
        assert_eq!(sync(&store.dir, id, store, Request::Configure(policy, preview.preview)).unwrap().downloaded, 1);
        let snapshot = store.snapshot();
        let task = snapshot["tasks"].as_object().unwrap().values().next().unwrap();
        assert_eq!(task["groupId"], "work");
        assert!(!vault::load(&store.dir, id).unwrap().info.configure_first);
        assert_eq!(sync(&store.dir, id, store, Request::Sync(None)).unwrap().written, 0);
    });
}
