//! View models of the desk calendar (0.2's MonthView/WeekRow/TaskChip/CountdownBar/TitleBar
//! computeds): plain data for the Slint structs.

use fluentcal_core::i18n::{tr, trf};

use crate::theme::color;
use crate::{CellData, ChipData, CountdownData, ListRowData, WeekData, WeekdayHead};
use fluentcal_core::agenda::{agenda, all_tasks, day_sub, list_day_heading};
use fluentcal_core::countdown::selected_countdowns;
use fluentcal_core::date::{add_days, add_months, diff_days, format_friendly, format_range, format_ymd, iso_week, month_weeks, parts, start_of_month, start_of_week, weekday, WEEKDAY_SHORT};
use fluentcal_core::lunar::{almanac, display_info as day_info, Kind};
use fluentcal_core::model::Task;
use fluentcal_core::recur::{describe_rule, occurrences, Occurrence};
use fluentcal_core::tasks::Doc;
use fluentcal_core::theme::{mark_color, task_color, Tokens, TRANSPARENT};
use fluentcal_core::week::{fit_rows, lanes_in, lanes_needed, layout_week, Chip};
use slint::{ModelRc, SharedString, VecModel};

/// The desk window's own state (0.2's `ui` in desk/state.ts).
#[derive(Debug, Clone, Default)]
pub struct DeskUi {
    /// Month view: the first day of the shown month.
    pub cursor: String,
    /// Weeks view: the first shown week.
    pub weeks_start: String,
    /// Keyboard-focused day.
    pub selected: String,
    /// Day highlighted briefly after a jump.
    pub flash: String,
    pub flash_end: String,
    pub flash_task: String,
    /// A located task can be temporarily revealed without changing saved filters.
    pub reveal_task: String,
    pub reveal_all: bool,
    /// Arrow keys move the selected day (a day was clicked; 0.2: a focused cell).
    pub grid_focus: bool,
    /// Day with the inline quick-add box.
    pub quick_add: Option<String>,
    /// Wheel paging: accumulated delta and the time of the last page (ms).
    pub wheel_acc: f32,
    pub wheel_at: i64,
    /// The list view's 近期: days shown from today (显示更多日期 adds 30, up to 180).
    pub list_span: i32,
    /// 按分组筛选 (GitHub #14): the groups whose tasks the calendar shows ("" = 未分组); empty =
    /// all of them. For a look, not a setting: it is gone when the app is closed.
    pub group_filter: Vec<String>,
    pub countdown_mode: bool,
}

impl DeskUi {
    pub fn new(doc: &Doc, today: &str) -> DeskUi {
        DeskUi {
            cursor: start_of_month(today),
            weeks_start: default_weeks_start(doc, today),
            selected: today.to_owned(),
            list_span: LIST_SPAN,
            ..Default::default()
        }
    }
}

/// 近期 first shows 30 days; 显示更多日期 adds as many, up to 180 (the web page's numbers).
pub const LIST_SPAN: i32 = 30;
pub const LIST_SPAN_MAX: i32 = 180;

/// Whether the calendar shows `t` under the group filter. A task whose group is gone counts
/// as 未分组 (as in the Gantt chart).
pub fn shown(doc: &Doc, ui: &DeskUi, t: &Task) -> bool {
    if ui.group_filter.is_empty() || (!ui.reveal_task.is_empty() && ui.reveal_task == t.id) {
        return true;
    }
    let g = t.group_id.as_deref().filter(|g| doc.groups.contains_key(*g)).unwrap_or("");
    ui.group_filter.iter().any(|f| f == g)
}

/// Groups that are gone leave the filter; every choice ticked is no filter at all.
pub fn tidy_filter(doc: &Doc, ui: &mut DeskUi) {
    if ui.group_filter.is_empty() {
        return;
    }
    ui.group_filter.retain(|g| g.is_empty() || doc.groups.contains_key(g));
    ui.group_filter.sort();
    ui.group_filter.dedup();
    if ui.group_filter.len() > doc.groups.len() {
        ui.group_filter.clear();
    }
}

