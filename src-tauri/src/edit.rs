//! Write the clip exactly as it stands in the editor — mix **and** trim.
//!
//! The trim used to be nothing but a marker in the database: whoever sent the
//! clip sent the untrimmed one. Now it sits in the file. So nothing is lost
//! regardless, the untouched recording moves into a store beside the individual
//! tracks on the first real cut — for a clip. A recording started by hand keeps
//! no such copy: it can run for an hour, and its trim is final (the editor asks
//! first). It is cut in place, like a clip whose original was thrown away:
//!
//! ```text
//! <data>/originals/<clip-id>/video.mp4  the untouched recording
//! <data>/originals/<clip-id>/trim.json  where the excerpt sits inside it
//! ```
//!
//! The note is written **before** the video and deleted **after** it. That makes
//! it the signal "this original is alive", and [`repair`] can clean up any state
//! a crash in the middle of the swap leaves behind.
//!
//! A cut in place has no note — there is no original for it to describe — yet
//! its record is just as precious: it is the only place the tracks' offset
//! lives. So it leaves a marker of its own beside it, `in-place.json`, written
//! before the file is replaced and deleted only once the database has the new
//! record ([`forget_in_place`], or [`repair`] on the next start).
//!
//! # Three invariants
//!
//! 1. **The individual tracks stay untrimmed** and are always in coordinates of
//!    the original. They are never replaced — no handle problem on Windows, no
//!    second timeline that can run away.
//! 2. **Audio still sitting in the file** (legacy, or a recording with only one
//!    source) is in coordinates of the file that is currently input 0, and
//!    therefore inherits the *video* offset, not the stems offset.
//! 3. **Re-encoding always happens from the original**, never from the
//!    already-trimmed file. The quality loss thus stays at exactly one
//!    generation, however often you trim again.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use parking_lot::{Mutex, ReentrantMutex};

use crate::clips::{fresh, passes_stopped, with_library};
use crate::config;
use crate::model::{Clip, ClipEdit, ClipKind, ClipOriginal, EncoderId, TrackMix};
use crate::muxer::{ffmpeg, probe_duration_ms, replace_file, sanitize};
use crate::stems;

/// From here on a boundary counts as deliberately set. Below that it is the
/// result of a handle that did not quite sit at the end stop — nobody should
/// wait on a re-encode run for that.
const EDGE_TOLERANCE_MS: u64 = 250;

/// Any shorter and there is no video left.
const MIN_LENGTH_MS: u64 = 200;

/// Only one render-and-swap at a time.
///
/// Two quick clicks on save would otherwise fight over the same intermediate
/// file — and worse: the second run would read the clip file while the first is
/// replacing it.
static WORKING: Mutex<()> = Mutex::new(());

/// Is an edit being rendered or swapped in right now? Quit waits for it.
pub fn is_busy() -> bool {
    WORKING.try_lock().is_none()
}

/// Every clip lock somebody still holds, by clip id. Only weak: a lock nobody
/// holds any more is dropped and its entry pruned on the next call.
static CLIP_LOCKS: std::sync::LazyLock<Mutex<HashMap<String, Weak<ReentrantMutex<()>>>>> =
    std::sync::LazyLock::new(Default::default);

/// The one lock of a clip, taken by everything that rewrites, moves or deletes
/// its file: an edit, a delete, filing, an export (which reads the file all
/// through its ffmpeg run). Without it a delete from the console in the middle
/// of an editor save had the swap bring the file back with no row.
///
/// The same lock for the same id for as long as anyone holds it. Reentrant:
/// a command holds it from reading the row to storing the result, and the
/// run in between ([`run`]) takes it again on the same thread.
///
/// **Lock order:** `clip_lock(id)` → [`WORKING`] → `AppState.library`. Never
/// two clip locks at once, and never one taken while holding [`WORKING`] or
/// the library. Waiting on it blocks, so never on the main thread.
pub fn clip_lock(clip_id: &str) -> Arc<ReentrantMutex<()>> {
    let mut locks = CLIP_LOCKS.lock();
    locks.retain(|_, lock| lock.strong_count() > 0);
    if let Some(lock) = locks.get(clip_id).and_then(Weak::upgrade) {
        return lock;
    }
    let lock = Arc::new(ReentrantMutex::new(()));
    locks.insert(clip_id.to_string(), Arc::downgrade(&lock));
    lock
}

/// The clip ids [`CLIP_LOCKS`] still knows, without pruning.
#[cfg(test)]
fn held_locks() -> Vec<String> {
    CLIP_LOCKS.lock().keys().cloned().collect()
}

/// Root of all originals. **Permanent**, like the individual tracks.
pub fn root() -> PathBuf {
    config::data_dir().join("originals")
}

/// A clip's folder.
pub fn dir(clip_id: &str) -> PathBuf {
    root().join(sanitize(clip_id))
}

/// The untouched recording.
pub fn video_path(clip_id: &str) -> PathBuf {
    dir(clip_id).join("video.mp4")
}

/// The note beside it.
///
/// Up to 0.1.7 this file was called `schnitt.json`. A store written back then
/// keeps that name — every path goes through this function, so reading, writing
/// and deleting all agree on it.
fn note_path(clip_id: &str) -> PathBuf {
    let legacy = dir(clip_id).join("schnitt.json");
    if legacy.is_file() {
        return legacy;
    }
    dir(clip_id).join("trim.json")
}

/// What we read from: the original, otherwise the clip file.
///
/// Everything that needs the full recording — extracting the individual tracks,
/// re-encoding, undoing the trim — goes through this path.
pub fn source_path(clip: &Clip) -> PathBuf {
    let original = video_path(&clip.id);
    if original.is_file() {
        original
    } else {
        PathBuf::from(&clip.path)
    }
}

/// Does [`source_path`] still hold the audio as it was recorded?
///
/// Yes if the original is there. Otherwise the clip file is the source, and it
/// is only untouched while nothing was trimmed and no mix was ever saved into it.
pub fn audio_untouched(clip: &Clip) -> bool {
    if has_original(&clip.id) {
        return true;
    }
    clip.original.is_none()
        && clip.edit.as_ref().is_none_or(|edit| {
            !edit.baked
                && edit
                    .tracks
                    .iter()
                    .all(|track| !track.muted && track.gain_db.abs() < 0.05)
        })
}

/// Is there a complete original for this clip? Only with note *and* video.
pub fn has_original(clip_id: &str) -> bool {
    note_path(clip_id).is_file() && video_path(clip_id).is_file()
}

fn read_note(clip_id: &str) -> Option<ClipOriginal> {
    let text = std::fs::read_to_string(note_path(clip_id)).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_note(clip_id: &str, original: &ClipOriginal) -> Result<(), String> {
    std::fs::create_dir_all(dir(clip_id)).map_err(|err| err.to_string())?;
    let text = serde_json::to_string_pretty(original).map_err(|err| err.to_string())?;
    // Whole or not at all, like every side file (`config::write_synced`).
    crate::config::write_synced(&note_path(clip_id), &text).map_err(|err| err.to_string())
}

/// What a cut in place leaves beside the clip until the database has its
/// record. A recording, or a clip whose original was thrown away, is cut with
/// no untouched copy and so with no note; a crash between the swap and the
/// database write lost where the cut starts, the tracks fell back to offset 0,
/// and the next mix save baked them out of sync into a file whose trim is final.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct InPlace {
    /// The record the cut stands for. Its end follows the planned length;
    /// what really came out is measured when the marker is applied.
    original: ClipOriginal,
    /// The size of the render being swapped in: the clip file at exactly this
    /// size is the cut, at any other the swap never happened.
    bytes: u64,
    /// The planned length, for when the file cannot be measured.
    length_ms: u64,
}

fn in_place_path(clip_id: &str) -> PathBuf {
    dir(clip_id).join("in-place.json")
}

fn read_in_place(clip_id: &str) -> Option<InPlace> {
    let text = std::fs::read_to_string(in_place_path(clip_id)).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_in_place(clip_id: &str, marker: &InPlace) -> Result<(), String> {
    std::fs::create_dir_all(dir(clip_id)).map_err(|err| err.to_string())?;
    let text = serde_json::to_string_pretty(marker).map_err(|err| err.to_string())?;
    crate::config::write_synced(&in_place_path(clip_id), &text).map_err(|err| err.to_string())
}

/// The database describes the clip's file again: an in-place cut's marker
/// goes, and the folder with it if nothing else lives there (screenshot
/// originals share it). Call it under the clip's lock, only after the row
/// was written.
pub(crate) fn forget_in_place(clip_id: &str) {
    if sanitize(clip_id).is_empty() {
        return;
    }
    let _ = std::fs::remove_file(in_place_path(clip_id));
    let _ = std::fs::remove_dir(dir(clip_id));
}

/// Clear away everything belonging to a clip. The note first, then the video —
/// as long as the note is there the original counts as alive.
pub fn remove(clip_id: &str) {
    // An empty id names the store itself, with every clip's original in it.
    if sanitize(clip_id).is_empty() {
        return;
    }
    let _ = std::fs::remove_file(note_path(clip_id));
    // A facecam store keeps its clean picture and its cam: without them the
    // cam could no longer be moved or re-composited after a cut.
    if crate::facecam::has_store(clip_id) {
        return;
    }
    let _ = std::fs::remove_file(video_path(clip_id));
    let _ = std::fs::remove_dir_all(dir(clip_id));
}

/// Everything of a clip in the store, its cam included. Only a deleted clip.
pub fn remove_everything(clip_id: &str) {
    if sanitize(clip_id).is_empty() {
        return;
    }
    let _ = std::fs::remove_file(note_path(clip_id));
    let _ = std::fs::remove_dir_all(dir(clip_id));
}

/// What "Free up space" did to a clip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Discarded {
    Original,
    /// The clip had a facecam store: its clean picture and cam are gone, the
    /// cam stays where the file shows it.
    Baked,
}

/// Bakes the cam in for good: the clean picture, the cam and the trim note go,
/// undo with them — the same trade as "Free up space". Returns the bytes freed.
pub fn bake(clip_id: &str) -> Result<u64, String> {
    if sanitize(clip_id).is_empty() {
        return Err("no clip".into());
    }
    let files = [
        video_path(clip_id),
        crate::facecam::cam_path(clip_id),
        crate::facecam::facts_path(clip_id),
        note_path(clip_id),
    ];
    let bytes = files
        .iter()
        .filter_map(|f| std::fs::metadata(f).ok())
        .map(|m| m.len())
        .sum();
    if let Err(err) = std::fs::remove_file(video_path(clip_id)) {
        if err.kind() != std::io::ErrorKind::NotFound {
            return Err(format!(
                "Could not free the space ({err}). Is the clip open somewhere right now?"
            ));
        }
    }
    let _ = std::fs::remove_dir_all(dir(clip_id));
    Ok(bytes)
}

/// Throw the untouched recording away but keep the clip as it stands.
///
/// This is the one way to get the space back that a trim costs — until now a
/// trimmed clip carried its full original in the app data directory forever, so
/// cutting a two-minute recording down to fifteen seconds *raised* what it
/// occupied. Only deleting the whole clip ever released it.
///
/// Two things it deliberately does **not** do:
///
/// 1. It leaves the record in the database alone. The individual tracks are
///    stored in coordinates of the original, and `plan` reads the offset out of
///    that record — dropping it would leave a later remix running against the
///    picture. `repair` takes the same care for a recording that vanished by
///    other means.
/// 2. It does not call [`remove`]. That folder is shared with the screenshot
///    originals (`shot::original_path` and friends), and `remove_dir_all` would
///    take a screenshot's untouched copy with it. So: the two files that belong
///    to the video, then an attempt at the folder, which fails by itself if
///    anything else still lives there.
pub fn discard_original(clip_id: &str) -> Result<Discarded, String> {
    if crate::facecam::has_store(clip_id) {
        return bake(clip_id).map(|_| Discarded::Baked);
    }
    let video = video_path(clip_id);
    if !video.is_file() {
        return Err("There is no original to throw away.".into());
    }
    std::fs::remove_file(&video).map_err(|err| {
        format!("Could not throw the original away ({err}). Is the clip open somewhere right now?")
    })?;
    let _ = std::fs::remove_file(note_path(clip_id));
    let _ = std::fs::remove_dir(dir(clip_id));
    Ok(Discarded::Original)
}

/// The untouched recordings of trimmed clips, found on disk — clip id and size.
///
/// Only `video.mp4`: the same folders hold the untouched copies of edited
/// screenshots, and those are the image editor's undo, not a trim's.
///
/// `needed` are the folders (see [`folder_name`]) of clips whose file is gone.
/// Their original is the only copy left, and [`repair`] puts it back on the
/// next start — so they are neither counted nor cleared.
fn trim_originals_on_disk(needed: &std::collections::HashSet<String>) -> Vec<(String, u64)> {
    let Ok(entries) = std::fs::read_dir(root()) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if needed.contains(&name) {
                return None;
            }
            // A facecam clip's clean picture is no trim original: "Clear all
            // trims" would take the cam's movability with it.
            if entry.path().join("facecam.json").exists() {
                return None;
            }
            let video = entry.path().join("video.mp4");
            let size = std::fs::metadata(&video)
                .ok()
                .filter(|meta| meta.is_file())?
                .len();
            Some((name, size))
        })
        .collect()
}

/// The name of a clip's folder in the store.
pub fn folder_name(clip_id: &str) -> String {
    sanitize(clip_id)
}

/// What "Clear all trims" would free. `needed` as in [`trim_originals_on_disk`].
pub fn trim_originals(needed: &std::collections::HashSet<String>) -> crate::model::TrimOriginals {
    let found = trim_originals_on_disk(needed);
    crate::model::TrimOriginals {
        count: found.len() as u32,
        bytes: found.iter().map(|(_, size)| size).sum(),
    }
}

/// [`discard_original`] for every trimmed clip at once, and what that freed.
///
/// Holds [`WORKING`] throughout, so it never pulls a file out from under a trim
/// being written. One that cannot go (open in a player somewhere) is left
/// standing and simply not counted — the rest still go.
pub fn discard_all_originals(
    needed: &std::collections::HashSet<String>,
) -> crate::model::TrimOriginals {
    let _busy = WORKING.lock();
    let mut freed = crate::model::TrimOriginals::default();
    for (clip_id, size) in trim_originals_on_disk(needed) {
        match discard_original(&clip_id) {
            Ok(_) => {
                freed.count += 1;
                freed.bytes += size;
            }
            Err(err) => log::info!("original of {clip_id} kept: {err}"),
        }
    }
    freed
}

/// The excerpt the editor is showing right now — in seconds of the **current**
/// file, converted to milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trim {
    pub start_ms: u64,
    pub end_ms: u64,
}

impl Trim {
    /// The whole range, i.e. "cut nothing away".
    pub fn whole(duration_ms: u64) -> Self {
        Self {
            start_ms: 0,
            end_ms: duration_ms,
        }
    }
}

/// Where the video comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoSource {
    /// The delivered file — it is already trimmed as far as it should be and is
    /// only copied.
    Clip,
    /// The untouched recording. Re-encoding only ever happens from here.
    Original,
    /// The clean picture of a facecam clip with the cam laid over it again —
    /// a cut at the front, an undo, or a cam that failed to go in.
    CleanWithCam,
}

/// What the cam asks of an edit. `Shown` when the clip has a facecam store, a
/// visible layout and a clean picture; `differs` when the file does not show
/// the stored layout and delay yet (a cam that failed, or one moved since).
/// `Hidden` when the layout hides a cam the file shows: the picture comes
/// from the clean copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CamPart {
    None,
    Shown { differs: bool },
    Hidden,
}

/// Within this share of the frame two placements are the same: the editor's
/// "unsaved" uses it too.
const LAYOUT_TOLERANCE: f32 = 0.002;

/// Whether "Free up space" for every clip takes this one's cam store now: not
/// while its cam is still being added — that one is skipped, not waited for —
/// and not for a cam that failed to go in while the file shows none: the store
/// is all there is of that cam, and the editor can still put it in.
pub fn bakeable(clip: &Clip) -> bool {
    bakeable_from(clip, || crate::facecam::file_shows_cam(&clip.id))
}

/// [`bakeable`], with `file_shows_cam` asked only for a cam that failed.
pub fn bakeable_from(clip: &Clip, file_shows_cam: impl FnOnce() -> bool) -> bool {
    use crate::model::FacecamState;
    match clip.facecam.as_ref().map(|cam| cam.state) {
        None | Some(FacecamState::Pending | FacecamState::Baked) => false,
        Some(FacecamState::Ready) => true,
        Some(FacecamState::Failed) => file_shows_cam(),
    }
}

pub fn same_layout(a: &crate::model::CamLayout, b: &crate::model::CamLayout) -> bool {
    let near = |x: f32, y: f32| (x - y).abs() <= LAYOUT_TOLERANCE;
    a.visible == b.visible
        && a.shape == b.shape
        && a.mirror == b.mirror
        && near(a.x, b.x)
        && near(a.y, b.y)
        && near(a.size, b.size)
}

