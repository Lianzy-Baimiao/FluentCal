// The settings window end to end (0.2's settings pages and their Tauri commands): the real app
// on a test data folder, Slint's headless testing backend, the pages' callbacks as the
// controls call them. Network only to an in-memory WebDAV server on 127.0.0.1.

#[path = "../../core/tests/common/mod.rs"]
mod common;

use fluentcal_app::app::with;
use fluentcal_app::{DeskWindow, SetState, SettingsWindow, Severity};
use i_slint_backend_testing::{TestingBackend, TestingBackendOptions};
use serde_json::{json, Value};
use slint::{ComponentHandle, Model};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

struct T {
    _desk: DeskWindow,
    w: SettingsWindow,
    dir: PathBuf,
}

fn wait(ms: u64) {
    std::thread::sleep(std::time::Duration::from_millis(ms));
    slint::platform::update_timers_and_animations();
}

/// Lets deferred work run (answers, jobs, dialogs opened on the next turn).
fn settle() {
    for _ in 0..6 {
        wait(15);
    }
}

fn start(name: &str, doc: Option<Value>, page: &str) -> T {
    slint::platform::set_platform(Box::new(TestingBackend::new(TestingBackendOptions { mock_time: false, threading: false, ..Default::default() }))).expect("platform");
    let dir = std::env::temp_dir().join(format!("fluentcal-settings-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    if let Some(d) = doc {
        std::fs::write(dir.join("data.json"), d.to_string()).unwrap();
    }
    let desk = fluentcal_app::startup::test_app(dir.clone(), 880.0, 640.0).expect("app");
    settle();
    let page = page.to_owned();
    with(move |a| a.open_settings(Some(&page))).unwrap();
    settle();
    let w = with(|a| a.settings_win.as_ref().map(|s| s.window.clone_strong())).unwrap().expect("settings window");
    T { _desk: desk, w, dir }
}

impl T {
    fn g(&self) -> SetState<'_> {
        self.w.global::<SetState>()
    }
    fn saved(&self) -> Value {
        with(|a| a.store.flush()).unwrap();
        serde_json::from_str(&std::fs::read_to_string(self.dir.join("data.json")).unwrap()).unwrap()
    }
    fn msg(&self) -> (Severity, String) {
        let m = self.g().get_msg();
        assert!(m.shown, "no message");
        (m.severity, m.text.to_string())
    }
    fn answer(&self, r: &str) {
        self.g().invoke_confirm_answer(r.into());
        settle();
    }
    fn pick(&self, path: &std::path::Path) {
        let p = path.display().to_string();
        with(move |a| a.settings_win.as_mut().unwrap().local.test_pick = Some(p)).unwrap();
    }
    /// A real click (pointer events) on the button labelled `label`, e.g. in the confirmation.
    fn click_button(&self, label: &str) {
        use i_slint_backend_testing::{AccessibleRole, ElementHandle};
        let button = ElementHandle::find_by_accessible_label(&self.w, label).find(|element| element.accessible_role() == Some(AccessibleRole::Button)).unwrap_or_else(|| panic!("no button {label:?}"));
        self.click(&button);
    }
    fn scroll_to_bottom(&self) {
        self.w.window().dispatch_event(slint::platform::WindowEvent::PointerScrolled {
            position: slint::LogicalPosition::new(500.0, 410.0), delta_x: 0.0, delta_y: -1000.0,
        });
        settle();
    }
    fn choose(&self, current: &str, choice: &str) {
        use i_slint_backend_testing::{AccessibleRole, ElementHandle};
        let field = ElementHandle::find_by_element_type_name(&self.w, "Select").find(|element| element.accessible_value().as_deref() == Some(current) && element.size().width > 0.0).expect(current);
        self.click(&field);
        let item = ElementHandle::find_by_accessible_label(&self.w, choice).find(|element| element.accessible_role() == Some(AccessibleRole::ListItem))
            .unwrap_or_else(|| panic!("No {choice} in {current} dropdown at {:?}, size {:?}, window {:?}", field.absolute_position(), field.size(), self.w.window().size()));
        self.click(&item);
    }
    fn click(&self, element: &i_slint_backend_testing::ElementHandle) {
        use slint::platform::{PointerEventButton, WindowEvent};
        let (p, s) = (element.absolute_position(), element.size());
        let position = slint::LogicalPosition::new(p.x + s.width / 2.0, p.y + s.height / 2.0);
        let button = PointerEventButton::Left;
        self.w.window().dispatch_event(WindowEvent::PointerMoved { position });
        self.w.window().dispatch_event(WindowEvent::PointerPressed { position, button });
        wait(30);
        self.w.window().dispatch_event(WindowEvent::PointerReleased { position, button });
        settle();
    }
}

impl Drop for T {
    fn drop(&mut self) {
        if let Some(app) = fluentcal_app::app::uninstall() {
            app.store.flush();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn doc_with(tasks: Value) -> Value {
    json!({ "version": 1, "tasks": tasks, "groups": {}, "dayMarks": {}, "holidays": {}, "settings": { "general": { "seeded": true } } })
}

fn task(id: &str, title: &str) -> Value {
    json!({ "id": id, "title": title, "start": "2026-10-14", "end": "2026-10-14", "progress": 0, "done": false, "order": 1, "createdAt": 1, "updatedAt": 1 })
}

#[test]
fn stow_settings_switch_live_and_keep_calendar_bounds() {
    use fluentcal_app::shell::{self, stow::Stowed};
    use fluentcal_app::platform::tray::TrayEvent;
    let mut doc = doc_with(json!({}));
    let bounds = json!({"x": 30, "y": 80, "w": 760, "h": 560});
    doc["settings"]["desk"] = json!({"bounds": bounds});
    let t = start("stow", Some(doc), "general");
    t.w.window().set_size(slint::LogicalSize::new(980., 1400.));
    settle();
    let g = t.g();
    assert!(!g.get_general().stow_enabled);
    let auto_hide = || i_slint_backend_testing::ElementHandle::find_by_accessible_label(&t.w, "自动收纳")
        .find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Switch));
    assert!(!g.get_general().stow_auto_hide && auto_hide().is_none());
    assert_eq!(g.get_general().stow_layer, "desktop");
    let pin_mode = g.get_general().pin_mode;
    assert!(i_slint_backend_testing::ElementHandle::find_by_accessible_label(&t._desk, "收纳日历").next().is_none());
    t._desk.invoke_stow();
    assert!(!g.get_desk_hidden());
    let switch = || i_slint_backend_testing::ElementHandle::find_by_accessible_label(&t.w, "启用日历收纳")
        .find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Switch)).unwrap();
    t.click(&switch());
    settle();
    assert_eq!(g.get_general().stow_mode, "floating");
    assert!(auto_hide().is_none());
    assert!(!g.get_general().stow_on_edge && !g.get_desk_hidden());
    let edge_switch = i_slint_backend_testing::ElementHandle::find_by_accessible_label(&t.w, "拖到屏幕边缘自动收纳")
        .find(|element| element.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Switch)).unwrap();
    t.click(&edge_switch);
    t.click_button("立即收纳");
    let button = || with(|app| match &app.stowed {
        Some(Stowed::Button { window, .. }) => window.clone_strong(),
        _ => panic!("expected a restore button"),
    }).unwrap();
    let icon = button();
    assert!(g.get_desk_hidden() && icon.window().is_visible());
    assert_eq!(icon.get_edge(), "");
    assert!(!icon.get_topmost());
    assert_eq!(icon.get_day(), fluentcal_core::date::parts(&fluentcal_core::date::today()).2 as i32);
    t.choose("融入桌面", "始终置顶");
    assert!(icon.get_topmost() && icon.window().is_visible());
    assert_eq!(g.get_general().pin_mode, pin_mode);
    assert_eq!(t.saved()["settings"]["desk"]["stowLayer"], "top");
    t.choose("悬浮日期图标", "屏幕边缘按钮");
    let tab = button();
    assert!(!icon.window().is_visible());
    assert!(!tab.get_edge().is_empty());
    assert!(!tab.get_auto_hide());
    t.click(&auto_hide().unwrap());
    settle();
    assert!(tab.get_auto_hide() && g.get_general().stow_auto_hide);
    assert_eq!(t.saved()["settings"]["desk"]["stowAutoHide"], true);
    t.click(&auto_hide().unwrap());
    settle();
    assert!(!tab.get_auto_hide());
    t.click(&auto_hide().unwrap());
    settle();
    assert!(tab.get_topmost());
    t.choose("始终置顶", "融入桌面");
    assert!(!tab.get_topmost() && tab.window().is_visible());
    assert_eq!(g.get_general().pin_mode, pin_mode);
    tab.invoke_restore();
    assert!(!g.get_desk_hidden() && !tab.window().is_visible());
    t._desk.invoke_stow();
    let tab = button();
    assert!(tab.get_auto_hide());
    t.choose("屏幕边缘按钮", "悬浮日期图标");
    assert!(auto_hide().is_none() && !button().get_auto_hide());
    t.choose("悬浮日期图标", "仅系统托盘");
    assert!(auto_hide().is_none());
    assert!(!tab.window().is_visible() && g.get_desk_hidden());
    assert!(with(|a| matches!(a.stowed, Some(Stowed::Tray))).unwrap());
    t.click(&switch());
    settle();
    assert!(!g.get_desk_hidden());
    assert!(with(|a| a.stowed.is_none()).unwrap());
    assert!(i_slint_backend_testing::ElementHandle::find_by_accessible_label(&t._desk, "收纳日历").next().is_none());
    assert!(i_slint_backend_testing::ElementHandle::find_by_accessible_label(&t.w, "立即收纳").next().is_none());
    t.click(&switch());
    settle();
    t._desk.invoke_stow();
    assert!(g.get_desk_hidden());
    with(|app| shell::tray::on_tray(app, TrayEvent::Click)).unwrap();
    assert!(!g.get_desk_hidden());
    with(|app| app.menu_act(&fluentcal_app::desk::menus::Target::More, "stow")).unwrap();
    assert!(g.get_desk_hidden());
    t.click_button("展开日历");
    assert!(!g.get_desk_hidden());
    assert!(with(|a| a.stowed.is_none()).unwrap());
    let saved = t.saved();
    assert_eq!(saved["settings"]["desk"]["bounds"], bounds);
    assert_eq!(saved["settings"]["desk"]["stowMode"], "tray");
    assert_eq!(saved["settings"]["desk"]["stowLayer"], "desktop");
    assert_eq!(saved["settings"]["desk"]["stowOnEdge"], true);
}

