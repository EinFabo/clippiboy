pub mod appicon;
pub mod audio;
pub mod bindings;
pub mod buffer;
pub mod camera;
pub mod camtrack;
pub mod capture;
pub mod child;
pub mod cleanup;
pub mod clipboard;
pub mod clips;
pub mod commands;
pub mod composite;
pub mod config;
pub mod console;
pub mod consolenav;
pub mod control;
pub mod convert;
pub mod disk;
pub mod edit;
pub mod encode;
pub mod export;
pub mod facecam;
pub mod filing;
pub mod focus;
pub mod friends;
pub mod game;
pub mod gpu;
#[cfg(test)]
mod grants;
pub mod health;
pub mod inputpoll;
pub mod intro;
pub mod links;
pub mod logging;
pub mod markers;
pub mod memory;
pub mod mft;
pub mod model;
pub mod muxer;
pub mod outbox;
pub mod overlay;
pub mod peers;
pub mod pipeline;
pub mod presence;
pub mod preview;
pub mod reactions;
pub mod reccam;
pub mod recorder;
pub mod room;
pub mod sdl;
pub mod secret;
pub mod share;
pub mod shot;
pub mod shotfit;
pub mod sounds;
pub mod state;
pub mod stems;
pub mod stills;
pub mod streamer;
pub mod sweep;
pub mod telemetry;
pub mod thumbs;
pub mod tint;
pub mod tools;
pub mod trash;
pub mod tray;
pub mod ts;
pub mod updater;
pub mod vcam;
pub mod watermark;
pub mod webhook;
pub mod wgc;
#[cfg(windows)]
pub mod winutil;

use std::time::Duration;

use tauri::{Emitter, Manager};

use model::SoundKind;
use overlay::{Banner, BannerEvent};
use state::AppState;

/// Message to the UI (toast).
#[derive(Clone, serde::Serialize)]
struct Notice {
    kind: &'static str,
    message: String,
}

pub fn notify(app: &tauri::AppHandle, kind: &'static str, message: impl Into<String>) {
    let _ = app.emit(
        "notice",
        Notice {
            kind,
            message: message.into(),
        },
    );
}

/// Friends in the same game right now go onto a clip just saved as tags
/// ("with Luca"), so the tag filter finds who was in it later. Before
/// `clip-saved` goes out, so the page gets the tags with the clip.
///
/// A recording already carries the friends from its start in `clip.tags`. It
/// can run for an hour: whoever was there at the start and has gone by the end
/// belongs on it as much as whoever is there at the end.
fn tag_friends(app: &tauri::AppHandle, state: &AppState, clip: &mut model::Clip) {
    let now = match clip.game.as_deref() {
        Some(game) if state.config_snapshot().friends.tag_friends => friends::playing(app, game),
        _ => Vec::new(),
    };
    store_tags(state, clip, now);
}

/// Write the clip's tags plus a friend tag for each of `names` to the library.
/// The clip's own tags go too: those a recording brings are not stored yet.
fn store_tags(state: &AppState, clip: &mut model::Clip, names: Vec<String>) {
    if clip.tags.is_empty() && names.is_empty() {
        return;
    }
    let mut tags = clip.tags.clone();
    tags.extend(names.iter().map(|name| clips::friend_tag(name)));
    let tags = clips::clean_tags(&tags);
    if let Some(library) = state.library.lock().as_ref() {
        if let Err(err) = library.set_tags(&clip.id, &tags) {
            log::warn!("could not tag the clip with friends: {err}");
            return;
        }
    }
    clip.tags = tags;
}

/// Save a clip and report the result — shared by hotkey, tray and button so all
/// three routes behave identically.
///
/// `seconds` is `None` for the configured clip length; a Stream Deck key can
/// carry a length of its own.
/// Phase one of the facecam: the cam cut by the clip's window into the clip's
/// store. A cam that cannot be written costs the cam, never the clip.
fn save_cam(app: &tauri::AppHandle, state: &AppState, clip: &mut model::Clip, cam: state::CamSave) {
    let Some(out) = state
        .camera
        .cut(&cam.window, std::time::Duration::from_millis(500))
    else {
        log::info!(
            "no cam for clip {}: the cam had no picture in its window",
            clip.id
        );
        return;
    };
    match facecam::write_phase_one(&clip.id, &out, cam.window.length_us, cam.game_gop) {
        Ok(facts) => {
            let config = state.config_snapshot();
            let layout = config.facecam.layout;
            let facecam = model::ClipFacecam {
                layout,
                portrait: config.facecam.portrait,
                delay_ms: facecam::saved_delay_ms(config.facecam.delay_ms, facts.clock),
                state: if layout.visible {
                    model::FacecamState::Pending
                } else {
                    model::FacecamState::Ready
                },
            };
            log::info!(
                "cam for clip {}: {} frames, offset {} µs, clock {:?}",
                clip.id,
                facts.frames,
                facts.cam_offset_us,
                facts.clock
            );
            if let Some(library) = state.library.lock().as_ref() {
                if let Err(err) = library.set_facecam(&clip.id, Some(&facecam)) {
                    log::error!("could not note the clip's cam: {err}");
                }
            }
            let pending = facecam.state == model::FacecamState::Pending;
            clip.facecam = Some(facecam);
            let _ = app.emit("clips-changed", ());
            if pending {
                composite::enqueue(&clip.id);
            }
        }
        Err(err) => log::warn!("cam for clip {} not written: {err}", clip.id),
    }
}

pub fn save_clip_and_notify(
    app: &tauri::AppHandle,
    seconds: Option<u32>,
) -> Result<model::Clip, String> {
    save_cut_and_notify(app, state::Cut::Last(seconds))
}

/// [`save_clip_and_notify`] for any cut — the console's range around a
/// marker comes through here, with the same banner, sound and filing.
pub fn save_cut_and_notify(app: &tauri::AppHandle, cut: state::Cut) -> Result<model::Clip, String> {
    let state = app.state::<AppState>();

    // Debounce before anything happens: if a save is already running, the key
    // press is the user's impatience and not a second clip.
    let Some(_saving) = state.begin_save() else {
        log::info!("a clip is already being written — key press ignored");
        return Err("A clip is already being saved.".into());
    };
    // Checked after the save is registered: Quit sets the flag first and then
    // looks for a save, so one of the two always sees the other.
    if state.quitting.load(std::sync::atomic::Ordering::SeqCst) {
        return Err("ClippiBoy is quitting.".into());
    }

    // Give feedback right away. Sealing and muxing take several seconds
    // depending on bitrate and buffer length; without a sign in the UI you press
    // a second and a third time in that window.
    overlay::show(app, Banner::new(BannerEvent::ClipSaving, "Saving clip…"));

    let asked_at = std::time::Instant::now();
    let mut outcome = state.save_cut(cut);
    if let Err(err) = &outcome {
        if room::out_of_space(err) && make_room_for_save(app, &state, cut_length(&state, cut)) {
            log::info!("saving once more after clearing Recently deleted");
            outcome = state.save_cut(match cut {
                // The moment asked for began before the clearing: the clip
                // reaches back to it, and takes the seconds since on top.
                state::Cut::Last(seconds) => {
                    let late = asked_at.elapsed().as_secs() as u32 + 1;
                    state::Cut::Last(Some(save_length(&state, seconds) + late))
                }
                // A range stays where it was picked.
                range => range,
            });
        }
    }
    match outcome {
        Ok((mut clip, cam)) => {
            let seconds = clip.duration_ms / 1000;
            if let Some(library) = state.library.lock().as_ref() {
                if let Err(err) = library.insert(&clip) {
                    log::error!("could not index the clip: {err}");
                }
            }
            tag_friends(app, &state, &mut clip);
            let _ = app.emit("clip-saved", clip.clone());
            notify(app, "ok", format!("Clip saved · {seconds} s"));
            sounds::play(app, SoundKind::ClipSaved);
            telemetry::clip();
            overlay::show(
                app,
                Banner::new(BannerEvent::ClipSaved, "Clip saved")
                    .in_game(clip.game.clone(), format::length(clip.duration_ms))
                    .seconds(seconds as u32)
                    .thumb(clip.thumb_path.clone()),
            );
            // The cam after everything the user waits for: the banner came as
            // fast as without it. Still inside `begin_save`.
            if let Some(cam) = cam {
                save_cam(app, &state, &mut clip, cam);
            }
            webhook::clip_saved(app, &clip);
            Ok(clip)
        }
        Err(err) => {
            let err = room::explain(&err, &state.config_snapshot().clip_dir);
            notify(app, "error", err.clone());
            sounds::play(app, SoundKind::Error);
            overlay::show(
                app,
                Banner::new(BannerEvent::ClipFailed, "Clip failed").detail(err.as_str()),
            );
            Err(err)
        }
    }
}

/// The length a save of `seconds` writes (`None`: the configured one), as
/// `AppState::save_clip` works it out.
fn save_length(state: &AppState, seconds: Option<u32>) -> u32 {
    let buffer = state.config_snapshot().buffer;
    seconds
        .map(|asked| asked.min(buffer.seconds))
        .unwrap_or_else(|| config::effective_clip_seconds(&buffer))
        .max(1)
}

/// The seconds a cut writes.
fn cut_length(state: &AppState, cut: state::Cut) -> u32 {
    match cut {
        state::Cut::Last(seconds) => save_length(state, seconds),
        state::Cut::Range {
            from_100ns,
            to_100ns,
        } => ((to_100ns - from_100ns).max(0) / markers::SECOND_100NS) as u32 + 1,
    }
}

/// A save ran out of room: clear the oldest of Recently deleted until it has
/// its room (`room::to_clear`) — never a favourite, never anything that is not
/// in Recently deleted. Whether anything went; the caller saves once more then.
fn make_room_for_save(app: &tauri::AppHandle, state: &AppState, seconds: u32) -> bool {
    let config = state.config_snapshot();
    // Rough: quality mode ignores the bitrate, so this is the bitrate-mode size.
    let clip = room::clip_bytes(config.recording.bitrate_kbps, seconds);
    // Read now, not the ten-second reading: this thread may wait on the drive.
    let free = disk::free_bytes(std::path::Path::new(&config.clip_dir)).unwrap_or(0);
    let cleared = commands::clear_for_room(app, &config.clip_dir, room::to_free(free, clip));
    if cleared == 0 {
        log::warn!(
            "the clip drive is full, and Recently deleted holds nothing that would make room"
        );
        return false;
    }
    refresh_free_bytes(state);
    notify(
        app,
        "ok",
        if cleared == 1 {
            "Cleared 1 clip from Recently deleted to make room".to_string()
        } else {
            format!("Cleared {cleared} clips from Recently deleted to make room")
        },
    );
    true
}

/// How long Quit and the update restart wait for a running save or edit.
const QUIT_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Wait, on the calling thread, until no clip is being saved and no edit
/// rendered — at most [`QUIT_WAIT`]. Cut off half way, the clip the user asked
/// for would be lost and its scratch files left for the next start.
pub fn wait_for_saves(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    // The start-up passes over the library stop after the clip they are on.
    clips::STOP_PASSES.store(true, std::sync::atomic::Ordering::SeqCst);
    let busy = || {
        state.is_saving()
            || edit::is_busy()
            || clips::PASSES_RUNNING.load(std::sync::atomic::Ordering::SeqCst)
    };
    if !busy() {
        return;
    }
    if state.is_saving() || edit::is_busy() {
        overlay::show(
            app,
            Banner::new(BannerEvent::ClipFinishing, "Finishing the clip…")
                .detail("ClippiBoy quits once it is saved"),
        );
    } else {
        overlay::show(
            app,
            Banner::new(BannerEvent::UpkeepFinishing, "Finishing library upkeep…")
                .detail("ClippiBoy quits in a moment"),
        );
    }
    if !state::wait_until_idle(busy, QUIT_WAIT, std::time::Duration::from_millis(100)) {
        log::warn!(
            "still saving after {} s — quitting anyway",
            QUIT_WAIT.as_secs()
        );
    }
    // An edit has no banner of its own to take over from this one, and an
    // update that then does not start leaves the app running.
    overlay::end_if(app, |event| {
        matches!(
            event,
            BannerEvent::ClipFinishing | BannerEvent::UpkeepFinishing
        )
    });
}

/// Quit, from the tray: no new save starts from here on, one that is running
/// is waited for, then the recording is closed (the next start finishes it)
/// and the app ends.
pub fn quit(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    // A second click while the first one waits changes nothing.
    if state
        .quitting
        .swap(true, std::sync::atomic::Ordering::SeqCst)
    {
        return;
    }
    // Still on the main thread, where the tray handler runs.
    console::close(app);
    let app = app.clone();
    std::thread::spawn(move || {
        wait_for_saves(&app);
        let state = app.state::<AppState>();
        state.abandon_recording();
        state.stop_pipeline();
        state.stop_cam_for_exit();
        app.exit(0);
    });
}

/// "Mark moment": keep a marker in the buffer, and say so quietly — a small
/// banner, no sound: the game goes on, the cut comes later in the console.
///
/// The marker's number among those standing, or why none was set — the
/// Stream Deck key shows either; the hotkey ignores it.
pub fn mark_moment_and_notify(app: &tauri::AppHandle) -> Result<usize, String> {
    let state = app.state::<AppState>();
    match state.mark_moment() {
        Ok(number) => {
            log::info!("marker {number} set");
            let config = state.config_snapshot();
            let console = config.console_hotkey_spoken();
            let detail = if config.console_enabled && !console.is_empty() {
                format!("Marker {number} · {console} to cut")
            } else {
                format!("Marker {number}")
            };
            overlay::show(
                app,
                Banner::new(BannerEvent::MomentMarked, "Moment marked").detail(detail),
            );
            let _ = app.emit("markers-changed", ());
            Ok(number)
        }
        Err(err) => {
            notify(app, "error", err.clone());
            overlay::show(
                app,
                Banner::new(BannerEvent::MarkerFailed, "No marker set").detail(err.as_str()),
            );
            Err(err)
        }
    }
}