/// The row as a save in the editor leaves it: the wanted place and delay,
/// and `ready` — the file shows what the layout says.
pub fn facecam_after(
    found: &crate::model::ClipFacecam,
    wanted: &crate::model::FacecamEdit,
) -> crate::model::ClipFacecam {
    crate::model::ClipFacecam {
        layout: wanted.layout,
        delay_ms: wanted.delay_ms,
        state: crate::model::FacecamState::Ready,
        portrait: found.portrait,
    }
}

/// The cam's side of an edit that lays it over the clean picture.
#[derive(Debug, Clone)]
pub struct CamInputs {
    pub cam: PathBuf,
    pub mask: Option<PathBuf>,
    pub facts: crate::facecam::FacecamFacts,
    pub layout: crate::model::CamLayout,
    pub delay_ms: i32,
    /// The clean picture's real video start.
    pub video_start_us: i64,
    /// The clip's frame size.
    pub frame: (u32, u32),
    /// Stretches without a camera, in this cut's milliseconds.
    pub gaps_ms: Vec<(u64, u64)>,
}

/// The cam part of `clip`, read off its row and its store.
pub fn cam_part(clip: &Clip) -> CamPart {
    let facts = clip
        .facecam
        .as_ref()
        .and_then(|_| crate::facecam::read_facts(&clip.id));
    cam_part_from(
        clip.facecam.as_ref(),
        facts.as_ref(),
        video_path(&clip.id).is_file(),
    )
}

/// [`cam_part`] from the row (what is wanted), the facts (what the file
/// shows) and whether a clean copy is stored. The clip file is the clean
/// picture itself while it shows no cam: a cam that failed, or one hidden at
/// the save.
pub fn cam_part_from(
    cam: Option<&crate::model::ClipFacecam>,
    facts: Option<&crate::facecam::FacecamFacts>,
    clean_stored: bool,
) -> CamPart {
    use crate::model::FacecamState;
    let (Some(cam), Some(facts)) = (cam, facts) else {
        return CamPart::None;
    };
    if !matches!(cam.state, FacecamState::Ready | FacecamState::Failed) {
        return CamPart::None;
    }
    let file_shows = facts.applied.as_ref().is_some_and(|a| a.layout.visible);
    if !cam.layout.visible {
        return if file_shows && clean_stored {
            CamPart::Hidden
        } else {
            CamPart::None
        };
    }
    if !clean_stored && file_shows {
        return CamPart::None;
    }
    let shows = facts.applied.as_ref().is_some_and(|a| {
        a.layout.visible && same_layout(&a.layout, &cam.layout) && a.delay_ms == cam.delay_ms
    });
    CamPart::Shown {
        differs: cam.state == FacecamState::Failed || !shows,
    }
}

/// What the single ffmpeg run should do. Pure data, so the decision can be
/// checked without ffmpeg.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderPlan {
    pub video: VideoSource,
    /// Offset into the video source.
    pub video_start_ms: u64,
    /// Offset into the individual tracks — those are always in the original.
    pub stems_start_ms: u64,
    pub length_ms: u64,
    /// Does the video have to be recomputed? Only when cutting at the front.
    pub reencode: bool,
    /// How the clip stands in the database afterwards. `None` means the whole
    /// recording, no original needed.
    pub original: Option<ClipOriginal>,
}

/// Derive the job from the editor state.
///
/// `base` is the cut already sitting in the file; `trim` is the excerpt the user
/// marked on **this** file's timeline. The new cut in original coordinates is
/// therefore `base.start + trim.start .. base.start + trim.end` — which allows
/// trimming further inwards indefinitely. Pulling the range back open only works
/// through [`restore_plan`].
///
/// `base` comes from the database and not from disk: it carries the offset the
/// individual tracks sit at, and has to remain correct even if somebody cleared
/// the store out by hand. `has_original` says whether a file is still there as
/// well — only then can it be encoded from.
pub fn plan(
    base: Option<&ClipOriginal>,
    has_original: bool,
    clip_duration_ms: u64,
    trim: Trim,
    cam: CamPart,
) -> RenderPlan {
    let (offset, full) = match base {
        Some(original) => (original.start_ms, original.duration_ms),
        None => (0, clip_duration_ms),
    };

    let start = trim.start_ms.min(clip_duration_ms);
    let end = trim.end_ms.clamp(
        start + MIN_LENGTH_MS,
        clip_duration_ms.max(start + MIN_LENGTH_MS),
    );

    let cuts_front = start > EDGE_TOLERANCE_MS;
    let cuts_back = end + EDGE_TOLERANCE_MS < clip_duration_ms;

    let absolute_start = offset + if cuts_front { start } else { 0 };
    let absolute_end = offset + if cuts_back { end } else { clip_duration_ms };
    let length_ms = absolute_end
        .saturating_sub(absolute_start)
        .max(MIN_LENGTH_MS);

    // If everything at the front stays, the delivered file already is the right
    // beginning — then it is copied from and the video is not touched. That is
    // the common case: only change the mix, or only shorten at the back.
    //
    // If the front is cut, the video comes from the original: that keeps the loss
    // at one generation even if somebody trims three times over. If the store is
    // gone, the already-trimmed file has to do — then the offset into it is
    // relative, not absolute.
    let (video, video_start_ms) = match (cuts_front, has_original) {
        (false, _) => (VideoSource::Clip, 0),
        (true, true) => (VideoSource::Original, absolute_start),
        (true, false) => (VideoSource::Clip, start),
    };
    // A facecam clip cut at the front, or one whose file does not show its
    // cam: the cam is laid over the clean picture again, never cut off or
    // baked in a second time.
    let (video, video_start_ms, reencode) = match cam {
        CamPart::Shown { differs } if cuts_front || differs => {
            (VideoSource::CleanWithCam, absolute_start, true)
        }
        // The file has the cam in it: the picture comes from the clean copy —
        // copied while it starts where the recording does, cut otherwise.
        CamPart::Hidden => (VideoSource::Original, absolute_start, absolute_start > 0),
        _ => (video, video_start_ms, cuts_front),
    };

    let trimmed = absolute_start > 0 || absolute_end < full;
    RenderPlan {
        video,
        video_start_ms,
        stems_start_ms: absolute_start,
        length_ms,
        reencode,
        original: trimmed.then_some(ClipOriginal {
            duration_ms: full,
            start_ms: absolute_start,
            end_ms: absolute_end,
        }),
    }
}

/// The job for undoing: the whole recording, copied losslessly.
pub fn restore_plan(base: &ClipOriginal, cam: CamPart) -> RenderPlan {
    let with_cam = matches!(cam, CamPart::Shown { .. });
    RenderPlan {
        video: if with_cam {
            VideoSource::CleanWithCam
        } else {
            VideoSource::Original
        },
        video_start_ms: 0,
        stems_start_ms: 0,
        length_ms: base.duration_ms,
        reencode: with_cam,
        original: None,
    }
}

/// What lands in the database after writing.
pub struct Applied {
    pub duration_ms: u64,
    pub size_bytes: u64,
    pub original: Option<ClipOriginal>,
    /// The mix was applied to audio inside the clip file and now sits in it.
    /// Stored as it was asked for, the next save would apply it a second time.
    pub mix_baked: bool,
    /// The cam was laid over the clean picture: the file shows it now.
    pub composited: bool,
    /// The row's camera after a save that asked for one.
    pub facecam: Option<crate::model::ClipFacecam>,
}

/// Rewrite the clip: apply the mix, carry out the trim, save the original.
/// Returns the clip as the run found it and what has to stand in the database
/// afterwards.
///
/// `load` reads the clip's row; it runs only once this edit has the clip to
/// itself (see [`run`]), and the cut is planned on what it returns. Read any
/// earlier, an edit queued behind another planned on the row from before that
/// one — and cut the already trimmed file at the old offsets.
///
/// `facecam` is the camera the editor asks for: the run plans on the row with
/// it in place, so the cam goes where it stands now; the row itself is written
/// by the caller, from `Applied::facecam`, once the file is.
// Each input is the editor's own choice; a struct of them would be built once, here.
#[allow(clippy::too_many_arguments)]
pub fn apply(
    clip_id: &str,
    load: impl FnOnce() -> Result<Clip, String>,
    trim: Trim,
    mix: &[TrackMix],
    facecam: Option<&crate::model::FacecamEdit>,
    encoder: EncoderId,
    quality: u32,
    on_progress: impl Fn(f32),
) -> Result<(Clip, Applied), String> {
    let load = move || {
        load().map(|mut clip| {
            if let (Some(cam), Some(wanted)) = (clip.facecam.as_mut(), facecam) {
                cam.layout = wanted.layout;
                cam.delay_ms = wanted.delay_ms;
            }
            clip
        })
    };
    let ran = run(
        clip_id,
        load,
        |clip| {
            // The record on the clip is the truth about the coordinates; the
            // store only says whether there is still a file to go with it.
            let cam = cam_part(clip);
            // A facecam clip's clean picture is an original to encode from,
            // trim note or not.
            let clean = matches!(cam, CamPart::Shown { .. } | CamPart::Hidden)
                && video_path(&clip.id).is_file();
            Ok(plan(
                clip.original.as_ref(),
                has_original(&clip.id) || clean,
                clip.duration_ms,
                trim,
                cam,
            ))
        },
        Some(mix),
        encoder,
        quality,
        &on_progress,
    );
    ran.map(|(clip, mut applied)| {
        applied.facecam = facecam.and_then(|wanted| {
            clip.facecam
                .as_ref()
                .map(|found| facecam_after(found, wanted))
        });
        (clip, applied)
    })
}

/// Undo the trim: pull the whole recording back, keep the mix — `mix`, or
/// with `None` the levels stored on the clip as `load` finds it. As with
/// [`apply`], the clip is loaded only once the run has it to itself.
pub fn restore(
    clip_id: &str,
    load: impl FnOnce() -> Result<Clip, String>,
    mix: Option<&[TrackMix]>,
    encoder: EncoderId,
    quality: u32,
    on_progress: impl Fn(f32),
) -> Result<(Clip, Applied), String> {
    run(
        clip_id,
        load,
        |clip| {
            let base = clip
                .original
                .filter(|_| has_original(&clip.id))
                .ok_or_else(|| "The original can no longer be found.".to_string())?;
            Ok(restore_plan(&base, cam_part(clip)))
        },
        mix,
        encoder,
        quality,
        &on_progress,
    )
}

fn run(
    clip_id: &str,
    load: impl FnOnce() -> Result<Clip, String>,
    make_plan: impl FnOnce(&Clip) -> Result<RenderPlan, String>,
    mix: Option<&[TrackMix]>,
    encoder: EncoderId,
    quality: u32,
    on_progress: &impl Fn(f32),
) -> Result<(Clip, Applied), String> {
    // The clip's own lock first: a delete or a move of this clip finishes
    // before the swap, or waits for it. Then the global one.
    let own = clip_lock(clip_id);
    let _clip = own.lock();
    let _busy = WORKING.lock();

    // Only now the row, and the plan from it. An edit queued behind another
    // sees what that one left: its record, its length, its file. And with
    // `WORKING` held, "Clear all trims" cannot throw the original away
    // between asking `has_original` and reading from it.
    let clip = load()?;
    if clip.id != clip_id {
        return Err("clip not found".into());
    }
    let plan = make_plan(&clip)?;
    let plan = &plan;
    let stored_mix: Vec<TrackMix>;
    let mix = match mix {
        Some(mix) => mix,
        None => {
            stored_mix = clip
                .edit
                .as_ref()
                .map(|edit| edit.tracks.clone())
                .unwrap_or_default();
            &stored_mix
        }
    };
    let clip = &clip;

    let target = PathBuf::from(&clip.path);
    if !target.is_file() {
        return Err("The clip file is no longer there.".into());
    }

    // Fetch the individual tracks before anything else: if they are not in the
    // store yet they get pulled out of the untouched recording here — and that
    // stays reachable under `source_path` until the swap.
    let source = source_path(clip);
    let keep_single = audio_untouched(clip);
    let list = match stems::tracks(&clip.id, &source, keep_single) {
        Ok(list) => list,
        Err(err) if recoverable(&source) => {
            log::warn!("tracks unusable ({err}) — extracting them again");
            stems::remove(&clip.id);
            stems::tracks(&clip.id, &source, keep_single)?
        }
        Err(err) => return Err(err),
    };
    // The audio of a single track still sits in the clip file, with every
    // earlier save's level already in it. Muting that would leave nothing to
    // unmute from.
    let in_file = !list.is_empty() && list.iter().all(|track| track.preview_path.is_none());
    if in_file
        && stems::levels(&list, mix)
            .iter()
            .all(|gain| !stems::audible(*gain))
    {
        return Err(
            "This clip keeps no separate copy of its sound, so muting it would delete it for good."
                .into(),
        );
    }

    let video = match plan.video {
        VideoSource::Clip => target.clone(),
        VideoSource::Original => source.clone(),
        // The clean picture in the store, or the clip file itself while its
        // cam failed to go in.
        VideoSource::CleanWithCam if video_path(&clip.id).is_file() => video_path(&clip.id),
        VideoSource::CleanWithCam => target.clone(),
    };
    if !video.is_file() {
        return Err("The untouched recording can no longer be found.".into());
    }
    let cam = match plan.video {
        VideoSource::CleanWithCam => Some(cam_inputs(clip, plan, &video)?),
        _ => None,
    };
    // The cam's mask goes when this run ends, whichever way: a save that
    // failed left it in `data/temp` for good.
    let _mask = Scratch(cam.as_ref().and_then(|cam| cam.mask.clone()));

    // ffmpeg must not write into its own input — so beside it, and over it
    // afterwards. The process id makes the file unique per run.
    let temp = target.with_extension(format!("{}.neu.mp4", std::process::id()));
    let args = arguments(
        plan,
        &video,
        &list,
        mix,
        &temp,
        encoder,
        quality,
        cam.as_ref(),
    );

    match run_with_progress(&args, plan.length_ms, on_progress) {
        Ok(()) => {}
        Err(err) if plan.reencode && encoder != EncoderId::X264 => {
            // Hardware encoders like to refuse: driver trouble, or all sessions
            // occupied because the replay buffer is running next door.
            log::warn!("trim with {encoder:?} failed ({err}) — retrying with x264");
            let _ = std::fs::remove_file(&temp);
            let fallback = arguments(
                plan,
                &video,
                &list,
                mix,
                &temp,
                EncoderId::X264,
                quality,
                cam.as_ref(),
            );
            if let Err(err) = run_with_progress(&fallback, plan.length_ms, on_progress) {
                let _ = std::fs::remove_file(&temp);
                return Err(err);
            }
        }
        Err(err) => {
            let _ = std::fs::remove_file(&temp);
            return Err(err);
        }
    }

    // Asked before the swap: what the file showed until now.
    let hid_cam = plan.video == VideoSource::Original
        && clip.facecam.as_ref().is_some_and(|cam| !cam.layout.visible)
        && crate::facecam::file_shows_cam(&clip.id);
    swap_in(clip, plan, &temp, &target)?;
    on_progress(1.0);
    if let Some(cam) = &cam {
        note_cam_applied(&clip.id, cam, plan, &target);
    }
    if hid_cam {
        note_cam_hidden(&clip.id);
    }

    // What gets recorded is what really came out — not what was asked for.
    // Otherwise the bookkeeping drifts away from the file with every further
    // cut.
    let duration_ms = probe_duration_ms(&target).unwrap_or(plan.length_ms);
    let original = plan.original.map(|original| ClipOriginal {
        end_ms: original.start_ms + duration_ms,
        ..original
    });
    // The note is the signal "this original is alive" — `has_original` reads it
    // together with the video. So it may only stand where a recording really
    // lies: after a cut on a clip whose original was thrown away there is none,
    // and a note left over from back then is stale.
    //
    // From the swap on the file *is* the edit, so nothing after it may fail
    // the run: an error here would leave the database describing the file
    // from before, and the next save would cut at the wrong place. A note
    // that cannot be written keeps the previous cut's bounds — on a second
    // front cut its `start_ms` too, not only the end. That is harmless while
    // the database writes after the run succeed: the record is the truth, and
    // `repair` takes the note's word only where the clip has no record
    // (`clip.original` is none), `settle` only where the record no longer
    // matches the file.
    if let Some(original) = original.as_ref() {
        if video_path(&clip.id).is_file() {
            if let Err(err) = write_note(&clip.id, original) {
                log::warn!(
                    "clip '{}': the trim's note could not be updated: {err}",
                    clip.id
                );
            }
        } else {
            let _ = std::fs::remove_file(note_path(&clip.id));
        }
    }

    // Otherwise the thumbnail would show a frame that no longer appears in the
    // clip at all.
    if let Err(err) = crate::thumbs::make(&target, &clip.id) {
        log::warn!("could not refresh the thumbnail: {err}");
    }

    Ok((
        clip.clone(),
        Applied {
            duration_ms,
            size_bytes: std::fs::metadata(&target)
                .map(|meta| meta.len())
                .unwrap_or(0),
            original,
            mix_baked: in_file,
            composited: cam.is_some(),
            facecam: None,
        },
    ))
}

