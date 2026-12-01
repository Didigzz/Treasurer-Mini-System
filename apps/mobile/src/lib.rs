slint::include_modules!();

pub mod app;
pub mod platform;
pub mod update;
pub mod version;

pub fn run_app() -> anyhow::Result<()> {
    app::run()
}

#[cfg(target_os = "android")]
#[no_mangle]
pub fn android_main(android_app: slint::android::AndroidApp) {
    let internal = android_app.internal_data_path().unwrap_or_default();
    let databases = internal
        .parent()
        .map(|parent| parent.join("databases"))
        .unwrap_or_else(|| internal.clone());
    let backups = android_app
        .external_data_path()
        .unwrap_or_else(|| internal.join("backups"));
    let updates = internal
        .parent()
        .map(|parent| parent.join("cache").join("updates"))
        .unwrap_or_else(|| internal.join("updates"));

    platform::set_android_paths(databases.join("treasurer.db"), backups, updates);
    use slint::android::android_activity::{MainEvent, PollEvent};
    slint::android::init_with_event_listener(android_app, |event| {
        if matches!(event, PollEvent::Main(MainEvent::Resume { .. })) {
            update::install::notify_resume();
        }
    })
    .expect("failed to initialize Slint on Android");

    if let Err(error) = run_app() {
        eprintln!("{error:#}");
    }
}