/// Take a screenshot and report the result.
///
/// The same shape as `save_clip_and_notify`, and deliberately over the same
/// `clip-saved` event: for the gallery a screenshot is a clip like any other,
/// only one without a duration. A second channel would buy nothing.
///
pub fn take_screenshot_and_notify(app: &tauri::AppHandle) -> Result<model::Clip, String> {
    let state = app.state::<AppState>();

    // Say so right away. Usually the picture is there before you have read this
    // — but Windows.Graphics.Capture only delivers when something is redrawn,
    // and in front of a still screen the wait runs into seconds. Then this is
    // the difference between "it is working" and "nothing happened".
    //
    // It does not end up in the picture: the overlay window is content
    // protected, so the capture never sees it (see `overlay::create`).
    overlay::show(
        app,
        Banner::new(BannerEvent::ShotTaking, "Taking screenshot…"),
    );

    match state.take_screenshot() {
        Ok(mut clip) => {
            if let Some(library) = state.library.lock().as_ref() {
                if let Err(err) = library.insert(&clip) {
                    log::error!("could not index the screenshot: {err}");
                }
            }
            tag_friends(app, &state, &mut clip);
            let _ = app.emit("clip-saved", clip.clone());
            notify(app, "ok", "Screenshot saved".to_string());
            sounds::play(app, SoundKind::Screenshot);
            telemetry::shot();
            overlay::show(
                app,
                Banner::new(BannerEvent::ShotSaved, "Screenshot saved")
                    .in_game(clip.game.clone(), format!("{}×{}", clip.width, clip.height))
                    .thumb(clip.thumb_path.clone()),
            );
            webhook::clip_saved(app, &clip);
            Ok(clip)
        }
        Err(err) => {
            let err = room::explain(&err, &state.config_snapshot().clip_dir);
            notify(app, "error", err.clone());
            sounds::play(app, SoundKind::Error);
            overlay::show(
                app,
                Banner::new(BannerEvent::ShotFailed, "Screenshot failed").detail(err.as_str()),
            );
            Err(err)
        }
    }
}

/// Start or stop a recording and report the result — hotkey, tray, button and
/// Stream Deck all come through here.
pub fn toggle_recording_and_notify(app: &tauri::AppHandle) {
    if app.state::<AppState>().recording_or_closing() {
        let _ = stop_recording_and_notify(app);
    } else {
        start_recording_and_notify(app);
    }
}

pub fn start_recording_and_notify(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    match state.start_recording(&|game| friends::playing(app, game)) {
        Ok(()) => {
            overlay::set_recording(app, true);
            notify(app, "ok", "Recording started");
            sounds::play(app, SoundKind::RecordingStarted);
            // Own statement, so the guard is gone before `overlay::show` waits
            // on the main thread, which may itself want `current_game`.
            let game = state.current_game.lock().clone();
            let mut banner = Banner::new(BannerEvent::RecordingStarted, "Recording");
            if let Some(game) = game {
                banner = banner.detail(game.as_str()).game(Some(game));
            }
            overlay::show(app, banner);
            report_audio_trouble(app);
        }
        Err(err) => {
            let err = room::explain(&err, &state.config_snapshot().clip_dir);
            notify(app, "error", err.clone());
            sounds::play(app, SoundKind::Error);
            overlay::show(
                app,
                Banner::new(BannerEvent::RecordingWontStart, "Recording will not start")
                    .detail(err),
            );
        }
    }
}

/// Stop the recording and write it out. Encoding an hour of audio takes a
/// while — call it off the hotkey thread.
///
/// Nothing shows before the recording is really closed: a second stop while
/// the first one writes out — a double press, the failure tick — finds none
/// and returns quietly, instead of sounding an error and taking away the
/// first one's progress bar (REC-8).
pub fn stop_recording_and_notify(app: &tauri::AppHandle) -> Result<model::Clip, String> {
    let state = app.state::<AppState>();
    let mut ticket = match state.begin_stop() {
        Ok(ticket) => ticket,
        Err(err) if err == state::NOT_RECORDING => {
            log::info!("stop ignored: no recording is running");
            return Err(err);
        }
        Err(err) => {
            let err = room::explain(&err, &state.config_snapshot().clip_dir);
            overlay::set_recording(app, state.is_recording());
            notify(app, "error", err.clone());
            sounds::play(app, SoundKind::Error);
            overlay::show(
                app,
                Banner::new(BannerEvent::RecordingFailed, "Recording failed").detail(err.as_str()),
            );
            return Err(err);
        }
    };
    // The banner first: it opens out of the badge, which would be gone — and
    // the window hidden — the other way round.
    overlay::show(
        app,
        Banner::new(BannerEvent::RecordingSaving, "Saving recording…"),
    );
    overlay::set_recording(app, false);
    if let Some(restarted) = ticket.restarted.take() {
        settings_restarted(app, restarted, ticket.fresh_capture);
    }
    let outcome = state.finish_stop(ticket, &|share| recording_progress(app, share));
    // Always the closing 1, success or not — the window takes it as "done"
    // and drops the bar.
    recording_progress(app, 1.0);
    match outcome {
        Ok(mut clip) => {
            if let Some(library) = state.library.lock().as_ref() {
                if let Err(err) = library.insert(&clip) {
                    log::error!("could not index the recording: {err}");
                }
            }
            tag_friends(app, &state, &mut clip);
            if clip.facecam.is_some() {
                composite::enqueue_recording(&clip.id);
            }
            let _ = app.emit("clip-saved", clip.clone());
            let saved = format::recording_saved(clip.duration_ms, clip.facecam.is_some());
            notify(app, "ok", saved.clone());
            sounds::play(app, SoundKind::RecordingSaved);
            telemetry::recording();
            let length = format::duration(clip.duration_ms);
            let banner = Banner::new(BannerEvent::RecordingSaved, "Recording saved")
                .seconds((clip.duration_ms / 1000) as u32)
                .thumb(clip.thumb_path.clone());
            overlay::show(
                app,
                if clip.facecam.is_some() {
                    // No room for the game besides; the picture shows it.
                    banner.detail(format!("{length} · adding the camera"))
                } else {
                    banner.in_game(clip.game.clone(), length)
                },
            );
            Ok(clip)
        }
        Err(err) => {
            let err = room::explain(&err, &state.config_snapshot().clip_dir);
            notify(app, "error", err.clone());
            sounds::play(app, SoundKind::Error);
            overlay::show(
                app,
                Banner::new(BannerEvent::RecordingFailed, "Recording failed").detail(err.as_str()),
            );
            Err(err)
        }
    }
}

/// Finish recordings a crash or a quit left behind. Needs ffmpeg — called once
/// that is in place.
pub fn recover_recordings(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let clips = state.recover_recordings(&|share| recording_progress(&app, share));
        if !clips.is_empty() {
            recording_progress(&app, 1.0);
        }
        for mut clip in clips {
            if let Some(library) = state.library.lock().as_ref() {
                if let Err(err) = library.insert(&clip) {
                    log::error!("could not index the recovered recording: {err}");
                }
            }
            // Only who was there at the start: who plays that game now has
            // nothing to do with a recording from last time.
            store_tags(&state, &mut clip, Vec::new());
            if clip.facecam.is_some() {
                composite::enqueue_recording(&clip.id);
            }
            let _ = app.emit("clip-saved", clip.clone());
            notify(&app, "ok", "A recording from last time was finished");
        }
    });
}

/// How far writing a recording out has got, 0 to 1 — a stop by hotkey shows
/// in the window just like one by button.
fn recording_progress(app: &tauri::AppHandle, share: f32) {
    let _ = app.emit("recording-progress", share);
}

pub(crate) mod format {
    /// `1.4 GB` or `830 MB`, as the UI writes it.
    pub fn size(bytes: u64) -> String {
        const GB: f64 = 1024.0 * 1024.0 * 1024.0;
        const MB: f64 = 1024.0 * 1024.0;
        let bytes = bytes as f64;
        if bytes >= GB {
            format!("{:.1} GB", bytes / GB)
        } else {
            format!("{:.0} MB", bytes / MB)
        }
    }

    /// What a stopped recording says, and that its camera is still on its way.
    pub fn recording_saved(ms: u64, adding_camera: bool) -> String {
        let line = format!("Recording saved · {}", duration(ms));
        if adding_camera {
            format!("{line} · adding the camera")
        } else {
            line
        }
    }

    /// A clip's length as its banner says it: `32 s`, from a minute on `5:00`.
    pub fn length(ms: u64) -> String {
        if ms < 60_000 {
            format!("{} s", ms / 1000)
        } else {
            duration(ms)
        }
    }

    /// `1:02:03` or `2:03`.
    pub fn duration(ms: u64) -> String {
        let total = ms / 1000;
        let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
        if hours > 0 {
            format!("{hours}:{minutes:02}:{seconds:02}")
        } else {
            format!("{minutes}:{seconds:02}")
        }
    }
}

/// Flip the replay buffer for the user and report the result — hotkey, tray
/// and the control port's toggle. Against what the user saw when pressing:
/// see [`state::BufferWant::toggled`].
pub fn toggle_buffer_and_notify(app: &tauri::AppHandle) {
    let shown = app.state::<AppState>().status.lock().buffer_active;
    let _ = set_buffer_and_notify(app, state::BufferWant::toggled(shown));
}

/// Switch the replay buffer on or off for the user — window, control port —
/// and report the result. A user's switch: the automation signs off, or back
/// on, in `AppState::set_buffer`, which is the one place that decides.
pub fn set_buffer_and_notify(
    app: &tauri::AppHandle,
    want: state::BufferWant,
) -> Result<state::BufferStep, String> {
    let outcome = app
        .state::<AppState>()
        .set_buffer(want, state::BufferOrigin::User);
    match &outcome {
        Ok(step) => announce_buffer(app, *step),
        Err(err) => buffer_failed(app, err.clone()),
    }
    outcome
}

/// Say what a switch did — only what it changed. A start that found the
/// buffer running (the slow start of an earlier tick, a second hotkey) says
/// nothing, or the banner and sound came twice.
fn announce_buffer(app: &tauri::AppHandle, step: state::BufferStep) {
    match step {
        state::BufferStep::Start => buffer_started(app),
        state::BufferStep::Stop => buffer_stopped(app),
        state::BufferStep::Nothing => log::info!("buffer: already as asked, nothing to switch"),
    }
}

/// Restart a running buffer for changed video settings, off the caller's
/// thread. Requests while one runs coalesce into one more pass, so quick
/// changes in a row end on the last one; a buffer that is off — or was
/// switched off right after the change — stays off.
pub fn restart_buffer_for_settings(app: &tauri::AppHandle) {
    if !app.state::<AppState>().restarts.request() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        // Should a pass panic, the queue must not go on believing a worker
        // runs: no request would ever start one again.
        struct Ended<'a>(&'a state::RestartQueue);
        impl Drop for Ended<'_> {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    self.0.abandon();
                }
            }
        }
        let _ended = Ended(&state.restarts);
        while state.restarts.next() {
            // A watcher's restart queued behind this one finds the flag up and
            // stays away: this pass brings a fresh capture too. One running
            // already keeps the flag; this pass still has to apply the change.
            let _restarting = state::FlagGuard::try_raise(&CAPTURE_RESTARTING);
            settings_restarted(&app, state.restart_if_buffering(), false);
        }
    });
}

/// How a restart for changed settings went — quietly: the change was the
/// user's own, and was answered when it was made; a banner here would
/// replace a "Recording saved" just shown. Only a buffer that did not come
/// back is worth a word, and it gets the whole of a failed start — banner and
/// sound too: over a game a toast goes unseen, and the buffer is gone. The
/// same goes for the fresh capture the end of a recording can bring
/// (`fresh_capture`), which the log names as such.
fn settings_restarted(app: &tauri::AppHandle, outcome: Result<bool, String>, fresh_capture: bool) {
    let onto = if fresh_capture {
        "a fresh capture"
    } else {
        "the new video settings"
    };
    match &outcome {
        Ok(false) => return,
        Ok(true) => log::info!("buffer restarted on {onto}"),
        Err(err) => log::warn!("buffer did not restart on {onto}: {err}"),
    }
    // Right away, not with the next tick: the window and the tray show the
    // buffer as it now is.
    let status = app.state::<AppState>().status_snapshot();
    tray::refresh(app, &status);
    let _ = app.emit("engine-status", status);
    if let Err(err) = outcome {
        buffer_failed(app, format!("The replay buffer stopped: {err}"));
    }
}

/// Set while a start the automation spawned runs. A start brings up the whole
/// capture stack and can outlast several two-second ticks; without this each
/// tick would see "not running" and start again, and count a failure again.
static AUTO_STARTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The automation's start, as decided when the user's choices stood at
/// `seen`. Reports a failure once, not on every retry — see
/// `AutoBuffer::start_failed`.
fn auto_start_buffer(app: &tauri::AppHandle, seen: u64) {
    let state = app.state::<AppState>();
    match state.set_buffer(state::BufferWant::On, state::BufferOrigin::Auto(seen)) {
        Ok(step) => {
            match step {
                state::BufferStep::Start => state.auto.start_succeeded(),
                // Running already, or overtaken by the user: not the
                // automation's buffer, so the game's end must not stop it.
                state::BufferStep::Nothing => state.auto.not_started(),
                state::BufferStep::Stop => {}
            }
            announce_buffer(app, step);
        }
        Err(err) => {
            let first = state.auto.start_failures() == 0;
            if state.auto.start_failed() {
                buffer_failed(
                    app,
                    format!("{err} — stopped trying. Start it by hand once that is sorted."),
                );
            } else if first {
                buffer_failed(app, err);
            } else {
                log::warn!("buffer: automatic start failed again: {err}");
            }
        }
    }
}

fn buffer_started(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    notify(app, "ok", "Replay buffer running");
    sounds::play(app, SoundKind::BufferOn);
    let seconds = state.config_snapshot().buffer.seconds;
    // Same as in `start_recording_and_notify`: no guard across the banner.
    let game = state.current_game.lock().clone();
    let banner = Banner::new(BannerEvent::BufferOn, "Replay buffer running").seconds(seconds);
    overlay::show(
        app,
        match game {
            Some(game) => banner.in_game(Some(game), format!("last {seconds} s")),
            None => banner.detail(format!("Keeping the last {seconds} s")),
        },
    );
    report_audio_trouble(app);
}

fn buffer_failed(app: &tauri::AppHandle, err: String) {
    said(app, health::Cause::Buffer);
    notify(app, "error", err.clone());
    sounds::play(app, SoundKind::Error);
    overlay::show(
        app,
        Banner::new(BannerEvent::BufferWontStart, "Buffer will not start").detail(err),
    );
}

/// A banner has just said `cause`: the warnings do not say it again
/// (`health::Health::noted`).
fn said(app: &tauri::AppHandle, cause: health::Cause) {
    app.state::<AppState>()
        .health
        .lock()
        .noted(cause, std::time::Instant::now());
}

/// Say what is wrong with the sound, at the moment recording starts.
///
/// The inline banner in the window covers somebody who is looking at the
/// window. Whoever starts the buffer by hotkey over a game never sees it — and
/// that is precisely the person who finds out hours later that a track was
/// silent. So the same finding goes out as a toast and over the banner, which
/// is the one surface visible during play.
///
/// Only at the start, and only in one line: the source list is already in the
/// mixer, and a banner per source over a game would be worse than the problem.
///
/// On a thread of its own: the sources open with the start, and only once
/// they are up — or have failed, up to five seconds later — is there an answer.
fn report_audio_trouble(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        state.audio.wait_open(std::time::Duration::from_secs(8));
        // Stopped again meanwhile.
        if state.audio_needed() {
            audio_trouble(&app);
        }
    });
}