/// A scratch file removed when it goes out of scope.
struct Scratch(Option<PathBuf>);

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// The cam's inputs for laying it over `video`, the clean picture.
fn cam_inputs(clip: &Clip, plan: &RenderPlan, video: &Path) -> Result<CamInputs, String> {
    let cam = clip.facecam.as_ref().ok_or("This clip has no cam.")?;
    let facts =
        crate::facecam::read_facts(&clip.id).ok_or("The clip's cam can no longer be found.")?;
    let frame = (clip.width, clip.height);
    let rect = crate::composite::cam_rect(frame, &cam.layout);
    let mask = crate::composite::mask_gray8(cam.layout.shape, rect.w, rect.h).and_then(|pixels| {
        let dir = crate::config::data_dir().join("temp");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!(
            "{}_mask_{}x{}.png",
            sanitize(&clip.id),
            rect.w,
            rect.h
        ));
        crate::composite::write_mask_png(&path, rect.w, rect.h, &pixels)
            .ok()
            .map(|_| path)
    });
    // The gaps were noted in the clean clip's time; this cut starts later.
    let (start, end) = (plan.video_start_ms, plan.video_start_ms + plan.length_ms);
    let gaps_ms = facts
        .gaps_ms
        .iter()
        .filter(|(a, b)| *b > start && *a < end)
        .map(|(a, b)| (a.saturating_sub(start), (*b).min(end) - start))
        .collect();
    Ok(CamInputs {
        cam: crate::facecam::cam_path(&clip.id),
        mask,
        layout: cam.layout,
        delay_ms: cam.delay_ms,
        video_start_us: crate::muxer::probe_video_start_us(video).unwrap_or(0),
        frame,
        gaps_ms,
        facts,
    })
}

/// After a composite: the facts say what the file shows now.
/// The file now shows no cam: the clean picture went in without one.
fn note_cam_hidden(clip_id: &str) {
    let Some(mut facts) = crate::facecam::read_facts(clip_id) else {
        return;
    };
    facts.applied = None;
    facts.applying = None;
    if let Err(err) = crate::facecam::write_facts(clip_id, &facts) {
        log::warn!("facecam.json after hiding the cam: {err}");
    }
}

fn note_cam_applied(clip_id: &str, cam: &CamInputs, plan: &RenderPlan, target: &Path) {
    let Some(mut facts) = crate::facecam::read_facts(clip_id) else {
        return;
    };
    facts.video_start_us = Some(cam.video_start_us);
    facts.applying = None;
    facts.swap_failing_since_ms = None;
    facts.applied = Some(crate::facecam::FacecamApplied {
        layout: cam.layout,
        delay_ms: cam.delay_ms,
        start_ms: plan.video_start_ms,
        length_ms: probe_duration_ms(target).unwrap_or(plan.length_ms),
        size_bytes: std::fs::metadata(target).map(|m| m.len()).unwrap_or(0),
    });
    if let Err(err) = crate::facecam::write_facts(clip_id, &facts) {
        log::warn!("clip '{clip_id}': facecam.json could not be updated: {err}");
    }
}

/// Move a file, even onto another drive.
///
/// The originals store sits next to the config in `AppData`, the clips lie
/// wherever the folder in the settings points — a second disk, say. `rename`
/// refuses that outright ("Das System kann die Datei nicht auf ein anderes
/// Laufwerk verschieben", os error 17), and no amount of retrying changes it.
/// Only then is the file copied and the source removed afterwards; that costs
/// the time a copy of a few hundred megabytes takes, but it is the only way
/// across.
///
/// The copy goes to a part file beside the target ([`move_part`]) and is
/// renamed onto it only once complete. Copied straight onto the target, a
/// crash halfway left a truncated file under the real name — for the originals
/// store a "recording" with no index that `repair` took at its word.
pub(crate) fn move_across(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Err(err) if err.kind() == std::io::ErrorKind::CrossesDevices => {
            copy_across(from, to, false)
        }
        other => other,
    }
}

/// [`move_across`] for a file the user sees, whose record follows the move:
/// across drives it fails rather than leave the source behind. A clip open
/// in a player (read shared, delete not) copied to its game folder left a
/// full second copy nobody tracked, and an old thumbnail stayed in the clip
/// folder for good. Failing, the file stays where its record says, and the
/// next try may well work.
pub(crate) fn move_strictly(from: &Path, to: &Path) -> std::io::Result<()> {
    match std::fs::rename(from, to) {
        Err(err) if err.kind() == std::io::ErrorKind::CrossesDevices => copy_across(from, to, true),
        other => other,
    }
}

/// The copy half of a move to another drive: into [`move_part`], renamed onto
/// `to`, the source removed. `strict`: only for a source that can be
/// removed — asked before copying, and should it still refuse afterwards,
/// the copy goes again and the move fails.
fn copy_across(from: &Path, to: &Path, strict: bool) -> std::io::Result<()> {
    if strict {
        deletable(from)?;
    }
    let part = move_part(to);
    if let Err(err) = std::fs::copy(from, &part).and_then(|_| std::fs::rename(&part, to)) {
        let _ = std::fs::remove_file(&part);
        return Err(err);
    }
    if let Err(err) = std::fs::remove_file(from) {
        if strict {
            let _ = std::fs::remove_file(to);
            return Err(err);
        }
        // From here on the copy is the one that counts. If the source will
        // not go, it stays behind as a leftover — annoying, not fatal, and
        // above all not a reason to fail the move.
        log::warn!("'{}' stayed behind after the move: {err}", from.display());
    }
    Ok(())
}

/// May `path` be deleted right now? Opening it for deletion, sharing
/// everything, fails while another program holds it without delete sharing.
#[cfg(windows)]
fn deletable(path: &Path) -> std::io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE: u32 = 0x0001_0000;
    const SHARE_ALL: u32 = 0x7; // read, write, delete
    std::fs::OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(SHARE_ALL)
        .open(path)
        .map(drop)
}

#[cfg(not(windows))]
fn deletable(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// `<target name>.<pid>.clippiboy-move.part`: where [`move_across`] copies to.
/// A plain `.part` was a name the sweep could not tell from a user's own file,
/// so a copy cut short by a crash lay there at the clip's size for good; this
/// one it knows (`sweep::is_scratch_name`), and the process id keeps a copy
/// still running in this session out of its reach.
pub(crate) fn move_part(to: &Path) -> PathBuf {
    let mut name = to.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.clippiboy-move.part", std::process::id()));
    to.with_file_name(name)
}

/// May the file being replaced be filed away as the untouched recording?
///
/// Only for the **first** real cut. The missing archive alone does not say that:
/// a clip whose original was thrown away ([`discard_original`]) keeps its record
/// in the database on purpose — it carries the offset the individual tracks sit
/// at — and would otherwise look exactly like an untouched one here. Cutting it
/// again would then move the *already trimmed* file into the store and label it
/// the original, with a note claiming the full length. From then on the whole
/// bookkeeping is a lie: "undo trim" hands back the short file as though it were
/// the recording, and the next cut seeks to an absolute position in a file that
/// does not start there. Whatever was cut away the first time is gone for good.
///
/// So the record decides, not the disk: whoever is already trimmed never files
/// anything away again.
///
/// And only for a clip. A recording keeps no untouched copy: it can run for an
/// hour, and filing it away left gigabytes in the app data folder for a trim
/// that was meant as final — the editor says so before it cuts. Its record
/// still stands afterwards, for the tracks' offset, exactly as after
/// [`discard_original`].
fn archives_the_clip(clip: &Clip, plan: &RenderPlan, archive_exists: bool) -> bool {
    if archive_exists {
        return false;
    }
    // A cam that failed to go in: the clip file is the clean picture, filed
    // away before the cam goes over it.
    if plan.video == VideoSource::CleanWithCam {
        return true;
    }
    // A file with the cam in it is no untouched recording; the clean one is
    // already in the store. The facts say what went in — the row only what
    // is wanted, which a save hiding the cam has already changed.
    if crate::facecam::file_shows_cam(&clip.id) {
        return false;
    }
    let already_trimmed = clip.original.is_some();
    let keeps_original = plan.original.is_some();
    clip.kind() == ClipKind::Clip && keeps_original && !archive_exists && !already_trimmed
}

/// The note a first cut leaves beside the recording it files away: the plan's
/// record, or the whole recording when the plan keeps none (a clean picture
/// filed away for a cam that failed, with no trim).
fn first_cut_note(plan: &RenderPlan) -> ClipOriginal {
    plan.original.unwrap_or(ClipOriginal {
        duration_ms: plan.length_ms,
        start_ms: 0,
        end_ms: plan.length_ms,
    })
}

/// Move the finished file into its place — and, if this is the first real cut,
/// rescue the untouched recording along the way.
///
/// The order is the crux: every step can be interrupted on its own, and the last
/// one rolls back. That way the clip can never disappear entirely at any point.
fn swap_in(clip: &Clip, plan: &RenderPlan, temp: &Path, target: &Path) -> Result<(), String> {
    let archive = video_path(&clip.id);
    let archive_exists = archive.is_file();
    let keep_original = plan.original.is_some();
    let first_cut = archives_the_clip(clip, plan, archive_exists);
    // Trimmed with no untouched copy beside it: the record about to be written
    // is the only place the tracks' offset will live, so it goes on disk
    // first, as the note does for a first cut.
    let in_place = keep_original && !first_cut && !archive_exists;
    let marked_before = if in_place {
        read_in_place(&clip.id)
    } else {
        None
    };

    if first_cut {
        // Note first: if the process dies right away, `repair` finds the file
        // again by it. The other way round a video would lie there with nothing
        // to tie it to. A cam that failed to go in is filed away untrimmed
        // too, on a save that only changes the mix: its note is the whole
        // recording, which the swap clears away again. Taking the plan's
        // record for granted there aborted the app.
        write_note(&clip.id, &first_cut_note(plan))?;
        if let Err(err) = move_across(target, &archive) {
            let _ = std::fs::remove_file(temp);
            let _ = std::fs::remove_file(note_path(&clip.id));
            return Err(format!(
                "Could not save the original ({err}). Is the clip open somewhere right now?"
            ));
        }
    }

    if let Some(original) = plan.original.filter(|_| in_place) {
        let marked = std::fs::metadata(temp)
            .map_err(|err| err.to_string())
            .and_then(|meta| {
                write_in_place(
                    &clip.id,
                    &InPlace {
                        original,
                        bytes: meta.len(),
                        length_ms: plan.length_ms,
                    },
                )
            });
        if let Err(err) = marked {
            let _ = std::fs::remove_file(temp);
            return Err(format!("Could not save where the cut starts ({err})."));
        }
    }

    if let Err(err) = replace_file(temp, target) {
        if in_place {
            // Nothing was swapped: the marker says again what it said before.
            match marked_before {
                Some(before) => {
                    let _ = write_in_place(&clip.id, &before);
                }
                None => forget_in_place(&clip.id),
            }
        }
        if first_cut {
            // Back to the start: better an untrimmed clip than none at all.
            if let Err(back) = move_across(&archive, target) {
                // The recording is now only in the store. Note, archive and
                // the new file all stay where they are: `repair` puts the
                // recording back on the next start. Clearing the store here,
                // as it used to, deleted the clip's only copy.
                log::error!(
                    "clip '{}': the recording could not go back ({back}) — it stays in the \
                     originals store until the next start",
                    clip.id
                );
                return Err(err);
            }
            // The note and the store's folder go — but not a facecam store:
            // a cam that failed to go in keeps its cam and facts there, and
            // clearing the folder deleted the cam recording for good.
            remove(&clip.id);
        }
        let _ = std::fs::remove_file(temp);
        return Err(err);
    }

    if !keep_original {
        remove(&clip.id);
    }
    Ok(())
}

/// The ffmpeg line. Pulled out so it can be checked without a run.
// Each input is one part of the line; the tests call it with all of them.
#[allow(clippy::too_many_arguments)]
fn arguments(
    plan: &RenderPlan,
    video: &Path,
    list: &[crate::model::ClipTrack],
    mix: &[TrackMix],
    output: &Path,
    encoder: EncoderId,
    quality: u32,
    cam: Option<&CamInputs>,
) -> Vec<String> {
    let gains = stems::levels(list, mix);

    // Where the audio comes from: from the stored individual tracks, or — if
    // there are none — from the video file itself.
    let stem_files: Vec<PathBuf> = list
        .iter()
        .filter_map(|track| track.preview_path.as_ref().map(PathBuf::from))
        .collect();
    let from_stems = stem_files.len() == list.len() && !stem_files.is_empty();

    let seconds = |ms: u64| format!("{:.3}", ms as f64 / 1000.0);

    let mut args: Vec<String> = vec![
        "-y".into(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-progress".into(),
        "pipe:1".into(),
        "-nostats".into(),
    ];

    // `-ss` is a **per-input** option and belongs before that input's `-i`. A
    // single `-ss` before the first `-i` would only affect the video, and the
    // individual tracks would run on offset by the trim.
    //
    // When copying, `video_start_ms` is always 0 — an `-ss` with `-c:v copy`
    // would slide to the keyframe before it (up to two seconds) and, placed after
    // `-i`, would even end up with no leading keyframe at all.
    args.extend(crate::muxer::clip_input().map(String::from));
    if plan.video_start_ms > 0 {
        args.push("-ss".into());
        args.push(seconds(plan.video_start_ms));
    }
    args.push("-i".into());
    args.push(video.to_string_lossy().to_string());

    if from_stems {
        for path in &stem_files {
            args.extend(crate::muxer::clip_input().map(String::from));
            if plan.stems_start_ms > 0 {
                args.push("-ss".into());
                args.push(seconds(plan.stems_start_ms));
            }
            args.push("-i".into());
            args.push(path.to_string_lossy().to_string());
        }
    }

    // If the audio still sits in the video file it shares that file's timeline
    // and is therefore already cut by the video's `-ss` (invariant 2).
    let inputs: Vec<(String, f32)> = if from_stems {
        gains
            .iter()
            .enumerate()
            .map(|(slot, gain)| (format!("{}:a", slot + 1), *gain))
            .collect()
    } else {
        list.iter()
            .zip(&gains)
            .map(|(track, gain)| (format!("0:a:{}", track.index), *gain))
            .collect()
    };
    let filter = stems::mix_filter(&inputs);

    // The cam after the stems, then its mask; its graph joins the audio's.
    let cam_graph = cam.map(|cam| {
        let cam_input = 1 + if from_stems { stem_files.len() } else { 0 };
        let timing = crate::composite::cam_timing(
            cam.facts.cam_offset_us,
            cam.delay_ms,
            cam.video_start_us,
            plan.video_start_ms,
            plan.length_ms,
        );
        if let Some(seek) = timing.seek_s {
            args.push("-ss".into());
            args.push(format!("{seek:.6}"));
        }
        args.push("-i".into());
        args.push(cam.cam.to_string_lossy().to_string());
        if let Some(mask) = &cam.mask {
            args.extend([
                "-loop".into(),
                "1".into(),
                "-i".into(),
                mask.to_string_lossy().to_string(),
            ]);
        }
        crate::composite::cam_filter(&crate::composite::CamChain {
            cam_input,
            mask_input: cam.mask.as_ref().map(|_| cam_input + 1),
            main: "0:v",
            frame: cam.frame,
            cam: (cam.facts.width, cam.facts.height),
            layout: cam.layout,
            timing,
            gaps_ms: &cam.gaps_ms,
            video_start_us: cam.video_start_us,
        })
    });

    let graph = match (&filter, &cam_graph) {
        (Some(audio), Some(video)) => Some(format!("{audio};{video}")),
        (Some(audio), None) => Some(audio.clone()),
        (None, Some(video)) => Some(video.clone()),
        (None, None) => None,
    };
    if let Some(graph) = &graph {
        args.push("-filter_complex".into());
        args.push(graph.clone());
    }

    // Map the video first so it is track 0 in the result too.
    args.push("-map".into());
    args.push(if cam_graph.is_some() {
        "[v]".into()
    } else {
        "0:v:0".into()
    });
    match &filter {
        Some(_) => {
            args.push("-map".into());
            args.push(stems::MIX_LABEL.into());
            args.extend(["-c:a", "aac", "-b:a", "192k"].map(String::from));
            args.extend(["-metadata:s:a:0", "title=Mix"].map(String::from));
            args.extend(["-metadata:s:a:0", "handler_name=Mix"].map(String::from));
        }
        // Everything muted: then the clip simply gets no audio track.
        None => args.push("-an".into()),
    }

    if plan.reencode {
        args.extend(video_args(encoder, quality));
        args.extend(["-g".into(), EDIT_GOP.to_string()]);
    } else {
        args.extend(["-c:v", "copy"].map(String::from));
    }
    // No `-avoid_negative_ts make_zero` (SAVE-7): the stems read back with the
    // AAC priming before 0, and shifting the result by it moved the picture
    // another 21.33 ms behind the sound with every edit. The priming stays
    // before 0, in an edit list, as in every file a save writes.
    args.extend(["-movflags", "+faststart"].map(String::from));

    // `-t` applies to the whole output and therefore belongs after all inputs.
    args.push("-t".into());
    args.push(seconds(plan.length_ms));
    args.push(output.to_string_lossy().to_string());
    args
}

/// Can the individual tracks be pulled again if need be?
///
/// Only then may the store be thrown away. For clips from the new recording path
/// it is the **only** copy of the separated sources — deleting it would mean
/// nailing the mix down forever.
fn recoverable(source: &Path) -> bool {
    stems::tracks_in_file(source)
        .map(|list| list.len() > 1)
        .unwrap_or(false)
}

/// The quantiser a quality level asks for, on H.264's own 0–51 scale where
/// smaller is better.
///
/// The anchor is the encoder's own pairing: quality 70 is a quantiser of 24 for
/// a Media Foundation transform, and x264 at CRF 20 lands in the same place for
/// game footage. The ends are clamped because nothing above or below is worth
/// the file it produces.
fn quantiser(quality: u32) -> u32 {
    let q = quality.clamp(1, 100) as f32;
    (51.0 - q * 0.44).round().clamp(14.0, 28.0) as u32
}

/// The video half of the ffmpeg line for a re-encode.
///
/// Constant quality, not a bitrate. Re-encoding at the bitrate the clip was
/// recorded with was the worst of both: the file came out the same size, one
/// generation of quality poorer. The x264 branch always did this right with
/// `-crf`; the hardware branches now match it.
fn video_args(encoder: EncoderId, quality: u32) -> Vec<String> {
    video_args_at(encoder, quality, Speed::Edit)
}

/// Pictures between two keyframes of an edited clip: one second at 60 fps, two
/// at 30. The encoders' own 250 were eight seconds, and going back on the
/// timeline decodes from the keyframe before it.
const EDIT_GOP: u32 = 60;

/// How fast a re-encode has to be. An edit is waited for in the editor and
/// gets the better presets; the composite after a save runs next to a game
/// and takes the fast ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Speed {
    Edit,
    Save,
}

pub(crate) fn video_args_at(encoder: EncoderId, quality: u32, speed: Speed) -> Vec<String> {
    let fast = speed == Speed::Save;
    let qp = quantiser(quality).to_string();
    let common = |mut args: Vec<&str>| -> Vec<String> {
        args.extend(["-pix_fmt", "yuv420p"]);
        args.into_iter().map(String::from).collect()
    };
    match encoder {
        // `-b:v 0` is not decoration: without it NVENC treats `-cq` as a ceiling
        // on top of a bitrate target rather than as the target itself.
        EncoderId::Nvenc => {
            let mut args = common(vec![
                "-c:v",
                "h264_nvenc",
                "-preset",
                if fast { "p3" } else { "p5" },
                "-rc",
                "vbr",
            ]);
            args.extend(["-cq".into(), qp, "-b:v".into(), "0".into()]);
            args
        }
        EncoderId::Amf => {
            let mut args = common(vec![
                "-c:v",
                "h264_amf",
                "-quality",
                if fast { "speed" } else { "balanced" },
                "-rc",
                "cqp",
            ]);
            args.extend(["-qp_i".into(), qp.clone(), "-qp_p".into(), qp]);
            args
        }
        EncoderId::Qsv => {
            let mut args = common(vec![
                "-c:v",
                "h264_qsv",
                "-preset",
                if fast { "veryfast" } else { "medium" },
            ]);
            args.extend(["-global_quality".into(), qp]);
            args
        }
        EncoderId::X264 => {
            let mut args = common(vec![
                "-c:v",
                "libx264",
                "-preset",
                if fast { "superfast" } else { "veryfast" },
            ]);
            args.extend(["-crf".into(), qp]);
            args
        }
    }
}

/// Start ffmpeg and read `-progress` along the way. Without it the app would
/// stand there for minutes with no sign of life on a re-encoded clip.
///
/// Shared with `export`, which has the same problem for the same reason.
pub(crate) fn run_with_progress(
    args: &[String],
    length_ms: u64,
    on_progress: &impl Fn(f32),
) -> Result<(), String> {
    run_command_with_progress(ffmpeg(), args, length_ms, on_progress)
}

/// [`run_with_progress`] with a command of the caller's — the composite after
/// a save runs ffmpeg below normal priority.
pub(crate) fn run_command_with_progress(
    command: std::process::Command,
    args: &[String],
    length_ms: u64,
    on_progress: &impl Fn(f32),
) -> Result<(), String> {
    run_command_watched(command, args, length_ms, on_progress, &|| false)
}

/// What [`run_command_watched`] says when it was stopped.
pub(crate) const STOPPED: &str = "stopped";

/// Like [`run_command_with_progress`], and ends the program as soon as `stop`
/// says so. Never ends while `-progress` moves on; one that stands still is
/// ended ([`crate::child::MOVING`]), so a hung encoder gives its caller back.
pub(crate) fn run_command_watched(
    mut command: std::process::Command,
    args: &[String],
    length_ms: u64,
    on_progress: &dyn Fn(f32),
    stop: &dyn Fn() -> bool,
) -> Result<(), String> {
    let report = |us: i64| on_progress(crate::muxer::progress_at(us, length_ms));
    let output = match crate::child::run(command.args(args), crate::child::MOVING, &report, stop) {
        Ok(output) => output,
        Err(err) if crate::child::is_stopped(&err) => return Err(STOPPED.into()),
        Err(err) if err.kind() == std::io::ErrorKind::TimedOut => {
            return Err(format!("ffmpeg failed while writing the clip: {err}"))
        }
        Err(err) => return Err(format!("could not start ffmpeg: {err}")),
    };
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "ffmpeg failed while writing the clip: {}",
        crate::muxer::stderr_tail(&output.stderr, 4)
    ))
}

