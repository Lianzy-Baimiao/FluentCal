/** YYYY-MM-DD in local time. */
export type ISODate = string;

export type RepeatFreq =
  | 'daily'
  | 'weekly'
  | 'monthly'
  | 'yearly'
  | 'workday' // Monday–Friday
  | 'legalWorkday' // working days per the official holiday schedule (incl. 调休)
  | 'lunarYearly'
  | 'monthLastDay'
  | 'ebbinghaus';

export interface RepeatRule {
  freq: RepeatFreq;
  /** Every N days/weeks/months/years. Default 1. */
  interval?: number;
  /** weekly: 0 = Sunday … 6 = Saturday. Defaults to the start date's weekday. */
  weekdays?: number[];
  /** monthly: same date each month, or the same "Nth weekday" (e.g. second Tuesday). */
  monthMode?: 'day' | 'nthWeekday';
  /** Stop after this many occurrences. */
  count?: number;
  /** Last allowed occurrence start (inclusive). */
  until?: ISODate;
}

export interface Task {
  /** 不定日待办 (GitHub #7): "month" = once every month on whichever day, "someday" = no date. */
  flex?: string;
  /** Flex tasks: the day each slot was done ("2026-11" → "2026-11-20"; "" for someday). */
  flexDone?: Record<string, string>;
  id: string;
  title: string;
  notes?: string;
  start: ISODate;
  /** Inclusive end date. */
  end: ISODate;
  /** HH:mm; empty = all day. */
  time?: string;
  /** TASK_COLORS key or #RRGGBB; empty = default. */
  color?: string;
  groupId?: string;
  /** 0–100 */
  progress: number;
  done: boolean;
  milestone?: boolean;
  /** Predecessor task ids (finish-to-start). */
  deps?: string[];
  /** Minutes before the occurrence (0 = on time). All-day tasks use settings.reminders.allDayTime. */
  reminders?: number[];
  repeat?: RepeatRule;
  /** Repeating tasks: occurrence start dates marked done. */
  doneDates?: ISODate[];
  /** The day the task was ticked done (GitHub #15; lib/tasks.ts `stampDone`): written with
   * `done`, gone with it. A task done before this was recorded has none. */
  doneOn?: ISODate;
  /** Repeating tasks: occurrence start → the day it was ticked done. */
  doneOnDates?: Record<ISODate, ISODate>;
  /** Repeating tasks: occurrence start dates deleted. */
  exDates?: ISODate[];
  /** Show "N days until" at the bottom of the calendar. */
  countdown?: boolean;
  /** Overrides settings.tasks.autoPostpone for this task. */
  autoPostpone?: boolean;
  /** First-run sample data ("清除示例数据" removes it); dropped once the user renames it. */
  sample?: boolean;
  order: number;
  createdAt: number;
  updatedAt: number;
}

export interface Group {
  id: string;
  name: string;
  color: string;
  collapsed?: boolean;
  /** First-run sample data. */
  sample?: boolean;
  order: number;
}

export interface DayMark {
  color: string;
}

export interface HolidayYear {
  year: number;
  fetchedAt: number;
  days: { date: ISODate; name: string; isOffDay: boolean }[];
}

export type ThemeMode = 'system' | 'light' | 'dark';
export type PinMode = 'desktop' | 'top' | 'normal';
export type CalendarView = 'month' | 'weeks' | 'gantt' | 'list';
export type GanttScale = 'day' | 'week' | 'month';

