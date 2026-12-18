use super::{conflict, events::Event, ical::{self, Entry, Stamp}, incoming::Inventory, remote_error, Account, Link, Options, Result};
use crate::cloud::http::{enc, Resp};
use chrono::{DateTime, Local, NaiveDate, TimeZone, Timelike};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 1024 && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub(super) fn event_id(link: &Link) -> Result<&str> {
    let id = if link.uid.is_empty() { &link.original_uid } else { &link.uid };
    if !valid_id(id) || (!link.remote.is_empty() && link.remote != *id) { return Err(conflict()); }
    Ok(id)
}

fn ordinary(data: &Value) -> bool {
    matches!(data["status"].as_str(), Some("confirmed" | "tentative"))
        && (data["eventType"].is_null() || data["eventType"] == "default")
        && data["recurrence"].is_null() && data["recurringEventId"].is_null() && data["originalStartTime"].is_null()
        && data["attendeesOmitted"] != true && (data["attendees"].is_null() || data["attendees"].as_array().is_some_and(Vec::is_empty))
        && (data["organizer"].is_null() || data["organizer"]["self"] == true)
        && data["locked"] != true && data["endTimeUnspecified"] != true
}

pub(super) fn matches_link(data: &Value, link: &Link) -> bool {
    let Ok(id) = event_id(link) else { return false };
    data["id"] == id && ordinary(data) && (link.uid.is_empty() || data["extendedProperties"]["private"]["fluentcal"] == id)
}

fn stamp(value: &Value) -> Option<Stamp> {
    if let Some(day) = value["date"].as_str() {
        if !value["dateTime"].is_null() { return None; }
        return Some(Stamp::Day(NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?));
    }
    let local = DateTime::parse_from_rfc3339(value["dateTime"].as_str()?).ok()?.with_timezone(&Local);
    if local.second() != 0 || local.nanosecond() != 0 || Local.from_local_datetime(&local.naive_local()).single().is_none() { return None; }
    Some(Stamp::At(local))
}

fn parse(data: &Value, uid: String, options: &Options) -> Option<Entry> {
    if !ordinary(data) { return None; }
    let title = data["summary"].as_str()?.replace(['\r', '\n'], " ");
    let notes = if options.notes && !data["description"].is_null() { data["description"].as_str()?.to_owned() } else { String::new() };
    let mut alarm = None;
    let reminders = &data["reminders"];
    if options.reminders && !reminders["overrides"].is_null() {
        match reminders["overrides"].as_array()?.as_slice() {
            [] => {}
            [item] if item["method"] == "popup" && reminders["useDefault"] != true => {
                alarm = Some(item["minutes"].as_i64().filter(|minutes| (0..=40320).contains(minutes))?);
            }
            _ => return None,
        }
    }
    ical::entry(uid, title, stamp(&data["start"])?, Some(stamp(&data["end"])?), notes, alarm)
}

pub(super) fn matches_upload(body: &[u8], link: &Link, event: &Event, options: &Options) -> Result<bool> {
    let data = serde_json::from_slice(body).map_err(|_| conflict())?;
    let entry = parse(&data, link.calendar_uid(), options).ok_or_else(conflict)?;
    entry.matches(event, options)
}

pub(super) fn patch(body: &[u8], link: &Link, event: &Event, options: &Options) -> Result<Vec<u8>> {
    let data: Value = serde_json::from_slice(body).map_err(|_| conflict())?;
    let original = parse(&data, link.calendar_uid(), options).ok_or_else(conflict)?;
    let dates = ical::adjusted_dates(&original, event, options)?;
    let mut changes = json!({});
    if original.title != event.title { changes["summary"] = json!(event.title); }
    if options.notes && original.notes != event.notes { changes["description"] = json!(event.notes); }
    if options.reminders && original.alarm != event.alarm { changes["reminders"] = event.google_reminders(); }
    if let Some(adjusted) = dates {
        for (field, value) in [("start", adjusted.start), ("end", adjusted.end)] {
            let mut when = if event.all_day { json!({"date":value}) } else { json!({"dateTime":value}) };
            if original.time.is_none() != event.all_day {
                // PATCH merges nested objects. Clear the previous date representation.
                when[if event.all_day { "dateTime" } else { "date" }] = Value::Null;
                if event.all_day { when["timeZone"] = Value::Null; }
            }
            changes[field] = when;
        }
    }
    Ok(changes.to_string().into_bytes())
}

