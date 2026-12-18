use super::*;
use crate::external::{events, tests::{account, change, document}, vault, Choice, Direction, Policy, Report, Request};
use crate::httpd::{listen, Limits, Response};
use crate::store::Store;
use std::sync::{Arc, Mutex};

fn event(id: &str, title: &str, revision: &str) -> Value {
    json!({"id":id,"etag":format!("\"{revision}\""),"status":"confirmed","organizer":{"self":true},
        "summary":title,"start":{"date":"2026-12-10"},"end":{"date":"2026-12-12"}})
}

#[derive(Default)]
struct Calendar {
    progress: Vec<SyncProgress>,
    changes: Vec<Value>,
    token: String,
    current: Value,
    duplicate_id: bool,
    writes: Vec<(String, String, String, Value)>,
    lists: Vec<String>,
}

impl Calendar {
    fn respond(&mut self, request: &crate::httpd::Request) -> Response {
        let mut response = Response::new(200);
        let data = if request.method == "GET" && request.url.starts_with("/events?") {
            self.lists.push(request.url.clone());
            json!({"kind":"calendar#events", "items":self.changes, "nextSyncToken":self.token})
        } else if request.method == "GET" {
            self.current.clone()
        } else {
            let version = request.header("If-Match").unwrap_or_default().to_owned();
            let body = serde_json::from_slice(&request.body).unwrap_or_default();
            self.writes.push((request.method.clone(), request.url.clone(), version, body));
            if request.method == "POST" && self.duplicate_id { return Response::new(409); }
            json!({"etag":"\"written\""})
        };
        response.body = data.to_string().into_bytes();
        response
    }
}

