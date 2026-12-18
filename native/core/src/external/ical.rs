use super::{conflict, events::Event, Link, Options, Result};
use crate::{date, export, model::Task};
use chrono::{DateTime, FixedOffset, Local, NaiveDate, NaiveDateTime, TimeZone, Timelike};

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub uid: String,
    pub title: String,
    pub start: String,
    pub end: String,
    pub time: Option<String>,
    pub notes: String,
    pub alarm: Option<i64>,
    duration: Option<chrono::Duration>,
}

fn unescape(input: &str) -> Option<String> {
    let mut output = String::new();
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' { output.push(ch); continue; }
        output.push(match chars.next()? {
            'n' | 'N' => '\n',
            escaped @ ('\\' | ',' | ';') => escaped,
            _ => return None,
        });
    }
    Some(output)
}

fn unfold(body: &[u8]) -> Option<Vec<String>> {
    if body.len() > 1024 * 1024 { return None; }
    let text = std::str::from_utf8(body).ok()?.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    if text.contains(['\r', '\0']) { return None; }
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix([' ', '\t']) { lines.last_mut()?.push_str(rest); }
        else if !line.is_empty() { lines.push(line.to_owned()); }
    }
    Some(lines)
}

fn field(line: &str) -> Option<(String, &str, &str)> {
    let mut quoted = false;
    for (index, ch) in line.char_indices() {
        if ch == '"' { quoted = !quoted; }
        if ch == ':' && !quoted {
            let header = &line[..index];
            let name = header.split(';').next()?.to_ascii_uppercase();
            return Some((name, header, &line[index + 1..]));
        }
    }
    None
}

pub(super) enum Stamp { Day(NaiveDate), At(DateTime<Local>) }

fn stamp(header: &str, value: &str) -> Option<Stamp> {
    let mut zone = None;
    let mut day = value.len() == 8;
    for param in header.split(';').skip(1) {
        let (key, raw) = param.split_once('=')?;
        match key.to_ascii_uppercase().as_str() {
            "TZID" if zone.is_none() => zone = Some(raw.trim_matches('"')),
            "VALUE" if raw.eq_ignore_ascii_case("DATE") => day = true,
            "VALUE" if raw.eq_ignore_ascii_case("DATE-TIME") => day = false,
            _ => return None,
        }
    }
    if day {
        if zone.is_some() || value.len() != 8 { return None; }
        return Some(Stamp::Day(NaiveDate::parse_from_str(value, "%Y%m%d").ok()?));
    }
    let raw = value.strip_suffix('Z').unwrap_or(value);
    if raw.len() != 15 || (value != raw && zone.is_some()) { return None; }
    let time = NaiveDateTime::parse_from_str(raw, "%Y%m%dT%H%M%S").ok()?;
    if time.second() != 0 { return None; }
    let local = match zone {
        None if raw == value => Local.from_local_datetime(&time).single()?,
        None | Some("UTC" | "Etc/UTC" | "GMT") => time.and_utc().with_timezone(&Local),
        Some("Asia/Shanghai" | "Asia/Chongqing" | "China Standard Time" | "Asia/Hong_Kong" | "Asia/Taipei") if raw >= "19920101" => {
            FixedOffset::east_opt(8 * 3600)?.from_local_datetime(&time).single()?.with_timezone(&Local)
        }
        _ => return None,
    };
    if Local.from_local_datetime(&local.naive_local()).single().is_none() { return None; }
    Some(Stamp::At(local))
}

fn alarm_minutes(value: &str) -> Option<i64> {
    let raw = value.strip_prefix("-P").or_else(|| value.strip_prefix('P').filter(|_| value == "PT0S" || value == "PT0M"))?;
    let mut total = 0i64;
    let mut digits = String::new();
    let mut time = false;
    for ch in raw.chars() {
        if ch.is_ascii_digit() { digits.push(ch); continue; }
        if ch == 'T' && !time && digits.is_empty() { time = true; continue; }
        let amount = digits.parse::<i64>().ok()?;
        digits.clear();
        let factor = match (time, ch) {
            (false, 'D') => 1440, (true, 'H') => 60, (true, 'M') => 1,
            (true, 'S') if amount == 0 => 0, _ => return None,
        };
        total = total.checked_add(amount.checked_mul(factor)?)?;
    }
    (digits.is_empty() && raw.ends_with(['D', 'H', 'M', 'S']) && total <= 40320).then_some(total)
}

