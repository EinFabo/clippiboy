//! Tauri commands — the UI's only interface to the core.

use std::path::{Path, PathBuf};

use tauri::{Manager, State};

use crate::audio::{self, devices};
use crate::capture;
use crate::clips::Library;
use crate::edit;
use crate::encode;
use crate::model::{
    AppConfig, AudioDevice, AudioProcess, AudioSource, CaptureTarget, Clip, ClipEdit, ClipTrack,
    EncoderInfo, EngineStatus, StorageUsage, TrackMix, TrimOriginals,
};
use crate::preview;
use crate::state::AppState;
use crate::stems;

type Result<T> = std::result::Result<T, String>;

/// Run a command's work on the blocking pool and wait for it there.
///
/// A `#[tauri::command(async)]` over a plain `fn` runs its whole body inside
/// the future, on one of the runtime's few worker threads: a PNG, a blur, a
/// rename's retry pauses or an ffmpeg run held that worker, and every other
/// async command and the friends connection queued behind it. A panic in the
/// work goes on as one, as it did in the body.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    match tauri::async_runtime::spawn_blocking(work).await {
        Ok(value) => value,
        Err(tauri::Error::JoinError(err)) if err.is_panic() => {
            std::panic::resume_unwind(err.into_panic())
        }
        Err(err) => panic!("blocking command work was lost: {err}"),
    }
}

#[tauri::command]
pub async fn list_audio_devices() -> Vec<AudioDevice> {
    blocking(move || -> Vec<AudioDevice> { devices::list_devices() }).await
}

/// The cameras for the Facecam tab. Async: listing takes a moment and runs on
/// a worker, which joins the multithreaded apartment itself.
#[tauri::command]
pub async fn list_cameras() -> Vec<crate::model::CameraDevice> {
    blocking(move || -> Vec<crate::model::CameraDevice> { crate::camera::list() }).await
}

/// The applications holding an audio session, with their program's icon —
/// added here, not in `devices::list_processes`, as for the window list.
#[tauri::command]
pub async fn list_audio_processes() -> Vec<AudioProcess> {
    blocking(move || -> Vec<AudioProcess> {
        let mut apps = devices::list_processes();
        crate::appicon::dress_apps(&mut apps);
        apps
    })
    .await
}

/// Can a single application be recorded on this Windows (build 20348+)?
#[tauri::command]
pub fn app_capture_supported() -> bool {
    audio::app_capture_ok()
}

/// Monitors with their place on the desktop and windows with their program's
/// icon — what the Video page draws. The icons are looked up here and not in
/// `capture::list_targets`, which the core calls for itself all the time.
#[tauri::command]
pub async fn list_capture_targets(app: tauri::AppHandle) -> Vec<CaptureTarget> {
    blocking(move || -> Vec<CaptureTarget> {
        crate::appicon::log_dpi_awareness();
        let mut targets = capture::list_targets();
        let game_pid = app.state::<AppState>().game_pid();
        crate::appicon::dress_windows(&mut targets, game_pid);
        targets
    })
    .await
}

/// Small still images of the screens in `ids` for the monitor map — only with
/// the main window in front, never in streamer mode or with the lock screen
/// up (see `stills.rs`).
#[tauri::command]
pub async fn capture_thumbs(app: tauri::AppHandle, ids: Vec<String>) -> Vec<crate::stills::Thumb> {
    blocking(move || -> Vec<crate::stills::Thumb> {
        // Tauri hands out its own `windows` version's HWND — only the pointer counts.
        #[cfg(windows)]
        let main = {
            app.get_webview_window("main")
                .and_then(|w| w.hwnd().ok())
                .map(|h| h.0 as isize)
        };
        #[cfg(not(windows))]
        let main = {
            let _ = app;
            None
        };
        crate::stills::capture(&ids, main)
    })
    .await
}

/// Async so the Media Foundation enumeration runs off the main thread. It
/// looks again, so a driver installed while the app runs shows up.
#[tauri::command]
pub async fn list_encoders() -> Vec<EncoderInfo> {
    blocking(move || -> Vec<EncoderInfo> {
        encode::refresh_encoders();
        encode::list_encoders()
    })
    .await
}

/// The most a window may put into the log in one report.
const UI_ERROR_MAX_CHARS: usize = 4000;

fn clip_ui_error(message: &str) -> String {
    message.chars().take(UI_ERROR_MAX_CHARS).collect()
}

/// A window's render or promise error, for `clippiboy.log`: a blank window
/// leaves no other trace. The text is cut, so a runaway string cannot flood it.
#[tauri::command]
pub fn ui_error(window: tauri::Window, message: String) {
    log::error!("ui {}: {}", window.label(), clip_ui_error(&message));
}

/// The settings' "listen" button: the sound at the level being set, whether or
/// not it is switched on.
#[tauri::command]
pub fn preview_sound(state: State<'_, AppState>, kind: crate::model::SoundKind, volume: f32) {
    // On the device the sounds are set to — listening is how to check it. Not
    // into a stream, though: in streamer mode only on a device of its own.
    let device = state.config_snapshot().sounds.device;
    if !crate::sounds::audible_now(device.as_deref()) {
        return;
    }
    crate::sounds::play_at(kind, volume, device);
}

#[tauri::command]
pub fn get_config(state: State<'_, AppState>) -> AppConfig {
    state.config_snapshot()
}

#[tauri::command]
pub fn set_config(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    config: AppConfig,
) -> AppConfig {
    let previous = state.config_snapshot();
    let mut config = config;
    // A recording is one stream from one source, so the source stays until it
    // stops — judged on the merged result under the lock
    // (`config::keep_recording_source`). Whether one runs is asked before
    // the config's lock is taken.
    let recording = state.is_recording();
    let source_kept = std::cell::Cell::new(false);
    // The clip folder and the token have their own commands: the folder is
    // granted to the player recursively and the token is what every Stream
    // Deck key holds, so a settings write (a stale page, the mock config) must
    // not carry either — an empty token would kill every key too. Against the
    // config under its lock, not `previous`: a new clip folder or a new token
    // in between would be undone.
    config.accent_color = crate::model::clean_accent(config.accent_color.as_deref());
    config.accent_color_2 = crate::model::clean_accent(config.accent_color_2.as_deref());
    let mut next = state.replace_config_with(config, |next, current| {
        crate::config::keep_core_owned(next, current);
        crate::config::keep_once_flags(next, current);
        if recording && crate::config::keep_recording_source(next, current) {
            source_kept.set(true);
        }
    });
    if source_kept.get() {
        crate::notify(
            &app,
            "error",
            "Stop the recording before changing the source.",
        );
    }
    if previous.friends != next.friends {
        crate::friends::config_changed(&app);
    }
    if previous.streamer_mode != next.streamer_mode {
        crate::streamer::nudge();
    }
    // Every window paints in the accent — the banner and the console too, which
    // never read the settings page. Told once, to all of them.
    if previous.accent() != next.accent() {
        use tauri::Emitter;
        // The icons follow once the main window has drawn the logo anew
        // (`set_logo_icon`).
        let _ = app.emit("accent-changed", next.accent());
    }
    // The corner or the screen may have changed.
    crate::overlay::reposition(&app);
    // And so may the badge. Switching it off is a switch flipped while
    // watching the corner, so it has to clear right then — not only with the
    // next recording.
    if state.is_recording() {
        crate::overlay::set_recording(&app, true);
    }
    // The registry key is read only when its switch changed.
    if previous.auto_start_with_windows != next.auto_start_with_windows {
        crate::apply_autostart(&app, next.auto_start_with_windows);
    }

    // A running capture is bound to its monitor or window, and its encoder to
    // the size, rate, quality and keyframe interval it was built with. Without
    // a restart the choice in the UI would have no effect: the buffer would
    // keep recording the old source, at the old size (CFG-7). All of these are
    // picked from lists, so a restart per change is what the user asked for.
    // Asked for even while the buffer looks off: during its start it does, and
    // the change would be lost (CFG-8). The worker decides under the lifecycle
    // lock, on what really runs, and leaves a stopped buffer stopped.
    if crate::state::capture_changed(&previous.recording, &next.recording) {
        // Against what runs: the Video page writes the fitted size on opening,
        // and that is no change worth a word.
        let running = state.active_recording.lock().clone();
        if state.is_recording() && crate::state::restart_needed(running.as_ref(), &next.recording) {
            crate::notify(
                &app,
                "ok",
                "The new video settings apply once the recording stops.",
            );
        }
        // Not here: this runs on the main thread, and stopping waits for a
        // save while starting brings up the whole capture — every window
        // stood still meanwhile.
        crate::restart_buffer_for_settings(&app);
    }

    // Hotkeys normally go through `set_hotkeys`; if they do come through here
    // once, they must not just sit in the JSON and apply nowhere.
    if previous.save_clip_hotkey != next.save_clip_hotkey
        || previous.toggle_buffer_hotkey != next.toggle_buffer_hotkey
        || previous.screenshot_hotkey != next.screenshot_hotkey
        || previous.record_hotkey != next.record_hotkey
        || previous.console_hotkey != next.console_hotkey
        || previous.save_clip_hotkey_alt != next.save_clip_hotkey_alt
        || previous.toggle_buffer_hotkey_alt != next.toggle_buffer_hotkey_alt
        || previous.screenshot_hotkey_alt != next.screenshot_hotkey_alt
        || previous.record_hotkey_alt != next.record_hotkey_alt
        || previous.console_hotkey_alt != next.console_hotkey_alt
        || previous.mark_hotkey != next.mark_hotkey
        || previous.mark_hotkey_alt != next.mark_hotkey_alt
        || previous.pad_profiles != next.pad_profiles
        || previous.console_enabled != next.console_enabled
    {
        if let Err(err) = crate::register_hotkeys(&app) {
            crate::notify(&app, "error", err);
        }
    }

    // Size, screen, visibility or the glow of the console changed in the settings
    // while it happens to be open: it should not wait for the next opening.
    // `relayout` emits `console-relayout`, and the console re-reads the config
    // on that — which is how the glow gets switched without a restart.
    if previous.console_scale != next.console_scale
        || previous.console_monitor != next.console_monitor
        || previous.console_monitor_stable_id != next.console_monitor_stable_id
        || previous.console_follow_active_screen != next.console_follow_active_screen
        || previous.console_in_capture != next.console_in_capture
        || previous.console_glow != next.console_glow
        || previous.console_style != next.console_style
    {
        crate::console::relayout(&app);
    }

    // Switched off, or moved to another port: the listener has to follow, and
    // right away — otherwise the old port keeps answering until the next start.
    if previous.control.enabled != next.control.enabled
        || previous.control.port != next.control.port
    {
        crate::control::restart(&app);
        // The restart made a new token: hand that one back, not the dead one —
        // and the revision it was written under, or the window's next write
        // would be merged against a copy the core never held.
        next = state.config_snapshot();
    }
    next
}

/// Every hotkey at once: the first binding of each action and the second
/// beside it — keys and mouse buttons — and the controller profiles. A second
/// one left out is none; profiles left out stay as they are.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeySet {
    pub save_clip: String,
    pub toggle_buffer: String,
    pub screenshot: String,
    pub record: String,
    pub console: String,
    /// Came in 1.1. A caller that leaves it out keeps the binding as it is
    /// rather than losing it.
    #[serde(default)]
    pub mark: Option<String>,
    #[serde(default)]
    pub save_clip_alt: String,
    #[serde(default)]
    pub toggle_buffer_alt: String,
    #[serde(default)]
    pub screenshot_alt: String,
    #[serde(default)]
    pub record_alt: String,
    #[serde(default)]
    pub console_alt: String,
    #[serde(default)]
    pub mark_alt: Option<String>,
    #[serde(default)]
    pub pads: Option<crate::model::PadProfiles>,
}

/// Reassign the global hotkeys.
///
/// Kept apart from `set_config` because something can go wrong here: an
/// unusable combination, or one another program already holds. If registering
/// fails, the previous assignment applies again — otherwise the settings would
/// show a hotkey that triggers nothing.
#[tauri::command]
pub fn set_hotkeys(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    hotkeys: HotkeySet,
) -> Result<AppConfig> {
    let result = apply_hotkeys(&state, &app, hotkeys);
    if result.is_err() {
        // Even after rejected input the previous hotkeys have to take hold
        // again — the settings suspend them while recording a new one.
        let _ = crate::register_hotkeys(&app);
    }
    result
}

fn apply_hotkeys(
    state: &State<'_, AppState>,
    app: &tauri::AppHandle,
    hotkeys: HotkeySet,
) -> Result<AppConfig> {
    // Empty means unbound: that action then has no hotkey, only its buttons.
    // The rest goes in as the core writes it ("hold:mouse5" → "Hold:Mouse5").
    let HotkeySet {
        save_clip,
        toggle_buffer,
        screenshot,
        record,
        console,
        mark,
        save_clip_alt,
        toggle_buffer_alt,
        screenshot_alt,
        record_alt,
        console_alt,
        mark_alt,
        pads,
    } = hotkeys;
    let previous = state.config_snapshot();
    let mut written = [
        save_clip,
        toggle_buffer,
        screenshot,
        record,
        console,
        mark.unwrap_or_else(|| previous.mark_hotkey.clone()),
        save_clip_alt,
        toggle_buffer_alt,
        screenshot_alt,
        record_alt,
        console_alt,
        mark_alt.unwrap_or_else(|| previous.mark_hotkey_alt.clone()),
    ];
    let mut parsed: Vec<crate::bindings::Binding> = Vec::new();
    for one in written.iter_mut() {
        let text = one.trim();
        if text.is_empty() {
            one.clear();
            continue;
        }
        let binding = crate::bindings::parse(text)?;
        if matches!(binding.trigger, crate::bindings::Trigger::Pad(_)) {
            return Err("Controller buttons go in the Controller section.".into());
        }
        *one = binding.to_string();
        parsed.push(binding);
    }
    // Every pair, first and second bindings alike — with twelve the clash can
    // sit anywhere among them. Two unbound ones do not clash, and neither do
    // the same key tapped and held: that is what holding is for. The same
    // binding twice on one action is a clash too: it would fire twice.
    let mut keyed = Vec::new();
    for binding in parsed {
        let id = match &binding.trigger {
            crate::bindings::Trigger::Key(combo) => Some(crate::parse_hotkey(combo)?.id()),
            _ => None,
        };
        keyed.push((binding, id));
    }
    if crate::bindings::clashes(&keyed) {
        return Err("Two hotkeys are on the same key combination.".into());
    }
    let pads = match pads {
        Some(pads) => clean_pad_profiles(pads)?,
        None => previous.pad_profiles.clone(),
    };
    let pad_bindings: Vec<crate::bindings::Binding> = pads
        .present()
        .iter()
        .flat_map(|(_, set)| {
            crate::inputpoll::Action::ALL.map(|action| set.get(action).to_string())
        })
        .filter_map(|text| crate::bindings::parse(&text).ok())
        .collect();
    let [save_clip, toggle_buffer, screenshot, record, console, mark, save_clip_alt, toggle_buffer_alt, screenshot_alt, record_alt, console_alt, mark_alt] =
        written;

    let mut config = previous.clone();
    // The first lone game button and the first Guide binding come with a
    // line in the settings, once: the page sees these go from false to true.
    if pad_bindings
        .iter()
        .any(|binding| binding.is_lone_game_button())
    {
        config.pad_button_hint_shown = true;
    }
    if pad_bindings.iter().any(|binding| binding.has_guide()) {
        config.guide_hint_shown = true;
    }
    config.pad_profiles = pads;
    config.save_clip_hotkey = save_clip;
    config.toggle_buffer_hotkey = toggle_buffer;
    config.screenshot_hotkey = screenshot;
    config.record_hotkey = record;
    config.console_hotkey = console;
    config.save_clip_hotkey_alt = save_clip_alt;
    config.toggle_buffer_hotkey_alt = toggle_buffer_alt;
    config.screenshot_hotkey_alt = screenshot_alt;
    config.record_hotkey_alt = record_alt;
    config.console_hotkey_alt = console_alt;
    config.mark_hotkey = mark;
    config.mark_hotkey_alt = mark_alt;
    let next = state.replace_config(config);

    match crate::register_hotkeys(app) {
        Ok(()) => Ok(next),
        Err(err) => {
            let mut rollback = state.config_snapshot();
            rollback.save_clip_hotkey = previous.save_clip_hotkey;
            rollback.toggle_buffer_hotkey = previous.toggle_buffer_hotkey;
            rollback.screenshot_hotkey = previous.screenshot_hotkey;
            rollback.record_hotkey = previous.record_hotkey;
            rollback.console_hotkey = previous.console_hotkey;
            rollback.save_clip_hotkey_alt = previous.save_clip_hotkey_alt;
            rollback.toggle_buffer_hotkey_alt = previous.toggle_buffer_hotkey_alt;
            rollback.screenshot_hotkey_alt = previous.screenshot_hotkey_alt;
            rollback.record_hotkey_alt = previous.record_hotkey_alt;
            rollback.console_hotkey_alt = previous.console_hotkey_alt;
            rollback.mark_hotkey = previous.mark_hotkey;
            rollback.mark_hotkey_alt = previous.mark_hotkey_alt;
            rollback.pad_profiles = previous.pad_profiles;
            state.replace_config(rollback);
            let _ = crate::register_hotkeys(app);
            Err(err)
        }
    }
}

/// The controller profiles as the core writes them: every binding a
/// controller one in the core's spelling (`hold:pad:view+a` →
/// `Hold:Pad:Back+South`), empty for none — and no two in one profile on the
/// same buttons the same way. Profiles do not clash with each other or with
/// the keyboard: a pad goes by one profile only.
pub fn clean_pad_profiles(
    mut pads: crate::model::PadProfiles,
) -> std::result::Result<crate::model::PadProfiles, String> {
    use crate::inputpoll::Action;
    let crate::model::PadProfiles {
        all,
        xbox,
        playstation,
        nintendo,
    } = &mut pads;
    for set in [
        Some(all),
        xbox.as_mut(),
        playstation.as_mut(),
        nintendo.as_mut(),
    ]
    .into_iter()
    .flatten()
    {
        let mut keyed = Vec::new();
        for action in Action::ALL {
            let one = set.get_mut(action);
            let text = one.trim();
            if text.is_empty() {
                one.clear();
                continue;
            }
            let binding = crate::bindings::parse(text)?;
            if !matches!(binding.trigger, crate::bindings::Trigger::Pad(_)) {
                return Err("Only controller buttons go in the Controller section.".into());
            }
            *one = binding.to_string();
            keyed.push((binding, None));
        }
        if crate::bindings::clashes(&keyed) {
            return Err("Two hotkeys are on the same controller buttons.".into());
        }
    }
    Ok(pads)
}

