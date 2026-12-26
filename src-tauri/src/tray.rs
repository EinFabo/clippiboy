//! Tray icon: the only way back when the window is hidden.
//!
//! Menu and hotkeys call the same functions (`crate::save_clip_and_notify`,
//! `crate::toggle_buffer_and_notify`) so both routes behave identically.

use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::Manager;

use crate::model::EngineStatus;
use crate::state::AppState;

pub const ID: &str = "main";

/// Menu entries and icons that get toggled while running.
pub struct TrayHandles {
    toggle: CheckMenuItem<tauri::Wry>,
    save: MenuItem<tauri::Wry>,
    record: MenuItem<tauri::Wry>,
    last_recording: std::sync::atomic::AtomicBool,
    /// Both follow the accent colour — see [`set_logo`].
    active_icon: parking_lot::Mutex<Image<'static>>,
    idle_icon: parking_lot::Mutex<Image<'static>>,
    /// Tooltip last set — saves resetting it once a second.
    last_tooltip: parking_lot::Mutex<String>,
    last_active: std::sync::atomic::AtomicBool,
}

/// Detach the image buffer from the app handle so it can live in `TrayHandles`.
fn owned(icon: &Image<'_>) -> Image<'static> {
    Image::new_owned(icon.rgba().to_vec(), icon.width(), icon.height())
}

/// A tray icon of its own: just the mark, cut out round. The full logo carries
/// the wordmark, and at 16 px that is nothing but a smudge.
const TRAY_PNG: &[u8] = include_bytes!("../icons/tray.png");

/// Greyscale variant of the app icon for "buffer off".
///
/// Works directly on the RGBA data of the already decoded icon — which is why
/// it needs no extra asset.
fn dimmed(icon: &Image<'_>) -> Image<'static> {
    let mut rgba = icon.rgba().to_vec();
    for pixel in rgba.chunks_exact_mut(4) {
        let grey = (pixel[0] as u32 * 30 + pixel[1] as u32 * 59 + pixel[2] as u32 * 11) / 100;
        pixel[0] = grey as u8;
        pixel[1] = grey as u8;
        pixel[2] = grey as u8;
        pixel[3] = (pixel[3] as u32 * 65 / 100) as u8;
    }
    Image::new_owned(rgba, icon.width(), icon.height())
}

pub fn build(app: &tauri::AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open ClippiBoy", true, None::<&str>)?;
    let toggle = CheckMenuItem::with_id(
        app,
        "toggle",
        "Replay buffer running",
        true,
        false,
        None::<&str>,
    )?;
    let save = MenuItem::with_id(app, "save", "Save clip", false, None::<&str>)?;
    // Always available, unlike "Save clip": a screenshot brings its own capture
    // session and does not care whether the buffer is running.
    let shot = MenuItem::with_id(app, "shot", "Take screenshot", true, None::<&str>)?;
    let record = MenuItem::with_id(app, "record", "Start recording", true, None::<&str>)?;
    // Reachable from the tray on purpose: someone testing a fault for us may
    // never open the window at all, and "send me the log" has to be one click
    // rather than a path to dictate.
    let logs = MenuItem::with_id(app, "logs", "Open log folder", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &open,
            &PredefinedMenuItem::separator(app)?,
            &toggle,
            &save,
            &shot,
            &record,
            &PredefinedMenuItem::separator(app)?,
            &logs,
            &quit,
        ],
    )?;

    let base_icon = Image::from_bytes(TRAY_PNG)
        .map(|icon| owned(&icon))
        .unwrap_or_else(|err| {
            log::warn!("could not read the tray icon: {err}");
            app.default_window_icon()
                .map(owned)
                .unwrap_or_else(|| Image::new_owned(vec![0; 4], 1, 1))
        });
    // Recoloured here only until the main window sends the logo it draws
    // (`set_logo`) — a moment after start.
    let accent = app.state::<AppState>().config_snapshot().accent();
    let active_icon = crate::tint::tint(&base_icon, &accent);
    let idle_icon = dimmed(&active_icon);
    window_icon(app, &accent);

    TrayIconBuilder::with_id(ID)
        .icon(idle_icon.clone())
        .tooltip("ClippiBoy · buffer off")
        .menu(&menu)
        // Without this a left click on Windows opens the menu, not the window.
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_main_window(app),
            "toggle" => {
                let app = app.clone();
                std::thread::spawn(move || crate::toggle_buffer_and_notify(&app));
            }
            "save" => {
                let app = app.clone();
                // Muxing takes a moment — do not do it on the menu thread.
                std::thread::spawn(move || crate::save_clip_and_notify(&app, None));
            }
            "record" => {
                let app = app.clone();
                std::thread::spawn(move || crate::toggle_recording_and_notify(&app));
            }
            "shot" => {
                let app = app.clone();
                // Reading the picture back takes a moment — not on the menu
                // thread, the menu would stay open until it is done.
                std::thread::spawn(move || {
                    let _ = crate::take_screenshot_and_notify(&app);
                });
            }
            "logs" => {
                use tauri_plugin_opener::OpenerExt;
                let dir = crate::logging::log_dir();
                if let Err(err) = app.opener().open_path(dir.to_string_lossy(), None::<&str>) {
                    log::warn!("could not open the log folder: {err}");
                }
            }
            // Closed, not muxed: the next start finishes the recording. A save
            // in progress is waited for first.
            "quit" => crate::quit(app),
            other => log::warn!("Unbekannter Tray-Eintrag: {other}"),
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        })
        .build(app)?;

    app.manage(TrayHandles {
        toggle,
        save,
        record,
        last_recording: std::sync::atomic::AtomicBool::new(false),
        active_icon: parking_lot::Mutex::new(active_icon),
        idle_icon: parking_lot::Mutex::new(idle_icon),
        last_tooltip: parking_lot::Mutex::new(String::new()),
        last_active: std::sync::atomic::AtomicBool::new(false),
    });
    Ok(())
}

