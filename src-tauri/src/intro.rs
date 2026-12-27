//! The intro: on the first start and the first start after an update, the
//! rendered logo plays over the desktop before the window opens.
//!
//! A window of its own, transparent and borderless, exactly where the main
//! window will open, so the logo can land where the main window's start cover
//! shows it. The main window loads hidden meanwhile. When the page has formed
//! the main window's box, [`finish`] shows the main window under it, without
//! Windows' own opening animation; the page fades out above it and asks to be
//! closed.
//!
//! Clicks pass through the window: it covers as much of the desktop as the main
//! window will, for about eight seconds.
//!
//! Two switches for trying it out, read at start:
//! - `CLIPPIBOY_INTRO=1` plays it on every start, `=slow` also keeps the main
//!   window "loading", to see the hand-over to the start cover;
//! - `CLIPPIBOY_INTRO_GLOW=0` leaves out the dark glow behind the logo.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "intro";

/// Holds the version whose intro was played last.
const SEEN_FILE: &str = "intro-seen";

/// The page ends the intro itself; this is for a page that never does. Counted
/// from when its video started playing: the whole run is about eleven seconds.
const PLAY_LONGEST: Duration = Duration::from_secs(15);

/// For a page whose video never starts. Generous: a first start that an
/// antivirus is scanning, or the debug build's dev server compiling, can take
/// many seconds to bring the page up, and the intro must not be cut off
/// halfway for it.
const PAGE_LATEST: Duration = Duration::from_secs(15);

/// Everything the buffer's auto-start waits for the intro at most.
pub const LONGEST: Duration = Duration::from_secs(PAGE_LATEST.as_secs() + PLAY_LONGEST.as_secs());

/// The page opens up in about a second (`SHOW_MS` + `OPEN_MS` in
/// src/intro/Intro.tsx) and then asks to be closed; this is for one that does
/// not ask.
const CLOSE_LATEST: Duration = Duration::from_millis(2500);

/// Windows' opening animation stays off for the main window this long — it
/// would zoom the window in under the box, and its shadow with it.
const NO_TRANSITIONS: Duration = Duration::from_secs(1);

/// The main window's own, from tauri.conf.json: equal arguments share its
/// browser process, which is up by now, and its GPU.
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";

/// The main window's page has its settings, clips and devices (or gave up on
/// them); until then it shows its start cover.
static MAIN_READY: AtomicBool = AtomicBool::new(false);
/// The intro window is up and has not handed over yet.
static RUNNING: AtomicBool = AtomicBool::new(false);
/// Counts the runs, so the safety finish of one run leaves a later run alone.
static RUN: AtomicU32 = AtomicU32::new(0);
/// When this run's video started playing, if it has.
static PLAYING_AT: parking_lot::Mutex<Option<Instant>> = parking_lot::Mutex::new(None);

fn forced() -> Option<String> {
    std::env::var("CLIPPIBOY_INTRO")
        .ok()
        .filter(|value| !value.is_empty() && value != "0")
}

fn slow() -> bool {
    forced().as_deref() == Some("slow")
}

fn glow() -> bool {
    std::env::var("CLIPPIBOY_INTRO_GLOW").map_or(true, |value| value != "0")
}

/// Whether the intro is due on this start: the first one, or the first of a
/// new version. Notes the version as seen, so the next start goes without.
pub fn due(app: &tauri::AppHandle) -> bool {
    let version = app.package_info().version.to_string();
    let path = crate::config::data_dir().join(SEEN_FILE);
    let seen = std::fs::read_to_string(&path).unwrap_or_default();
    let due = forced().is_some() || seen.trim() != version;
    if due {
        let _ = std::fs::create_dir_all(crate::config::data_dir());
        if let Err(err) = std::fs::write(&path, &version) {
            log::warn!("intro: could not note the version as seen: {err}");
        }
    }
    due
}

/// Put the intro over where the main window will open. False when it could not
/// be: the caller shows the main window at once then.
pub fn start(app: &tauri::AppHandle) -> bool {
    let Some(main) = app.get_webview_window("main") else {
        return false;
    };
    let (Ok(position), Ok(size)) = (main.inner_position(), main.inner_size()) else {
        return false;
    };
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("intro.html".into()))
        .title("ClippiBoy")
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .resizable(false)
        .focused(false)
        .visible(false)
        .additional_browser_args(BROWSER_ARGS)
        .disable_drag_drop_handler()
        .build();
    let window = match window {
        Ok(window) => window,
        Err(err) => {
            log::error!("could not create the intro window: {err}");
            return false;
        }
    };
    let _ = window.set_position(position);
    let _ = window.set_size(size);
    if let Err(err) = window.set_ignore_cursor_events(true) {
        log::warn!("intro: stays clickable: {err}");
    }
    RUNNING.store(true, Ordering::SeqCst);
    *PLAYING_AT.lock() = None;
    let run = RUN.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = window.show();
    log::info!("intro: started");
    let app = app.clone();
    let made = Instant::now();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(100));
        if RUN.load(Ordering::SeqCst) != run || !RUNNING.load(Ordering::SeqCst) {
            return;
        }
        let (limit, why) = match *PLAYING_AT.lock() {
            Some(at) => (at + PLAY_LONGEST, "its page never ended it"),
            None => (made + PAGE_LATEST, "its video never started"),
        };
        if Instant::now() >= limit {
            log::warn!("intro: {why} — the main window comes up without it");
            // `cut`, not `finish`: nothing of a page that is this late may
            // still play over the main window.
            cut(&app);
            crate::tray::bring_main_window_over_game(&app);
            return;
        }
    });
    true
}

