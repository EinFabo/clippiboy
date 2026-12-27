//! The console over the game — the whole screen, opened by hotkey.
//!
//! A second overlay window beside the banner (`overlay.rs`), and the opposite of
//! it in every way that matters: it takes the focus and it catches clicks. The
//! banner reports, the console is operated.
//!
//! It covers the screen it opens on, but lays nothing over it: the game stays
//! exactly as bright as it was, and only the dock and its panels are drawn on
//! top. One window of one size, which is also why nothing flickers: the window
//! never resizes while it is open, a panel only appears inside it.
//!
//! The task bar keeps its strip: the dock is placed above it, and the page is
//! told how much room that takes.
//!
//! Two things it shares with the banner. It carries the same browser arguments,
//! or WebView2 stops drawing a window that spends its life hidden — and draws
//! without the GPU, which a game without a frame cap keeps too busy. And it starts
//! out content protected, so it does not turn up inside a clip saved while it is
//! open — the one setting that lifts that is there so Discord can see it in a
//! screen share, and it costs exactly what it says (`protect`).
//!
//! The limit is the banner's as well: over a game in **exclusive** fullscreen no
//! WebView2 window draws. Worse, asking for the focus there drops the game out
//! of fullscreen. So that case is recognised before anything is shown and only
//! says so.

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::time::Duration;

use tauri::{Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

use crate::overlay::{self, Banner, BannerEvent};
use crate::state::AppState;

pub const LABEL: &str = "console";

/// What the size setting may be turned to. Below the lower end nothing is
/// readable at arm's length; above the upper one the console is the screen.
pub const MIN_SCALE: f64 = 0.8;
pub const MAX_SCALE: f64 = 1.6;

/// The window that had the focus when the console opened — the game, normally.
/// Stored as a raw handle; zero means there is nothing to go back to.
static PREVIOUS: AtomicIsize = AtomicIsize::new(0);

/// Counts the openings. The hotkey's fallback below uses it to tell "still the
/// console I was asked to close" from "closed and opened again since".
static OPENINGS: AtomicU64 = AtomicU64::new(0);

/// Is the console on screen? The cam preview is refused while it is not: a
/// hidden console is never throttled, and a page that kept asking would keep
/// the camera's frames flowing for nobody.
pub static CONSOLE_SHOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The console stands over the game without the focus — opened with a
/// controller, which Windows does not count as input to ClippiBoy, and the
/// setting "take focus" off (or Windows refusing it). The game keeps the
/// keyboard, and nothing tells the window when the user goes elsewhere: the
/// poll thread watches the foreground instead (`watch_passive`), and closing
/// hands nothing back. A click into the console makes it an ordinary one.
static PASSIVE: AtomicBool = AtomicBool::new(false);

/// When [`watch_passive`] looks next, on the poll thread's clock.
static PASSIVE_NEXT: AtomicU64 = AtomicU64::new(0);

/// How often a console without the focus checks where the foreground went.
pub const PASSIVE_WATCH_MS: u64 = 250;

/// What opened the console — which decides whether it asks for the focus,
/// and whether Windows is likely to say yes (`focus`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opener {
    /// The press of a keyboard hotkey (`WM_HOTKEY`), the tray: Windows lets
    /// ClippiBoy take the foreground.
    Hotkey,
    /// A mouse button or a key read by the poll thread (a hold, a release):
    /// the game got that input, so Windows will mostly refuse. Asked anyway —
    /// the mouse needs the focus to reach the console.
    Polled,
    /// A controller binding: asked only with "Take focus when opened with a
    /// controller" on.
    Pad,
}

/// How long the page gets to play its way out before the hotkey closes the
/// window anyway — `CLOSE_MS` in Console.tsx plus room for a slow frame.
const CLOSE_GRACE: Duration = Duration::from_millis(600);