/// The filter button's tooltip while it filters: "按分组筛选：生日、还款" (in the list's order);
/// empty when everything shows.
pub fn filter_tip(doc: &Doc, ui: &DeskUi) -> String {
    if ui.group_filter.is_empty() {
        return String::new();
    }
    let mut groups: Vec<_> = doc.groups.values().filter(|g| ui.group_filter.contains(&g.id)).collect();
    groups.sort_by(|a, b| a.order.total_cmp(&b.order));
    let mut names: Vec<String> = Vec::new();
    if ui.group_filter.iter().any(String::is_empty) {
        names.push(tr("未分组").into());
    }
    names.extend(groups.iter().map(|g| g.name.clone()));
    let n = names.len();
    let list = if n > 3 { trf("{0} 等 {1} 个分组", &[names[..3].join("、"), n.to_string()]) } else { names.join("、") };
    trf("按分组筛选：{0}", &[list])
}

/// First and last day shown (month view: whole weeks around the month).
pub fn shown_range(doc: &Doc, ui: &DeskUi) -> (String, String) {
    let c = &doc.settings.calendar;
    if c.view == "weeks" {
        let n = c.weeks_rows.clamp(2, 10) as i32;
        (ui.weeks_start.clone(), add_days(&ui.weeks_start, n * 7 - 1))
    } else {
        let (y, m, _) = parts(&ui.cursor);
        let w = month_weeks(y, m, c.week_start, c.month_rows == "six");
        (w[0].clone(), add_days(w.last().unwrap(), 6))
    }
}

/// First week of the rolling multi-week view.
pub fn default_weeks_start(doc: &Doc, day: &str) -> String {
    let c = &doc.settings.calendar;
    add_days(&start_of_week(day, c.week_start), -7 * c.weeks_past as i32)
}