#[test]
fn forwarding_requires_a_real_confirmation_each_time_and_stays_local() {
    use fluentcal_core::external::forwarding_enabled;
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    let mut imported = task("one", "from Google");
    imported["calendarSource"] = json!("google-source");
    let app = start("forwarding", Some(doc_with(json!({"one":imported}))), "external");
    let toggle = || {
        let switch = ElementHandle::find_by_accessible_label(&app.w, "跨日历转发")
            .find(|element| element.accessible_role() == Some(AccessibleRole::Switch)).unwrap();
        app.click(&switch);
    };
    let check = |expected| {
        assert_eq!(app.g().get_external_forwarding(), expected);
        assert_eq!(forwarding_enabled(&app.dir), expected);
    };
    check(false);
    toggle();
    assert!(app.w.get_confirm_content().contains("已下载和以后下载"));
    check(false);
    app.click_button("取消");
    check(false);
    toggle();
    app.click_button("确认开启");
    check(true);
    assert!(!app.saved().to_string().contains("forwarding"));
    let draft = fluentcal_app::SCalendarDraft {
        provider: "qq".into(), label: "test".into(), group: "*".into(), login: "user@example.com".into(),
        secret: "test-only".into(), ..Default::default()
    };
    app.g().invoke_external_connect(draft);
    settle();
    assert!(app.w.get_confirm_content().contains("1 条日程"));
    assert!(app.w.get_confirm_content().contains("已开启跨日历转发"));
    app.click_button("取消");
    toggle();
    check(false);
    toggle();
    assert_eq!(app.w.get_confirm_primary(), "确认开启");
    app.click_button("取消");
    check(false);
}

#[test]
fn external_calendar_requires_consent_and_keeps_credentials_out_of_the_document() {
    let app = start("external", Some(doc_with(json!({"one":task("one", "sample event")}))), "external");
    assert_eq!(app.g().get_page(), "external");
    assert_eq!(app.g().get_external_accounts().row_count(), 0);
    assert_eq!(app.g().get_external_groups().row_count(), 2);
    assert_eq!(app.g().get_calendar_targets().row_count(), 1);
    assert_eq!(app.g().get_calendar_targets().row_data(0).unwrap().value, "g:");
    let mut draft = fluentcal_app::SCalendarDraft {
        label: "private calendar".into(), provider: "google".into(), group: "*".into(), ..Default::default()
    };
    app.g().invoke_external_connect(draft.clone());
    if fluentcal_core::external::google_client_ready() {
        assert!(app.w.get_confirm_content().contains("1 条日程"));
        app.answer("close");
    } else {
        assert_eq!(app.msg().0, Severity::Error);
    }
    draft.provider = "qq".into();
    draft.login = "name@example.com".into();
    draft.secret = "calendar-test-placeholder".into();
    app.g().invoke_external_connect(draft.clone());
    settle();
    assert!(app.w.get_confirm_content().contains('1'));
    assert!(!app.w.get_confirm_content().contains("calendar-test-placeholder"));
    app.answer("close");
    assert!(!app.g().get_external_connecting());
    assert!(!app.dir.join("external-calendars").exists());
    assert!(!app.saved().to_string().contains("calendar-test-placeholder"));
    draft.configure_first = true;
    app.g().invoke_external_connect(draft);
    settle();
    assert_eq!(app.w.get_confirm_primary(), "仅连接");
    assert!(app.w.get_confirm_content().contains("不会上传或下载任务"));
    app.answer("close");
    assert!(!app.dir.join("external-calendars").exists());
}

#[test]
fn google_never_asks_regular_users_to_create_a_client() {
    use i_slint_backend_testing::ElementHandle;
    let mut event = task("one", "One event");
    event["notes"] = json!("not in the file");
    let app = start("google-user-flow", Some(doc_with(json!({"one":event}))), "external");
    let has = |label: &str| ElementHandle::find_by_accessible_label(&app.w, label).next().is_some();
    fluentcal_app::webcmd::captured_urls();
    app.choose("QQ 邮箱 / Foxmail", "Gmail / Google Calendar");
    assert!(!has("客户端 ID") && !has("客户端密钥") && !has("连接名称"));
    assert!(!has("创建客户端") && !has("测试用户") && !has("载入配置并预览"));
    let ready = fluentcal_core::external::google_client_ready();
    if !ready {
        assert!(has("此版本未提供 Google 日历自动同步。"));
    } else {
        app.choose("请选择", "一次性导入（免配置）");
    }
    let out = app.dir.join("export");
    std::fs::create_dir_all(&out).unwrap();
    app.pick(&out);
    app.scroll_to_bottom();
    app.click_button("预览并导出 ICS");
    assert!(app.w.get_confirm_content().contains("1 条日程"));
    app.click_button("取消");
    assert!(fluentcal_app::webcmd::captured_urls().is_empty());
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);
    app.click_button("预览并导出 ICS");
    app.click_button("保存并打开导入页");
    let file = std::fs::read_dir(&out).unwrap().next().unwrap().unwrap().path();
    let text = std::fs::read_to_string(file).unwrap();
    assert!(text.contains("SUMMARY:One event") && !text.contains("not in the file"));
    assert_eq!(fluentcal_app::webcmd::captured_urls(), ["https://calendar.google.com/calendar/u/0/r/settings/export"]);
    assert!(!app.dir.join("external-calendars").exists());
}

#[test]
fn google_creation_requires_an_explicit_choice_and_cancel_does_not_open_the_browser() {
    use i_slint_backend_testing::ElementHandle;
    let app = start("google-preview", Some(doc_with(json!({"one":task("one", "unshared title")}))), "external");
    let ready = fluentcal_core::external::google_client_ready();
    assert_eq!(app.g().get_google_ready(), ready);
    fluentcal_app::webcmd::captured_urls();
    app.choose("QQ 邮箱 / Foxmail", "Gmail / Google Calendar");
    let has = |label: &str| ElementHandle::find_by_accessible_label(&app.w, label).next().is_some();
    app.scroll_to_bottom();
    assert!(!has("预览新建日历"));
    if !ready {
        assert!(has("预览并导出 ICS"));
        assert!(fluentcal_app::webcmd::captured_urls().is_empty());
        return;
    }
    app.choose("请选择", "新建独立日历");
    app.scroll_to_bottom();
    app.click_button("预览新建日历");
    assert_eq!(app.w.get_confirm_primary(), "登录并新建日历");
    let preview = app.w.get_confirm_content();
    assert!(preview.contains("双向同步") && preview.contains("1 条日程") && preview.contains("默认不同步删除"));
    assert!(!preview.contains("备注") && !preview.contains("提醒") && !preview.contains("unshared title"));
    assert!(!preview.contains("googleusercontent.com"));
    assert!(fluentcal_app::webcmd::captured_urls().is_empty());
    app.click_button("取消");
    assert!(fluentcal_app::webcmd::captured_urls().is_empty());
    assert!(!app.g().get_external_connecting());
    assert_eq!(app.g().get_external_accounts().row_count(), 0);
    assert!(!app.dir.join("external-calendars").exists());
    assert!(!app.saved().to_string().contains("googleusercontent.com"));
}