/// Create the console window, hidden. Called once at startup.
pub fn create(app: &tauri::AppHandle) {
    if app.get_webview_window(LABEL).is_some() {
        return;
    }
    let mut builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("console.html".into()));
    // Der Datenordner des Banners, weil dessen Argumente: ohne GPU, sonst ruckelt
    // die Konsole über einem Spiel, das die Karte auslastet (`overlay::BROWSER_ARGS`).
    if let Some(dir) = overlay::data_dir(app) {
        builder = builder.data_directory(dir);
    }
    let window = builder
        .title("ClippiBoy")
        .inner_size(1280.0, 720.0)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .additional_browser_args(overlay::BROWSER_ARGS)
        // The starting state: never inside a clip, the same reasoning as the
        // banner's. `protect` reconsiders it before every showing.
        .content_protected(true)
        .skip_taskbar(true)
        .shadow(false)
        .resizable(false)
        .focused(false)
        .visible(false)
        // A file dragged over must not become a navigation; see `lockdown.ts`.
        .disable_drag_drop_handler()
        .build();
    match window {
        Ok(window) => {
            // Alt+Tab, a click on the game, a crashing full screen: whatever
            // takes the focus away, the console has no business staying over
            // the game. It only hides — the focus already went somewhere the
            // user chose, so there is nothing to hand back.
            let handle = window.clone();
            window.on_window_event(move |event| {
                if matches!(event, tauri::WindowEvent::Destroyed) {
                    CONSOLE_SHOWN.store(false, Ordering::SeqCst);
                }
                if matches!(event, tauri::WindowEvent::Focused(true)) {
                    // Clicked into, or Windows gave it the focus after all:
                    // from here it is a console like any other.
                    PASSIVE.store(false, Ordering::SeqCst);
                }
                if matches!(event, tauri::WindowEvent::Focused(false)) {
                    dropped(&handle);
                }
            });
        }
        Err(err) => log::error!("could not create the console window: {err}"),
    }
}