pub fn page(doc: &Doc, ui: &mut DeskUi, delta: i32) {
    if doc.settings.calendar.view == "weeks" {
        ui.weeks_start = add_days(&ui.weeks_start, delta * 7);
    } else {
        ui.cursor = add_months(&start_of_month(&ui.cursor), delta);
    }
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

pub(super) fn single_line_title(title: &str) -> String {
    const BREAKS: [char; 7] = ['\r', '\n', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'];
    if !title.contains(BREAKS) {
        return title.to_owned();
    }
    title.split(BREAKS).map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
}

/// "2026年10月", the weeks view's range, or "甘特图" ("近期" / "所有" for the screen reader;
/// the list view shows them as tabs).
pub fn view_title(doc: &Doc, ui: &DeskUi, today: &str) -> String {
    let c = &doc.settings.calendar;
    match c.view.as_str() {
        "gantt" => tr("甘特图").into(),
        "list" => if c.list_range == "all" { tr("所有").into() } else { tr("近期").into() },
        "weeks" => {
            let s = &ui.weeks_start;
            let e = add_days(s, c.weeks_rows as i32 * 7 - 1);
            let ((sy, sm, sd), (ey, em, ed)) = (parts(s), parts(&e));
            let yr = if sy == parts(today).0 { String::new() } else { trf("{0}年", &[format!("{}", sy)]) };
            if sy == ey {
                trf("{0}{1}月{2}日 – {3}月{4}日", &[format!("{}", yr), format!("{}", sm), format!("{}", sd), format!("{}", em), format!("{}", ed)])
            } else {
                trf("{0}年{1}月{2}日 – {3}年{4}月{5}日", &[format!("{}", sy), format!("{}", sm), format!("{}", sd), format!("{}", ey), format!("{}", em), format!("{}", ed)])
            }
        }
        _ => {
            let (y, m, _) = parts(&ui.cursor);
            trf("{0}年{1}月", &[format!("{}", y), format!("{}", m)])
        }
    }
}

pub fn today_tip(today: &str) -> String {
    let i = day_info(today);
    let fest = if i.festivals.is_empty() { String::new() } else { format!("\n{}", i.festivals.join("、")) };
    trf("{0} 周{1}\n农历{2} · {3}{4}", &[format!("{}", format_ymd(today)), format!("{}", fluentcal_core::i18n::tr(WEEKDAY_SHORT[weekday(today) as usize])), format!("{}", i.lunar_label), format!("{}", i.ganzhi_year), format!("{}", fest)])
}

pub fn weekday_heads(doc: &Doc) -> ModelRc<WeekdayHead> {
    let c = &doc.settings.calendar;
    model(
        (0..7)
            .map(|i| {
                let wd = (c.week_start + i) % 7;
                WeekdayHead { label: fluentcal_core::i18n::tr(WEEKDAY_SHORT[wd as usize]).into(), rest: c.rest_days.contains(&wd) }
            })
            .collect(),
    )
}

pub fn countdown_items(doc: &Doc, today: &str) -> ModelRc<CountdownData> {
    let tasks: Vec<Task> = doc.tasks.values().cloned().map(|mut t| {
        if t.group_id.as_ref().is_some_and(|g| !doc.groups.contains_key(g)) { t.group_id = None; }
        t
    }).collect();
    let settings = &doc.settings.calendar;
    model(
    selected_countdowns(&tasks, today, settings.holiday_countdown, settings.countdown_festival, settings.countdown_term, settings.countdown_marked, &countdown_groups(doc))
            .into_iter()
            .map(|c| CountdownData {
                task_id: c.task_id.clone().unwrap_or_default().into(),
                key: c.key.into(),
                label: if c.task_id.is_none() { tr(&c.label).into() } else { single_line_title(&c.label).into() },
                tip: format_friendly(&c.date, today).into(),
                date: c.date.into(),
                days: c.days,
                task: c.task_id.is_some(),
            })
            .collect(),
    )
}

fn countdown_groups(doc: &Doc) -> Vec<String> {
    doc.settings.calendar.countdown_groups.clone()
}

/// What the window's layout gives the week rows (measured in Slint).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Room {
    pub cell_w: f32,
    pub scale: f32,
    /// Task lanes in each row when the rows are equal.
    pub capacity: usize,
    /// For rows that follow their tasks (行高随任务多少调整): the grid's height (gaps included),
    /// a row without lanes, a lane, the gap between rows; 0 when the rows are equal.
    pub grid_h: f32,
    pub top: f32,
    pub lane: f32,
    pub gap: f32,
}

/// The week rows: `room` None lays out everything (before the first measurement).
pub fn weeks(doc: &Doc, ui: &DeskUi, today: &str, room: Option<Room>, t: &Tokens, needs_wrap: impl Fn(ChipData) -> bool) -> ModelRc<WeekData> {
    let c = &doc.settings.calendar;
    let month_mode = c.view != "weeks";
    let starts: Vec<String> = if month_mode {
        let (y, m, _) = parts(&ui.cursor);
        month_weeks(y, m, c.week_start, c.month_rows == "six")
    } else {
        let n = c.weeks_rows.clamp(2, 10) as i32;
        (0..n).map(|i| add_days(&ui.weeks_start, i * 7)).collect()
    };
    let (first, last) = (starts[0].clone(), add_days(starts.last().unwrap(), 6));
    let focus = if month_mode { ui.cursor[..7].to_owned() } else { String::new() };
    let show_done = doc.settings.tasks.show_completed;
    let occs: Vec<Occurrence> = doc
        .tasks
        .values()
        .filter(|task| shown(doc, ui, task))
        .flat_map(|task| occurrences(task, &first, &last, 400))
        .filter(|o| show_done || !o.done || o.task.id == ui.reveal_task)
        .collect();
    let last = doc.settings.tasks.completed_last;
    // 行高随任务多少调整 (GitHub #6): each row as high as its tasks need, as far as the room goes.
    let fit = room.filter(|r| c.fit_rows && r.lane > 0.0);
    let heights = fit.map(|r| {
        let lanes: Vec<usize> = starts.iter().map(|w| lanes_needed(&layout_week(w, occs.clone(), None, last))).collect();
        fit_rows(&lanes, r.grid_h - r.gap * (starts.len() as f32 - 1.0), r.top, r.lane)
    });
    let mut next_y = 0.0;
    let rows = starts
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let (capacity, row_y, row_h) = match (fit, &heights) {
                (Some(r), Some(h)) => {
                    let y = next_y;
                    next_y += h[i] + r.gap;
                    (Some(lanes_in(h[i], r.top, r.lane)), y, h[i])
                }
                _ => (room.map(|r| r.capacity), 0.0, 0.0),
            };
            let cells: Vec<CellData> = (0..7).map(|i| cell(doc, &add_days(w, i), &focus, month_mode, today, &occs)).collect();
            let mut layout = layout_week(w, occs.clone(), capacity, last);
            if let Some(count) = capacity.filter(|&count| count > 1 && c.title_wrap_mode == "smart" && matches!(c.view.as_str(), "month" | "weeks")) {
                let mut limits = [count; 7];
                if let Some(column) = cells.iter().position(|cell| ui.quick_add.as_deref() == Some(cell.date.as_str())) {
                    limits[column] = 0;
                }
                layout.wrap_titles(limits, |chip| needs_wrap(chip_content(chip)));
            }
            let mut chips: Vec<&Chip> = layout.chips.iter().filter(|c| c.visible).collect();
            chips.sort_by_key(|c| c.col);
            WeekData {
                cells: model(cells),
                chips: model(chips.into_iter().map(|ch| chip_data(doc, ch, today, t)).collect()),
                more: model(layout.overflow.iter().map(|&n| n as i32).collect()),
                more_lane: model(layout.overflow_lane.iter().map(|&n| n as i32).collect()),
                week_no: if c.show_week_numbers { iso_week(&add_days(w, if c.week_start == 0 { 1 } else { 0 })) as i32 } else { 0 },
                row_y,
                row_h,
            }
        })
        .collect();
    model(rows)
}