#[test]
fn outlook_never_exposes_app_registration_and_has_an_ics_fallback() {
    use i_slint_backend_testing::ElementHandle;
    let app = start("outlook-user-flow", Some(doc_with(json!({"one":task("one", "Outlook event")}))), "external");
    let has = |label: &str| ElementHandle::find_by_accessible_label(&app.w, label).next().is_some();
    let ready = fluentcal_core::external::microsoft_client_ready();
    assert_eq!(app.g().get_microsoft_ready(), ready);
    fluentcal_app::webcmd::captured_urls();
    app.choose("QQ 邮箱 / Foxmail", "Outlook / Microsoft 365");
    assert!(!has("客户端 ID") && !has("客户端密钥") && !has("连接名称"));
    assert!(!has("桌面应用配置") && !has("注册 Microsoft 桌面应用") && !has("查看帮助"));
    if ready {
        assert!(!has("预览并用 Microsoft 登录"));
        app.choose("请选择", "新建独立日历");
        app.scroll_to_bottom();
        assert!(has("预览并用 Microsoft 登录"));
        app.click_button("预览并用 Microsoft 登录");
        assert_eq!(app.w.get_confirm_primary(), "用 Microsoft 登录");
        assert!(app.w.get_confirm_content().contains("Outlook"));
        assert!(!app.w.get_confirm_content().contains(fluentcal_core::external::Provider::Outlook.client_id()));
        app.click_button("取消");
        return;
    }
    assert!(has("此版本未提供 Outlook 自动同步，可选择一次性导入 ICS；无需注册或填写客户端。"));
    assert!(has("一次性导入（免配置）"));
    app.scroll_to_bottom();
    assert!(has("预览并导出 ICS"));
    assert!(fluentcal_app::webcmd::captured_urls().is_empty());

    let out = app.dir.join("export");
    std::fs::create_dir_all(&out).unwrap();
    app.pick(&out);
    app.click_button("预览并导出 ICS");
    assert!(app.w.get_confirm_content().contains("1 条日程"));
    app.click_button("取消");
    assert!(fluentcal_app::webcmd::captured_urls().is_empty());
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 0);

    app.click_button("预览并导出 ICS");
    app.click_button("保存并打开导入页");
    let file = std::fs::read_dir(&out).unwrap().next().unwrap().unwrap().path();
    assert!(std::fs::read_to_string(file).unwrap().contains("SUMMARY:Outlook event"));
    assert_eq!(fluentcal_app::webcmd::captured_urls(), ["https://outlook.office.com/calendar/"]);
    assert!(!app.dir.join("external-calendars").exists());
}

#[test]
fn calendar_interval_and_shared_profile_need_no_second_login() {
    let mut doc = doc_with(json!({}));
    let id = fluentcal_core::tasks::uid();
    doc["calendarProfiles"] = json!({id: {
        "provider":"Outlook", "device":"Home-PC", "enabled":true, "configureFirst":false,
        "policy":{"direction":"Upload", "target":"", "minutes":5, "deletions":false},
        "options":{"group":null,"notes":true,"reminders":true}
    }});
    let app = start("shared-calendar", Some(doc), "external");
    assert_eq!(app.g().get_upload_seconds(), "10");
    let profile = app.g().get_external_accounts().row_data(0).unwrap();
    assert!(profile.shared && profile.name.contains("Home-PC") && profile.name.contains("Outlook"));
    assert!(profile.status.contains("仅上传") && profile.status.contains("包含任务备注"));
    app.choose("每 10 秒", "每 1 分钟");
    assert_eq!(app.g().get_upload_seconds(), "60");
    assert_eq!(app.saved()["calendarProfiles"]["uploadSeconds"], 60);
    app.g().invoke_action_arg("external-sync".into(), profile.id);
    assert!(!app.dir.join("external-calendars").exists());
    app.click_button("设备同步设置");
    assert_eq!(app.g().get_page(), "sync");
    assert!(!app.g().get_sync().enabled);
}

#[test]
fn shared_calendar_pairing_is_opt_in_and_does_not_create_another_calendar() {
    use i_slint_backend_testing::ElementHandle;
    let mut doc = doc_with(json!({}));
    let id = fluentcal_core::tasks::uid();
    doc["calendarProfiles"] = json!({id: {
        "provider":"Outlook", "device":"Home-PC", "enabled":true, "configureFirst":false,
        "channel":fluentcal_core::tasks::uid(),
        "policy":{"direction":"Upload", "target":"", "minutes":5, "deletions":false},
        "options":{"group":null,"notes":false,"reminders":false}
    }});
    let app = start("calendar-pairing", Some(doc), "external");
    let has = |label: &str| ElementHandle::find_by_accessible_label(&app.w, label).next().is_some();
    assert!(has("外部日历（测试功能）"));
    assert!(!has("在本机开启"));
    let mut sync = app.g().get_sync();
    sync.enabled = true;
    sync.cloud = true;
    app.g().set_sync(sync);
    settle();
    assert!(!has("授权并加入"));
    app.click_button("在本机开启");
    assert!(has("日历配对码") && has("授权并加入"));
    assert!(!app.g().get_external_connecting());
    app.click_button("取消");
    assert!(!has("授权并加入") && has("在本机开启"));
    assert!(!app.dir.join("external-calendars").exists());
}

#[test]
fn qq_and_outlook_offer_only_matching_calendars_before_connecting() {
    use i_slint_backend_testing::ElementHandle;
    let mut doc = doc_with(json!({}));
    let mut ids = Vec::new();
    for provider in ["Qq", "Outlook", "CalDav", "Google"] {
        let id = fluentcal_core::tasks::uid();
        doc["calendarProfiles"][&id] = json!({
            "provider":provider, "device":"Home-PC", "enabled":true, "configureFirst":false,
            "channel":fluentcal_core::tasks::uid(),
            "policy":{"direction":"Upload", "target":"", "minutes":5, "deletions":false},
            "options":{"group":null,"notes":false,"reminders":false}
        });
        ids.push(id);
    }
    doc["settings"]["sync"] = json!({"provider":"github"});
    let app = start("mixed-calendar-pairing", Some(doc), "external");
    with(|a| a.sync.enabled = true).unwrap();
    app.g().set_microsoft_ready(true);
    app.w.window().set_size(slint::LogicalSize::new(1080.0, 1720.0));
    let mut sync = app.g().get_sync();
    sync.enabled = true;
    sync.cloud = true;
    app.g().set_sync(sync);
    settle();
    for (shares, id) in [app.g().get_qq_shares(), app.g().get_outlook_shares(), app.g().get_dav_shares(), app.g().get_google_shares()].into_iter().zip(&ids) {
        assert_eq!(shares.row_count(), 1);
        let share = shares.row_data(0).unwrap();
        assert_eq!(share.value, id.as_str());
        assert_eq!(share.detail, format!("共享编号 {}", &id[..6]));
        assert!(app.g().get_external_accounts().iter().any(|row| row.id == id.as_str() && row.status.contains(share.detail.as_str())));
    }
    let has = |label: &str| ElementHandle::find_by_accessible_label(&app.w, label).next().is_some();
    assert!(has("日历配对码") && has("邮箱或用户名") && has("授权码或应用专用密码"));
    assert!(!has("预览并连接") && !has("日历集合地址"));
    app.scroll_to_bottom();
    app.choose("共用已有日历", "单独连接日历");
    assert!(has("日历集合地址"));
    assert!(!has("日历配对码"));
    app.scroll_to_bottom();
    assert!(has("预览并连接"));
    app.choose("QQ 邮箱 / Foxmail", "Outlook / Microsoft 365");
    assert!(has("日历配对码") && has("授权并加入"));
    assert!(!has("邮箱或用户名") && !has("预览并用 Microsoft 登录"));
    app.choose("共用已有日历", "新建独立日历");
    assert!(has("预览并用 Microsoft 登录") && !has("日历配对码"));
    app.choose("Outlook / Microsoft 365", "其他 CalDAV 服务");
    assert!(has("日历配对码") && has("日历集合地址") && has("授权码或应用专用密码"));
    assert!(!app.dir.join("external-calendars").exists());
}