/// Is what lies there the whole recording again?
///
/// Then an undo got as far as the file and only the record is missing. A remux
/// shifts the last frame by a hair, so this is "near enough" rather than equal —
/// the same tolerance a handle at the end stop gets.
fn is_the_whole_recording(original: Option<&ClipOriginal>, actual_ms: u64) -> bool {
    original.is_some_and(|original| actual_ms.abs_diff(original.duration_ms) <= EDGE_TOLERANCE_MS)
}

/// Bring the record back in line with the file when the two halves of a write
/// came apart.
///
/// Replacing the file and writing the database are two steps, and a crash fits
/// between them. On "undo trim" that is the expensive one: the whole recording
/// lies there again while the record still says trimmed — and that record is
/// what the individual tracks are offset by, so from then on the preview plays
/// the audio seconds ahead of the picture. Worse, `remove` runs before the
/// database write, so the store is usually gone by then and the editor says the
/// recording cannot be found — while it is lying right there under the clip's
/// own name.
///
/// The shapes in [`repair`] cannot see that state. On disk it *is* an ordinary
/// trimmed clip: note, recording and record all agree with one another. Only the
/// clip file itself disagrees, and nothing was asking it.
///
/// Nor is the crash the only way in. A found library had six clips whose cut had
/// gone through on disk while not one of the three database writes had landed —
/// the file was the excerpt, the row still gave the recording's length and size.
/// "Swapped, but the database never got its turn" caught half of that and put
/// the offset back; the length stayed wrong, so the gallery went on showing a
/// minute and a half for nine seconds and the handles spanned a range the file
/// did not have. Which is why this runs after every shape, not only where none
/// of them applied.
///
/// So this asks the file. The size is the cheap tell — [`crate::clips::Library::set_file_state`]
/// writes it with every rewrite, so one `stat` per clip settles the usual case,
/// and only a mismatch is worth an ffprobe.
///
/// `probe` measures the file — [`probe_duration_ms`], or a stand-in in tests.
fn settle(
    library: &Mutex<Option<crate::clips::Library>>,
    clip: &Clip,
    note: Option<ClipOriginal>,
    probe: &impl Fn(&Path) -> Option<u64>,
) -> bool {
    let target = Path::new(&clip.path);
    let Ok(actual_bytes) = std::fs::metadata(target).map(|meta| meta.len()) else {
        return false;
    };
    if actual_bytes == clip.size_bytes {
        return false;
    }
    let Some(actual_ms) = probe(target) else {
        return false;
    };

    if is_the_whole_recording(clip.original.as_ref(), actual_ms) {
        log::info!("undo of '{}' recorded after the fact", clip.id);
        remove(&clip.id);
        let _ = with_library(library, |lib| lib.set_original(&clip.id, None));
    } else if let Some(note) = note {
        // A cut whose bookkeeping did not land. The note is the newer truth —
        // it is written in the same breath as the file — and its end follows
        // what really came out, exactly as after a normal run.
        log::info!("cut of '{}' recorded after the fact", clip.id);
        let corrected = ClipOriginal {
            end_ms: note.start_ms + actual_ms,
            ..note
        };
        let _ = with_library(library, |lib| lib.set_original(&clip.id, Some(&corrected)));
    }

    log::info!(
        "'{}' is {actual_ms} ms and {actual_bytes} bytes, the record said {} ms and {} bytes",
        clip.id,
        clip.duration_ms,
        clip.size_bytes
    );

    // Either way the file is now the measure. The handles belong on its full
    // range — a stored trim from before the rewrite would show the clip
    // pre-shortened to a length it no longer has. A clip that never had a
    // record keeps it that way: `None` means "untouched", and an empty one in
    // its place would make the editor count that clip as changed for good.
    if let Some(edit) = clip.edit.as_ref() {
        let _ = with_library(library, |lib| {
            lib.set_edit(
                &clip.id,
                Some(&ClipEdit {
                    start_ms: 0,
                    end_ms: actual_ms,
                    tracks: edit.tracks.clone(),
                    baked: edit.baked,
                }),
            )
        });
    }
    let _ = with_library(library, |lib| {
        lib.set_file_state(&clip.id, actual_ms, actual_bytes)
    });
    true
}

/// [`settle`] for one clip right away, on its row as it is now: when an edit
/// swapped the file in but its record could not be written, the next save
/// would otherwise cut at the old offsets until a restart repaired it.
///
/// `written` is the record the run itself produced ([`Applied::original`]). It
/// goes before the note: a recording, or a clip whose original was thrown
/// away, is cut with no note at all, and without it the tracks' offset would
/// be lost along with the database write.
///
/// An in-place cut's marker is applied after that if the file could not be
/// measured, and goes once the row describes the file; while the database
/// stays out of reach it stays for [`repair`].
///
/// Takes the library itself, not a guard: `settle` locks it per write and
/// probes the file in between. Call it under the clip's lock.
pub(crate) fn heal(
    library: &Mutex<Option<crate::clips::Library>>,
    clip_id: &str,
    written: Option<ClipOriginal>,
) -> bool {
    heal_by(library, clip_id, written, &probe_duration_ms)
}

fn heal_by(
    library: &Mutex<Option<crate::clips::Library>>,
    clip_id: &str,
    written: Option<ClipOriginal>,
    probe: &impl Fn(&Path) -> Option<u64>,
) -> bool {
    let Some(clip) = fresh(library, clip_id).filter(|clip| !clip.screenshot) else {
        return false;
    };
    let settled = settle(
        library,
        &clip,
        written.or_else(|| read_note(clip_id)),
        probe,
    );
    let marked = fresh(library, clip_id).is_some_and(|clip| honour_in_place(library, &clip, probe));
    settled || marked
}

/// Bring the row in line with an in-place cut whose record did not land.
///
/// The clip file at the marker's size is the cut: the record comes from the
/// marker, its end and the length from the file where it can be measured, from
/// the plan where it cannot. At any other size the swap never happened and the
/// row stands. The marker goes once the row describes the file; a clip file
/// that cannot be reached (a drive asleep or unplugged) keeps it for later.
/// Returns whether it wrote to the row.
fn honour_in_place(
    library: &Mutex<Option<crate::clips::Library>>,
    clip: &Clip,
    probe: &impl Fn(&Path) -> Option<u64>,
) -> bool {
    let Some(marker) = read_in_place(&clip.id) else {
        return false;
    };
    let target = Path::new(&clip.path);
    let Ok(bytes) = std::fs::metadata(target).map(|meta| meta.len()) else {
        return false;
    };
    let swapped = bytes == marker.bytes;
    let on_record = clip.size_bytes == bytes
        && clip
            .original
            .is_some_and(|original| original.start_ms == marker.original.start_ms);
    if !swapped || on_record {
        forget_in_place(&clip.id);
        return false;
    }

    let length_ms = probe(target).unwrap_or(marker.length_ms);
    let original = ClipOriginal {
        end_ms: marker.original.start_ms + length_ms,
        ..marker.original
    };
    log::info!("in-place cut of '{}' recorded after the fact", clip.id);
    let written = with_library(library, |lib| -> rusqlite::Result<()> {
        lib.set_original(&clip.id, Some(&original))?;
        // As in `settle`: the handles belong on the new file's full range.
        if let Some(edit) = clip.edit.as_ref() {
            lib.set_edit(
                &clip.id,
                Some(&ClipEdit {
                    start_ms: 0,
                    end_ms: length_ms,
                    tracks: edit.tracks.clone(),
                    baked: edit.baked,
                }),
            )?;
        }
        lib.set_file_state(&clip.id, length_ms, bytes)
    });
    if matches!(written, Some(Ok(()))) {
        forget_in_place(&clip.id);
    }
    true
}