fn audio_trouble(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    let sources = state.config_snapshot().sources;
    let label = |id: &String| {
        sources
            .iter()
            .find(|s| &s.id == id)
            .map(|s| s.label.clone())
            .unwrap_or_else(|| id.clone())
    };

    let errors = state.audio.errors();
    // Everything but "no game yet": the buffer has just started, and more often
    // than not the game is launched a minute later. That one is for the banner
    // in the window, not for a toast at every start.
    //
    // Worked out fresh rather than read from the two-second cache: after a boot
    // the buffer starts before that tick has run even once, and a boot is
    // exactly when a device has gone missing.
    let devices = audio::devices::list_devices();
    let notes: std::collections::HashMap<String, String> = audio::configuration_warnings(
        &sources,
        &devices,
        state.current_game.lock().is_some(),
        true,
    )
    .into_iter()
    .filter(|(id, _)| {
        !sources
            .iter()
            .any(|s| &s.id == id && matches!(s.kind, model::SourceKind::Game))
    })
    .collect();
    // A source that cannot start at all outranks one that merely runs
    // differently than it says.
    let (names, headline, event) = if !errors.is_empty() {
        (
            errors.keys().map(label).collect::<Vec<_>>(),
            "Audio source not recording",
            BannerEvent::AudioMissing,
        )
    } else if !notes.is_empty() {
        (
            notes.keys().map(label).collect::<Vec<_>>(),
            "Check the audio sources",
            BannerEvent::AudioMismatch,
        )
    } else {
        return;
    };

    let mut names = names;
    names.sort();
    let detail = format!("{} — see the mixer", names.join(", "));
    // Said here: the warnings do not say the same sources again.
    let errored: Vec<String> = errors.keys().cloned().collect();
    let broken = health::broken_audio(&sources, &errored, &audio::disconnected(&sources, &devices));
    for id in broken {
        said(app, health::Cause::Audio(id));
    }
    notify(app, "error", format!("{headline}: {detail}"));
    overlay::show(app, Banner::new(event, headline).detail(detail));
}

/// The automation's stop — the lock screen's ([`state::BufferOrigin::Lock`])
/// or one decided when the user's choices stood at `seen`.
fn auto_stop_buffer(app: &tauri::AppHandle, origin: state::BufferOrigin) {
    let state = app.state::<AppState>();
    match state.set_buffer(state::BufferWant::Off, origin) {
        Ok(step) => announce_buffer(app, step),
        Err(err) => log::warn!("buffer: automatic stop failed: {err}"),
    }
}

fn buffer_stopped(app: &tauri::AppHandle) {
    notify(app, "ok", "Replay buffer stopped");
    sounds::play(app, SoundKind::BufferOff);
    let seconds = app.state::<AppState>().config_snapshot().buffer.seconds;
    overlay::show(
        app,
        Banner::new(BannerEvent::BufferOff, "Replay buffer off").seconds(seconds),
    );
}

/// Switch the buffer on at program start when it is meant to run permanently.
///
/// "Only in game" is deliberately left out here — `apply_auto_buffer` takes care
/// of that as soon as a game shows up in the foreground.
fn start_buffer_if_configured(app: &tauri::AppHandle) {
    let config = app.state::<AppState>().config_snapshot();
    if !config.buffer.auto_start || config.only_buffer_in_game {
        return;
    }
    // After a reboot ClippiBoy is up before anybody has signed in, and a capture
    // started against the lock screen never recovers on its own — see
    // `capture::secure_desktop`. `apply_auto_buffer` starts it on the next tick
    // after the sign-in.
    if capture::screen_unrecordable() {
        log::info!("the screen is still locked — the buffer waits for the sign-in");
        return;
    }
    let app = app.clone();
    // The automation's start like any other: a "stop" pressed meanwhile wins,
    // and the tick does not start a second one beside it.
    let seen = app.state::<AppState>().auto.decisions();
    let starting = state::FlagGuard::raise(&AUTO_STARTING);
    // Not on the setup thread: bringing up the recording takes a moment and the
    // window should already be there while it happens.
    std::thread::spawn(move || {
        let _starting = starting;
        // The intro first, on its own: the buffer's banner would come up over
        // it, and its capture and encoder make the video stutter.
        intro::wait_over(intro::LONGEST);
        auto_start_buffer(&app, seen);
    });
}

/// Bring every saved screen choice in line with the screens that are here —
/// recording source, banner, console — and save if anything moved.
///
/// At startup, and again whenever the screen watcher has seen them change.
fn repair_screens(app: &tauri::AppHandle) {
    use tauri::Emitter;
    let state = app.state::<AppState>();
    let mut config = state.config.lock();
    let fixed_source = capture::repair(&mut config.recording);
    let fixed_banner = capture::repair_overlay(&mut config.overlay);
    // The console's own screen, the same way. It keeps the pair in `AppConfig`
    // rather than in a block of its own, so it is repaired by hand instead of
    // through a wrapper.
    let fixed_console = {
        let mut id = config.console_monitor.take();
        let mut stable = config.console_monitor_stable_id.take();
        let changed = capture::repair_monitor_choice(&mut id, &mut stable);
        config.console_monitor = id;
        config.console_monitor_stable_id = stable;
        changed
    };
    if fixed_source {
        log::info!(
            "the chosen screen is {:?} now \u{2014} corrected",
            config.recording.target_id
        );
    }
    if fixed_banner {
        log::info!(
            "the banner's screen is {:?} now \u{2014} corrected",
            config.overlay.monitor
        );
    }
    if fixed_console {
        log::info!(
            "the console's screen is {:?} now \u{2014} corrected",
            config.console_monitor
        );
    }
    if !(fixed_source || fixed_banner || fixed_console) {
        return;
    }
    state.note_direct_write(&mut config);
    if config::save(&config).is_err() {
        log::warn!("the corrected screen was not saved");
    }
    // The windows keep a copy of the settings and send all of it back on the
    // next change. Left with the old device name, an unrelated switch put it
    // back — and that read as a new source and restarted the buffer.
    let fixed = config.clone();
    drop(config);
    let _ = app.emit("config-changed", fixed);
}

/// Put the banner and the console back on their screens when the screens change,
/// and keep the capture alive across it.
///
/// Both windows are positioned when they are set up, not for every showing —
/// with a screen picked by hand the spot already stands. Unplugging that screen
/// makes Windows push the windows onto one that is left, and plugging it back
/// in brought nothing back: the banner stayed on the primary screen until the
/// next start. So the screens are remembered, and any change to them — one
/// gone, one back, moved, another resolution — lays both out again.
///
/// The same reading, once it has settled (`capture::settled`), is held against
/// the topology the capture started on: see [`watch_topology`]. And a change
/// of the graphics adapters makes banner and console anew.
fn watch_monitors(app: &tauri::AppHandle) {
    use std::sync::Mutex;
    /// The last reading, settled or not.
    static LAST: Mutex<Option<capture::Fingerprint>> = Mutex::new(None);
    /// The last reading that had settled.
    static SETTLED: Mutex<Option<capture::Fingerprint>> = Mutex::new(None);

    // Behind the lock screen the list is whatever Winlogon's desktop shows;
    // the change is caught against the one from before, once signed in.
    if capture::screen_unrecordable() {
        return;
    }
    let now = capture::current_fingerprint();
    let (screens_changed, any_change, settled) = {
        let mut last = LAST.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let screens_changed = last
            .as_ref()
            .is_some_and(|last| last.screens != now.screens);
        let any_change = last.as_ref().is_some_and(|last| *last != now);
        let settled = capture::settled(last.as_ref(), &now);
        *last = Some(now.clone());
        (screens_changed, any_change, settled)
    };
    if any_change {
        arm_stall_watch(if screens_changed {
            "the screens changed"
        } else {
            "the graphics adapters changed"
        });
    }
    if screens_changed {
        log::info!("the screens have changed \u{2014} laying banner and console out again");
        repair_screens(app);
        overlay::reposition(app);
        console::relayout(app);
    }
    if !settled {
        return;
    }
    let before = {
        let mut last = SETTLED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if last.as_ref() == Some(&now) {
            None
        } else {
            log::info!("display topology settled: {now}");
            Some(last.replace(now.clone()))
        }
    };
    if let Some(Some(before)) = before {
        if capture::graphics_changed(&before, &now) {
            log::warn!(
                "the graphics adapters changed \u{2014} making the banner and console windows anew"
            );
            let app = app.clone();
            // Off the status tick, and off the event loop: both wait for the
            // old window to be gone.
            std::thread::spawn(move || {
                overlay::recreate(&app);
                console::recreate(&app);
            });
        }
    }
    watch_topology(app, &now);
}

/// Set while anything restarts the capture — the screen watcher, the topology
/// and stall watchers, the restart after sleep or the display, a restart for
/// changed settings. Two of them on the same tick would throw the buffer away
/// twice.
static CAPTURE_RESTARTING: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Restarts for a changed topology and for a stalled capture, together: a
/// screen that keeps dropping out must not empty the buffer every few seconds.
static CAPTURE_BUDGET: std::sync::Mutex<Option<state::RestartBudget>> = std::sync::Mutex::new(None);

/// May the capture be restarted once more now? Says so once when it may not.
fn capture_budget_allows(why: &str) -> bool {
    use std::sync::atomic::{AtomicBool, Ordering};
    static GAVE_UP: AtomicBool = AtomicBool::new(false);
    let allowed = CAPTURE_BUDGET
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(state::RestartBudget::default)
        .allow(std::time::Instant::now());
    if allowed {
        GAVE_UP.store(false, Ordering::SeqCst);
    } else if !GAVE_UP.swap(true, Ordering::SeqCst) {
        log::warn!("{why} \u{2014} but the capture restarted too often lately, no more for now");
    }
    allowed
}

/// Restart a running buffer whose capture may have died under a topology
/// change.
///
/// Windows.Graphics.Capture does not always survive the desktop being laid out
/// anew — a DisplayPort screen dropping out for a moment was enough, even one
/// that was not being recorded. No frame came after that and no `Closed`
/// either; the clock repeated the last picture (often the lock screen) until
/// ClippiBoy was restarted. So once the topology has settled, a capture started
/// on another one starts over.
///
/// Not while a recording runs (it would be cut in two), not while the display
/// is off or its own restart is owed (`AutoBuffer::display_pending`), and not
/// behind the lock screen — the unlock starts a fresh capture anyway, on the
/// topology of that moment, and comparing against that is what keeps a second
/// restart from following it.
fn watch_topology(app: &tauri::AppHandle, settled: &capture::Fingerprint) {
    use std::sync::atomic::Ordering;
    let state = app.state::<AppState>();
    if state.quitting.load(Ordering::SeqCst)
        || AUTO_STARTING.load(Ordering::SeqCst)
        || state.auto.display_pending()
        || state.auto.screen_locked()
        || !state.is_buffering()
        || state.is_recording()
    {
        return;
    }
    let at_start = state
        .shared
        .lock()
        .as_ref()
        .and_then(|shared| shared.topology.lock().clone());
    let Some(at_start) = at_start else {
        return;
    };
    if !capture::needs_restart(&at_start, settled) {
        return;
    }
    if CAPTURE_RESTARTING.swap(true, Ordering::SeqCst) {
        return;
    }
    if !capture_budget_allows("the display topology changed under the capture") {
        CAPTURE_RESTARTING.store(false, Ordering::SeqCst);
        return;
    }
    log::info!(
        "the display topology changed under the capture (it started on {at_start}) \u{2014} restarting it"
    );
    let app = app.clone();
    let settled = settled.clone();
    std::thread::spawn(move || {
        let _restarting = state::FlagGuard::raise(&CAPTURE_RESTARTING);
        let state = app.state::<AppState>();
        // Looked at again: the buffer may have been stopped, or another
        // restart may have brought the capture onto this topology meanwhile.
        let still = || {
            state
                .shared
                .lock()
                .as_ref()
                .and_then(|shared| shared.topology.lock().clone())
                .is_some_and(|at_start| capture::needs_restart(&at_start, &settled))
        };
        if let Err(err) = state.restart_capture(still) {
            buffer_failed(&app, err);
        }
    });
}

/// When an event that has killed captures before happened, and which — the
/// stall watch is armed by it for a minute ([`watch_stall`]).
static STALL_WATCH: std::sync::Mutex<state::StallWatch> =
    std::sync::Mutex::new(state::StallWatch::new());

/// The same watch over the fresh capture a stall restart brought up. It
/// restarts nothing: firing, it means the recovery did not bring the picture
/// back ([`STALLED`]).
static STALL_PROOF: std::sync::Mutex<state::StallWatch> =
    std::sync::Mutex::new(state::StallWatch::new());

/// The capture (by its start) found dead after its recovery, and when —
/// cleared by [`video_stalled`] once a picture comes or the capture is another.
static STALLED: std::sync::Mutex<Option<(std::time::Instant, std::time::Instant)>> =
    std::sync::Mutex::new(None);

fn mark_stalled(capture: std::time::Instant, at: std::time::Instant) {
    *STALLED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((capture, at));
}

/// Is the running capture one [`mark_stalled`] found dead, with no picture
/// since? `health::Check::video_stalled`.
fn video_stalled(state: &AppState) -> bool {
    let mut stalled = STALLED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some((capture, at)) = *stalled else {
        return false;
    };
    let still = state.is_buffering()
        && state.shared.lock().as_ref().is_some_and(|shared| {
            shared.started == capture && shared.last_new_frame().is_none_or(|last| last <= at)
        });
    if !still {
        *stalled = None;
    }
    still
}

fn arm_stall_watch(why: &'static str) {
    STALL_WATCH
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .arm(std::time::Instant::now(), why);
}