fn cell(doc: &Doc, date: &str, focus: &str, month_mode: bool, today: &str, occs: &[Occurrence]) -> CellData {
    let c = &doc.settings.calendar;
    let info = day_info(date);
    let (_, m, d) = parts(date);
    let legal = if c.show_holidays { info.legal.clone() } else { None };
    let rest = match &legal {
        Some(l) => !l.work,
        None => c.rest_days.contains(&weekday(date)),
    };
    let lunar = if c.show_lunar || info.kind == Kind::Festival { info.text.clone() } else { String::new() };
    let wd = trf("周{0}", &[format!("{}", fluentcal_core::i18n::tr(WEEKDAY_SHORT[weekday(date) as usize]))]);
    let mut tip = vec![format!("{} {wd}", format_ymd(date)), trf("农历{0} · {1}", &[format!("{}", info.lunar_label), format!("{}", info.ganzhi_year)])];
    if !info.festivals.is_empty() {
        tip.push(info.festivals.join("、"));
    }
    if let Some(term) = &info.term {
        tip.push(trf("节气：{0}", &[format!("{}", term)]));
    }
    if let Some(l) = &legal {
        tip.push(format!("{} · {}", l.name, if l.work { tr("调休上班") } else { tr("放假") }));
    }
    if c.show_almanac {
        let (rec, avoid) = almanac(date);
        let join = |v: &[String]| if v.is_empty() { "—".to_owned() } else { v.iter().take(8).map(|s| tr(s)).collect::<Vec<_>>().join(" · ") };
        tip.push(trf("宜：{0}", &[format!("{}", join(&rec))]));
        tip.push(trf("忌：{0}", &[format!("{}", join(&avoid))]));
    }
    let count = occs.iter().filter(|o| o.start.as_str() <= date && o.end.as_str() >= date).count();
    let in_focus = &date[..7] == focus;
    let mark = doc.day_marks.get(date).and_then(|k| mark_color(k));
    let legal_aria = legal.as_ref().map_or(String::new(), |l| format!("，{}", if l.work { tr("调休上班") } else { tr("放假") }));
    CellData {
        date: date.into(),
        label: if d == 1 && !in_focus { trf("{0}月{1}日", &[m.to_string(), d.to_string()]) } else { d.to_string() }.into(),
        lunar: lunar.into(),
        lunar_kind: match info.kind {
            Kind::Lunar => "lunar",
            Kind::Month => "month",
            Kind::Term => "term",
            Kind::Festival => "festival",
        }
        .into(),
        badge: legal.as_ref().map_or("", |l| if l.work { tr("班") } else { tr("休") }).into(),
        rest,
        today: date == today,
        dim: month_mode && !in_focus,
        marked: mark.is_some(),
        mark: color(mark.unwrap_or(TRANSPARENT)),
        tip: tip.join("\n").into(),
        aria: trf("{0}月{1}日 {2}，农历{3}{4}，{5}", &[format!("{}", m), format!("{}", d), format!("{}", wd), format!("{}", info.lunar_label), format!("{}", legal_aria), format!("{}", if count > 0 { trf("{0} 项任务", &[count.to_string()]) } else { tr("无任务").into() })])
        .into(),
    }
}

