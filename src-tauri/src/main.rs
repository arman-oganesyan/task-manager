#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Task Manager (fork of NeoHtop) - a system monitor built with Tauri
//!
//! This is the main entry point for the application. It sets up the Tauri
//! application, initializes plugins, and configures window effects.

mod commands;
mod companion;
mod consumers;
mod desktop;
mod disk_cleanup;
mod gpu;
mod helper;
mod i18n;
mod inspect;
mod limiter;
mod model_info;
mod monitoring;
mod native_icons;
mod preferences;
mod sampling;
mod sensors;
mod state;
mod telemetry;
mod ui;

use state::AppState;
use tauri::Manager;

/// Main entry point for the application
///
/// # Panics
///
/// Will panic if:
/// - Unable to create the main window
/// - Failed to apply window effects
/// - Failed to initialize the application state
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some(limiter::GUARDIAN_ARG) {
        limiter::run_guardian(&args[1..]);
    }
    #[cfg(target_os = "linux")]
    if std::env::var("XDG_SESSION_TYPE").unwrap_or_default() == "wayland" {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }

    tauri::Builder::default()
        .setup(|app| {
            i18n::init(app.handle());
            let window = app.get_webview_window("main").unwrap();
            ui::setup_window_effects(&window).expect("Failed to apply window effects");
            desktop::setup(app.handle())?;
            if let Ok(dir) = app.path().app_config_dir() {
                app.state::<AppState>()
                    .limiter
                    .lock()
                    .map_err(|e| e.to_string())?
                    .start(dir);
            }
            // Limits must keep working with the window closed: sample on our
            // own while they are on. Hub::read is interval-gated, so this adds
            // no readings while the window already polls.
            let handle = app.handle().clone();
            std::thread::Builder::new()
                .name("neohtop-limiter-sampler".into())
                .spawn(move || loop {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    let state = handle.state::<AppState>();
                    let enabled = state.limiter.lock().map(|l| l.enabled()).unwrap_or(false);
                    if enabled {
                        if let Ok(mut hub) = state.hub.lock() {
                            let _ = hub.read(&state);
                        }
                    }
                })
                .ok();
            Ok(())
        })
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_os::init())
        .manage(AppState::new())
        .manage(preferences::Preferences::default())
        .manage(telemetry::Telemetry::default())
        .manage(desktop::DesktopState::default())
        .manage(disk_cleanup::CleanupState::default())
        .manage(inspect::Inspector::default())
        .manage(std::sync::Mutex::new(companion::CompanionState::default()))
        .on_window_event(companion::window_event)
        .invoke_handler(tauri::generate_handler![
            telemetry::track_usage,
            telemetry::analytics_configured,
            i18n::current_language,
            preferences::read_preferences,
            preferences::update_preferences,
            desktop::open_settings,
            desktop::settings_pane,
            desktop::open_about,
            commands::get_processes,
            consumers::resource_consumers,
            inspect::process_activity,
            inspect::process_control,
            inspect::model_unload,
            inspect::browser_tabs,
            inspect::browser_task_manager,
            inspect::browser_tab_metrics,
            sensors::temperatures,
            helper::helper_status,
            helper::install_helper,
            helper::uninstall_helper,
            commands::get_process_icons,
            commands::kill_process,
            sampling::get_overview,
            sampling::set_monitor_paused,
            sampling::set_monitor_interval,
            companion::configure_companion,
            companion::show_companion,
            companion::hide_companion,
            companion::open_main_window,
            companion::quit_app,
            companion::open_disk_cleanup,
            companion::open_resource_details,
            disk_cleanup::disk_scan_start,
            disk_cleanup::disk_scan_status,
            disk_cleanup::disk_scan_cancel,
            disk_cleanup::disk_release,
            disk_cleanup::disk_largest_files,
            disk_cleanup::disk_stale_files,
            disk_cleanup::disk_folder,
            disk_cleanup::disk_junk,
            disk_cleanup::trash_size,
            disk_cleanup::empty_trash,
            disk_cleanup::list_applications,
            disk_cleanup::get_app_icons,
            disk_cleanup::remove_items,
            disk_cleanup::reveal_in_finder,
            limiter::get_limits_config,
            limiter::set_limits_config,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            // Never leave a throttled group stopped behind us.
            if let tauri::RunEvent::Exit = event {
                limiter::shutdown();
            }
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen {
                has_visible_windows,
                ..
            } = event
            {
                // Reactivating the app must not steal focus from Settings or About.
                // Restore the monitor when all document windows are hidden instead.
                let auxiliary_visible = ["settings", "about"].iter().any(|label| {
                    app.get_webview_window(label)
                        .is_some_and(|window| window.is_visible().unwrap_or(false))
                });
                if !has_visible_windows || !auxiliary_visible {
                    let _ = companion::open_main(app);
                }
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, event);
        });
}