/// Make the console window anew, after the graphics adapters changed under
/// it — the same reason as `overlay::recreate`. An open console is left to the
/// user: this waits until it has closed, so nothing is pulled from under the
/// hands and the focus goes back to the game the usual way. Off the event
/// loop's thread; changes coming in while one waits are one recreate.
pub fn recreate(app: &tauri::AppHandle) {
    static WAITING: AtomicBool = AtomicBool::new(false);
    if WAITING.swap(true, Ordering::SeqCst) {
        return;
    }
    if is_open(app) {
        log::info!("console: open \u{2014} made anew once it closes");
        while is_open(app) {
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    WAITING.store(false, Ordering::SeqCst);
    if let Some(window) = app.get_webview_window(LABEL) {
        if let Err(err) = window.destroy() {
            log::warn!("console: could not close the old window: {err}");
            return;
        }
    }
    if !overlay::wait_gone(app, LABEL) {
        log::warn!("console: the old window did not go away \u{2014} keeping it");
        return;
    }
    PASSIVE.store(false, Ordering::SeqCst);
    CONSOLE_SHOWN.store(false, Ordering::SeqCst);
    create(app);
    log::info!("console: window made anew");
}

pub fn is_open(app: &tauri::AppHandle) -> bool {
    app.get_webview_window(LABEL)
        .and_then(|window| window.is_visible().ok())
        .unwrap_or(false)
}

/// The console's hotkey — see [`open`] for `opener`.
pub fn toggle(app: &tauri::AppHandle, opener: Opener) {
    if is_open(app) {
        request_close(app);
    } else {
        open(app, opener);
    }
}

/// Gone because the user went elsewhere — the console lost the focus, or one
/// standing without it saw the foreground move (`watch_passive`). It only
/// hides: the focus already went somewhere the user chose, so there is
/// nothing to hand back.
fn dropped(window: &tauri::WebviewWindow) {
    CONSOLE_SHOWN.store(false, Ordering::SeqCst);
    PASSIVE.store(false, Ordering::SeqCst);
    crate::inputpoll::console_changed();
    let _ = window.hide();
    // Whoever was in front before is no longer where the user is going —
    // they just chose somewhere else themselves. Leaving the handle standing
    // let a `close_console` still on its way out hand the foreground back to
    // the game, out of the window that had just been tabbed to.
    PREVIOUS.store(0, Ordering::SeqCst);
    // The page back to its first screen: whoever comes back wants the
    // console as it opens, not the panel they left standing an hour ago.
    let _ = window.emit("console-closed", ());
}

/// A console standing without the focus has no `Focused(false)` to tell it
/// the user went elsewhere — Alt+Tab, a click on another window. Called from
/// the poll thread while the console is open (it reads the controllers
/// then): once the foreground is neither the window the console opened over
/// nor the console itself, it goes, as a focused one would.
/// Does the console stand without the focus right now?
pub fn is_passive() -> bool {
    PASSIVE.load(Ordering::SeqCst)
}

pub fn watch_passive(app: &tauri::AppHandle, now: u64) {
    if !PASSIVE.load(Ordering::SeqCst) || now < PASSIVE_NEXT.load(Ordering::Relaxed) {
        return;
    }
    PASSIVE_NEXT.store(now + PASSIVE_WATCH_MS, Ordering::Relaxed);
    let previous = PREVIOUS.load(Ordering::SeqCst);
    if previous == 0 {
        return;
    }
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    let own = own_handle(&window);
    let front = foreground();
    if front == 0 || front == previous || front == own {
        return;
    }
    log::info!("console: the foreground moved on while it stood without the focus; hiding it");
    let handle = window.clone();
    let _ = app.run_on_main_thread(move || {
        if PASSIVE.load(Ordering::SeqCst) && CONSOLE_SHOWN.load(Ordering::SeqCst) {
            dropped(&handle);
        }
    });
}

/// The hotkey's way out: through the page, like Escape and the click beside the
/// dock. Hiding straight from here skipped the page's exit — the window was
/// gone in the same frame, and Windows' own hide transition pulled the glow in
/// from the screen edges (Punkt 14). The page plays its exit and then calls
/// `close_console` itself.
///
/// Should the page not answer — still loading, or hung — the window must not
/// stay over the game, so it is closed here after a grace period. Only if it is
/// still the same opening: pressed shut and open again in between, the fallback
/// would otherwise close the fresh one.
pub fn request_close(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    if window.emit("console-close-request", ()).is_err() {
        close(app);
        return;
    }
    let opening = OPENINGS.load(Ordering::SeqCst);
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(CLOSE_GRACE);
        if OPENINGS.load(Ordering::SeqCst) != opening {
            return;
        }
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if OPENINGS.load(Ordering::SeqCst) == opening && is_open(&handle) {
                log::warn!("console did not close itself; closing it from the core");
                close(&handle);
            }
        });
    });
}