fn collect(item: &Value, id: &str, known: Option<&Link>, options: &Options, found: &mut Inventory) -> Result<()> {
    if item["status"] == "cancelled" && item["recurringEventId"].is_null() { return Ok(()); }
    let uid = known.map_or_else(|| id.to_owned(), Link::calendar_uid);
    let etag = item["etag"].as_str().filter(|tag| tag.len() > 2 && tag.starts_with('"') && tag.ends_with('"'));
    let supported = known.map_or_else(|| item["extendedProperties"]["private"]["fluentcal"].is_null(), |link| matches_link(item, link));
    if let Some(tag) = etag.filter(|_| supported) {
        if known.is_some_and(|link| !link.pending && link.etag == tag) {
            return found.insert(uid, id, tag, None);
        }
        if let Some(entry) = parse(item, uid.clone(), options) {
            return found.insert(uid, id, tag, Some(entry));
        }
    }
    if known.is_some() { found.blocked.insert(uid); } else { found.skipped += 1; }
    Ok(())
}

pub(super) fn fields(options: &Options) -> String {
    let mut fields = String::from("id,etag,status,eventType,summary,start,end,endTimeUnspecified,recurrence,recurringEventId,originalStartTime,attendees(self,responseStatus),attendeesOmitted,organizer(self),locked,extendedProperties(private)");
    if options.notes { fields.push_str(",description"); }
    if options.reminders { fields.push_str(",reminders"); }
    fields
}

pub(super) fn scan(account: &Account, base: &str, reading: impl Fn(usize), get: impl Fn(&str) -> Result<Resp>) -> Result<Inventory> {
    let mut known = BTreeMap::new();
    for link in account.links.values() {
        if known.insert(event_id(link)?, link).is_some() { return Err(conflict()); }
    }
    let fields = enc(&format!("kind,nextPageToken,nextSyncToken,items({})", fields(&account.info.options)));
    let list = format!("{base}?singleEvents=false&showDeleted=true&maxResults=250&fields={fields}");
    let mut sync = account.google_sync_token.as_deref();
    'restart: loop {
        let mut url = list.clone();
        if let Some(token) = sync { url.push_str(&format!("&syncToken={}", enc(token))); }
        let mut page_url = url.clone();
        let mut found = Inventory::default();
        let mut pages = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut total = 0;
        loop {
            let response = get(&page_url)?;
            if response.status == 410 && sync.take().is_some() {
                reading(0);
                continue 'restart;
            }
            total += response.body.len();
            if response.status != 200 || total > 32 * 1024 * 1024 { return Err(remote_error()); }
            let data = response.json().ok_or_else(remote_error)?;
            let items = match data.get("items") {
                Some(Value::Array(items)) => items.as_slice(),
                None if data["kind"] == "calendar#events" => &[],
                _ => return Err(remote_error()),
            };
            for item in items {
                let id = item["id"].as_str().filter(|id| !id.is_empty()).ok_or_else(remote_error)?;
                if !valid_id(id) { found.skipped += 1; continue; }
                if !seen.insert(id.to_owned()) { return Err(conflict()); }
                collect(item, id, known.get(id).copied(), &account.info.options, &mut found)?;
            }
            reading(seen.len());
            match (data.get("nextPageToken"), data.get("nextSyncToken")) {
                (Some(next), None) => {
                    let token = next.as_str().filter(|t| !t.is_empty()).ok_or_else(remote_error)?;
                    if !pages.insert(token.to_owned()) { return Err(remote_error()); }
                    page_url = format!("{url}&pageToken={}", enc(token));
                }
                (None, Some(next)) => {
                    found.google_sync_token = Some(next.as_str().filter(|t| !t.is_empty()).ok_or_else(remote_error)?.to_owned());
                    break;
                }
                _ => return Err(remote_error()),
            }
        }
        for (id, link) in &known {
            if seen.contains(*id) || link.pending { continue; }
            if sync.is_some() {
                found.insert(link.calendar_uid(), id, &link.etag, None)?;
            } else if account.info.policy.deletions && link.occurrence.is_empty() {
                let response = get(&format!("{base}/{}?fields=id,status,recurringEventId", enc(id)))?;
                if matches!(response.status, 404 | 410) { continue; }
                let item = response.json().ok_or_else(remote_error)?;
                if response.status != 200 || item["id"] != *id || item["status"] != "cancelled" || !item["recurringEventId"].is_null() {
                    return Err(remote_error());
                }
            }
        }
        found.google_full_scan = sync.is_none();
        return Ok(found);
    }
}

#[cfg(test)]
mod tests;