/// Suspend the global hotkeys while a new combination is being recorded in the
/// settings — otherwise pressing the old assignment would save a clip or stop
/// the buffer along the way. Mouse buttons and controller combos as well.
#[tauri::command]
pub fn suspend_hotkeys(app: tauri::AppHandle) {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;

    crate::inputpoll::suspend();
    if let Err(err) = app.global_shortcut().unregister_all() {
        log::warn!("could not suspend hotkeys: {err}");
    }
}

/// Counterpart to `suspend_hotkeys` — after recording was cancelled.
#[tauri::command]
pub fn resume_hotkeys(app: tauri::AppHandle) {
    if let Err(err) = crate::register_hotkeys(&app) {
        log::warn!("{err}");
    }
}

/// While the settings record a binding: the next mouse button (middle or
/// side) or controller combo comes back as `input-captured` — the page sees
/// neither itself, a controller not at all and a mouse button only over the
/// window. `filter` says what to listen to: `keys` (mouse buttons beside the
/// keyboard), `all` (any pad), or a pad type (`xbox`, `playstation`,
/// `nintendo`) for that type's profile; none, everything.
#[tauri::command]
pub fn capture_input(on: bool, filter: Option<String>) {
    crate::inputpoll::capture(
        on,
        crate::bindings::CaptureFilter::from_key(filter.as_deref()),
    );
}

/// The controllers ClippiBoy sees, for the settings — asked again every few
/// seconds while the page shows them; changes in between come as
/// `controllers-changed`.
#[tauri::command]
pub fn watch_controllers() -> crate::inputpoll::Controllers {
    crate::inputpoll::watch_controllers()
}

/// Let the user pick the folder new clips land in, in the core's own folder
/// dialog. No window hands in a path: the folder is granted to the player in
/// full, so a script in the page must not be able to name the profile, the
/// Windows folder or a share (whose mere touch sends the user's NTLM hash out).
/// `None` when the dialog was cancelled.
#[tauri::command]
pub async fn pick_clip_dir(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
) -> Result<Option<AppConfig>> {
    blocking(move || {
        use tauri_plugin_dialog::DialogExt;
        let state = app.state::<AppState>();
        refuse_while_recording(&state)?;
        // Off the main thread, which the dialog needs: it is shown there, and
        // this waits for the answer.
        let Some(picked) = app
            .dialog()
            .file()
            .set_parent(&window)
            .set_title("Folder for new clips")
            .set_directory(state.config_snapshot().clip_dir)
            .blocking_pick_folder()
        else {
            return Ok(None);
        };
        let picked = picked.into_path().map_err(|err| err.to_string())?;
        let guard = ClipDirGuard::of_this_machine();
        if !form_allowed(&picked) || !clear_of(&picked, &guard) {
            return Err(CLIP_DIR_REFUSED.into());
        }
        // Checked as it really is, too: a junction onto the profile is the
        // profile. Only for what it lies in — a mapped network drive resolves
        // to its share, and that drive is the user's to pick, as before.
        if dunce::canonicalize(&picked)
            .is_ok_and(|real| !crate::grantable_dir(&real) || !clear_of(&real, &guard))
        {
            return Err(CLIP_DIR_REFUSED.into());
        }
        adopt_clip_dir(&state, &app, &picked).map(Some)
    })
    .await
}

/// Put the clip folder back to the suggested one ("Reset"). The core knows
/// that folder itself; the window names none.
#[tauri::command]
pub async fn reset_clip_dir(app: tauri::AppHandle) -> Result<AppConfig> {
    blocking(move || {
        let state = app.state::<AppState>();
        adopt_clip_dir(&state, &app, &crate::config::default_clip_dir())
    })
    .await
}

const CLIP_DIR_REFUSED: &str =
    "Pick a folder of its own on a local drive — not a whole drive, your user folder, the Windows folder or a network share.";

/// The disk guard measures the drive the recording is on and recovery looks
/// where its files lie; both would point at the wrong place after a move.
fn refuse_while_recording(state: &AppState) -> Result<()> {
    if state.is_recording() {
        return Err("Stop the recording before moving the clip folder.".into());
    }
    Ok(())
}

/// Make `dir` the clip folder. It is created right away, and written to once
/// as well — a path that only blows up when the first clip is saved helps
/// nobody.
fn adopt_clip_dir(state: &AppState, app: &tauri::AppHandle, dir: &Path) -> Result<AppConfig> {
    // Again: one may have started while the dialog was open.
    refuse_while_recording(state)?;
    let shown = dir.display();
    if !crate::grantable_dir(dir) {
        return Err(CLIP_DIR_REFUSED.into());
    }
    std::fs::create_dir_all(dir)
        .map_err(|err| format!("Folder \"{shown}\" cannot be created: {err}"))?;
    // Checked as it really is: a junction onto a drive is a whole drive as
    // well. Kept as picked, though — the clips already filed carry that
    // spelling, and `filing` compares paths as text.
    if dunce::canonicalize(dir).is_ok_and(|real| !crate::grantable_dir(&real)) {
        return Err(CLIP_DIR_REFUSED.into());
    }
    let probe = dir.join(".clippiboy-schreibtest");
    std::fs::write(&probe, b"")
        .map_err(|err| format!("ClippiBoy is not allowed to write in \"{shown}\": {err}"))?;
    let _ = std::fs::remove_file(&probe);

    let mut config = state.config_snapshot();
    config.clip_dir = dir.to_string_lossy().to_string();
    let next = state.replace_config(config);
    // Without the grant the player will not play anything that lands here.
    crate::allow_clip_dir(app, &next.clip_dir);
    Ok(next)
}

/// The folders a clip folder must keep clear of: it is granted to the player
/// with everything below it.
struct ClipDirGuard {
    /// Neither these nor a folder above them: the profile, ClippiBoy's data
    /// folder (the session tokens lie there).
    kept_out: Vec<PathBuf>,
    /// Nothing at or below these: the Windows folder, and ClippiBoy's data
    /// folder, whose subfolders the core fills and sweeps itself.
    fenced: Vec<PathBuf>,
}

impl ClipDirGuard {
    fn of_this_machine() -> Self {
        let data = crate::config::data_dir();
        let mut kept_out = vec![data.clone()];
        kept_out.extend(dirs::home_dir());
        let mut fenced = vec![data];
        fenced.extend(
            ["SystemRoot", "windir"]
                .iter()
                .filter_map(std::env::var_os)
                .map(PathBuf::from),
        );
        Self { kept_out, fenced }
    }
}

/// Whether a folder as picked has a form the clip folder may take: a folder
/// (not a drive) on a drive given by letter, a mapped network drive too — no
/// share named directly (`\\host\share`, whose mere touch sends the NTLM
/// hash), no `\\?\`, `\\.\` or `\??\` form that skips Windows' own checks.
fn form_allowed(dir: &Path) -> bool {
    let text = dir.to_string_lossy();
    let two_slashes = text
        .chars()
        .take(2)
        .filter(|c| matches!(c, '\\' | '/'))
        .count()
        == 2;
    !two_slashes && crate::grantable_dir(dir)
}

/// Whether `dir` keeps clear of `guard`'s folders. Compared without case, as
/// Windows treats paths.
fn clear_of(dir: &Path, guard: &ClipDirGuard) -> bool {
    let dir = folded(dir);
    let above = |kept: &PathBuf| folded(kept).starts_with(&dir);
    let inside = |fence: &PathBuf| dir.starts_with(&folded(fence));
    !guard.kept_out.iter().any(above) && !guard.fenced.iter().any(inside)
}

/// A path's parts in lower case, for comparing as Windows does.
fn folded(path: &Path) -> Vec<String> {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy().to_lowercase())
        .collect()
}

/// Where an export goes: the `.mp4` the user picked in the core's save dialog.
///
/// No window hands in a path any more, so a share is as good as a drive — the
/// user chose it. What stays refused is what the dialog lets through but
/// nobody means: another extension (ffmpeg would write an `.mp4` under it, and
/// a typed name without one gets `.mp4`), and ClippiBoy's own data folder, where
/// an export could land on a clip's original or a track. The clip itself is
/// refused in [`shrink`], by the file's identity rather than its spelling.
fn export_target(chosen: &Path) -> Result<std::path::PathBuf> {
    let mut path = chosen.to_path_buf();
    if path.extension().is_none() {
        path.set_extension("mp4");
    }
    let mp4 = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"));
    let up = path
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir));
    if !path.is_absolute() || !mp4 || up {
        return Err("Export to a .mp4 file.".into());
    }
    // Case-insensitive, as Windows treats the folder.
    if folded(&path).starts_with(&folded(&crate::config::data_dir())) {
        return Err("Export somewhere outside ClippiBoy's own data folder.".into());
    }
    Ok(path)
}

/// What a manual export is named after: the clip's title as written — a "."
/// in it is no extension, a "/" becomes "-" rather than a folder — without
/// characters Windows refuses in a file name, at most 100 characters; the
/// clip file's own name when the title leaves nothing.
fn export_base(title: Option<&str>, clip_path: &str) -> String {
    let titled: String = title
        .unwrap_or_default()
        .chars()
        .map(|c| if matches!(c, '/' | '\\') { '-' } else { c })
        .filter(|c| !c.is_control() && !matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    let titled: String = titled.trim().chars().take(100).collect();
    let titled = titled.trim();
    if !titled.trim_matches('.').is_empty() {
        return titled.to_string();
    }
    Path::new(clip_path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_else(|| "clip".into())
}

/// Where ffmpeg writes an export before it is renamed into `target`: beside it,
/// so the rename stays on one volume, and under a name of its own, so a cut-short
/// run never carries the final name. The process id lets a later start tell
/// its own leftovers (`*.<digits>.clippiboy-export.mp4`, see `sweep`) from a
/// run still going; the "clippiboy" keeps them apart from the user's files.
fn export_part(target: &Path) -> std::path::PathBuf {
    let stem = target
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .unwrap_or_else(|| "export".into());
    target.with_file_name(format!(
        "{stem}.{}.clippiboy-export.mp4",
        std::process::id()
    ))
}

/// The name a manual export is offered under: `"<name> - <n> MB.mp4"`, with
/// ", 9x16" for a portrait one; the name from [`export_base`]. Not the
/// console's `"<stem> (<n> MB).mp4"`, so the two never stand for each other —
/// the console's copies live in ClippiBoy's own data folder ([`discord_dir`])
/// and go when the clip is edited or deleted.
fn manual_export_name(base: &str, target_bytes: u64, portrait: bool) -> String {
    let size = crate::export::megabytes(target_bytes);
    let shape = if portrait { ", 9x16" } else { "" };
    format!("{base} - {size} MB{shape}.mp4")
}

/// Where the console's Discord copies are kept: ClippiBoy's data folder, where
/// nobody but the core writes. Beside the clip they could not be told from a
/// file of the user's under the same name.
pub(crate) fn discord_root() -> std::path::PathBuf {
    crate::config::data_dir().join("discord")
}

/// The folder of one clip's Discord copies.
fn discord_dir(root: &Path, clip_id: &str) -> std::path::PathBuf {
    root.join(crate::muxer::sanitize(clip_id))
}

/// A Discord copy of the clip: `"<stem> (<n> MB).mp4"` — the name the friend
/// sees in Discord — in the clip's own folder of copies. Copies that leave
/// tracks out ("Leave out voice chat", "Leave out music") lie in a folder of
/// their own inside it, named by the tracks left out (`dropped`,
/// `stems::copies_folder`), under the same name: one made before a source
/// was marked, or the settings changed, is never handed out for another.
fn discord_copy(
    root: &Path,
    clip_id: &str,
    clip_stem: &str,
    megabytes: u64,
    dropped: &[String],
) -> std::path::PathBuf {
    let dir = discord_dir(root, clip_id);
    let dir = match stems::copies_folder(dropped) {
        Some(folder) => dir.join(folder),
        None => dir,
    };
    dir.join(format!("{clip_stem} ({megabytes} MB).mp4"))
}

/// Delete a clip's Discord copies. They are copies of what the clip was: once
/// it is edited or gone they would hand out the old picture. Only the clip's
/// folder under `root` — nothing beside the clip is ever touched.
fn remove_discord_copies(root: &Path, clip_id: &str) {
    // An empty id names the root itself, with every clip's copies in it.
    if crate::muxer::sanitize(clip_id).is_empty() {
        return;
    }
    let dir = discord_dir(root, clip_id);
    match std::fs::remove_dir_all(&dir) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => log::warn!(
            "could not remove the Discord copies in {}: {err}",
            dir.display()
        ),
    }
}

/// The suggested clip folder — the starting point of the folder dialog and the
/// target of the "Reset" button.
#[tauri::command]
pub fn default_clip_dir() -> String {
    crate::config::default_clip_dir()
        .to_string_lossy()
        .to_string()
}

/// Hand the main window a config it did not write itself. It keeps its copy
/// for the next write; without this a source muted in the console stayed
/// unmuted there, and that copy is what the mixer's own rows are built from.
/// Only to `main`, and only for changes it did not start: an echo of its own
/// write would land on its newer, not yet answered edits.
/// Who may pull the cam preview: the main window while the facecam is on, the
/// console only while it is on screen, its preview is on and it is kept out of
/// recordings.
pub fn preview_allowed(
    label: &str,
    console_shown: bool,
    cam_enabled: bool,
    console_preview: bool,
    in_capture: bool,
) -> std::result::Result<(), &'static str> {
    match label {
        "main" if cam_enabled => Ok(()),
        "main" => Err("The facecam is off."),
        "console" if console_shown && cam_enabled && console_preview && !in_capture => Ok(()),
        "console" => Err("No cam preview in the console right now."),
        _ => Err("Not for this window."),
    }
}

/// The newest small cam frame as raw bytes (`camtrack::encode_preview`), newer
/// than `after`; empty when none came within half a second. From the main
/// window it renews the preview's lease, which keeps the camera open.
#[tauri::command]
pub async fn cam_preview_frame(
    app: tauri::AppHandle,
    webview: tauri::WebviewWindow,
    after: u64,
) -> Result<tauri::ipc::Response> {
    use std::sync::atomic::Ordering;
    let state = app.state::<AppState>();
    let config = state.config_snapshot();
    preview_allowed(
        webview.label(),
        crate::console::CONSOLE_SHOWN.load(Ordering::SeqCst),
        config.facecam.enabled,
        config.facecam.console_preview,
        config.console_in_capture,
    )
    .map_err(String::from)?;
    if webview.label() == "main" {
        let now = crate::audio::capture::now_100ns();
        let before = state
            .cam_preview_until
            .swap(now + 30_000_000, Ordering::SeqCst);
        if before <= now {
            // The lease starts: the camera opens without waiting for the tick.
            state.reconcile_cam();
        }
    }
    let handle = app.clone();
    let frame = tauri::async_runtime::spawn_blocking(move || {
        handle
            .state::<AppState>()
            .camera
            .preview()
            .wait_after(after, std::time::Duration::from_millis(500))
    })
    .await
    .map_err(|err| err.to_string())?;
    Ok(tauri::ipc::Response::new(
        frame
            .map(|f| crate::camtrack::encode_preview(&f))
            .unwrap_or_default(),
    ))
}

/// The facecam's master switch on its own — the console has no `set_config`.
/// `async`: it writes the config, and a plain command runs on the main thread.
#[tauri::command]
pub async fn set_facecam_enabled(
    app: tauri::AppHandle,
    webview: tauri::WebviewWindow,
    enabled: bool,
) -> AppConfig {
    blocking(move || -> AppConfig {
        let state = app.state::<AppState>();
        let mut next = state.config_snapshot();
        next.facecam.enabled = enabled;
        let saved = state.replace_config(next);
        if webview.label() != "main" {
            tell_main(&app, &saved);
        }
        saved
    })
    .await
}

/// Mutes a friend's coming online and starting a game, or unmutes them —
/// from the Friends page and from the console, which has no `set_config`.
#[tauri::command]
pub async fn friends_mute(
    app: tauri::AppHandle,
    webview: tauri::WebviewWindow,
    id: String,
    muted: bool,
) -> AppConfig {
    blocking(move || -> AppConfig {
        let state = app.state::<AppState>();
        let mut next = state.config_snapshot();
        next.friends.muted.retain(|other| *other != id);
        if muted {
            next.friends.muted.push(id);
        }
        let saved = state.replace_config(next);
        if webview.label() != "main" {
            tell_main(&app, &saved);
        }
        saved
    })
    .await
}

/// Windows' camera privacy page, for "Blocked by Windows privacy".
#[tauri::command]
pub fn open_camera_privacy(app: tauri::AppHandle) -> Result<()> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_url("ms-settings:privacy-webcam", None::<&str>)
        .map_err(|err| err.to_string())
}

/// Windows' microphone privacy page, for a microphone it blocks.
#[tauri::command]
pub fn open_microphone_privacy(app: tauri::AppHandle) -> Result<()> {
    use tauri_plugin_opener::OpenerExt;
    app.opener()
        .open_url("ms-settings:privacy-microphone", None::<&str>)
        .map_err(|err| err.to_string())
}

/// "Retry" while another app holds the camera.
#[tauri::command]
pub fn retry_camera(state: State<'_, AppState>) {
    state.camera.retry();
}

/// ClippiBoy Camera's switch. On runs the elevated setup first when the DLL is
/// missing or older (one UAC prompt), then lists the camera; off takes it off
/// the list and leaves the DLL. `async`: the setup waits for the prompt.
#[tauri::command]
pub async fn set_virtual_camera(app: tauri::AppHandle, on: bool) -> Result<AppConfig> {
    blocking(move || -> Result<AppConfig> {
        let state = app.state::<AppState>();
        if on
            && crate::vcam::needs_setup(
                state.vcam.installed().as_deref(),
                vcam_protocol::DLL_VERSION,
            )
        {
            run_vcam_setup(&state, &app, "install")?;
        }
        let mut next = state.config_snapshot();
        next.facecam.virtual_camera = on;
        let saved = state.replace_config(next);
        // An update leaves the switch as it was, so the config change alone would
        // not list the camera again.
        state.reconcile_vcam();
        Ok(saved)
    })
    .await
}

/// Takes ClippiBoy Camera off the machine: switch off, then the elevated
/// uninstall.
#[tauri::command]
pub async fn remove_virtual_camera(app: tauri::AppHandle) -> Result<AppConfig> {
    blocking(move || -> Result<AppConfig> {
        let state = app.state::<AppState>();
        let mut next = state.config_snapshot();
        next.facecam.virtual_camera = false;
        let saved = state.replace_config(next);
        // Off Windows' camera list before its DLL goes: the listing outlives the
        // app, and one left behind would be a camera that never opens.
        state.reconcile_vcam();
        state.vcam.remove(state.camera.shared());
        run_vcam_setup(&state, &app, "uninstall")?;
        Ok(saved)
    })
    .await
}