/// Bring the console up on the screen being played on.
///
/// It asks for the focus — the keyboard (Escape, a clip's name) and the
/// mouse need it, and a game that ignores its input in the background then
/// leaves the console's controller steps alone too. Asked plainly, once
/// (`focus::request`): never tao's `set_focus`, whose fallback fakes an Alt
/// press. Windows says yes to a keyboard hotkey's press ([`Opener::Hotkey`]),
/// mostly no to a mouse button or a controller the game got as well; then
/// the console stands without the focus ([`PASSIVE`]). Opened with a
/// controller it asks only with "Take focus when opened with a controller"
/// on. Never over exclusive fullscreen: that case does not open at all, see
/// below.
pub fn open(app: &tauri::AppHandle, opener: Opener) {
    let config = app.state::<AppState>().config_snapshot();
    if !config.console_enabled {
        return;
    }
    if exclusive_fullscreen() {
        log::info!("console not opened — the game is in exclusive fullscreen");
        overlay::show(
            app,
            Banner::new(BannerEvent::ConsoleBlocked, "The console cannot open here")
                .detail("The game runs in exclusive fullscreen. Borderless works."),
        );
        return;
    }
    // Missing means it was destroyed some other way; make it once more. Safe
    // here: `open` runs from the hotkey inside `run_on_main_thread`, never from
    // a sync command or a WebView2 event, where building a window can deadlock.
    if app.get_webview_window(LABEL).is_none() {
        log::warn!("console window missing; creating it again");
        create(app);
    }
    let Some(window) = app.get_webview_window(LABEL) else {
        log::warn!("console window could not be created");
        return;
    };

    OPENINGS.fetch_add(1, Ordering::SeqCst);
    remember_foreground();
    // Before it is up: the flag takes hold on the next showing, never on the
    // window standing in front of the game.
    protect(app, &window);
    let mut layout = place(&window).unwrap_or_default();
    PASSIVE.store(false, Ordering::SeqCst);
    let _ = window.show();
    CONSOLE_SHOWN.store(true, Ordering::SeqCst);
    let _ = window.set_always_on_top(true);
    let ask = opener != Opener::Pad || config.console_take_focus;
    let took = ask && crate::focus::request(&window, "console");
    // `show` may have been handed the focus anyway; `Focused(true)` may not
    // have come through yet.
    if !took && foreground() != own_handle(&window) {
        log::info!("console: standing without the focus (opened by {opener:?})");
        PASSIVE.store(true, Ordering::SeqCst);
        PASSIVE_NEXT.store(0, Ordering::Relaxed);
    }
    crate::inputpoll::console_changed();
    // Once more now that it is up: a hidden window is not always on the monitor
    // it will land on, and its size is then worked out against the wrong one's
    // scaling.
    if let Ok(second) = place(&window) {
        layout = second;
    }
    // The window keeps living between openings, so whatever it showed last time
    // is still on screen. This is where it starts over — and where the page
    // learns how much room the task bar wants.
    let _ = window.emit("console-opened", layout);
    crate::telemetry::used(crate::telemetry::Feature::Console);
    // Shown last, the console now lies over a banner or REC badge standing at
    // the same moment. Those belong on top.
    overlay::raise(app);
}

/// Hide it again and hand the focus back to whatever had it.
pub fn close(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    // The handle comes out *before* the window goes: on the hotkey path `close`
    // runs inside `run_on_main_thread`, so tao executes the hide inline, and
    // `SW_HIDE` on the focused window raises `WM_KILLFOCUS` there and then. The
    // `Focused(false)` handler above clears `PREVIOUS`, so reading it afterwards
    // could find a zero and hand the focus nowhere — the desktop would get it
    // and the game would go deaf, which is the one thing this function exists to
    // prevent. Taking it first makes the order stop mattering.
    let previous = take_foreground();
    // Without the focus the console never took it from anyone: the game still
    // has it, or whatever the user went to since. Pushing the remembered
    // window forward could only pull it from there.
    let passive = PASSIVE.swap(false, Ordering::SeqCst);
    CONSOLE_SHOWN.store(false, Ordering::SeqCst);
    crate::inputpoll::console_changed();
    let _ = window.hide();
    if !passive {
        restore_foreground(previous);
    }
}

/// Hide it without handing the focus anywhere.
///
/// For the caller that is about to put a window of its own in front — "open in
/// the app". Going through `close` there would first give the game the
/// foreground back, and Windows then refuses the next `SetForegroundWindow`:
/// only the process that already owns the foreground may hand it on. The main
/// window would blink in the task bar and stay where it was.
pub fn hide(app: &tauri::AppHandle) {
    CONSOLE_SHOWN.store(false, Ordering::SeqCst);
    PASSIVE.store(false, Ordering::SeqCst);
    crate::inputpoll::console_changed();
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.hide();
    }
    // Whoever was in front before is no longer where the user is going.
    PREVIOUS.store(0, Ordering::SeqCst);
}

/// Take on changed settings while the console is open — size, screen, and
/// whether it lets itself be recorded. Sends `console-relayout`, not
/// `console-opened`: the page re-lays out without starting over, so a clip
/// playing in it keeps playing and a console in its closing fade stays closed.
pub fn relayout(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    if !window.is_visible().unwrap_or(false) {
        return;
    }
    protect(app, &window);
    match place(&window) {
        Ok(layout) => {
            let _ = window.emit("console-relayout", layout);
        }
        Err(err) => log::warn!("could not lay the console out: {err}"),
    }
    overlay::raise(app);
}