/// The list view (CAL-14): its rows, the row today's heading is in, and what goes under them
/// ("more" for 显示更多日期, or a note). 近期 is today and the next `list_span` days; 所有
/// also includes undated sections and past tasks.
pub fn list_rows(doc: &Doc, ui: &DeskUi, today: &str, t: &Tokens) -> (Vec<ListRowData>, i32, String) {
    use fluentcal_core::flex;
    let c = &doc.settings.calendar;
    let show_done = doc.settings.tasks.show_completed;
    let all = c.list_range == "all" || ui.reveal_all;
    let mut rows = Vec::new();
    let mut today_row = 0;
    let tasks = doc.tasks.values().filter(|task| shown(doc, ui, task));
    if all {
        let side = flex::side(tasks.clone(), today);
        let hint = trf("在桌面勾选时按今天记录：{0}", &[format_ymd(today)]);
        let heading = trf("本 {0} 月待办（不定日）", &[parts(today).1.to_string()]);
        let month_slot = &side.month_slot;
        let month_rows = side.month.into_iter().filter(|(task, done)| show_done || done.is_none() || task.id == ui.reveal_task)
            .map(|(task, _)| list_flex_item(doc, task, month_slot, today, t));
        list_flex_section(&mut rows, flex::MONTH, &heading, &hint, month_rows);
        let someday_rows = side.someday.into_iter().map(|task| list_flex_item(doc, task, flex::SOMEDAY_SLOT, today, t));
        list_flex_section(&mut rows, flex::SOMEDAY, tr("无日期待办"), &hint, someday_rows);
    }
    let include_done = show_done || !ui.reveal_task.is_empty();
    let days = if all { all_tasks(tasks, today, include_done) } else { agenda(tasks, today, &add_days(today, ui.list_span.clamp(1, LIST_SPAN_MAX) - 1), today, include_done) };
    for d in &days {
        let items = d.items.iter().filter(|item| show_done || !item.done || item.task.id == ui.reveal_task);
        if d.date != today && items.clone().next().is_none() { continue; }
        if d.date == today {
            today_row = rows.len() as i32;
        }
        rows.push(ListRowData { kind: "day".into(), heading: list_day_heading(&d.date, today).into(), sub: day_sub(&d.date, c.show_holidays).into(), today: d.date == today, ..Default::default() });
        if items.clone().next().is_none() {
            rows.push(ListRowData { kind: "empty".into(), ..Default::default() });
        }
        rows.extend(items.map(|item| list_item(doc, item, all, today, t)));
    }
    // A search must expose a to-do that is outside the current section or whose completion is hidden.
    if let Some(task) = doc.tasks.get(&ui.reveal_task).filter(|task| flex::is_flex(task) && !rows.iter().any(|r| r.kind == "item" && r.chip.task_id == task.id)) {
        let slot = if flex::kind(task) == Some(flex::MONTH) { flex::month_slot(&task.start) } else { flex::SOMEDAY_SLOT.into() };
        rows.insert(0, list_flex_item(doc, task, &slot, today, t));
        today_row += 1;
    }
    let footer = if all {
        String::new()
    } else if ui.list_span < LIST_SPAN_MAX {
        "more".into()
    } else {
        tr("只显示 180 天内的任务").into()
    };
    (rows, today_row, footer)
}