fn run_vcam_setup(state: &AppState, app: &tauri::AppHandle, verb: &str) -> Result<()> {
    let exe = crate::vcam::setup_exe(app.path().resource_dir().ok())
        .ok_or_else(|| "The virtual camera's setup is missing".to_string())?;
    #[cfg(windows)]
    let owner = app
        .get_webview_window("main")
        .and_then(|w| w.hwnd().ok())
        .map(|h| h.0 as isize);
    #[cfg(not(windows))]
    let owner = None;
    let outcome = crate::vcam::run_setup(&exe, verb, owner);
    state.vcam.refresh_installed();
    match outcome? {
        crate::vcam::SetupDone::Done => Ok(()),
        crate::vcam::SetupDone::AfterRestart => {
            log::info!("virtual camera {verb}: finishes after a restart");
            Ok(())
        }
    }
}

pub(crate) fn tell_main(app: &tauri::AppHandle, config: &AppConfig) {
    use tauri::Emitter;
    let _ = app.emit_to("main", "config-changed", config);
}

/// The answer of a source command, and the main window told when another
/// window (the console) sent it.
fn source_written(webview: &tauri::WebviewWindow, config: AppConfig) -> AppConfig {
    if webview.label() != "main" {
        tell_main(webview.app_handle(), &config);
    }
    config
}

/// The source commands take the revision of the copy the window built its
/// row on (`AppState::upsert_source`); without one the row goes onto the
/// config as it stands.
#[tauri::command]
pub fn add_audio_source(
    state: State<'_, AppState>,
    webview: tauri::WebviewWindow,
    source: AudioSource,
    revision: Option<u64>,
) -> AppConfig {
    source_written(&webview, state.upsert_source(source, revision))
}

/// Refused for a source the config does not hold: an update never adds one
/// (`AppState::update_source`), that is `add_audio_source`'s, which the
/// console is not granted.
#[tauri::command]
pub fn update_audio_source(
    state: State<'_, AppState>,
    webview: tauri::WebviewWindow,
    source: AudioSource,
    revision: Option<u64>,
) -> Result<AppConfig> {
    Ok(source_written(
        &webview,
        state.update_source(source, revision)?,
    ))
}

#[tauri::command]
pub fn remove_audio_source(
    state: State<'_, AppState>,
    webview: tauri::WebviewWindow,
    id: String,
    revision: Option<u64>,
) -> AppConfig {
    source_written(&webview, state.remove_source(&id, revision))
}

#[tauri::command]
pub async fn engine_status(app: tauri::AppHandle) -> EngineStatus {
    blocking(move || -> EngineStatus {
        let state = app.state::<AppState>();
        state.status_snapshot()
    })
    .await
}

/// Start the buffer. Runs through the same path as hotkey and tray, so the
/// button in the app raises a toast and a banner too.
///
/// `async` for the same reason as `save_clip`: bringing up the capture stack
/// takes a few hundred milliseconds.
#[tauri::command]
pub async fn start_buffer(app: tauri::AppHandle) -> Result<()> {
    blocking(move || -> Result<()> {
        // On, not a toggle: decided under `lifecycle`, so a start that
        // finishes meanwhile cannot turn this into a stop.
        let _ = crate::set_buffer_and_notify(&app, crate::state::BufferWant::On);
        let started = app.state::<AppState>().status.lock().buffer_active;
        match started {
            true => Ok(()),
            // The message is already out; the error only brings the store back to
            // the real state.
            false => Err("The replay buffer could not be started.".into()),
        }
    })
    .await
}

/// Counterpart to `start_buffer`. `async` because stopping waits, if need be,
/// for a save in progress.
#[tauri::command]
pub async fn stop_buffer(app: tauri::AppHandle) -> Result<()> {
    blocking(move || -> Result<()> {
        let _ = crate::set_buffer_and_notify(&app, crate::state::BufferWant::Off);
        Ok(())
    })
    .await
}

/// Start or stop a recording, the same way the hotkey does. `async`: stopping
/// writes the whole recording out.
#[tauri::command]
pub async fn toggle_recording(app: tauri::AppHandle) -> Result<bool> {
    blocking(move || -> Result<bool> {
        let state = app.state::<AppState>();
        if state.recording_or_closing() {
            match crate::stop_recording_and_notify(&app) {
                // A second click while the first stop closed: it has stopped.
                Err(err) if err != crate::state::NOT_RECORDING => return Err(err),
                _ => {}
            }
        } else {
            crate::start_recording_and_notify(&app);
        }
        Ok(state.is_recording())
    })
    .await
}

/// Saves the buffer. `seconds` is currently only needed by the trim idea; the
/// usual route is the shared path with hotkey and tray, which additionally
/// raises `clip-saved` and the overlay banner.
///
/// `async` because sealing and muxing take several seconds: as a synchronous
/// command that would run on the main thread and the UI would stand still all
/// the while — including the window calls the overlay banner sends there.
#[tauri::command]
pub async fn save_clip(app: tauri::AppHandle, seconds: Option<u32>) -> Result<Clip> {
    blocking(move || -> Result<Clip> { crate::save_clip_and_notify(&app, seconds) }).await
}

/// The buffer's span and the markers in it, for the console's Markers
/// section. `None` while no buffer runs.
#[tauri::command]
pub fn marker_timeline(state: State<'_, AppState>) -> Option<crate::markers::Timeline> {
    state.marker_timeline()
}

/// Save exactly the range picked around a marker (QPC, 100 ns) — the same
/// path, banner and sound as any other clip.
#[tauri::command]
pub async fn save_marked_range(app: tauri::AppHandle, from: i64, to: i64) -> Result<Clip> {
    blocking(move || -> Result<Clip> {
        crate::save_cut_and_notify(
            &app,
            crate::state::Cut::Range {
                from_100ns: from,
                to_100ns: to,
            },
        )
    })
    .await
}

/// One picture from the recording source, like the hotkey and the tray entry.
///
/// `async` because reading the picture back off the GPU and deflating the PNG
/// take a few hundred milliseconds, and the window should keep painting.
#[tauri::command]
pub async fn take_screenshot(app: tauri::AppHandle) -> Result<Clip> {
    blocking(move || -> Result<Clip> { crate::take_screenshot_and_notify(&app) }).await
}

/// One step of the annotation, in the order it was drawn.
///
/// Two kinds, because they work in opposite directions: a layer covers what is
/// underneath, while a blur reads it. They cannot be merged into one image, so
/// the order between them has to survive the journey — otherwise everything
/// blurred would end up under every mark, whichever was drawn first.
#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Step {
    /// An area to make unreadable, in pixels of the **original** picture.
    Blur {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        /// How far the blur reaches. The WebView sets it, so preview and file
        /// agree.
        radius: u32,
        /// Blur an oval inside the rectangle rather than the rectangle itself.
        #[serde(default)]
        ellipse: bool,
    },
    /// A PNG with alpha, the size of the **original** picture, holding
    /// everything drawn in one go — arrows, boxes, freehand, text.
    Layer { png: Vec<u8> },
}

/// What a screenshot's editor has to know when it opens.
///
/// Two grounds, because the two halves of the editor stand on different ones:
/// marks are drawn on the picture as cropped, while cropping itself has to show
/// the whole original — otherwise a crop could only ever get smaller.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShotEdit {
    pub crop: Option<crate::shot::Rect>,
    pub marks: String,
    /// The original with the crop but without the marks — what is drawn on.
    /// `None` means nothing has been done yet and the clip's own file will do.
    pub base_path: Option<String>,
    /// The untouched picture — what is cropped from.
    pub original_path: Option<String>,
    /// Its edges. Every mark and every crop is reckoned in these coordinates.
    pub original_width: u32,
    pub original_height: u32,
    /// What lies under the watermark, and where, in the original's
    /// coordinates. Set means: the finished picture gets the mark anew, and the
    /// editor shows the grounds without it and the mark where it will land.
    pub under_path: Option<String>,
    pub under_rect: Option<crate::shot::Rect>,
}

#[tauri::command]
pub fn screenshot_edit(state: State<'_, AppState>, id: String) -> Result<ShotEdit> {
    let clip = with_library(&state, |lib| lib.get(&id).map_err(|e| e.to_string()))?
        .ok_or_else(|| "clip not found".to_string())?;
    let edit = crate::shot::read_edit(&id);

    let base = crate::shot::base_path(&id);
    let original = crate::shot::original_path(&id);
    let text = |path: &std::path::Path| path.to_string_lossy().to_string();

    // Untouched so far: the clip's own file is both grounds at once.
    let (original_width, original_height) = if original.is_file() {
        crate::shot::size_of_png(&original).unwrap_or((clip.width, clip.height))
    } else {
        (clip.width, clip.height)
    };
    let under_rect = crate::shot::under_rect(&id, (original_width, original_height));

    Ok(ShotEdit {
        crop: edit.crop,
        marks: edit.marks,
        // With a crop that is `base`; with marks alone the original already is
        // the picture without them.
        base_path: if base.is_file() {
            Some(text(&base))
        } else if original.is_file() {
            Some(text(&original))
        } else {
            None
        },
        original_path: original.is_file().then(|| text(&original)),
        original_width,
        original_height,
        under_rect,
        under_path: under_rect.map(|_| text(&crate::shot::under_path(&id))),
    })
}

/// Write a screenshot from its original, its marks and its crop.
///
/// **Everything** is rebuilt from the untouched picture every time, and that is
/// the whole point: crop and marks stay two things that can be taken back
/// separately. Flattening them into the file would weld them together — a mark
/// that is in the pixels cannot be peeled off again.
///
/// The order matters. The marks are reckoned in the original's coordinates, so
/// they go on first and the crop cuts through them afterwards; a note at the
/// edge is then clipped, which is what anyone would expect.
///
/// `async` because decoding, drawing and deflating take a moment on a big
/// picture.
#[tauri::command]
pub async fn write_screenshot(
    app: tauri::AppHandle,
    id: String,
    crop: Option<crate::shot::Rect>,
    steps: Vec<Step>,
    marks: String,
) -> Result<Clip> {
    blocking(move || -> Result<Clip> {
        let state = app.state::<AppState>();
        let clip = edit_screenshot(&state, id, crop, steps, marks)?;
        announce_change(&app);
        Ok(clip)
    })
    .await
}

fn edit_screenshot(
    state: &State<'_, AppState>,
    id: String,
    crop: Option<crate::shot::Rect>,
    steps: Vec<Step>,
    marks: String,
) -> Result<Clip> {
    // Held until the picture and its notes are written, before the row is
    // read: a delete or a move of this screenshot finishes first, or waits —
    // the swap in `write_picture` would otherwise bring a deleted file back.
    let own = edit::clip_lock(&id);
    let _clip = own.lock();
    let clip = with_library(state, |lib| lib.get(&id).map_err(|e| e.to_string()))?
        .ok_or_else(|| "clip not found".to_string())?;
    if !clip.screenshot {
        return Err("Only a screenshot can be edited this way.".into());
    }
    keep_original(&clip)?;

    // Nothing left to do to it: the untouched picture goes back and the whole
    // store goes away, so the clip stops calling itself edited.
    //
    // The marks have their own say in that. A mark can be too small to paint
    // anything — a blur dragged two pixels wide leaves no step — and without
    // asking, that one slip would throw away the untouched picture and every
    // mark noted beside it.
    if crop.is_none() && steps.is_empty() && marks.is_empty() {
        let whole = crate::shot::read_png(&crate::shot::original_path(&clip.id))?;
        let clip = write_picture(state, &clip, &whole)?;
        crate::shot::forget(&id);
        return Ok(clip);
    }

    let mut pristine = crate::shot::read_png(&crate::shot::original_path(&clip.id))?;
    // The original carries the watermark. Laid bare again here and stamped onto
    // the finished picture at the end — wherever its corner then is.
    let under = crate::shot::read_under(&clip.id, (pristine.width, pristine.height));
    if let Some((at, piece)) = &under {
        pristine.paste(at.x, at.y, piece);
    }

    // Clamped once, here, and from here on nobody asks for anything else. What
    // gets noted down has to be what was really cut — otherwise the note and
    // base.png describe two different pictures.
    let crop = match crop {
        Some(area) => Some(pristine.clamped(area)?),
        None => None,
    };

    // Everything that can fail happens before the first byte is written.
    //
    // The order used to be the other way round: base.png went to disk with the
    // new crop, and only then were the layers blended. A layer that would not
    // decode returned here — with the new base.png already lying there and the
    // note still holding the old crop. The next open then sized the overlay
    // from one and scaled it against the other, and every mark sat askew.
    let ground = match crop {
        Some(area) => Some(pristine.crop(area.x, area.y, area.width, area.height)?),
        None => None,
    };

    let mut picture = pristine;
    for step in &steps {
        match step {
            Step::Blur {
                x,
                y,
                width,
                height,
                radius,
                ellipse,
            } => picture.blur(*x, *y, *width, *height, *radius, *ellipse),
            Step::Layer { png } if !png.is_empty() => picture.blend(png)?,
            Step::Layer { .. } => {}
        }
    }
    if let Some(area) = crop {
        picture = picture.crop(area.x, area.y, area.width, area.height)?;
    }
    if under.is_some() {
        crate::watermark::stamp_kept(&mut picture);
    }

    // The ground to draw on next time: the crop, but none of the marks. Under
    // a temporary name until the picture itself is in place — that is the
    // write most likely to fail (the file open somewhere), and the sidecars
    // committed before it described an edit the picture did not have.
    let base = crate::shot::base_path(&clip.id);
    let base_part = base.with_extension("png.part");
    if let Some(shot) = &ground {
        shot.write_png(&base_part, &clip.id)?;
    }
    let written = match write_picture(state, &clip, &picture) {
        Ok(written) => written,
        Err(err) => {
            let _ = std::fs::remove_file(&base_part);
            return Err(err);
        }
    };
    match &ground {
        Some(_) => std::fs::rename(&base_part, &base)
            .map_err(|err| format!("could not keep the picture to draw on: {err}"))?,
        None => {
            let _ = std::fs::remove_file(&base);
        }
    }
    crate::shot::write_edit(&id, &crate::shot::Edit { crop, marks })?;
    Ok(written)
}

/// Put the untouched picture aside, once.
///
/// Rescue first, write second: the other way round, a program that died in
/// between would leave nothing to come back to. A second edit adds nothing —
/// the original is the *original*, not the state before the last handle moved.
fn keep_original(clip: &Clip) -> Result<()> {
    if crate::shot::has_original(&clip.id) {
        return Ok(());
    }
    let original = crate::shot::original_path(&clip.id);
    if let Some(parent) = original.parent() {
        std::fs::create_dir_all(parent).map_err(|err| format!("could not create folder: {err}"))?;
    }
    // Copied, not moved: the clip folder may sit on another drive than the
    // store, and the file has to stay where it is anyway. To a `.part` first:
    // `has_original` only asks whether the file is there, and a copy cut off
    // halfway would count as the untouched picture from then on.
    let part = original.with_extension("png.part");
    std::fs::copy(&clip.path, &part)
        .and_then(|_| std::fs::rename(&part, &original))
        .map_err(|err| {
            let _ = std::fs::remove_file(&part);
            format!("Could not save the original ({err}).")
        })
}

/// Write a picture over a screenshot's file and record what changed.
///
/// Windows will not let an open file be replaced, so the new picture goes to a
/// temporary file beside it first and takes its place from there — the same
/// route `muxer::build` takes for a clip.
fn write_picture(
    state: &State<'_, AppState>,
    clip: &Clip,
    picture: &crate::shot::Shot,
) -> Result<Clip> {
    let target = std::path::PathBuf::from(&clip.path);
    let temp = target.with_extension(format!("{}.new.png", std::process::id()));
    picture.write_png(&temp, &clip.id)?;
    if let Err(err) = crate::muxer::replace_file(&temp, &target) {
        let _ = std::fs::remove_file(&temp);
        return Err(err);
    }

    let size_bytes = std::fs::metadata(&target)
        .map(|meta| meta.len())
        .unwrap_or(0);
    // The old thumbnail shows the picture from before this edit — with what was
    // just blurred still readable. If no new one can be made, none is better.
    let stale_thumb = match crate::thumbs::make_still(&target, &clip.id) {
        Ok(_) => false,
        Err(err) => {
            log::warn!("thumbnail not refreshed, removed instead: {err}");
            crate::thumbs::remove(&clip.id);
            true
        }
    };

    with_library(state, |lib| {
        lib.set_picture(&clip.id, picture.width, picture.height, size_bytes)
            .map_err(|e| e.to_string())?;
        if stale_thumb {
            lib.set_thumb(&clip.id, None).map_err(|e| e.to_string())?;
        }
        lib.get(&clip.id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "clip not found".to_string())
    })
}

/// The picture itself on the clipboard, not its file.
///
/// The file (`copy_clip_file`) only helps where files can be dropped; a chat
/// window wants the picture. Reading it back and turning it into a bitmap takes
/// a moment on a 4K screenshot, hence `async`.
#[tauri::command]
pub async fn copy_clip_image(app: tauri::AppHandle, id: String) -> Result<()> {
    blocking(move || -> Result<()> {
        let state = app.state::<AppState>();
        let clip = with_library(&state, |lib| lib.get(&id).map_err(|e| e.to_string()))?
            .ok_or_else(|| "clip not found".to_string())?;
        if !clip.screenshot {
            return Err("Only a screenshot can go on the clipboard as a picture.".into());
        }
        let shot = crate::shot::read_png(std::path::Path::new(&clip.path))?;
        crate::clipboard::copy_image(&shot.dib())
    })
    .await
}

#[tauri::command]
pub async fn list_clips(app: tauri::AppHandle) -> Result<Vec<Clip>> {
    blocking(move || -> Result<Vec<Clip>> {
        let state = app.state::<AppState>();
        with_library(&state, |lib| lib.list().map_err(|e| e.to_string()))
    })
    .await
}

/// Moves a clip into Recently deleted (`trash.rs`). Its file goes into the
/// hidden `.deleted` folder, its stores stay for a restore; the share link
/// and the Discord copies go now, they would show what was deleted.
#[tauri::command]
pub async fn delete_clip(app: tauri::AppHandle, id: String) -> Result<()> {
    blocking(move || -> Result<()> {
        let state = app.state::<AppState>();
        trash_clip(&state, &app, &id, Asked::ByHand, &|_| true)?;
        announce_change(&app);
        Ok(())
    })
    .await
}

/// Who wants a clip in Recently deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Delete in a window: waits for a save of the clip, says what went wrong.
    ByHand,
    /// The clean-up by age (`cleanup.rs`): skips a clip that is busy and
    /// stays quiet — it comes round again in an hour.
    Automatically,
}