#[test]
fn second_pc_google_pairing_never_requests_a_new_calendar() {
    use i_slint_backend_testing::ElementHandle;
    let mut doc = doc_with(json!({}));
    let id = fluentcal_core::tasks::uid();
    doc["calendarProfiles"] = json!({id.clone(): {
        "provider":"Google", "device":"Home-PC", "enabled":true, "configureFirst":false,
        "channel":fluentcal_core::tasks::uid(),
        "policy":{"direction":"Upload", "target":"", "minutes":5, "deletions":false},
        "options":{"group":null,"notes":false,"reminders":false}
    }});
    doc["settings"]["sync"] = json!({"provider":"github"});
    let app = start("google-second-pc", Some(doc), "external");
    with(|a| a.sync.enabled = true).unwrap();
    app.g().set_google_ready(true);
    app.w.window().set_size(slint::LogicalSize::new(920.0, 1180.0));
    settle();
    let has = |label: &str| ElementHandle::find_by_accessible_label(&app.w, label).next().is_some();
    app.choose("QQ 邮箱 / Foxmail", "Gmail / Google Calendar");
    assert!(app.g().get_sync().enabled && app.g().get_sync().cloud);
    let share = app.g().get_google_shares().row_data(0).unwrap();
    assert_eq!(share.value, id.as_str());
    assert_eq!(share.detail.as_str(), format!("共享编号 {}", &id[..6]));
    assert!(app.g().get_external_accounts().row_data(0).unwrap().status.contains(share.detail.as_str()));
    assert!(!has("预览新建日历"), "adding Google on a second PC defaults to creating another calendar");
    assert!(has("日历配对码") && has("授权并加入"));
    assert!(!has("同步范围"));
    let joined = Arc::new(Mutex::new(None));
    let captured = joined.clone();
    app.g().on_external_connect(|_| panic!("pairing started a new calendar"));
    app.g().on_calendar_join(move |target, code, _, _, _| {
        *captured.lock().unwrap() = Some((target.to_string(), code.to_string()));
    });
    let input = ElementHandle::find_by_element_type_name(&app.w, "TextBox").find(|field| field.size().width > 0.0).unwrap();
    app.click(&input);
    use slint::platform::WindowEvent;
    app.w.window().dispatch_event(WindowEvent::KeyPressed { text: "test-code".into() });
    app.w.window().dispatch_event(WindowEvent::KeyReleased { text: "test-code".into() });
    settle();
    app.click_button("授权并加入");
    assert_eq!(*joined.lock().unwrap(), Some((id, "test-code".to_owned())));
    app.choose("共用已有日历", "新建独立日历");
    assert!(has("预览新建日历") && !has("授权并加入"));
    assert!(!app.dir.join("external-calendars").exists());
}

#[test]
fn google_without_a_shared_profile_requires_a_choice_before_creation() {
    use i_slint_backend_testing::ElementHandle;
    let app = start("google-choice", Some(doc_with(json!({}))), "external");
    app.g().set_google_ready(true);
    let has = |label: &str| ElementHandle::find_by_accessible_label(&app.w, label).next().is_some();
    app.choose("QQ 邮箱 / Foxmail", "Gmail / Google Calendar");
    assert!(!has("预览新建日历"));
    app.choose("请选择", "共用已有日历");
    assert!(!has("预览新建日历") && !has("授权并加入") && has("设备同步设置"));
    app.choose("共用已有日历", "新建独立日历");
    app.scroll_to_bottom();
    assert!(has("预览新建日历") && has("连接后先选择同步方向"));
    app.choose("新建独立日历", "一次性导入（免配置）");
    assert!(has("预览并导出 ICS") && !has("预览新建日历"));
}

#[test]
fn google_sync_progress_updates_on_its_own_card_and_clears_when_idle() {
    use i_slint_backend_testing::ElementHandle;
    let app = start("google-progress", Some(doc_with(json!({}))), "external");
    let mut row = fluentcal_app::SExternal {
        id: "google".into(), name: "Google Calendar · Gmail".into(), status: "仅上传 · 全部分组".into(),
        enabled: true, busy: true, supports_download: true, direction: "upload".into(),
        progress_text: "正在读取外部日历…".into(), progress_value: -1.0, ..Default::default()
    };
    let rows = slint::ModelRc::new(slint::VecModel::from(vec![row.clone(), fluentcal_app::SExternal::default()]));
    app.g().set_external_accounts(rows.clone());
    let bars = || ElementHandle::find_by_element_type_name(&app.w, "ProgressBar").collect::<Vec<_>>();
    settle();
    assert_eq!(bars().len(), 1);
    for (width, value) in [(920.0, 54.0), (1280.0, 56.0)] {
        app.w.window().set_size(slint::LogicalSize::new(width, 1000.0));
        row.progress_text = if value == 54.0 { "等待下一批 · 50 / 91 条 · 54% · 剩余 41 条" } else { "同步进度 · 51 / 91 条 · 56% · 剩余 40 条" }.into();
        row.progress_value = value;
        rows.set_row_data(0, row.clone());
        settle();
        let active = bars();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].accessible_value().unwrap(), value.to_string());
        assert!(active[0].size().width >= 190.0 && active[0].size().height > 0.0);
    }
    row.busy = false;
    row.progress_text = "".into();
    rows.set_row_data(0, row);
    settle();
    assert!(bars().is_empty());
}

#[test]
fn google_direction_preview_uses_oauth_and_defaults_to_protecting_deletions() {
    use fluentcal_core::external::Provider;
    let app = start("google-direction", Some(doc_with(json!({}))), "external");
    app.w.window().set_size(slint::LogicalSize::new(920.0, 1180.0));
    let row = fluentcal_app::SExternal {
        id: "google".into(), name: Provider::Google.name().into(), dav: Provider::Google.is_dav(),
        supports_download: Provider::Google.supports_download(), enabled: true, direction: "upload".into(),
        target: "g:".into(), interval: "5".into(), ..Default::default()
    };
    assert!(!row.dav && row.supports_download);
    app.g().set_external_accounts(slint::ModelRc::new(slint::VecModel::from(vec![row])));
    let seen = Arc::new(Mutex::new(None));
    let capture = seen.clone();
    app.g().on_calendar_preview(move |id, mode, group, interval, deletes| {
        *capture.lock().unwrap() = Some((id.to_string(), mode.to_string(), group.to_string(), interval.to_string(), deletes));
    });
    settle();
    app.click_button("同步方向");
    app.choose("仅上传", "双向同步");
    app.click_button("预览变更");
    assert_eq!(*seen.lock().unwrap(), Some(("google".into(), "both".into(), "g:".into(), "5".into(), false)));
    assert!(!app.dir.join("external-calendars").exists());
}

#[test]
fn existing_calendar_offers_direction_controls_without_reconnecting() {
    let app = start("direction", Some(doc_with(json!({}))), "external");
    let row = fluentcal_app::SExternal { id: "mock".into(), name: "QQ".into(), dav: true, supports_download: true, enabled: true,
        direction: "upload".into(), target: "g:".into(), interval: "5".into(), ..Default::default() };
    app.g().set_external_accounts(slint::ModelRc::new(slint::VecModel::from(vec![row])));
    let seen = Arc::new(Mutex::new(None));
    let capture = seen.clone();
    app.g().on_calendar_preview(move |id, mode, group, interval, deletes| {
        *capture.lock().unwrap() = Some((id.to_string(), mode.to_string(), group.to_string(), interval.to_string(), deletes));
    });
    settle();
    app.click_button("同步方向");
    app.click_button("预览变更");
    assert_eq!(*seen.lock().unwrap(), Some(("mock".into(), "upload".into(), "g:".into(), "5".into(), false)));
    assert!(!app.dir.join("external-calendars").exists());
}

#[test]
fn settings_reach_data_json_and_the_pages() {
    let t = start("set", None, "appearance");
    assert_eq!(t.g().get_page(), "appearance");
    t.g().invoke_set_bool("desk.locked".into(), false);
    t.g().invoke_set_str("theme.mode".into(), "dark".into());
    t.g().invoke_set_num("desk.bgOpacity".into(), 40.0);
    t.g().invoke_set_str("desk.todayBorderColor".into(), "#FF000080".into());
    t.g().invoke_set_num("desk.todayBorderWidth".into(), 7.5);
    t.g().invoke_set_str("desk.todayFillColor".into(), "#00FF0040".into());
    t.g().invoke_set_str("desk.fontFamily".into(), "yahei-ui".into());
    t.g().invoke_set_str("desk.textColor".into(), "#CC0066".into());
    t.g().invoke_set_str("desk.taskTextMode".into(), "task".into());
    t.g().invoke_set_num("desk.textOutlineWidth".into(), 2.5);
    t.g().invoke_set_num("calendar.weekStart".into(), 0.0);
    t.g().invoke_set_rest_day(5, true);
    t.g().invoke_action_arg("preset".into(), "glass".into());
    let s = t.saved()["settings"].clone();
    assert_eq!(s["desk"]["locked"], false);
    assert_eq!(s["theme"]["mode"], "dark");
    assert_eq!(s["calendar"]["weekStart"], json!(0));
    assert_eq!(s["calendar"]["restDays"], json!([0, 5, 6]));
    assert_eq!(s["desk"]["bgOpacity"], json!(18), "the preset comes last");
    assert_eq!(s["desk"]["todayBorderColor"], "#FF000080");
    assert_eq!(s["desk"]["todayBorderWidth"], 7.5);
    assert_eq!(s["desk"]["todayFillColor"], "#00FF0040");
    assert_eq!(s["desk"]["fontFamily"], "yahei-ui");
    assert_eq!(s["desk"]["textColor"], "#CC0066");
    assert_eq!(s["desk"]["taskTextMode"], "task");
    assert_eq!(s["desk"]["textOutlineWidth"], 2.5);
    // the pages show the new state
    assert!(!t.g().get_general().locked);
    assert_eq!(t.g().get_appearance().preset, "glass");
    assert_eq!(t.g().get_appearance().mode, "dark");
    assert_eq!(t.g().get_appearance().today_border_color, "#FF000080");
    assert_eq!(t.g().get_appearance().today_border_width, 7.5);
    assert_eq!(t.g().get_appearance().today_fill_color, "#00FF0040");
    assert_eq!(t.g().get_appearance().font_family, "yahei-ui");
    assert_eq!(t.g().get_appearance().text_color, "#CC0066");
    assert_eq!(t.g().get_appearance().task_text_mode, "task");
    assert_eq!(t.g().get_appearance().text_outline_width, 2.5);
    // follow the Windows accent off: a fixed colour
    t.g().invoke_set_bool("follow-accent".into(), false);
    assert!(t.saved()["settings"]["theme"]["accent"].as_str().unwrap().starts_with('#'));
    // page change: the page's message goes
    t.g().invoke_action("backup-now".into());
    assert_eq!(t.msg().0, Severity::Success);
    t.g().invoke_navigate("calendar".into());
    assert_eq!(t.g().get_page(), "calendar");
    assert!(!t.g().get_msg().shown);
}