fn exercise(test: impl FnOnce(&Store, &str, &Mutex<Calendar>, &dyn Fn(Request) -> Report)) {
    let mut saved = account();
    saved.info.provider = Provider::Google;
    let calendar = Arc::new(Mutex::new(Calendar { token:"first".into(), ..Default::default() }));
    let handler = calendar.clone();
    let server = listen("127.0.0.1:0", "google-test", Limits::new(32768, 4), move |request| {
        handler.lock().unwrap().respond(request)
    }).unwrap();
    let notify = |update| calendar.lock().unwrap().progress.push(update);
    let client = Client { notify: &notify, provider: Provider::Google, base: format!("http://{}/events", server.addr),
        http: Http::calendar(), auth: "test".into(), options: saved.info.options.clone() };
    let id = &saved.info.id;
    let dir = std::env::temp_dir().join(format!("fluentcal-google-{id}"));
    let store = Store::open(dir.clone()).unwrap();
    vault::save(&dir, &saved).unwrap();
    test(&store, id, &calendar, &|request| {
        let mut saved = vault::load(&dir, id).unwrap();
        let doc = store.snapshot();
        let plan = events::plan(&doc, &saved.info.options, &saved.links, "2026-12-13", id, vault::forwarding_enabled(&dir)).unwrap();
        incoming::run(&mut saved, &store, &doc, plan, &client, request, |a| vault::save(&dir, a), |_| Ok(())).unwrap()
    });
    assert!(store.flush());
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn lost_insert_reply_reuses_the_id_and_checks_the_remote_content() {
    exercise(|store, id, calendar, run| {
        store.put("tasks", document()["tasks"].as_object().unwrap());
        let mut saved = vault::load(&store.dir, id).unwrap();
        saved.info.policy.direction = Direction::Both;
        let mut plan = events::plan(&store.snapshot(), &saved.info.options, &saved.links, "2026-12-13", id, false).unwrap();
        let (key, desired) = plan.writes.pop_first().unwrap();
        let uid = "abc123";
        let pending = Link { uid: uid.into(), task: desired.task.clone(), pending: true,
            hash: desired.signature(), ..Default::default() };
        saved.links.insert(key.clone(), pending);
        vault::save(&store.dir, &saved).unwrap();
        let mut actual = desired.google(uid);
        actual["id"] = json!(uid);
        actual["etag"] = json!("\"found\"");
        actual["status"] = json!("confirmed");
        {
            let mut remote = calendar.lock().unwrap();
            remote.duplicate_id = true;
            remote.current = actual.clone();
            remote.current["summary"] = json!("edited on phone");
        }
        let refused = run(Request::Sync(None));
        assert_eq!((refused.conflicts, refused.written), (1, 0));
        assert!(vault::load(&store.dir, id).unwrap().links[&key].pending);
        calendar.lock().unwrap().current = actual.clone();
        let recovered = run(Request::Sync(None));
        assert_eq!((recovered.conflicts, recovered.linked), (0, 1));
        let saved = vault::load(&store.dir, id).unwrap();
        assert!(!saved.links[&key].pending);
        assert_eq!(saved.links[&key].etag, "\"found\"");
        calendar.lock().unwrap().changes = vec![actual];
        let replay = run(Request::Sync(None));
        assert_eq!((replay.written, replay.downloaded, replay.linked), (0, 0, 1));
        let remote = calendar.lock().unwrap();
        assert_eq!(remote.writes.len(), 2);
        assert!(remote.writes.iter().all(|(method, _, _, value)| method == "POST" && value["id"] == uid));
    });
}

#[test]
fn upgrade_previews_again_after_an_edit_and_preserves_existing_task_ids() {
    exercise(|store, id, calendar, run| {
        store.put("tasks", document()["tasks"].as_object().unwrap());
        let mut saved = vault::load(&store.dir, id).unwrap();
        assert_eq!(saved.info.policy.direction, Direction::Upload);
        let mut plan = events::plan(&store.snapshot(), &saved.info.options, &saved.links, "2026-12-13", id, false).unwrap();
        let (key, original) = plan.writes.pop_first().unwrap();
        let mut link = Link { uid: "uploaded".into(), task: "task".into(), etag: "\"old\"".into(), ..Default::default() };
        link.accept(&original);
        saved.links.insert(key, link);
        vault::save(&store.dir, &saved).unwrap();
        let mut revision = event("uploaded", "手机改期", "v1");
        revision["extendedProperties"] = json!({"private":{"fluentcal":"uploaded"}});
        calendar.lock().unwrap().changes = vec![revision, event("phone1", "手机新增", "v1")];
        let policy = Policy { direction: Direction::Both, ..Default::default() };
        let preview = run(Request::Configure(policy.clone(), None));
        assert_eq!((preview.downloaded, preview.written), (2, 0));
        calendar.lock().unwrap().changes[1] = event("phone1", "最新版本", "v2");
        let stale = run(Request::Configure(policy.clone(), preview.preview));
        assert!(stale.preview.is_some());
        assert_eq!(store.snapshot()["tasks"]["task"]["title"], "测试，task");
        assert!(vault::load(&store.dir, id).unwrap().google_sync_token.is_none());
        let done = run(Request::Configure(policy, stale.preview));
        assert_eq!((done.downloaded, done.linked, done.written), (2, 2, 0));
        let tasks = &store.snapshot()["tasks"];
        assert_eq!(tasks["task"]["title"], "手机改期");
        assert_eq!(tasks["task"]["end"], "2026-12-11");
        assert_eq!(tasks["task"]["notes"], document()["tasks"]["task"]["notes"]);
        let saved = vault::load(&store.dir, id).unwrap();
        let phone = &saved.links.values().find(|link| link.original_uid == "phone1").unwrap().task;
        assert_eq!(tasks[phone]["title"], "最新版本");
        assert!(tasks[phone]["calendarSource"].is_string());
        assert_eq!(saved.google_sync_token.as_deref(), Some("first"));
        change(store, phone, "电脑编辑");
        {
            let mut remote = calendar.lock().unwrap();
            remote.current = remote.changes.pop().unwrap();
            remote.current["description"] = json!("private remote note");
            remote.changes.clear();
            remote.token = "second".into();
        }
        let report = run(Request::Sync(None));
        assert_eq!((report.written, report.downloaded, report.linked), (1, 0, 2));
        let remote = calendar.lock().unwrap();
        assert!(remote.lists.last().unwrap().contains("syncToken=first"));
        assert!(remote.lists.iter().all(|url| !url.contains("description") && !url.contains("reminders")));
        assert_eq!(remote.writes, [("PATCH".into(), "/events/phone1".into(), "\"v2\"".into(), json!({"summary":"电脑编辑"}))]);
    });
}

#[test]
fn paused_forwarding_replays_google_edits_when_resumed() {
    exercise(|store, id, calendar, run| {
        let mut doc = document();
        doc["tasks"]["task"]["calendarSource"] = json!(crate::external::digest(b"qq"));
        store.put("tasks", doc["tasks"].as_object().unwrap());
        vault::set_forwarding(&store.dir, true).unwrap();
        let policy = Policy { direction: Direction::Both, ..Default::default() };
        let preview = run(Request::Configure(policy.clone(), None));
        assert_eq!(run(Request::Configure(policy, preview.preview)).written, 1);
        let saved = vault::load(&store.dir, id).unwrap();
        let uid = &saved.links.values().next().unwrap().uid;
        let mut edited = event(uid, "Google edit", "changed");
        edited["extendedProperties"] = json!({"private":{"fluentcal":uid}});
        {
            let mut remote = calendar.lock().unwrap();
            remote.changes = vec![edited];
            remote.token = "next".into();
        }
        vault::set_forwarding(&store.dir, false).unwrap();
        assert_eq!(run(Request::Sync(None)).downloaded, 0);
        assert_eq!(vault::load(&store.dir, id).unwrap().google_sync_token.as_deref(), Some("first"));
        vault::set_forwarding(&store.dir, true).unwrap();
        assert_eq!(run(Request::Sync(None)).downloaded, 1);
        assert_eq!(store.snapshot()["tasks"]["task"]["title"], "Google edit");
        assert_eq!(vault::load(&store.dir, id).unwrap().google_sync_token.as_deref(), Some("next"));
        assert_eq!(calendar.lock().unwrap().writes.len(), 1);
    });
}

#[test]
fn downloads_never_write_or_forward_events_and_deletions_default_to_off() {
    exercise(|store, id, calendar, run| {
        store.put("tasks", document()["tasks"].as_object().unwrap());
        let mut phone = event("phone1", "phone", "v1");
        phone["description"] = json!("private");
        phone["reminders"] = json!({"overrides":[{"method":"popup","minutes":5}]});
        let mut orphan = event("unknown", "old upload", "old");
        orphan["extendedProperties"] = json!({"private":{"fluentcal":"unknown"}});
        calendar.lock().unwrap().changes = vec![phone, orphan];
        let policy = Policy { direction: Direction::Download, ..Default::default() };
        let preview = run(Request::Configure(policy.clone(), None));
        assert_eq!((preview.downloaded, preview.written), (1, 0));
        let preview_progress = std::mem::take(&mut calendar.lock().unwrap().progress);
        assert_eq!(preview_progress, [SyncProgress::Reading(0), SyncProgress::Reading(2)]);
        let report = run(Request::Configure(policy, preview.preview));
        assert_eq!((report.downloaded, report.linked), (1, 1));
        assert_eq!(calendar.lock().unwrap().progress, [SyncProgress::Reading(0), SyncProgress::Reading(2),
            SyncProgress::Saving(1), SyncProgress::Applying { done: 1, total: 1 }]);
        let saved = vault::load(&store.dir, id).unwrap();
        let task = &saved.links.values().next().unwrap().task;
        let doc = store.snapshot();
        assert!(doc["tasks"][task]["notes"].as_str().unwrap_or_default().is_empty());
        assert!(doc["tasks"][task]["reminders"].as_array().is_none_or(Vec::is_empty));
        let elsewhere = events::plan(&doc, &saved.info.options, &Default::default(), "2026-12-13", "other", false).unwrap();
        assert!(elsewhere.writes.values().all(|event| event.task != *task));
        change(store, task, "edited locally");
        calendar.lock().unwrap().changes = vec![];
        assert_eq!(run(Request::Sync(None)).written, 0);
        calendar.lock().unwrap().changes = vec![json!({"id":"phone1","status":"cancelled"})];
        let report = run(Request::Sync(None));
        assert!(report.review.is_none() && report.remove_here == 0);
        assert_eq!(store.snapshot()["tasks"][task]["title"], "edited locally");
        assert!(calendar.lock().unwrap().writes.is_empty());
    });
}

#[test]
fn event_converted_to_a_meeting_is_never_overwritten_or_removed() {
    exercise(|store, id, calendar, run| {
        let mut phone = event("phone1", "original", "v1");
        calendar.lock().unwrap().changes = vec![phone.clone()];
        let policy = Policy { direction: Direction::Both, deletions: true, ..Default::default() };
        let preview = run(Request::Configure(policy.clone(), None));
        run(Request::Configure(policy, preview.preview));
        let saved = vault::load(&store.dir, id).unwrap();
        let task = &saved.links.values().next().unwrap().task;
        change(store, task, "edited locally");
        phone["attendees"] = json!([{"responseStatus":"accepted"}]);
        phone["etag"] = json!("\"v2\"");
        {
            let mut remote = calendar.lock().unwrap();
            remote.changes = vec![phone];
            remote.token = "second".into();
        }
        let report = run(Request::Sync(None));
        assert_eq!((report.skipped, report.written, report.remove_here), (1, 0, 0));
        assert_eq!(vault::load(&store.dir, id).unwrap().google_sync_token.as_deref(), Some("first"));
        assert!(report.review.is_none() && calendar.lock().unwrap().writes.is_empty());
    });
}

#[test]
fn conflicting_edits_and_deletions_are_replayed_until_confirmed() {
    exercise(|store, id, calendar, run| {
        calendar.lock().unwrap().changes = vec![event("phone1", "one", "v1"), event("phone2", "two", "v1")];
        let policy = Policy { direction: Direction::Both, deletions: true, ..Default::default() };
        let preview = run(Request::Configure(policy.clone(), None));
        assert_eq!(run(Request::Configure(policy, preview.preview)).downloaded, 2);
        let saved = vault::load(&store.dir, id).unwrap();
        let task = |uid| &saved.links.values().find(|link| link.original_uid == uid).unwrap().task;
        change(store, task("phone1"), "PC");
        {
            let mut remote = calendar.lock().unwrap();
            remote.token = "second".into();
            remote.current = remote.changes.pop().unwrap();
            remote.changes = vec![event("phone1", "Web", "v2")];
        }
        let conflict = run(Request::Sync(None)).collision.unwrap();
        assert!(conflict.can_duplicate && conflict.can_upload);
        assert_eq!(vault::load(&store.dir, id).unwrap().google_sync_token.as_deref(), Some("first"));
        let resolved = run(Request::Resolve(conflict.proof, Choice::Mailbox));
        assert_eq!(resolved.downloaded, 1);
        assert_eq!(store.snapshot()["tasks"][task("phone1")]["title"], "Web");
        assert_eq!(store.snapshot()["tasks"][task("phone1")]["progress"], 37);
        store.put("tasks", &serde_json::Map::from_iter([(task("phone2").clone(), Value::Null)]));
        calendar.lock().unwrap().changes = vec![json!({"id":"phone1","status":"cancelled"})];
        let review = run(Request::Sync(None));
        assert_eq!(review.remove_here, 1);
        let (there, token) = review.review.unwrap();
        assert_eq!(there, 1);
        assert!(calendar.lock().unwrap().writes.is_empty());
        assert!(store.snapshot()["tasks"][task("phone1")].is_object());
        let done = run(Request::Sync(Some(token)));
        assert_eq!((done.remove_here, done.deleted, done.linked), (1, 1, 0));
        assert!(store.snapshot()["tasks"][task("phone1")].is_null());
        assert_eq!(calendar.lock().unwrap().writes, [("DELETE".into(), "/events/phone2".into(), "\"v1\"".into(), Value::Null)]);
    });
}