/// The core of [`delete_clip`], callable without a window. `still_wanted` is
/// asked once more on the clip's row as it stands under its lock — a clip
/// marked favorite in the meantime stays. Tells every window the clip went,
/// but leaves `clips-changed` to the caller: a clean-up moving a hundred
/// clips says it once. Returns whether the clip went.
pub(crate) fn trash_clip(
    state: &State<'_, AppState>,
    app: &tauri::AppHandle,
    id: &str,
    asked: Asked,
    still_wanted: &dyn Fn(&Clip) -> bool,
) -> Result<bool> {
    use tauri::Emitter;
    let clip_dir = state.config_snapshot().clip_dir;
    // Held to the end, before the row is even read: an edit, a move or an
    // export of this clip finishes first — a save swapping its file back in
    // after the row went left a clip nobody could see.
    let own = edit::clip_lock(id);
    let _clip = match own.try_lock() {
        Some(held) => held,
        None if asked == Asked::Automatically => return Ok(false),
        None => {
            // A save or an export of this clip is running; it can take a
            // while, and a delete that seems to do nothing gets clicked again.
            crate::notify(app, "ok", "Waiting for this clip to finish saving…");
            own.lock()
        }
    };
    // A cam still waiting to be added goes with the clip; a clip's being
    // added has finished by now, the lock above waited for it. A recording's
    // burn-in runs without that lock and is stopped here instead. The
    // clean-up only touches clips it is sure to take, further down.
    if asked == Asked::ByHand {
        crate::composite::cancel(id);
    }
    let clip = with_library(state, |lib| lib.get(id).map_err(|e| e.to_string()))?;
    // Already gone (deleted from another window): nothing left to clear.
    let Some(clip) = clip else {
        return Ok(false);
    };
    if !still_wanted(&clip) {
        return Ok(false);
    }
    let from = PathBuf::from(&clip.path);
    // A file not found may only be away — a drive unplugged, a share
    // offline. By hand that erases the clip for good (below); the clean-up
    // must never do that, whatever `still_wanted` said.
    if asked == Asked::Automatically && !from.is_file() {
        return Ok(false);
    }
    if asked == Asked::Automatically {
        crate::composite::cancel(id);
    }
    if from.is_file() {
        // The file first, without the library lock — a player that holds it
        // keeps the clip, record and all, and the notice says why.
        let folder = crate::trash::folder_for(&from, Path::new(&clip_dir));
        let target = crate::trash::ensure_folder(&folder)
            .and_then(|()| move_to_trash_patiently(&from, &folder, 10));
        let target = match target {
            Ok(target) => target,
            Err(err) => {
                let msg =
                    format!("Could not delete the clip ({err}). Is it open somewhere right now?");
                if asked == Asked::ByHand {
                    crate::notify(app, "error", msg.clone());
                }
                return Err(msg);
            }
        };
        let mut gone = clip.clone();
        gone.path = target.to_string_lossy().to_string();
        let trashed = with_library(state, |lib| {
            lib.trash(&gone, &clip.path, crate::trash::now_ms())
                .map_err(|e| e.to_string())
        });
        if let Err(err) = trashed {
            // The row stays, so the file goes back where the row says it is.
            if let Err(back) = edit::move_across(&target, &from) {
                log::warn!("clip '{id}' stays in '{}': {back}", target.display());
            }
            return Err(err);
        }
    } else {
        // No file to keep: nothing a restore could bring back.
        with_library(state, |lib| lib.delete(&clip.id).map_err(|e| e.to_string()))?;
        erase_stores(&clip);
    }
    // Its Discord copies too — they would show what is gone.
    remove_discord_copies(&discord_root(), &clip.id);
    // And a cam composite that waited for its swap: its job went with the clip.
    crate::composite::drop_temps(&from);
    // If that was the last clip of its game, an empty folder would otherwise be
    // left standing.
    if let Some(folder) = from.parent() {
        crate::filing::prune(folder, Path::new(&clip_dir));
    }
    // Every window keeps its own list. Without this, a clip deleted in the
    // console stays in the main window and opens as "File not found".
    let _ = app.emit("clip-deleted", id);
    crate::links::clip_deleted(app, id);
    crate::webhook::clip_deleted(app, id);
    crate::share::clip_deleted(app, id);
    Ok(true)
}

/// Moves a file, trying again for a while when something holds it (a player,
/// a scanner) — `clips::remove_file_patiently` for a move.
fn move_patiently(from: &Path, to: &Path, attempts: u32) -> std::io::Result<()> {
    let mut last = None;
    for attempt in 0..attempts.max(1) {
        match edit::move_across(from, to) {
            Ok(()) => return Ok(()),
            Err(err) => {
                last = Some(err);
                if attempt + 1 < attempts {
                    std::thread::sleep(std::time::Duration::from_millis(50 * (attempt as u64 + 1)));
                }
            }
        }
    }
    Err(last.expect("at least one attempt ran"))
}

/// Held while a free name in a trash folder is picked and taken. Deletes run
/// four at a time, and two files of the same name (the same received clip
/// twice) picked the same free name — the second rename replaced the first
/// one's file, which was then gone from Recently deleted for good. Held for
/// one rename at a time, never across the waits between tries.
static TRASH_NAMES: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// Moves a clip's file into its trash folder under a name nothing there has,
/// trying again for a while like [`move_patiently`]. Returns where it went.
fn move_to_trash_patiently(from: &Path, folder: &Path, attempts: u32) -> std::io::Result<PathBuf> {
    let name = from
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    let mut last = None;
    for attempt in 0..attempts.max(1) {
        let moved = {
            let _names = TRASH_NAMES.lock();
            let target = crate::filing::free_name(folder, &name);
            edit::move_across(from, &target).map(|()| target)
        };
        match moved {
            Ok(target) => return Ok(target),
            Err(err) => {
                last = Some(err);
                if attempt + 1 < attempts {
                    std::thread::sleep(std::time::Duration::from_millis(50 * (attempt as u64 + 1)));
                }
            }
        }
    }
    Err(last.expect("at least one attempt ran"))
}

/// What belongs to a clip besides its file: thumbnail, tracks, original,
/// cam. Serves no purpose without it.
fn erase_stores(clip: &Clip) {
    if let Some(thumb) = &clip.thumb_path {
        let _ = std::fs::remove_file(thumb);
    }
    stems::remove(&clip.id);
    edit::remove_everything(&clip.id);
    // The thumbnail too, even when none is recorded in the database.
    crate::thumbs::remove(&clip.id);
}

/// Recently deleted, the latest deletion first.
#[tauri::command]
pub async fn list_trash(app: tauri::AppHandle) -> Result<Vec<crate::model::Trashed>> {
    blocking(move || -> Result<Vec<crate::model::Trashed>> {
        let state = app.state::<AppState>();
        with_library(&state, |lib| lib.trashed().map_err(|e| e.to_string()))
    })
    .await
}

/// Puts a deleted clip back where it was — under a new name when that one
/// was taken meanwhile.
#[tauri::command]
pub async fn restore_clip(app: tauri::AppHandle, id: String) -> Result<Clip> {
    blocking(move || -> Result<Clip> {
        let state = app.state::<AppState>();
        let own = edit::clip_lock(&id);
        let _clip = own.lock();
        let Some(trashed) = with_library(&state, |lib| {
            lib.trashed_one(&id).map_err(|e| e.to_string())
        })?
        else {
            return Err("This clip is no longer in Recently deleted.".into());
        };
        let from = PathBuf::from(&trashed.clip.path);
        let home = PathBuf::from(&trashed.from_path);
        let folder = home.parent().map(Path::to_path_buf).unwrap_or_default();
        let name = home
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        if let Err(err) = std::fs::create_dir_all(&folder) {
            return Err(format!("Could not restore the clip: {err}"));
        }
        let target = crate::filing::free_name(&folder, &name);
        if let Err(err) = move_patiently(&from, &target, 10) {
            return Err(format!("Could not restore the clip: {err}"));
        }
        let target_text = target.to_string_lossy().to_string();
        let restored = with_library(&state, |lib| {
            lib.restore(&id, &target_text).map_err(|e| e.to_string())
        });
        match restored {
            Ok(Some(clip)) => {
                // A folder the player was never granted (an old clip folder made
                // anew) would leave the restored clip unplayable.
                crate::allow_clip_dir(&app, &folder.to_string_lossy());
                announce_change(&app);
                Ok(clip)
            }
            other => {
                // The row stays in the trash, so the file goes back with it.
                if let Err(back) = edit::move_across(&target, &from) {
                    log::warn!(
                        "restored file of '{id}' left at '{}': {back}",
                        target.display()
                    );
                }
                Err(match other {
                    Err(err) => format!("Could not restore the clip: {err}"),
                    Ok(_) => "This clip is no longer in Recently deleted.".into(),
                })
            }
        }
    })
    .await
}

/// Deletes one clip in Recently deleted for good.
#[tauri::command]
pub async fn purge_clip(app: tauri::AppHandle, id: String) -> Result<()> {
    blocking(move || -> Result<()> {
        let state = app.state::<AppState>();
        let result = purge(&state, &id);
        announce_change(&app);
        result
    })
    .await
}

/// Empties Recently deleted. A file that will not go keeps its entry; the
/// rest go anyway. Returns how many went.
#[tauri::command]
pub async fn empty_trash(app: tauri::AppHandle) -> Result<u32> {
    blocking(move || -> Result<u32> {
        let state = app.state::<AppState>();
        let all = with_library(&state, |lib| lib.trashed().map_err(|e| e.to_string()))?;
        let mut gone = 0;
        let mut failed = None;
        for trashed in all {
            match purge(&state, &trashed.clip.id) {
                Ok(()) => gone += 1,
                Err(err) => failed = Some(err),
            }
        }
        announce_change(&app);
        match failed {
            Some(err) if gone == 0 => Err(err),
            Some(err) => {
                crate::notify(&app, "error", err);
                Ok(gone)
            }
            None => Ok(gone),
        }
    })
    .await
}

/// At start and every hour: what has been in Recently deleted for 30 days
/// goes for good.
pub fn purge_expired(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    let now = crate::trash::now_ms();
    let all = crate::clips::with_library(&state.library, |lib| lib.trashed())
        .and_then(std::result::Result::ok)
        .unwrap_or_default();
    let mut gone = 0;
    for trashed in all
        .iter()
        .filter(|t| crate::trash::expired(t.deleted_at, now))
    {
        match purge_one(&state.library, &trashed.clip.id) {
            Ok(()) => gone += 1,
            Err(err) => log::warn!("deleted clip '{}' not cleared: {err}", trashed.clip.id),
        }
    }
    if gone > 0 {
        log::info!(
            "{gone} clip(s) left Recently deleted after {} days",
            crate::trash::KEEP_DAYS
        );
        announce_change(app);
    }
}

/// A save ran out of room: delete for good the oldest of Recently deleted
/// until `need` bytes are free on the clip folder's drive — which ones,
/// `room::to_clear` decides. How many went.
pub(crate) fn clear_for_room(app: &tauri::AppHandle, clip_dir: &str, need: u64) -> usize {
    let state = app.state::<AppState>();
    let all = crate::clips::with_library(&state.library, |lib| lib.trashed())
        .and_then(std::result::Result::ok)
        .unwrap_or_default();
    let dir = Path::new(clip_dir);
    let items: Vec<crate::room::Deleted> = all
        .iter()
        .map(|trashed| crate::room::Deleted {
            id: trashed.clip.id.clone(),
            deleted_at: trashed.deleted_at,
            bytes: trashed.clip.size_bytes,
            favorite: trashed.clip.favorite,
            on_drive: crate::disk::same_volume(Path::new(&trashed.clip.path), dir),
        })
        .collect();
    let mut gone = 0;
    for id in crate::room::to_clear(&items, need) {
        match purge_one(&state.library, &id) {
            Ok(()) => gone += 1,
            Err(err) => log::warn!("deleted clip '{id}' not cleared to make room: {err}"),
        }
    }
    if gone > 0 {
        log::info!("{gone} clip(s) cleared from Recently deleted to make room for a save");
        announce_change(app);
    }
    gone
}

fn purge(state: &State<'_, AppState>, id: &str) -> Result<()> {
    purge_one(&state.library, id)
}

/// Deletes a clip in Recently deleted for good: its file, its entry and its
/// stores. A file that will not go keeps the entry.
fn purge_one(library: &parking_lot::Mutex<Option<Library>>, id: &str) -> Result<()> {
    let own = edit::clip_lock(id);
    let _clip = own.lock();
    let trashed = crate::clips::with_library(library, |lib| lib.trashed_one(id))
        .ok_or_else(|| "clip database is not available".to_string())?
        .map_err(|e| e.to_string())?;
    let Some(trashed) = trashed else {
        return Ok(());
    };
    let path = PathBuf::from(&trashed.clip.path);
    if let Err(err) = crate::clips::remove_file_patiently(&path, 10) {
        return Err(format!(
            "Could not delete '{}' ({err}). Is it open somewhere right now?",
            clip_display_name(&trashed.clip)
        ));
    }
    crate::clips::with_library(library, |lib| lib.forget(id))
        .ok_or_else(|| "clip database is not available".to_string())?
        .map_err(|e| e.to_string())?;
    erase_stores(&trashed.clip);
    // The `.deleted` folder goes with its last file.
    if let Some(folder) = path.parent() {
        if folder
            .file_name()
            .is_some_and(|name| name == crate::trash::DIR)
        {
            let _ = std::fs::remove_dir(folder);
        }
    }
    Ok(())
}

fn clip_display_name(clip: &Clip) -> String {
    clip.title
        .clone()
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| {
            Path::new(&clip.path)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string()
        })
}

/// Set or take away a clip's heart.
///
/// The file does **not** move by itself — `file_clip` takes care of that once
/// the clip is no longer open in the player. Moving it out from under the
/// playing video would tear the playback off.
#[tauri::command]
pub fn set_clip_favorite(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    id: String,
    favorite: bool,
) -> Result<Clip> {
    let clip = with_library(&state, |lib| {
        lib.set_favorite(&id, favorite).map_err(|e| e.to_string())?;
        lib.get(&id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "clip not found".into())
    })?;
    announce_change(&app);
    Ok(clip)
}

/// Clips were opened: they leave the Inbox. Only says so when one of them
/// was still unseen — opening a clip is no reason for every window to read
/// the list again.
#[tauri::command]
pub fn clips_mark_seen(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    ids: Vec<String>,
) -> Result<()> {
    let changed = with_library(&state, |lib| lib.mark_seen(&ids).map_err(|e| e.to_string()))?;
    if changed > 0 {
        announce_change(&app);
    }
    Ok(())
}

/// Tell every window that clips changed. Each window keeps its own list, and
/// the console renames and hearts clips too. No clip goes along on purpose:
/// a copy taken now could arrive after a newer one, so every window reads the
/// list back from the database instead.
pub(crate) fn announce_change(app: &tauri::AppHandle) {
    use tauri::Emitter;
    let _ = app.emit("clips-changed", ());
}

/// Move a clip's file into the folder it belongs in.
///
/// If the move fails — usually because the file is still open — it stays where
/// it is and the clip comes back unchanged. The next start catches it up
/// (`filing::tidy`); the gallery is right in the meantime regardless, because it
/// reads from the database.
#[tauri::command]
pub async fn file_clip(app: tauri::AppHandle, id: String) -> Result<Clip> {
    blocking(move || -> Result<Clip> {
        let state = app.state::<AppState>();
        let clip_dir = state.config_snapshot().clip_dir;
        // An edit swapping the file in at its old place, or an export reading it,
        // goes first; the row is read only after.
        let own = edit::clip_lock(&id);
        let _clip = own.lock();
        let clip =
            file_into_place(&state, &id, &clip_dir)?.ok_or_else(|| "clip not found".to_string())?;
        announce_change(&app);
        Ok(clip)
    })
    .await
}

/// Move one clip's file into its folder, its own lock held by the caller, and
/// give back its row as it is now — `None` when the clip is gone. The library
/// is locked only to read and to write the row, not for the move: that tries
/// for a while on a file still open and can wait on a sleeping disk, and every
/// other window's list would wait with it (as in `filing::tidy`).
fn file_into_place(state: &AppState, id: &str, clip_dir: &str) -> Result<Option<Clip>> {
    let Some(clip) = with_library(state, |lib| lib.get(id).map_err(|e| e.to_string()))? else {
        return Ok(None);
    };
    match crate::filing::place(&clip, clip_dir) {
        Ok(Some(target)) => with_library(state, |lib| {
            lib.set_path(id, &target.to_string_lossy())
                .map_err(|e| format!("The clip moved, but its new place was not saved: {e}"))?;
            lib.get(id).map_err(|e| e.to_string())
        }),
        Ok(None) => Ok(Some(clip)),
        Err(err) => {
            log::warn!("Clip '{id}' stayed where it was: {err}");
            Ok(Some(clip))
        }
    }
}

/// Take a game off every clip that has it, in one transaction, and file each
/// clip the way `file_clip` does (with no game it belongs back in the clip
/// folder). One announcement for all of it — also when one clip could not be
/// moved or its new place not written down: that is logged, the others still
/// go, and the game is off all of them either way.
///
/// Each clip moves under its own lock, one at a time, taken outside the
/// library lock (see `edit::clip_lock`); its row is read again inside, since
/// an edit or a delete may have finished while this waited.
#[tauri::command]
pub async fn clear_game(app: tauri::AppHandle, game: String) -> Result<()> {
    blocking(move || -> Result<()> {
        let state = app.state::<AppState>();
        let clip_dir = state.config_snapshot().clip_dir;
        let cleared = with_library(&state, |lib| {
            lib.clear_game(&game).map_err(|e| e.to_string())
        });
        // The game is off every clip now; the moves below can take a while (each
        // waits for its clip), and the lists should not show the old game meanwhile.
        if cleared.is_ok() {
            announce_change(&app);
        }
        for id in cleared.iter().flatten().map(|clip| clip.id.clone()) {
            let own = edit::clip_lock(&id);
            let _clip = own.lock();
            // Deleted in the meantime: nothing to move.
            if let Err(err) = file_into_place(&state, &id, &clip_dir) {
                log::warn!("Clip '{id}' was not filed: {err}");
            }
        }
        announce_change(&app);
        cleared.map(|_| ())
    })
    .await
}

#[tauri::command]
pub fn reveal_clip(state: State<'_, AppState>, app: tauri::AppHandle, id: String) -> Result<()> {
    use tauri_plugin_opener::OpenerExt;

    let clip = with_library(&state, |lib| lib.get(&id).map_err(|e| e.to_string()))?
        .ok_or_else(|| "clip not found".to_string())?;
    // Opens the folder and selects the file in it.
    app.opener()
        .reveal_item_in_dir(&clip.path)
        .map_err(|e| e.to_string())
}

