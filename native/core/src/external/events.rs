use super::{digest, invalid, Link, Options, Result};
use crate::{date, export, model, recur};
use chrono::{Local, NaiveDateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(super) struct Event {
    pub task: String,
    pub occurrence: String,
    pub title: String,
    pub notes: String,
    pub start: String,
    pub end: String,
    pub all_day: bool,
    pub alarm: Option<i64>,
}

fn utc(day: &str, time: &str) -> Result<chrono::DateTime<Utc>> {
    let local = NaiveDateTime::parse_from_str(&format!("{day} {time}"), "%Y-%m-%d %H:%M").map_err(|_| invalid())?;
    Local.from_local_datetime(&local).earliest().map(|value| value.to_utc()).ok_or_else(invalid)
}

impl Event {
    pub fn single(task: &model::Task, options: &Options) -> Result<Self> {
        let occurrence = recur::occurrences(task, &task.start, &task.start, 1).pop().ok_or_else(invalid)?;
        Self::from(occurrence, options)
    }

    fn from(occ: recur::Occurrence<'_>, options: &Options) -> Result<Self> {
        let task = occ.task;
        let time = task.time.as_deref().filter(|time| !time.is_empty());
        let (start, end) = if let Some(time) = time {
            let begin = utc(&occ.start, time)?;
            let finish = if occ.start == occ.end { begin + chrono::Duration::hours(1) } else { utc(&occ.end, time)? };
            let format = |value: chrono::DateTime<Utc>| value.format("%Y-%m-%dT%H:%M:%SZ").to_string();
            (format(begin), format(finish))
        } else {
            (occ.start, date::add_days(&occ.end, 1))
        };
        let alarm = if options.reminders && !occ.done {
            task.reminders.iter().flatten().copied().filter(|minutes| (0..=40320).contains(minutes)).min()
        } else { None };
        Ok(Self {
            task: task.id.clone(), occurrence: if task.repeat.is_some() { occ.date } else { String::new() },
            title: task.title.replace(['\r', '\n'], " "),
            notes: if options.notes { task.notes.clone().unwrap_or_default() } else { String::new() },
            start, end, all_day: time.is_none(), alarm,
        })
    }

    pub fn signature(&self) -> String {
        digest(&serde_json::to_vec(self).unwrap())
    }

    pub fn google_reminders(&self) -> Value {
        let alarms: Vec<_> = self.alarm.iter().map(|minutes| json!({"method":"popup", "minutes":minutes})).collect();
        json!({"useDefault":false,"overrides":alarms})
    }

    pub fn google(&self, uid: &str) -> Value {
        let when = |value: &str| if self.all_day { json!({"date":value}) } else { json!({"dateTime":value}) };
        json!({"summary":self.title,"description":self.notes,"start":when(&self.start),"end":when(&self.end),
            "reminders":self.google_reminders(),"extendedProperties":{"private":{"fluentcal":uid}},"transparency":"transparent"})
    }

    pub fn graph(&self) -> Value {
        let when = |value: &str| {
            let stamp = if self.all_day { format!("{value}T00:00:00") } else { value.trim_end_matches('Z').to_owned() };
            json!({"dateTime":stamp,"timeZone":"UTC"})
        };
        json!({"subject":self.title,"body":{"contentType":"text","content":self.notes},"start":when(&self.start),"end":when(&self.end),
            "isAllDay":self.all_day,"showAs":"free","isReminderOn":self.alarm.is_some(),"reminderMinutesBeforeStart":self.alarm.unwrap_or(0)})
    }

    pub fn ics(&self, uid: &str) -> Vec<u8> {
        self.calendar(&format!("{uid}@fluentcal"))
    }

    pub fn calendar(&self, uid: &str) -> Vec<u8> {
        let mut lines = header();
        self.append_to(&mut lines, uid, &export::stamp(date::now_ms()));
        lines.push("END:VCALENDAR".into());
        encode(&lines).into_bytes()
    }

    fn append_to(&self, lines: &mut Vec<String>, uid: &str, stamp: &str) {
        let when = |value: &str| {
            let kind = if self.all_day { ";VALUE=DATE" } else { "" };
            format!("{kind}:{}", value.replace(['-', ':'], ""))
        };
        lines.extend(["BEGIN:VEVENT".into(),format!("UID:{uid}"),format!("DTSTAMP:{stamp}"),
            format!("DTSTART{}",when(&self.start)),format!("DTEND{}",when(&self.end)),"TRANSP:TRANSPARENT".into(),
            format!("SUMMARY:{}", export::esc(&self.title))]);
        if !self.notes.is_empty() { lines.push(format!("DESCRIPTION:{}", export::esc(&self.notes))); }
        if let Some(minutes) = self.alarm {
            lines.extend(["BEGIN:VALARM".into(),"ACTION:DISPLAY".into(),format!("TRIGGER:-PT{minutes}M"),"DESCRIPTION:FluentCal".into(),"END:VALARM".into()]);
        }
        lines.push("END:VEVENT".into());
    }
}

fn header() -> Vec<String> {
    vec!["BEGIN:VCALENDAR".into(), "VERSION:2.0".into(), "PRODID:-//FluentCal//Calendar//EN".into()]
}

fn encode(lines: &[String]) -> String {
    lines.iter().map(|line| export::fold(line)).collect::<Vec<_>>().join("\r\n") + "\r\n"
}

pub fn google_ics(doc: &Value, options: &Options) -> Result<(usize, Vec<u8>)> {
    use crate::{cloud::SyncError, i18n::tr};
    let events = plan(doc, options, &BTreeMap::new(), &date::today(), "", false)?.writes;
    if events.is_empty() { return Err(SyncError::config(tr("所选范围没有可导出的日程，请换一个分组。"))); }
    let mut lines = header();
    let stamp = export::stamp(date::now_ms());
    for (key, event) in &events {
        event.append_to(&mut lines, &format!("{key}@fluentcal"), &stamp);
    }
    lines.push("END:VCALENDAR".into());
    let bytes = encode(&lines).into_bytes();
    if bytes.len() > 1_000_000 {
        return Err(SyncError::config(tr("Google 导入文件不能超过 1 MB。请缩小分组范围或关闭备注。")));
    }
    Ok((events.len(), bytes))
}

#[derive(Default)]
pub(super) struct Plan {
    pub writes: BTreeMap<String, Event>,
    pub removals: BTreeSet<String>,
    pub forwarded_sources: BTreeMap<String, String>,
    pub paused: BTreeSet<String>,
    pub review: bool,
    pub skipped: usize,
    pub undated: usize,
}

pub(super) fn key(task: &str, occurrence: &str) -> String {
    digest(&serde_json::to_vec(&(task, occurrence)).unwrap())
}

pub(super) fn plan(doc: &Value, options: &Options, links: &BTreeMap<String, Link>, today: &str,
                   account_id: &str, forwarding: bool) -> Result<Plan> {
    let mut plan = Plan::default();
    let first = date::add_days(today, -30);
    let last = date::add_days(today, 180);
    let raw = doc["tasks"].as_object().ok_or_else(invalid)?;
    let mut wanted = BTreeSet::new();
    let source = digest(account_id.as_bytes());
    for (id, value) in raw {
        let task: model::Task = serde_json::from_value(value.clone()).map_err(|_| invalid())?;
        if task.id.is_empty() || &task.id != id { return Err(invalid()); }
        let origin = value.get("calendarSource").filter(|origin| *origin != &source);
        if (origin.is_some() && !forwarding) || task.is_sample() || options.group.as_ref().is_some_and(|group| group != task.group_id.as_deref().unwrap_or("")) {
            plan.skipped += 1;
            continue;
        }
        if task.flex.is_some() {
            plan.undated += 1;
            plan.skipped += 1;
            continue;
        }
        if let Some(origin) = origin {
            let Some(origin) = origin.as_str() else { plan.skipped += 1; continue };
            plan.forwarded_sources.insert(id.clone(), origin.to_owned());
        }
        if !date::is_iso_date(&task.start) || !date::is_iso_date(recur::task_end(&task)) || task.repeat.as_ref().is_some_and(|rule| rule.freq.is_none()) {
            return Err(invalid());
        }
        let occurrences = if task.repeat.is_none() {
            recur::occurrences(&task, &task.start, &task.start, 1)
        } else {
            recur::occurrences(&task, &first, &last, 801)
        };
        if occurrences.len() > 800 { return Err(invalid()); }
        if occurrences.is_empty() { plan.skipped += 1; }
        for occurrence in occurrences {
            let event = Event::from(occurrence, options)?;
            let key = key(&event.task, &event.occurrence);
            wanted.insert(key.clone());
            if !links.get(&key).is_some_and(|link| link.hash == event.signature() && !link.pending) {
                plan.writes.insert(key, event);
            }
        }
    }
    for (key, link) in links {
        // Keep the mapping while paused, including after the local task has been deleted.
        let foreign = raw.get(&link.task).and_then(|value| value.get("calendarSource")).is_some_and(|origin| origin != &source);
        if (link.forwarded_from.is_some() && !forwarding) || (foreign && !plan.forwarded_sources.contains_key(&link.task)) {
            plan.paused.insert(key.clone());
            plan.writes.remove(key);
            continue;
        }
        if wanted.contains(key) || (!link.occurrence.is_empty() && link.occurrence < first) { continue; }
        if link.uid.is_empty() || link.forwarded_from.is_some() { plan.review = true; }
        if !raw.contains_key(&link.task) && doc["meta"]["tasks"].get(&link.task).and_then(Value::as_i64).is_none() { plan.review = true; }
        plan.removals.insert(key.clone());
    }
    plan.review |= plan.removals.len() > 1 || (raw.is_empty() && !plan.removals.is_empty());
    Ok(plan)
}