/// The logo as the main window drew it, in the colours on screen — for the tray
/// and the task bar. Sent on every change of the accent (`lib/accent.ts`), so
/// the icons are the very logo the app shows, in every style.
///
/// The one in the tray is swapped at once if it is showing; the other of the
/// pair waits for the next change of state in [`refresh`].
pub fn set_logo(app: &tauri::AppHandle, logo: Image<'static>) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_icon(logo.clone());
        big_icon(&window, &logo);
    }
    let Some(handles) = app.try_state::<TrayHandles>() else {
        return;
    };
    let active = logo;
    let idle = dimmed(&active);
    let showing = if handles
        .last_active
        .load(std::sync::atomic::Ordering::SeqCst)
    {
        active.clone()
    } else {
        idle.clone()
    };
    *handles.active_icon.lock() = active;
    *handles.idle_icon.lock() = idle;
    if let Some(tray) = app.tray_by_id(ID) {
        let _ = tray.set_icon(Some(showing));
    }
}

/// The icon in the task bar and in Alt+Tab, recoloured here in the core — only
/// for the moment after start, until the main window has drawn the real one
/// (see [`set_logo`]). Only the main window has one there; the banner and the
/// console stay out of the task bar.
fn window_icon(app: &tauri::AppHandle, accent: &crate::model::Accent) {
    let (Some(window), Some(icon)) = (app.get_webview_window("main"), app.default_window_icon())
    else {
        return;
    };
    let tinted = crate::tint::tint(icon, accent);
    let _ = window.set_icon(tinted.clone());
    big_icon(&window, &tinted);
}

/// The large icon of the window, beside the small one `set_icon` sets.
///
/// Tauri's `set_icon` only reaches `ICON_SMALL`. The task bar, Alt+Tab and the
/// Task Manager's app list take `ICON_BIG`, and without one of ours they fall
/// back to the violet icon inside the exe — the colour changed in the tray and
/// the title, but never there.
#[cfg(windows)]
fn big_icon(window: &tauri::WebviewWindow, logo: &Image<'_>) {
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateIcon, DestroyIcon, SendMessageW, HICON, ICON_BIG, WM_SETICON,
    };

    /// The icon we set last. Windows keeps using it until the next one is in,
    /// so it is freed only then — in RGB mode a new one comes several times a
    /// second.
    static LAST: AtomicIsize = AtomicIsize::new(0);

    // Tauri hands out its own `windows` version's HWND — only the pointer counts.
    let Ok(hwnd) = window.hwnd().map(|h| HWND(h.0)) else {
        return;
    };
    let (width, height) = (logo.width(), logo.height());
    // Windows wants the colours as BGRA, and a mask of zeros so the alpha
    // channel alone decides what shows.
    let mut bgra = logo.rgba().to_vec();
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let mask = vec![0u8; (width.div_ceil(32) * 4 * height) as usize];
    let icon = unsafe {
        CreateIcon(
            None,
            width as i32,
            height as i32,
            1,
            32,
            mask.as_ptr(),
            bgra.as_ptr(),
        )
    };
    let Ok(icon) = icon else {
        log::warn!("could not build the task bar icon");
        return;
    };
    unsafe {
        SendMessageW(
            hwnd,
            WM_SETICON,
            WPARAM(ICON_BIG as usize),
            LPARAM(icon.0 as isize),
        );
    }
    let previous = LAST.swap(icon.0 as isize, Ordering::SeqCst);
    if previous != 0 {
        unsafe {
            let _ = DestroyIcon(HICON(previous as *mut std::ffi::c_void));
        }
    }
}