/// Hold the console out of every screen recording, or let it be seen.
///
/// Off, Windows excludes the window from any capture — out of ClippiBoy's own
/// clip, and out of Discord's screen share with it, because the recording takes
/// the whole monitor rather than the game's window. Whoever wants to show a clip
/// to the others needs the second half of that trade, and pays for it with the
/// console standing in any clip saved while it is up. Streamer mode hides it
/// either way (`streamer::affinity`).
fn protect(app: &tauri::AppHandle, window: &tauri::WebviewWindow) {
    crate::streamer::apply(app, window);
}

/// What the page has to know about the screen it was just laid over.
#[derive(Clone, Copy, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    /// How many of the page's own pixels the task bar takes at the bottom, so
    /// the dock can sit above it rather than behind it.
    pub bottom_inset: f64,
    /// What the console is drawn at — the page zooms by it.
    pub scale: f64,
    /// Ob der violette Schein in den unteren Bildschirmecken mitkommt.
    ///
    /// Er reist mit diesem Ereignis und nicht über `get_config`, weil die Seite
    /// ihn im selben Bild braucht, in dem sie aufgeht. Ein Aufruf über die
    /// Brücke käme ein paar Bilder später zurück — und wer ihn abgeschaltet
    /// hat, während die Konsole zu war, sah ihn genau so lange noch einmal.
    pub glow: bool,
    /// Die Gestalt des Docks. Reist aus demselben Grund mit wie `glow`: das
    /// Fenster steht schon, wenn die Seite es erfährt, und ein Dock, das sich
    /// eine Zehntelsekunde nach dem Aufgehen umbaut, hätte man gesehen.
    pub style: crate::model::ConsoleStyle,
    /// How large the page will be, in its own (unzoomed) pixels. On the very
    /// first opening the window still has its size from `create` — 1280 × 720 —
    /// and WebView2 takes the new one on a few frames after the window got it.
    /// An animation started in between is laid out against the small page and
    /// clipped at its edge: the violet rim cut off, but only that once. The
    /// page waits until it is this large. 0 when unknown.
    pub width: f64,
    pub height: f64,
}

