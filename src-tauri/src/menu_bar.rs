use tauri::tray::MouseButton;
use tauri::tray::MouseButtonState;
use tauri::tray::TrayIcon;
use tauri::tray::TrayIconEvent;
use tauri::AppHandle;
use tauri::LogicalPosition;
use tauri::Manager;
use tauri::Rect;
use tauri::WebviewUrl;
use tauri::WebviewWindowBuilder;

pub const LABEL: &str = "menu-bar";
const WIDTH: f64 = 328.0;
const HEIGHT: f64 = 410.0;
const GAP: f64 = 6.0;

pub fn build(app: &AppHandle) -> tauri::Result<()> {
    WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html".into()))
        .title("Signal menu bar")
        .inner_size(WIDTH, HEIGHT)
        .decorations(false)
        .resizable(false)
        .visible(false)
        .focused(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .transparent(true)
        .shadow(true)
        .build()?;
    Ok(())
}

pub fn handle_tray_event(tray: &TrayIcon, event: TrayIconEvent) {
    if let TrayIconEvent::Click {
        button: MouseButton::Left | MouseButton::Right,
        button_state: MouseButtonState::Up,
        rect,
        ..
    } = event
    {
        if let Err(err) = toggle(tray.app_handle(), rect) {
            eprintln!("signal tray: failed to toggle menu bar popover: {err}");
        }
    }
}

fn toggle(app: &AppHandle, tray_rect: Rect) -> tauri::Result<()> {
    let Some(window) = app.get_webview_window(LABEL) else {
        return Ok(());
    };
    if window.is_visible()? {
        return window.hide();
    }

    // On macOS Tao scales the cursor by the primary display, but tray bounds
    // use the display containing the tray. Position the window in points.
    if let Some(primary) = window.primary_monitor()? {
        let cursor = window
            .cursor_position()?
            .to_logical::<f64>(primary.scale_factor());
        let monitor = window
            .monitor_from_point(cursor.x, cursor.y)?
            .unwrap_or(primary);
        let scale = monitor.scale_factor();
        let tray_position = tray_rect.position.to_logical::<f64>(scale);
        let tray_size = tray_rect.size.to_logical::<f64>(scale);
        let work_area = monitor.work_area();
        let work_position = work_area.position.to_logical::<f64>(scale);
        let work_size = work_area.size.to_logical::<f64>(scale);
        let min_x = work_position.x + GAP;
        let max_x = (work_position.x + work_size.width - WIDTH - GAP).max(min_x);
        let x = tray_position.x.clamp(min_x, max_x);
        let y = (tray_position.y + tray_size.height).max(work_position.y) + GAP;

        window.set_position(LogicalPosition::new(x, y))?;
    }

    window.show()?;
    super::sync_window_state(app, LABEL);
    window.set_focus()
}
