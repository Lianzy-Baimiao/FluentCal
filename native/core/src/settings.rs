//! Settings as in 0.2's src/types.ts with the defaults of src/defaults.ts. Stored settings are
//! partial (only what the user changed); reading fills in the rest. Changes are written as
//! patches with Store::update_settings.

use serde::{Deserialize, Serialize};
use serde_json::Value;

macro_rules! section {
    ($(#[$m:meta])* $name:ident { $($(#[$fm:meta])* $f:ident : $t:ty = $d:expr),* $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase", default)]
        pub struct $name { $($(#[$fm])* pub $f: $t),* }
        impl Default for $name {
            fn default() -> Self { Self { $($f: $d),* } }
        }
    };
}

section!(General {
    /// Local display language: system | zh-CN | zh-TW | en-US. Never synced.
    language: String = "system".into(),
    autostart: bool = true,
    seeded: bool = false,
    /// The first-run welcome bar was dismissed (or the samples cleared).
    onboarded: bool = false,
});

section!(Theme {
    /// "system" | "light" | "dark"
    mode: String = "system".into(),
    /// "system" or #RRGGBB
    accent: String = "system".into(),
    reduce_motion: bool = false,
});

section!(Desk {
    /// "desktop" | "top" | "normal"
    pin_mode: String = "desktop".into(),
    locked: bool = true,
    click_through: bool = false,
    /// Desktop mode: clicks don't activate the window (keeps Win+D working).
    no_activate: bool = true,
    /// The collapse button and the edge-collapse gesture are opt-in.
    stow_enabled: bool = false,
    /// Manual collapse target: floating date icon, edge tab or tray only.
    stow_mode: String = "floating".into(),
    /// Hover to open an edge tab temporarily, then collapse on pointer exit.
    stow_auto_hide: bool = false,
    /// The restore button can sit with the Windows desktop or above other windows.
    stow_layer: String = "desktop".into(),
    /// A drag to a work-area edge always leaves a tab, independent of the manual target.
    stow_on_edge: bool = false,
    acrylic: bool = false,
    /// "auto" (follows the theme) or #RRGGBB
    bg_color: String = "auto".into(),
    /// 0–100
    bg_opacity: f64 = 72.0,
    /// Opacity of the day cells, 0–100
    cell_opacity: f64 = 55.0,
    radius: f64 = 8.0,
    shadow: bool = true,
    /// "auto" | "on" | "off"
    text_shadow: String = "auto".into(),
    /// "auto" | "segoe-variable" | "segoe" | "yahei-ui" | "yahei" | "arial"
    font_family: String = "auto".into(),
    /// "auto" or an opaque hex colour.
    text_color: String = "auto".into(),
    /// "calendar" | "task"; single-day task labels use the calendar text colour by default.
    task_text_mode: String = "calendar".into(),
    /// 0–4 px halo radius.
    text_outline_width: f64 = 1.0,
    font_scale: f64 = 100.0,
    cell_gap: f64 = 3.0,
    line_spacing: f64 = 2.0,
    /// RGBA colour; empty disables the border.
    today_border_color: String = "#006DC0".into(),
    /// 0–10 logical pixels; zero hides the border.
    today_border_width: f64 = 2.0,
    /// Empty disables the fill; otherwise a custom RGBA colour.
    today_fill_color: String = "#0078D426".into(),
    rest_bg_color: String = "auto".into(),
    holiday_text_color: String = "auto".into(),
    term_text_color: String = "auto".into(),
    /// Where the user put the calendar (written by layout.rs; opaque here).
    #[serde(skip_serializing_if = "Option::is_none")]
    bounds: Option<Value> = None,
});

section!(Calendar {
    /// "month" | "weeks" | "gantt" | "list"
    view: String = "month".into(),
    /// The list view: "upcoming" (近期) | "all" (所有)
    list_range: String = "upcoming".into(),
    /// Optional group-name badges in the list; preserve the existing compact layout.
    list_group_labels: bool = false,
    /// 0 = Sunday, 1 = Monday
    week_start: u32 = 1,
    /// "auto" | "six"
    month_rows: String = "auto".into(),
    /// Busy weeks get taller rows and quiet ones shorter, in the month and multi-week views
    /// (GitHub #6); off: equal rows.
    fit_rows: bool = false,
    title_wrap_mode: String = "smart".into(),
    /// The column of to-dos without a day, left of the month and multi-week views (GitHub #7).
    sidebar: bool = false,
    /// Where the to-do column takes its room: "inline" = beside the calendar inside the
    /// window (the calendar gets narrower), "left" = the window grows to the left and the
    /// calendar keeps its size, "float" = over the calendar's left part.
    sidebar_mode: String = "inline".into(),
    /// How the floating column ("float") closes: "button" = its handle again, "outside" = also
    /// a press anywhere outside it.
    sidebar_close: String = "button".into(),
    /// Bars of tasks over several days say which day it is: "第5-2天（40%）" (GitHub #13).
    bar_days: bool = true,
    /// … and how far the task is: "进度 60%", the done part darker (GitHub #10, #13).
    bar_progress: bool = true,
    /// … and, once ticked done, the day that was: "26.11.27完成" (GitHub #15).
    bar_done: bool = true,
    weeks_rows: u32 = 5,
    weeks_past: u32 = 1,
    show_lunar: bool = true,
    show_holidays: bool = true,
    show_week_numbers: bool = false,
    show_almanac: bool = false,
    /// Include statutory holidays as a countdown source.
    holiday_countdown: bool = false,
    /// Include the next lunar or solar festival as a countdown source.
    countdown_festival: bool = true,
    /// Include the next solar term as a countdown source.
    countdown_term: bool = false,
    /// Optional display color for tasks without a real group.
    ungrouped_color: String = String::new(),
    /// Empty groups means no group source (not all groups).
    countdown_marked: bool = true,
    countdown_groups: Vec<String> = Vec::new(),
    /// 0 = Sunday … 6 = Saturday
    rest_days: Vec<u32> = vec![0, 6],
});

section!(Tasks {
    show_completed: bool = true,
    completed_last: bool = true,
    auto_postpone: bool = false,
    default_color: String = String::new(),
    auto_rotate_color: bool = false,
});

section!(Gantt {
    /// "day" | "week" | "month"
    scale: String = "day".into(),
    table_width: f64 = 220.0,
    show_table: bool = true,
    hide_done: bool = false,
    hide_single_day: bool = true,
    show_deps: bool = true,
    group_filter: Vec<String> = Vec::new(),
});

section!(Reminders {
    enabled: bool = true,
    /// "toast" | "popup" | "both"
    style: String = "both".into(),
    all_day_time: String = "09:00".into(),
    default_offsets: Vec<i64> = Vec::new(),
});

section!(Holidays {
    auto_update: bool = true,
    last_check: i64 = 0,
});

section!(Shortcuts {
    toggle: String = "Ctrl+Alt+D".into(),
    new_task: String = "Ctrl+Alt+N".into(),
});

section!(Web {
    enabled: bool = false,
    port: u16 = 18765,
});

section!(
    /// AI assistants (MCP, 需求文档 4.12 / 7.8): the server in mcp/http.rs.
    Mcp {
    /// Off: no port, no thread, no token.
    enabled: bool = false,
    port: u16 = 18766,
    /// Assistants may change tasks and groups, not only look.
    write: bool = true,
});

section!(SyncWebDav {
    url: String = String::new(),
    user: String = String::new(),
    folder: String = "FluentCal".into(),
});

section!(SyncGit {
    repo: String = String::new(),
    branch: String = String::new(),
    path: String = String::new(),
});

section!(Sync {
    enabled: bool = false,
    /// "" = off; "webdav" | "github" | "gitee"; "folder" = a shared data folder
    provider: String = String::new(),
    /// Minutes between pulls; 0 = only after start and edits.
    interval: u32 = 5,
    /// "" = Windows system proxy, "direct" = none, otherwise http://host:port.
    proxy: String = String::new(),
    webdav: SyncWebDav = SyncWebDav::default(),
    github: SyncGit = SyncGit::default(),
    gitee: SyncGit = SyncGit::default(),
});

section!(
    /// All settings, defaults filled in.
    Settings {
    general: General = General::default(),
    theme: Theme = Theme::default(),
    desk: Desk = Desk::default(),
    calendar: Calendar = Calendar::default(),
    tasks: Tasks = Tasks::default(),
    gantt: Gantt = Gantt::default(),
    reminders: Reminders = Reminders::default(),
    holidays: Holidays = Holidays::default(),
    shortcuts: Shortcuts = Shortcuts::default(),
    web: Web = Web::default(),
    mcp: Mcp = Mcp::default(),
    sync: Sync = Sync::default(),
});

/// 0.2's mergeDefaults: stored values over the defaults, field by field. A stored value whose
/// type differs from the default (corrupt or from an older version) is ignored; keys the
/// defaults don't have are kept (e.g. desk.bounds).
pub fn merge_defaults(defaults: &Value, stored: &Value) -> Value {
    match (defaults, stored) {
        (Value::Object(d), Value::Object(s)) => {
            let mut out = serde_json::Map::new();
            for (k, dv) in d {
                out.insert(k.clone(), merge_defaults(dv, s.get(k).unwrap_or(&Value::Null)));
            }
            for (k, sv) in s {
                out.entry(k.clone()).or_insert_with(|| sv.clone());
            }
            Value::Object(out)
        }
        (d, Value::Null) => d.clone(),
        (Value::Null, s) => s.clone(), // no default (optional): whatever is stored
        (d, s) if std::mem::discriminant(d) == std::mem::discriminant(s) => s.clone(),
        (d, _) => d.clone(),
    }
}

impl Settings {
    /// Stored settings with the defaults filled in (merge_defaults).
    pub fn from_value(v: &Value) -> Settings {
        let defaults = serde_json::to_value(Settings::default()).unwrap_or(Value::Null);
        let mut merged = merge_defaults(&defaults, v);
        migrate_today_highlight(&mut merged, v);
        let mut settings: Settings = serde_json::from_value(merged).unwrap_or_default();
        if !matches!(settings.desk.stow_mode.as_str(), "floating" | "edge" | "tray") {
            settings.desk.stow_mode = "floating".into();
        }
        if !matches!(settings.desk.stow_layer.as_str(), "desktop" | "top") {
            settings.desk.stow_layer = "desktop".into();
        }
        if !crate::i18n::valid_preference(&settings.general.language) {
            settings.general.language = "system".into();
        }
        settings
    }

    pub fn of_doc(doc: &Value) -> Settings {
        Settings::from_value(doc.get("settings").unwrap_or(&Value::Null))
    }
}

/// Convert the former exclusive fill/outline marker into the independent RGBA controls. The
/// source document is inspected on every read, so users' old files need no eager rewrite.
fn migrate_today_highlight(merged: &mut Value, stored: &Value) {
    let Some(old) = stored.get("desk").and_then(Value::as_object) else { return };
    if !["todayColor", "todayStyle", "todayOpacity"].iter().any(|key| old.contains_key(*key)) {
        return;
    }
    let accent = stored.get("theme").and_then(|v| v.get("accent")).and_then(Value::as_str)
        .filter(|value| *value != "system").unwrap_or("#0078D4");
    let legacy_color = old.get("todayColor").and_then(Value::as_str).unwrap_or("accent");
    let color = crate::theme::Rgba::parse(if legacy_color == "accent" { accent } else { legacy_color })
        .unwrap_or(crate::theme::Rgba::hex("#0078D4"));
    let opacity = old.get("todayOpacity").and_then(Value::as_f64).unwrap_or(35.0).clamp(0.0, 100.0) / 100.0;
    let fill = old.get("todayStyle").and_then(Value::as_str) == Some("fill");
    let color = color.with_alpha(color.a * opacity).to_hex_alpha();
    let Some(desk) = merged.get_mut("desk").and_then(Value::as_object_mut) else { return };
    if !old.contains_key("todayBorderColor") {
        desk.insert("todayBorderColor".into(), Value::String(if fill { String::new() } else { color.clone() }));
    }
    if !old.contains_key("todayBorderWidth") {
        desk.insert("todayBorderWidth".into(), serde_json::json!(if fill { 0.0 } else { 1.0 }));
    }
    if !old.contains_key("todayFillColor") {
        desk.insert("todayFillColor".into(), Value::String(if fill { color } else { String::new() }));
    }
}