/// Lay the window over the whole screen it was sent to.
fn place(window: &tauri::WebviewWindow) -> tauri::Result<Layout> {
    let config = window.app_handle().state::<AppState>().config_snapshot();
    // The same question the banner asks, asked the same way — see
    // `overlay::choose_monitor`. Left alone it follows the focus, which is what
    // the console always did.
    let monitor = overlay::choose_monitor(
        window,
        config.console_follow_active_screen,
        config.console_monitor.as_deref(),
        config.console_monitor_stable_id.as_deref(),
    )?;
    let glow = config.console_glow;
    let style = config.console_style;
    let Some(monitor) = monitor else {
        return Ok(Layout {
            glow,
            style,
            ..Default::default()
        });
    };
    // Physical pixels throughout: with two monitors at different scaling, Tauri
    // converts logical values with the wrong factor — the same trap as in
    // `overlay::place`.
    let wish = config.console_scale.clamp(MIN_SCALE, MAX_SCALE);
    let screen = *monitor.size();
    let origin = *monitor.position();
    // One pixel of the screen stays uncovered, along the top edge.
    //
    // Windows tells an application when its window is *entirely* hidden behind
    // another one, and a good many of them then stop drawing: Chromium throttles
    // an occluded window down to nothing, which is why a video behind the
    // console froze, and a Direct3D game gets `DXGI_STATUS_OCCLUDED` out of
    // `Present` and commonly skips the frame. Both tests are all-or-nothing, so
    // a single row of pixels we do not claim is enough to fail them.
    //
    // The banner never had this problem: it is click-through, and tao gives a
    // click-through window `WS_EX_LAYERED`, which is one of the styles the same
    // tests skip. The console catches clicks, so it cannot have that style.
    //
    // The row is at the top because that is the edge everything played on
    // reaches: a game in borderless fullscreen, a maximised window. A small
    // window floating in the middle of the screen is still covered whole and
    // will still be told so — widen this to a frame on all four sides if that
    // ever turns out to matter.
    const GAP: u32 = 1;
    let spot = PhysicalPosition::new(origin.x, origin.y + GAP as i32);
    let size = PhysicalSize::new(screen.width, screen.height.saturating_sub(GAP));
    // Nur anfassen, was sich wirklich ändert. `open()` platziert zweimal — vor
    // dem Zeigen und noch einmal danach, weil ein verstecktes Fenster nicht
    // zwangsläufig auf dem Schirm sitzt, gegen dessen Skalierung gerechnet
    // wurde. Auf einem Schirm ist das zweite Mal die wortgleiche Wiederholung
    // des ersten, und jedes `set_position`/`set_size` geht auf ein sichtbares
    // Fenster als `SetWindowPos` durch: das Fenster zuckt, obwohl sich nichts
    // bewegt hat.
    if window.outer_position()? != spot {
        window.set_position(spot)?;
    }
    if window.outer_size()? != size {
        window.set_size(size)?;
    }

    // Whatever the work area leaves out at the bottom is the task bar. Turned
    // into the page's own pixels: those are physical pixels divided by the
    // monitor's scaling, and then by the zoom the page runs at.
    let area = monitor.work_area();
    let used = (area.position.y - origin.y) + area.size.height as i32;
    let inset = (screen.height as i32 - used).max(0) as f64;
    Ok(Layout {
        bottom_inset: inset / (monitor.scale_factor() * wish),
        scale: wish,
        glow,
        style,
        width: size.width as f64 / monitor.scale_factor(),
        height: size.height as f64 / monitor.scale_factor(),
    })
}

#[cfg(windows)]
fn remember_foreground() {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let hwnd = unsafe { GetForegroundWindow() };
    PREVIOUS.store(hwnd.0 as isize, Ordering::SeqCst);
}

/// The console window's own handle, raw; 0 when unknown.
#[cfg(windows)]
fn own_handle(window: &tauri::WebviewWindow) -> isize {
    window.hwnd().map(|h| h.0 as isize).unwrap_or(0)
}

#[cfg(windows)]
fn foreground() -> isize {
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    unsafe { GetForegroundWindow() }.0 as isize
}

/// Take the remembered window out, leaving nothing behind for a second caller.
fn take_foreground() -> isize {
    PREVIOUS.swap(0, Ordering::SeqCst)
}

#[cfg(windows)]
fn restore_foreground(raw: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
    if raw == 0 {
        return;
    }
    // Without this the focus lands on the desktop and the game keeps running in
    // the background, deaf to the keyboard.
    unsafe {
        let _ = SetForegroundWindow(HWND(raw as *mut std::ffi::c_void));
    }
}

/// Is a game running in exclusive fullscreen right now?
///
/// Windows answers this for anyone who asks: the notification state it reports
/// while a Direct3D application owns the screen exclusively is exactly the case
/// where no window of ours can be drawn over it.
#[cfg(windows)]
pub fn exclusive_fullscreen() -> bool {
    use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
    unsafe {
        SHQueryUserNotificationState()
            .map(|state| state == QUNS_RUNNING_D3D_FULL_SCREEN)
            .unwrap_or(false)
    }
}

#[cfg(not(windows))]
fn remember_foreground() {}

#[cfg(not(windows))]
fn own_handle(_window: &tauri::WebviewWindow) -> isize {
    0
}

#[cfg(not(windows))]
fn foreground() -> isize {
    0
}

#[cfg(not(windows))]
fn restore_foreground(raw: isize) {
    let _ = raw;
}

#[cfg(not(windows))]
pub fn exclusive_fullscreen() -> bool {
    false
}