pub(super) fn parse(body: &[u8], options: &Options) -> Option<Entry> {
    let lines = unfold(body)?;
    if !lines.first()?.eq_ignore_ascii_case("BEGIN:VCALENDAR") || !lines.last()?.eq_ignore_ascii_case("END:VCALENDAR") { return None; }
    let mut stack: Vec<String> = Vec::new();
    let (mut uid, mut title, mut start, mut end, mut notes, mut alarm) = (None, None, None, None, None, None);
    let mut events = 0;
    let mut alarms = 0;
    let mut display = false;
    for line in &lines {
        let (name, header, value) = field(line)?;
        let parent = stack.last().map(String::as_str);
        if name == "BEGIN" {
            let component = value.to_ascii_uppercase();
            match (parent, component.as_str()) {
                (None, "VCALENDAR") if events == 0 => {}
                (Some("VCALENDAR"), "VTIMEZONE") | (Some("VTIMEZONE"), "STANDARD" | "DAYLIGHT") => {}
                (Some("VCALENDAR"), "VEVENT") if events == 0 => events += 1,
                (Some("VEVENT"), "VALARM") => alarms += 1,
                _ => return None,
            }
            stack.push(component);
        } else if name == "END" {
            if !stack.pop()?.eq_ignore_ascii_case(value) { return None; }
        } else if parent == Some("VCALENDAR") && name == "METHOD" {
            return None;
        } else if parent == Some("VEVENT") {
            if header.to_ascii_uppercase().contains("ENCODING=") { return None; }
            match name.as_str() {
                "UID" if uid.is_none() && !value.is_empty() && value.len() <= 1024 => uid = Some(value.to_owned()),
                "SUMMARY" if title.is_none() => title = Some(unescape(value)?.replace('\n', " ")),
                "DESCRIPTION" if notes.is_none() => notes = Some(unescape(value)?),
                "DTSTART" if start.is_none() => start = Some(stamp(header, value)?),
                "DTEND" if end.is_none() => end = Some(stamp(header, value)?),
                "STATUS" if value.eq_ignore_ascii_case("CANCELLED") => return None,
                "UID" | "SUMMARY" | "DESCRIPTION" | "DTSTART" | "DTEND" | "DURATION" | "ATTENDEE" | "ORGANIZER" |
                "RRULE" | "EXRULE" | "RECURRENCE-ID" | "RDATE" | "EXDATE" => return None,
                _ => {}
            }
        } else if parent == Some("VALARM") {
            match name.as_str() {
                "ACTION" if value.eq_ignore_ascii_case("DISPLAY") => display = true,
                "ACTION" | "ATTENDEE" | "ATTACH" => return None,
                "TRIGGER" if options.reminders => {
                    if alarm.is_some() || header.to_ascii_uppercase().contains("RELATED=END") { return None; }
                    alarm = Some(alarm_minutes(value)?);
                }
                _ => {}
            }
        }
    }
    if events != 1 || !stack.is_empty() || (options.reminders && alarms > 0 && (alarms != 1 || !display || alarm.is_none())) { return None; }
    entry(uid?, title?, start?, end, notes.unwrap_or_default(), alarm)
}

pub(super) fn entry(uid: String, title: String, start: Stamp, end: Option<Stamp>, notes: String, alarm: Option<i64>) -> Option<Entry> {
    let (start, end, time, duration) = match (start, end) {
        (Stamp::Day(day), None) => (day, day, None, None),
        (Stamp::Day(day), Some(Stamp::Day(until))) if day < until => (day, until.pred_opt()?, None, None),
        (Stamp::At(begin), Some(Stamp::At(finish))) if begin < finish => {
            let duration = finish - begin;
            let last = if duration <= chrono::Duration::hours(1) { begin.date_naive() } else { finish.date_naive() };
            (begin.date_naive(), last, Some(begin.format("%H:%M").to_string()), Some(duration))
        }
        (Stamp::At(begin), None) => (begin.date_naive(), begin.date_naive(), Some(begin.format("%H:%M").to_string()), None),
        _ => return None,
    };
    if title.trim().is_empty() || title.len() > 4096 || !date::is_iso_date(&start.to_string()) || !date::is_iso_date(&end.to_string()) || end.to_string() == "9999-12-31" { return None; }
    Some(Entry { uid, title, start: start.to_string(), end: end.to_string(), time, notes, alarm, duration })
}

fn calendar_title(title: &str) -> String {
    export::calendar_text(&title.replace(['\r', '\n'], " ")).replace('\n', " ")
}

impl Entry {
    pub fn matches(&self, event: &Event, options: &Options) -> Result<bool> {
        let mut task = Task { id: event.task.clone(), title: event.title.clone(), notes: Some(event.notes.clone()), ..Task::default() };
        self.update(&mut task, options, None);
        let mut received = Event::single(&task, options)?;
        received.occurrence = event.occurrence.clone();
        Ok(received.signature() == event.signature())
    }

