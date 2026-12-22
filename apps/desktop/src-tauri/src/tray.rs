use tauri::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::palette;
use crate::state::{self, AppState};

/// Tray icon id, used to look it up when updating the tooltip.
pub const TRAY_ID: &str = "main";

const MENU_OPEN: &str = "open";
const MENU_TOGGLE_PAUSE: &str = "toggle-pause";
const MENU_TOGGLE_AUTOSTART: &str = "toggle-autostart";
const MENU_QUIT: &str = "quit";

/// Creates the tray icon with its menu and returns the pause item and the launch-at-login
/// check item so their state can be kept in sync later.
///
/// Left-clicking the icon toggles the palette on Windows and macOS. Linux tray
/// implementations (AppIndicator) only expose the menu, so "Open Drift" is the path there.
pub fn build(
    app: &tauri::App,
    paused: bool,
    autostart: bool,
) -> tauri::Result<(MenuItem<Wry>, CheckMenuItem<Wry>)> {
    let open_item = MenuItem::with_id(app, MENU_OPEN, "Open Drift", true, None::<&str>)?;
    let pause_item = MenuItem::with_id(
        app,
        MENU_TOGGLE_PAUSE,
        if paused {
            "Resume watching"
        } else {
            "Pause watching"
        },
        true,
        None::<&str>,
    )?;
    let autostart_item = CheckMenuItem::with_id(
        app,
        MENU_TOGGLE_AUTOSTART,
        "Launch at login",
        true,
        autostart,
        None::<&str>,
    )?;
    let quit_item = MenuItem::with_id(app, MENU_QUIT, "Quit Drift", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(
        app,
        &[
            &open_item,
            &pause_item,
            &autostart_item,
            &separator,
            &quit_item,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip(if paused { "Drift — paused" } else { "Drift" })
        .show_menu_on_left_click(false)
        .on_menu_event(on_menu_event)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                palette::toggle(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    builder.build(app)?;
    Ok((pause_item, autostart_item))
}

fn on_menu_event(app: &AppHandle, event: MenuEvent) {
    match event.id().as_ref() {
        MENU_OPEN => palette::show(app),
        MENU_TOGGLE_PAUSE => {
            let next = !app.state::<AppState>().settings().paused;
            if let Err(err) = state::set_paused(app, next) {
                tracing::error!(error = %err, "could not toggle the paused state");
            }
        }
        MENU_TOGGLE_AUTOSTART => {
            let next = !app
                .state::<AppState>()
                .autostart_enabled
                .load(std::sync::atomic::Ordering::Relaxed);
            if let Err(err) = state::set_autostart(app, next) {
                tracing::error!(error = %err, "could not toggle launch at login");
                // The OS refused; make the check mark match the real state again.
                let actual = app
                    .state::<AppState>()
                    .autostart_enabled
                    .load(std::sync::atomic::Ordering::Relaxed);
                let _ = app.state::<AppState>().autostart_item.set_checked(actual);
            }
        }
        MENU_QUIT => {
            tracing::info!("quit requested from the tray");
            app.exit(0);
        }
        other => tracing::debug!(id = other, "ignoring unknown tray menu item"),
    }
}
