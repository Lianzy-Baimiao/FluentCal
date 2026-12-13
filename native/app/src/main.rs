// No console window in release builds (debug builds keep it for the log).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let mut args = std::env::args_os().skip(1);
    let command = args.next();
    if command.as_deref() == Some(std::ffi::OsStr::new("--check-google-desktop")) {
        let ready = match args.next() {
            Some(path) => fluentcal_core::external::validate_google_desktop(std::path::Path::new(&path)),
            None => fluentcal_core::external::google_client_ready(),
        };
        std::process::exit(if ready { 0 } else { 2 });
    }
    if command.as_deref() == Some(std::ffi::OsStr::new("--check-microsoft-client")) {
        let expected = args.next().map(|value| value.to_string_lossy().into_owned());
        let configured = fluentcal_core::external::Provider::Outlook.client_id();
        let valid = fluentcal_core::external::microsoft_client_ready()
            && expected.as_deref().is_none_or(|expected| expected == configured);
        std::process::exit(if valid { 0 } else { 2 });
    }
    fluentcal_app::startup::main();
}
