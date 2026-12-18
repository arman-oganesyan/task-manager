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
    let window = app.get_webview_window(label).ok_or("Окно недоступно")?;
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
pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let about = MenuItem::with_id(app, "app-about", "О Task Manager", true, None::<&str>)?;
    let updates = MenuItem::with_id(
        app,
        "app-updates",
        "Проверить обновления…",
        true,
        None::<&str>,
    )?;
    let settings = MenuItem::with_id(app, "app-settings", "Настройки…", true, Some("CmdOrCtrl+,"))?;
    let quit = Stock::quit(app, Some("Выйти из Task Manager"))?;
    let application = Submenu::with_items(
        app,
        "Task Manager",
        true,
        &[&about, &updates, &Stock::separator(app)?, &settings],
    )?;
    #[cfg(target_os = "macos")]
    application.append_items(&[
        &Stock::separator(app)?,
        &Stock::services(app, Some("Службы"))?,
        &Stock::separator(app)?,
        &Stock::hide(app, Some("Скрыть Task Manager"))?,
        &Stock::hide_others(app, Some("Скрыть остальные"))?,
        &Stock::show_all(app, Some("Показать все"))?,
    ])?;
    application.append_items(&[&Stock::separator(app)?, &quit])?;
    let edit = Submenu::with_items(
        app,
        "Правка",
        true,
        &[
            &Stock::undo(app, Some("Отменить"))?,
            &Stock::redo(app, Some("Повторить"))?,
            &Stock::separator(app)?,
            &Stock::cut(app, Some("Вырезать"))?,
            &Stock::copy(app, Some("Копировать"))?,
            &Stock::paste(app, Some("Вставить"))?,
            &Stock::select_all(app, Some("Выбрать всё"))?,
        ],
    )?;
    let list = MenuItem::with_id(app, "view-list", "Список процессов", true, None::<&str>)?;
    let tree = MenuItem::with_id(app, "view-tree", "Дерево процессов", true, None::<&str>)?;
    let appearance = MenuItem::with_id(app, "view-appearance", "Оформление…", true, None::<&str>)?;
    let overview = MenuItem::with_id(
        app,
        "view-overview",
        "Обзор в строке меню",
        true,
        None::<&str>,
    )?;
    let view = Submenu::with_items(
        app,
        "Вид",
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
        "Окно",
        true,
        &[
            &Stock::minimize(app, Some("Свернуть"))?,
            &Stock::close_window(app, Some("Закрыть окно"))?,
        ],
    )?;
    app.set_menu(Menu::with_items(
        app,
        &[&application, &edit, &view, &window],
    )?)?;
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