fn list_flex_section(rows: &mut Vec<ListRowData>, section: &str, heading: &str, hint: &str, items: impl Iterator<Item = ListRowData>) {
    rows.push(ListRowData { kind: "section".into(), section: section.into(), heading: heading.into(), sub: hint.into(), ..Default::default() });
    let start = rows.len();
    rows.extend(items);
    if rows.len() == start {
        rows.push(ListRowData { kind: "empty".into(), section: section.into(), ..Default::default() });
    }
}

fn list_flex_item(doc: &Doc, task: &Task, slot: &str, today: &str, t: &Tokens) -> ListRowData {
    use fluentcal_core::flex;
    let done_day = flex::slot_done(task, slot);
    let occ = Occurrence { task, date: slot.to_owned(), start: today.to_owned(), end: today.to_owned(), done: done_day.is_some() };
    let mut row = list_item(doc, &occ, true, today, t);
    let month = slot != flex::SOMEDAY_SLOT;
    row.section = (if month { flex::MONTH } else { flex::SOMEDAY }).into();
    row.when = tr(if month { "不定日" } else { "无日期" }).into();
    row.due = "".into();
    row.due_kind = "".into();
    row.meta = tr(flex::describe(task)).into();
    let mut tip = vec![row.chip.title.to_string(), flex::describe(task).to_owned()];
    if let Some(done_day) = done_day {
        tip.push(trf("完成于 {0}", &[format_friendly(done_day, today)]));
    }
    row.chip.tip = tip.join("\n").into();
    row
}

/// One task of the list: the chip the calendar would draw (keys, menu, tooltip, colours), its
/// time, and the dates, rule (所有) and group after the title.
fn list_item(doc: &Doc, o: &Occurrence, all: bool, today: &str, t: &Tokens) -> ListRowData {
    let task = o.task;
    let ch = Chip::alone(o.clone());
    let (due, due_kind) = due_label(o, all, today);
    let mut meta = Vec::new();
    if o.start != o.end {
        meta.push(format_range(&o.start, &o.end, today));
    }
    if all && task.repeat.is_some() {
        meta.push(describe_rule(task.repeat.as_ref(), &task.start));
    }
    let group = task.group_id.as_deref().and_then(|id| doc.groups.get(id));
    if let Some(g) = group.filter(|_| !doc.settings.calendar.list_group_labels) { meta.push(g.name.clone()); }
    let (group_name, group_color_key) = match group {
        Some(g) => (if doc.settings.calendar.list_group_labels { g.name.as_str() } else { "" }, Some(g.color.as_str())),
        None => {
            let color = doc.settings.calendar.ungrouped_color.as_str();
            (if doc.settings.calendar.list_group_labels && !color.is_empty() { tr("未分组") } else { "" }, if color.is_empty() { None } else { Some(color) })
        }
    };
    ListRowData {
        group_name: group_name.into(),
        group_color: color(task_color(group_color_key, t).bar),
        group_text: color(task_color(group_color_key, t).on_bar),
        kind: "item".into(),
        chip: chip_data(doc, &ch, today, t),
        when: task.time.clone().unwrap_or_else(|| tr("全天").into()).into(),
        meta: meta.join(" · ").into(),
        // 所有 shows a repeating task for its whole series
        checkable: !(all && task.repeat.is_some()),
        due: due.into(),
        due_kind: due_kind.into(),
        ..Default::default()
    }
}