/// Put a clip's video file on the clipboard.
///
/// Not the path, the **file**: in Discord or WhatsApp, Ctrl+V then attaches the
/// clip; in Explorer it drops a copy. A clip whose camera is still being added
/// is waited for: copied a second after saving, it went out without one.
/// `async`: the wait must not hold the main thread.
#[tauri::command]
pub async fn copy_clip_file(app: tauri::AppHandle, id: String) -> Result<()> {
    blocking(move || -> Result<()> {
        let state = app.state::<AppState>();
        if !crate::composite::wait_settled(&id, std::time::Duration::from_secs(60)) {
            return Err(CAM_ON_ITS_WAY.into());
        }
        let clip = with_library(&state, |lib| lib.get(&id).map_err(|e| e.to_string()))?
            .ok_or_else(|| "clip not found".to_string())?;
        let path = std::path::PathBuf::from(&clip.path);
        if !path.is_file() {
            return Err("The clip file is no longer there.".into());
        }
        crate::clipboard::copy_files(&[path])
    })
    .await
}

/// The logo as the main window drew it — square RGBA — for the tray and the
/// task bar. See `tray::set_logo`.
#[tauri::command]
pub fn set_logo_icon(app: tauri::AppHandle, rgba: Vec<u8>, size: u32) -> Result<()> {
    if size == 0 || size > 512 || rgba.len() != (size * size * 4) as usize {
        return Err("The logo came in the wrong size.".into());
    }
    crate::tray::set_logo(&app, tauri::image::Image::new_owned(rgba, size, size));
    Ok(())
}

/// Close the console over the game. The window asks for this itself — on
/// Escape, or a click beside the dock.
#[tauri::command]
pub fn close_console(app: tauri::AppHandle) {
    crate::console::close(&app);
}

/// What travels with "open in the app": the clip, and the second the console
/// stood at. Without the second the app would start the clip over, and the spot
/// that was worth looking at properly is exactly the one you just lost.
#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FocusClip {
    id: String,
    at: f64,
}

/// Show a clip in the app itself: window to the front, gallery open, player on
/// that clip, standing where the console stood. The console closes behind it —
/// the question was "let me see this properly", and that happens in the window.
#[tauri::command]
pub fn show_clip_in_app(app: tauri::AppHandle, id: String, at: f64) -> Result<()> {
    use tauri::Emitter;

    // The window first, the console second. The console still owns the
    // foreground at this point, and that is the only state in which Windows
    // lets us hand it on — see `console::hide`. A console standing without
    // the focus owns nothing: then the window stays behind the game and
    // blinks in the task bar, rather than forcing its way up.
    crate::tray::bring_main_window_over_game(&app);
    crate::console::hide(&app);
    // A screenshot has no position, and a video that never started reports 0 —
    // both mean "from the top", which is what a negative or unreal number has
    // to mean as well.
    let at = if at.is_finite() && at > 0.0 { at } else { 0.0 };
    app.emit("focus-clip", FocusClip { id, at })
        .map_err(|e| e.to_string())
}

/// Shrink a clip under a size limit and put the result on the clipboard.
///
/// The console's version of the export dialog: over a game there is no save
/// dialog to point anywhere, and the next step is always the same — paste it
/// into Discord. So the file lands in ClippiBoy's own folder of copies
/// ([`discord_dir`]), named after the clip with the size added, and goes
/// straight onto the clipboard.
#[tauri::command]
pub async fn export_for_discord(
    app: tauri::AppHandle,
    id: String,
    megabytes: u64,
) -> Result<String> {
    blocking(move || -> Result<String> {
        let state = app.state::<AppState>();
        let output = discord_copy_of(&state, &app, &id, megabytes, true)?;
        crate::clipboard::copy_files(std::slice::from_ref(&output))?;
        Ok(output.to_string_lossy().to_string())
    })
    .await
}

/// The largest Discord copy asked for, in MB: well above any upload limit
/// Discord has had.
const MAX_DISCORD_MB: u64 = 4096;

/// A Discord copy's size as the window asks for it, kept between 1 MB and
/// [`MAX_DISCORD_MB`]. Unchecked, a huge number wrapped round to a tiny
/// limit in the multiplication, and 0 asked for a file of no bytes.
fn discord_megabytes(megabytes: u64) -> u64 {
    megabytes.clamp(1, MAX_DISCORD_MB)
}

fn megabytes_in_bytes(megabytes: u64) -> u64 {
    megabytes.saturating_mul(1024 * 1024)
}

/// A clip's Discord copy under `megabytes`, made unless a fitting one is there
/// already — for "Copy for Discord" and for posting to a channel
/// (`webhook.rs`). `announce`: say how the export went, as "Copy for Discord"
/// does; a post in the background says only what went wrong.
pub(crate) fn discord_copy_of(
    state: &State<'_, AppState>,
    app: &tauri::AppHandle,
    id: &str,
    megabytes: u64,
    announce: bool,
) -> Result<std::path::PathBuf> {
    let megabytes = discord_megabytes(megabytes);
    // Before the clip's lock: a cam still being added to this clip finishes
    // first, and its job needs that lock.
    if !crate::composite::wait_settled(id, std::time::Duration::from_secs(300)) {
        return Err(CAM_ON_ITS_WAY.into());
    }
    let clip = with_library(state, |lib| lib.get(id).map_err(|e| e.to_string()))?
        .ok_or_else(|| "clip not found".to_string())?;
    refuse_still(&clip)?;
    let config = state.config_snapshot();
    let leave = stems::LeaveOut::of(&config);
    let dropped = stems::left_out(&clip, &config.sources, leave);
    let source = std::path::PathBuf::from(&clip.path);
    let stem = source
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "clip".into());
    let output = discord_copy(&discord_root(), id, &stem, megabytes, &dropped);
    if let Some(folder) = output.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|err| format!("Could not make a folder for the Discord copy: {err}"))?;
    }
    let target_bytes = megabytes_in_bytes(megabytes);

    // Already there from an earlier run, small enough and newer than the clip:
    // copying it again beats encoding the same file twice. An older one still
    // has what a trim or a muted track has since taken out.
    // Under the clip's lock, so a save of the clip in progress finishes first
    // and its newer file counts — `shrink` takes the lock again for its run.
    let ready = {
        let own = edit::clip_lock(id);
        let _clip = own.lock();
        std::fs::metadata(&output)
            .map(|meta| meta.len() > 0 && meta.len() <= target_bytes)
            .unwrap_or(false)
            && stems::is_newer(&output, &source)
    };
    if !ready {
        // Straight to the work: the target is the core's own, in its data
        // folder — `export_target` would rightly refuse it for the dialog.
        let landscape = crate::export::Orientation::Landscape;
        if announce {
            export_to(
                state,
                app,
                id,
                target_bytes,
                &output,
                landscape,
                None,
                leave,
            )?;
        } else {
            let shrunk = shrink(
                state,
                id,
                target_bytes,
                &output,
                &|_: f32| {},
                landscape,
                None,
                leave,
            )?;
            if shrunk.voice_or_music_kept {
                crate::notify(app, "error", VOICE_OR_MUSIC_KEPT);
            }
        }
    }
    Ok(output)
}

/// "Copy for Discord" on a screenshot: the picture under `megabytes`, as a file
/// on the clipboard. The PNG itself when it fits, otherwise a JPEG
/// (`shotfit.rs`). Like a clip's Discord copy it lands in ClippiBoy's own
/// folder of copies — a gallery file put on the clipboard could be moved into
/// the favorites before it is pasted.
#[tauri::command]
pub async fn export_shot_for_discord(
    app: tauri::AppHandle,
    id: String,
    megabytes: u64,
) -> Result<String> {
    blocking(move || -> Result<String> {
        let state = app.state::<AppState>();
        let output = shot_discord_copy_of(&state, &id, megabytes)?;
        crate::clipboard::copy_files(std::slice::from_ref(&output))?;
        Ok(output.to_string_lossy().to_string())
    })
    .await
}

/// A screenshot's Discord copy under `megabytes` — for "Copy for Discord" and
/// for posting to a channel (`webhook.rs`).
pub(crate) fn shot_discord_copy_of(
    state: &State<'_, AppState>,
    id: &str,
    megabytes: u64,
) -> Result<std::path::PathBuf> {
    let clip = with_library(state, |lib| lib.get(id).map_err(|e| e.to_string()))?
        .ok_or_else(|| "clip not found".to_string())?;
    if !clip.screenshot {
        return Err("Only a screenshot is copied for Discord this way.".into());
    }
    let megabytes = discord_megabytes(megabytes);
    let limit = megabytes_in_bytes(megabytes);
    let source = std::path::PathBuf::from(&clip.path);
    let stem = source
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "screenshot".into());
    let folder = discord_dir(&discord_root(), id);
    let named = |ext: &str| folder.join(format!("{stem} ({megabytes} MB).{ext}"));

    // Under the clip's lock: a save of the marks in progress finishes first,
    // and its picture is the one that goes.
    let output = {
        let own = edit::clip_lock(id);
        let _clip = own.lock();
        // Made before and still newer than the picture: no need to encode again.
        let ready = ["png", "jpg"].into_iter().map(named).find(|path| {
            std::fs::metadata(path)
                .map(|m| m.len() > 0 && m.len() <= limit)
                .unwrap_or(false)
                && stems::is_newer(path, &source)
        });
        match ready {
            Some(path) => path,
            None => {
                let png_len = std::fs::metadata(&source)
                    .map_err(|err| format!("could not read the screenshot: {err}"))?
                    .len();
                let shot = crate::shot::read_png(&source)?;
                std::fs::create_dir_all(&folder).map_err(|err| {
                    format!("Could not make a folder for the Discord copy: {err}")
                })?;
                match crate::shotfit::fit(&shot, png_len, limit)? {
                    crate::shotfit::Fitted::Png => {
                        let path = named("png");
                        std::fs::copy(&source, &path)
                            .map_err(|err| format!("Could not write the Discord copy: {err}"))?;
                        path
                    }
                    crate::shotfit::Fitted::Jpeg { bytes, .. } => {
                        let path = named("jpg");
                        std::fs::write(&path, bytes)
                            .map_err(|err| format!("Could not write the Discord copy: {err}"))?;
                        path
                    }
                }
            }
        }
    };
    Ok(output)
}

/// Open the clip in whichever player Windows has chosen for it — once its
/// camera is in: that player would show it without, and hold the file the
/// camera has to go into.
#[tauri::command]
pub async fn open_clip(app: tauri::AppHandle, id: String) -> Result<()> {
    blocking(move || -> Result<()> {
        let state = app.state::<AppState>();
        use tauri_plugin_opener::OpenerExt;
        if !crate::composite::wait_settled(&id, std::time::Duration::from_secs(60)) {
            return Err(CAM_ON_ITS_WAY.into());
        }

        let clip = with_library(&state, |lib| lib.get(&id).map_err(|e| e.to_string()))?
            .ok_or_else(|| "clip not found".to_string())?;
        app.opener()
            .open_path(&clip.path, None::<&str>)
            .map_err(|e| e.to_string())
    })
    .await
}

/// Put text on the clipboard — for "Copy path" and the text field menu.
#[tauri::command]
pub fn clipboard_write_text(text: String) -> Result<()> {
    crate::clipboard::copy_text(&text)
}

/// Fetch text from the clipboard. If there is no text in it, an empty one comes
/// back — then there is simply nothing to paste.
#[tauri::command]
pub fn clipboard_read_text() -> Result<String> {
    crate::clipboard::read_text()
}

/// Change a clip's name, description and game. Empty fields clear the entry in
/// question — the gallery then shows the file name again.
#[tauri::command]
pub fn update_clip(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    id: String,
    title: Option<String>,
    description: Option<String>,
    game: Option<String>,
) -> Result<Clip> {
    let trimmed = |value: Option<String>| {
        value
            .map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
    };
    let (title, description, game) = (trimmed(title), trimmed(description), trimmed(game));

    let clip = with_library(&state, |lib| {
        lib.update_meta(
            &id,
            title.as_deref(),
            description.as_deref(),
            game.as_deref(),
        )
        .map_err(|e| e.to_string())?;
        lib.get(&id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "clip not found".to_string())
    })?;
    announce_change(&app);
    Ok(clip)
}

/// Replace a clip's tags. The library cleans them up (case, `#`, length), and
/// the clip comes back as stored — the page then shows exactly what was kept.
#[tauri::command]
pub fn set_clip_tags(
    state: State<'_, AppState>,
    app: tauri::AppHandle,
    id: String,
    tags: Vec<String>,
) -> Result<Clip> {
    let clip = with_library(&state, |lib| {
        lib.set_tags(&id, &tags).map_err(|e| e.to_string())?;
        lib.get(&id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "clip not found".to_string())
    })?;
    announce_change(&app);
    Ok(clip)
}

/// Picture of the audio track for the timeline. Returns the path to the PNG.
///
/// `async` because ffmpeg reads the audio through once from end to end.
#[tauri::command]
pub async fn clip_waveform(app: tauri::AppHandle, id: String) -> Result<String> {
    blocking(move || -> Result<String> {
        let state = app.state::<AppState>();
        let clip = with_library(&state, |lib| lib.get(&id).map_err(|e| e.to_string()))?
            .ok_or_else(|| "clip not found".to_string())?;
        refuse_still(&clip)?;
        preview::waveform(&clip).map(|path| path.to_string_lossy().to_string())
    })
    .await
}

/// A clip's audio tracks, each with a file of its own for the preview — that is
/// the only way they can be levelled individually in the player.
///
/// `async` because catching up a clip from before the changeover takes a second
/// depending on its length, and the main thread would not paint the window all
/// that while.
#[tauri::command]
pub async fn clip_tracks(app: tauri::AppHandle, id: String) -> Result<Vec<ClipTrack>> {
    blocking(move || -> Result<Vec<ClipTrack>> {
        let state = app.state::<AppState>();
        let clip = with_library(&state, |lib| lib.get(&id).map_err(|e| e.to_string()))?
            .ok_or_else(|| "clip not found".to_string())?;
        refuse_still(&clip)?;
        // From the untouched recording if the clip is trimmed — the individual
        // tracks are always in coordinates of the original.
        stems::tracks(
            &clip.id,
            &edit::source_path(&clip),
            edit::audio_untouched(&clip),
        )
    })
    .await
}

/// Write the clip exactly as it stands in the editor: mix applied, trim
/// carried out.
///
/// The trim really does land in the file — whoever sends the clip sends the
/// trimmed one. A clip's untouched recording moves into the originals store on
/// the way and comes back at any time via [`restore_clip_original`]; a
/// recording keeps no such copy, its trim is final.
///
/// `async` because a cut at the start re-encodes the picture and that takes a
/// while depending on length; the main thread would not paint the window in the
/// meantime.
#[tauri::command]
pub async fn apply_clip_edit(
    app: tauri::AppHandle,
    id: String,
    start_ms: u64,
    end_ms: u64,
    tracks: Vec<TrackMix>,
    facecam: Option<crate::model::FacecamEdit>,
) -> Result<Clip> {
    blocking(move || -> Result<Clip> {
        let state = app.state::<AppState>();
        // Before the clip's lock: a cam still being added to this clip finishes
        // first, and its job needs that lock.
        if !crate::composite::wait_settled(&id, std::time::Duration::from_secs(300)) {
            return Err(CAM_ON_ITS_WAY.into());
        }
        // From before the row is read until the new state is stored: a delete or
        // a move in between would leave the row describing a file that is gone or
        // elsewhere. `edit::run` takes the same lock again (it is reentrant) and
        // reads the row itself, once it holds `WORKING` as well. The settings are
        // read first: nothing takes a lock before `AppState.config`.
        let (encoder, quality) = encoder_for(&state);
        let own = edit::clip_lock(&id);
        let _clip = own.lock();
        let trim = edit::Trim { start_ms, end_ms };

        let loaded = std::cell::Cell::new(false);
        let applied = edit::apply(
            &id,
            load_editable(&state, &id, &loaded),
            trim,
            &tracks,
            facecam.as_ref(),
            encoder,
            quality,
            progress(&app, &id),
        );
        let stored = store(&state, &app, applied, tracks, loaded.get(), false);
        if stored.is_ok() {
            crate::telemetry::used(crate::telemetry::Feature::Editor);
        }
        stored
    })
    .await
}

/// Undo the trim: pull the whole recording back, keep the mix.
///
/// `async` for the same reason as [`apply_clip_edit`] — even though this only
/// copies, remuxing a long recording takes its seconds.
#[tauri::command]
pub async fn restore_clip_original(app: tauri::AppHandle, id: String) -> Result<Clip> {
    blocking(move || -> Result<Clip> {
        let state = app.state::<AppState>();
        // Before the clip's lock: a cam still being added to this clip finishes
        // first, and its job needs that lock.
        if !crate::composite::wait_settled(&id, std::time::Duration::from_secs(300)) {
            return Err(CAM_ON_ITS_WAY.into());
        }
        // As in `apply_clip_edit`: held across the run and `store`, the settings
        // read before it.
        let (encoder, quality) = encoder_for(&state);
        let own = edit::clip_lock(&id);
        let _clip = own.lock();

        // If it fails, the record stays on the clip: it carries the offset the
        // individual tracks sit at. Throwing it away because the recording cannot
        // be found would leave the preview out of sync forever.
        //
        // The mix kept is the one stored on the clip as the run finds it.
        let loaded = std::cell::Cell::new(false);
        let applied = edit::restore(
            &id,
            load_editable(&state, &id, &loaded),
            None,
            encoder,
            quality,
            progress(&app, &id),
        );
        let tracks = match &applied {
            Ok((clip, _)) => clip
                .edit
                .as_ref()
                .map(|e| e.tracks.clone())
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        store(&state, &app, applied, tracks, loaded.get(), true)
    })
    .await
}

/// The row an edit plans on, read by the run once it has the clip to itself.
/// `loaded` is set once it got one: an edit that failed before that has
/// nothing to announce — the caller shows the reason itself.
fn load_editable<'a>(
    state: &'a State<'_, AppState>,
    id: &'a str,
    loaded: &'a std::cell::Cell<bool>,
) -> impl FnOnce() -> Result<Clip> + 'a {
    move || {
        let clip = with_library(state, |lib| lib.get(id).map_err(|e| e.to_string()))?
            .ok_or_else(|| "clip not found".to_string())?;
        refuse_still(&clip)?;
        loaded.set(true);
        Ok(clip)
    }
}