/// The intro is over: the main window comes up under it, and the intro window
/// goes once its page has faded out.
pub fn finish(app: &tauri::AppHandle) {
    if !RUNNING.swap(false, Ordering::SeqCst) {
        return;
    }
    log::info!("intro: handed over to the main window");
    let run = RUN.load(Ordering::SeqCst);
    let main = app.get_webview_window("main");
    if let Some(window) = &main {
        transitions(window, false);
    }
    // Asked to the front, not forced: the intro lets clicks through, so the
    // user may be in a game or another program by now, and `set_focus` would
    // fake an Alt press into it.
    crate::tray::bring_main_window_over_game(app);
    let _ = app.emit_to("main", "intro-finished", ());
    let app = app.clone();
    // Both only for this run: a later one may have started meanwhile, under
    // the same label.
    std::thread::spawn(move || {
        std::thread::sleep(NO_TRANSITIONS);
        if RUN.load(Ordering::SeqCst) != run {
            return;
        }
        if let Some(window) = &main {
            transitions(window, true);
        }
        std::thread::sleep(CLOSE_LATEST.saturating_sub(NO_TRANSITIONS));
        if RUN.load(Ordering::SeqCst) == run {
            close(&app);
        }
    });
}

/// Wait while the intro plays, `limit` at most: what would draw over it or
/// make it stutter — the buffer coming up with its banner, its capture and
/// its encoder — starts once it has handed over.
pub fn wait_over(limit: Duration) {
    let until = std::time::Instant::now() + limit;
    while RUNNING.load(Ordering::SeqCst) && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Windows' animations when the window opens, closes or is minimized.
#[cfg(windows)]
fn transitions(window: &tauri::WebviewWindow, on: bool) {
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: isize, attribute: u32, value: *const i32, size: u32) -> i32;
    }
    const DWMWA_TRANSITIONS_FORCEDISABLED: u32 = 3;
    let Ok(hwnd) = window.hwnd() else {
        return;
    };
    let disabled: i32 = (!on).into();
    // SAFETY: a live window handle and a BOOL the size given, read during the call.
    unsafe {
        DwmSetWindowAttribute(
            hwnd.0 as isize,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            &disabled,
            std::mem::size_of::<i32>() as u32,
        );
    }
}

#[cfg(not(windows))]
fn transitions(_window: &tauri::WebviewWindow, _on: bool) {}

/// The main window moved or changed size: the intro goes along, so the logo
/// still lands where the window is.
pub fn follow(app: &tauri::AppHandle) {
    let (Some(main), Some(intro)) = (
        app.get_webview_window("main"),
        app.get_webview_window(LABEL),
    ) else {
        return;
    };
    if let (Ok(position), Ok(size)) = (main.inner_position(), main.inner_size()) {
        let _ = intro.set_position(position);
        let _ = intro.set_size(size);
    }
}

/// Somebody wants the main window now — the tray, a second start: the intro
/// makes way without a fade.
pub fn cut(app: &tauri::AppHandle) {
    if RUNNING.swap(false, Ordering::SeqCst) {
        close(app);
        let _ = app.emit_to("main", "intro-finished", ());
    }
}

fn close(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.destroy();
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntroStatus {
    /// The main window has left its start cover — or, trying it out with
    /// `slow`, never.
    main_ready: bool,
    glow: bool,
    /// The main window keeps its start cover up a little after it is shown.
    slow: bool,
    /// The intro still has the start to itself. False once the main window
    /// has come up without it: the page then plays nothing more and goes.
    running: bool,
}

#[tauri::command]
pub fn intro_status() -> IntroStatus {
    let slow = slow();
    IntroStatus {
        main_ready: MAIN_READY.load(Ordering::SeqCst) && !slow,
        glow: glow(),
        slow,
        running: RUNNING.load(Ordering::SeqCst),
    }
}

/// The page's video has started: from here it has [`PLAY_LONGEST`].
#[tauri::command]
pub fn intro_playing() {
    let mut at = PLAYING_AT.lock();
    if at.is_none() {
        *at = Some(Instant::now());
        log::info!("intro: playing");
    }
}

#[tauri::command]
pub fn intro_main_ready() {
    MAIN_READY.store(true, Ordering::SeqCst);
}

#[tauri::command]
pub fn intro_finish(app: tauri::AppHandle) {
    finish(&app);
}

/// The page has faded out above the main window.
#[tauri::command]
pub fn intro_close(app: tauri::AppHandle) {
    close(&app);
}