/// The column of to-dos without a day (GitHub #7): a flat list of titles, to-dos and add boxes.
pub fn side_rows(doc: &Doc, ui: &DeskUi, today: &str, t: &Tokens) -> Vec<crate::SideRowData> {
    use fluentcal_core::flex;
    let s = flex::side(doc.tasks.values().filter(|task| shown(doc, ui, task)), today);
    let show_done = doc.settings.tasks.show_completed;
    let head = |zone: &str, text: String| crate::SideRowData { kind: "head".into(), zone: zone.into(), text: text.into(), ..Default::default() };
    let add = |zone: &str| crate::SideRowData { kind: "add".into(), zone: zone.into(), ..Default::default() };
    let item = |zone: &str, task: &Task, slot: &str, done: bool, tag: &str| {
        let occ = Occurrence { task, date: slot.to_owned(), start: today.to_owned(), end: today.to_owned(), done };
        let mut chip = chip_data(doc, &Chip::alone(occ), today, t);
        let mut tip = vec![chip.title.to_string(), flex::describe(task).to_owned()];
        if let Some(d) = flex::slot_done(task, slot) {
            tip.push(trf("完成于 {0}", &[format_friendly(d, today)]));
        }
        chip.tip = tip.join("\n").into();
        crate::SideRowData { kind: "item".into(), zone: zone.into(), chip, tag: tag.into(), ..Default::default() }
    };
    let (_, m, _) = parts(today);
    let mut rows = vec![head("month", trf("本 {0} 月待办（不定日）", &[m.to_string()]))];
    rows.extend(s.month.iter().filter(|(_, d)| show_done || d.is_none()).map(|(task, d)| item("month", task, &s.month_slot, d.is_some(), "")));
    rows.push(add("month"));
    if !s.overdue.is_empty() {
        rows.push(head("overdue", tr("上月逾期").into()));
        rows.extend(s.overdue.iter().map(|task| item("overdue", task, &s.overdue_slot, false, tr("逾期"))));
    }
    rows.push(head("someday", tr("无日期待办").into()));
    rows.extend(s.someday.iter().map(|task| item("someday", task, flex::SOMEDAY_SLOT, false, "")));
    rows.push(add("someday"));
    rows
}

/// What stands at the right of a task in the list (GitHub #9): how far away it is, and whether
/// it is late. "今天", "3 天后", "还剩 2 天" (a running task, to its end), "5 天前" (done, or a
/// past day of a series), "逾期 5 天" (past its end and not done). The kind: "" | "today" |
/// "overdue". 所有 shows a repeating task for its series: the next time it comes.
pub fn due_label(o: &Occurrence, all: bool, today: &str) -> (String, &'static str) {
    let series = all && o.task.repeat.is_some();
    let (start, end) = if series {
        match fluentcal_core::recur::next_occurrence(o.task, today) {
            Some(d) => (d.clone(), d),
            None => return (String::new(), ""),
        }
    } else {
        (o.start.clone(), o.end.clone())
    };
    let (to_start, to_end) = (diff_days(today, &start), diff_days(today, &end));
    if to_start > 0 {
        return (if to_start == 1 { tr("明天").into() } else { trf("{0} 天后", &[to_start.to_string()]) }, "");
    }
    if to_end < 0 {
        let n = (-to_end).to_string();
        return if o.done { (trf("{0} 天前", &[n]), "") } else { (trf("逾期 {0} 天", &[n]), "overdue") };
    }
    if o.done {
        return (String::new(), "");
    }
    if to_end == 0 {
        return (tr("今天").into(), "today");
    }
    (trf("还剩 {0} 天", &[to_end.to_string()]), "")
}

/// What a bar over several days says after its title, and how much of this piece of the bar
/// is done (0–1, from its left):
/// - "第5-2天（40%）" (GitHub #13): 5 days in all, today is the 2nd, 40 % of the time is gone;
///   0 before it starts, all of them after it ended. Worked out, never typed.
/// - "进度 60%" (GitHub #10, #13): what the user set, also 0 % and 100 %, so "not begun" and
///   "done" can be told apart. Not for repeating tasks (each time has no progress of its own).
/// - "26.11.27完成" (GitHub #15): the day it was ticked done, `done_day`. It stands for
///   "进度 100%" then (the days go on being counted as time passes, done or not).
/// Each has its switch in 设置 › 日历.
fn bar_label(ch: &Chip, today: &str, days: bool, progress: bool, done_day: Option<&str>) -> (String, f32) {
    let task = ch.occ.task;
    if !ch.multi_day || task.is_milestone() {
        return (String::new(), 0.0);
    }
    let total = (diff_days(&ch.occ.start, &ch.occ.end) + 1).max(1);
    let mut parts = Vec::new();
    if days {
        let gone = (diff_days(&ch.occ.start, today) + 1).clamp(0, total);
        let pct = (gone as f64 * 100.0 / total as f64).round();
        parts.push(trf("第{0}-{1}天（{2}%）", &[total.to_string(), gone.to_string(), pct.to_string()]));
    }
    let mut fill = 0.0;
    if let Some(day) = done_day {
        let (y, m, d) = fluentcal_core::date::parts(day);
        parts.push(trf("{0}.{1}.{2}完成", &[format!("{:02}", y.rem_euclid(100)), m.to_string(), d.to_string()]));
    } else if progress && task.repeat.is_none() {
        let p = if task.done { 100.0 } else { task.progress.clamp(0.0, 100.0) };
        parts.push(trf("进度 {0}%", &[p.to_string()]));
        if !task.done {
            let done_days = total as f64 * p / 100.0;
            let before = diff_days(&ch.occ.start, &ch.seg_start).max(0) as f64;
            fill = ((done_days - before) / ch.seg_days.max(1) as f64).clamp(0.0, 1.0);
        }
    }
    (parts.join(" "), fill as f32)
}