/// Throw a clip's untouched recording away and keep the trimmed file.
///
/// The one way to get back what a trim costs: until this existed, the full
/// original sat in the app data directory for good, so a trimmed clip occupied
/// *more* than an untrimmed one. Undo is gone afterwards — the trim is not.
///
/// Async: a cam still being added to the clip is waited for first.
#[tauri::command]
pub async fn discard_clip_original(app: tauri::AppHandle, id: String) -> Result<Clip> {
    blocking(move || -> Result<Clip> {
        let state = app.state::<AppState>();
        // Before the clip's lock: the composite it waits for takes that lock.
        if !crate::composite::wait_settled(&id, std::time::Duration::from_secs(300)) {
            return Err(
                "The cam is still being added to this clip — try again in a moment.".into(),
            );
        }
        let own = edit::clip_lock(&id);
        let Some(_clip) = own.try_lock() else {
            return Err("This clip is being saved — try again in a moment.".into());
        };
        let clip = with_library(&state, |lib| lib.get(&id).map_err(|e| e.to_string()))?
            .ok_or_else(|| "clip not found".to_string())?;
        if edit::discard_original(&clip.id)? == edit::Discarded::Baked {
            note_baked(&state, &clip)?;
        }
        // The record on the clip stays: it carries the offset the individual tracks
        // sit at, and a remix without it would run against the picture. What changed
        // is `original_available`, which the library reads off the disk.
        let clip = with_library(&state, |lib| {
            lib.get(&id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "clip not found".to_string())
        })?;
        announce_change(&app);
        Ok(clip)
    })
    .await
}

/// A clip whose store was baked: `baked` when its file shows the cam, no
/// facecam at all when it never did.
fn note_baked(state: &State<'_, AppState>, clip: &Clip) -> Result<()> {
    let composited = clip
        .facecam
        .as_ref()
        .is_some_and(|cam| cam.state == crate::model::FacecamState::Ready && cam.layout.visible);
    let next = clip
        .facecam
        .clone()
        .filter(|_| composited)
        .map(|cam| crate::model::ClipFacecam {
            state: crate::model::FacecamState::Baked,
            ..cam
        });
    with_library(state, |lib| {
        lib.set_facecam(&clip.id, next.as_ref())
            .map_err(|e| e.to_string())
    })
}

/// Where a clip's 9:16 export cuts its band and its game window. Rewrites no
/// file — the portrait is only made on export — so it is stored at once.
#[tauri::command]
pub async fn set_clip_portrait(
    app: tauri::AppHandle,
    id: String,
    portrait: crate::model::PortraitLayout,
) -> Result<Clip> {
    blocking(move || -> Result<Clip> {
        let state = app.state::<AppState>();
        let own = edit::clip_lock(&id);
        let _clip = own.lock();
        let clip = with_library(&state, |lib| lib.get(&id).map_err(|e| e.to_string()))?
            .ok_or_else(|| "clip not found".to_string())?;
        let mut cam = clip
            .facecam
            .ok_or_else(|| "This clip has no camera.".to_string())?;
        cam.portrait = crate::model::clean_portrait(portrait);
        with_library(&state, |lib| {
            lib.set_facecam(&id, Some(&cam))
                .map_err(|e| e.to_string())?;
            lib.get(&id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "clip not found".to_string())
        })
    })
    .await
}

/// Burns a recording's camera in once more after it failed.
#[tauri::command]
pub async fn retry_recording_cam(app: tauri::AppHandle, id: String) -> Result<Clip> {
    blocking(move || -> Result<Clip> {
        let state = app.state::<AppState>();
        let clip = {
            let own = edit::clip_lock(&id);
            let _clip = own.lock();
            let clip = with_library(&state, |lib| lib.get(&id).map_err(|e| e.to_string()))?
                .ok_or_else(|| "clip not found".to_string())?;
            let stored = crate::reccam::read_stored(&id).is_some();
            let cam = clip
                .facecam
                .clone()
                .filter(|cam| crate::reccam::retryable(clip.recording, Some(cam.state), stored));
            let cam =
                cam.ok_or_else(|| "The camera of this recording is no longer there.".to_string())?;
            let next = crate::model::ClipFacecam {
                state: crate::model::FacecamState::Pending,
                ..cam
            };
            with_library(&state, |lib| {
                lib.set_facecam(&id, Some(&next))
                    .map_err(|e| e.to_string())?;
                lib.get(&id)
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| "clip not found".to_string())
            })?
        };
        crate::composite::enqueue_recording(&id);
        Ok(clip)
    })
    .await
}

/// What the player needs to show a clip's camera movable; `None` for a clip
/// whose camera cannot move (none, baked, store gone).
#[tauri::command]
pub async fn clip_facecam_view(
    app: tauri::AppHandle,
    id: String,
) -> Result<Option<crate::facecam::FacecamView>> {
    blocking(move || -> Result<Option<crate::facecam::FacecamView>> {
        let state = app.state::<AppState>();
        let clip = with_library(&state, |lib| lib.get(&id).map_err(|e| e.to_string()))?;
        Ok(clip.as_ref().and_then(crate::facecam::view_of))
    })
    .await
}

/// Bakes one clip's cam in for good: its clean picture and cam are freed, the
/// cam can no longer be moved.
#[tauri::command]
pub async fn bake_clip_cam(app: tauri::AppHandle, id: String) -> Result<Clip> {
    blocking(move || -> Result<Clip> {
        let state = app.state::<AppState>();
        if !crate::composite::wait_settled(&id, std::time::Duration::from_secs(300)) {
            return Err(
                "The cam is still being added to this clip — try again in a moment.".into(),
            );
        }
        let own = edit::clip_lock(&id);
        let _clip = own.lock();
        let clip = with_library(&state, |lib| lib.get(&id).map_err(|e| e.to_string()))?
            .ok_or_else(|| "clip not found".to_string())?;
        edit::bake(&clip.id)?;
        note_baked(&state, &clip)?;
        let clip = with_library(&state, |lib| {
            lib.get(&id)
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "clip not found".to_string())
        })?;
        announce_change(&app);
        Ok(clip)
    })
    .await
}

/// Bakes every clip's cam, one clip lock at a time. Returns what was freed.
#[tauri::command]
pub async fn bake_all_cams(app: tauri::AppHandle) -> Result<TrimOriginals> {
    blocking(move || -> Result<TrimOriginals> {
        let state = app.state::<AppState>();
        let clips = with_library(&state, |lib| lib.list().map_err(|e| e.to_string()))?;
        let mut freed = TrimOriginals::default();
        for clip in clips
            .into_iter()
            .filter(|c| edit::bakeable(c) && crate::facecam::has_store(&c.id))
        {
            // A cam job still running gets a moment; past it the clip waits for
            // the next time instead of holding every other one up.
            if !crate::composite::wait_settled(&clip.id, std::time::Duration::from_secs(5)) {
                continue;
            }
            let own = edit::clip_lock(&clip.id);
            let _held = own.lock();
            match edit::bake(&clip.id) {
                Ok(bytes) => {
                    freed.count += 1;
                    freed.bytes += bytes;
                    let _ = note_baked(&state, &clip);
                }
                Err(err) => log::info!("cam of {} kept: {err}", clip.id),
            }
        }
        announce_change(&app);
        Ok(freed)
    })
    .await
}

/// Said when voice chat or music could not be left out of a shared copy.
pub(crate) const VOICE_OR_MUSIC_KEPT: &str =
    "Voice chat or music could not be left out of this clip — its separate tracks are gone, so it goes with its full sound.";

/// What [`shrink`] wrote.
pub(crate) struct Shrunk {
    pub bytes: u64,
    /// The clip was too long for the target: written at the least bitrate a
    /// picture gets, and larger than asked (`export::Recipe::too_long`).
    pub too_long: bool,
    /// Voice chat or music was to stay out, but the clip's tracks were not
    /// there to mix without them (`stems::PublicSound::Impossible`): the copy
    /// has the clip's own sound.
    pub voice_or_music_kept: bool,
}

/// The work of an export, without its notices: shrink a clip into `output`,
/// reporting 0 to 1 along the way. A share link shrinks through here too, and
/// says what happened in its own words.
///
/// `leave`: separate voice and music tracks left out of the copy
/// (`stems::public_sound`) — for what is shared, never for an export.
///
/// `cam`: the cam as the editor has it, not yet saved — a 9:16 export lays it
/// out as the editor's 9:16 preview shows it ([`with_cam_draft`]).
///
/// ffmpeg writes beside `output` under a name of its own ([`export_part`]) and
/// the result is renamed in only when whole: a run cut short leaves no file
/// that looks finished, and a target the identity check below missed would be
/// replaced, not truncated while it is being read.
#[allow(clippy::too_many_arguments)]
pub(crate) fn shrink(
    state: &State<'_, AppState>,
    id: &str,
    target_bytes: u64,
    output: &std::path::Path,
    on_progress: &impl Fn(f32),
    orientation: crate::export::Orientation,
    cam: Option<&crate::model::FacecamEdit>,
    leave: stems::LeaveOut,
) -> Result<Shrunk> {
    if !crate::composite::wait_settled(id, std::time::Duration::from_secs(300)) {
        return Err(CAM_ON_ITS_WAY.into());
    }
    // The settings before any lock: nothing takes one before `AppState.config`.
    let (encoder, _) = encoder_for(state);
    let sources = if leave.any() {
        state.config_snapshot().sources
    } else {
        Vec::new()
    };
    // Held for the whole ffmpeg run, which reads the clip file throughout: a
    // save, a move or a delete of this clip waits for it, and it for them.
    let own = edit::clip_lock(id);
    let _clip = own.lock();
    let clip = with_library(state, |lib| lib.get(id).map_err(|e| e.to_string()))?
        .ok_or_else(|| "clip not found".to_string())?;
    refuse_still(&clip)?;

    let source = std::path::PathBuf::from(&clip.path);
    if !source.is_file() {
        return Err("The clip file is no longer there.".into());
    }
    let output = output.to_path_buf();
    // By the file's identity, not its spelling: another case, a hard link or a
    // junction names the clip just as well.
    if output == source || (output.exists() && crate::disk::same_file(&output, &source)) {
        return Err("An export cannot overwrite the clip it comes from.".into());
    }
    let part = export_part(&output);

    // The length off the file, not out of the database: the arithmetic hangs on
    // it, and a row that drifted from its file would put the export over the
    // limit it exists to stay under.
    let duration_ms = crate::muxer::probe_duration_ms(&source).unwrap_or(clip.duration_ms);
    let portrait = orientation == crate::export::Orientation::Portrait;
    // Read under the clip's lock, like the clip: a save in progress may still
    // change its tracks and levels.
    let without = if leave.any() {
        stems::public_sound(&clip, &sources, leave)
    } else {
        stems::PublicSound::Unchanged
    };
    let voice_or_music_kept = without == stems::PublicSound::Impossible;
    if voice_or_music_kept {
        log::warn!("export of {id}: voice or music was to stay out, but the clip's tracks are not there to mix without them");
    }
    let remix = match without {
        stems::PublicSound::Remix(remix) => Some(stems::Remix {
            length_ms: duration_ms,
            ..remix
        }),
        _ => None,
    };

    // A clip that already fits goes as it is — re-encoding it at its target
    // would only make it bigger and worse (a 30 s clip at Nitro's 475 MB). The
    // picture is copied; the sound too, or mixed again without Discord. Should
    // the copy come out over the target after all, the encode below runs.
    let source_bytes = std::fs::metadata(&source)
        .map(|meta| meta.len())
        .unwrap_or(u64::MAX);
    if !portrait && source_bytes <= target_bytes {
        let copied = match &remix {
            None => crate::links::faststart(&source, &part, "copying the clip"),
            Some(remix) => crate::links::remix_copy(&source, &part, remix, "copying the clip"),
        };
        let written = std::fs::metadata(&part).map(|meta| meta.len()).unwrap_or(0);
        match copied {
            Ok(()) if written > 0 && written <= target_bytes => {
                if crate::muxer::replace_file(&part, &output).is_err() {
                    let _ = std::fs::remove_file(&part);
                    let name = output.file_name().unwrap_or_default().to_string_lossy();
                    return Err(format!("Could not put the export in place — is \"{name}\" open somewhere right now?"));
                }
                on_progress(1.0);
                return Ok(Shrunk {
                    bytes: written,
                    too_long: false,
                    voice_or_music_kept,
                });
            }
            other => {
                log::info!("export of {id}: the copy did not fit ({other:?}, {written} bytes) — encoding instead");
                let _ = std::fs::remove_file(&part);
            }
        }
    }

    let (width, height) = if portrait {
        crate::export::PORTRAIT
    } else {
        (clip.width, clip.height)
    };
    // Never more than the clip itself spends: bits beyond it buy nothing.
    let source_kbps = (!portrait && source_bytes != u64::MAX)
        .then(|| (source_bytes.saturating_mul(8) / duration_ms.max(1)).min(u32::MAX as u64) as u32);
    let recipe = crate::export::recipe(&crate::export::Target {
        bytes: target_bytes,
        duration_ms,
        width,
        height,
        source_kbps,
    });
    let job = portrait.then(|| {
        portrait_job(
            &with_cam_draft(&clip, cam),
            duration_ms,
            (recipe.width, recipe.height),
        )
    });
    let build = |encoder| match &job {
        Some(job) => crate::export::portrait_arguments(
            &job.inputs(),
            &job.graph,
            &part,
            &recipe,
            duration_ms,
            encoder,
            remix.as_ref(),
        ),
        None => crate::export::arguments(
            &source,
            &part,
            &recipe,
            clip.height,
            encoder,
            remix.as_ref(),
        ),
    };
    let args = build(encoder);

    match edit::run_with_progress(&args, duration_ms, on_progress) {
        Ok(()) => {}
        // The same fallback as a trim: a hardware encoder refuses often enough —
        // busy sessions, driver trouble — and x264 is always there.
        Err(err) if encoder != crate::model::EncoderId::X264 => {
            log::warn!("export with {encoder:?} failed ({err}) — retrying with x264");
            let _ = std::fs::remove_file(&part);
            let args = build(crate::model::EncoderId::X264);
            edit::run_with_progress(&args, duration_ms, on_progress).inspect_err(|_| {
                let _ = std::fs::remove_file(&part);
            })?;
        }
        Err(err) => {
            // A half-written file looks like a finished one in the folder.
            let _ = std::fs::remove_file(&part);
            return Err(err);
        }
    }
    let written = std::fs::metadata(&part).map(|meta| meta.len()).unwrap_or(0);
    if written == 0 {
        let _ = std::fs::remove_file(&part);
        return Err("The export came out empty.".into());
    }
    if crate::muxer::replace_file(&part, &output).is_err() {
        let _ = std::fs::remove_file(&part);
        let name = output.file_name().unwrap_or_default().to_string_lossy();
        return Err(format!(
            "Could not put the export in place — is \"{name}\" open somewhere right now?"
        ));
    }
    Ok(Shrunk {
        bytes: written,
        too_long: recipe.too_long,
        voice_or_music_kept,
    })
}

/// What a 9:16 export reads and the graph that puts it together.
pub struct PortraitJob {
    game: std::path::PathBuf,
    game_seek_ms: u64,
    cam: Option<(std::path::PathBuf, Option<f64>)>,
    audio: std::path::PathBuf,
    mark: Option<std::path::PathBuf>,
    pub graph: String,
}

impl PortraitJob {
    pub fn inputs(&self) -> crate::export::PortraitInputs<'_> {
        crate::export::PortraitInputs {
            game: &self.game,
            game_seek_ms: self.game_seek_ms,
            cam: self
                .cam
                .as_ref()
                .map(|(path, seek)| (path.as_path(), *seek)),
            audio: Path::new(&self.audio),
            mark: self.mark.as_deref(),
        }
    }
}

/// `clip` with the cam's place and delay as the editor has them, unsaved: the
/// 9:16 preview shows that cam, and its export must not bring the saved one.
/// A clip without a cam row gets none from it.
pub fn with_cam_draft(clip: &Clip, draft: Option<&crate::model::FacecamEdit>) -> Clip {
    let mut clip = clip.clone();
    if let (Some(row), Some(draft)) = (clip.facecam.as_mut(), draft) {
        row.layout = draft.layout;
        row.delay_ms = draft.delay_ms;
    }
    clip
}

/// The 9:16 export of `clip`: from the clean picture and the camera when it
/// has them (a portrait never rewrites the clip), the game alone otherwise.
pub fn portrait_job(clip: &Clip, length_ms: u64, out: (u32, u32)) -> PortraitJob {
    use crate::composite::{
        cam_timing, mark_redrawn, portrait_filter, portrait_geometry, MarkInput, PortraitCam,
    };
    let view = crate::facecam::view_of(clip);
    let facts = view
        .as_ref()
        .and_then(|_| crate::facecam::read_facts(&clip.id));
    let (game, game_seek_ms) = match &view {
        Some(view) => (
            std::path::PathBuf::from(&view.clean_path),
            view.clean_lead_ms.max(0) as u64,
        ),
        None => (std::path::PathBuf::from(&clip.path), 0),
    };
    let cam = match (&view, &facts, clip.facecam.as_ref()) {
        // "Game only" leaves the camera out of the 9:16 frame altogether.
        (Some(view), Some(facts), Some(row))
            if row.layout.visible
                && row.portrait.arrangement != crate::model::PortraitArrangement::GameOnly =>
        {
            let video_start_us = crate::muxer::probe_video_start_us(&game).unwrap_or(0);
            let timing = cam_timing(
                facts.cam_offset_us,
                row.delay_ms,
                video_start_us,
                game_seek_ms,
                length_ms,
            );
            // The gaps were noted in the clean picture's time; this cut starts later.
            let end = game_seek_ms + length_ms;
            let gaps_ms = facts
                .gaps_ms
                .iter()
                .filter(|(a, b)| *b > game_seek_ms && *a < end)
                .map(|(a, b)| (a.saturating_sub(game_seek_ms), (*b).min(end) - game_seek_ms))
                .collect();
            Some((
                std::path::PathBuf::from(&view.cam_path),
                PortraitCam {
                    input: 1,
                    size: (facts.width, facts.height),
                    timing,
                    gaps_ms,
                    video_start_us,
                    mirror: row.layout.mirror,
                },
            ))
        }
        _ => None,
    };
    let layout = clip
        .facecam
        .as_ref()
        .map(|row| row.portrait)
        .unwrap_or_default();
    let geometry = portrait_geometry(
        (clip.width, clip.height),
        cam.as_ref().map(|(_, c)| c.size),
        &layout,
        out,
    );
    // As large as on a landscape frame of the same width, bottom left.
    let mark = mark_redrawn(crate::watermark::enabled(), &geometry)
        .then(|| {
            let (pw, ph, _) = crate::watermark::picture();
            let at = crate::watermark::rect(out.0, out.0 * 9 / 16, *pw, *ph)?;
            let png = crate::config::data_dir().join("temp").join("watermark.png");
            std::fs::create_dir_all(png.parent()?).ok()?;
            std::fs::write(&png, crate::watermark::png()).ok()?;
            let below = (out.0 * 9 / 16) - at.y;
            let rect = crate::camera::Rect {
                x: at.x,
                y: out.1 - below,
                w: at.width,
                h: at.height,
            };
            Some((png, rect))
        })
        .flatten();
    let mark_input = 2 + usize::from(cam.is_some());
    let graph = portrait_filter(
        &geometry,
        cam.as_ref().map(|(_, c)| c),
        mark.as_ref()
            .map(|(_, rect)| MarkInput {
                input: mark_input,
                rect: *rect,
            })
            .as_ref(),
    );
    PortraitJob {
        game,
        game_seek_ms,
        cam: cam.map(|(path, c)| (path, c.timing.seek_s)),
        audio: std::path::PathBuf::from(&clip.path),
        mark: mark.map(|(png, _)| png),
        graph,
    }
}

