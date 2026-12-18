use super::*;
use crate::{external::tests::account, model::Task};
use std::cell::Cell;

fn response(status: u16, data: Value) -> Result<Resp> {
    Ok(Resp { status, headers: Default::default(), body: data.to_string().into_bytes() })
}

fn event() -> Value {
    json!({"id":"phone1", "etag":"\"v1\"", "status":"confirmed", "summary":"A",
        "start":{"date":"2026-12-10"},"end":{"date":"2026-12-12"}})
}

#[test]
fn invalidated_sync_token_discards_partial_pages_and_restarts() {
    let mut saved = account();
    saved.google_sync_token = Some("old+/=".into());
    let page = Cell::new(0);
    let scanned = std::cell::RefCell::new(Vec::new());
    let found = scan(&saved, "events", |count| scanned.borrow_mut().push(count), |url| {
        let step = page.get();
        page.set(step + 1);
        assert_eq!(url.contains("syncToken=old%2B%2F%3D"), step < 2);
        assert_eq!(url.contains("pageToken=p%2B%2F%3D"), step == 1 || step == 3);
        match step {
            0 => response(200, json!({"items":[event()],"nextPageToken":"p+/="})),
            1 => response(410, Value::Null),
            2 => response(200, json!({"kind":"calendar#events","nextPageToken":"p+/="})),
            3 => response(200, json!({"kind":"calendar#events","nextSyncToken":"new"})),
            _ => panic!("unexpected extra page"),
        }
    }).unwrap();
    assert!(found.entries.is_empty() && found.google_full_scan);
    assert_eq!(*scanned.borrow(), [1, 0, 0, 0]);
    assert_eq!(found.google_sync_token.as_deref(), Some("new"));
}

#[test]
fn incomplete_or_looping_inventory_never_approves_removals() {
    for last in [json!({"items":[]}), json!({"items":[],"nextPageToken":"p"}),
        json!({"items":[],"nextSyncToken":"new","nextPageToken":"q"}), json!({"nextSyncToken":"new"}),
        json!({"items":[event()],"nextSyncToken":"new"}), json!({"items":[{}],"nextSyncToken":"new"})] {
        assert!(scan(&account(), "events", |_| {}, |url| {
            if url.contains("pageToken=") { response(200, last.clone()) }
            else { response(200, json!({"items":[event()],"nextPageToken":"p"})) }
        }).is_err());
    }
}

#[test]
fn full_scan_checks_missing_event_before_treating_it_as_deleted() {
    let mut saved = account();
    saved.info.policy.deletions = true;
    saved.links.insert("task".into(), Link { original_uid:"phone1".into(), ..Default::default() });
    for (status, body, deleted) in [(404, Value::Null, true), (410, Value::Null, true),
        (200, json!({"id":"phone1","status":"cancelled"}), true), (403, Value::Null, false),
        (200, json!({"id":"phone2","status":"cancelled"}), false), (200, event(), false)] {
        let result = scan(&saved, "events", |_| {}, |url| {
            if url.starts_with("events?") { return response(200, json!({"items":[],"nextSyncToken":"new"})); }
            assert!(url.starts_with("events/phone1?"));
            response(status, body.clone())
        });
        assert_eq!(result.is_ok(), deleted);
    }
}

#[test]
fn cancelled_google_event_is_missing_in_full_and_incremental_scans() {
    let mut saved = account();
    saved.info.policy.deletions = true;
    saved.links.insert("task".into(), Link { original_uid:"phone1".into(), ..Default::default() });
    let cancelled = json!({"id":"phone1","status":"cancelled"});
    let full = scan(&saved, "events", |_| {}, |url| {
        assert!(url.starts_with("events?") && !url.contains("syncToken="));
        response(200, json!({"items":[cancelled],"nextSyncToken":"new"}))
    }).unwrap();
    assert!(full.entries.is_empty());
    assert!(full.google_full_scan);

    saved.google_sync_token = Some("cursor".into());
    let incremental = scan(&saved, "events", |_| {}, |url| {
        assert!(url.contains("syncToken=cursor"));
        response(200, json!({"items":[cancelled.clone()],"nextSyncToken":"next"}))
    }).unwrap();
    assert!(incremental.entries.is_empty());
    assert!(!incremental.google_full_scan);
}

#[test]
fn options_control_private_fields_and_only_simple_events_are_supported() {
    let mut item = event();
    item["description"] = json!("private");
    item["reminders"] = json!({"useDefault":false,"overrides":[{"method":"popup","minutes":15}]});
    let options = Options { notes: true, reminders: true, group: None };
    let entry = parse(&item, "phone1".into(), &options).unwrap();
    assert_eq!((entry.notes.as_str(), entry.alarm, entry.end.as_str()), ("private", Some(15), "2026-12-11"));
    let restricted = parse(&item, "phone1".into(), &Options::default()).unwrap();
    assert!(restricted.notes.is_empty() && restricted.alarm.is_none());
    for (key, value) in [("organizer", json!({"self":false})), ("attendees", json!([{"self":true}])),
        ("recurrence", json!(["RRULE:FREQ=DAILY"])), ("recurringEventId", json!("abc")),
        ("eventType", json!("outOfOffice")), ("locked", json!(true)),
        ("reminders", json!({"overrides":[{"method":"email","minutes":30}]}))] {
        let mut unsupported = item.clone();
        unsupported[key] = value;
        assert!(parse(&unsupported, "phone1".into(), &options).is_none());
    }
}

#[test]
fn rescheduling_across_midnight_preserves_duration_and_clears_old_date_format() {
    let mut item = event();
    let start = Local.with_ymd_and_hms(2026, 12, 10, 23, 45, 0).single().unwrap();
    let duration = chrono::Duration::minutes(30);
    item["start"] = json!({"dateTime":start.to_rfc3339()});
    item["end"] = json!({"dateTime":(start + duration).to_rfc3339()});
    let options = Options::default();
    let link = Link { original_uid:"phone1".into(), ..Default::default() };
    let mut task = Task { id:"task".into(), ..Default::default() };
    parse(&item, link.calendar_uid(), &options).unwrap().update(&mut task, &options, None);
    let changes = |original: &Value, task: &Task| -> Value {
        let desired = Event::single(task, &options).unwrap();
        serde_json::from_slice(&patch(&serde_json::to_vec(original).unwrap(), &link, &desired, &options).unwrap()).unwrap()
    };
    task.time = Some("12:00".into());
    let updated = changes(&item, &task);
    let time = |key: &str| DateTime::parse_from_rfc3339(updated[key]["dateTime"].as_str().unwrap()).unwrap();
    assert_eq!(time("end") - time("start"), duration);
    let timed = changes(&event(), &task);
    assert_eq!(timed["start"].get("date"), Some(&Value::Null));
    task.time = None;
    let all_day = changes(&item, &task);
    assert_eq!(all_day["end"], json!({"date":"2026-12-11","dateTime":null,"timeZone":null}));
}
