use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

/// Label of the single palette window declared in `tauri.conf.json`.
pub const LABEL: &str = "palette";

/// Event sent to the frontend every time the palette becomes visible. The frontend uses
/// it to refresh its state and replay the entrance animation.
pub const SHOWN_EVENT: &str = "palette-shown";

/// Distance from the active monitor's top edge, as a fraction of its height.
const TOP_ANCHOR: f64 = 0.16;

/// Shows the palette over the monitor under the cursor and focuses it, so hotkey typing
/// lands in the palette immediately.
pub fn show(app: &AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else {
        tracing::warn!("palette window is not available yet");
        return;
    };

    // Position while still hidden to avoid a visible jump.
    if let Err(err) = position_on_active_monitor(&window) {
        tracing::warn!(error = %err, "could not position the palette; leaving it where it is");
    }
    tracing::debug!("showing palette");
    if let Err(err) = window.show() {
        tracing::error!(error = %err, "could not show the palette");
        return;
    }
    if let Err(err) = window.set_focus() {
        tracing::warn!(error = %err, "could not focus the palette");
    }
    tracing::debug!(
        visible = ?window.is_visible(),
        focused = ?window.is_focused(),
        "palette focus requested"
    );
    if let Err(err) = window.emit(SHOWN_EVENT, ()) {
        tracing::warn!(error = %err, "could not announce that the palette was shown");
    }
}

/// Gives focus back to the palette after a native dialog closes, without repositioning
/// it or replaying the `palette-shown` announcement. Falls back to a full show if the
/// window is somehow no longer visible.
pub fn focus(app: &AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    match window.is_visible() {
        Ok(true) => {
            if let Err(err) = window.set_focus() {
                tracing::warn!(error = %err, "could not refocus the palette");
            }
        }
        _ => show(app),
    }
}

/// Hides the palette. The process stays alive in the tray.
pub fn hide(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        tracing::debug!("hiding palette");
        if let Err(err) = window.hide() {
            tracing::warn!(error = %err, "could not hide the palette");
        }
    }
}

/// Hides the palette when it is visible, otherwise shows it.
pub fn toggle(app: &AppHandle) {
    let visible = app
        .get_webview_window(LABEL)
        .and_then(|window| window.is_visible().ok())
        .unwrap_or(false);
    if visible {
        hide(app);
    } else {
        show(app);
    }
}

fn position_on_active_monitor(window: &WebviewWindow) -> tauri::Result<()> {
    let monitor = window
        .cursor_position()
        .ok()
        .and_then(|cursor| {
            window
                .available_monitors()
                .ok()?
                .into_iter()
                .find(|monitor| {
                    monitor_contains(monitor.position(), monitor.size(), cursor.x, cursor.y)
                })
        })
        .or_else(|| window.primary_monitor().ok().flatten());

    let Some(monitor) = monitor else {
        // No monitor information (rare); fall back to the toolkit's own centering.
        return window.center();
    };

    let size = window.outer_size()?;
    let (x, y) = anchor_position(
        monitor.position().x,
        monitor.position().y,
        monitor.size().width,
        monitor.size().height,
        size.width,
        size.height,
    );
    window.set_position(PhysicalPosition::new(x, y))
}

fn monitor_contains(
    position: &PhysicalPosition<i32>,
    size: &PhysicalSize<u32>,
    x: f64,
    y: f64,
) -> bool {
    let left = f64::from(position.x);
    let top = f64::from(position.y);
    x >= left && y >= top && x < left + f64::from(size.width) && y < top + f64::from(size.height)
}

/// Top-left corner, in physical pixels, for a window of `window_width` x `window_height`
/// centered horizontally on a monitor at (`left`, `top`) with the given size. Vertically
/// the window sits at [`TOP_ANCHOR`] of the monitor height, and never above its top edge.
fn anchor_position(
    left: i32,
    top: i32,
    monitor_width: u32,
    monitor_height: u32,
    window_width: u32,
    window_height: u32,
) -> (i32, i32) {
    let centered = (i64::from(monitor_width) - i64::from(window_width)) / 2;
    let x = i64::from(left) + centered.max(0);

    let preferred = (f64::from(monitor_height) * TOP_ANCHOR).round() as i64;
    let room = (i64::from(monitor_height) - i64::from(window_height)).max(0);
    let y = i64::from(top) + preferred.min(room);

    (x as i32, y as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centers_horizontally_and_anchors_near_the_top() {
        // 1920x1080 monitor at the origin, 720x480 palette.
        let (x, y) = anchor_position(0, 0, 1920, 1080, 720, 480);
        assert_eq!(x, 600);
        assert_eq!(y, 173); // 1080 * 0.16 = 172.8
    }

    #[test]
    fn respects_monitor_offsets_on_multi_monitor_setups() {
        // Secondary 2560x1440 monitor positioned to the right of the primary one.
        let (x, y) = anchor_position(1920, -200, 2560, 1440, 720, 480);
        assert_eq!(x, 1920 + 920);
        assert_eq!(y, -200 + 230);
    }

    #[test]
    fn clamps_when_the_window_does_not_fit() {
        let (x, y) = anchor_position(100, 50, 640, 400, 720, 480);
        assert_eq!(x, 100);
        assert_eq!(y, 50);
    }

    #[test]
    fn containment_handles_negative_monitor_origins() {
        let position = PhysicalPosition::new(-1920, 0);
        let size = PhysicalSize::new(1920u32, 1080u32);
        assert!(monitor_contains(&position, &size, -100.0, 500.0));
        assert!(!monitor_contains(&position, &size, 10.0, 500.0));
    }
}