/// Write a copy of a clip that comes in under a size.
///
/// The counterpart to everything else here: recording and trimming aim at a
/// quality and let the size follow, this aims at the size. It is what "will this
/// go through Discord" needs, and no amount of quality helps a file that is
/// refused at the door.
///
/// The original clip is not touched — this writes a second file wherever the
/// user points the save dialog. The core opens that dialog itself: a window
/// only suggests a name, so no script in it can choose where a file is written,
/// and whatever the user picks — a network share too — is fine. The name it
/// offers is built here too ([`manual_export_name`]). Returns the path
/// written, `None` when the user cancelled.
#[tauri::command]
pub async fn export_clip(
    window: tauri::WebviewWindow,
    app: tauri::AppHandle,
    id: String,
    target_bytes: u64,
    orientation: Option<crate::export::Orientation>,
    facecam: Option<crate::model::FacecamEdit>,
) -> Result<Option<String>> {
    blocking(move || -> Result<Option<String>> {
        let state = app.state::<AppState>();
        use tauri_plugin_dialog::DialogExt;
        let orientation = orientation.unwrap_or_default();

        let chosen = (|| -> Result<Option<std::path::PathBuf>> {
            let clip = with_library(&state, |lib| lib.get(&id).map_err(|e| e.to_string()))?
                .ok_or_else(|| "clip not found".to_string())?;
            refuse_still(&clip)?;
            let name = manual_export_name(
                &export_base(clip.title.as_deref(), &clip.path),
                target_bytes,
                orientation == crate::export::Orientation::Portrait,
            );
            // Off the main thread (an async command), which the dialog needs: it
            // is shown there, and this waits for the answer.
            let Some(picked) = app
                .dialog()
                .file()
                .set_parent(&window)
                .set_title("Save the export as")
                .set_file_name(name)
                .add_filter("Video", &["mp4"])
                .blocking_save_file()
            else {
                return Ok(None);
            };
            let picked = picked.into_path().map_err(|err| err.to_string())?;
            let output = export_target(&picked)?;
            // The dialog asked before replacing what was picked, not the name
            // with `.mp4` added.
            if output != picked && output.exists() {
                let name = output.file_name().unwrap_or_default().to_string_lossy();
                return Err(format!("\"{name}\" already exists — pick another name."));
            }
            Ok(Some(output))
        })()
        // Said here, once: the dialog only goes back to ready and relies on this
        // notice. Cancelling is no failure and says nothing.
        .inspect_err(|err| crate::notify(&app, "error", err.clone()))?;
        let Some(output) = chosen else {
            return Ok(None);
        };
        export_to(
            &state,
            &app,
            &id,
            target_bytes,
            &output,
            orientation,
            facecam.as_ref(),
            stems::LeaveOut::default(),
        )?;
        Ok(Some(output.to_string_lossy().to_string()))
    })
    .await
}

/// Shrink a clip into `output` and say how it went — the part of an export
/// that comes after the target is settled. Every failure is raised as a
/// notice here, once.
#[allow(clippy::too_many_arguments)]
fn export_to(
    state: &State<'_, AppState>,
    app: &tauri::AppHandle,
    id: &str,
    target_bytes: u64,
    output: &Path,
    orientation: crate::export::Orientation,
    cam: Option<&crate::model::FacecamEdit>,
    leave: stems::LeaveOut,
) -> Result<()> {
    // The target is settled: the window can show the copy being written.
    progress(app, id)(0.0);
    let shrunk = shrink(
        state,
        id,
        target_bytes,
        output,
        &progress(app, id),
        orientation,
        cam,
        leave,
    )
    .inspect_err(|err| crate::notify(app, "error", err.clone()))?;
    let written = shrunk.bytes;
    progress(app, id)(1.0);
    if shrunk.voice_or_music_kept {
        crate::notify(app, "error", VOICE_OR_MUSIC_KEPT);
    }
    let (size, asked) = (
        crate::export::megabytes(written),
        crate::export::megabytes(target_bytes),
    );
    if written > target_bytes && shrunk.too_long {
        // Said by the core: the console's "Export for Discord" and the Stream
        // Deck have no dialog that could have warned before.
        crate::notify(
            app,
            "error",
            format!("This clip is too long to fit in {asked} MB — the copy came out at {size} MB. Trim it, or pick a larger size."),
        );
    } else if written > target_bytes {
        // Not an error: the file is there and usually only just over. Saying so
        // beats letting it be refused somewhere else without explanation.
        crate::notify(
            app,
            "ok",
            format!("Exported at {size} MB — a little over the {asked} MB asked for."),
        );
    } else {
        crate::notify(app, "ok", format!("Exported · {size} MB"));
    }
    Ok(())
}

/// What ClippiBoy occupies: the clips themselves, and what grows out of sight
/// beside them — originals, individual tracks, thumbnails, the web views' cache.
///
/// The clips used to be left out, on the grounds that they lie plainly visible
/// in the user's own folder. But whoever opens "Storage" wants the whole of it,
/// and a total of 400 MB beside 11 GB of clips read as simply wrong.
///
/// The clips are counted file by file from the library rather than by walking
/// the clip folder: the folder can have changed, and older clips stay where
/// they were saved.
#[tauri::command]
pub async fn storage_usage(app: tauri::AppHandle) -> Result<StorageUsage> {
    blocking(move || -> Result<StorageUsage> {
        let state = app.state::<AppState>();
        let clips =
            with_library(&state, |lib| lib.list().map_err(|e| e.to_string())).unwrap_or_default();
        let clips_bytes = clips
            .iter()
            .filter_map(|clip| std::fs::metadata(&clip.path).ok())
            .map(|meta| meta.len())
            .sum();
        let local = app.path().app_local_data_dir().ok();
        // ffmpeg lives in the same folder as the web views' cache (`tools.rs`), but
        // unlike the cache it does not come and go — it gets a row of its own.
        let tools_bytes = local
            .as_ref()
            .map(|dir| dir_bytes(&dir.join("ffmpeg")))
            .unwrap_or(0);
        let cache_bytes = local
            .as_ref()
            .map(|dir| dir_bytes(dir))
            .unwrap_or(0)
            .saturating_sub(tools_bytes);
        // One store for both: a trimmed clip leaves its `video.mp4` there, a
        // screenshot its pictures. Only the first is what the row and "Clear all
        // trims" speak of.
        let store_bytes = dir_bytes(&edit::root());
        let originals_bytes = edit::trim_originals(&Default::default()).bytes;
        let facecam_bytes = facecam_store_bytes();
        let trash_bytes = with_library(&state, |lib| lib.trashed().map_err(|e| e.to_string()))
            .unwrap_or_default()
            .iter()
            .filter_map(|trashed| std::fs::metadata(&trashed.clip.path).ok())
            .map(|meta| meta.len())
            .sum();
        Ok(StorageUsage {
            clips_bytes,
            originals_bytes,
            facecam_bytes,
            shot_edits_bytes: store_bytes
                .saturating_sub(originals_bytes)
                .saturating_sub(facecam_bytes),
            tracks_bytes: dir_bytes(&crate::stems::root()),
            thumbs_bytes: dir_bytes(&crate::thumbs::dir()),
            cache_bytes,
            tools_bytes,
            trash_bytes,
        })
    })
    .await
}

/// What "Clear all trims" in the storage settings would free.
#[tauri::command]
pub async fn trim_originals(app: tauri::AppHandle) -> Result<TrimOriginals> {
    blocking(move || -> Result<TrimOriginals> {
        let state = app.state::<AppState>();
        Ok(edit::trim_originals(&originals_still_needed(&state)?))
    })
    .await
}

/// Throw away the untouched recording of every trimmed clip. The trims stay;
/// only undoing them is gone. Returns what was freed.
#[tauri::command]
pub async fn discard_all_originals(app: tauri::AppHandle) -> Result<TrimOriginals> {
    blocking(move || -> Result<TrimOriginals> {
        let state = app.state::<AppState>();
        let freed = edit::discard_all_originals(&originals_still_needed(&state)?);
        announce_change(&app);
        Ok(freed)
    })
    .await
}

/// The store folders of clips whose file is missing — a crash between moving
/// the original aside and putting the trimmed file in its place. There the
/// original is the only copy. Without the library there is no telling which
/// those are, so nothing is cleared at all.
fn originals_still_needed(
    state: &State<'_, AppState>,
) -> Result<std::collections::HashSet<String>> {
    let clips = with_library(state, |lib| lib.list().map_err(|e| e.to_string()))?;
    Ok(clips
        .iter()
        .filter(|clip| !clip.screenshot && !Path::new(&clip.path).is_file())
        .map(|clip| edit::folder_name(&clip.id))
        .collect())
}

/// Everything below a folder, in bytes. Missing folders count as nothing.
///
/// Hand-rolled rather than pulled in: the project carries no directory-walking
/// dependency. Recursive to any depth — the web views' cache runs to thousands
/// of files, which is why the storage page does not wait on this to show the
/// rest.
/// The clean pictures and cams of facecam clips.
fn facecam_store_bytes() -> u64 {
    std::fs::read_dir(edit::root())
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|dir| dir.join("facecam.json").exists())
                .map(|dir| dir_bytes(&dir))
                .sum()
        })
        .unwrap_or(0)
}

fn dir_bytes(root: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(meta) if meta.is_dir() => dir_bytes(&entry.path()),
            Ok(meta) => meta.len(),
            Err(_) => 0,
        })
        .sum()
}

/// Encoder and quality for a re-encode run, taken from the settings.
///
/// Quality, not bitrate: a cut at the front re-encodes from the original, and
/// aiming at the bitrate it was recorded with produced the same size at one
/// generation less quality. The same number the recording itself aims at.
fn encoder_for(state: &State<'_, AppState>) -> (crate::model::EncoderId, u32) {
    let recording = state.config_snapshot().recording;
    (encode::effective(recording.encoder), recording.quality)
}

/// Report progress to the UI. ffmpeg reports often enough that a bar moves
/// visibly.
fn progress<'a>(app: &'a tauri::AppHandle, id: &'a str) -> impl Fn(f32) + 'a {
    use tauri::Emitter;
    move |value| {
        let _ = app.emit(
            "clip-progress",
            crate::model::ClipProgress {
                clip_id: id.to_string(),
                progress: value,
            },
        );
    }
}

/// Write a run's result into the database and read the clip back. `undo`:
/// the run was "Undo trim", which put the untouched recording back.
/// Said when an edit, export or share waited five minutes for a clip's cam.
const CAM_ON_ITS_WAY: &str = "The cam is still being added to this clip — try again in a moment.";

fn store(
    state: &State<'_, AppState>,
    app: &tauri::AppHandle,
    applied: Result<(Clip, edit::Applied)>,
    tracks: Vec<TrackMix>,
    loaded: bool,
    undo: bool,
) -> Result<Clip> {
    let (clip, applied) = match applied {
        Ok(applied) => applied,
        Err(err) => {
            // The file is untouched. A clip that could not even be read (gone,
            // or a still) is answered without a notice, as it always was: the
            // editor shows that reason itself.
            if loaded {
                crate::notify(app, "error", err.clone());
            }
            return Err(err);
        }
    };
    let clip = &clip;

    // A save that asked for a camera: the row follows the file.
    if let Some(cam) = &applied.facecam {
        let _ = with_library(state, |lib| {
            lib.set_facecam(&clip.id, Some(cam))
                .map_err(|e| e.to_string())
        });
    } else if applied.composited {
        if let Some(cam) = clip.facecam.clone() {
            let ready = crate::model::ClipFacecam {
                state: crate::model::FacecamState::Ready,
                ..cam
            };
            let _ = with_library(state, |lib| {
                lib.set_facecam(&clip.id, Some(&ready))
                    .map_err(|e| e.to_string())
            });
        }
    }

    // Baked into the file, the levels start over from there.
    let tracks = if applied.mix_baked {
        tracks
            .into_iter()
            .map(|track| TrackMix {
                gain_db: 0.0,
                muted: false,
                ..track
            })
            .collect()
    } else {
        tracks
    };
    // The trim now sits in the file — what is stored here is the full range of
    // the new file. Where that sits in the original is recorded alongside.
    let edit = ClipEdit {
        start_ms: 0,
        end_ms: applied.duration_ms,
        tracks,
        baked: baked_after(applied.mix_baked, clip, undo),
    };
    let stored = with_library(state, |lib| {
        lib.set_edit(&clip.id, Some(&edit))
            .map_err(|e| e.to_string())?;
        lib.set_original(&clip.id, applied.original.as_ref())
            .map_err(|e| e.to_string())?;
        lib.set_file_state(&clip.id, applied.duration_ms, applied.size_bytes)
            .map_err(|e| e.to_string())?;
        lib.get(&clip.id)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "clip not found".to_string())
    });
    // The row describes the file now: an in-place cut's marker has done its
    // job. On a failed write it stays — `heal` below, or `repair` on the next
    // start, still needs it.
    if stored.is_ok() {
        edit::forget_in_place(&clip.id);
    }
    // The clip's Discord copies show what it was before. An undo puts back a
    // file with the original's old time, so the age check in
    // `export_for_discord` alone would let them through. The file is swapped
    // either way, so they go even if the record could not follow.
    remove_discord_copies(&discord_root(), &clip.id);
    let (stored, notice) = answer_after_swap(
        stored,
        || {
            // The file is the new one, the row may still describe the old:
            // left alone, the preview's tracks run off by the cut and the next
            // save cuts at the old offsets until a restart repairs it. So the
            // record is brought in line with the file now, as far as the
            // database lets it, and read again.
            edit::heal(&state.library, &clip.id, applied.original);
            with_library(state, |lib| lib.get(&clip.id).map_err(|e| e.to_string()))
                .ok()
                .flatten()
        },
        || Clip {
            duration_ms: applied.duration_ms,
            size_bytes: applied.size_bytes,
            edit: Some(edit.clone()),
            original: applied.original,
            original_available: edit::has_original(&clip.id),
            ..clip.clone()
        },
    );
    if let Some(notice) = notice {
        crate::notify(app, "error", notice);
    }
    announce_change(app);
    Ok(stored)
}

/// Is the mix baked into the file after a run? Once in the file, it stays
/// there: zero levels must not read as "as recorded" afterwards
/// (`edit::audio_untouched`). Only an undo takes it out — it renders the file
/// again from the untouched recording, so only what that run baked counts.
fn baked_after(mix_baked: bool, clip: &Clip, undo: bool) -> bool {
    mix_baked || (!undo && clip.edit.as_ref().is_some_and(|edit| edit.baked))
}

/// What a save answers once its file is swapped: always the clip, never an
/// error. The file *is* the edit now — answered with an error, the editor
/// would take the file for unchanged, keep the old selection over the cut
/// file, and the next save would cut it again.
///
/// When the record did not follow, the row is read again after `reread` has
/// repaired what it can (or, with the database gone, the clip as written is
/// made up from what is known), and the notice says so.
fn answer_after_swap(
    stored: Result<Clip>,
    reread: impl FnOnce() -> Option<Clip>,
    written: impl FnOnce() -> Clip,
) -> (Clip, Option<String>) {
    match stored {
        Ok(stored) => (stored, None),
        Err(err) => (
            reread().unwrap_or_else(written),
            Some(format!(
                "The clip was written, but its record could not be updated: {err}"
            )),
        ),
    }
}

/// Turn away everything that only a recording has.
///
/// Trimming, the individual tracks and the waveform all run through ffmpeg and
/// expect a stream with a duration. Without this the caller would get an ffmpeg
/// error nobody can do anything with, instead of the plain reason.
fn refuse_still(clip: &Clip) -> Result<()> {
    if clip.screenshot {
        return Err("A screenshot has no sound and no length.".into());
    }
    Ok(())
}

fn with_library<T>(state: &AppState, f: impl FnOnce(&Library) -> Result<T>) -> Result<T> {
    let guard = state.library.lock();
    match guard.as_ref() {
        Some(lib) => f(lib),
        None => Err("clip database is not available".into()),
    }
}

/// Throw the control port's token away and generate a new one.
///
/// For the moment somebody has handed the token on and wants it to stop working
/// — the port restarts, and the plugin on this machine picks the new one up out
/// of the handshake file by itself.
#[tauri::command]
pub fn regenerate_control_token(state: State<'_, AppState>, app: tauri::AppHandle) -> AppConfig {
    crate::control::restart(&app);
    state.config_snapshot()
}

/// Version from `tauri.conf.json` — the settings display it.
#[tauri::command]
pub fn app_version(app: tauri::AppHandle) -> String {
    app.package_info().version.to_string()
}

/// Look for an update. `None` means already up to date.
/// The player closed or moved on from a clip: a cam swap it held up by
/// keeping the file open goes ahead now (`composite::released`).
#[tauri::command]
pub fn player_released(id: String) {
    crate::composite::released(&id);
}

/// The update found by the hourly check, if any — asked for when the window
/// starts, because an event sent while it was hidden has nobody listening.
#[tauri::command]
pub fn pending_update(app: tauri::AppHandle) -> Option<crate::updater::UpdateInfo> {
    crate::updater::pending(&app)
}

#[tauri::command]
pub async fn check_update(app: tauri::AppHandle) -> Result<Option<crate::updater::UpdateInfo>> {
    crate::updater::check(&app).await
}

/// Install the update that was found. Quits the app and starts the installer.
#[tauri::command]
pub async fn install_update(app: tauri::AppHandle) -> Result<()> {
    crate::updater::install(&app).await
}

/// Where ffmpeg stands — asked for when the window starts, the changes come
/// as `ffmpeg-status`.
#[tauri::command]
pub fn ffmpeg_status() -> crate::tools::Status {
    crate::tools::status()
}