#[test]
fn group_cards_keep_names_and_countdown_aligned_at_every_width() {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    let mut doc = doc_with(json!({}));
    let long_name = "MeetingStone_Happy · 多人项目与长期维护计划";
    doc["groups"] = json!({
        "preset": {"id":"preset", "name":"FluentCal", "color":"red", "order":1},
        "custom": {"id":"custom", "name":long_name, "color":"#1267BA", "order":2},
    });
    doc["settings"]["calendar"] = json!({"ungroupedColor":"#98452D"});
    let app = start("group-layout", Some(doc), "groups");
    let find = |label: &str, role| ElementHandle::find_by_accessible_label(&app.w, label)
        .find(|element| element.accessible_role() == Some(role)).unwrap_or_else(|| panic!("missing {label}"));
    let right = |element: &ElementHandle| element.absolute_position().x + element.size().width;
    let center = |element: &ElementHandle| element.absolute_position().y + element.size().height * 0.5;
    for width in [760.0, 880.0, 980.0, 1200.0, 760.0] {
        app.w.window().set_size(slint::LogicalSize::new(width, 700.0));
        settle();
        let first = find("倒计时分组：未分组", AccessibleRole::Checkbox);
        let palettes: Vec<_> = ElementHandle::find_by_accessible_label(&app.w, "颜色")
            .filter(|element| element.accessible_role() == Some(AccessibleRole::RadioGroup)).collect();
        assert_eq!(palettes.len(), 3);
        for (index, name) in ["未分组", "FluentCal", long_name].iter().enumerate() {
            let card = find(name, AccessibleRole::Groupbox);
            let check = find(&format!("倒计时分组：{name}"), AccessibleRole::Checkbox);
            let palette = &palettes[index];
            let left = card.absolute_position().x + 16.0;
            let limit = right(&card) - 16.0;
            assert!(right(&card) <= width && right(&check) <= limit, "{name} at {width}");
            assert_eq!(first.absolute_position().x, check.absolute_position().x);
            assert!(palette.absolute_position().x >= left && right(palette) <= limit);
            assert!(check.absolute_position().y + check.size().height <= palette.absolute_position().y);
            if index == 0 { continue; }
            let field = ElementHandle::find_by_accessible_label(&app.w, "分组名称")
                .find(|element| element.accessible_value().as_deref() == Some(*name)).expect("editable group name");
            let delete = find(&format!("删除分组 {name}"), AccessibleRole::Button);
            assert!(field.absolute_position().x >= left && field.size().width >= 110.0, "{width}: {:?}", field.size());
            assert!(right(&field) + 8.0 <= check.absolute_position().x);
            assert!((center(&field) - center(&check)).abs() <= 1.0);
            assert!(right(palette) + 4.0 <= delete.absolute_position().x && right(&delete) <= limit);
        }
    }
    let positions = || {
        let name = ElementHandle::find_by_accessible_label(&app.w, "分组名称")
            .find(|element| element.accessible_value().as_deref() == Some(long_name)).unwrap();
        let check = find(&format!("倒计时分组：{long_name}"), AccessibleRole::Checkbox);
        let delete = find(&format!("删除分组 {long_name}"), AccessibleRole::Button);
        (name.absolute_position(), name.size(), check.absolute_position(), delete.absolute_position())
    };
    let original = positions();
    let swatch = |label: &str| ElementHandle::find_by_accessible_label(&app.w, label)
        .filter(|element| element.accessible_role() == Some(AccessibleRole::RadioButton)).last().unwrap();
    app.click(&swatch("红"));
    assert_eq!(app.saved()["groups"]["custom"]["color"], "red");
    assert_eq!(positions(), original);
    app.click(&swatch("自定义颜色"));
    app.click(&ElementHandle::find_by_accessible_label(&app.w, "色盘（饱和度与明度）").next().unwrap());
    app.click_button("确定");
    assert!(app.saved()["groups"]["custom"]["color"].as_str().unwrap().starts_with('#'));
    assert_eq!(positions(), original);
    app.click(&swatch("无"));
    assert_eq!(app.saved()["settings"]["calendar"]["ungroupedColor"], "");
    assert_eq!(positions(), original);
}

#[test]
fn group_countdown_clicks_update_the_desk_and_save_each_selection() {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    let today = fluentcal_core::date::today();
    let mut doc = doc_with(json!({
        "marked": {"id":"marked", "title":"手工标记", "groupId":"work", "start":today, "countdown":true},
        "other": {"id":"other", "title":"组内任务", "groupId":"work", "start":today},
        "loose": {"id":"loose", "title":"普通任务", "start":today},
    }));
    doc["groups"] = json!({"work":{"id":"work", "name":"工作", "color":"#1267BA", "order":1}});
    doc["settings"]["calendar"] = json!({"holidayCountdown":false, "countdownFestival":false, "countdownTerm":false, "countdownMarked":true});
    let app = start("group-countdown", Some(doc), "groups");
    let checkbox = |name: &str| ElementHandle::find_by_accessible_label(&app.w, &format!("倒计时分组：{name}"))
        .find(|element| element.accessible_role() == Some(AccessibleRole::Checkbox)).unwrap();
    let count = || app._desk.get_all_countdowns().row_count();
    assert_eq!(count(), 1);
    for (name, checked, expected, groups) in [
        ("工作", true, 2, json!(["work"])),
        ("未分组", true, 3, json!(["work", ""])),
        ("工作", false, 2, json!([""])),
        ("未分组", false, 1, json!([])),
    ] {
        app.click(&checkbox(name));
        assert_eq!(checkbox(name).accessible_checked(), Some(checked));
        assert_eq!(app.saved()["settings"]["calendar"]["countdownGroups"], groups);
        assert_eq!(count(), expected);
    }
}

#[test]
fn group_name_editing_can_be_cancelled_committed_and_followed_by_a_click() {
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    use slint::platform::{Key, WindowEvent};
    let mut doc = doc_with(json!({}));
    doc["groups"] = json!({"work":{"id":"work", "name":"工作", "color":"red", "order":1}});
    let app = start("group-rename", Some(doc), "groups");
    let field = || ElementHandle::find_by_accessible_label(&app.w, "分组名称")
        .find(|element| element.accessible_role() == Some(AccessibleRole::TextInput)).unwrap();
    let key = |text: slint::SharedString| {
        app.w.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.w.window().dispatch_event(WindowEvent::KeyReleased { text });
        settle();
    };
    app.click(&field());
    key(Key::End.into());
    key("A".into());
    assert_eq!(field().accessible_value().as_deref(), Some("工作A"));
    key(Key::Escape.into());
    assert_eq!(field().accessible_value().as_deref(), Some("工作"));
    key(Key::End.into());
    key("B".into());
    key(Key::Return.into());
    assert_eq!(app.saved()["groups"]["work"]["name"], "工作B");
    key(Key::End.into());
    key("C".into());
    let checkbox = ElementHandle::find_by_accessible_label(&app.w, "倒计时分组：工作B").next().unwrap();
    app.click(&checkbox);
    let saved = app.saved();
    assert_eq!(saved["groups"]["work"]["name"], "工作BC");
    assert_eq!(saved["settings"]["calendar"]["countdownGroups"], json!(["work"]));
    app.g().invoke_set_group_name("work".into(), "更名".into());
    settle();
    assert_eq!(field().accessible_value().as_deref(), Some("更名"));
}

#[test]
fn group_management_has_one_settings_entry() {
    let t = start("group-page-entry", Some(doc_with(json!({}))), "gantt");
    use i_slint_backend_testing::{AccessibleRole, ElementHandle};
    let groups_page = || ElementHandle::find_by_accessible_label(&t.w, "新建分组").filter(|e| e.accessible_role() == Some(AccessibleRole::Groupbox)).count();
    assert!(ElementHandle::find_by_accessible_label(&t.w, "默认时间刻度").next().is_some());
    assert_eq!(groups_page(), 0, "Gantt options page does not duplicate group management");
    ElementHandle::find_by_accessible_label(&t.w, "分组").find(|e| e.accessible_role() == Some(AccessibleRole::Tab)).unwrap().invoke_accessible_default_action();
    settle();
    assert_eq!(groups_page(), 1, "the dedicated Groups page is the single management entry");
}

