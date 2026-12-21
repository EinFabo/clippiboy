//! Holds the running source streams, supplies levels for the UI and mixes the
//! tracks for the encoder.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use parking_lot::Mutex;
use serde::Serialize;

use crate::audio::capture::{self, StreamHandle, CHANNELS, SAMPLE_RATE};
use crate::audio::ring::SampleRing;
use crate::audio::{audible, gain_factor, recorded, Stream};
use crate::model::{AudioSource, SourceKind};

struct Running {
    handle: Option<StreamHandle>,
    ring: Arc<SampleRing>,
    /// Which mixer source this stream feeds. Several streams can share one —
    /// the leftovers track is one WASAPI client per application.
    source_id: String,
    /// Further sources on the same device (`Stream::also`).
    also: Vec<String>,
    /// The process being tapped, for [`AudioEngine::taps`]. `None` for device
    /// streams.
    pid: Option<u32>,
}

#[derive(Default)]
pub struct AudioEngine {
    /// Keyed by [`stream_key`], not by source: a source can own several streams.
    running: Mutex<HashMap<String, Running>>,
    errors: Mutex<HashMap<String, String>>,
    /// The stream set of the last `apply`, so the two-second tick can tell an
    /// unchanged situation from a real change without touching the streams.
    wanted: Mutex<Vec<String>>,
    /// Is an off-thread `apply` running right now? On failure `capture::start`
    /// waits up to five seconds — that must not stack up.
    applying: std::sync::atomic::AtomicBool,
    /// The last non-empty (output, input) default ids, for [`crate::audio::keep_good`].
    last_defaults: Mutex<(String, String)>,
    /// The newest sources and game of a refresh, for refreshes the session
    /// watcher asks for between two ticks.
    last_request: Mutex<Option<(Vec<AudioSource>, Option<u32>)>>,
    /// Present only while application sources make the leftovers; tells the
    /// engine at once when an application opens an audio session.
    watcher: Mutex<Option<crate::audio::watch::Watcher>>,
    /// Does anything need the sources right now — the buffer, a recording, or
    /// a window showing their levels? Off, no stream runs: an open microphone
    /// around the clock showed as "in use" in Windows the whole day, and held
    /// a Bluetooth headset in its hands-free profile, game sound in mono,
    /// for as long as ClippiBoy sat in the tray.
    live: std::sync::atomic::AtomicBool,
    /// Has a refresh brought the streams up since they were last wanted?
    opened: std::sync::atomic::AtomicBool,
}

fn fingerprint(kind: &SourceKind) -> String {
    match kind {
        SourceKind::InputDevice { device_id } => format!("in:{device_id}"),
        SourceKind::OutputDevice { device_id, .. } => format!("out:{device_id}"),
        // Deliberately without the exe: it is only the hint used to find the
        // process again, and a rebinding shows up as a changed pid anyway.
        SourceKind::Process { pid, mode, .. } => format!("proc:{pid}:{mode:?}"),
        // Never reached after `resolve` — see `capture::start`.
        SourceKind::Game | SourceKind::Leftovers => "unresolved".into(),
    }
}

/// Identifies one running stream. Because the kind is part of it, a source that
/// changed — a new PID, another device — automatically counts as a different
/// stream, and `apply` stops the old one and starts the new one.
fn stream_key(stream: &Stream) -> String {
    let also: String = stream.also.iter().map(|id| format!("+{id}")).collect();
    format!("{}{also}#{}", stream.source_id, fingerprint(&stream.kind))
}

impl Running {
    fn feeds(&self, id: &str) -> bool {
        self.source_id == id || self.also.iter().any(|other| other == id)
    }

    fn fed(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.source_id).chain(&self.also)
    }
}

