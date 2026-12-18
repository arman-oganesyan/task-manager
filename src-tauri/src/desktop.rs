//! Native application menus and persistent auxiliary windows.
use std::sync::Mutex;
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem as Stock, Submenu},
    AppHandle, Emitter, Manager,
};
#[derive(Default)]
pub struct DesktopState(pub Mutex<String>);
fn show(app: &AppHandle, label: &str) -> Result<(), String> {
    crate::companion::hide(app);
    let window = app
        .get_webview_window(label)
        .ok_or_else(|| crate::tr!("Окно недоступно"))?;
    window.unminimize().map_err(|e| e.to_string())?;
    window.show().map_err(|e| e.to_string())?;
    window.set_focus().map_err(|e| e.to_string())
}
#[tauri::command]
pub fn open_settings(app: AppHandle, pane: Option<String>) -> Result<(), String> {
    if let Some(pane) = pane {
        if pane == "general" || pane == "appearance" || pane == "privacy" {
            *app.state::<DesktopState>()
                .0
                .lock()
                .map_err(|e| e.to_string())? = pane.clone();
            app.emit_to("settings", "settings-pane", pane)
                .map_err(|e| e.to_string())?;
        }
    }
    crate::telemetry::track(&app, "settings_open", None);
    show(&app, "settings")
}
#[tauri::command]
pub fn settings_pane(app: AppHandle) -> String {
    app.state::<DesktopState>()
        .0
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default()
}
#[tauri::command]
pub fn open_about(app: AppHandle, check: bool) -> Result<(), String> {
    show(&app, "about")?;
    if check {
        app.emit_to("about", "check-updates", ())
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
fn install_menu(app: &AppHandle) -> tauri::Result<()> {
    let about = MenuItem::with_id(
        app,
        "app-about",
        crate::tr!("О Task Manager"),
        true,
        None::<&str>,
    )?;
    let updates = MenuItem::with_id(
        app,
        "app-updates",
        crate::tr!("Проверить обновления…"),
        true,
        None::<&str>,
    )?;
    let settings = MenuItem::with_id(
        app,
        "app-settings",
        crate::tr!("Настройки…"),
        true,
        Some("CmdOrCtrl+,"),
    )?;
    let quit = Stock::quit(app, Some(crate::tr!("Выйти из Task Manager").as_str()))?;
    let application = Submenu::with_items(
        app,
        "Task Manager",
        true,
        &[&about, &updates, &Stock::separator(app)?, &settings],
    )?;
    #[cfg(target_os = "macos")]
    application.append_items(&[
        &Stock::separator(app)?,
        &Stock::services(app, Some(crate::tr!("Службы").as_str()))?,
        &Stock::separator(app)?,
        &Stock::hide(app, Some(crate::tr!("Скрыть Task Manager").as_str()))?,
        &Stock::hide_others(app, Some(crate::tr!("Скрыть остальные").as_str()))?,
        &Stock::show_all(app, Some(crate::tr!("Показать все").as_str()))?,
    ])?;
    application.append_items(&[&Stock::separator(app)?, &quit])?;
    let edit = Submenu::with_items(
        app,
        crate::tr!("Правка"),
        true,
        &[
            &Stock::undo(app, Some(crate::tr!("Отменить").as_str()))?,
            &Stock::redo(app, Some(crate::tr!("Повторить##redo").as_str()))?,
            &Stock::separator(app)?,
            &Stock::cut(app, Some(crate::tr!("Вырезать").as_str()))?,
            &Stock::copy(app, Some(crate::tr!("Копировать").as_str()))?,
            &Stock::paste(app, Some(crate::tr!("Вставить").as_str()))?,
            &Stock::select_all(app, Some(crate::tr!("Выбрать всё").as_str()))?,
        ],
    )?;
    let list = MenuItem::with_id(
        app,
        "view-list",
        crate::tr!("Список процессов"),
        true,
        None::<&str>,
    )?;
    let tree = MenuItem::with_id(
        app,
        "view-tree",
        crate::tr!("Дерево процессов"),
        true,
        None::<&str>,
    )?;
    let appearance = MenuItem::with_id(
        app,
        "view-appearance",
        crate::tr!("Оформление…"),
        true,
        None::<&str>,
    )?;
    let overview = MenuItem::with_id(
        app,
        "view-overview",
        crate::tr!("Обзор в строке меню"),
        true,
        None::<&str>,
    )?;
    let view = Submenu::with_items(
        app,
        crate::tr!("Вид##menu"),
        true,
        &[
            &list,
            &tree,
            &Stock::separator(app)?,
            &overview,
            &appearance,
        ],
    )?;
    let window = Submenu::with_items(
        app,
        crate::tr!("Окно"),
        true,
        &[
            &Stock::minimize(app, Some(crate::tr!("Свернуть##window").as_str()))?,
            &Stock::close_window(app, Some(crate::tr!("Закрыть окно").as_str()))?,
        ],
    )?;
    app.set_menu(Menu::with_items(
        app,
        &[&application, &edit, &view, &window],
    )?)?;
    Ok(())
}

/// Rebuilds the menu bar in the current language (main thread only).
pub fn refresh_menu(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = install_menu(&handle);
    });
}

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    install_menu(app)?;
    app.on_menu_event(|app, event| {
        let _ = match event.id.as_ref() {
            "app-settings" => open_settings(app.clone(), None),
            "app-about" => open_about(app.clone(), false),
            "app-updates" => open_about(app.clone(), true),
            "view-appearance" => open_settings(app.clone(), Some("appearance".into())),
            "view-overview" => {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = crate::companion::show_companion(handle).await;
                });
                Ok(())
            }
            command @ ("view-list" | "view-tree") => {
                crate::companion::open_main(app).and_then(|_| {
                    app.emit_to("main", "app-command", command)
                        .map_err(|e| e.to_string())
                })
            }
            _ => Ok(()),
        };
    });
    Ok(())
}