fn chip_content(chip: &Chip) -> ChipData {
    let task = chip.occ.task;
    ChipData {
        title: single_line_title(&task.title).into(),
        time: task.time.as_deref().unwrap_or_default().into(),
        span: chip.span as i32,
        cont_left: chip.cont_left,
        cont_right: chip.cont_right,
        multi_day: chip.multi_day,
        milestone: task.is_milestone(),
        repeat: task.repeat.is_some(),
        linked: chip.linked,
        join_left: chip.join_left,
        join_right: chip.join_right,
        ..Default::default()
    }
}

pub fn chip_data(doc: &Doc, ch: &Chip, today: &str, t: &Tokens) -> ChipData {
    let c = &doc.settings.calendar;
    let task = ch.occ.task;
    // the day it was ticked done, when that is known (a to-do without a day sits on that day)
    let done_day = fluentcal_core::tasks::done_day(task, &ch.occ.date).filter(|_| ch.occ.done && !fluentcal_core::flex::is_flex(task));
    let (pct, fill) = bar_label(ch, today, c.bar_days, c.bar_progress, done_day.filter(|_| c.bar_done));
    let col = task_color(task.color.as_deref(), t);
    let content = chip_content(ch);
    let mut tip = vec![content.title.to_string(), format_range(&ch.occ.start, &ch.occ.end, today) + &task.time.as_deref().map_or(String::new(), |tm| format!(" {tm}"))];
    if let Some(g) = task.group_id.as_deref().and_then(|id| doc.groups.get(id)) {
        tip.push(trf("分组：{0}", &[format!("{}", g.name)]));
    }
    if task.repeat.is_some() {
        tip.push(trf("重复：{0}", &[format!("{}", describe_rule(task.repeat.as_ref(), &task.start))]));
    }
    if task.repeat.is_none() && task.progress > 0.0 && !task.done {
        tip.push(trf("进度：{0}%", &[format!("{}", task.progress)]));
    }
    if let Some(d) = done_day {
        tip.push(trf("完成于 {0}", &[format_friendly(d, today)]));
    }
    ChipData {
        key: ch.key.clone().into(),
        task_id: task.id.clone().into(),
        date: ch.occ.date.clone().into(),
        col: ch.col as i32,
        lane: ch.lane as i32,
        wrapped: ch.wrapped,
        done: ch.occ.done,
        bar: color(col.bar),
        text: color(if doc.settings.desk.task_text_mode != "task" { fluentcal_core::theme::calendar_text_color(&doc.settings.desk, t) } else { col.text }),
        on_bar: color(col.on_bar),
        bar_hover: color(col.bar.with_alpha(1.0).mix(0.88, t.text_primary).with_alpha(col.bar.a)),
        check_ring: color(col.bar.with_alpha(1.0).mix(0.7, t.text_secondary).with_alpha(col.bar.a)),
        tip: SharedString::from(tip.join("\n")),
        tip_notes: task.notes.as_deref().unwrap_or_default().into(),
        pct: pct.into(),
        fill,
        ..content
    }
}