impl AudioEngine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Brings the running streams in line with the config: start new sources,
    /// stop removed or changed ones. Gain, mute and solo change nothing about the
    /// streams — those only take effect while mixing.
    ///
    /// Starting happens **without** the lock on `running`. `capture::start` waits
    /// up to five seconds on a device that does not answer — and all that while
    /// every level meter would stand still, because `levels` needs the same lock.
    /// On a one-off change that would barely show; on the regular retry (see
    /// [`Self::retry_failed`]) it very much would.
    pub fn apply(&self, streams: &[Stream]) {
        let wanted: Vec<(String, &Stream)> = streams
            .iter()
            .map(|stream| (stream_key(stream), stream))
            .collect();

        // Take the streams that are no longer wanted out first: from this moment
        // the mixer and the meters no longer read their rings, so an old stream
        // and its replacement (the same source on another device, the same
        // application under another source) never feed a track at the same
        // time. Their threads are told to stop right away …
        let stale: Vec<StreamHandle> = {
            let mut running = self.running.lock();
            let keys: Vec<String> = running
                .keys()
                .filter(|key| !wanted.iter().any(|(want, _)| want == *key))
                .cloned()
                .collect();
            keys.into_iter()
                .filter_map(|key| running.remove(&key).and_then(|run| run.handle))
                .collect()
        };
        for handle in &stale {
            handle.stop.store(true, Ordering::Relaxed);
        }
        // … but only waited for once the missing streams are up (below), so a
        // thread winding down cannot hold up its replacement.

        let missing: Vec<(String, &Stream)> = {
            let running = self.running.lock();
            wanted
                .iter()
                .filter(|(key, _)| !running.contains_key(key))
                .map(|(key, stream)| (key.clone(), *stream))
                .collect()
        };
        // Rebuilt from scratch: a source whose stream now runs must lose its old
        // error, and one that still fails gets it back in the same pass.
        let mut failures: HashMap<String, String> = HashMap::new();
        for (key, stream) in missing {
            let ring = Arc::new(SampleRing::new(SAMPLE_RATE, CHANNELS));
            match capture::start(&stream.kind, ring.clone()) {
                Ok(handle) => {
                    let mut running = self.running.lock();
                    // In the meantime a second call may have started the same
                    // stream. Then theirs stands and this one is cleared away
                    // again — two clients on the same device would otherwise both
                    // write into the same ring.
                    if running.contains_key(&key) {
                        drop(running);
                        handle.stop();
                        continue;
                    }
                    running.insert(
                        key,
                        Running {
                            handle: Some(handle),
                            ring,
                            source_id: stream.source_id.clone(),
                            also: stream.also.clone(),
                            pid: match stream.kind {
                                SourceKind::Process { pid, .. } => Some(pid),
                                _ => None,
                            },
                        },
                    );
                }
                Err(err) => {
                    log::warn!("could not start a stream of '{}': {err}", stream.source_id);
                    for id in std::iter::once(&stream.source_id).chain(&stream.also) {
                        failures.insert(id.clone(), err.clone());
                    }
                }
            }
        }
        *self.errors.lock() = failures;
        // Outside the lock: `stop` waits on the source's thread.
        for handle in stale {
            handle.stop();
        }
        // Sorted, because session enumeration does not promise an order and the
        // comparison in `refresh` would otherwise see a change in every
        // reshuffle.
        let mut keys: Vec<String> = wanted.into_iter().map(|(key, _)| key).collect();
        keys.sort();
        // Worth a line in the log every time it changes: "what is actually in
        // the leftovers" is the question this whole part keeps raising, and
        // without a device to point at there is nothing else to look at.
        log::info!("audio streams: {}", keys.join(" "));
        *self.wanted.lock() = keys;
    }

    /// Ask Windows who is playing, work out the streams and bring them up —
    /// all on a thread of its own, and only when something actually changed.
    ///
    /// The enumeration belongs here rather than at the call site for two
    /// reasons. It is COM work: doing it on the main thread puts that thread into
    /// the multithreaded apartment, and Tauri's window layer then fails to start
    /// with `RPC_E_CHANGED_MODE`. And it is a round trip per output device — on a
    /// machine with a hardware mixer that is nine of them, every two seconds, on
    /// the same thread that ships the level meters.
    ///
    /// The comparison against the last stream set is what keeps the two-second
    /// tick cheap: without it a source that cannot start would be retried every
    /// two seconds instead of every ten (see [`Self::retry_failed`]), each
    /// attempt blocking for the full five-second timeout.
    pub fn refresh_async(self: &Arc<Self>, sources: Vec<AudioSource>, game_pid: Option<u32>) {
        self.refresh(sources, game_pid, false);
    }

    /// Try sources that failed to start last time once more.
    ///
    /// A device that was busy or has just been plugged in is often there a few
    /// seconds later. Without this the source would stay dead until the next
    /// program start — and the track in the clip silent, without anyone noticing.
    /// This is the one caller that works past the unchanged-set shortcut, because
    /// a failed stream looks exactly like an unchanged one.
    pub fn retry_failed(self: &Arc<Self>, sources: Vec<AudioSource>, game_pid: Option<u32>) {
        if self.errors.lock().is_empty() {
            return;
        }
        self.refresh(sources, game_pid, true);
    }

    /// Say whether the sources are needed (see `live`). A change brings the
    /// streams up or down at once; `true` when it was one.
    pub fn set_live(self: &Arc<Self>, live: bool) -> bool {
        self.set_live_from(!live, live)
    }

    /// [`Self::set_live`], but only from `seen`, the state the caller decided
    /// on. The 50 ms tick reads the state, then sets it: a start opening the
    /// sources in between would otherwise be undone by the tick's stale
    /// "closed", and the buffer began with seconds of silence.
    pub fn set_live_from(self: &Arc<Self>, seen: bool, live: bool) -> bool {
        if seen == live
            || self
                .live
                .compare_exchange(seen, live, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
        {
            return false;
        }
        self.opened.store(false, Ordering::SeqCst);
        log::info!(
            "audio sources {}",
            if live {
                "opened"
            } else {
                "closed — nothing needs them"
            }
        );
        // A refresh already running read the old answer: wait it out rather
        // than leave the change to the next tick two seconds on.
        let engine = self.clone();
        std::thread::spawn(move || {
            for _ in 0..20 {
                let request = engine.last_request.lock().clone();
                let Some((sources, game_pid)) = request else {
                    return;
                };
                if engine.refresh(sources, game_pid, true) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        });
        true
    }

    pub fn is_live(&self) -> bool {
        self.live.load(Ordering::SeqCst)
    }

    /// Wait until the sources that were wanted are up — or failed, which
    /// [`Self::errors`] then says. `false` when `limit` passed first.
    pub fn wait_open(&self, limit: std::time::Duration) -> bool {
        let until = std::time::Instant::now() + limit;
        while !self.opened.load(Ordering::SeqCst) {
            if std::time::Instant::now() >= until {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        true
    }

    /// `false` when dropped because another refresh is running.
    fn refresh(
        self: &Arc<Self>,
        sources: Vec<AudioSource>,
        game_pid: Option<u32>,
        force: bool,
    ) -> bool {
        *self.last_request.lock() = Some((sources.clone(), game_pid));
        // A second call while one is running is dropped: every caller repeats
        // within two seconds, and two `apply`s in parallel would fight over the
        // same streams.
        if self.applying.swap(true, Ordering::SeqCst) {
            return false;
        }
        let engine = self.clone();
        std::thread::spawn(move || {
            // Nothing needs them: every stream goes, and with it the watcher.
            let live = engine.live.load(Ordering::SeqCst);
            let sources = if live { sources } else { Vec::new() };
            // A "Windows default" source is pinned to the device that is the
            // default right now, so its stream key changes with the default and
            // the two-second tick restarts it on the new device.
            let (output, input) = {
                let now = crate::audio::devices::default_ids();
                crate::audio::keep_good(&mut engine.last_defaults.lock(), now)
            };
            let sources = crate::audio::pin_defaults(&sources, &output, &input);
            engine.sync_watcher(&sources);
            let ledger = crate::audio::Leftovers {
                default_device: output,
                previous: engine.assignments(),
            };
            let streams = crate::audio::resolve(
                &sources,
                game_pid,
                &crate::audio::sessions_by_device(&sources),
                &crate::audio::devices::process_tree(),
                &ledger,
            );
            let mut keys: Vec<String> = streams.iter().map(stream_key).collect();
            keys.sort();
            if force || *engine.wanted.lock() != keys {
                engine.apply(&streams);
            }
            if live && engine.live.load(Ordering::SeqCst) {
                engine.opened.store(true, Ordering::SeqCst);
            }
            engine.applying.store(false, Ordering::SeqCst);
        });
        true
    }

    /// Watch the output devices for new sessions while the leftovers are in
    /// force, and not at all otherwise. Called from the refresh thread, which
    /// has the sources with their default devices already pinned.
    fn sync_watcher(self: &Arc<Self>, sources: &[AudioSource]) {
        let mut devices: Vec<String> = Vec::new();
        if crate::audio::records_single_applications(sources) {
            for source in sources.iter().filter(|s| s.enabled) {
                if let SourceKind::OutputDevice { device_id } = &source.kind {
                    if !device_id.is_empty() {
                        devices.push(device_id.clone());
                    }
                }
            }
        }
        let mut watcher = self.watcher.lock();
        if devices.is_empty() {
            *watcher = None;
            return;
        }
        let watcher = watcher.get_or_insert_with(|| {
            let engine = Arc::downgrade(self);
            crate::audio::watch::Watcher::start(move || {
                let Some(engine) = engine.upgrade() else {
                    return;
                };
                // A refresh that is still running would drop this one — and
                // what it enumerated may predate the new session.
                for _ in 0..8 {
                    let request = engine.last_request.lock().clone();
                    let Some((sources, game_pid)) = request else {
                        return;
                    };
                    if engine.refresh(sources, game_pid, false) {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            })
        });
        watcher.set_devices(devices);
    }

    pub fn stop_all(&self) {
        *self.watcher.lock() = None;
        let mut running = self.running.lock();
        for (_, mut run) in running.drain() {
            if let Some(handle) = run.handle.take() {
                handle.stop();
            }
        }
    }

    /// Peak level per source, with gain and mute taken into account, and the
    /// main track's level beside them.
    ///
    /// The loudest of a source's streams wins — the meter shows a level, not a
    /// sum. Not capped at 1.0: above it the source clips in the clip, and the
    /// mixer says so on the knob. Every ring is read even for a muted source,
    /// because `take_peaks` resets: skipping it would make the meter jump on
    /// unmute.
    pub fn levels(&self, sources: &[AudioSource]) -> Levels {
        let running = self.running.lock();
        let mut peaks: HashMap<&str, (f32, f32)> = HashMap::new();
        for run in running.values() {
            let (left, right) = run.ring.take_peaks();
            for id in run.fed() {
                let slot = peaks.entry(id.as_str()).or_insert((0.0, 0.0));
                *slot = (slot.0.max(left), slot.1.max(right));
            }
        }

        let mut out = HashMap::with_capacity(sources.len());
        for source in sources {
            let level = match peaks.get(source.id.as_str()) {
                Some((left, right)) if !source.muted => {
                    left.max(*right) * gain_factor(source.gain_db)
                }
                _ => 0.0,
            };
            out.insert(source.id.clone(), level);
        }
        Levels {
            mix: clip_level(sources, &peaks),
            sources: out,
        }
    }

    /// Sources that cannot record: the ones that failed to start, and the
    /// ones that ran, were lost and do not come back (`StreamHandle::failing`)
    /// — the device is still listed, so nothing else would say so.
    pub fn errors(&self) -> HashMap<String, String> {
        let mut out = self.errors.lock().clone();
        for run in self.running.lock().values() {
            let failing = run
                .handle
                .as_ref()
                .and_then(|handle| handle.failing.lock().clone());
            if let Some(err) = failing {
                for id in run.fed() {
                    out.entry(id.clone())
                        .or_insert_with(|| format!("stopped and cannot be opened again: {err}"));
                }
            }
        }
        out
    }

    /// How much audio came too late for the mixer since the last call, in
    /// milliseconds, over all streams — each is a dropout in the clip.
    pub fn take_late_ms(&self) -> u64 {
        let frames: u64 = self
            .running
            .lock()
            .values()
            .map(|run| run.ring.take_late_frames())
            .sum();
        frames * 1000 / SAMPLE_RATE as u64
    }

    /// Which source is tapping which process, the other way round from
    /// [`Self::taps`]. Feeds `Leftovers::previous` so an application that falls
    /// silent for a moment is not moved to another source and back.
    pub fn assignments(&self) -> HashMap<u32, String> {
        let running = self.running.lock();
        running
            .values()
            .filter_map(|run| Some((run.pid?, run.source_id.clone())))
            .collect()
    }

    /// Which processes each source is tapping right now.
    ///
    /// For the leftovers there is no device to look at and no list to compare
    /// against — this is the only way to see whether something is missing from
    /// the track or sitting in it twice. No process names here: turning a PID
    /// into a name is COM work, and the UI has that list already.
    pub fn taps(&self) -> HashMap<String, Vec<u32>> {
        let running = self.running.lock();
        let mut out: HashMap<String, Vec<u32>> = HashMap::new();
        for run in running.values() {
            if let Some(pid) = run.pid {
                out.entry(run.source_id.clone()).or_default().push(pid);
            }
        }
        for pids in out.values_mut() {
            pids.sort();
        }
        out
    }

    /// Notices that are not errors: the source runs, but not the way the user
    /// expects.
    pub fn warnings(&self, sources: &[AudioSource]) -> HashMap<String, String> {
        let running = self.running.lock();
        let mut out = HashMap::new();
        for source in sources {
            let uses_fallback = running.values().any(|run| {
                run.feeds(&source.id)
                    && run
                        .handle
                        .as_ref()
                        .is_some_and(|handle| handle.fallback_clock.load(Ordering::Relaxed))
            });
            if uses_fallback {
                out.insert(
                    source.id.clone(),
                    "This device reports unusable timestamps — ClippiBoy carries \
                     on with the system clock."
                        .to_string(),
                );
            }
        }
        out
    }

    /// Empty all rings. Has to happen before every recording start: while nothing
    /// is being recorded the WASAPI threads keep writing but nobody collects — the
    /// rings then stand at their limit and the audio would be a full ring length
    /// behind the picture from the very first second.
    pub fn reset_rings(&self) {
        for run in self.running.lock().values() {
            run.ring.clear();
        }
    }

    /// Mixes the window starting at `from_100ns` over `frames` frames into `out`
    /// — **one buffer per recorded source**, in the order they sit in the mixer
    /// (see [`recorded`]). A source that cannot be heard right now gets silence
    /// rather than being left out: it keeps its place, and its track keeps the
    /// minutes already in it.
    ///
    /// No main mix is drawn here. Which of these buffers are summed into one is
    /// decided when a clip is saved, so the assignment can still be changed
    /// while the buffer runs.
    ///
    /// Reading is explicitly **by time**, not "whatever is next". Previously each
    /// source took from the front of its ring, and how much was worked out from
    /// the wall clock — sources with slightly different device clocks therefore
    /// drifted against each other and against the picture.
    ///
    /// Writes into buffers handed in rather than allocating new ones: this runs on
    /// a millisecond tick.
    pub fn mix_window(
        &self,
        sources: &[AudioSource],
        from_100ns: i64,
        frames: usize,
        out: &mut Vec<Vec<f32>>,
    ) {
        let sample_count = frames * CHANNELS;

        out.resize_with(recorded(sources).count(), Vec::new);
        for track in out.iter_mut() {
            track.clear();
            track.resize(sample_count, 0.0);
        }

        let running = self.running.lock();
        mix_into(&running, sources, from_100ns, out);
    }
}

/// [`AudioEngine::mix_window`] over the running streams, `out` sized and
/// zeroed already.
fn mix_into(
    running: &HashMap<String, Running>,
    sources: &[AudioSource],
    from_100ns: i64,
    out: &mut [Vec<f32>],
) {
    // A source can own several streams, so every read is a sum — the buffers
    // above start at zero.
    let mut scratch: Vec<f32> = Vec::new();
    // Streams shared by several sources (`Stream::also`) already in a track
    // bound for the main mix: a second source on the main mix would put the
    // same sound in twice, 6 dB too loud. A track of its own gets it anyway.
    // Read from the assignment as it stands now; one flipped later is summed
    // on save as it was recorded.
    let mut in_main: Vec<&str> = Vec::new();

    for (track, source) in out.iter_mut().zip(recorded(sources)) {
        if !audible(sources, source) {
            continue;
        }
        let streams = running.iter().filter(|(key, run)| {
            if !run.feeds(&source.id) {
                return false;
            }
            if run.also.is_empty() || source.separate_track {
                return true;
            }
            if in_main.contains(&key.as_str()) {
                return false;
            }
            in_main.push(key.as_str());
            true
        });
        add_streams(
            streams.map(|(_, run)| run),
            from_100ns,
            gain_factor(source.gain_db),
            track,
            &mut scratch,
        );
        // Several streams can overshoot together — hard clipping here is
        // better than a crack from wrap-around at the encoder.
        for sample in track.iter_mut() {
            *sample = sample.clamp(-1.0, 1.0);
        }
    }
}

/// What the meters show, once per tick.
pub struct Levels {
    /// Per source id, after gain; 0 when muted.
    pub sources: HashMap<String, f32>,
    /// The main track of the clip.
    pub mix: MixLevel,
}

/// The level of the clip's main track, left and right.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct MixLevel {
    pub l: f32,
    pub r: f32,
}

/// The clip's level as a whole, worked out from the sources' peaks (left,
/// right — before gain): `sqrt(Σ (peak·gain)²)` per side over every audible
/// source, whatever track it lands on — all of them end up in the clip, and
/// that is what the mixer's "In your clip" row shows.
///
/// An approximation: the tracks are only written when a clip is saved
/// (`muxer::build`), so there is no mixed signal to measure while recording.
/// Unrelated sounds add up like this; two copies of the same one would read
/// 3 dB low, which a meter can live with. Each part is capped at 1.0, as
/// `mix_window` clips every track before the sum.
pub fn clip_level(sources: &[AudioSource], peaks: &HashMap<&str, (f32, f32)>) -> MixLevel {
    let (mut left, mut right) = (0.0f32, 0.0f32);
    for source in sources {
        if !audible(sources, source) {
            continue;
        }
        let Some((l, r)) = peaks.get(source.id.as_str()) else {
            continue;
        };
        let gain = gain_factor(source.gain_db);
        left += (l * gain).min(1.0).powi(2);
        right += (r * gain).min(1.0).powi(2);
    }
    MixLevel {
        l: left.sqrt(),
        r: right.sqrt(),
    }
}

/// Adds `streams` into `target`, scaled by `gain`.
fn add_streams<'a>(
    streams: impl Iterator<Item = &'a Running>,
    from_100ns: i64,
    gain: f32,
    target: &mut [f32],
    scratch: &mut Vec<f32>,
) {
    if scratch.len() != target.len() {
        scratch.clear();
        scratch.resize(target.len(), 0.0);
    }
    for run in streams {
        run.ring.read_window(from_100ns, scratch);
        for (out, sample) in target.iter_mut().zip(scratch.iter()) {
            *out += sample * gain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ProcessMode;

    /// The whole "follow the game" mechanism rests on this: `apply` restarts a
    /// source exactly when its fingerprint changes. A new PID therefore has to
    /// look different — and so does a flipped loopback mode.
    #[test]
    fn a_different_process_gives_a_different_fingerprint() {
        let include = |pid| {
            fingerprint(&SourceKind::Process {
                pid,
                exe: None,
                mode: ProcessMode::Include,
            })
        };
        assert_ne!(include(100), include(200));
        assert_ne!(
            include(100),
            fingerprint(&SourceKind::Process {
                pid: 100,
                exe: None,
                mode: ProcessMode::Exclude,
            })
        );
    }

    /// An endpoint stream is identified by its device.
    #[test]
    fn an_endpoint_is_identified_by_its_device() {
        let endpoint = |device_id: &str| {
            fingerprint(&SourceKind::OutputDevice {
                device_id: device_id.into(),
            })
        };
        assert_eq!(endpoint("spk"), "out:spk");
        assert_ne!(endpoint("spk"), endpoint("headset"));
    }

    /// Two sources of the same kind stay apart, and one source can hold several
    /// streams — that is what carries the leftovers track.
    #[test]
    fn a_stream_is_keyed_by_source_and_kind() {
        let stream = |source_id: &str, pid| Stream {
            source_id: source_id.into(),
            kind: SourceKind::Process {
                pid,
                exe: None,
                mode: ProcessMode::Include,
            },
            also: Vec::new(),
        };
        assert_ne!(
            stream_key(&stream("rest", 1)),
            stream_key(&stream("rest", 2))
        );
        assert_ne!(
            stream_key(&stream("rest", 1)),
            stream_key(&stream("game", 1))
        );
        assert_eq!(
            stream_key(&stream("rest", 1)),
            stream_key(&stream("rest", 1))
        );
    }

    fn mixer_source(id: &str, gain_db: f32, separate_track: bool) -> AudioSource {
        AudioSource {
            device_name: None,
            id: id.into(),
            label: id.into(),
            kind: SourceKind::InputDevice {
                device_id: "d".into(),
            },
            enabled: true,
            gain_db,
            muted: false,
            solo: false,
            separate_track,
            role: crate::model::SourceRole::None,
        }
    }

    /// The clip's level is the power sum of its sources, after their gain,
    /// side by side.
    #[test]
    fn the_clip_level_is_the_power_sum_of_its_sources() {
        let sources = vec![
            mixer_source("game", 0.0, false),
            mixer_source("music", -6.0, false),
        ];
        let peaks = HashMap::from([("game", (0.3, 0.4)), ("music", (0.8, 0.0))]);
        let mix = clip_level(&sources, &peaks);
        let music = 0.8 * gain_factor(-6.0);
        assert!((mix.l - (0.3f32.powi(2) + music.powi(2)).sqrt()).abs() < 1e-6);
        assert!((mix.r - 0.4).abs() < 1e-6);
    }

    /// Only what lands in the clip counts: not a muted, switched-off or
    /// soloed-out source, and not one that delivered nothing.
    #[test]
    fn the_clip_level_leaves_out_what_is_not_in_the_clip() {
        let mut muted = mixer_source("mic", 0.0, false);
        muted.muted = true;
        let mut off = mixer_source("off", 0.0, false);
        off.enabled = false;
        let sources = vec![muted, off, mixer_source("silent", 0.0, false)];
        let peaks = HashMap::from([("mic", (0.9, 0.9)), ("off", (0.9, 0.9))]);
        assert_eq!(clip_level(&sources, &peaks), MixLevel::default());

        let mut solo = mixer_source("solo", 0.0, false);
        solo.solo = true;
        let sources = vec![mixer_source("game", 0.0, false), solo];
        let peaks = HashMap::from([("game", (0.9, 0.9)), ("solo", (0.2, 0.2))]);
        assert!((clip_level(&sources, &peaks).l - 0.2).abs() < 1e-6);
    }

    /// A source on a track of its own is in the clip as much as one in the
    /// main track, and counts the same.
    #[test]
    fn a_source_on_its_own_track_counts_too() {
        let sources = vec![
            mixer_source("game", 0.0, true),
            mixer_source("system", 0.0, false),
        ];
        let peaks = HashMap::from([("game", (0.3, 0.3)), ("system", (0.4, 0.4))]);
        assert!((clip_level(&sources, &peaks).l - 0.5).abs() < 1e-6);
    }

    /// A source turned up past full scale is clipped in its track before the
    /// sum, so it adds no more than 1.0.
    #[test]
    fn a_clipping_source_adds_no_more_than_full_scale() {
        let sources = vec![mixer_source("loud", 12.0, false)];
        let peaks = HashMap::from([("loud", (0.9, 0.1))]);
        let mix = clip_level(&sources, &peaks);
        assert!((mix.l - 1.0).abs() < 1e-6);
        assert!((mix.r - 0.1 * gain_factor(12.0)).abs() < 1e-6);
    }

    /// One device feeding two sources: "PC audio" following Windows onto the
    /// headset another source is pinned to.
    fn shared(also: &[&str]) -> HashMap<String, Running> {
        let ring = Arc::new(SampleRing::new(SAMPLE_RATE, CHANNELS));
        ring.write(&[0.5; 8], 0);
        HashMap::from([(
            "phones#out:dev-2".to_string(),
            Running {
                handle: None,
                ring,
                source_id: "phones".into(),
                also: also.iter().map(|id| id.to_string()).collect(),
                pid: None,
            },
        )])
    }

    fn mixed(running: &HashMap<String, Running>, sources: &[AudioSource]) -> Vec<f32> {
        let mut out = vec![vec![0.0; 8]; sources.len()];
        mix_into(running, sources, 0, &mut out);
        out.iter().map(|track| track[0]).collect()
    }

    /// The muted headset listed first no longer takes the game sound off the
    /// "PC audio" track: each source keeps its own mute, gain and track.
    #[test]
    fn a_shared_device_feeds_each_source_with_its_own_settings() {
        let running = shared(&["pc"]);
        let mut phones = mixer_source("phones", 0.0, false);
        phones.muted = true;
        let pc = mixer_source("pc", -6.0, true);
        let tracks = mixed(&running, &[phones, pc]);
        assert_eq!(tracks[0], 0.0);
        assert!((tracks[1] - 0.5 * gain_factor(-6.0)).abs() < 1e-6);
    }

    /// Both on the main mix and heard: the sound goes in once, not 6 dB
    /// louder. A track of its own gets it as well.
    #[test]
    fn a_shared_device_is_in_the_main_mix_once() {
        let running = shared(&["pc"]);
        let both = [
            mixer_source("phones", 0.0, false),
            mixer_source("pc", 0.0, false),
        ];
        assert_eq!(mixed(&running, &both), [0.5, 0.0]);
        let apart = [
            mixer_source("phones", 0.0, false),
            mixer_source("pc", 0.0, true),
        ];
        assert_eq!(mixed(&running, &apart), [0.5, 0.5]);
    }

    /// The meters show the shared device on both rows.
    #[test]
    fn a_shared_stream_is_keyed_with_every_source() {
        let stream = Stream {
            source_id: "phones".into(),
            kind: SourceKind::OutputDevice {
                device_id: "dev-2".into(),
            },
            also: vec!["pc".into()],
        };
        assert_eq!(stream_key(&stream), "phones+pc#out:dev-2");
        let running = shared(&["pc"]);
        let run = running.values().next().unwrap();
        assert!(run.feeds("phones") && run.feeds("pc") && !run.feeds("mic"));
    }

    /// A start that opens the sources between the tick's read and its write
    /// stays open.
    #[test]
    fn a_stale_close_does_not_undo_an_open() {
        let engine = Arc::new(AudioEngine::new());
        let seen = engine.is_live();
        assert!(engine.set_live(true), "the start opens them");
        assert!(
            !engine.set_live_from(seen, false),
            "the tick read them closed"
        );
        assert!(engine.is_live());
        assert!(engine.set_live_from(true, false));
        assert!(!engine.is_live());
        assert!(!engine.set_live(false), "no change");
    }
}