#[test]
fn groups_reminders_and_sample_data() {
    let t = start("groups", None, "groups");
    // first start: sample tasks and groups
    assert!(t.g().get_data().samples > 0);
    let n0 = t.g().get_groups().row_count();
    t.g().invoke_add_group("  测试组 ".into());
    let groups = t.saved()["groups"].clone();
    let (id, g) = groups.as_object().unwrap().iter().find(|(_, g)| g["name"] == "测试组").map(|(k, v)| (k.clone(), v.clone())).expect("added");
    assert!(!g["color"].as_str().unwrap().is_empty());
    assert_eq!(t.g().get_groups().row_count(), n0 + 1);
    t.g().invoke_set_group_name(id.as_str().into(), "改名".into());
    t.g().invoke_set_group_color(id.as_str().into(), "red".into());
    assert_eq!(t.saved()["groups"][&id]["name"], "改名");
    assert_eq!(t.saved()["groups"][&id]["color"], "red");
    // delete: 删除分组 lists every group with this one ticked; 取消 keeps it
    let gd = || t.w.global::<fluentcal_app::GroupDelete>();
    t.g().invoke_action_arg("delete-group".into(), id.as_str().into());
    settle();
    assert_eq!(gd().get_title(), "删除分组“改名”？");
    let items: Vec<_> = gd().get_items().iter().collect();
    assert_eq!(items.len(), n0, "every real group is listed; ungrouped is not deletable");
    assert_eq!(items.iter().filter(|p| p.checked).map(|p| p.id.to_string()).collect::<Vec<_>>(), [id.clone()]);
    gd().invoke_answer("close".into());
    settle();
    assert!(t.saved()["groups"].get(&id).is_some_and(|g| !g.is_null()));
    // tick a sample group that has tasks too: both go at once, with its tasks
    t.g().invoke_action_arg("delete-group".into(), id.as_str().into());
    settle();
    assert!(!gd().get_with_tasks(), "tasks are retained by default");
    gd().invoke_with_tasks_toggled(true);
    let other = gd().get_items().iter().find(|p| p.id != id.as_str() && p.desc != "0 个任务").expect("a sample group with tasks").id.to_string();
    let theirs = |v: &Value| v["tasks"].as_object().unwrap().values().filter(|x| x["groupId"] == other.as_str()).count();
    let n = theirs(&t.saved());
    assert!(n > 0);
    let total = t.saved()["tasks"].as_object().unwrap().len();
    gd().invoke_toggled(other.as_str().into(), true);
    settle();
    assert_eq!(gd().get_title(), "删除 2 个分组？");
    assert_eq!(gd().get_with_tasks_label(), format!("同时删除分组里的任务（{n} 个）"));
    assert!(gd().get_can_delete());
    gd().invoke_answer("primary".into());
    settle();
    let saved = t.saved();
    assert!(saved["groups"].get(&id).is_none_or(Value::is_null));
    assert!(saved["groups"].get(&other).is_none_or(Value::is_null));
    assert_eq!(saved["tasks"].as_object().unwrap().len(), total - n, "its tasks are deleted");
    assert_eq!(t.msg(), (Severity::Success, format!("已删除 2 个分组和其中的任务（{n} 个）")));
    assert_eq!(t.g().get_groups().row_count(), n0 - 1, "the page follows");
    // the desk can undo it (one step), as a deletion made there
    with(|a| a.desk_undo(true)).unwrap();
    settle();
    assert!(t.saved()["groups"].get(&other).is_some_and(|g| !g.is_null()));
    assert_eq!(theirs(&t.saved()), n);
    with(|a| a.desk_redo()).unwrap();
    settle();
    assert_eq!(theirs(&t.saved()), 0);
    // default reminders
    t.g().invoke_action("add-offset".into());
    t.g().invoke_action("add-offset".into());
    assert_eq!(t.saved()["settings"]["reminders"]["defaultOffsets"], json!([0, 5]));
    t.g().invoke_set_offset(0, "1440".into());
    assert_eq!(t.saved()["settings"]["reminders"]["defaultOffsets"], json!([5, 1440]));
    t.g().invoke_set_offset(1, "".into());
    assert_eq!(t.saved()["settings"]["reminders"]["defaultOffsets"], json!([5]));
    // clear the sample data
    t.g().invoke_action("clear-samples".into());
    t.answer("primary");
    assert_eq!(t.g().get_data().samples, 0);
    assert_eq!(t.msg().0, Severity::Success);
    assert_eq!(t.saved()["settings"]["general"]["onboarded"], true);
}

#[test]
fn backups_and_restore() {
    let t = start("backup", Some(doc_with(json!({ "a": task("a", "原来的") }))), "data");
    t.g().invoke_action("backup-now".into());
    let (sev, text) = t.msg();
    assert_eq!(sev, Severity::Success);
    let name = text.trim_start_matches("已创建备份 ").to_owned();
    assert!(t.g().get_backups().iter().any(|b| b.name == name.as_str()), "listed");
    // change the data, then restore the backup
    with(|a| {
        let mut e = fluentcal_core::tasks::Edit::default();
        e.put("tasks", "a", task("a", "改过的"));
        a.apply(e, false);
    })
    .unwrap();
    assert_eq!(t.saved()["tasks"]["a"]["title"], "改过的");
    t.g().invoke_action_arg("restore".into(), name.as_str().into());
    assert!(t.w.get_confirm_danger());
    t.answer("primary");
    assert_eq!(t.saved()["tasks"]["a"]["title"], "原来的");
    assert_eq!(with(|a| a.doc.tasks["a"].title.clone()).unwrap(), "原来的");
}

#[test]
fn export_and_import() {
    let t = start("io", Some(doc_with(json!({ "a": task("a", "甲"), "b": task("b", "乙") }))), "data");
    let out = t.dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    t.pick(&out);
    t.g().invoke_action("export-json".into());
    t.g().invoke_action("export-csv".into());
    t.g().invoke_action("export-ics".into());
    let files: Vec<String> = std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(files.len(), 3, "{files:?}");
    let json_file = files.iter().find(|f| f.ends_with(".json")).unwrap();
    assert!(json_file.starts_with("FluentCal-备份-"));
    let backup: Value = serde_json::from_str(&std::fs::read_to_string(out.join(json_file)).unwrap()).unwrap();
    assert_eq!(backup["tasks"].as_object().unwrap().len(), 2);
    assert_eq!(backup["settings"]["calendar"]["view"], "month", "settings with defaults");
    let csv = std::fs::read(out.join(files.iter().find(|f| f.ends_with(".csv")).unwrap())).unwrap();
    assert!(csv.starts_with(b"\xEF\xBB\xBF"), "Excel's BOM");

    // a file with one more task and a changed one: merge
    let mut file = backup.clone();
    file["tasks"]["c"] = task("c", "丙");
    file["tasks"]["a"]["title"] = json!("甲（新）");
    file["tasks"]["a"]["updatedAt"] = json!(9_999_999_999_999i64);
    let path = t.dir.join("in.json");
    std::fs::write(&path, file.to_string()).unwrap();
    t.pick(&path);
    t.g().invoke_action("import-json".into());
    assert_eq!(t.w.get_confirm_primary(), "合并");
    assert!(t.w.get_confirm_content().contains("加入 1 个新任务"));
    t.answer("primary");
    let saved = t.saved();
    assert_eq!(saved["tasks"]["c"]["title"], "丙");
    assert_eq!(saved["tasks"]["a"]["title"], "甲（新）");
    assert!(t.msg().1.starts_with("已合并"));

    // replace: only the file's tasks; this PC's settings stay
    t.g().invoke_set_str("theme.mode".into(), "dark".into());
    let only = doc_with(json!({ "z": task("z", "只有这个") }));
    std::fs::write(&path, only.to_string()).unwrap();
    t.g().invoke_action("import-json".into());
    t.answer("secondary");
    let saved = t.saved();
    assert_eq!(saved["tasks"].as_object().unwrap().keys().collect::<Vec<_>>(), vec!["z"]);
    assert_eq!(saved["settings"]["theme"]["mode"], "dark");
    assert!(t.g().get_backups().iter().any(|b| b.name.starts_with("pre-import")), "backed up first");
}

#[test]
fn data_folder_change_moves_the_data_and_restarts() {
    let t = start("dir", Some(doc_with(json!({ "a": task("a", "要搬走的") }))), "data");
    let target = t.dir.join("shared");
    std::fs::create_dir_all(&target).unwrap();
    t.pick(&target);
    t.g().invoke_action("change-dir".into());
    assert_eq!(t.w.get_confirm_primary(), "更改并重启");
    t.answer("primary");
    assert!(with(|a| a.settings_win.as_ref().unwrap().local.restart_asked).unwrap());
    let moved: Value = serde_json::from_str(&std::fs::read_to_string(target.join("data.json")).unwrap()).unwrap();
    assert_eq!(moved["tasks"]["a"]["title"], "要搬走的");
    assert!(moved.get("settings").is_none(), "settings stay on this PC");
    let pointer = std::fs::read_to_string(t.dir.join("datadir.txt")).unwrap();
    assert_eq!(pointer.trim(), target.display().to_string());
}