/// The second line behind [`watch_topology`]: a capture that has delivered no
/// new picture for five seconds within a minute of such an event, while the
/// game in front sits on the recorded screen, has died — restart it. See
/// `state::stalled` for why all of that is needed before a buffer is thrown
/// away. One restart per event.
///
/// Held off under the same conditions as [`watch_topology`]: with the display
/// off (DisplayPort screens drop out then) or its own restart still owed, a
/// restart here would come in the dark and be followed by that one.
///
/// Screen captures only. A window capture restarts on a topology change like
/// any other (`watch_topology` compares the topology, not the source), but
/// "no new picture" says nothing about it: the window recorded need not be
/// the game in front, and a window that is minimised or covered legitimately
/// delivers nothing.
fn watch_stall(app: &tauri::AppHandle) {
    use std::sync::atomic::Ordering;
    if capture::screen_unrecordable() {
        return;
    }
    let state = app.state::<AppState>();
    if state.quitting.load(Ordering::SeqCst)
        || AUTO_STARTING.load(Ordering::SeqCst)
        || state.auto.display_pending()
        || state.auto.screen_locked()
        || !state.is_buffering()
        || state.is_recording()
        // Busy restarting already: the event stays armed for the capture that
        // restart brings up.
        || CAPTURE_RESTARTING.load(Ordering::SeqCst)
    {
        return;
    }
    let Some(shared) = state.shared.lock().clone() else {
        return;
    };
    let Some(recorded) = shared
        .source
        .lock()
        .as_ref()
        .map(|choice| choice.target.clone())
    else {
        return;
    };
    // A window capture: see above.
    if recorded.kind != model::TargetKind::Monitor {
        return;
    }
    let last_new = shared.last_new_frame();
    let now = std::time::Instant::now();
    let game_on_screen = || {
        game::foreground_game_screen()
            .is_some_and(|device| capture::is_screen(&recorded, &device, &capture::list_monitors()))
    };
    let unrecovered = STALL_PROOF
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .check(last_new, shared.started, game_on_screen, now);
    if unrecovered.is_some() {
        log::warn!("the fresh capture after the stall restart delivers nothing either");
        mark_stalled(shared.started, now);
    }
    let fired = STALL_WATCH
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .check(last_new, shared.started, game_on_screen, now);
    let Some((armed_at, why)) = fired else {
        return;
    };
    if CAPTURE_RESTARTING.swap(true, Ordering::SeqCst) {
        return;
    }
    if !capture_budget_allows("the capture delivers nothing") {
        CAPTURE_RESTARTING.store(false, Ordering::SeqCst);
        // No restart left to bring it back.
        mark_stalled(shared.started, now);
        return;
    }
    let quiet =
        now.saturating_duration_since(state::quiet_since(armed_at, last_new, shared.started));
    let screen = recorded.id;
    log::warn!(
        "no new frame for {:.0} s after {why}, with the game on the recorded screen {screen} \u{2014} restarting the capture",
        quiet.as_secs_f32()
    );
    let app = app.clone();
    std::thread::spawn(move || {
        let _restarting = state::FlagGuard::raise(&CAPTURE_RESTARTING);
        let state = app.state::<AppState>();
        match state.restart_capture(|| true) {
            // The fresh capture is watched in turn: should it deliver nothing
            // either, the picture is lost (`video_stalled`).
            Ok(true) => STALL_PROOF
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .arm(
                    std::time::Instant::now(),
                    "the restart for a stalled capture",
                ),
            Ok(false) => {}
            Err(err) => buffer_failed(&app, err),
        }
    });
}

/// Keep the buffer on the screen it is meant to be on.
///
/// The screen choice used to be settled once, when capture started. Unplugging
/// a monitor, getting it back, signing in again or switching the resolution
/// changed nothing after that: the buffer went on recording the primary screen,
/// a frozen picture or a scaled one until somebody restarted the app. Here,
/// every two seconds, the running capture is held against what the settings
/// mean now — see `AppState::screen_drift` for when that calls for a restart.
///
/// The restart is the same one a source change in the settings makes, and it
/// costs the same: what the buffer held so far is gone. Better than keeping
/// minutes of the wrong screen.
fn watch_screen(app: &tauri::AppHandle) {
    use std::sync::atomic::Ordering;

    // Behind the lock screen nothing can be captured at all, and the buffer
    // automation deals with that on its own.
    if capture::screen_unrecordable() {
        return;
    }
    let state = app.state::<AppState>();
    let Some(drift) = state.screen_drift() else {
        return;
    };
    if CAPTURE_RESTARTING.swap(true, Ordering::SeqCst) {
        return;
    }
    log::info!(
        "the capture is no longer on the screen it should be ({drift:?}) \u{2014} restarting it"
    );
    let app = app.clone();
    // Stopping waits for a save in progress, and starting brings up the whole
    // capture stack: neither belongs on the status tick.
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        // The automation may have switched the buffer off in the meantime —
        // then there is nothing to move.
        if state.is_buffering() && !state.is_recording() {
            repair_screens(&app);
            // Asked again under `lifecycle`: a stop may come in while the
            // screens are repaired.
            match state.restart_capture(|| true) {
                Ok(false) => {}
                Ok(true) => {
                    let screen = state.status_snapshot().screen_fallback;
                    let (event, title) = match drift {
                        capture::Drift::Resized => (
                            BannerEvent::ScreenResized,
                            "Recording follows the new resolution",
                        ),
                        capture::Drift::Closed | capture::Drift::Moved => {
                            (BannerEvent::ScreenMoved, "Recording follows the screen")
                        }
                    };
                    let detail = match (screen, drift) {
                        (Some(stand_in), _) => format!(
                            "The chosen screen is not connected \u{2014} on {stand_in} for now"
                        ),
                        (None, capture::Drift::Resized) => {
                            "The buffer starts over at the new size".to_string()
                        }
                        (None, _) => "The buffer starts over on the chosen screen".to_string(),
                    };
                    overlay::show(&app, Banner::new(event, title).detail(detail));
                }
                Err(err) => buffer_failed(&app, err),
            }
        }
        CAPTURE_RESTARTING.store(false, Ordering::SeqCst);
    });
}

/// Restart the buffer when its encoder has stopped working.
///
/// A failing encoder used to show up only in the log: the capture went on, the
/// ring stopped growing but kept its old packets, and "save the last 30 s"
/// minutes later wrote the 30 s before the failure — see `EncoderStats::fail`
/// for what counts. A fresh pipeline brings a fresh encoder, which after a
/// driver reset is usually all it takes.
///
/// At most three times in ten minutes ([`state::RestartBudget`]): an encoder
/// that dies again right away would otherwise empty the buffer every few
/// seconds. Saving refuses meanwhile, with the reason.
fn watch_encoder(app: &tauri::AppHandle) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static BUDGET: std::sync::Mutex<Option<state::RestartBudget>> = std::sync::Mutex::new(None);
    static GAVE_UP: AtomicBool = AtomicBool::new(false);

    // Behind the lock screen the buffer automation decides about the pipeline.
    if capture::screen_unrecordable() {
        return;
    }
    let state = app.state::<AppState>();
    // Quit is winding everything down: nothing gets restarted under it.
    if state.quitting.load(Ordering::SeqCst) {
        return;
    }
    let Some(why) = state.encoder_failure() else {
        return;
    };
    // One flag with the capture restarts: a driver update that kills the
    // encoder and moves the topology must not restart the buffer twice.
    if CAPTURE_RESTARTING.swap(true, Ordering::SeqCst) {
        return;
    }
    let allowed = BUDGET
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(state::RestartBudget::default)
        .allow(std::time::Instant::now());
    if !allowed {
        CAPTURE_RESTARTING.store(false, Ordering::SeqCst);
        if !GAVE_UP.swap(true, Ordering::SeqCst) {
            log::error!(
                "the video encoder keeps failing ({why}) \u{2014} no more restarts for now"
            );
            notify(
                app,
                "error",
                format!("The video encoder keeps failing ({why})."),
            );
            sounds::play(app, SoundKind::Error);
            overlay::show(
                app,
                Banner::new(BannerEvent::EncoderFailing, "Video encoder keeps failing").detail(
                    "Pick another encoder under Settings \u{2192} Recording, or restart ClippiBoy.",
                ),
            );
        }
        return;
    }
    log::warn!("the video encoder stopped ({why}) \u{2014} restarting the buffer");
    let app = app.clone();
    // Stopping a recording writes it out, and starting brings up the whole
    // capture stack: neither belongs on the status tick.
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        // A recording runs on the same encoder. What it wrote up to the
        // failure is kept; a restart under it would cut the file anyway.
        // Not when a stop by hand got there first: that one was no failure.
        let stopped_recording = state.is_recording()
            && match stop_recording_and_notify(&app) {
                Ok(_) => true,
                Err(err) if err == state::NOT_RECORDING => false,
                Err(err) => {
                    log::warn!("could not close the recording before the restart: {err}");
                    true
                }
            };
        // "Recording saved" alone reads as a normal stop, and the restart
        // after it as the recording going on: it has ended, and says so.
        let stop_body = format!("The video encoder failed ({why}). Start the recording again.");
        let recording_stopped = || {
            notify(&app, "error", format!("Recording stopped: {stop_body}"));
            sounds::play(&app, SoundKind::Error);
            overlay::show(
                &app,
                Banner::new(BannerEvent::RecordingBroke, "Recording stopped")
                    .detail(stop_body.as_str()),
            );
        };
        match state.restart_capture(|| true) {
            Ok(false) => {
                if stopped_recording {
                    recording_stopped();
                }
            }
            Ok(true) => {
                // Announced again should it ever have to give up later on.
                GAVE_UP.store(false, Ordering::SeqCst);
                // One banner stands at a time: the ended recording is the
                // one that has to stay, the restart is a side note then.
                if stopped_recording {
                    recording_stopped();
                } else {
                    let seconds = state.config_snapshot().buffer.seconds;
                    overlay::show(
                        &app,
                        Banner::new(BannerEvent::BufferRestarted, "Buffer restarted")
                            .detail(format!(
                                "The video encoder stopped ({why}) \u{2014} the buffer starts over"
                            ))
                            .seconds(seconds),
                    );
                }
            }
            Err(err) => {
                // The buffer's banner wins here — it is the one to act
                // on; the ended recording still gets its notice.
                if stopped_recording {
                    notify(&app, "error", format!("Recording stopped: {stop_body}"));
                }
                buffer_failed(&app, err);
            }
        }
        CAPTURE_RESTARTING.store(false, Ordering::SeqCst);
    });
}

/// The buffer automation, on the cadence of game detection (every two seconds).
///
/// Covers both modes: "only in game" follows the foreground window, otherwise
/// the buffer should simply run. Both belong on the same tick — that way a
/// changed setting takes hold immediately and not only at the next program
/// start.
///
/// `playing` is `GameTick::playing` and not the held name on purpose: the name
/// outlives the foreground so clips keep their game, but the automation has to
/// follow the foreground or an alt-tab into the browser would leave the buffer
/// and its encoder running until the game is closed. `game_alive` (the held
/// name) is what lifts the user's own "off": only the end of the process does.
fn apply_auto_buffer(app: &tauri::AppHandle, playing: bool, game_alive: bool) {
    if AUTO_STARTING.load(std::sync::atomic::Ordering::SeqCst) {
        // Deliberately delays lock and auto-stop polling until the running
        // start finishes; the counters keep their state meanwhile.
        return;
    }
    let state = app.state::<AppState>();
    let config = state.config_snapshot();
    // Noted before the polls: a user's switch from here on voids what they
    // decide (`AutoBuffer::admit`).
    let seen = state.auto.decisions();
    let active = state.status.lock().buffer_active;

    // The lock screen comes first, and it applies whatever the settings say: a
    // buffer that cannot see anything is not worth keeping alive, and one the
    // user started by hand is no exception. Only when the screen is ours does
    // the question of *when* recording is wanted arise at all.
    let signals = lock_signals();
    let locked = signals.any();
    SCREEN_DARK.store(
        locked || signals.woke || signals.display_off || signals.display_back,
        std::sync::atomic::Ordering::SeqCst,
    );
    // The events a capture has been seen to die in without a word: the stall
    // watch keeps an eye on the capture after each (`watch_stall`).
    {
        static WAS_LOCKED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        let unlocked = WAS_LOCKED.swap(locked, std::sync::atomic::Ordering::SeqCst) && !locked;
        if signals.woke {
            arm_stall_watch("the wake from sleep");
        } else if signals.display_back {
            arm_stall_watch("the display came back on");
        } else if unlocked {
            arm_stall_watch("the unlock");
        }
    }
    let mut stop_origin = state::BufferOrigin::Auto(seen);
    let lock_action = state.auto.poll_lock(signals, active);
    // A recording keeps its capture through these; the buffer behind it is
    // owed a fresh one at its end.
    if state.auto.screen_locked() || signals.woke || signals.display_back {
        state.note_capture_at_risk();
    }
    let action = match lock_action {
        state::AutoAction::Nothing if locked => return,
        state::AutoAction::Nothing => {
            if !config.buffer.auto_start {
                return;
            }
            if config.only_buffer_in_game {
                state.auto.poll(playing, game_alive, active)
            } else {
                state.auto.poll_always(active)
            }
        }
        lock_action => {
            // The restart says its reason itself, further down.
            match lock_action {
                state::AutoAction::Stop => {
                    stop_origin = state::BufferOrigin::Lock;
                    log::info!("the screen is locked \u{2014} the buffer stops until the unlock")
                }
                state::AutoAction::Start => {
                    log::info!(
                        "the screen is unlocked \u{2014} the buffer starts on a fresh capture"
                    )
                }
                _ => {}
            }
            lock_action
        }
    };
    if action == state::AutoAction::Nothing {
        return;
    }
    // Do not do it on the status tick: bringing up the recording takes a moment,
    // and stopping waits, if need be, for a save in progress.
    let app = app.clone();
    // Raised here, lowered by the thread's end on any exit.
    let starting =
        (action == state::AutoAction::Start).then(|| state::FlagGuard::raise(&AUTO_STARTING));
    let reason = if signals.woke {
        "awake again"
    } else {
        "the display is back on"
    };
    std::thread::spawn(move || match action {
        state::AutoAction::Start => {
            let _starting = starting;
            auto_start_buffer(&app, seen);
        }
        state::AutoAction::Stop => auto_stop_buffer(&app, stop_origin),
        state::AutoAction::Restart => {
            // A restart already under way brings a fresh capture too.
            if CAPTURE_RESTARTING.swap(true, std::sync::atomic::Ordering::SeqCst) {
                log::info!("{reason} \u{2014} the capture is being restarted already");
                return;
            }
            let _restarting = state::FlagGuard::raise(&CAPTURE_RESTARTING);
            let state = app.state::<AppState>();
            // A recording running across the sleep or the dark screen keeps
            // its file whole; the buffer behind it starts over once it has
            // stopped (`restart_capture` leaves it alone).
            let restarted = state.restart_capture(|| {
                log::info!("{reason} \u{2014} the capture starts over");
                true
            });
            if let Err(err) = restarted {
                buffer_failed(&app, err);
            }
        }
        state::AutoAction::Nothing => {}
    });
}