/// Try the ffmpeg download again right away instead of after the wait.
#[tauri::command]
pub fn retry_ffmpeg() {
    crate::tools::retry()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad_set(save_clip: &str, screenshot: &str) -> crate::model::PadBindings {
        crate::model::PadBindings {
            save_clip: save_clip.into(),
            screenshot: screenshot.into(),
            ..Default::default()
        }
    }

    /// Clashes are looked for inside one profile: the keyboard, All and each
    /// type never meet on one pad press.
    #[test]
    fn a_clash_is_only_one_within_a_profile() {
        let pads = crate::model::PadProfiles {
            all: pad_set("pad:view+a", "Pad:Guide"),
            xbox: Some(pad_set("Pad:Guide", "Hold:Pad:Guide")),
            ..Default::default()
        };
        let clean = clean_pad_profiles(pads).expect("no clash within a profile");
        // In the core's spelling.
        assert_eq!(clean.all.save_clip, "Pad:Back+South");
        assert_eq!(clean.xbox.as_ref().unwrap().screenshot, "Hold:Pad:Guide");

        let twice = crate::model::PadProfiles {
            all: pad_set("Pad:Guide", "Pad:Home"),
            ..Default::default()
        };
        assert!(clean_pad_profiles(twice).is_err());
        let in_a_type = crate::model::PadProfiles {
            nintendo: Some(pad_set("Pad:Misc", "Pad:Capture")),
            ..Default::default()
        };
        assert!(clean_pad_profiles(in_a_type).is_err());
    }

    #[test]
    fn a_profile_takes_controller_buttons_only() {
        let keys = crate::model::PadProfiles {
            all: pad_set("Ctrl+S", ""),
            ..Default::default()
        };
        assert!(clean_pad_profiles(keys).is_err());
        let mouse = crate::model::PadProfiles {
            playstation: Some(pad_set("", "Mouse5")),
            ..Default::default()
        };
        assert!(clean_pad_profiles(mouse).is_err());
    }

    /// The console is never throttled while hidden, so the core refuses as well
    /// as the page stopping.
    #[test]
    fn the_console_sees_the_cam_only_while_it_is_shown_and_out_of_recordings() {
        assert!(preview_allowed("console", true, true, true, false).is_ok());
        assert!(preview_allowed("console", false, true, true, false).is_err());
        assert!(preview_allowed("console", true, false, true, false).is_err());
        assert!(preview_allowed("console", true, true, false, false).is_err());
        assert!(preview_allowed("console", true, true, true, true).is_err());
        assert!(preview_allowed("main", false, true, false, true).is_ok());
        assert!(preview_allowed("main", true, false, true, false).is_err());
        assert!(preview_allowed("overlay", true, true, true, false).is_err());
    }

    /// "Undo trim" renders the file again from the untouched recording, so a
    /// mix baked into the trimmed file is no longer in it. Left set, the clip
    /// counted as changed for good and a friend send kept its tracks home.
    #[test]
    fn undoing_the_trim_takes_the_baked_mix_out_again() {
        let baked = Clip {
            edit: Some(ClipEdit {
                start_ms: 0,
                end_ms: 1_000,
                tracks: Vec::new(),
                baked: true,
            }),
            ..saved_clip("baked-undo", 1_000)
        };
        assert!(
            !baked_after(false, &baked, true),
            "an undo kept the old bake"
        );
        assert!(
            baked_after(true, &baked, true),
            "a mix baked by the undo itself was lost"
        );
        assert!(baked_after(false, &baked, false), "a cut forgot the bake");
        assert!(!baked_after(false, &saved_clip("plain", 1_000), false));
    }

    /// Facecam #6: the 9:16 export takes the cam the preview shows.
    #[test]
    fn a_portrait_export_lays_the_unsaved_cam_out() {
        use crate::model::{CamLayout, ClipFacecam, FacecamEdit, FacecamState};
        let saved = CamLayout::default();
        let clip = Clip {
            facecam: Some(ClipFacecam {
                layout: saved,
                portrait: Default::default(),
                delay_ms: 0,
                state: FacecamState::Ready,
            }),
            ..saved_clip("cam-draft", 1_000)
        };
        let moved = CamLayout {
            x: 0.1,
            visible: false,
            ..saved
        };
        let draft = FacecamEdit {
            layout: moved,
            delay_ms: -120,
        };
        let row = with_cam_draft(&clip, Some(&draft)).facecam.unwrap();
        assert_eq!((row.layout, row.delay_ms), (moved, -120));
        assert_eq!(row.state, FacecamState::Ready);
        let row = with_cam_draft(&clip, None).facecam.unwrap();
        assert_eq!((row.layout, row.delay_ms), (saved, 0));
        assert!(
            with_cam_draft(&saved_clip("no-cam", 1_000), Some(&draft))
                .facecam
                .is_none(),
            "no cam to move"
        );
    }

    fn saved_clip(id: &str, duration_ms: u64) -> Clip {
        Clip {
            id: id.into(),
            path: "C:/clips/x.mp4".into(),
            created_at: 0,
            duration_ms,
            game: None,
            width: 1920,
            height: 1080,
            size_bytes: 1,
            thumb_path: None,
            title: None,
            description: None,
            edit: None,
            original: None,
            original_available: false,
            facecam: None,
            favorite: false,
            screenshot: false,
            recording: false,
            tags: Vec::new(),
            markers: Vec::new(),
            unseen: false,
            received: None,
            reactions: Vec::new(),
        }
    }

    #[test]
    fn a_stored_save_answers_with_its_row_and_no_notice() {
        let (clip, notice) = answer_after_swap(
            Ok(saved_clip("stored", 20_000)),
            || panic!("nothing to repair"),
            || panic!("nothing to make up"),
        );
        assert_eq!(clip.duration_ms, 20_000);
        assert!(notice.is_none());
    }

    /// The file is swapped, so the editor must hear "done" — an error would
    /// keep the old selection over the cut file.
    #[test]
    fn a_save_whose_record_failed_still_answers_with_the_clip() {
        let (clip, notice) = answer_after_swap(
            Err("disk I/O error".into()),
            || Some(saved_clip("healed", 20_000)),
            || panic!("the row could be read"),
        );
        assert_eq!(clip.id, "healed");
        assert_eq!(
            notice.as_deref(),
            Some("The clip was written, but its record could not be updated: disk I/O error")
        );

        let (clip, notice) = answer_after_swap(
            Err("database is locked".into()),
            || None,
            || saved_clip("as-written", 20_000),
        );
        assert_eq!(clip.id, "as-written", "no row to read: the clip as written");
        assert!(notice.is_some());
    }

    #[test]
    fn an_export_goes_to_an_mp4_outside_clippiboys_data() {
        let local = if cfg!(windows) {
            r"C:\Users\me\Videos\clip.mp4"
        } else {
            "/home/me/clip.mp4"
        };
        let target = |path: &str| export_target(Path::new(path));
        assert_eq!(target(local).unwrap(), Path::new(local));
        assert!(target("clip.mp4").is_err(), "relative");
        if cfg!(windows) {
            // Picked in the core's own dialog, so a share is the user's choice.
            assert_eq!(
                target(r"\\server\share\clip.mp4").unwrap(),
                Path::new(r"\\server\share\clip.mp4"),
                "UNC"
            );
        }
        assert!(
            target(&local.replace(".mp4", ".exe")).is_err(),
            "another extension"
        );
        let upper = local.replace(".mp4", ".MP4");
        assert_eq!(
            target(&upper).unwrap(),
            Path::new(&upper),
            "the extension in any case"
        );
        assert_eq!(
            target(&local.replace(".mp4", "")).unwrap(),
            Path::new(local),
            "no extension gets one"
        );
        let own = crate::config::data_dir()
            .join("originals")
            .join("x")
            .join("video.mp4");
        assert!(
            target(&own.to_string_lossy()).is_err(),
            "ClippiBoy's own data"
        );
        let shouted = own.to_string_lossy().to_uppercase().replace(".MP4", ".mp4");
        assert!(
            target(&shouted).is_err(),
            "ClippiBoy's own data in another case"
        );
        let around = crate::config::data_dir()
            .join("..")
            .join(crate::config::data_dir().file_name().unwrap())
            .join("video.mp4");
        assert!(
            target(&around.to_string_lossy()).is_err(),
            "a way round through .."
        );
    }

    #[test]
    fn the_export_name_keeps_the_title_as_written() {
        let name = |title: &str| {
            manual_export_name(
                &export_base(Some(title), "C:/c/clip_1.mp4"),
                19 << 20,
                false,
            )
        };
        assert_eq!(name("clutch vs. bots"), "clutch vs. bots - 19 MB.mp4");
        assert_eq!(name("Ace / 1v5"), "Ace - 1v5 - 19 MB.mp4");
        assert_eq!(name(r"C:\Windows\evil"), "C-Windows-evil - 19 MB.mp4");
        assert_eq!(name("../../up/there"), "..-..-up-there - 19 MB.mp4");
        assert_eq!(name("what?<>|*\""), "what - 19 MB.mp4");
        // Nothing usable left: the file's own name.
        assert_eq!(name("???"), "clip_1 - 19 MB.mp4");
        assert_eq!(name("  "), "clip_1 - 19 MB.mp4");
        assert_eq!(
            manual_export_name(
                &export_base(None, r"D:\Clips\Valorant 1.2.mp4"),
                9_437_184 + 314_573,
                true
            ),
            "Valorant 1.2 - 9.3 MB, 9x16.mp4"
        );
        let long = export_base(Some(&"a".repeat(500)), "x.mp4");
        assert_eq!(long.chars().count(), 100);
    }

    #[test]
    fn an_export_is_written_beside_its_target_under_a_name_of_its_own() {
        let target = Path::new("dir").join("Valorant (10 MB).mp4");
        let part = export_part(&target);
        assert_eq!(part.parent(), target.parent());
        assert_eq!(
            part.file_name().unwrap().to_string_lossy(),
            format!(
                "Valorant (10 MB).{}.clippiboy-export.mp4",
                std::process::id()
            )
        );
        assert!(crate::sweep::is_scratch_name(
            &part.file_name().unwrap().to_string_lossy()
        ));
    }

    #[test]
    fn a_discord_size_from_the_window_is_kept_in_range() {
        assert_eq!(discord_megabytes(19), 19);
        assert_eq!(discord_megabytes(0), 1);
        assert_eq!(discord_megabytes(u64::MAX), MAX_DISCORD_MB);
        assert_eq!(
            megabytes_in_bytes(discord_megabytes(u64::MAX)),
            MAX_DISCORD_MB * 1024 * 1024
        );
        assert_eq!(megabytes_in_bytes(10), 10 * 1024 * 1024);
        assert_eq!(
            megabytes_in_bytes(u64::MAX),
            u64::MAX,
            "no wrap round to a small limit"
        );
    }

    #[test]
    fn a_discord_copy_lives_in_its_clips_folder_of_copies() {
        let root = Path::new("data").join("discord");
        let id = "1b4e28ba-2fa1-11d2-883f-0016d3cca427";
        let folder = root.join("1b4e28ba_2fa1_11d2_883f_0016d3cca427");
        assert_eq!(discord_dir(&root, id), folder);
        assert_eq!(
            discord_copy(&root, id, "Valorant_2026-10-22_12-00-00-123", 10, &[]),
            folder.join("Valorant_2026-10-22_12-00-00-123 (10 MB).mp4"),
            "the name the friend sees in Discord"
        );
        let dropped = ["discord".to_string()];
        let folder_without = stems::copies_folder(&dropped).unwrap();
        assert_eq!(
            discord_copy(&root, id, "Valorant", 19, &dropped),
            folder.join(folder_without).join("Valorant (19 MB).mp4"),
            "the same name, kept apart from the copies with the voices"
        );
        assert!(discord_dir(&root, "../../up").starts_with(&root));
        assert!(discord_root().starts_with(crate::config::data_dir()));
    }

    /// Many deletes at once of files with one name: each keeps a name of its
    /// own in the trash, none replaces another.
    #[test]
    fn files_of_one_name_deleted_at_once_all_keep_their_place_in_the_trash() {
        let dir = std::env::temp_dir().join(format!("clippiboy-trash-{}", uuid::Uuid::new_v4()));
        let trash = dir.join(crate::trash::DIR);
        std::fs::create_dir_all(&trash).unwrap();
        let sources: Vec<PathBuf> = (0..8)
            .map(|n| {
                let folder = dir.join(format!("game-{n}"));
                std::fs::create_dir_all(&folder).unwrap();
                let file = folder.join("Clip.mp4");
                std::fs::write(&file, n.to_string()).unwrap();
                file
            })
            .collect();
        let moved: Vec<PathBuf> = std::thread::scope(|scope| {
            let runs: Vec<_> = sources
                .iter()
                .map(|from| scope.spawn(|| move_to_trash_patiently(from, &trash, 3).unwrap()))
                .collect();
            runs.into_iter().map(|run| run.join().unwrap()).collect()
        });
        let mut contents: Vec<String> = moved
            .iter()
            .map(|file| std::fs::read_to_string(file).unwrap())
            .collect();
        contents.sort();
        assert_eq!(contents, (0..8).map(|n| n.to_string()).collect::<Vec<_>>());
        assert_eq!(std::fs::read_dir(&trash).unwrap().count(), 8);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_cleanup_takes_the_clips_copies_and_leaves_files_beside_the_clip_alone() {
        let dir = std::env::temp_dir().join(format!("clippiboy-discord-{}", uuid::Uuid::new_v4()));
        let root = dir.join("discord");
        let clips = dir.join("clips");
        std::fs::create_dir_all(&clips).unwrap();
        let (id, other) = ("clip-1", "clip-2");
        let copy = discord_copy(&root, id, "Valorant", 10, &[]);
        let kept = discord_copy(&root, other, "Valorant", 10, &[]);
        for file in [&copy, &kept] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b"x").unwrap();
        }
        let beside = clips.join("Valorant (10 MB).mp4");
        std::fs::write(clips.join("Valorant.mp4"), b"x").unwrap();
        std::fs::write(&beside, b"x").unwrap();

        remove_discord_copies(&root, id);
        assert!(
            !discord_dir(&root, id).exists(),
            "the clip's copies are gone"
        );
        assert!(kept.is_file(), "another clip's copies stay");
        assert!(beside.is_file(), "a file of the user's beside the clip");
        remove_discord_copies(&root, id);
        remove_discord_copies(&root, "");
        assert!(kept.is_file(), "an empty id is not the whole folder");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_manual_export_is_never_named_like_a_discord_copy() {
        let stem = "Valorant_2026-10-22_12-00-00-123";
        let name = manual_export_name(stem, 10 << 20, false);
        assert_eq!(name, "Valorant_2026-10-22_12-00-00-123 - 10 MB.mp4");
        assert_ne!(
            Some(name.as_str()),
            discord_copy(Path::new("d"), "id", stem, 10, &[])
                .file_name()
                .and_then(|n| n.to_str())
        );
    }

    fn usable_clip_dir(dir: &str) -> bool {
        form_allowed(Path::new(dir))
    }

    #[cfg(windows)]
    fn guard() -> ClipDirGuard {
        ClipDirGuard {
            kept_out: vec![
                PathBuf::from(r"C:\Users\me"),
                PathBuf::from(r"C:\Users\me\AppData\Roaming\ClippiBoy"),
            ],
            fenced: vec![
                PathBuf::from(r"C:\Users\me\AppData\Roaming\ClippiBoy"),
                PathBuf::from(r"C:\Windows"),
            ],
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_share_or_a_raw_device_path_is_no_clip_folder() {
        for dir in [
            r"\\server\share\clips",
            r"\\server\share",
            "//server/share/clips",
            r"\/server\share\clips",
            r"\\?\C:\clips",
            r"\\?\UNC\server\share\clips",
            r"\\.\C:\clips",
            r"\\.\PhysicalDrive0\clips",
            r"\??\C:\clips",
            r"\clips",
            r"C:clips",
        ] {
            assert!(!form_allowed(Path::new(dir)), "{dir}");
        }
        assert!(form_allowed(Path::new(r"D:\clips")));
        assert!(
            form_allowed(Path::new(r"Z:\Clips")),
            "a mapped drive is the user's choice"
        );
    }

    /// A mapped drive resolves to its share: that form is refused only as
    /// picked, the resolved one is checked for what it lies in.
    #[cfg(windows)]
    #[test]
    fn a_mapped_drive_resolved_to_its_share_still_counts() {
        for resolved in [r"\\?\UNC\nas\share\Clips", r"\\nas\share\Clips"] {
            let resolved = Path::new(resolved);
            assert!(crate::grantable_dir(resolved), "{}", resolved.display());
            assert!(clear_of(resolved, &guard()), "{}", resolved.display());
        }
        assert!(!form_allowed(Path::new(r"\\nas\share")));
        assert!(!form_allowed(Path::new(r"\\nas\share\Clips")));
        // A junction onto the profile is caught by what it resolves to.
        assert!(!clear_of(Path::new(r"C:\Users\me"), &guard()));
    }

    #[cfg(windows)]
    #[test]
    fn the_profile_the_data_folder_and_windows_are_no_clip_folder() {
        for dir in [
            r"C:\Users\me",
            r"c:\users\ME\",
            r"C:\Users",
            r"C:\Users\me\AppData",
            r"C:\Users\me\AppData\Roaming",
            r"C:\Users\me\AppData\Roaming\ClippiBoy",
            r"C:\Users\me\AppData\Roaming\clippiboy\discord",
            r"C:\Windows",
            r"c:\windows\System32\clips",
        ] {
            assert!(!clear_of(Path::new(dir), &guard()), "{dir}");
        }
        for dir in [
            r"C:\Users\me\Videos\ClippiBoy",
            r"C:\Users\me\Desktop",
            r"C:\Users\me2\clips",
            r"C:\Users\me\AppData\Roaming\ClippiBoy2",
            r"C:\WindowsClips",
            r"D:\Windows",
        ] {
            assert!(clear_of(Path::new(dir), &guard()), "{dir}");
        }
    }

    #[test]
    fn a_whole_drive_is_no_clip_folder() {
        let (root, folder) = if cfg!(windows) {
            (r"C:\", r"C:\Videos\ClippiBoy")
        } else {
            ("/", "/home/me/clips")
        };
        assert!(usable_clip_dir(folder));
        assert!(!usable_clip_dir(root));
        assert!(!usable_clip_dir(""));
        assert!(!usable_clip_dir("clips"));
        let climbs: &[&str] = if cfg!(windows) {
            &[r"C:\..", r"D:\x\..\.."]
        } else {
            &["/home/..", "/home/x/../.."]
        };
        for dir in climbs {
            assert!(!usable_clip_dir(dir), "{dir}");
        }
    }

    #[test]
    fn a_way_up_out_of_the_clip_folder_is_no_clip_folder() {
        let dirs: &[&str] = if cfg!(windows) {
            &[
                r"D:\clips\..",
                r"D:\clips\.\..",
                r"D:\clips\sub\..\..",
                r"\\server\share\a\..",
            ]
        } else {
            &[
                "/home/me/clips/..",
                "/home/me/clips/./..",
                "/home/me/clips/sub/../..",
            ]
        };
        for dir in dirs {
            assert!(!usable_clip_dir(dir), "{dir}");
        }
        assert!(usable_clip_dir(if cfg!(windows) {
            r"D:\clips"
        } else {
            "/home/me/clips"
        }));
    }

    #[test]
    fn ui_error_text_is_cut() {
        let long = "é".repeat(UI_ERROR_MAX_CHARS * 3);
        assert_eq!(clip_ui_error(&long).chars().count(), UI_ERROR_MAX_CHARS);
        assert_eq!(clip_ui_error("short"), "short");
    }
}