/// GitHub #2: clicking 更改并重启 did nothing. The dialog answers "primary" and then "close" as
/// it closes; both went through zero-delay timers, which Slint runs newest first within the
/// same millisecond, so "close" used up the confirmation. Real clicks, as the user does it.
#[test]
fn confirmation_buttons_work_when_clicked() {
    let t = start("dir-click", Some(doc_with(json!({ "a": task("a", "要搬走的") }))), "data");
    let target = t.dir.join("shared");
    std::fs::create_dir_all(&target).unwrap();
    t.pick(&target);
    t.g().invoke_action("change-dir".into());
    settle();
    t.click_button("更改并重启");
    assert!(with(|a| a.settings_win.as_ref().unwrap().local.restart_asked).unwrap(), "the program restarts");
    let pointer = std::fs::read_to_string(t.dir.join("datadir.txt")).expect("the pointer file is written");
    assert_eq!(pointer.trim(), target.display().to_string());
    let moved: Value = serde_json::from_str(&std::fs::read_to_string(target.join("data.json")).unwrap()).unwrap();
    assert_eq!(moved["tasks"]["a"]["title"], "要搬走的");

    // the second button (导入 › 替换) and 取消
    let only = doc_with(json!({ "z": task("z", "只有这个") }));
    let path = t.dir.join("in.json");
    std::fs::write(&path, only.to_string()).unwrap();
    t.pick(&path);
    t.g().invoke_action("import-json".into());
    settle();
    t.click_button("取消");
    assert!(t.saved()["tasks"].get("a").is_some(), "取消 changes nothing");
    t.g().invoke_action("import-json".into());
    settle();
    t.click_button("替换");
    assert_eq!(t.saved()["tasks"].as_object().unwrap().keys().collect::<Vec<_>>(), vec!["z"]);
}

#[test]
fn auto_rotate_color_setting_toggles_and_hides_default_color_card() {
    use i_slint_backend_testing::ElementHandle;
    let t = start("auto-rotate-setting", Some(doc_with(json!({}))), "calendar");
    t.w.window().set_size(slint::LogicalSize::new(980.0, 2400.0));
    settle();
    assert!(!t.g().get_calendar().auto_rotate_color);
    assert!(ElementHandle::find_by_accessible_label(&t.w, "颜色").next().is_some());

    t.g().invoke_set_bool("tasks.autoRotateColor".into(), true);
    settle();
    assert!(t.g().get_calendar().auto_rotate_color);
    assert_eq!(t.saved()["settings"]["tasks"]["autoRotateColor"], json!(true));
    assert!(ElementHandle::find_by_accessible_label(&t.w, "颜色").next().is_none());

    t.g().invoke_set_bool("tasks.autoRotateColor".into(), false);
    settle();
    assert!(!t.g().get_calendar().auto_rotate_color);
    assert_eq!(t.saved()["settings"]["tasks"]["autoRotateColor"], json!(false));
    assert!(ElementHandle::find_by_accessible_label(&t.w, "颜色").next().is_some());
}

/// An in-memory WebDAV folder (user u, password pw).
fn dav_server() -> (String, Arc<Mutex<(bool, Option<Vec<u8>>)>>) {
    let state = Arc::new(Mutex::new((false, None::<Vec<u8>>)));
    let st = state.clone();
    let (base, _) = common::serve(move |req| {
        let mut d = st.lock().unwrap();
        if req.header("authorization") != Some("Basic dTpwdw==") {
            return common::Res::new(401);
        }
        let is_file = req.path().ends_with("/fluentcal-data.json");
        match (req.method.as_str(), is_file) {
            ("MKCOL", false) if d.0 => common::Res::new(405),
            ("MKCOL", false) => {
                d.0 = true;
                common::Res::new(201)
            }
            ("GET", true) => match &d.1 {
                None => common::Res::new(404),
                Some(b) => common::Res::new(200).with("ETag", "\"1\"").body(b.clone()),
            },
            ("PUT", true) if !d.0 => common::Res::new(409),
            ("PUT", true) => {
                d.1 = Some(req.body.clone());
                common::Res::new(201).with("ETag", "\"1\"")
            }
            _ => common::Res::new(400),
        }
    });
    (base, state)
}

#[test]
fn sync_test_and_enable_against_webdav() {
    let t = start("sync", Some(doc_with(json!({ "a": task("a", "上传我") }))), "sync");
    let (base, dav) = dav_server();
    t.g().invoke_set_str("sync.provider".into(), "webdav".into());
    t.g().invoke_set_str("sync.webdav.url".into(), base.as_str().into());
    t.g().invoke_set_str("sync.webdav.user".into(), "u".into());
    assert!(t.g().get_sync().cloud);
    // the password goes to Credential Manager (test namespace), never into the data
    t.g().invoke_save_secret("webdav".into(), "pw".into());
    assert!(t.g().get_sync().secret_saved);
    assert!(!std::fs::read_to_string(t.dir.join("data.json")).unwrap_or_default().contains("\"pw\""));
    t.g().invoke_action("sync-test".into());
    settle();
    let (sev, text) = t.msg();
    assert_eq!(sev, Severity::Success, "{text}");
    assert!(text.starts_with("连接成功。云端还没有数据"), "{text}");
    t.g().invoke_action("sync-enable".into());
    settle();
    let (sev, text) = t.msg();
    assert_eq!((sev, text.as_str()), (Severity::Success, "已开启同步。"));
    assert_eq!(t.saved()["settings"]["sync"]["enabled"], true);
    assert!(t.g().get_sync().locked, "provider and address locked while on");
    let up: Value = serde_json::from_slice(dav.lock().unwrap().1.as_ref().expect("uploaded")).unwrap();
    assert!(up.to_string().contains("上传我"));
    t.g().invoke_action("sync-disable".into());
    assert_eq!(t.saved()["settings"]["sync"]["enabled"], false);
    fluentcal_core::cloud::secrets::delete("webdav");
}

#[test]
fn mobile_download_about_links_and_store_update_controls() {
    let t = start("mobile-update", None, "sync");
    fluentcal_app::webcmd::captured_urls();
    t.g().invoke_action("mobile-download".into());
    t.g().invoke_navigate("about".into());
    t.click_button("官方网站");
    t.click_button("隐私政策");
    t.click_button("https://github.com/Lianzy-Baimiao/FluentCal");
    assert_eq!(fluentcal_app::webcmd::captured_urls(), [
        fluentcal_core::pairing::MOBILE_DOWNLOAD,
        "https://fluentcal.baimiao.icu/",
        "https://fluentcal.baimiao.icu/privacy.html",
        "https://github.com/Lianzy-Baimiao/FluentCal",
    ]);
    t.g().invoke_action("store-check-update".into());
    assert!(t.g().get_about().update_checking);
    settle();
    assert!(!t.g().get_about().update_checking);
    assert!(t.g().get_about().update_message.contains("不是 Microsoft Store"));
}

#[test]
fn leaving_pair_page_cancels_session() {
    let t = start("pair-cancel", None, "sync");
    with(|a| {
        let session = fluentcal_core::pairing::start(&json!({}), "127.0.0.1:0", std::time::Duration::from_secs(3)).unwrap();
        a.settings_win.as_mut().unwrap().local.pairing = Some(session);
        a.settings_refresh();
    }).unwrap();
    assert!(t.g().get_pair_active());
    t.g().invoke_navigate("general".into());
    assert!(!t.g().get_pair_active());
    assert!(with(|a| a.settings_win.as_ref().unwrap().local.pairing.is_none()).unwrap());
}

/// One POST to the endpoint for AI assistants on a connection of its own: (status, body).
fn mcp_post(port: u16, token: &str, body: &str) -> (u16, String) {
    use std::io::{Read, Write};
    let mut conn = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    conn.set_read_timeout(Some(std::time::Duration::from_secs(20))).unwrap();
    write!(conn, "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    let mut answer = String::new();
    let _ = conn.read_to_string(&mut answer);
    let status = answer.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    (status, answer.split_once("\r\n\r\n").map_or(String::new(), |(_, b)| b.to_owned()))
}

/// A tool called the way an assistant does, from another thread, while this one (the UI
/// thread: the test has no event loop) makes the changes it asks for. Ok(what it told) or
/// Err(why not).
fn mcp_call(port: u16, token: &str, tool: &str, args: Value) -> Result<Value, String> {
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool, "arguments": args } }).to_string();
    let token = token.to_owned();
    let call = std::thread::spawn(move || mcp_post(port, &token, &body));
    while !call.is_finished() {
        with(|a| a.mcp_drain());
        wait(5);
    }
    let (status, body) = call.join().unwrap();
    assert_eq!(status, 200, "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    let text = v["result"]["content"][0]["text"].as_str().unwrap_or_else(|| panic!("no text in {body}")).to_owned();
    if v["result"]["isError"] == true {
        Err(text)
    } else {
        Ok(serde_json::from_str(&text).unwrap())
    }
}