/// One check's worth of [`state::LockSignals`], logged whenever the answer
/// changes — what the two signs said, and why the desktop was not ours, is the
/// first thing to read in a log where clips show the lock screen.
fn lock_signals() -> state::LockSignals {
    use std::sync::Mutex;
    use std::time::{Duration, SystemTime};
    /// The session's lock state and the desktop check, as last logged.
    type Signals = (Option<bool>, Result<(), String>);
    static LAST: Mutex<Option<Signals>> = Mutex::new(None);
    static LAST_CHECK: Mutex<Option<SystemTime>> = Mutex::new(None);

    let session = capture::session_locked();
    let desktop = capture::input_desktop();
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let now = (session, desktop.clone());
        if last.as_ref() != Some(&now) {
            log::info!(
                "lock screen: session {}, input desktop {}",
                match session {
                    Some(true) => "locked",
                    Some(false) => "unlocked",
                    None => "unknown",
                },
                match &desktop {
                    Ok(()) => "ours".to_string(),
                    Err(err) => format!("not ours ({err})"),
                },
            );
            *last = Some(now);
        }
    }
    // The checks run every two seconds; a gap much longer than that is the
    // machine asleep (or stopped in a debugger, which costs a restart).
    let woke = {
        let mut last = LAST_CHECK.lock().unwrap_or_else(|e| e.into_inner());
        let now = SystemTime::now();
        let gap = last
            .and_then(|before| now.duration_since(before).ok())
            .is_some_and(|gap| gap > Duration::from_secs(30));
        *last = Some(now);
        gap
    };
    if woke {
        log::info!("the checks paused for over 30 s \u{2014} the machine slept");
    }
    // Off and on again are counted where Windows reports them, so a display
    // back between two checks still shows here as a moved count.
    let display = capture::display_state();
    let display_back = {
        static LAST_BACK: Mutex<Option<u32>> = Mutex::new(None);
        let mut last = LAST_BACK.lock().unwrap_or_else(|e| e.into_inner());
        let moved = last.is_some_and(|before| before != display.back);
        *last = Some(display.back);
        moved
    };
    state::LockSignals {
        session: session == Some(true),
        secure_desktop: desktop.is_err(),
        woke,
        display_off: display.off,
        display_back,
    }
}

/// Clear away leftovers nobody needs any more.
///
/// `buffer/` dates from the time the buffer lay on disk as MPEG-TS segments. The
/// buffer has long since lived in memory, but anyone coming from an older
/// version drags those files along forever otherwise — on one test machine that
/// was 323 MB, and with a long buffer and a high bitrate quickly a multiple of
/// that.
///
/// `temp/` belongs to the muxer, which clears its intermediate files itself.
/// What is still lying here is a crashed run from earlier.
fn discard_leftovers() {
    // Cut tracks of transfers an earlier run never finished.
    let cuts = std::env::temp_dir().join("clippiboy-share");
    if cuts.is_dir() {
        match std::fs::remove_dir_all(&cuts) {
            Ok(()) => log::info!("cleared the cut tracks of unfinished transfers"),
            Err(err) => log::warn!("could not clear '{}': {err}", cuts.display()),
        }
    }
    for stale in ["buffer", "temp"] {
        let dir = config::data_dir().join(stale);
        if !dir.is_dir() {
            continue;
        }
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => log::info!("cleared leftovers from '{stale}'"),
            Err(err) => log::warn!("could not clear '{stale}': {err}"),
        }
    }
    discard_moved_aside();
}

/// Files an update moved aside because a dead process still held them (see
/// NSIS_HOOK_PREINSTALL in windows/hooks.nsh): `clippiboy.exe.old1`,
/// `SDL3.dll.old2`. One still held stays for the next start.
fn discard_moved_aside() {
    let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(std::path::Path::to_path_buf))
    else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !moved_aside(&name) {
            continue;
        }
        match std::fs::remove_file(entry.path()) {
            Ok(()) => log::info!("removed '{name}', moved aside by an update"),
            Err(err) => log::info!("'{name}' from an update is still held: {err}"),
        }
    }
}

/// `<name>.exe.old<n>` or `<name>.dll.old<n>` with one digit, as the installer
/// names them.
fn moved_aside(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some((stem, n)) = lower.rsplit_once(".old") else {
        return false;
    };
    n.len() == 1
        && n.as_bytes()[0].is_ascii_digit()
        && (stem.ends_with(".exe") || stem.ends_with(".dll"))
}

/// Argument Windows starts ClippiBoy with on sign-in.
pub const AUTOSTART_ARG: &str = "--autostart";

fn started_by_autostart() -> bool {
    std::env::args().any(|arg| arg == AUTOSTART_ARG)
}

/// Bring the Windows auto-start in line with the setting.
pub fn apply_autostart(app: &tauri::AppHandle, wanted: bool) {
    use tauri_plugin_autostart::ManagerExt;

    let manager = app.autolaunch();
    if manager.is_enabled().unwrap_or(false) == wanted {
        return;
    }
    let result = if wanted {
        manager.enable()
    } else {
        manager.disable()
    };
    if let Err(err) = result {
        log::warn!("could not set auto-start: {err}");
    }
}

/// Check a key combination before it lands in the config.
///
/// Accepts the shortcut parser's spelling (`Ctrl+Shift+S`, `Alt+F9`,
/// `Ctrl+Numpad1`) — and equally a single key like `F9` or `PrintScreen`. A key
/// without a modifier applies globally: bind `S` and you also save a clip while
/// typing a message. That is the user's decision, the UI warns about it — it is
/// no longer rejected here.
pub fn parse_hotkey(text: &str) -> Result<tauri_plugin_global_shortcut::Shortcut, String> {
    use std::str::FromStr;
    use tauri_plugin_global_shortcut::Shortcut;

    let text = text.trim();
    if text.is_empty() {
        return Err("No key combination is set.".into());
    }
    Shortcut::from_str(text).map_err(|_| format!("\"{text}\" is not a valid key combination."))
}

/// Do what a hotkey is bound to — a keyboard combination, a mouse button or
/// a controller binding. `opener` says what fired it, which matters to the
/// console alone: whether Windows will let it take the focus, and whether
/// it should ask (`console::open`).
pub fn run_hotkey(app: &tauri::AppHandle, action: inputpoll::Action, opener: console::Opener) {
    use inputpoll::Action;

    match action {
        Action::SaveClip => {
            let app = app.clone();
            // Muxing takes a moment — do not do it on the hotkey thread.
            std::thread::spawn(move || {
                let _ = save_clip_and_notify(&app, None);
            });
        }
        Action::Screenshot => {
            let app = app.clone();
            // Reading the picture back off the GPU and writing the PNG takes a
            // few hundred milliseconds — not on the hotkey thread.
            std::thread::spawn(move || {
                let _ = take_screenshot_and_notify(&app);
            });
        }
        Action::Console => {
            // Showing a window belongs on the main thread; the hotkey
            // arrives on one of its own.
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || console::toggle(&handle, opener));
        }
        Action::Record => {
            let app = app.clone();
            // Stopping writes the whole recording out — not on the hotkey thread.
            std::thread::spawn(move || toggle_recording_and_notify(&app));
        }
        Action::Mark => {
            // Quick, but the banner waits on the main thread.
            let app = app.clone();
            std::thread::spawn(move || {
                let _ = mark_moment_and_notify(&app);
            });
        }
        Action::ToggleBuffer => {
            // On a thread of its own, like every other hotkey. Run on the main
            // thread, starting or stopping the capture froze every window
            // until it was done — and gave a worker waiting on the main thread
            // the chance to deadlock.
            let app = app.clone();
            std::thread::spawn(move || toggle_buffer_and_notify(&app));
        }
    }
}

/// Register the global hotkeys (save, screenshot, recording, buffer on/off,
/// console, marker).
///
/// Called at startup and after every change. Hence unregistering everything
/// first: otherwise the old assignment would stay active as well. An empty
/// assignment is an unbound action and is skipped.
///
/// Keyboard combinations go to `RegisterHotKey`, once per combination even
/// when it is bound tapped and held; mouse buttons and controller combos go to
/// the poll thread (`inputpoll`). Either way the press lands in one table that
/// decides between tap and hold (`bindings`). Controller bindings come from the
/// profiles (`AppConfig::pad_profiles`), each pad going by its type's or the
/// one for all.
pub fn register_hotkeys(app: &tauri::AppHandle) -> Result<(), String> {
    use bindings::Trigger;
    use inputpoll::Action;
    use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

    let config = app.state::<AppState>().config_snapshot();
    let shortcuts = app.global_shortcut();
    if let Err(err) = shortcuts.unregister_all() {
        log::warn!("could not unregister the old hotkeys: {err}");
    }

    // Unbound while the console is switched off.
    let console = if config.console_enabled {
        [
            config.console_hotkey.as_str(),
            config.console_hotkey_alt.as_str(),
        ]
    } else {
        ["", ""]
    };
    // Each action twice: the first binding and the second beside it.
    let assigned = [
        (Action::SaveClip, config.save_clip_hotkey.as_str()),
        (Action::SaveClip, config.save_clip_hotkey_alt.as_str()),
        (Action::Screenshot, config.screenshot_hotkey.as_str()),
        (Action::Screenshot, config.screenshot_hotkey_alt.as_str()),
        (Action::Console, console[0]),
        (Action::Console, console[1]),
        (Action::Record, config.record_hotkey.as_str()),
        (Action::Record, config.record_hotkey_alt.as_str()),
        (Action::ToggleBuffer, config.toggle_buffer_hotkey.as_str()),
        (
            Action::ToggleBuffer,
            config.toggle_buffer_hotkey_alt.as_str(),
        ),
        (Action::Mark, config.mark_hotkey.as_str()),
        (Action::Mark, config.mark_hotkey_alt.as_str()),
    ];

    let mut failed: Vec<String> = Vec::new();
    let mut table = bindings::Table::default();
    // Each keyboard combination once, by its id, with how it was written.
    let mut keys: Vec<(u32, String)> = Vec::new();
    for (action, text) in assigned {
        if text.trim().is_empty() {
            continue;
        }
        let binding = match bindings::parse(text) {
            Ok(binding) => binding,
            Err(err) => {
                log::warn!("could not register hotkey '{text}': {err}");
                failed.push(text.to_string());
                continue;
            }
        };
        match &binding.trigger {
            Trigger::Key(combo) => match parse_hotkey(combo) {
                Ok(shortcut) => {
                    let id = shortcut.id();
                    let vk = bindings::vk_of(&shortcut.key.to_string());
                    table.bind_key(id, vk, binding.mode, action);
                    if !keys.iter().any(|(known, _)| *known == id) {
                        keys.push((id, combo.clone()));
                    }
                }
                Err(err) => {
                    log::warn!("could not register hotkey '{text}': {err}");
                    failed.push(text.to_string());
                }
            },
            Trigger::Mouse(button, mods) => table.bind_mouse(*button, *mods, binding.mode, action),
            // Controller bindings live in the profiles below; one left here
            // by hand would go nowhere a pad is read for.
            Trigger::Pad(_) => {
                log::warn!("hotkey '{text}' ignored: controller bindings go in a profile")
            }
        }
    }

    // The controller profiles, each fed only by the pads that go by it.
    for (profile, set) in config.pad_profiles.present() {
        table.add_profile(profile);
        for action in Action::ALL {
            if action == Action::Console && !config.console_enabled {
                continue;
            }
            let text = set.get(action);
            if text.trim().is_empty() {
                continue;
            }
            match bindings::parse(text) {
                Ok(binding) => match binding.trigger {
                    Trigger::Pad(mask) => table.bind_pad(profile, mask, binding.mode, action),
                    _ => log::warn!("controller binding '{text}' ignored: not a controller's"),
                },
                Err(err) => {
                    log::warn!("could not register hotkey '{text}': {err}");
                    failed.push(text.to_string());
                }
            }
        }
    }

    for (id, combo) in keys {
        if let Err(err) = shortcuts.on_shortcut(combo.as_str(), move |app, _shortcut, event| {
            inputpoll::key(app, id, event.state() == ShortcutState::Pressed);
        }) {
            log::warn!("could not register hotkey '{combo}': {err}");
            failed.push(combo);
        }
    }
    inputpoll::install(table);

    match failed.len() {
        0 => Ok(()),
        // Windows only reports "already taken" — practically always another
        // program holding the same combination.
        _ => Err(format!(
            "{} is already taken by another program.",
            failed.join(" and ")
        )),
    }
}

/// Is anybody looking at this window?
///
/// While a game runs the main window is normally closed to the tray, and a
/// hidden window has no use for twenty level readings a second. It costs more
/// than it sounds: each one crosses into the webview, is parsed, and puts the
/// mixer's bars through another round — on the same machine that is meant to be
/// encoding.
///
/// The console over the game is asked the same question, for the same reason
/// and with one difference that matters: it is never destroyed, only hidden
/// (`console::close`). Its mere existence therefore says nothing about whether
/// anybody can see it — only `is_visible` does.
fn window_awake(app: &tauri::AppHandle, label: &str) -> bool {
    let Some(window) = app.get_webview_window(label) else {
        return false;
    };
    window.is_visible().unwrap_or(true) && !window.is_minimized().unwrap_or(false)
}

/// Wie viel auf dem Clip-Laufwerk frei ist, in den Zustand geschrieben.
///
/// Hier und nur hier: der Aufruf kann auf einem getrennten Netzlaufwerk
/// sekundenlang stehen bleiben, und dieser Faden darf das — der, auf dem
/// `engine_status` beantwortet wird, nicht (siehe `disk.rs`).
fn refresh_free_bytes(state: &AppState) {
    let dir = state.config_snapshot().clip_dir;
    let free = disk::free_bytes(std::path::Path::new(&dir)).unwrap_or(0);
    state
        .free_bytes
        .store(free, std::sync::atomic::Ordering::Relaxed);
}

/// See the call on the two-second tick. One at a time: a check still hanging
/// in a driver is not joined by a second one every two seconds.
fn check_sources_async(handle: &tauri::AppHandle, game_held: bool) {
    static CHECKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if CHECKING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let handle = handle.clone();
    std::thread::spawn(move || {
        let _checking = state::FlagGuard::raise(&CHECKING);
        check_sources(&handle, game_held);
    });
}