    pub fn update(&self, task: &mut Task, options: &Options, base: Option<&Event>) {
        if calendar_title(&task.title) != self.title { task.title = self.title.clone(); }
        task.start = self.start.clone();
        task.end = self.end.clone();
        task.time = self.time.clone();
        if options.notes && export::calendar_text(task.notes.as_deref().unwrap_or_default()) != self.notes {
            task.notes = (!self.notes.is_empty()).then(|| self.notes.clone());
        }
        if options.reminders && !task.done && base.and_then(|event| event.alarm) != self.alarm {
            let mut values = task.reminders.clone().unwrap_or_default();
            if let Some(previous) = base.and_then(|event| event.alarm) { values.retain(|value| *value != previous); }
            if let Some(value) = self.alarm { if !values.contains(&value) { values.push(value); } }
            task.reminders = Some(values);
        }
    }
}

pub(super) fn adjusted_dates(original: &Entry, event: &Event, options: &Options) -> Result<Option<Event>> {
    let mut task = Task { id: event.task.clone(), ..Task::default() };
    original.update(&mut task, options, None);
    let current = Event::single(&task, options)?;
    if current.start == event.start && current.end == event.end { return Ok(None); }
    let mut desired = event.clone();
    if !event.all_day && !current.all_day && event.start != current.start {
        if let Some(duration) = original.duration {
            let days = |entry: &Event| -> Option<i64> {
                let start = DateTime::parse_from_rfc3339(&entry.start).ok()?.with_timezone(&Local);
                let end = DateTime::parse_from_rfc3339(&entry.end).ok()?.with_timezone(&Local);
                // A one-day task is projected as one hour, even when it crosses midnight.
                if end - start == chrono::Duration::hours(1) { return Some(0); }
                Some((end.date_naive() - start.date_naive()).num_days())
            };
            if days(event) == days(&current) {
                let start = DateTime::parse_from_rfc3339(&event.start).map_err(|_| conflict())?.to_utc();
                desired.end = start.checked_add_signed(duration).ok_or_else(conflict)?.format("%Y-%m-%dT%H:%M:%SZ").to_string();
            }
        }
    }
    Ok(Some(desired))
}

pub(super) fn patch(body: &[u8], link: &Link, event: &Event, options: &Options) -> Result<Vec<u8>> {
    let original = parse(body, options).ok_or_else(conflict)?;
    if original.uid != link.calendar_uid() { return Err(conflict()); }
    let adjusted = adjusted_dates(&original, event, options)?;
    let changed_dates = adjusted.is_some();
    let desired = adjusted.as_ref().unwrap_or(event);
    let changed_alarm = options.reminders && event.alarm != original.alarm;
    let replace = |name: &str| match name {
        "DTSTAMP" | "LAST-MODIFIED" => true,
        "SUMMARY" => original.title != calendar_title(&event.title),
        "DESCRIPTION" => options.notes && original.notes != export::calendar_text(&event.notes),
        "DTSTART" | "DTEND" => changed_dates,
        _ => false,
    };
    let mut fields = Vec::new();
    let mut alarm = false;
    for line in unfold(&desired.calendar(&original.uid)).ok_or_else(conflict)? {
        if line == "BEGIN:VALARM" { alarm = true; }
        let name = field(&line).ok_or_else(conflict)?.0;
        if if alarm { changed_alarm } else { replace(&name) } { fields.push(line.clone()); }
        if line == "END:VALARM" { alarm = false; }
    }
    let mut output = Vec::new();
    let mut inside = false;
    for line in unfold(body).ok_or_else(conflict)? {
        let name = field(&line).ok_or_else(conflict)?.0;
        if line.eq_ignore_ascii_case("BEGIN:VEVENT") { inside = true; }
        if line.eq_ignore_ascii_case("BEGIN:VALARM") || line.eq_ignore_ascii_case("END:VEVENT") { output.append(&mut fields); }
        if line.eq_ignore_ascii_case("BEGIN:VALARM") { alarm = true; }
        if line.eq_ignore_ascii_case("END:VEVENT") { inside = false; }
        if !inside || !(if alarm { changed_alarm } else { replace(&name) }) { output.push(line.clone()); }
        if line.eq_ignore_ascii_case("END:VALARM") { alarm = false; }
    }
    Ok((output.iter().map(|line| export::fold(line)).collect::<Vec<_>>().join("\r\n") + "\r\n").into_bytes())
}