#[cfg(not(windows))]
fn big_icon(_window: &tauri::WebviewWindow, _logo: &Image<'_>) {}

/// The main window up and in front — from the tray, a second start, a link
/// opened in the browser. tao's `set_focus` stays here: a browser or the task
/// bar is in front then, not a game, and without its fallback the window
/// would often stay behind the browser that opened the link.
pub fn show_main_window(app: &tauri::AppHandle) {
    crate::intro::cut(app);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// The main window up, asked to the front without forcing it — from the
/// console, with a game behind. tao's `set_focus` would fake an Alt press
/// into the game when Windows refuses (`focus`); refused here, the window
/// stays behind and its task bar button blinks.
pub fn bring_main_window_over_game(app: &tauri::AppHandle) {
    crate::intro::cut(app);
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        if !crate::focus::request(&window, "main window") {
            crate::focus::flash(&window);
        }
    }
}

/// Notes `next` as the tooltip shown; true when it differs from the last one.
fn take_if_changed(last: &mut String, next: &str) -> bool {
    if last == next {
        return false;
    }
    next.clone_into(last);
    true
}

/// Bring tooltip, icon and menu state in line with the status. Runs once a second.
pub fn refresh(app: &tauri::AppHandle, status: &EngineStatus) {
    let Some(handles) = app.try_state::<TrayHandles>() else {
        return;
    };
    let Some(tray) = app.tray_by_id(ID) else {
        return;
    };

    let mut tooltip = if status.recording {
        let total = status.recording_seconds as u64;
        format!(
            "ClippiBoy · recording {}:{:02}:{:02}",
            total / 3600,
            total / 60 % 60,
            total % 60
        )
    } else if status.buffer_active {
        let mut text = format!(
            "ClippiBoy · buffer running — {} s",
            status.buffered_seconds.round() as u32
        );
        if let Some(game) = &status.game {
            text.push_str(" · ");
            text.push_str(game);
        }
        text
    } else {
        match &status.game {
            Some(game) => format!("ClippiBoy · buffer off · {game}"),
            None => "ClippiBoy · buffer off".to_string(),
        }
    };
    if status.streamer {
        tooltip.push_str(" · streamer mode");
    }

    // Decided and queued under the lock, so two refreshes (the status thread,
    // a settings restart) reach the tray in the order they decided. Never
    // `set_tooltip` itself under it: that waits for the main thread, and a
    // `refresh` from there would have waited on this lock for good. Queueing
    // does not wait, and on the main thread it runs at once.
    {
        let mut last = handles.last_tooltip.lock();
        if take_if_changed(&mut last, &tooltip) {
            let tray = tray.clone();
            let _ = app.run_on_main_thread(move || {
                let _ = tray.set_tooltip(Some(&tooltip));
            });
        }
    }

    let was_recording = handles
        .last_recording
        .swap(status.recording, std::sync::atomic::Ordering::SeqCst);
    if was_recording != status.recording {
        let _ = handles.record.set_text(if status.recording {
            "Stop recording"
        } else {
            "Start recording"
        });
    }

    let was_active = handles
        .last_active
        .swap(status.buffer_active, std::sync::atomic::Ordering::SeqCst);
    if was_active != status.buffer_active {
        let icon = if status.buffer_active {
            handles.active_icon.lock().clone()
        } else {
            handles.idle_icon.lock().clone()
        };
        let _ = tray.set_icon(Some(icon));
        let _ = handles.toggle.set_checked(status.buffer_active);
        let _ = handles.save.set_enabled(status.buffer_active);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tooltip_is_set_only_when_it_changes() {
        let mut last = String::new();
        assert!(take_if_changed(&mut last, "ClippiBoy · buffer off"));
        assert_eq!(last, "ClippiBoy · buffer off");
        assert!(!take_if_changed(&mut last, "ClippiBoy · buffer off"));
        assert!(take_if_changed(
            &mut last,
            "ClippiBoy · buffer running — 30 s"
        ));
        assert_eq!(last, "ClippiBoy · buffer running — 30 s");
    }
}