/// Clean up at startup whatever a crash in the middle of the swap left behind.
///
/// The note tells the cases apart. The rule underneath is always the same:
/// **the record on the clip must never be lost while the file is trimmed** — it
/// carries the offset the individual tracks sit at, and without it the preview
/// would run out of sync forever.
///
/// Takes the library one clip at a time: the list is read once, then each clip
/// is handled under its own lock with the library held only for its rows — the
/// file checks in between may sit on a disk that is asleep.
/// Returns how many clips it changed.
pub fn repair(library: &Mutex<Option<crate::clips::Library>>) -> usize {
    let clips = match with_library(library, |lib| lib.list()).unwrap_or(Ok(Vec::new())) {
        Ok(clips) => clips,
        Err(err) => {
            log::warn!("originals store not checkable: {err}");
            return 0;
        }
    };
    let mut changed = 0usize;
    for listed in clips {
        if passes_stopped() {
            break;
        }
        let lock = clip_lock(&listed.id);
        let _own = lock.lock();
        // The row as it is now, not as the list had it.
        let Some(clip) = fresh(library, &listed.id) else {
            continue;
        };
        let note = read_note(&clip.id);
        let video = video_path(&clip.id);
        let target = Path::new(&clip.path);
        let marked = in_place_path(&clip.id).is_file();
        // Whether an arm wrote to the clip's row, so that it is read again.
        let mut wrote = false;

        match (target.is_file(), note, video.is_file()) {
            // Died between saving and swapping: the clip file is missing, the
            // untouched recording lies in the store. Push it back — an untrimmed
            // clip is infinitely better than none at all.
            (false, Some(_), true) => {
                if move_across(&video, target).is_ok() {
                    log::info!("clip '{}' recovered from the originals store", clip.id);
                    remove(&clip.id);
                    let _ = with_library(library, |lib| lib.set_original(&clip.id, None));
                    wrote = true;
                }
            }

            // A note beside a cut in place is older than the cut (one left
            // standing when the original was thrown away): the marker has the
            // newer word, and clearing the folder would take it along.
            (_, Some(_), false) if marked => {
                log::info!(
                    "stale note beside the in-place cut of '{}' — cleared away",
                    clip.id
                );
                let _ = std::fs::remove_file(note_path(&clip.id));
            }

            // Note without a recording. Two possibilities, and the clip's length
            // says which: if it still stands at the full duration, the crash came
            // before the save and nothing was ever trimmed. Otherwise somebody
            // cleared the store out by hand — then the recording is lost, but the
            // tracks' offset is not.
            (_, Some(note), false) => {
                wrote = true;
                remove(&clip.id);
                if clip.duration_ms == note.duration_ms {
                    log::info!("note without an original at '{}' — cleared away", clip.id);
                    let _ = with_library(library, |lib| lib.set_original(&clip.id, None));
                } else {
                    log::warn!("original of '{}' is gone — the clip stays trimmed", clip.id);
                    let _ = with_library(library, |lib| lib.set_original(&clip.id, Some(&note)));
                }
            }

            // Swapped, but the database never got its turn — or not swapped
            // at all: the recording was copied into the store across drives
            // and the process died before the original was removed. Then the
            // clip file is still the whole recording, and recording a trim
            // that never happened would put every track off by its start.
            (true, Some(note), true) if clip.original.is_none() => {
                // Only a measured length may clear the store: the database
                // length is the old one in both cases.
                let whole = probe_duration_ms(target)
                    .is_some_and(|actual| is_the_whole_recording(Some(&note), actual));
                if whole {
                    log::info!(
                        "'{}' was never trimmed — the store's copy is cleared away",
                        clip.id
                    );
                    remove(&clip.id);
                } else {
                    log::info!("original of '{}' recorded after the fact", clip.id);
                    let _ = with_library(library, |lib| lib.set_original(&clip.id, Some(&note)));
                    wrote = true;
                }
            }

            // Recording without a note. If the database still knows where the
            // excerpt sits, the note is reconstructed from it — otherwise this is
            // the remainder of a completed "undo" and may go.
            (true, None, true) => {
                match clip.original.as_ref() {
                    Some(original) => {
                        log::info!("note for '{}' reconstructed", clip.id);
                        let _ = write_note(&clip.id, original);
                    }
                    // A facecam clip's clean picture has no note by design.
                    None if crate::facecam::has_store(&clip.id) => {}
                    None => {
                        log::info!(
                            "original of '{}' with nothing to tie it to — cleared away",
                            clip.id
                        );
                        remove(&clip.id);
                    }
                }
            }

            _ => {}
        }

        // And then, for every one of them, the question the shapes above cannot
        // answer: does the record still describe the file? A still has no length
        // to compare — asking ffprobe about a PNG would only cost a process.
        //
        // An in-place cut's marker goes first: it knows where the cut starts,
        // which the file cannot say.
        //
        // The row is read again only after something wrote to it; otherwise the
        // one from the list is still the truth. The note is read afresh either way.
        if !clip.screenshot {
            let mut row = if wrote {
                fresh(library, &clip.id)
            } else {
                Some(clip.clone())
            };
            if marked {
                if let Some(now) = row.as_ref() {
                    if honour_in_place(library, now, &probe_duration_ms) {
                        wrote = true;
                        row = fresh(library, &clip.id);
                    }
                }
            }
            if let Some(row) = row {
                wrote |= settle(library, &row, read_note(&clip.id), &probe_duration_ms);
            }
        }
        if wrote {
            changed += 1;
        }
    }
    changed
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A file held open without delete sharing (a player, Explorer's
    /// preview) is not copied across and left behind by a strict move: the
    /// copy branch gives up before copying, and nothing new appears.
    #[cfg(windows)]
    #[test]
    fn a_strict_copy_across_leaves_a_held_file_where_it_is() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("clippiboy-strict-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let from = dir.join("clip.mp4");
        let to = dir.join("moved.mp4");
        std::fs::write(&from, b"clip").unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1) // read only: no delete
            .open(&from)
            .unwrap();
        assert!(copy_across(&from, &to, true).is_err());
        assert!(!to.exists() && from.is_file());
        // Not strict, as the stores move: the copy counts, the source stays.
        assert!(copy_across(&from, &to, false).is_ok());
        assert!(to.is_file() && from.is_file());
        std::fs::remove_file(&to).unwrap();
        drop(held);
        assert!(copy_across(&from, &to, true).is_ok());
        assert_eq!(std::fs::read(&to).unwrap(), b"clip");
        assert!(!from.exists());
        assert!(!move_part(&to).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Facecam #9: the cam's mask goes however the save ends.
    #[test]
    fn a_scratch_file_goes_when_its_run_ends() {
        let path =
            std::env::temp_dir().join(format!("clippiboy-mask-{}.png", uuid::Uuid::new_v4()));
        std::fs::write(&path, b"png").unwrap();
        let failed = || -> Result<(), String> {
            let _mask = Scratch(Some(path.clone()));
            Err("ffmpeg broke off".into())
        };
        assert!(failed().is_err());
        assert!(!path.exists());
        drop(Scratch(None));
    }

    /// A burn-in of a recording deleted half way is stopped, not waited for.
    #[cfg(windows)]
    #[test]
    fn a_watched_command_stops_when_asked() {
        let started = std::time::Instant::now();
        let args: Vec<String> = ["-n", "30", "127.0.0.1"]
            .into_iter()
            .map(String::from)
            .collect();
        let outcome = run_command_watched(
            std::process::Command::new("ping"),
            &args,
            30_000,
            &|_| {},
            &|| true,
        );
        assert_eq!(outcome, Err(STOPPED.to_string()));
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_front_cut_on_a_facecam_clip_composites_from_the_clean_picture() {
        let plan = plan(
            None,
            true,
            30_000,
            Trim {
                start_ms: 4_000,
                end_ms: 12_000,
            },
            CamPart::Shown { differs: false },
        );
        assert_eq!(plan.video, VideoSource::CleanWithCam);
        assert!(plan.reencode);
        assert_eq!((plan.video_start_ms, plan.length_ms), (4_000, 8_000));
    }

    #[test]
    fn a_tail_trim_on_a_facecam_clip_stays_a_copy() {
        let plan = plan(
            None,
            true,
            30_000,
            Trim {
                start_ms: 0,
                end_ms: 12_000,
            },
            CamPart::Shown { differs: false },
        );
        assert_eq!(plan.video, VideoSource::Clip);
        assert!(!plan.reencode);
    }

    #[test]
    fn a_clip_whose_cam_failed_gets_it_on_the_next_save() {
        let plan = plan(
            None,
            true,
            30_000,
            Trim::whole(30_000),
            CamPart::Shown { differs: true },
        );
        assert_eq!(plan.video, VideoSource::CleanWithCam);
        assert!(plan.reencode);
    }

    #[test]
    fn undo_on_a_facecam_clip_re_composites() {
        let base = ClipOriginal {
            duration_ms: 60_000,
            start_ms: 5_000,
            end_ms: 20_000,
        };
        let plan = restore_plan(&base, CamPart::Shown { differs: false });
        assert_eq!(plan.video, VideoSource::CleanWithCam);
        assert!(plan.reencode);
        assert_eq!(plan.length_ms, base.duration_ms);
    }

    fn cam_inputs() -> CamInputs {
        CamInputs {
            cam: PathBuf::from("C:/data/originals/x/cam.mp4"),
            mask: Some(PathBuf::from("C:/data/temp/x_mask.png")),
            facts: crate::facecam::FacecamFacts {
                version: 1,
                width: 1280,
                height: 720,
                fps: 30,
                cam_offset_us: -412_000,
                frames: 900,
                clip_length_us: 30_000_000,
                gaps_ms: vec![],
                clock: crate::camera::ClockKind::Device,
                camera: "C920".into(),
                encoder: None,
                game_gop: 120,
                video_start_us: None,
                applied: None,
                applying: None,
                swap_failing_since_ms: None,
            },
            layout: crate::model::CamLayout::default(),
            delay_ms: -40,
            video_start_us: 21_333,
            frame: (1920, 1080),
            gaps_ms: vec![],
        }
    }

    #[test]
    fn the_cam_comes_after_the_stems() {
        let plan = plan(
            None,
            true,
            30_000,
            Trim {
                start_ms: 14_000,
                end_ms: 22_000,
            },
            CamPart::Shown { differs: false },
        );
        let list = vec![track(0, true), track(1, true)];
        let cam = cam_inputs();
        let args = arguments(
            &plan,
            Path::new("C:/data/originals/x/video.mp4"),
            &list,
            &[],
            Path::new("C:/clips/x.neu.mp4"),
            EncoderId::X264,
            70,
            Some(&cam),
        );
        let inputs: Vec<&String> = args
            .iter()
            .enumerate()
            .filter(|(_, a)| *a == "-i")
            .map(|(at, _)| &args[at + 1])
            .collect();
        assert_eq!(inputs.len(), 5, "{args:?}");
        assert!(inputs[0].ends_with("video.mp4"));
        assert!(inputs[3].ends_with("cam.mp4"));
        assert!(inputs[4].ends_with("x_mask.png"));
        let cam_at = args.iter().position(|a| a.ends_with("cam.mp4")).unwrap();
        assert_eq!(args[cam_at - 2], "6.452000");
        let graphs: Vec<&String> = args
            .iter()
            .enumerate()
            .filter(|(_, a)| *a == "-filter_complex")
            .map(|(at, _)| &args[at + 1])
            .collect();
        assert_eq!(graphs.len(), 1);
        assert!(graphs[0].contains("[aout]") && graphs[0].contains("[v]"));
        assert!(graphs[0].contains("[3:v]setpts=PTS+-7.978667/TB"));
        assert!(graphs[0].contains("[4:v]format=gray"));
        assert!(args.windows(2).any(|w| w == ["-g", "60"]), "{args:?}");
        assert!(args.windows(2).any(|w| w == ["-map", "[v]"]));
        assert!(!args.windows(2).any(|w| w == ["-map", "0:v:0"]));
    }

    #[test]
    fn a_failed_clip_files_its_clean_picture_before_the_cam_goes_in() {
        let clip = Clip {
            id: "clippiboy-test-failed-cam".into(),
            ..plain_clip(None, None)
        };
        let plan = plan(
            None,
            true,
            30_000,
            Trim::whole(30_000),
            CamPart::Shown { differs: true },
        );
        assert!(archives_the_clip(&clip, &plan, false));
        assert!(!archives_the_clip(&clip, &plan, true));
    }

    fn cam_row(
        layout: crate::model::CamLayout,
        delay_ms: i32,
        state: crate::model::FacecamState,
    ) -> crate::model::ClipFacecam {
        crate::model::ClipFacecam {
            layout,
            portrait: Default::default(),
            delay_ms,
            state,
        }
    }

    fn facts_showing(
        layout: Option<crate::model::CamLayout>,
        delay_ms: i32,
    ) -> crate::facecam::FacecamFacts {
        crate::facecam::FacecamFacts {
            applied: layout.map(|layout| crate::facecam::FacecamApplied {
                layout,
                delay_ms,
                start_ms: 0,
                length_ms: 30_000,
                size_bytes: 1,
            }),
            ..crate::facecam::tests::facts()
        }
    }

    fn moved() -> crate::model::CamLayout {
        crate::model::CamLayout {
            x: 0.0,
            y: 0.0,
            ..Default::default()
        }
    }

    fn hidden() -> crate::model::CamLayout {
        crate::model::CamLayout {
            visible: false,
            ..Default::default()
        }
    }

    use crate::model::FacecamState::{Failed, Ready};

    /// Freeing every clip's space must not wait on a cam still on its way:
    /// that clip is skipped and keeps its store.
    #[test]
    fn bake_all_cams_skips_a_clip_whose_job_is_pending() {
        use crate::model::FacecamState::{Baked, Pending};
        let clip = |state| Clip {
            facecam: Some(cam_row(Default::default(), -40, state)),
            ..plain_clip(None, None)
        };
        let never = || -> bool { panic!("only a failed cam asks the file") };
        assert!(!bakeable_from(&clip(Pending), never));
        assert!(bakeable_from(&clip(Ready), never));
        assert!(!bakeable_from(&clip(Baked), never));
        assert!(
            !bakeable_from(&plain_clip(None, None), never),
            "no cam, nothing to bake"
        );
        // Facecam #7: a cam that never went in keeps its store; one that
        // failed on a later save is in the file already.
        assert!(!bakeable_from(&clip(Failed), || false));
        assert!(bakeable_from(&clip(Failed), || true));
    }

    #[test]
    fn a_moved_cam_composites_from_the_clean_sources() {
        let part = cam_part_from(
            Some(&cam_row(moved(), -40, Ready)),
            Some(&facts_showing(Some(Default::default()), -40)),
            true,
        );
        assert_eq!(part, CamPart::Shown { differs: true });
        let p = plan(None, true, 30_000, Trim::whole(30_000), part);
        assert_eq!((p.video, p.reencode), (VideoSource::CleanWithCam, true));
    }

    #[test]
    fn a_changed_delay_composites() {
        let part = cam_part_from(
            Some(&cam_row(Default::default(), -100, Ready)),
            Some(&facts_showing(Some(Default::default()), -40)),
            true,
        );
        assert_eq!(part, CamPart::Shown { differs: true });
    }

    #[test]
    fn a_move_inside_the_tolerance_is_no_change() {
        let nudged = crate::model::CamLayout {
            x: 1.0 - 0.001,
            ..Default::default()
        };
        let part = cam_part_from(
            Some(&cam_row(nudged, -40, Ready)),
            Some(&facts_showing(Some(Default::default()), -40)),
            true,
        );
        assert_eq!(part, CamPart::Shown { differs: false });
        let p = plan(None, true, 30_000, Trim::whole(30_000), part);
        assert_eq!(
            (p.video, p.reencode),
            (VideoSource::Clip, false),
            "row 3: the clip file, copied"
        );
    }

    /// A save that hides the cam must not read the clip file: it has the cam
    /// burned in.
    #[test]
    fn a_hidden_cam_reads_the_clean_picture() {
        let part = cam_part_from(
            Some(&cam_row(hidden(), -40, Ready)),
            Some(&facts_showing(Some(Default::default()), -40)),
            true,
        );
        assert_eq!(part, CamPart::Hidden);
        // A file that shows no cam has nothing to take away.
        let clean = cam_part_from(
            Some(&cam_row(hidden(), -40, Ready)),
            Some(&facts_showing(None, -40)),
            false,
        );
        assert_eq!(clean, CamPart::None);
    }

    #[test]
    fn a_hidden_cam_without_a_front_cut_copies_the_clean_picture() {
        let p = plan(None, true, 30_000, Trim::whole(30_000), CamPart::Hidden);
        assert_eq!(
            (p.video, p.video_start_ms, p.reencode),
            (VideoSource::Original, 0, false)
        );
    }

    #[test]
    fn a_hidden_cam_on_a_trimmed_clip_reencodes() {
        let base = ClipOriginal {
            duration_ms: 60_000,
            start_ms: 5_000,
            end_ms: 35_000,
        };
        let p = plan(
            Some(&base),
            true,
            30_000,
            Trim::whole(30_000),
            CamPart::Hidden,
        );
        assert_eq!(
            (p.video, p.video_start_ms, p.reencode),
            (VideoSource::Original, 5_000, true)
        );
    }

    #[test]
    fn a_hidden_cam_with_a_front_cut_reencodes_without_an_overlay() {
        let p = plan(
            None,
            true,
            30_000,
            Trim {
                start_ms: 2_000,
                end_ms: 30_000,
            },
            CamPart::Hidden,
        );
        assert_eq!(
            (p.video, p.video_start_ms, p.reencode),
            (VideoSource::Original, 2_000, true)
        );
    }

    #[test]
    fn a_cam_shown_after_a_hidden_save_composites_from_the_clip_file() {
        // Saved with the cam hidden: no clean copy filed away, the clip file is clean.
        let part = cam_part_from(
            Some(&cam_row(Default::default(), -40, Ready)),
            Some(&facts_showing(None, -40)),
            false,
        );
        assert_eq!(part, CamPart::Shown { differs: true });
        let clip = Clip {
            id: "clippiboy-test-shown-after-hidden".into(),
            ..plain_clip(None, None)
        };
        let p = plan(None, true, 30_000, Trim::whole(30_000), part);
        assert!(
            archives_the_clip(&clip, &p, false),
            "the clean clip file is filed away before the cam goes in"
        );
    }

    #[test]
    fn a_failed_cam_still_composites_from_the_clip_file() {
        let part = cam_part_from(
            Some(&cam_row(Default::default(), -40, Failed)),
            Some(&facts_showing(None, -40)),
            false,
        );
        assert_eq!(part, CamPart::Shown { differs: true });
    }

    #[test]
    fn a_clip_without_facecam_plans_exactly_as_before() {
        assert_eq!(
            cam_part_from(
                None,
                Some(&facts_showing(Some(Default::default()), -40)),
                true
            ),
            CamPart::None
        );
        assert_eq!(
            cam_part_from(Some(&cam_row(Default::default(), -40, Ready)), None, true),
            CamPart::None
        );
    }

    /// The row holds what is wanted, the facts what the file shows. A save
    /// that hides the cam of a trimmed clip keeps an original — and the clip
    /// file, cam and all, must not be filed away as it.
    #[test]
    fn the_file_not_the_row_says_whether_the_cam_is_in_it() {
        let id = "clippiboy-test-file-not-row";
        store_with(id, &["cam.mp4"]);
        crate::facecam::write_facts(id, &facts_showing(Some(Default::default()), -40)).unwrap();
        let mut clip = Clip {
            id: id.into(),
            ..plain_clip(None, None)
        };
        clip.facecam = Some(cam_row(hidden(), -40, Ready));
        let p = plan(
            None,
            false,
            30_000,
            Trim {
                start_ms: 0,
                end_ms: 20_000,
            },
            CamPart::None,
        );
        assert!(p.original.is_some());
        assert!(!archives_the_clip(&clip, &p, false));
        remove_everything(id);
    }

    #[test]
    fn undo_after_a_move_keeps_the_new_place() {
        let found = cam_row(Default::default(), -40, Ready);
        let wanted = crate::model::FacecamEdit {
            layout: moved(),
            delay_ms: -60,
        };
        let after = facecam_after(&found, &wanted);
        assert_eq!(
            (after.layout, after.delay_ms, after.state),
            (moved(), -60, Ready)
        );
        // The file shows the move once saved; undo plans on that row.
        let part = cam_part_from(Some(&after), Some(&facts_showing(Some(moved()), -60)), true);
        assert_eq!(part, CamPart::Shown { differs: false });
        let base = ClipOriginal {
            duration_ms: 60_000,
            start_ms: 5_000,
            end_ms: 35_000,
        };
        assert_eq!(restore_plan(&base, part).video, VideoSource::CleanWithCam);
    }

    fn store_with(id: &str, files: &[&str]) {
        let _ = std::fs::remove_dir_all(dir(id));
        std::fs::create_dir_all(dir(id)).unwrap();
        for file in files {
            std::fs::write(dir(id).join(file), b"0123456789").unwrap();
        }
    }

    #[test]
    fn trim_bookkeeping_never_clears_a_facecam_store() {
        let id = "clippiboy-test-facecam-keep";
        store_with(id, &["video.mp4", "cam.mp4", "facecam.json", "trim.json"]);
        remove(id);
        for kept in ["video.mp4", "cam.mp4", "facecam.json"] {
            assert!(dir(id).join(kept).exists(), "{kept}");
        }
        assert!(!dir(id).join("trim.json").exists());
        remove_everything(id);
        assert!(!dir(id).exists());
    }

    #[test]
    fn clear_all_trims_leaves_facecam_clips_alone() {
        let (cam, trim) = (
            "clippiboy-test-facecam-alone",
            "clippiboy-test-trim-cleared",
        );
        store_with(cam, &["video.mp4", "facecam.json", "cam.mp4"]);
        store_with(trim, &["video.mp4", "trim.json"]);
        let found: Vec<String> = trim_originals_on_disk(&Default::default())
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert!(!found.contains(&sanitize(cam)));
        assert!(found.contains(&sanitize(trim)));
        remove_everything(cam);
        remove_everything(trim);
    }

    #[test]
    fn freeing_a_facecam_clips_space_bakes_the_cam() {
        let id = "clippiboy-test-facecam-bake";
        store_with(id, &["video.mp4", "cam.mp4", "facecam.json", "trim.json"]);
        assert_eq!(discard_original(id), Ok(Discarded::Baked));
        assert!(!dir(id).exists());
    }

    #[test]
    fn an_untrimmed_clip_can_be_baked_too() {
        let id = "clippiboy-test-facecam-untrimmed";
        store_with(id, &["video.mp4", "cam.mp4", "facecam.json"]);
        assert_eq!(bake(id), Ok(30));
        assert!(!dir(id).exists());
    }

    #[test]
    fn startup_repair_leaves_a_facecam_store_alone() {
        let id = "clippiboy-test-facecam-repair";
        store_with(id, &["video.mp4", "cam.mp4", "facecam.json"]);
        let file = std::env::temp_dir().join(format!("{id}.mp4"));
        std::fs::write(&file, b"clip").unwrap();
        let library = crate::clips::Library::in_memory().unwrap();
        let clip = Clip {
            id: id.into(),
            path: file.to_string_lossy().into_owned(),
            facecam: Some(crate::model::ClipFacecam {
                layout: Default::default(),
                portrait: Default::default(),
                delay_ms: -40,
                state: crate::model::FacecamState::Ready,
            }),
            ..plain_clip(None, None)
        };
        library.insert(&clip).unwrap();
        let library = parking_lot::Mutex::new(Some(library));
        repair(&library);
        for kept in ["video.mp4", "cam.mp4", "facecam.json"] {
            assert!(dir(id).join(kept).exists(), "{kept}");
        }
        remove_everything(id);
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn a_composited_clip_is_never_filed_as_the_original() {
        let clip = Clip {
            id: "clippiboy-test-composited".into(),
            facecam: Some(crate::model::ClipFacecam {
                layout: Default::default(),
                portrait: Default::default(),
                delay_ms: -40,
                state: crate::model::FacecamState::Ready,
            }),
            ..plain_clip(None, None)
        };
        // What the file shows is in its facts.
        store_with(&clip.id, &["cam.mp4"]);
        crate::facecam::write_facts(&clip.id, &facts_showing(Some(Default::default()), -40))
            .unwrap();
        let first = plan(
            None,
            false,
            30_000,
            Trim {
                start_ms: 5_000,
                end_ms: 20_000,
            },
            CamPart::None,
        );
        assert!(!archives_the_clip(&clip, &first, false));
        remove_everything(&clip.id);
    }
    use crate::model::ClipTrack;

    fn track(index: u32, stem: bool) -> ClipTrack {
        ClipTrack {
            index,
            label: format!("Track {index}"),
            channels: 2,
            preview_path: stem.then(|| format!("C:/data/tracks/x/{index}.m4a")),
        }
    }

    /// The most common case: only the sliders were moved. Then the video stays
    /// untouched and the file is rewritten in seconds.
    pub(crate) fn plain_clip(edit: Option<ClipEdit>, original: Option<ClipOriginal>) -> Clip {
        Clip {
            // No originals folder exists under this id.
            id: "audio-untouched-test-clip".into(),
            path: "C:/clips/x.mp4".into(),
            created_at: 0,
            duration_ms: 30_000,
            game: None,
            width: 1920,
            height: 1080,
            size_bytes: 1,
            thumb_path: None,
            title: None,
            description: None,
            edit,
            original,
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

    /// While the pass waits on one clip, the clip before it is already done
    /// and written, and the library is free: it goes one clip at a time, not
    /// as one batch under the library.
    #[test]
    fn repair_takes_the_library_one_clip_at_a_time() {
        let lib = std::sync::Arc::new(Mutex::new(Some(
            crate::clips::Library::in_memory().unwrap(),
        )));
        // Listed first (newest): a note with no recording, at full length — a
        // trim that never happened, whose record the pass clears.
        let note = ClipOriginal {
            duration_ms: 30_000,
            start_ms: 5_000,
            end_ms: 20_000,
        };
        let first = Clip {
            id: "pass-order-first-test-clip".into(),
            created_at: 2,
            ..plain_clip(None, Some(note))
        };
        let second = Clip {
            id: "pass-order-second-test-clip".into(),
            path: "C:/clips/y.mp4".into(),
            created_at: 1,
            ..plain_clip(None, None)
        };
        lib.lock().as_ref().unwrap().insert(&first).unwrap();
        lib.lock().as_ref().unwrap().insert(&second).unwrap();
        write_note(
            &first.id,
            &ClipOriginal {
                duration_ms: 30_000,
                ..note
            },
        )
        .unwrap();
        let mut done_meanwhile = None;
        pass_waiting_on_a_held_clip(&lib, &second.id, repair, || {
            let guard = lib
                .try_lock()
                .expect("the pass holds the library across its wait");
            done_meanwhile = Some(
                guard
                    .as_ref()
                    .unwrap()
                    .get(&first.id)
                    .unwrap()
                    .unwrap()
                    .original,
            );
        });
        remove(&first.id);
        assert_eq!(
            done_meanwhile,
            Some(None),
            "the first clip was not done before the pass reached the second"
        );
    }

    /// A pass on its own thread, waiting on `id`'s lock held here: the closure
    /// runs while it waits, the lock is released, and the pass's result comes back.
    fn pass_waiting_on_a_held_clip(
        lib: &std::sync::Arc<Mutex<Option<crate::clips::Library>>>,
        id: &str,
        pass: fn(&Mutex<Option<crate::clips::Library>>) -> usize,
        meanwhile: impl FnOnce(),
    ) -> usize {
        let lock = clip_lock(id);
        let held = lock.lock();
        let worker = {
            let lib = lib.clone();
            std::thread::spawn(move || pass(&lib))
        };
        // Long enough for the pass to have listed the clip and stand at its lock.
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!worker.is_finished(), "the pass ran past the clip's lock");
        meanwhile();
        drop(held);
        worker.join().unwrap()
    }

    #[test]
    fn a_clip_deleted_while_the_pass_waits_is_skipped() {
        let lib = std::sync::Arc::new(Mutex::new(Some(
            crate::clips::Library::in_memory().unwrap(),
        )));
        let clip = Clip {
            id: "pass-skip-test-clip".into(),
            ..plain_clip(None, None)
        };
        lib.lock().as_ref().unwrap().insert(&clip).unwrap();
        // A note with no recording: a pass working from the listed row would
        // take that arm and report a change; one working from the fresh row
        // finds the clip gone and skips it.
        let note = ClipOriginal {
            duration_ms: 60_000,
            start_ms: 0,
            end_ms: 30_000,
        };
        write_note(&clip.id, &note).unwrap();
        let changed = pass_waiting_on_a_held_clip(&lib, &clip.id, repair, || {
            lib.lock()
                .as_ref()
                .unwrap()
                .delete("pass-skip-test-clip")
                .unwrap();
        });
        remove(&clip.id);
        assert_eq!(changed, 0, "a vanished clip was touched");
        assert!(lib
            .lock()
            .as_ref()
            .unwrap()
            .get("pass-skip-test-clip")
            .unwrap()
            .is_none());
    }

    #[test]
    fn the_library_is_free_while_a_pass_waits_on_a_clip() {
        let lib = std::sync::Arc::new(Mutex::new(Some(
            crate::clips::Library::in_memory().unwrap(),
        )));
        let clip = Clip {
            id: "pass-free-test-clip".into(),
            ..plain_clip(None, None)
        };
        lib.lock().as_ref().unwrap().insert(&clip).unwrap();
        pass_waiting_on_a_held_clip(&lib, &clip.id, repair, || {
            assert!(
                lib.try_lock().is_some(),
                "the pass holds the library across its wait"
            );
        });
    }

    #[test]
    fn one_clip_one_lock() {
        let a = clip_lock("a");
        let _held = a.lock();
        assert!(std::sync::Arc::ptr_eq(&a, &clip_lock("a")));
        assert!(!std::sync::Arc::ptr_eq(&a, &clip_lock("b")));
    }

    /// A command holds the lock from reading the row to storing the result,
    /// and the run in between takes it again on the same thread.
    #[test]
    fn a_clip_lock_taken_again_on_the_same_thread_does_not_wait() {
        let lock = clip_lock("again");
        let _held = lock.lock();
        assert!(
            clip_lock("again").try_lock().is_some(),
            "the same thread waited on itself"
        );
        let other = std::thread::spawn(|| clip_lock("again").try_lock().is_none());
        assert!(other.join().unwrap(), "another thread got in");
    }

    #[test]
    fn a_lock_nobody_holds_is_forgotten() {
        drop(clip_lock("gone"));
        let _other = clip_lock("other");
        assert!(!held_locks().iter().any(|id| id == "gone"));
    }

    /// A delete or a move holding the clip's lock keeps an edit of that clip
    /// from starting until it is done — and then the edit finds the file gone.
    #[test]
    fn an_edit_waits_for_its_clip() {
        let clip = Clip {
            id: "edit-waits-test-clip".into(),
            ..plain_clip(None, None)
        };
        let lock = clip_lock(&clip.id);
        let held = lock.lock();
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let id = clip.id.clone();
            let load = move || Ok(clip);
            let result = apply(
                &id,
                load,
                Trim::whole(30_000),
                &[],
                None,
                EncoderId::X264,
                70,
                |_| {},
            );
            let _ = tx.send(result.err());
        });
        assert!(
            rx.recv_timeout(std::time::Duration::from_millis(200))
                .is_err(),
            "ran past the lock"
        );
        drop(held);
        let err = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("never finished");
        assert_eq!(err.as_deref(), Some("The clip file is no longer there."));
        worker.join().unwrap();
    }

    /// Is the run's clip being read while it has the clip to itself? Both
    /// locks held: `WORKING` (not free on this thread) and the clip's own
    /// (not free on any other).
    fn loaded_under_both_locks(id: &'static str) -> bool {
        let working = is_busy();
        let clip = std::thread::spawn(move || clip_lock(id).try_lock().is_none())
            .join()
            .unwrap();
        working && clip
    }

    /// An edit queued behind another reads the row only once it is its turn:
    /// what it plans on is what the one before it left.
    #[test]
    fn an_edit_loads_its_clip_only_once_it_has_the_clip_to_itself() {
        let id = "edit-loads-late-test-clip";
        let seen = std::cell::Cell::new(None);
        let result = apply(
            id,
            || {
                seen.set(Some(loaded_under_both_locks(id)));
                Err("stop here".into())
            },
            Trim::whole(30_000),
            &[],
            None,
            EncoderId::X264,
            70,
            |_| {},
        );
        assert_eq!(result.err().as_deref(), Some("stop here"));
        assert_eq!(
            seen.get(),
            Some(true),
            "the clip was read before the locks were held"
        );
    }

    #[test]
    fn an_undo_loads_its_clip_only_once_it_has_the_clip_to_itself() {
        let id = "undo-loads-late-test-clip";
        let seen = std::cell::Cell::new(None);
        let result = restore(
            id,
            || {
                seen.set(Some(loaded_under_both_locks(id)));
                // As it stands now: no longer trimmed, so nothing to undo.
                Ok(Clip {
                    id: id.into(),
                    ..plain_clip(None, None)
                })
            },
            None,
            EncoderId::X264,
            70,
            |_| {},
        );
        assert_eq!(
            result.err().as_deref(),
            Some("The original can no longer be found.")
        );
        assert_eq!(
            seen.get(),
            Some(true),
            "the clip was read before the locks were held"
        );
    }

    #[test]
    fn a_second_trim_plans_on_the_clip_the_first_one_left() {
        // Two saves each cutting 10 s off the front of a 60 s clip. What run 2
        // sees once it loads under the lock: the first trim's record and the
        // 50 s file it left.
        let front = Trim {
            start_ms: 10_000,
            end_ms: 50_000,
        };
        let first = plan(
            None,
            true,
            60_000,
            Trim {
                start_ms: 10_000,
                end_ms: 60_000,
            },
            CamPart::None,
        );
        let after_first = first.original.unwrap();
        let second = plan(Some(&after_first), true, 50_000, front, CamPart::None);
        assert_eq!(second.original.unwrap().start_ms, 20_000);
        assert_eq!(second.stems_start_ms, 20_000);
        assert_eq!(second.video_start_ms, 20_000);
        // On the snapshot from before the first save, the second cut lands at
        // 10 s again and the end is cut short as well.
        let stale = plan(None, true, 60_000, front, CamPart::None);
        assert_ne!(
            stale, second,
            "planning on the stale snapshot gives another cut"
        );
        assert_eq!(stale.original.unwrap().start_ms, 10_000);
    }

    fn mixed(gain_db: f32, muted: bool) -> Option<ClipEdit> {
        Some(ClipEdit {
            start_ms: 0,
            end_ms: 30_000,
            tracks: vec![TrackMix {
                index: 0,
                gain_db,
                muted,
            }],
            baked: false,
        })
    }

    #[test]
    fn a_single_track_is_stored_only_while_the_file_holds_it_as_recorded() {
        assert!(audio_untouched(&plain_clip(None, None)));
        assert!(audio_untouched(&plain_clip(mixed(0.0, false), None)));
        // A level or a mute saved into the file: what is in it is no longer
        // the recording, and a copy of it would carry that level as its zero.
        assert!(!audio_untouched(&plain_clip(mixed(-6.0, false), None)));
        assert!(!audio_untouched(&plain_clip(mixed(0.0, true), None)));
        // A mix saved into the file starts the levels over at zero; that is
        // not the recorded sound.
        let baked = mixed(0.0, false).map(|edit| ClipEdit {
            baked: true,
            ..edit
        });
        assert!(!audio_untouched(&plain_clip(baked, None)));
        // Trimmed, but the original is gone: the file starts somewhere inside
        // the recording, and a copy of it would sit at the wrong offset.
        let trimmed = ClipOriginal {
            duration_ms: 60_000,
            start_ms: 10_000,
            end_ms: 40_000,
        };
        assert!(!audio_untouched(&plain_clip(None, Some(trimmed))));
    }

    #[test]
    fn an_empty_id_names_the_whole_store() {
        // Why `remove` and `stems::remove` refuse an id that sanitises to
        // nothing: its folder is the store with every clip in it. Not called
        // here — on a regression the test would delete the real store.
        assert_eq!(dir(""), root());
        assert_eq!(stems::dir(""), stems::root());
        assert!(sanitize("").is_empty());
    }

    #[test]
    fn only_mixing_leaves_the_picture_alone() {
        let plan = plan(None, true, 30_000, Trim::whole(30_000), CamPart::None);
        assert_eq!(plan.video, VideoSource::Clip);
        assert!(!plan.reencode);
        assert_eq!(plan.video_start_ms, 0);
        assert_eq!(plan.stems_start_ms, 0);
        assert_eq!(plan.length_ms, 30_000);
        assert_eq!(plan.original, None, "with no trim no original is needed");
    }

    /// Shortening at the back is lossless and fast — and that is exactly the
    /// usual trim.
    #[test]
    fn trimming_only_the_tail_stays_a_copy() {
        let plan = plan(
            None,
            true,
            30_000,
            Trim {
                start_ms: 0,
                end_ms: 12_000,
            },
            CamPart::None,
        );
        assert_eq!(plan.video, VideoSource::Clip);
        assert!(!plan.reencode);
        assert_eq!(plan.length_ms, 12_000);
        assert_eq!(
            plan.original,
            Some(ClipOriginal {
                duration_ms: 30_000,
                start_ms: 0,
                end_ms: 12_000
            })
        );
    }

    /// Cutting at the front has to be frame-accurate. When copying, the cut
    /// would slide to the keyframe before it — hence re-encoding, and from the
    /// original at that, so the loss stays at one generation.
    #[test]
    fn trimming_the_head_re_encodes_from_the_original() {
        let plan = plan(
            None,
            true,
            30_000,
            Trim {
                start_ms: 4_000,
                end_ms: 12_000,
            },
            CamPart::None,
        );
        assert_eq!(plan.video, VideoSource::Original);
        assert!(plan.reencode);
        assert_eq!(plan.video_start_ms, 4_000);
        assert_eq!(plan.stems_start_ms, 4_000);
        assert_eq!(plan.length_ms, 8_000);
    }

    /// If the store was cleared out by hand the cut still has to work — then
    /// from the already-trimmed file, with a **relative** offset. The individual
    /// tracks keep their absolute one.
    #[test]
    fn a_missing_original_falls_back_to_the_clip() {
        let base = ClipOriginal {
            duration_ms: 60_000,
            start_ms: 5_000,
            end_ms: 20_000,
        };
        let plan = plan(
            Some(&base),
            false,
            15_000,
            Trim {
                start_ms: 2_000,
                end_ms: 8_000,
            },
            CamPart::None,
        );
        assert_eq!(plan.video, VideoSource::Clip);
        assert!(plan.reencode, "bildgenau muss es trotzdem sein");
        assert_eq!(
            plan.video_start_ms, 2_000,
            "the clip file already starts at 5 s"
        );
        assert_eq!(plan.stems_start_ms, 7_000, "the tracks are in the original");
        assert_eq!(plan.length_ms, 6_000);
    }

    /// Throwing the original away must not take the tracks' zero point with it.
    ///
    /// `discard_original` deletes the file and keeps the record for exactly this
    /// reason. Were the record dropped along with it, the offset would fall back
    /// to zero and every later remix would run against the picture — by the five
    /// seconds this clip was trimmed by.
    #[test]
    fn discarding_the_original_leaves_the_tracks_where_they_are() {
        let base = ClipOriginal {
            duration_ms: 60_000,
            start_ms: 5_000,
            end_ms: 20_000,
        };
        let trim = Trim {
            start_ms: 2_000,
            end_ms: 8_000,
        };

        let before = plan(Some(&base), true, 15_000, trim, CamPart::None);
        let after = plan(Some(&base), false, 15_000, trim, CamPart::None);
        assert_eq!(
            before.stems_start_ms, after.stems_start_ms,
            "the tracks' offset may not depend on whether the file is still there"
        );

        // And what it would be if the record went too — the bug this guards.
        let lost = plan(None, false, 15_000, trim, CamPart::None);
        assert_ne!(
            lost.stems_start_ms, after.stems_start_ms,
            "without the record the offset collapses to the clip's own timeline"
        );
    }

    /// A handle that did not quite sit at the end stop must not trigger an
    /// encode run.
    #[test]
    fn a_hair_off_the_edge_is_not_a_cut() {
        let plan = plan(
            None,
            true,
            30_000,
            Trim {
                start_ms: 120,
                end_ms: 29_900,
            },
            CamPart::None,
        );
        assert!(!plan.reencode);
        assert_eq!(plan.video, VideoSource::Clip);
        assert_eq!(plan.original, None);
        assert_eq!(plan.length_ms, 30_000);
    }

    /// Trimming further inwards works without undoing: the handles are on the
    /// trimmed file's timeline, the arithmetic happens in the original.
    #[test]
    fn cuts_compose_in_original_coordinates() {
        let base = ClipOriginal {
            duration_ms: 60_000,
            start_ms: 5_000,
            end_ms: 20_000,
        };
        let plan = plan(
            Some(&base),
            true,
            15_000,
            Trim {
                start_ms: 2_000,
                end_ms: 8_000,
            },
            CamPart::None,
        );
        assert_eq!(plan.video_start_ms, 7_000);
        assert_eq!(plan.stems_start_ms, 7_000);
        assert_eq!(plan.length_ms, 6_000);
        assert_eq!(
            plan.original,
            Some(ClipOriginal {
                duration_ms: 60_000,
                start_ms: 7_000,
                end_ms: 13_000
            })
        );
    }

    /// Trimmed three times over and the bookkeeping still adds up.
    #[test]
    fn three_cuts_in_a_row_still_add_up() {
        let mut base = None;
        let mut duration = 60_000;
        for _ in 0..3 {
            let plan = plan(
                base.as_ref(),
                true,
                duration,
                Trim {
                    start_ms: 1_000,
                    end_ms: duration - 1_000,
                },
                CamPart::None,
            );
            duration = plan.length_ms;
            base = plan.original;
        }
        let base = base.unwrap();
        assert_eq!(base.start_ms, 3_000);
        assert_eq!(base.end_ms, 57_000);
        assert_eq!(duration, 54_000);
    }

    /// Only change the mix although the clip has long been trimmed: the excerpt
    /// must not wander, and the tracks still need their offset.
    #[test]
    fn remixing_a_trimmed_clip_keeps_its_bounds() {
        let base = ClipOriginal {
            duration_ms: 60_000,
            start_ms: 5_000,
            end_ms: 20_000,
        };
        let plan = plan(
            Some(&base),
            true,
            15_000,
            Trim::whole(15_000),
            CamPart::None,
        );
        assert_eq!(plan.video, VideoSource::Clip);
        assert!(!plan.reencode);
        assert_eq!(
            plan.video_start_ms, 0,
            "the clip file already starts in the right place"
        );
        assert_eq!(plan.stems_start_ms, 5_000, "the tracks are in the original");
        assert_eq!(plan.length_ms, 15_000);
        assert_eq!(plan.original, Some(base));
    }

    #[test]
    fn restoring_is_a_lossless_copy_of_everything() {
        let base = ClipOriginal {
            duration_ms: 60_000,
            start_ms: 5_000,
            end_ms: 20_000,
        };
        let plan = restore_plan(&base, CamPart::None);
        assert_eq!(plan.video, VideoSource::Original);
        assert!(!plan.reencode);
        assert_eq!(plan.stems_start_ms, 0);
        assert_eq!(plan.length_ms, 60_000);
        assert_eq!(plan.original, None);
    }

    /// `-ss` applies per input. Placed only once at the front, the tracks run on
    /// offset by the trim — the audio would come from a different point in the
    /// game than the picture.
    #[test]
    fn every_input_gets_its_own_seek() {
        let plan = plan(
            None,
            true,
            30_000,
            Trim {
                start_ms: 4_000,
                end_ms: 12_000,
            },
            CamPart::None,
        );
        let list = vec![track(0, true), track(1, true)];
        let args = arguments(
            &plan,
            Path::new("C:/data/originals/x/video.mp4"),
            &list,
            &[],
            Path::new("C:/clips/x.neu.mp4"),
            EncoderId::X264,
            70,
            None,
        );

        let inputs: Vec<usize> = args
            .iter()
            .enumerate()
            .filter(|(_, arg)| *arg == "-i")
            .map(|(at, _)| at)
            .collect();
        assert_eq!(inputs.len(), 3, "Video plus zwei Spuren: {args:?}");
        for at in inputs {
            assert_eq!(
                args[at - 2],
                "-ss",
                "jede Eingabe braucht ihr -ss: {args:?}"
            );
            assert_eq!(args[at - 1], "4.000");
            // Clip and tracks may come from a friend.
            assert_eq!(args[at - 6..at - 2], crate::muxer::clip_input(), "{args:?}");
        }
    }

    /// `-t` applies to the output and has to come after all inputs — read at the
    /// front it would be an option of input 0.
    #[test]
    fn the_length_comes_after_the_last_input() {
        let plan = plan(
            None,
            true,
            30_000,
            Trim {
                start_ms: 0,
                end_ms: 12_000,
            },
            CamPart::None,
        );
        let list = vec![track(0, true)];
        let args = arguments(
            &plan,
            Path::new("C:/clips/x.mp4"),
            &list,
            &[],
            Path::new("C:/clips/x.neu.mp4"),
            EncoderId::X264,
            70,
            None,
        );
        let last_input = args.iter().rposition(|arg| arg == "-i").unwrap();
        let length = args.iter().position(|arg| arg == "-t").unwrap();
        assert!(length > last_input, "{args:?}");
        assert_eq!(args[length + 1], "12.000");
        assert!(
            args.windows(2).any(|pair| pair == ["-c:v", "copy"]),
            "{args:?}"
        );
    }

    /// If the audio still sits in the video file it shares that timeline — an
    /// `-ss` of its own would cut it a second time.
    #[test]
    fn audio_inside_the_file_inherits_the_picture_offset() {
        let plan = plan(
            None,
            true,
            30_000,
            Trim {
                start_ms: 4_000,
                end_ms: 12_000,
            },
            CamPart::None,
        );
        let list = vec![track(0, false)];
        let args = arguments(
            &plan,
            Path::new("C:/clips/x.mp4"),
            &list,
            &[],
            Path::new("C:/clips/x.neu.mp4"),
            EncoderId::X264,
            70,
            None,
        );
        assert_eq!(
            args.iter().filter(|arg| *arg == "-i").count(),
            1,
            "{args:?}"
        );
        assert_eq!(
            args.iter().filter(|arg| *arg == "-ss").count(),
            1,
            "{args:?}"
        );
        let filter = args
            .iter()
            .position(|arg| arg == "-filter_complex")
            .unwrap();
        assert!(args[filter + 1].contains("0:a:0"), "{}", args[filter + 1]);
    }

    /// The store must not sit where startup cleans up — otherwise the original
    /// would be gone after the next program start.
    #[test]
    fn originals_live_outside_the_scratch_folders() {
        assert!(!root().starts_with(crate::preview::dir()));
        assert!(!root().starts_with(stems::root()));
        assert!(!root().starts_with(config::data_dir().join("temp")));
        assert!(!root().starts_with(config::data_dir().join("buffer")));
    }

    /// [`archives_the_clip`] for a clip that is `already_trimmed` or not, a
    /// save that `keeps_original` or not, and a store that holds one or not.
    fn archives(already_trimmed: bool, keeps_original: bool, archive_exists: bool) -> bool {
        let base = ClipOriginal {
            duration_ms: 60_000,
            start_ms: 5_000,
            end_ms: 35_000,
        };
        let clip = plain_clip(None, already_trimmed.then_some(base));
        let saved = plan(
            clip.original.as_ref(),
            archive_exists,
            30_000,
            if keeps_original {
                Trim {
                    start_ms: 1_000,
                    end_ms: 20_000,
                }
            } else {
                Trim::whole(30_000)
            },
            CamPart::None,
        );
        // Without a trim before it and none now, the plan keeps no record.
        assert_eq!(saved.original.is_some(), keeps_original || already_trimmed);
        archives_the_clip(&clip, &saved, archive_exists)
    }

    /// The first cut files the clip away — that is where the original comes
    /// from at all.
    #[test]
    fn the_first_cut_files_the_recording_away() {
        assert!(archives(false, true, false));
    }

    /// A further cut on an already filed clip must leave the store alone,
    /// otherwise the trimmed file would overwrite the recording.
    #[test]
    fn a_further_cut_leaves_the_store_alone() {
        assert!(!archives(true, true, true));
    }

    /// The one that cost footage: after "throw the original away" the record
    /// stays on the clip while the file is gone. Cutting again then looked like
    /// a first cut — and filed the *trimmed* file away as the recording, with a
    /// note claiming the full length. "Undo trim" afterwards handed back the
    /// short file as the whole one, and everything cut away the first time was
    /// gone.
    #[test]
    fn a_discarded_original_is_never_filed_again() {
        assert!(
            !archives(true, true, false),
            "the trimmed file must not become the original"
        );
    }

    /// Nothing trimmed, nothing to keep — then there is nothing to file either.
    #[test]
    fn without_a_trim_nothing_is_filed() {
        assert!(!archives(false, false, false));
    }

    /// The whole recording lying there again is what tells a completed undo
    /// from an ordinary trimmed clip — on disk the two look the same.
    #[test]
    fn a_file_at_full_length_reads_as_a_completed_undo() {
        let base = ClipOriginal {
            duration_ms: 60_000,
            start_ms: 5_000,
            end_ms: 20_000,
        };
        assert!(is_the_whole_recording(Some(&base), 60_000));
        assert!(
            is_the_whole_recording(Some(&base), 59_900),
            "a remux shifts the last frame by a hair"
        );
        assert!(
            !is_the_whole_recording(Some(&base), 15_000),
            "the excerpt is not the recording"
        );
        assert!(
            !is_the_whole_recording(None, 60_000),
            "without a record there is nothing that was undone"
        );
    }

    /// Why the fallback "the audio still sits in the file" stays safe.
    ///
    /// Those tracks are read in coordinates of the video and therefore inherit
    /// its offset (invariant 2), while the individual tracks beside it get the
    /// absolute one. Mixing the two up would put the sound seconds off the
    /// picture — and it cannot happen, because a written clip never has more
    /// than the one mixed track for `stems::tracks` to pull apart again.
    #[test]
    fn a_written_clip_keeps_at_most_one_audio_track() {
        let cases = [
            plan(None, true, 30_000, Trim::whole(30_000), CamPart::None),
            plan(
                None,
                true,
                30_000,
                Trim {
                    start_ms: 4_000,
                    end_ms: 12_000,
                },
                CamPart::None,
            ),
            plan(
                Some(&ClipOriginal {
                    duration_ms: 60_000,
                    start_ms: 5_000,
                    end_ms: 20_000,
                }),
                true,
                15_000,
                Trim {
                    start_ms: 2_000,
                    end_ms: 8_000,
                },
                CamPart::None,
            ),
            restore_plan(
                &ClipOriginal {
                    duration_ms: 60_000,
                    start_ms: 5_000,
                    end_ms: 20_000,
                },
                CamPart::None,
            ),
        ];
        let list = vec![track(0, true), track(1, true), track(2, true)];
        for plan in &cases {
            let args = arguments(
                plan,
                Path::new("C:/data/originals/x/video.mp4"),
                &list,
                &[],
                Path::new("C:/clips/x.neu.mp4"),
                EncoderId::X264,
                70,
                None,
            );
            let audio = args
                .iter()
                .enumerate()
                .filter(|(at, arg)| *arg == "-map" && args[at + 1] != "0:v:0")
                .count();
            assert!(audio <= 1, "{plan:?} writes {audio} audio tracks: {args:?}");
        }
    }

    /// The counterpart from the other side: a clip that has already been cut
    /// carries its audio inside the file, and that audio may not be seeked to
    /// the **original's** offset a second time.
    #[test]
    fn audio_inside_a_trimmed_file_ignores_the_tracks_offset() {
        let base = ClipOriginal {
            duration_ms: 60_000,
            start_ms: 5_000,
            end_ms: 20_000,
        };
        let plan = plan(
            Some(&base),
            false,
            15_000,
            Trim {
                start_ms: 2_000,
                end_ms: 8_000,
            },
            CamPart::None,
        );
        assert_eq!(plan.stems_start_ms, 7_000, "the tracks would sit at 7 s");
        assert_eq!(plan.video_start_ms, 2_000, "the file itself starts at 5 s");

        let args = arguments(
            &plan,
            Path::new("C:/clips/x.mp4"),
            &[track(0, false)],
            &[],
            Path::new("C:/clips/x.neu.mp4"),
            EncoderId::X264,
            70,
            None,
        );
        let seeks: Vec<&String> = args
            .iter()
            .enumerate()
            .filter(|(at, arg)| *arg == "-ss" && at + 1 < args.len())
            .map(|(at, _)| &args[at + 1])
            .collect();
        assert_eq!(seeks, ["2.000"], "only the picture is seeked: {args:?}");
    }

    /// SAVE-7: a sound-only edit no longer moves the picture another 21.33 ms.
    #[test]
    fn an_edit_leaves_the_zero_point_where_it_is() {
        let plan = plan(None, true, 30_000, Trim::whole(30_000), CamPart::None);
        let list = vec![track(0, true), track(1, true)];
        let args = arguments(
            &plan,
            Path::new("C:/clips/x.mp4"),
            &list,
            &[],
            Path::new("C:/clips/x.neu.mp4"),
            EncoderId::X264,
            70,
            None,
        );
        assert!(!args.iter().any(|a| a == "-avoid_negative_ts"), "{args:?}");
    }

    /// x264 is the fallback when the hardware refuses — it always has to produce
    /// a complete command line.
    #[test]
    fn every_encoder_yields_a_complete_line() {
        for encoder in [
            EncoderId::Nvenc,
            EncoderId::Amf,
            EncoderId::Qsv,
            EncoderId::X264,
        ] {
            let args = video_args(encoder, 70);
            assert!(args.contains(&"-c:v".to_string()), "{encoder:?}: {args:?}");
            assert!(
                args.contains(&"-pix_fmt".to_string()),
                "{encoder:?}: {args:?}"
            );
        }
    }

    /// Aiming at the recording's own bitrate gave the same size back at one
    /// generation less quality. `-b:v 0` is the exception that proves it: NVENC
    /// needs it to read `-cq` as the target rather than as a ceiling.
    #[test]
    fn no_encoder_aims_at_a_bitrate_any_more() {
        for encoder in [
            EncoderId::Nvenc,
            EncoderId::Amf,
            EncoderId::Qsv,
            EncoderId::X264,
        ] {
            let args = video_args(encoder, 70);
            if let Some(at) = args.iter().position(|a| a == "-b:v") {
                assert_eq!(
                    args[at + 1],
                    "0",
                    "{encoder:?} still aims at a bitrate: {args:?}"
                );
            }
        }
    }

    /// Better quality has to mean a smaller quantiser, and nothing may leave the
    /// range where H.264 still produces a picture worth its bytes.
    #[test]
    fn quality_maps_onto_a_sane_quantiser() {
        // The encoder's own pairing — quality 70 is a quantiser of 24, and x264
        // at CRF 20 sits in the same place for game footage.
        assert_eq!(quantiser(70), 20);
        assert!(quantiser(85) < quantiser(70));
        assert!(quantiser(55) > quantiser(70));
        for quality in [0, 1, 50, 70, 100, 999] {
            assert!((14..=28).contains(&quantiser(quality)), "quality {quality}");
        }
    }

    /// A first cut swapped in for `clip`: the clip file and the finished
    /// render as two files in a scratch folder, the store under the clip's own
    /// id. Returns what the clip file holds afterwards and whether the store
    /// got a copy, and clears both away again.
    fn first_cut_of(clip: Clip) -> (Vec<u8>, bool) {
        let scratch =
            std::env::temp_dir().join(format!("clippiboy-{}-{}", clip.id, std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let target = scratch.join("clip.mp4");
        let temp = scratch.join("clip.neu.mp4");
        std::fs::write(&target, b"the whole recording").unwrap();
        std::fs::write(&temp, b"the excerpt").unwrap();
        let clip = Clip {
            path: target.to_string_lossy().into_owned(),
            ..clip
        };
        remove(&clip.id);
        let first = plan(
            None,
            false,
            30_000,
            Trim {
                start_ms: 5_000,
                end_ms: 20_000,
            },
            CamPart::None,
        );

        let swapped = swap_in(&clip, &first, &temp, &target);
        let archived = video_path(&clip.id).is_file();
        let kept = std::fs::read(&target).unwrap();
        remove(&clip.id);
        let _ = std::fs::remove_dir_all(dir(&clip.id));
        let _ = std::fs::remove_dir_all(&scratch);
        swapped.unwrap();
        (kept, archived)
    }

    /// A recording runs for an hour and keeps no untouched copy: its first cut
    /// replaces the file in place, and nothing lands in the originals store.
    /// Filed away, a ten-minute recording on a second drive left gigabytes
    /// behind in `AppData` for a trim the user meant as final.
    #[test]
    fn a_recording_is_trimmed_without_an_untouched_copy() {
        let recording = Clip {
            id: "recording-first-cut-test".into(),
            recording: true,
            ..plain_clip(None, None)
        };
        // The record still stands: the tracks sit in the recording's
        // coordinates, and a later remix needs the offset.
        let first = plan(
            None,
            false,
            30_000,
            Trim {
                start_ms: 5_000,
                end_ms: 20_000,
            },
            CamPart::None,
        );
        assert!(!archives_the_clip(&recording, &first, false));
        assert_eq!(
            first.original.map(|original| original.start_ms),
            Some(5_000)
        );

        let (kept, archived) = first_cut_of(recording);
        assert_eq!(kept, b"the excerpt");
        assert!(!archived, "a recording was filed away as an original");
    }

    /// The same first cut on a clip still files the recording away, so the
    /// trim can be undone as before.
    #[test]
    fn a_clip_still_keeps_its_untouched_copy() {
        let clip = Clip {
            id: "clip-first-cut-test".into(),
            ..plain_clip(None, None)
        };
        let (kept, archived) = first_cut_of(clip);
        assert_eq!(kept, b"the excerpt");
        assert!(archived, "the clip's original was not kept");
    }

    /// A facecam store whose cam failed to go in: cam and facts in the store,
    /// the clip file the clean picture. Returns the clip, its file and the
    /// scratch folder it lies in.
    fn clip_whose_cam_failed(id: &str) -> (Clip, PathBuf, PathBuf) {
        let scratch = std::env::temp_dir().join(format!("clippiboy-{id}-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let target = scratch.join("clip.mp4");
        std::fs::write(&target, b"the clean picture").unwrap();
        let clip = Clip {
            id: id.into(),
            path: target.to_string_lossy().into_owned(),
            ..plain_clip(None, None)
        };
        remove_everything(&clip.id);
        std::fs::create_dir_all(dir(&clip.id)).unwrap();
        std::fs::write(crate::facecam::cam_path(&clip.id), b"the cam").unwrap();
        std::fs::write(crate::facecam::facts_path(&clip.id), b"{}").unwrap();
        (clip, target, scratch)
    }

    /// The swap fails and the clean picture goes back: the rollback cleared
    /// the whole store folder, and the cam recording with it.
    #[test]
    fn a_rolled_back_first_cut_keeps_the_cam() {
        for (id, trim) in [
            (
                "facecam-rollback-front-test",
                Trim {
                    start_ms: 5_000,
                    end_ms: 30_000,
                },
            ),
            ("facecam-rollback-whole-test", Trim::whole(30_000)),
        ] {
            let (clip, target, scratch) = clip_whose_cam_failed(id);
            let cut = plan(None, true, 30_000, trim, CamPart::Shown { differs: true });
            assert!(archives_the_clip(&clip, &cut, false));
            // No finished render: the swap fails after the clean picture was filed away.
            let swapped = swap_in(&clip, &cut, &scratch.join("clip.neu.mp4"), &target);
            let kept = std::fs::read(&target);
            let cam = crate::facecam::cam_path(&clip.id).is_file();
            let facts = crate::facecam::has_store(&clip.id);
            let leftovers = (note_path(&clip.id).exists(), video_path(&clip.id).exists());
            remove_everything(&clip.id);
            let _ = std::fs::remove_dir_all(&scratch);
            assert!(swapped.is_err(), "{id}");
            assert_eq!(kept.unwrap(), b"the clean picture", "{id}");
            assert!(cam && facts, "{id}: the cam store went with the rollback");
            assert_eq!(leftovers, (false, false), "{id}");
        }
    }

    /// A save that only changes the mix on a clip whose cam failed files the
    /// clean picture away with no trim to note — it used to abort the app on
    /// the plan's missing record.
    #[test]
    fn a_mix_save_on_a_clip_whose_cam_failed_files_the_clean_picture() {
        let (clip, target, scratch) = clip_whose_cam_failed("facecam-failed-mix-save-test");
        let save = plan(
            None,
            true,
            30_000,
            Trim::whole(30_000),
            CamPart::Shown { differs: true },
        );
        assert_eq!(
            (save.video, save.original),
            (VideoSource::CleanWithCam, None)
        );
        let temp = scratch.join("clip.neu.mp4");
        std::fs::write(&temp, b"clean picture and cam").unwrap();
        let swapped = swap_in(&clip, &save, &temp, &target);
        let kept = std::fs::read(&target);
        let clean = std::fs::read(video_path(&clip.id));
        let cam = crate::facecam::cam_path(&clip.id).is_file();
        let note = note_path(&clip.id).exists();
        remove_everything(&clip.id);
        let _ = std::fs::remove_dir_all(&scratch);
        swapped.unwrap();
        assert_eq!(kept.unwrap(), b"clean picture and cam");
        assert_eq!(clean.unwrap(), b"the clean picture");
        assert!(cam);
        assert!(!note, "the whole-recording note outlived the swap");
    }

    /// An in-place cut (no untouched copy) swapped in for `clip` under `plan`,
    /// and then the crash: the database never heard of it. `stale_note` is a
    /// note left over in the store beside it. Returns the row after `repair`
    /// and whether the cut's marker is still there, and clears everything away.
    fn crashed_after_an_in_place_cut(
        clip: Clip,
        plan: &RenderPlan,
        stale_note: Option<ClipOriginal>,
    ) -> (Clip, bool) {
        let scratch =
            std::env::temp_dir().join(format!("clippiboy-{}-{}", clip.id, std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let target = scratch.join("clip.mp4");
        let temp = scratch.join("clip.neu.mp4");
        std::fs::write(&target, b"the whole recording").unwrap();
        std::fs::write(&temp, b"the excerpt").unwrap();
        let clip = Clip {
            path: target.to_string_lossy().into_owned(),
            size_bytes: b"the whole recording".len() as u64,
            ..clip
        };
        remove(&clip.id);
        let lib = Mutex::new(Some(crate::clips::Library::in_memory().unwrap()));
        lib.lock().as_ref().unwrap().insert(&clip).unwrap();

        let swapped = swap_in(&clip, plan, &temp, &target);
        if let Some(note) = stale_note {
            write_note(&clip.id, &note).unwrap();
        }
        repair(&lib);

        let row = lib.lock().as_ref().unwrap().get(&clip.id).unwrap().unwrap();
        let marked = in_place_path(&clip.id).is_file();
        let kept = std::fs::read(&target).unwrap();
        remove(&clip.id);
        let _ = std::fs::remove_dir_all(&scratch);
        swapped.unwrap();
        assert_eq!(kept, b"the excerpt", "the cut was not swapped in");
        (row, marked)
    }

    /// A recording's first cut replaces the file in place; a crash before the
    /// database write used to leave the row with no record at all, so the
    /// tracks fell back to offset 0 and the next mix save baked them out of
    /// sync into a file whose trim is final.
    #[test]
    fn a_recordings_first_cut_keeps_its_offset_through_a_crash() {
        let recording = Clip {
            id: "recording-crash-test".into(),
            recording: true,
            ..plain_clip(None, None)
        };
        let first = plan(
            None,
            false,
            30_000,
            Trim {
                start_ms: 5_000,
                end_ms: 20_000,
            },
            CamPart::None,
        );
        let (row, marked) = crashed_after_an_in_place_cut(recording, &first, None);
        assert_eq!(row.original.map(|original| original.start_ms), Some(5_000));
        assert_eq!(row.size_bytes, b"the excerpt".len() as u64);
        assert!(!marked, "the marker outlived the record it carried");
    }

    /// The same for a clip whose original was thrown away: a further front cut
    /// is in place too, and the record must move to the new start.
    #[test]
    fn a_cut_after_the_original_was_discarded_keeps_its_offset_through_a_crash() {
        let before = ClipOriginal {
            duration_ms: 60_000,
            start_ms: 5_000,
            end_ms: 35_000,
        };
        let clip = Clip {
            id: "discarded-crash-test".into(),
            ..plain_clip(None, Some(before))
        };
        let further = plan(
            Some(&before),
            false,
            30_000,
            Trim {
                start_ms: 3_000,
                end_ms: 30_000,
            },
            CamPart::None,
        );
        assert!(!archives_the_clip(&clip, &further, false));
        let (row, marked) = crashed_after_an_in_place_cut(clip, &further, None);
        assert_eq!(row.original.map(|original| original.start_ms), Some(8_000));
        assert_eq!(
            row.original.map(|original| original.duration_ms),
            Some(60_000)
        );
        assert!(!marked);
    }

    /// A note left over beside an in-place cut is older than the cut: repair's
    /// "note without a recording" arm must neither take its word nor clear
    /// the marker away with it.
    #[test]
    fn a_stale_note_does_not_outvote_an_in_place_cut() {
        let recording = Clip {
            id: "recording-stale-note-test".into(),
            recording: true,
            ..plain_clip(None, None)
        };
        let first = plan(
            None,
            false,
            30_000,
            Trim {
                start_ms: 5_000,
                end_ms: 20_000,
            },
            CamPart::None,
        );
        let stale = ClipOriginal {
            duration_ms: 30_000,
            start_ms: 2_000,
            end_ms: 30_000,
        };
        let (row, marked) = crashed_after_an_in_place_cut(recording, &first, Some(stale));
        assert_eq!(row.original.map(|original| original.start_ms), Some(5_000));
        assert!(!marked);
    }

    /// A crash after the marker but before the swap: the file is still the
    /// one the row describes, so the row stands and the marker goes.
    #[test]
    fn a_marker_for_a_swap_that_never_happened_changes_nothing() {
        let scratch =
            std::env::temp_dir().join(format!("clippiboy-unswapped-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let target = scratch.join("clip.mp4");
        std::fs::write(&target, b"the whole recording").unwrap();
        let clip = Clip {
            id: "recording-unswapped-test".into(),
            recording: true,
            path: target.to_string_lossy().into_owned(),
            size_bytes: b"the whole recording".len() as u64,
            ..plain_clip(None, None)
        };
        remove(&clip.id);
        let lib = Mutex::new(Some(crate::clips::Library::in_memory().unwrap()));
        lib.lock().as_ref().unwrap().insert(&clip).unwrap();
        let cut = ClipOriginal {
            duration_ms: 30_000,
            start_ms: 5_000,
            end_ms: 20_000,
        };
        write_in_place(
            &clip.id,
            &InPlace {
                original: cut,
                bytes: 11,
                length_ms: 15_000,
            },
        )
        .unwrap();

        let changed = repair(&lib);
        let row = lib.lock().as_ref().unwrap().get(&clip.id).unwrap().unwrap();
        let marked = in_place_path(&clip.id).is_file();
        remove(&clip.id);
        let _ = std::fs::remove_dir_all(&scratch);
        assert_eq!(changed, 0);
        assert_eq!(row.original, None, "a cut that never happened was recorded");
        assert!(!marked, "the marker stayed behind");
    }

    /// `heal` after a failed database write takes the run's own record — the
    /// measured one — over a note left in the store, and drops the marker
    /// once the row describes the file.
    #[test]
    fn heal_records_the_runs_own_cut() {
        let scratch = std::env::temp_dir().join(format!("clippiboy-heal-{}", std::process::id()));
        std::fs::create_dir_all(&scratch).unwrap();
        let target = scratch.join("clip.mp4");
        std::fs::write(&target, b"the excerpt").unwrap();
        let clip = Clip {
            id: "recording-heal-test".into(),
            recording: true,
            path: target.to_string_lossy().into_owned(),
            size_bytes: b"the whole recording".len() as u64,
            ..plain_clip(None, None)
        };
        remove(&clip.id);
        let lib = Mutex::new(Some(crate::clips::Library::in_memory().unwrap()));
        lib.lock().as_ref().unwrap().insert(&clip).unwrap();
        let planned = ClipOriginal {
            duration_ms: 30_000,
            start_ms: 5_000,
            end_ms: 20_000,
        };
        write_in_place(
            &clip.id,
            &InPlace {
                original: planned,
                bytes: 11,
                length_ms: 15_000,
            },
        )
        .unwrap();
        write_note(
            &clip.id,
            &ClipOriginal {
                duration_ms: 30_000,
                start_ms: 2_000,
                end_ms: 30_000,
            },
        )
        .unwrap();
        let written = ClipOriginal {
            end_ms: 19_900,
            ..planned
        };

        let healed = heal_by(&lib, &clip.id, Some(written), &|_: &Path| Some(14_900));
        let row = lib.lock().as_ref().unwrap().get(&clip.id).unwrap().unwrap();
        let marked = in_place_path(&clip.id).is_file();
        remove(&clip.id);
        let _ = std::fs::remove_dir_all(&scratch);
        assert!(healed);
        assert_eq!(
            row.original,
            Some(ClipOriginal {
                duration_ms: 30_000,
                start_ms: 5_000,
                end_ms: 19_900
            })
        );
        assert_eq!((row.duration_ms, row.size_bytes), (14_900, 11));
        assert!(!marked, "the marker outlived the record");
    }

    /// Timing, not a check: `cargo test --lib -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn a_thousand_clips_repair_quickly() {
        let dir = std::env::temp_dir().join(format!("clippiboy-repair-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lib = Mutex::new(Some(crate::clips::Library::in_memory().unwrap()));
        for n in 0..1000 {
            let path = dir.join(format!("{n}.mp4"));
            std::fs::write(&path, b"0123456789").unwrap();
            let mut clip = plain_clip(None, None);
            clip.id = format!("repair-timing-{n}");
            clip.path = path.to_string_lossy().into_owned();
            clip.created_at = n;
            clip.size_bytes = 10;
            lib.lock().as_ref().unwrap().insert(&clip).unwrap();
        }
        let started = std::time::Instant::now();
        repair(&lib);
        println!("repair of 1000 clips: {:?}", started.elapsed());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