fn check_sources(handle: &tauri::AppHandle, game_held: bool) {
    let state = handle.state::<AppState>();
    {
        let sources = state.config_snapshot().sources;
        let devices = audio::devices::list_devices();
        // A device back under another id is taken up again, and every device
        // source keeps the name to find it by. Read again right before the
        // write, as below, so an edit made meanwhile is never overwritten.
        let rebinds = audio::device_rebinds(&sources, &devices);
        let names = audio::device_names(&sources, &devices);
        for (id, change) in rebinds
            .into_iter()
            .map(|(id, device)| (id, Ok::<String, String>(device)))
            .chain(names.into_iter().map(|(id, name)| (id, Err(name))))
        {
            let now = state.config_snapshot().sources;
            let Some(mut source) = now.into_iter().find(|s| s.id == id) else {
                continue;
            };
            match change {
                Ok(device) => {
                    log::info!(
                        "audio source '{}': its device is back under another id — following it",
                        source.label
                    );
                    match &mut source.kind {
                        model::SourceKind::OutputDevice { device_id }
                        | model::SourceKind::InputDevice { device_id } => *device_id = device,
                        _ => continue,
                    }
                }
                Err(name) => source.device_name = Some(name),
            }
            if let Ok(config) = state.update_source(source, None) {
                commands::tell_main(handle, &config);
            }
        }
        let mut notes =
            audio::configuration_warnings(&sources, &devices, game_held, state.is_buffering());
        *state.audio_gone.lock() = audio::disconnected(&sources, &devices);
        // The ones for the mixer's rows alone (`audio::Note`).
        let mut mixer_notes = std::collections::HashMap::new();
        mixer_notes.extend(audio::duplicate_device_notes(&sources, &devices));
        // One process snapshot, and only where an application source
        // asks for it.
        if sources.iter().any(|s| {
            s.enabled
                && matches!(
                    s.kind,
                    model::SourceKind::Game | model::SourceKind::Process { .. }
                )
        }) {
            let tree = audio::devices::process_tree();
            let own = std::process::id();
            for (id, note) in audio::missing_app_notes(
                &sources,
                state.game_pid(),
                &tree,
                own,
                state.is_buffering(),
            ) {
                if note.mixer_only {
                    mixer_notes.insert(id, note.text);
                } else {
                    notes.insert(id, note.text);
                }
            }
            // A source an older version stored under a web view's
            // name follows its host application from now on — read
            // again right before the write, so an edit made since
            // the snapshot is never overwritten with a stale copy.
            for (id, pid, exe, label) in
                audio::helper_migrations(&sources, &tree, own, audio::app_capture_ok())
            {
                let Some(before) = sources.iter().find(|s| s.id == id) else {
                    continue;
                };
                let now = state.config_snapshot().sources;
                let Some(source) = audio::migrated_source(
                    before,
                    now.iter().find(|s| s.id == id),
                    pid,
                    exe,
                    label,
                ) else {
                    continue;
                };
                if let Ok(config) = state.update_source(source, None) {
                    commands::tell_main(handle, &config);
                }
            }
        }
        notes.extend(audio::app_capture_notes(&sources, audio::app_capture_ok()));
        notes.extend(audio::microphone_notes(
            &sources,
            audio::devices::microphone_blocked(),
        ));
        *state.source_notes.lock() = notes;
        *state.mixer_notes.lock() = mixer_notes;
    }
}

/// Below this much free room a recording does not start at all.
pub const RECORDING_MIN_START_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// What has to stay free beyond the recording itself: stopping writes the
/// finished file next to the working folder before that is cleared away, so it
/// needs about the recording's size once more.
const RECORDING_SPARE_BYTES: u64 = 512 * 1024 * 1024;

/// Keep a running recording from filling the drive.
///
/// Asked every ten seconds, right after the free room is read. Once the room
/// would no longer hold the finished file twice over, a banner says so; once it
/// would hardly hold it once, the recording is stopped — later, the stop itself
/// would fail for want of room, and the recording would only come back on the
/// next start.
fn guard_recording_room(app: &tauri::AppHandle) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static WARNED: AtomicBool = AtomicBool::new(false);
    static STOPPING: AtomicBool = AtomicBool::new(false);

    let state = app.state::<AppState>();
    if !state.is_recording() {
        WARNED.store(false, Ordering::Relaxed);
        return;
    }
    let free = state.free_bytes.load(Ordering::Relaxed);
    if free == 0 {
        return;
    }
    let Some(needed) = state.recording_room_needed() else {
        return;
    };
    if free < needed + RECORDING_SPARE_BYTES {
        if STOPPING.swap(true, Ordering::Relaxed) {
            return;
        }
        log::warn!("recording stopped: {free} bytes free, about {needed} needed to save it");
        let app = app.clone();
        std::thread::spawn(move || {
            let saved = stop_recording_and_notify(&app);
            if saved.is_ok() {
                overlay::show(
                    &app,
                    Banner::new(BannerEvent::RecordingCutShort, "Recording stopped")
                        .detail("The clip drive is almost full — it was saved while it still fit"),
                );
            }
            STOPPING.store(false, Ordering::Relaxed);
        });
    } else if free < 2 * needed + RECORDING_MIN_START_BYTES && !WARNED.swap(true, Ordering::Relaxed)
    {
        sounds::play(app, SoundKind::Error);
        overlay::show(
            app,
            Banner::new(BannerEvent::DriveFilling, "Clip drive filling up").detail(format!(
                "{} left — saving the recording needs as much again",
                format::size(free)
            )),
        );
    }
}

/// Say once per drop below the line that the clip drive runs low
/// (`room::low_line`): over the game when one is in front. The main window's
/// card (`EngineStatus::low_space`) waits either way.
fn watch_room(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    let free = state.free_bytes.load(std::sync::atomic::Ordering::Relaxed);
    let config = state.config_snapshot();
    // Rough: quality mode ignores the bitrate, so this is the bitrate-mode size.
    let clip = room::clip_bytes(
        config.recording.bitrate_kbps,
        config::effective_clip_seconds(&config.buffer),
    );
    let line = room::low_line(clip);
    if !state.low_space.lock().observe(free, line) {
        return;
    }
    let drive = room::drive_label(&config.clip_dir);
    log::warn!(
        "the clip drive {drive} is running low: {} free, the line is {}",
        format::size(free),
        format::size(line)
    );
    if state.current_game.lock().is_none() {
        return;
    }
    let trash: u64 = clips::with_library(&state.library, |lib| lib.trashed())
        .and_then(std::result::Result::ok)
        .unwrap_or_default()
        .iter()
        .map(|trashed| trashed.clip.size_bytes)
        .sum();
    let mut lines = vec![format!("{} left on {drive}", format::size(free))];
    if trash > 0 {
        lines.push(format!("{} in Recently deleted", format::size(trash)));
    }
    overlay::show(
        app,
        Banner::new(BannerEvent::DriveFull, "Clip drive almost full").lines(&lines),
    );
}

/// Set on each round of the buffer automation: the screen cannot be trusted
/// right now — locked, the secure desktop in front, just woken, the display
/// off or just back on.
static SCREEN_DARK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Say so when recording breaks on its own — `health` has what counts and
/// what keeps it quiet; this gathers the look and does the talking. On the
/// two-second tick, after the automation and the watchers have had their go.
fn watch_health(app: &tauri::AppHandle, playing: bool) {
    use std::sync::atomic::Ordering;
    let state = app.state::<AppState>();
    if state.quitting.load(Ordering::SeqCst) {
        return;
    }
    let config = state.config_snapshot();
    let errored: Vec<String> = state.audio.errors().into_keys().collect();
    let gone = state.audio_gone.lock().clone();
    let check = health::Check {
        busy: AUTO_STARTING.load(Ordering::SeqCst)
            || CAPTURE_RESTARTING.load(Ordering::SeqCst)
            || state.restarts.busy()
            // A recording's stop, which may bring the buffer a fresh capture.
            || (state.recording_or_closing() && !state.is_recording()),
        dark: SCREEN_DARK.load(Ordering::SeqCst)
            || state.auto.screen_locked()
            || state.auto.display_pending(),
        buffer_on: state.status.lock().buffer_active,
        by_hand: state.auto.by_hand(),
        held_off: state.auto.held_off(),
        auto_start: config.buffer.auto_start,
        only_in_game: config.only_buffer_in_game,
        playing,
        broken_audio: health::broken_audio(&config.sources, &errored, &gone),
        video_stalled: video_stalled(&state),
    };
    let verdict = state.health.lock().check(
        &check,
        config.overlay.warn_on_trouble,
        std::time::Instant::now(),
    );
    let label = |id: &str| {
        config
            .sources
            .iter()
            .find(|source| source.id == id)
            .map(|source| source.label.clone())
            .unwrap_or_else(|| id.to_string())
    };
    *state.trouble.lock() = health::troubles(&verdict.showing, label);
    let said = health::troubles(&verdict.announce, label);
    let Some(banner) = health::banner(&said) else {
        return;
    };
    for trouble in &said {
        log::warn!(
            "recording broke: {} \u{2014} {}",
            trouble.title,
            trouble.detail
        );
        notify(
            app,
            "error",
            format!("{}: {}", trouble.title, trouble.detail),
        );
    }
    // One banner stands at a time: it carries every cause said on this tick.
    sounds::play(app, SoundKind::Error);
    overlay::show(app, banner);
}

/// Sends levels (20 Hz) and status data (1 Hz) to the UI.
fn spawn_ui_updates(app: &tauri::AppHandle) {
    let handle = app.clone();
    std::thread::spawn(move || {
        // Einmal vorweg, sonst stünde die Zeile in der Konsole die ersten zehn
        // Sekunden ohne den freien Platz da.
        refresh_free_bytes(&handle.state::<AppState>());
        let mut tick: u32 = 0;
        // Wer zuhört, wird zweimal die Sekunde nachgeschlagen, nicht zwanzigmal:
        // `window_awake` fragt über den Haupt-Faden und wartet dort auf Antwort.
        // Zwanzigmal die Sekunde hieße achtzig Wartezeiten, und hängt der
        // Haupt-Faden gerade an einem Dateidialog, stünden Spielerkennung,
        // Puffer-Automatik und Bildschirm-Wächter mit ihm. Ein Fenster taucht
        // nicht schneller auf, als eine halbe Sekunde später Pegel zu schicken.
        let mut watched = false;
        let mut console_watched = false;
        let mut memory_watch = memory::Watch::default();
        let mut keep_open = audio::KeepOpen::default();
        loop {
            std::thread::sleep(Duration::from_millis(50));
            let state = handle.state::<AppState>();
            let sources = state.config_snapshot().sources;
            // Only worked out when somebody can see them. Reading the levels is
            // cheap; the trip into the webview twenty times a second is not, and
            // the banner never wanted them at all — hence `emit_to` rather than
            // the broadcast this used to be.
            //
            // Das Ton-Panel der Konsole zeigt dieselben Pegel. Es ist der eine
            // Ort, an dem man sie mitten im Spiel braucht — und der einzige
            // Grund, warum der Strom überhaupt ein zweites Ziel bekommt. Er
            // hängt an der Sichtbarkeit: steht die Konsole nur versteckt herum,
            // hört ihr niemand zu, und zwanzig Pakete die Sekunde in ein
            // unsichtbares Fenster sind genau der Aufwand, den `emit_to` hier
            // vermeiden soll.
            if tick.is_multiple_of(10) {
                watched = window_awake(&handle, "main");
                console_watched = window_awake(&handle, console::LABEL);
            }
            // The sources run only while something needs them: the buffer, a
            // recording, or a window that shows their levels. Set only from
            // the state read here: a start that opened them meanwhile wins.
            let live = state.audio.is_live();
            let wanted = keep_open.wanted(
                std::time::Instant::now(),
                state.audio_needed() || watched || console_watched,
                state.audio_in_transition(),
                live,
            );
            state.audio.set_live_from(live, wanted);
            let logging = std::env::var("CLIPPIBOY_LOG_LEVELS").is_ok();
            if watched || console_watched || logging {
                let levels = state.audio.levels(&sources);
                if watched {
                    let _ = handle.emit_to("main", &levels_event("main"), &levels.sources);
                    // The whole clip for the mixer's "In your clip" row, as an
                    // event of its own: the per-source map stays what the
                    // console reads, with nothing in it that is not a source.
                    let _ = handle.emit_to("main", MIX_EVENT, levels.mix);
                }
                if console_watched {
                    let _ = handle.emit_to(
                        console::LABEL,
                        &levels_event(console::LABEL),
                        &levels.sources,
                    );
                }
                // Diagnostics: with CLIPPIBOY_LOG_LEVELS=1 the levels get logged.
                if tick.is_multiple_of(20) && logging {
                    let summary: Vec<String> = levels
                        .sources
                        .iter()
                        .map(|(id, level)| format!("{id}={level:.3}"))
                        .collect();
                    log::info!("Pegel: {}", summary.join(" "));
                }
            }

            tick += 1;
            // Every 10 s: retry sources that failed to start. A headset that was
            // not plugged in at program start would otherwise not run along until
            // the next restart.
            if tick.is_multiple_of(200) {
                state
                    .audio
                    .retry_failed(state.config_snapshot().sources, state.game_pid());
                // Im selben Takt der freie Platz. Er wandert langsam — ein Clip
                // alle paar Minuten —, und öfter zu fragen hieße, öfter auf
                // einem Netzlaufwerk stehen zu bleiben.
                refresh_free_bytes(&state);
                guard_recording_room(&handle);
                watch_room(&handle);
            }
            // Every 2 s, look which game is running in the foreground.
            if tick.is_multiple_of(40) {
                let tick_game = state.track_game();
                friends::set_game(&handle, tick_game.held.as_deref(), tick_game.playing);
                // Whatever moved — the game to a new process, an application
                // that started playing and now belongs in the leftovers — the
                // streams follow. The enumerating and rebuilding happens on a
                // thread of its own; the levels above run on this one.
                state
                    .audio
                    .refresh_async(state.config_snapshot().sources, state.game_pid());
                // What is wrong with the sources as configured — a device that
                // is gone, one moved to another port, one Windows no longer
                // plays on. On a thread of its own: it enumerates the endpoints
                // and the processes, and a hanging audio driver (a mixer
                // daemon restarting) held game detection, the automatic buffer
                // and every warning on this thread for as long as it hung.
                check_sources_async(&handle, tick_game.held.is_some());
                apply_auto_buffer(&handle, tick_game.playing, tick_game.held.is_some());
                // The windows first: the buffer's restart announces itself with
                // a banner, and that should already stand on the right screen.
                watch_monitors(&handle);
                watch_screen(&handle);
                watch_stall(&handle);
                watch_encoder(&handle);
                // Last: what the automation and the watchers could not mend.
                watch_health(&handle, tick_game.playing);
            }
            // If the recording reports a problem, somebody has to hear about it.
            // Without this the app appears to keep buffering, and only pressing
            // "Save clip" brings to light that nothing has arrived for minutes.
            if tick.is_multiple_of(20) {
                let trouble = state
                    .shared
                    .lock()
                    .as_ref()
                    .and_then(|shared| shared.take_unseen_error());
                if let Some(err) = trouble {
                    notify(&handle, "error", err.clone());
                    sounds::play(&handle, SoundKind::Error);
                    overlay::show(
                        &handle,
                        Banner::new(BannerEvent::CaptureBroke, "Recording disrupted").detail(err),
                    );
                }
                // The cam follows the buffer and the lock screen from here,
                // once a second; a settings write reconciles it at once.
                state.reconcile_cam();
                if let Some(err) = state.camera.take_unseen_error() {
                    notify(&handle, "error", err.clone());
                    overlay::show(
                        &handle,
                        Banner::new(BannerEvent::CameraStopped, "Camera stopped").detail(err),
                    );
                }
                // The recording cannot write any more — a full disk, most
                // likely. Stop it while what is there is still whole. Once:
                // the failure stays set until the stop has closed the
                // recording, and that can take longer than a second (CORE-13).
                // Free again as soon as no failing recording is left — the
                // close, not the long write-out after it — so a next one that
                // fails meanwhile is stopped too.
                static STOPPING_FOR_FAILURE: std::sync::atomic::AtomicBool =
                    std::sync::atomic::AtomicBool::new(false);
                match state.recording_failure() {
                    Some(err) => {
                        if !STOPPING_FOR_FAILURE.swap(true, std::sync::atomic::Ordering::SeqCst) {
                            let err = room::explain(&err, &state.config_snapshot().clip_dir);
                            notify(&handle, "error", format!("Recording stopped: {err}"));
                            let handle = handle.clone();
                            std::thread::spawn(move || {
                                let _stopping = state::FlagGuard::raise(&STOPPING_FOR_FAILURE);
                                let _ = stop_recording_and_notify(&handle);
                            });
                        }
                    }
                    None => STOPPING_FOR_FAILURE.store(false, std::sync::atomic::Ordering::SeqCst),
                }
            }
            // Every 5 s while something is recording: what the pipeline is
            // really doing. One line, at info, so a log sent back from a machine
            // we cannot reach tells us whether the encoder kept up — instead of
            // us having to take "it lags" as the whole report.
            if tick.is_multiple_of(100) {
                let line = state
                    .shared
                    .lock()
                    .as_ref()
                    .map(|shared| shared.health_line());
                if let Some(line) = line {
                    log::info!("{line}");
                }
                if let Some(line) = state.camera.health_line() {
                    log::info!("{line}");
                }
                if let Some(line) = memory::read().and_then(|now| memory_watch.line(now)) {
                    log::info!("{line}");
                }
                state.vcam.heartbeat(state.camera.shared());
            }
            if tick.is_multiple_of(20) {
                // Erst messen, dann lesen: die Bildrate ist eine Rate, und das
                // Intervall dafür darf nur dieser eine Aufrufer verbrauchen.
                state.sample_fps();
                let status = state.status_snapshot();
                tray::refresh(&handle, &status);
                let _ = handle.emit("engine-status", status);
                let _ = handle.emit("audio-errors", state.audio.errors());
                // The engine's own notices and the ones about how the sources
                // are set up, in one map — `SourceTrouble` reads a single
                // channel and should not have to learn about a second.
                let mut warnings = state.audio.warnings(&sources);
                warnings.extend(
                    state
                        .source_notes
                        .lock()
                        .iter()
                        .map(|(id, note)| (id.clone(), note.clone())),
                );
                let _ = handle.emit("audio-warnings", warnings);
                // The rest only the main window shows, in the mixer's rows:
                // notes that are no trouble (an application closed for now)
                // and what each source taps — the latter costs a process
                // snapshot, so only while that window can be seen.
                if watched {
                    let _ = handle.emit("audio-notes", state.mixer_notes.lock().clone());
                    let taps = state.audio.taps();
                    let named = if taps.is_empty() {
                        Default::default()
                    } else {
                        audio::name_taps(&taps, &audio::devices::process_tree())
                    };
                    let _ = handle.emit("audio-taps", named);
                }
            }
        }
    });
}