export interface Settings {
  /** onboarded: the first-run welcome bar was dismissed (or the samples cleared). */
  general: { language: 'system' | 'zh-CN' | 'zh-TW' | 'en-US'; autostart: boolean; seeded: boolean; onboarded: boolean };
  theme: {
    mode: ThemeMode;
    /** 'system' or a CSS hex colour (#RGB[A] / #RRGGBB[AA]). */
    accent: string;
    reduceMotion: boolean;
  };
  desk: {
    pinMode: PinMode;
    locked: boolean;
    clickThrough: boolean;
    /** Desktop mode: clicks don't activate the window (keeps Win+D working). */
    noActivate: boolean;
    acrylic: boolean;
    /** 'auto' (follows theme) or #RRGGBB */
    bgColor: string;
    /** 0–100 */
    bgOpacity: number;
    /** Opacity of the day cells, 0–100 */
    cellOpacity: number;
    radius: number;
    shadow: boolean;
    /** 'auto' | 'on' | 'off' */
    textShadow: 'auto' | 'on' | 'off';
    /** UI family choice; auto uses the Windows Fluent UI font stack. */
    fontFamily: 'auto' | 'segoe-variable' | 'segoe' | 'yahei-ui' | 'yahei' | 'arial';
    /** 'auto' adapts to the configured date-cell surface; otherwise a hex colour. */
    textColor: string;
    /** Calendar text improves readability; task retains per-task/per-group title colours. */
    taskTextMode: 'calendar' | 'task';
    /** Text outline radius in pixels, 0–4. */
    textOutlineWidth: number;
    fontScale: number;
    cellGap: number;
    lineSpacing: number;
    todayBorderColor: string;
    todayBorderWidth: number;
    todayFillColor: string;
    restBgColor: string;
    holidayTextColor: string;
    termTextColor: string;
    /** Where the user put the calendar (physical px) and the screen it was on, written by
     * Rust (layout.rs): [device name, screen rect, scale]. */
    bounds?: { x: number; y: number; w: number; h: number; monitor?: [string, { x: number; y: number; w: number; h: number }, number] | null };
  };
  calendar: {
    view: CalendarView;
    /** The list view: 近期 (today on) or 所有 (every task once). */
    listRange: 'upcoming' | 'all';
    listGroupLabels: boolean;
    weekStart: 0 | 1;
    monthRows: 'auto' | 'six';
    /** Busy weeks get taller rows (the PC calendar; the web view keeps equal rows). */
    fitRows: boolean;
    titleWrapMode: 'smart' | 'single';
    /** Where the to-do column takes its room: beside the calendar, left of the window, or over it. */
    sidebarMode: 'inline' | 'left' | 'float';
    /** How the floating column closes: its handle again, or also a press anywhere outside it. */
    sidebarClose: 'button' | 'outside';
    /** Bars over several days say which day it is (GitHub #13). */
    barDays: boolean;
    /** … and the task's progress (GitHub #10, #13). */
    barProgress: boolean;
    /** … and, once done, the day it was ticked (GitHub #15). */
    barDone: boolean;
    weeksRows: number;
    weeksPast: number;
    showLunar: boolean;
    showHolidays: boolean;
    showWeekNumbers: boolean;
    showAlmanac: boolean;
    /** Include statutory holidays as a countdown source. */
    holidayCountdown: boolean;
    countdownFestival: boolean;
    countdownTerm: boolean;
    ungroupedColor: string;
    countdownMarked: boolean;
    countdownGroups: string[];
    /** 0 = Sunday … 6 = Saturday */
    restDays: number[];
  };
  tasks: {
    showCompleted: boolean;
    completedLast: boolean;
    autoPostpone: boolean;
    defaultColor: string;
    autoRotateColor: boolean;
  };
  gantt: {
    scale: GanttScale;
    tableWidth: number;
    showTable: boolean;
    hideDone: boolean;
    hideSingleDay: boolean;
    showDeps: boolean;
    groupFilter: string[];
  };
  reminders: {
    enabled: boolean;
    /** Windows notification, popup card in the corner, or both. */
    style: 'toast' | 'popup' | 'both';
    allDayTime: string;
    defaultOffsets: number[];
  };
  holidays: { autoUpdate: boolean; lastCheck: number };
  shortcuts: { toggle: string; newTask: string };
  /** Cloud sync (SYN). Per PC; passwords and tokens are in Windows Credential Manager. */
  /** Web view in the local network (WEB). Per PC; the access code is in Credential Manager. */
  web: { enabled: boolean; port: number };
  /** AI assistants over MCP (MCP), desktop only. Per PC; the token is in Credential Manager.
   *  `write`: assistants may change the calendar, not only look. */
  mcp: { enabled: boolean; port: number; write: boolean };
  sync: {
    enabled: boolean;
    /** '' = off; 'folder' = a shared data folder (DAT-04), not a network sync. */
    provider: SyncProvider;
    /** Minutes between pulls; 0 = only after start and edits. */
    interval: number;
    /** '' = Windows system proxy, 'direct' = none, otherwise http://host:port. */
    proxy: string;
    webdav: { url: string; user: string; folder: string };
    github: { repo: string; branch: string; path: string };
    gitee: { repo: string; branch: string; path: string };
  };
}

export type SyncProvider = '' | 'webdav' | 'github' | 'gitee' | 'folder';

export interface Doc {
  version: number;
  /** Per-item edit timestamps, including deleted items, shared with desktop cloud sync. */
  meta?: Partial<Record<Collection, Record<string, number>>>;
  tasks: Record<string, Task>;
  groups: Record<string, Group>;
  dayMarks: Record<ISODate, DayMark>;
  holidays: Record<string, HolidayYear>;
  settings: Settings;
}

export type Collection = 'tasks' | 'groups' | 'dayMarks' | 'holidays';