/// 设置 › AI 助手 (需求文档 4.12): off unless turned on; on, an assistant reads and changes the
/// calendar of the running program through the endpoint, and what it changed is in 最近更改.
#[test]
fn ai_assistants_connect_only_when_allowed() {
    use fluentcal_core::cloud::secrets;
    let free_port = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let t = start("mcp", Some(doc_with(json!({ "t1": task("t1", "已有的任务") }))), "mcp");
    secrets::delete("mcp-token"); // (left by a run that did not get to its end)
    let listening = |port: u16| std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], port)), std::time::Duration::from_millis(300)).is_ok();

    // as installed: off, and nothing of it exists
    let m = t.g().get_mcp();
    assert!(!m.enabled && !m.running && m.write && m.error.is_empty(), "off by default, changes allowed once on");
    assert_eq!(m.port, 18766.0);
    assert!(!listening(18766) || !with(|a| a.mcp_info().running).unwrap());
    assert!(secrets::get("mcp-token").is_none(), "no token before it is turned on");
    assert!(!t.dir.join("mcp.json").exists());

    // turned on: the endpoint, its token, the note for the bridge (`fluentcal.exe mcp`)
    let port = free_port();
    t.g().invoke_set_num("mcp.port".into(), f32::from(port));
    assert!(!listening(port), "a port alone starts nothing");
    t.g().invoke_set_bool("mcp.enabled".into(), true);
    let m = t.g().get_mcp();
    assert!(m.enabled && m.running && m.error.is_empty(), "{}", m.error);
    assert_eq!(t.saved()["settings"]["mcp"], json!({ "enabled": true, "port": port }), "only what was set is written");
    let token = secrets::get("mcp-token").expect("a token was made");
    assert!(token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(fluentcal_core::mcp::bridge::read_state(&t.dir), Some(port));
    // what the page shows to copy: the address, this program, and dots for the token
    let info = with(|a| a.mcp_info()).unwrap();
    assert_eq!((info.url.clone(), info.token.clone()), (format!("http://127.0.0.1:{port}/mcp"), token.clone()));
    assert!(m.url_config.contains(&format!("\"url\": \"http://127.0.0.1:{port}/mcp\"")) && m.url_config.contains("Bearer ••••••••") && !m.url_config.contains(&token));
    assert!(!m.claude_url.contains(&token) && m.claude_url.starts_with("claude mcp add --scope user --transport http fluentcal http://127.0.0.1:"));
    let shown: Value = serde_json::from_str(&m.command_config).expect("the configuration is JSON");
    assert_eq!(shown["mcpServers"]["fluentcal"]["args"], json!(["mcp"]));
    assert_eq!(shown["mcpServers"]["fluentcal"]["command"], info.exe.as_str());
    // (no `--` and no `--mcp`: PowerShell does not pass a lone `--` on to npm's claude.ps1)
    assert_eq!(m.claude_command, format!("claude mcp add --scope user fluentcal \"{}\" mcp", info.exe));
    // the sentence for the assistants that add the server themselves: this program and the
    // same word; what "复制" puts on the clipboard is what the page shows
    assert!(!info.packaged);
    assert!(m.agent_sentence.contains(&format!("\"{}\"", info.exe)) && m.agent_sentence.contains("\"mcp\"") && m.agent_sentence.contains("fluentcal"), "{}", m.agent_sentence);
    assert_eq!(m.agent_sentence, fluentcal_app::mcpcmd::agent_sentence(&info.exe));
    assert!(!m.agent_sentence.contains(&token));
    // (a Store install gets the address and, in the copy only, the token)
    let by_address = fluentcal_app::mcpcmd::agent_sentence_url(&info.url, &info.token);
    assert!(by_address.contains(&info.url) && by_address.contains(&format!("Authorization: Bearer {token}")), "{by_address}");
    let copied: Value = serde_json::from_str(&fluentcal_app::mcpcmd::url_config(&info.url, &info.token)).unwrap();
    assert_eq!(copied["mcpServers"]["fluentcal"]["headers"]["Authorization"], format!("Bearer {token}"));
    assert_eq!(copied["mcpServers"]["fluentcal"]["type"], "http");

    // nobody without the token
    assert_eq!(mcp_post(port, "wrong", "{}").0, 401);
    // an assistant looks…
    let seen = mcp_call(port, &token, "list_tasks", json!({ "from": "2026-10-14", "to": "2026-10-14" })).unwrap();
    assert_eq!(seen["tasks"][0]["title"], "已有的任务");
    // …and changes: at once in the program, and listed in 最近更改 to take back
    let before = with(|a| a.changes.list().len()).unwrap();
    let added = mcp_call(port, &token, "add_tasks", json!({ "tasks": [{ "title": "助手加的任务", "start": "2026-10-15", "time": "9:00" }] })).unwrap();
    let id = added["tasks"][0]["id"].as_str().unwrap().to_owned();
    let found = with({
        let id = id.clone();
        move |a| a.doc.tasks.get(&id).map(|t| (t.title.clone(), t.start.clone(), t.time.clone()))
    })
    .unwrap();
    assert_eq!(found, Some(("助手加的任务".to_owned(), "2026-10-15".to_owned(), Some("09:00".to_owned()))));
    assert_eq!(t.saved()["tasks"][&id]["title"], "助手加的任务");
    let changes = with(|a| a.changes.list()).unwrap();
    assert_eq!(changes.len(), before + 1);
    assert!(changes.iter().any(|c| c.text().contains("助手加的任务")), "{:?}", changes.iter().map(|c| c.text()).collect::<Vec<_>>());
    mcp_call(port, &token, "set_task_done", json!({ "id": "t1" })).unwrap();
    assert!(with(|a| a.doc.tasks["t1"].done).unwrap());
    // nothing to change is not a change
    let n = with(|a| a.changes.list().len()).unwrap();
    assert_eq!(mcp_call(port, &token, "update_task", json!({ "id": id, "title": "助手加的任务" })).unwrap()["unchanged"], true);
    assert_eq!(with(|a| a.changes.list().len()).unwrap(), n);
    // what is wrong is told, and nothing happens
    assert!(mcp_call(port, &token, "update_task", json!({ "id": id, "start": "2026-02-30" })).unwrap_err().contains("YYYY-MM-DD"));
    assert_eq!(with(|a| a.changes.list().len()).unwrap(), n);

    // looking only
    t.g().invoke_set_bool("mcp.write".into(), false);
    assert!(t.g().get_mcp().running && !t.g().get_mcp().write);
    let said = mcp_call(port, &token, "delete_task", json!({ "id": id })).unwrap_err();
    assert!(said.contains("允许修改日历"), "{said}");
    assert!(with({
        let id = id.clone();
        move |a| a.doc.tasks.contains_key(&id)
    })
    .unwrap());
    assert_eq!(mcp_call(port, &token, "get_task", json!({ "id": id })).unwrap()["title"], "助手加的任务");
    t.g().invoke_set_bool("mcp.write".into(), true);

    // a new token: asked first, then the old one is worth nothing
    t.g().invoke_action("mcp-reset-token".into());
    settle();
    assert_eq!(t.w.get_confirm_title(), "重新生成令牌？");
    t.answer("close");
    assert_eq!(secrets::get("mcp-token").as_deref(), Some(token.as_str()), "not without a yes");
    t.g().invoke_action("mcp-reset-token".into());
    settle();
    t.answer("primary");
    let new = secrets::get("mcp-token").unwrap();
    assert!(new != token && new.len() == 32);
    assert_eq!(t.msg().0, Severity::Info);
    assert_eq!(mcp_post(port, &token, "{}").0, 401);
    assert!(mcp_call(port, &new, "list_groups", json!({})).is_ok());

    // another port: the old one is let go of
    let other = free_port();
    t.g().invoke_set_num("mcp.port".into(), f32::from(other));
    assert!(t.g().get_mcp().running && listening(other) && !listening(port));
    assert_eq!(fluentcal_core::mcp::bridge::read_state(&t.dir), Some(other));
    // a port somebody else has: said on the page, and nothing runs
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    t.g().invoke_set_num("mcp.port".into(), f32::from(taken.local_addr().unwrap().port()));
    let m = t.g().get_mcp();
    assert!(m.enabled && !m.running && m.error.contains("占用"), "{}", m.error);
    assert!(!listening(other) && fluentcal_core::mcp::bridge::read_state(&t.dir).is_none());
    t.g().invoke_set_num("mcp.port".into(), f32::from(other));
    assert!(t.g().get_mcp().running && t.g().get_mcp().error.is_empty());

    // turned off: gone at once; the token stays for the next time
    t.g().invoke_set_bool("mcp.enabled".into(), false);
    let m = t.g().get_mcp();
    assert!(!m.enabled && !m.running && m.error.is_empty());
    assert!(!listening(other) && !t.dir.join("mcp.json").exists());
    assert_eq!(secrets::get("mcp-token").as_deref(), Some(new.as_str()));
    t.g().invoke_set_bool("mcp.enabled".into(), true);
    assert!(mcp_call(other, &new, "list_groups", json!({})).is_ok(), "the configuration an assistant was given still works");
    t.g().invoke_set_bool("mcp.enabled".into(), false);
    secrets::delete("mcp-token");
}