/// Grant the configured clip folder to the `asset:` protocol.
///
/// Without it the player plays nothing from there: the asset scope in
/// `tauri.conf.json` is empty, every folder a window loads from is granted
/// here while running.
///
/// Checked as the folder really is: Tauri grants the resolved form as well, so
/// `D:\clips\..` or a junction onto `D:\` would open the whole drive.
pub fn allow_clip_dir(app: &tauri::AppHandle, dir: &str) {
    let Some(real) = grant_target(dir) else {
        log::warn!("clip folder '{dir}' is not granted to the player: it is a whole drive");
        return;
    };
    if let Err(err) = app.asset_protocol_scope().allow_directory(&real, true) {
        log::warn!("clip folder '{dir}' is not granted to the player: {err}");
    }
}

/// The folder [`allow_clip_dir`] grants for `dir`: resolved, or `None` when
/// either form of it is a whole drive.
fn grant_target(dir: &str) -> Option<std::path::PathBuf> {
    let real = dunce::canonicalize(dir).unwrap_or_else(|_| std::path::PathBuf::from(dir));
    (grantable_dir(std::path::Path::new(dir)) && grantable_dir(&real)).then_some(real)
}

/// A folder the player may be granted in full: absolute, not a whole drive,
/// and without `..` or `.`, which only show what they point to once resolved.
pub fn grantable_dir(path: &std::path::Path) -> bool {
    use std::path::Component;
    path.is_absolute()
        && path.parent().is_some()
        && path
            .components()
            .all(|part| !matches!(part, Component::ParentDir | Component::CurDir))
}

/// The folders in the data directory the windows load files from, granted
/// at setup: they are local, so resolving them never waits on a disk.
///
/// The preview folder holds the throwaway files (waveforms, track previews of
/// clips without stored tracks). The individual tracks, by contrast, are the
/// master copy of the mix and stay put — the player plays them straight from
/// there. The thumbnails live here rather than in the user's folder. And the
/// originals store: a trimmed clip's untouched recording is never played back
/// from it — but a screenshot's is: while it is being annotated, that is the
/// very picture on the stage.
fn asset_data_dirs() -> [std::path::PathBuf; 4] {
    [preview::dir(), stems::root(), thumbs::dir(), edit::root()]
}

/// Grant the folders older clips live in as well.
///
/// Whoever changes the storage location leaves their existing clips elsewhere —
/// without this, half the gallery would be a black frame on the next start.
///
/// Resolving a folder asks the disk, so this runs on the library thread.
fn allow_existing_clip_dirs(app: &tauri::AppHandle, clips: &[model::Clip]) {
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for clip in clips {
        let Some(dir) = std::path::Path::new(&clip.path).parent() else {
            continue;
        };
        let dir = dir.to_string_lossy().to_string();
        if seen.insert(dir.clone()) {
            allow_clip_dir(app, &dir);
        }
    }
}

/// The start-up passes over the library, in this order, on a thread of their
/// own: the other clip folders granted to the player, `edit::repair`, the
/// thumbnail move, the game names, the filing. One thread, so none of them
/// rewrites a file another one is moving; each takes a clip's lock and the
/// library only for that clip. The sweep, the recovery and the originals store
/// they sit beside work on scratch names and new ids, not on these clips; the
/// sweep's turn in the clip folder waits for them, as their recoveries take
/// over scratch files it would otherwise delete.
/// Emits `clips-changed` right after the clip folders are granted (a player
/// opened before that retries its file then), after every pass that changed
/// something, and once more at the end, so a gallery that read the list half
/// way reads it again.
fn maintain_library(app: &tauri::AppHandle) {
    use std::sync::atomic::Ordering;

    /// On any exit, a panic included: the passes count as finished and the
    /// gallery reads the list once more.
    struct Finished(tauri::AppHandle);
    impl Drop for Finished {
        fn drop(&mut self) {
            clips::PASSES_RUNNING.store(false, Ordering::SeqCst);
            let _ = self.0.emit("clips-changed", ());
        }
    }

    clips::PASSES_RUNNING.store(true, Ordering::SeqCst);
    let spawned = std::thread::Builder::new()
        .name("clippiboy-library".into())
        .spawn({
            let app = app.clone();
            move || {
                let _finished = Finished(app.clone());
                let state = app.state::<AppState>();
                let clip_dir = state.config_snapshot().clip_dir;
                // The folder the clips are filed into first, then the older ones.
                allow_clip_dir(&app, &clip_dir);
                let listed = clips::with_library(&state.library, |lib| lib.list());
                if let Some(Ok(rows)) = &listed {
                    allow_existing_clip_dirs(&app, rows);
                }
                drop(listed);
                // The asset scope holds nothing else (`tauri.conf.json`): a window
                // that read the list before these grants reads it again now.
                let _ = app.emit("clips-changed", ());
                // After a pass that changed something, the gallery learns of it
                // at once rather than at the very end.
                let announce = |changed: usize| {
                    if changed > 0 {
                        let _ = app.emit("clips-changed", ());
                    }
                };
                announce(edit::repair(&state.library));
                // A cam that was on its way when the app last stopped: put the
                // clean clip back, finish a swap, or composite again.
                announce(composite::recover(&state.library));
                // A recording whose camera was being burned in.
                announce(reccam::recover(&state.library));
                // Pictures from older versions still sit next to the videos.
                announce(thumbs::migrate(&state.library));
                // Game names first, folders second: a name that differs only in
                // characters nobody can see has to become the one name before
                // `tidy` works out where its clips belong — otherwise it would
                // dutifully file them into the four folders they came from.
                announce(filing::normalize_games(&state.library));
                // And whatever has not found its way into its game folder since
                // last time moves there now.
                announce(filing::tidy(&state.library, &clip_dir));
            }
        });
    if let Err(err) = spawned {
        log::warn!("the library passes could not start: {err}");
        clips::PASSES_RUNNING.store(false, Ordering::SeqCst);
    }
}

/// Hide the window instead of closing it — the app lives on in the tray.
fn hide_to_tray(window: &tauri::Window) {
    let _ = window.hide();
    // A clip left playing would go on sounding from nowhere (`src/lib/hidden.ts`).
    let _ = window.emit("main-hidden", ());

    let app = window.app_handle();
    let state = app.state::<AppState>();
    {
        // Only set and persist the flag — `replace_config` would reapply the
        // audio sources and disturb a recording in progress.
        let mut config = state.config.lock();
        if config.tray_hint_shown {
            return;
        }
        config.tray_hint_shown = true;
        state.note_direct_write(&mut config);
        if let Err(err) = config::save(&config) {
            log::warn!("could not remember the tray hint: {err}");
        }
    }
    overlay::show(
        app,
        Banner::new(BannerEvent::KeepsRunning, "ClippiBoy keeps running")
            .detail("Reopen it from the tray icon"),
    );
}

/// Whether no other ClippiBoy is running, asked before anything touches a
/// file. Single-instance answers the same question, but only once the builder
/// runs — after the log has been set up and the state built. The name is our
/// own, so the plugin's mutex is left alone.
#[cfg(windows)]
fn first_instance() -> bool {
    claim_name("Local\\gg.clippiboy.app-first")
}

/// Take the named mutex `name`; false when it is taken already.
#[cfg(windows)]
fn claim_name(name: &str) -> bool {
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;
    let wide = crate::winutil::wide(name);
    // The handle is never closed: the name stays taken for as long as this runs.
    match unsafe { CreateMutexW(None, false, windows::core::PCWSTR(wide.as_ptr())) } {
        Ok(_) => (unsafe { GetLastError() }) != ERROR_ALREADY_EXISTS,
        // Cannot tell: behave as the first, as before.
        Err(_) => true,
    }
}

#[cfg(not(windows))]
fn first_instance() -> bool {
    true
}

/// `clippiboy.exe --encoder-trial …`: try one encoder and exit, before
/// anything of the app is started — see [`mft::trial_main`]. Returns when the
/// arguments ask for no trial.
#[cfg(windows)]
pub fn encoder_trial_or_continue() {
    let args: Vec<String> = std::env::args().collect();
    let _ = mft::trial_main(&args);
}

#[cfg(not(windows))]
pub fn encoder_trial_or_continue() {}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let first = first_instance();
    logging::init(first);

    let app = tauri::Builder::default()
        // First of all the plugins on purpose: a second start must find out
        // that it is one before it has set anything up (the log and the state
        // above already asked `first_instance`). It hands its arguments
        // over here and then ends itself — the window that is already there
        // comes up instead of a second one that would fight the first over
        // hotkeys, tray icon and the replay buffer.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            // Except when the second start is the auto-start one: that one is
            // supposed to stay in the tray, not tear a window open.
            if args.iter().any(|arg| arg == AUTOSTART_ARG) {
                return;
            }
            tray::show_main_window(app);
        }))
        // After single-instance on purpose: a `clippiboy://` link starts a
        // second process, which hands the link over and ends itself.
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        // The argument lands in the auto-start shortcut: only then does
        // ClippiBoy start straight into the tray without opening the window.
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![AUTOSTART_ARG]),
        ))
        .manage(updater::Pending::default())
        // A second start builds its state without reading the config or the
        // clip database: single-instance ends it a moment later.
        .manage(AppState::new(first))
        // Here rather than in `setup`: the page asks for the transfers as soon
        // as it loads, and that can beat the three seconds `setup` takes.
        .manage(share::Share::default())
        .manage(outbox::Outbox::default())
        .manage(reactions::Reactions::default())
        // The same for the friends list, which the page asks for on load too.
        .manage(friends::Friends::default())
        .setup(move |app| {
            let handle = app.handle();
            // Only the start that got past single-instance gets here — also one
            // that found another ClippiBoy running a moment ago, which quit
            // since. That one is the app now: the log file and the settings it
            // left alone are its own.
            logging::attach_file();
            if !first {
                app.state::<AppState>().load_late();
            }
            // The main window is made hidden (tauri.conf.json). The auto-start
            // leaves it in the tray; the first start of a version opens it
            // after the intro, every other start at once. The intro comes
            // first of all: it is what the start looks like.
            let held_back = started_by_autostart() || (intro::due(handle) && intro::start(handle));
            // Before anything reads the recording settings: put the saved screen
            // back together. `\\.\DISPLAY2` is handed out by enumeration order
            // at boot, so after a restart it can name a different panel than it
            // did yesterday — the identity saved beside it says which one was
            // meant, and the device name is corrected from it here.
            repair_screens(app.handle());
            // The sources run from startup — that is the only way the mixer
            // shows real levels even before the buffer is active. On a thread of
            // its own: a device that does not answer holds a stream's start up
            // to five seconds, and the window must not wait for it.
            app.state::<AppState>().apply_audio();
            let config = app.state::<AppState>().config_snapshot();
            // The clip folder is granted on the library thread: resolving it asks
            // the disk, which may be asleep or a share that is gone.
            discard_leftovers();
            // Throwaway files from an old session: clear first, then grant.
            preview::clear();
            for dir in asset_data_dirs() {
                let _ = std::fs::create_dir_all(&dir);
                allow_clip_dir(handle, &dir.to_string_lossy());
            }
            // The passes over the library touch every clip's file — on a thread
            // of its own, so a clip folder on a sleeping disk holds no window.
            maintain_library(handle);
            // The background composites: idle until a save or the recovery
            // in `maintain_library` hands it a clip.
            composite::start(handle);
            // ClippiBoy Camera: an app starting or stopping to watch it opens
            // or closes the real camera at once, not on the next tick.
            {
                let app = handle.clone();
                handle.state::<AppState>().vcam.set_on_change(move || {
                    let app = app.clone();
                    std::thread::spawn(move || app.state::<AppState>().reconcile_cam());
                });
                let app = handle.clone();
                std::thread::spawn(move || app.state::<AppState>().reconcile_vcam());
            }
            // What saves, edits and exports cut short left in the clip folder
            // and the data folder — on a thread of its own.
            sweep::run(handle);
            // Recently deleted: what has waited 30 days goes, a minute after
            // the start (the library passes come first) and then every hour.
            // Before it, the clean-up by age moves what is too old in there.
            {
                let app = handle.clone();
                let _ = std::thread::Builder::new()
                    .name("clippiboy-trash".into())
                    .spawn(move || {
                        std::thread::sleep(std::time::Duration::from_secs(60));
                        loop {
                            if clips::passes_stopped() {
                                break;
                            }
                            cleanup::run(&app);
                            commands::purge_expired(&app);
                            std::thread::sleep(trash::CHECK_EVERY);
                        }
                    });
            }
            // "Using ClippiBoy" in the Discord status, on a thread of its own;
            // it reaches for Discord only once the status is wanted.
            presence::start(handle);
            // ffmpeg/ffprobe: at once when they are there, otherwise fetched
            // in the background — the buffer does not wait for them.
            tools::setup(handle);
            apply_autostart(handle, config.auto_start_with_windows);
            if !held_back {
                if let Some(window) = handle.get_webview_window("main") {
                    let _ = window.show();
                }
            }
            overlay::create(handle);
            // A config file that could not be read says so once the banner page
            // has loaded — on a thread of its own, the setup does not wait.
            let trouble = app.state::<AppState>().config_trouble.lock().clone();
            if let Some(trouble) = trouble {
                let app = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    // The whole story takes the main window; over a game only
                    // what ClippiBoy does now fits.
                    overlay::show(
                        &app,
                        Banner::new(
                            BannerEvent::SettingsUnreadable,
                            "Settings could not be read",
                        )
                        .detail(trouble.brief),
                    );
                    notify(&app, "error", trouble.text);
                });
            }
            console::create(handle);
            // Streamer mode: follows its setting and, on Automatic, OBS.
            streamer::start(handle);
            inputpoll::start(handle);
            friends::start(handle);
            // Clips waiting for friends from the last run go on waiting.
            outbox::start(handle);
            reactions::start(handle);
            {
                use tauri_plugin_deep_link::DeepLinkExt;
                // The installer registers the scheme; this keeps it pointing
                // at the exe that actually runs (a dev build, a moved install).
                #[cfg(windows)]
                if let Err(err) = handle.deep_link().register_all() {
                    log::warn!("could not register clippiboy:// links: {err}");
                }
                let links = handle.clone();
                handle.deep_link().on_open_url(move |event| {
                    for url in event.urls() {
                        friends::handle_url(&links, url.as_str());
                    }
                });
                // A link that started ClippiBoy itself (an "Open ClippiBoy"
                // with the app closed) comes as the start's argument instead.
                if let Ok(Some(urls)) = handle.deep_link().get_current() {
                    for url in urls {
                        friends::handle_url(handle, url.as_str());
                    }
                }
            }
            if let Err(err) = tray::build(handle) {
                log::error!("could not create the tray icon: {err}");
            }
            // The Stream Deck's way in. Deliberately after the tray: if the port
            // is taken, the app is already usable by then.
            control::start(handle);
            spawn_ui_updates(handle);
            if let Err(err) = register_hotkeys(handle) {
                log::warn!("{err}");
            }
            // Before the buffer: the display going off and on again restarts
            // its capture (`AutoBuffer::poll_lock`).
            capture::watch_display();
            start_buffer_if_configured(handle);
            updater::watch(handle);
            telemetry::start(handle);
            Ok(())
        })
        .on_window_event(|window, event| {
            // The ✕ in our own title bar, Alt+F4 and the taskbar's window list
            // all end up here.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let label = window.label();
                if label == "main" {
                    api.prevent_close();
                    hide_to_tray(window);
                } else if label == console::LABEL {
                    // Alt+F4 over a borderless game: close it like Escape. Left
                    // alone, the window would be destroyed and the hotkey would
                    // find nothing to open until the next start.
                    api.prevent_close();
                    console::request_close(window.app_handle());
                } else if label == overlay::LABEL {
                    api.prevent_close();
                }
            }
            // The intro lies exactly over the main window: dragged while it
            // plays, the main window takes it along.
            if matches!(
                event,
                tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_)
            ) && window.label() == "main"
            {
                intro::follow(window.app_handle());
            }
            // Recording a binding in the settings ends when the window goes
            // out of focus — the page's own blur may never come if it hung.
            if let tauri::WindowEvent::Focused(false) = event {
                if window.label() == "main" {
                    inputpoll::end_capture(window.app_handle());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_audio_devices,
            commands::list_cameras,
            commands::cam_preview_frame,
            commands::set_facecam_enabled,
            commands::open_camera_privacy,
            commands::open_microphone_privacy,
            commands::retry_camera,
            commands::set_virtual_camera,
            commands::remove_virtual_camera,
            commands::bake_clip_cam,
            commands::clip_facecam_view,
            commands::set_clip_portrait,
            commands::retry_recording_cam,
            commands::bake_all_cams,
            commands::list_audio_processes,
            commands::app_capture_supported,
            commands::list_capture_targets,
            commands::capture_thumbs,
            commands::list_encoders,
            commands::get_config,
            commands::set_config,
            commands::preview_sound,
            commands::ui_error,
            commands::set_clip_favorite,
            commands::file_clip,
            commands::clear_game,
            commands::copy_clip_file,
            commands::open_clip,
            commands::clipboard_write_text,
            commands::clipboard_read_text,
            commands::set_hotkeys,
            commands::suspend_hotkeys,
            commands::resume_hotkeys,
            commands::capture_input,
            commands::watch_controllers,
            commands::pick_clip_dir,
            commands::reset_clip_dir,
            commands::default_clip_dir,
            commands::add_audio_source,
            commands::update_audio_source,
            commands::remove_audio_source,
            commands::engine_status,
            commands::start_buffer,
            commands::stop_buffer,
            commands::save_clip,
            commands::marker_timeline,
            commands::save_marked_range,
            commands::toggle_recording,
            commands::close_console,
            intro::intro_status,
            intro::intro_main_ready,
            intro::intro_finish,
            intro::intro_close,
            intro::intro_playing,
            commands::show_clip_in_app,
            commands::export_for_discord,
            commands::export_shot_for_discord,
            commands::take_screenshot,
            commands::copy_clip_image,
            commands::write_screenshot,
            commands::screenshot_edit,
            commands::list_clips,
            commands::clips_mark_seen,
            commands::delete_clip,
            commands::list_trash,
            commands::restore_clip,
            commands::purge_clip,
            commands::empty_trash,
            commands::reveal_clip,
            commands::update_clip,
            commands::set_clip_tags,
            commands::set_logo_icon,
            commands::clip_tracks,
            commands::clip_waveform,
            commands::apply_clip_edit,
            commands::restore_clip_original,
            commands::discard_clip_original,
            commands::storage_usage,
            commands::trim_originals,
            commands::discard_all_originals,
            commands::export_clip,
            commands::app_version,
            commands::check_update,
            commands::player_released,
            commands::pending_update,
            commands::install_update,
            commands::ffmpeg_status,
            commands::retry_ffmpeg,
            commands::regenerate_control_token,
            friends::friends_state,
            friends::friends_sign_in,
            friends::friends_cancel_sign_in,
            friends::friends_sign_out,
            friends::friends_refresh,
            friends::friends_reconnect,
            friends::friends_request,
            friends::friends_accept,
            friends::friends_remove,
            friends::friends_block,
            friends::friends_unblock,
            friends::friends_set_allow_requests,
            friends::friends_groups,
            friends::friends_group_create,
            friends::friends_group_revoke,
            friends::friends_group_join,
            friends::friends_delete_account,
            links::link_state,
            links::link_exists,
            links::link_create,
            links::link_delete,
            webhook::webhook_state,
            webhook::webhook_connect,
            webhook::webhook_cancel,
            webhook::webhook_disconnect,
            webhook::webhook_post,
            share::share_state,
            share::share_send,
            share::share_accept,
            share::share_decline,
            share::share_cancel,
            share::share_dismiss,
            share::share_clear,
            outbox::share_outbox,
            outbox::share_queue,
            outbox::share_unqueue,
            reactions::share_react,
            commands::friends_mute,
            telemetry::usage_source,
            telemetry::usage_set_heard,
        ])
        .build(tauri::generate_context!())
        .expect("could not start ClippiBoy");

    app.run(|handle, event| {
        if let tauri::RunEvent::Exit = event {
            telemetry::flush();
            // Out of the Discord status before the pipe closes with the process.
            presence::shutdown();
            // After the saves were waited for (`quit`); the plugin must not find
            // a token for a port nobody serves any more.
            control::stop();
            // Off Windows' camera list before the process is gone.
            handle.state::<AppState>().vcam.shutdown();
        }
        // A hidden window must not take the process with it — quitting only
        // happens via "Quit" in the tray.
        if let tauri::RunEvent::ExitRequested { api, .. } = event {
            if !handle
                .state::<AppState>()
                .quitting
                .load(std::sync::atomic::Ordering::SeqCst)
            {
                api.prevent_exit();
            }
        }
    });
}

/// The main track's level (left, right), for the main window only.
pub const MIX_EVENT: &str = "audio-mix:main";

/// The level stream's event name for one window. Each window listens to its
/// own name, so a hidden window never handles a packet meant for the other.
pub fn levels_event(label: &str) -> String {
    format!("audio-levels:{label}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_the_installer_moved_aside_are_removed() {
        for name in ["clippiboy.exe.old1", "SDL3.dll.old9", "ClippiBoy.EXE.OLD3"] {
            assert!(moved_aside(name), "{name}");
        }
        for name in [
            "clippiboy.exe",
            "clippiboy.exe.old",
            "clippiboy.exe.old10",
            "clippiboy.exe.oldx",
            "notes.txt.old1",
            "uninstall.exe",
        ] {
            assert!(!moved_aside(name), "{name}");
        }
    }

    /// The stop says the camera is still on its way: the recording came out
    /// without it for a few seconds and nothing said why.
    #[test]
    fn a_recording_stop_says_the_camera_is_coming() {
        assert_eq!(
            format::recording_saved(83_000, false),
            "Recording saved · 1:23"
        );
        assert_eq!(
            format::recording_saved(83_000, true),
            "Recording saved · 1:23 · adding the camera"
        );
    }

    #[test]
    fn a_clip_banner_counts_minutes_from_a_minute_on() {
        assert_eq!(format::length(32_900), "32 s");
        assert_eq!(format::length(60_000), "1:00");
        assert_eq!(format::length(300_000), "5:00");
    }

    #[test]
    fn each_window_has_its_own_level_event() {
        assert_eq!(levels_event("main"), "audio-levels:main");
        assert_ne!(levels_event("main"), levels_event(crate::console::LABEL));
        assert!(levels_event("console")
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-/:_".contains(c)));
    }

    #[test]
    fn a_way_up_to_the_drive_is_not_granted_even_when_it_exists() {
        let temp = std::env::temp_dir();
        let inside = temp.join(format!("cb-grant-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&inside).unwrap();
        let granted = grant_target(&inside.to_string_lossy()).expect("a real folder is granted");
        assert_eq!(granted, dunce::canonicalize(&inside).unwrap());
        // Up out of a real folder, and up to the drive.
        assert!(grant_target(&inside.join("..").to_string_lossy()).is_none());
        let root = inside.ancestors().last().unwrap().to_path_buf();
        let to_root = inside.join(
            std::iter::repeat_n("..", inside.components().count()).collect::<std::path::PathBuf>(),
        );
        assert!(
            grant_target(&to_root.to_string_lossy()).is_none(),
            "{}",
            to_root.display()
        );
        assert!(grant_target(&root.to_string_lossy()).is_none());
        let _ = std::fs::remove_dir_all(&inside);
    }

    /// CORE-7: the asset protocol reads only folders granted while running —
    /// nothing from `tauri.conf.json`, which handed out all of Videos and a
    /// data folder ClippiBoy never used.
    #[test]
    fn the_asset_scope_holds_nothing_until_a_folder_is_granted() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tauri.conf.json");
        let conf: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let protocol = &conf["app"]["security"]["assetProtocol"];
        assert_eq!(protocol["enable"], true);
        assert_eq!(protocol["scope"], serde_json::json!([]));
    }

    /// What the windows load from the data folder lies in a folder setup
    /// grants: thumbnails, waveforms, track previews, a screenshot's grounds.
    /// The clips themselves lie in the clip folders `maintain_library` grants.
    #[test]
    fn every_picture_and_track_from_the_data_folder_lies_in_a_granted_folder() {
        let granted = asset_data_dirs();
        let files = [
            thumbs::path("clip"),
            preview::dir().join("clip_wave.png"),
            stems::track_path("clip", 1),
            edit::video_path("clip"),
            shot::base_path("clip"),
            shot::original_path("clip"),
            shot::under_path("clip"),
        ];
        for file in files {
            assert!(
                granted.iter().any(|dir| file.starts_with(dir)),
                "{} is not granted",
                file.display()
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_name_is_taken_once() {
        let name = format!("Local\\gg.clippiboy.test-{}", uuid::Uuid::new_v4());
        assert!(claim_name(&name));
        assert!(!claim_name(&name), "a second claim finds the name taken");
    }

    /// A junction onto the drive reads as an ordinary folder until resolved.
    #[cfg(windows)]
    #[test]
    fn a_junction_onto_the_drive_is_not_granted() {
        let temp = std::env::temp_dir();
        let link = temp.join(format!("cb-junction-{}", uuid::Uuid::new_v4()));
        let drive = format!("{}\\", &temp.to_string_lossy()[..2]);
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&drive)
            .output()
            .unwrap();
        assert!(
            made.status.success(),
            "{}",
            String::from_utf8_lossy(&made.stderr)
        );
        assert!(grantable_dir(&link), "as text it looks like a folder");
        assert!(grant_target(&link.to_string_lossy()).is_none());
        std::fs::remove_dir(&link).unwrap();
    }
}
