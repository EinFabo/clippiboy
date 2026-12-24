//! Share links: a clip on clippiboy.com/c/<id> for five days.
//!
//! The opposite of `share.rs` on purpose — that one goes from PC to PC and keeps
//! nothing anywhere; this one leaves a copy on the friends server's R2 bucket,
//! so whoever has the link can watch it in a browser or right in Discord.
//!
//! The server holds the rules (three a week, 50 MB, the bucket's ceiling, see
//! `server/src/shares.ts`). The app asks first, so a clip is not shrunk only to
//! be turned away, then shrinks it if it has to and streams it up.
//!
//! The links themselves are remembered here, in `links.json`: the menu offers
//! "Copy link" instead of a second upload, and "Delete link".

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::state::AppState;

/// The server takes 50 MB. A little under, because a size-targeted encode
/// lands near its target rather than exactly on it.
const MAX_BYTES: u64 = 50 * 1024 * 1024;
const TARGET_BYTES: u64 = 46 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub id: String,
    pub url: String,
    /// ms since the epoch.
    pub expires_at: i64,
    /// The Discord account it was made with — only that one can delete it.
    /// Missing on links from before this was kept.
    #[serde(default)]
    pub owner: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quota {
    pub used: u32,
    pub limit: u32,
    pub resets_at: Option<i64>,
    pub full: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkState {
    pub signed_in: bool,
    /// `None` when the server could not be asked — offline, say.
    pub quota: Option<Quota>,
    /// By clip id, only the ones still alive.
    pub links: HashMap<String, Link>,
}

/// One clip on its way up. `stage` is `shrinking`, `uploading`, `done` or
/// `failed`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkProgress {
    pub clip_id: String,
    pub title: String,
    pub stage: &'static str,
    pub progress: f32,
    pub error: Option<String>,
}

/// Sends `link-progress` for one clip. Owned, so the upload stream can carry
/// a copy along.
#[derive(Clone)]
struct Reporter {
    app: AppHandle,
    clip_id: String,
    title: String,
}

impl Reporter {
    fn emit(&self, stage: &'static str, progress: f32, error: Option<String>) {
        let _ = self.app.emit(
            "link-progress",
            LinkProgress {
                clip_id: self.clip_id.clone(),
                title: self.title.clone(),
                stage,
                progress,
                error,
            },
        );
    }
}

// --- Uploads on their way -----------------------------------------------------------

/// One clip on its way up. Deleting the clip sets `deleted` and wakes
/// `cancel`, which breaks the upload off.
struct Upload {
    deleted: bool,
    cancel: std::sync::Arc<tokio::sync::Notify>,
}

/// Clips being uploaded right now. One upload per clip: a second click would
/// race the first through the same temp file and spend a second link of the
/// week.
static UPLOADS: Mutex<Option<HashMap<String, Upload>>> = Mutex::new(None);

/// What `link_create` answers for a clip deleted while it went up.
const DELETED: &str = "The clip was deleted.";

/// Is the clip going up as a share link right now? The clean-up by age
/// leaves such a clip for its next round (`cleanup.rs`).
pub fn uploading(id: &str) -> bool {
    UPLOADS
        .lock()
        .as_ref()
        .is_some_and(|uploads| uploads.contains_key(id))
}

/// Holds a clip's place in `UPLOADS` until the upload ends, however it ends.
struct Uploading {
    id: String,
    cancel: std::sync::Arc<tokio::sync::Notify>,
}

impl Uploading {
    fn begin(id: &str) -> Option<Self> {
        let mut uploads = UPLOADS.lock();
        let uploads = uploads.get_or_insert_with(HashMap::new);
        if uploads.contains_key(id) {
            return None;
        }
        let cancel = std::sync::Arc::new(tokio::sync::Notify::new());
        uploads.insert(
            id.to_owned(),
            Upload {
                deleted: false,
                cancel: cancel.clone(),
            },
        );
        Some(Self {
            id: id.to_owned(),
            cancel,
        })
    }

    /// Was the clip deleted while it went up?
    fn deleted(&self) -> bool {
        UPLOADS
            .lock()
            .as_ref()
            .and_then(|uploads| uploads.get(&self.id))
            .is_some_and(|upload| upload.deleted)
    }

    /// Resolves once the clip is deleted. `notify_one` keeps a permit, so a
    /// deletion before anyone waits is not missed.
    async fn cancelled(&self) {
        self.cancel.notified().await;
    }

    /// Run `keep` unless the clip was deleted — both under the lock that
    /// `clip_deleted` takes, so a deletion lands either before (and `keep` is
    /// skipped) or after (and finds the link `keep` stored).
    fn finish(&self, keep: impl FnOnce()) -> bool {
        let uploads = UPLOADS.lock();
        if uploads
            .as_ref()
            .and_then(|uploads| uploads.get(&self.id))
            .is_some_and(|upload| upload.deleted)
        {
            return false;
        }
        keep();
        true
    }
}

impl Drop for Uploading {
    fn drop(&mut self) {
        if let Some(uploads) = UPLOADS.lock().as_mut() {
            uploads.remove(&self.id);
        }
    }
}

// --- The list on disk -------------------------------------------------------------

static FILE: Mutex<()> = Mutex::new(());

fn path() -> PathBuf {
    crate::config::data_dir().join("links.json")
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

/// The live links, by clip id. Run-out ones drop off on the way.
fn load() -> HashMap<String, Link> {
    let _guard = FILE.lock();
    read_file()
}

fn read_file() -> HashMap<String, Link> {
    let mut links: HashMap<String, Link> = std::fs::read(path())
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let now = now_ms();
    links.retain(|_, link| link.expires_at > now);
    links
}

/// Read, edit and write under one lock: two uploads finishing together must
/// not write over each other's link.
fn change(edit: impl FnOnce(&mut HashMap<String, Link>)) -> Result<(), String> {
    let _guard = FILE.lock();
    let mut links = read_file();
    edit(&mut links);
    let json = serde_json::to_string_pretty(&links).map_err(|err| err.to_string())?;
    // Whole or not at all: a file torn by a crash reads as no links, and
    // the links on the server could no longer be taken down from here.
    crate::config::write_synced(&path(), &json)
        .map_err(|err| format!("Could not remember the link: {err}"))
}

// --- Talking to the server ----------------------------------------------------------

/// Its own client: the friends one gives up after 20 s, and 50 MB on a slow
/// upload line take minutes.
///
/// The calls that only ask or delete something set [`SHORT`] for themselves,
/// so a server that takes the call and then hangs is not waited on for 20
/// minutes.
fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        crate::friends::install_crypto();
        reqwest::Client::builder()
            .user_agent(concat!("ClippiBoy/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20 * 60))
            .build()
            .expect("HTTP client")
    })
}

/// The limit on a call with no clip in it, as on the friends client.
const SHORT: Duration = Duration::from_secs(20);
/// The preview picture: some hundred kilobytes.
const POSTER: Duration = Duration::from_secs(60);

fn token(app: &AppHandle) -> Result<String, String> {
    crate::friends::token(app).ok_or_else(|| "Sign in with Discord to share links.".to_string())
}

/// The body as JSON, or the server's own words for what went wrong. A 401
/// means the session `token` belongs to is gone: signed out here too, as the
/// friends side does — if it is still the current one.
async fn read(
    app: &AppHandle,
    token: &str,
    response: reqwest::Response,
) -> Result<serde_json::Value, String> {
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED {
        crate::friends::session_rejected(app, token);
    }
    let text = response.text().await.map_err(|err| err.to_string())?;
    let value: serde_json::Value = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
    if status.is_success() {
        return Ok(value);
    }
    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err("Sign in with Discord again to share links.".into());
    }
    if status == reqwest::StatusCode::FORBIDDEN {
        return Err(
            "This link was made with another Discord account. Sign in with that one to delete it."
                .into(),
        );
    }
    if value.get("reason").and_then(|r| r.as_str()) == Some("quota") {
        let resets = value.get("resetsAt").and_then(|r| r.as_i64());
        return Err(quota_message(resets));
    }
    Err(value
        .get("error")
        .and_then(|error| error.as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("The server answered {status}.")))
}

fn quota_message(resets_at: Option<i64>) -> String {
    let when = match resets_at.map(|at| (at - now_ms()).max(0) / 3_600_000) {
        Some(hours) if hours >= 24 => plural((hours + 23) / 24, "day"),
        Some(hours) if hours >= 1 => plural(hours, "hour"),
        _ => return "All links for this week are used — the next one is free shortly.".into(),
    };
    format!("All links for this week are used — the next one is free in {when}.")
}

/// "1 day", "2 days".
fn plural(count: i64, unit: &str) -> String {
    if count == 1 {
        format!("1 {unit}")
    } else {
        format!("{count} {unit}s")
    }
}

async fn fetch_quota(app: &AppHandle, token: &str) -> Result<Quota, String> {
    let response = client()
        .get(format!("{}/shares/quota", crate::friends::SERVER))
        .header("Authorization", format!("Bearer {token}"))
        .timeout(SHORT)
        .send()
        .await
        .map_err(|_| "The ClippiBoy server is not reachable right now.".to_string())?;
    serde_json::from_value(read(app, token, response).await?).map_err(|err| err.to_string())
}

// --- Commands ---------------------------------------------------------------------

#[tauri::command]
pub async fn link_state(app: AppHandle) -> Result<LinkState, String> {
    let links = load();
    let Ok(token) = token(&app) else {
        return Ok(LinkState {
            signed_in: false,
            quota: None,
            links,
        });
    };
    Ok(LinkState {
        signed_in: true,
        quota: fetch_quota(&app, &token).await.ok(),
        links,
    })
}

/// Whether a clip has a live link — for the console, which keeps no link
/// store and must not ask the server each time.
#[tauri::command]
pub fn link_exists(id: String) -> bool {
    load().contains_key(&id)
}

/// Upload a clip and put its link on the clipboard. An existing live link is
/// handed out again instead.
#[tauri::command]
pub async fn link_create(app: AppHandle, id: String) -> Result<Link, String> {
    linked(&app, id, true).await
}

/// The clip's live link, or a new one uploaded for it — what posting to a
/// channel (`webhook.rs`) falls back on when the file is too large. Nothing
/// goes on the clipboard there.
pub(crate) async fn link_for(app: &AppHandle, id: &str) -> Result<Link, String> {
    linked(app, id.to_owned(), false).await
}

/// `copy`: put the link on the clipboard and say so, as "Share as link" does.
async fn linked(app: &AppHandle, id: String, copy: bool) -> Result<Link, String> {
    let app = app.clone();
    if let Some(link) = load().remove(&id) {
        if copy {
            crate::clipboard::copy_text(&link.url)?;
            crate::notify(&app, "ok", "Link copied");
        }
        return Ok(link);
    }
    let token = token(&app)?;
    let clip = {
        let state = app.state::<AppState>();
        let guard = state.library.lock();
        let library = guard
            .as_ref()
            .ok_or("The clip database is not available.")?;
        library
            .get(&id)
            .map_err(|err| err.to_string())?
            .ok_or("That clip is gone.")?
    };
    if clip.screenshot {
        return Err("Only clips can be shared as a link.".into());
    }
    // The card of the running upload already shows it; no second one.
    let Some(uploading) = Uploading::begin(&id) else {
        return Err("This clip is already on its way up.".into());
    };
    let title = clip.title.clone().unwrap_or_else(|| {
        PathBuf::from(&clip.path)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Clip".into())
    });

    let report = Reporter {
        app: app.clone(),
        clip_id: id.clone(),
        title: title.clone(),
    };
    // Busy from the first moment: the quota question and the faststart copy
    // come before any byte goes up, and the menu must not offer a second try.
    report.emit("uploading", 0.0, None);
    let result = upload(&token, &clip, &title, &report, &uploading).await;
    let stored = match &result {
        Ok(link) => {
            let owned = Link {
                owner: crate::friends::my_id(&app),
                ..link.clone()
            };
            uploading.finish(|| {
                let _ = change(|links| {
                    links.insert(id.clone(), owned);
                });
            })
        }
        Err(_) => false,
    };
    if let (Ok(link), false) = (&result, stored) {
        // Deleted just as it landed: no menu is left to reach the link from,
        // so it comes down again instead of going on the clipboard.
        if let Err(err) = delete_remote(&app, &token, &link.id).await {
            log::warn!("share link of deleted clip {id}: {err}");
            crate::notify(
                &app,
                "error",
                format!("The clip is deleted, but its share link could not be taken down: {err} It expires on its own within 5 days."),
            );
        }
        report.emit("failed", 0.0, Some(DELETED.into()));
        return Err(DELETED.into());
    }
    match &result {
        Ok(link) => {
            report.emit("done", 1.0, None);
            let _ = app.emit("links-changed", ());
            if copy {
                let _ = crate::clipboard::copy_text(&link.url);
                crate::notify(&app, "ok", "Link copied — it expires in 5 days");
            }
        }
        Err(err) => report.emit("failed", 0.0, Some(err.clone())),
    }
    result
}

async fn upload(
    token: &str,
    clip: &crate::model::Clip,
    title: &str,
    report: &Reporter,
    uploading: &Uploading,
) -> Result<Link, String> {
    // Asked first: no point shrinking a clip for two minutes only to hear the
    // week is used up.
    let quota = fetch_quota(&report.app, token).await?;
    if quota.used >= quota.limit {
        return Err(quota_message(quota.resets_at));
    }
    if quota.full {
        return Err("Sharing is full right now — try again later.".into());
    }

    let source = PathBuf::from(&clip.path);
    let size = std::fs::metadata(&source)
        .map_err(|_| "The clip file is no longer there.".to_string())?
        .len();
    // "Leave out voice chat" / "Leave out music": those separate tracks stay
    // home, the rest of the sound is mixed again from the clip's tracks.
    // Off the async thread: a clip from before the track store has its tracks
    // pulled out of the MP4 first.
    let config = report.app.state::<AppState>().config_snapshot();
    let leave = crate::stems::LeaveOut::of(&config);
    let without = if leave.any() {
        let (clip, sources) = (clip.clone(), config.sources);
        tokio::task::spawn_blocking(move || crate::stems::public_sound(&clip, &sources, leave))
            .await
            .unwrap_or(crate::stems::PublicSound::Impossible)
    } else {
        crate::stems::PublicSound::Unchanged
    };
    let remix = match without {
        crate::stems::PublicSound::Remix(remix) => Some(remix),
        crate::stems::PublicSound::Impossible => {
            // Said, not refused: the link was asked for.
            log::warn!("share link {}: voice or music was to stay out, but the clip's tracks are not there to mix without it", clip.id);
            crate::notify(&report.app, "error", crate::commands::VOICE_OR_MUSIC_KEPT);
            None
        }
        crate::stems::PublicSound::Unchanged => None,
    };
    let temp = crate::config::data_dir()
        .join("temp")
        .join(format!("link-{}.mp4", clip.id));
    let _ = std::fs::create_dir_all(temp.parent().unwrap());
    // Small enough already: the original's picture and its one mixed sound go,
    // in full quality — with the index moved to the front, which a saved clip
    // leaves at the end (see muxer.rs). Without it a browser and Discord's
    // player fetch the file's tail before the first frame. The raw source
    // tracks and the metadata stay home. Should that copy fail or come out too
    // big, the clip goes the shrink route instead — never as it is.
    let copied = if size <= MAX_BYTES {
        let moved = {
            let (source, temp, remix) = (source.clone(), temp.clone(), remix.clone());
            tokio::task::spawn_blocking(move || match remix {
                None => faststart(&source, &temp, "preparing a clip for its link"),
                Some(remix) => {
                    // The tracks cut to the file's own length, not the row's.
                    let length_ms =
                        crate::muxer::probe_duration_ms(&source).unwrap_or(remix.length_ms);
                    let remix = crate::stems::Remix { length_ms, ..remix };
                    remix_copy(&source, &temp, &remix, "preparing a clip for its link")
                }
            })
            .await
        };
        match moved {
            Ok(Ok(())) if std::fs::metadata(&temp).is_ok_and(|meta| meta.len() <= MAX_BYTES) => {
                true
            }
            other => {
                log::warn!("share link {}: copy for the link failed or too big, shrinking instead: {other:?}", clip.id);
                let _ = std::fs::remove_file(&temp);
                false
            }
        }
    } else {
        false
    };
    let (file, temporary) = if copied {
        (temp.clone(), Some(temp))
    } else {
        report.emit("shrinking", 0.0, None);
        let shrinking = {
            let report = report.clone();
            let temp = temp.clone();
            tokio::task::spawn_blocking(move || {
                let state = report.app.state::<AppState>();
                let progress = |value: f32| report.emit("shrinking", value, None);
                crate::commands::shrink(
                    &state,
                    &report.clip_id,
                    TARGET_BYTES,
                    &temp,
                    &progress,
                    crate::export::Orientation::Landscape,
                    None,
                    leave,
                )
            })
        };
        let written = shrinking.await.map_err(|err| err.to_string())??.bytes;
        if written > MAX_BYTES {
            let _ = std::fs::remove_file(&temp);
            return Err("This clip is too long to fit in 50 MB. Trim it first.".into());
        }
        (temp.clone(), Some(temp))
    };

    // Deleted while it was being shrunk: nothing goes up. Deleted while it
    // goes up: the request is dropped and the server's catch removes the
    // half-stored clip. Its row stays as a failed upload: five a week are
    // free, past that each one counts as one of the week's links.
    let result = if uploading.deleted() {
        Err(DELETED.to_string())
    } else {
        tokio::select! {
            sent = send(token, clip, title, &file, report) => sent,
            () = uploading.cancelled() => Err(DELETED.to_string()),
        }
    };
    if let Some(temp) = temporary {
        let _ = std::fs::remove_file(temp);
    }
    let link = result?;

    // The preview picture for Discord and the page. Without it the link still
    // works, so a failure here is only logged.
    if let Some(thumb) = clip
        .thumb_path
        .as_ref()
        .and_then(|path| std::fs::read(path).ok())
    {
        let sent = client()
            .put(format!(
                "{}/shares/{}/poster",
                crate::friends::SERVER,
                link.id
            ))
            .header("Authorization", format!("Bearer {token}"))
            .header("Content-Type", "image/jpeg")
            .body(thumb)
            .timeout(POSTER)
            .send()
            .await;
        if let Err(err) = sent {
            log::warn!("share link {}: no poster: {err}", link.id);
        }
    }
    crate::telemetry::used(crate::telemetry::Feature::ShareLink);
    Ok(link)
}

/// The arguments of the link copy: the first picture and the first sound (the
/// mix; a clip's raw source tracks come after it), no metadata or chapters,
/// the index at the front. Nothing is re-encoded.
/// What a link's page shows of the uploader: `name=1` for the name, and
/// `friend=0` when "Add <name> as friend" is not wanted under it — the server
/// keeps the button when nothing is said, for apps from before the setting.
fn link_identity(name: bool, friend: bool) -> Vec<(&'static str, String)> {
    match (name, friend) {
        (false, _) => Vec::new(),
        (true, true) => vec![("name", "1".into())],
        (true, false) => vec![("name", "1".into()), ("friend", "0".into())],
    }
}

fn faststart_args(source: &std::path::Path, output: &std::path::Path) -> Vec<std::ffi::OsString> {
    let mut args: Vec<std::ffi::OsString> = ["-y", "-hide_banner", "-loglevel", "error"]
        .into_iter()
        .chain(crate::child::PROGRESS)
        .chain(crate::muxer::clip_input())
        .chain(["-i"])
        .map(Into::into)
        .collect();
    args.push(source.into());
    args.extend(
        [
            "-map",
            "0:v:0",
            "-map",
            "0:a:0?",
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
            "-c",
            "copy",
            "-movflags",
            "+faststart",
        ]
        .iter()
        .map(std::ffi::OsString::from),
    );
    args.push(output.into());
    args
}

/// The link copy without a track: the picture copied as it is, the sound
/// mixed again from the tracks `remix` keeps (none: no sound), the index at
/// the front.
fn remix_args(
    source: &std::path::Path,
    output: &std::path::Path,
    remix: &crate::stems::Remix,
) -> Vec<String> {
    let mut args: Vec<String> = ["-y", "-hide_banner", "-loglevel", "error"]
        .map(String::from)
        .to_vec();
    args.extend(crate::child::PROGRESS.map(String::from));
    args.extend(crate::muxer::clip_input().map(String::from));
    args.push("-i".into());
    args.push(source.to_string_lossy().to_string());
    args.extend(remix.inputs());
    args.extend(["-map", "0:v:0"].map(String::from));
    match remix.filter(1) {
        Some(graph) => {
            args.extend([
                "-filter_complex".into(),
                graph,
                "-map".into(),
                crate::stems::MIX_LABEL.into(),
            ]);
            args.extend(["-c:a", "aac", "-b:a", "192k"].map(String::from));
        }
        None => args.push("-an".into()),
    }
    args.extend(
        [
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
            "-c:v",
            "copy",
            "-movflags",
            "+faststart",
        ]
        .map(String::from),
    );
    args.push(output.to_string_lossy().to_string());
    args
}

/// The copy [`remix_args`] describes. An export of a clip that already fits
/// its target makes the same one (`commands::shrink`).
pub(crate) fn remix_copy(
    source: &std::path::Path,
    output: &std::path::Path,
    remix: &crate::stems::Remix,
    doing: &str,
) -> Result<(), String> {
    let mut command = crate::muxer::ffmpeg();
    command.args(remix_args(source, output, remix));
    crate::muxer::run(&mut command, doing, crate::child::MOVING)
}

/// Copy the clip with its index at the front, as [`faststart_args`] says.
/// Sending to a friend makes the same copy of a clip that still carries its
/// source tracks (`share.rs`). `doing` names the step in an error.
pub(crate) fn faststart(
    source: &std::path::Path,
    output: &std::path::Path,
    doing: &str,
) -> Result<(), String> {
    let mut command = crate::muxer::ffmpeg();
    command.args(faststart_args(source, output));
    crate::muxer::run(&mut command, doing, crate::child::MOVING)
}

/// Stream the file up, reporting as the chunks leave.
async fn send(
    token: &str,
    clip: &crate::model::Clip,
    title: &str,
    file: &std::path::Path,
    report: &Reporter,
) -> Result<Link, String> {
    let friends = report.app.state::<AppState>().config_snapshot().friends;
    let source = tokio::fs::File::open(file)
        .await
        .map_err(|err| format!("Could not read the clip: {err}"))?;
    let total = source
        .metadata()
        .await
        .map_err(|err| format!("Could not read the clip: {err}"))?
        .len();
    let mut params = vec![
        ("title", title.to_owned()),
        ("width", clip.width.to_string()),
        ("height", clip.height.to_string()),
    ];
    if let Some(game) = &clip.game {
        params.push(("game", game.clone()));
    }
    // Not the friend tags ("with Luca"): who played along stays among
    // friends, a link is public.
    for tag in clip
        .tags
        .iter()
        .filter(|tag| !crate::clips::is_friend_tag(tag))
    {
        params.push(("tag", tag.clone()));
    }
    params.extend(link_identity(
        friends.name_on_links,
        friends.friend_on_links,
    ));
    let url =
        reqwest::Url::parse_with_params(&format!("{}/shares", crate::friends::SERVER), &params)
            .map_err(|err| err.to_string())?;

    const CHUNK: usize = 256 * 1024;
    report.emit("uploading", 0.0, None);
    let app = report.app.clone();
    // A chunk at a time off the disk: never the whole clip in memory.
    let report = report.clone();
    let stream = futures_util::stream::try_unfold((source, 0u64), move |(mut source, sent)| {
        let report = report.clone();
        async move {
            use tokio::io::AsyncReadExt;
            let mut chunk = vec![0u8; CHUNK];
            let read = source.read(&mut chunk).await?;
            if read == 0 {
                return Ok::<_, std::io::Error>(None);
            }
            chunk.truncate(read);
            let sent = sent + read as u64;
            // Progress as reqwest pulls the next chunk — close enough to what has left.
            report.emit("uploading", sent as f32 / total.max(1) as f32, None);
            Ok(Some((chunk, (source, sent))))
        }
    });
    let response = client()
        .post(url)
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "video/mp4")
        .header("Content-Length", total.to_string())
        .body(reqwest::Body::wrap_stream(stream))
        .send()
        .await
        .map_err(|_| "The upload broke off. Check your connection and try again.".to_string())?;
    serde_json::from_value(read(&app, token, response).await?).map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn link_delete(app: AppHandle, id: String) -> Result<(), String> {
    let result = take_down(&app, &id).await;
    match &result {
        Ok(true) => crate::notify(&app, "ok", "Link deleted"),
        Ok(false) => {}
        Err(err) => crate::notify(&app, "error", err.clone()),
    }
    result.map(|_| ())
}

/// A clip deleted from the library takes its link along: afterwards no menu
/// is left to reach it from.
pub fn clip_deleted(app: &AppHandle, id: &str) {
    // Still on its way up: the upload breaks off, or `link_create` takes the
    // link down should it land in the same moment.
    if let Some(upload) = UPLOADS
        .lock()
        .as_mut()
        .and_then(|uploads| uploads.get_mut(id))
    {
        upload.deleted = true;
        upload.cancel.notify_one();
    }
    if !load().contains_key(id) {
        return;
    }
    let app = app.clone();
    let id = id.to_owned();
    tauri::async_runtime::spawn(async move {
        if let Err(err) = take_down(&app, &id).await {
            log::warn!("share link of deleted clip {id}: {err}");
            // The entry has no clip to hang on any more.
            let _ = change(|links| {
                links.remove(&id);
            });
            let _ = app.emit("links-changed", ());
            crate::notify(
                &app,
                "error",
                format!("The clip is deleted, but its share link could not be taken down: {err} It expires on its own within 5 days."),
            );
        }
    });
}

/// After the account is deleted, its links are gone from the server too.
pub fn forget_all(app: &AppHandle) {
    let _ = change(HashMap::clear);
    let _ = app.emit("links-changed", ());
}

/// Delete a clip's link on the server and forget it. `false` when there was
/// none to delete.
async fn take_down(app: &AppHandle, id: &str) -> Result<bool, String> {
    let Some(link) = load().remove(id) else {
        return Ok(false);
    };
    let token = token(app).map_err(|_| "Sign in with Discord to delete the link.".to_string())?;
    if let (Some(owner), Some(me)) = (&link.owner, crate::friends::my_id(app)) {
        if *owner != me {
            return Err("This link was made with another Discord account. Sign in with that one to delete it.".into());
        }
    }
    delete_remote(app, &token, &link.id).await?;
    change(|links| {
        links.remove(id);
    })?;
    let _ = app.emit("links-changed", ());
    Ok(true)
}

/// Delete a link on the server. Gone already counts as deleted; someone
/// else's link answers 403.
async fn delete_remote(app: &AppHandle, token: &str, link_id: &str) -> Result<(), String> {
    let response = client()
        .delete(format!("{}/shares/{}", crate::friends::SERVER, link_id))
        .header("Authorization", format!("Bearer {token}"))
        .timeout(SHORT)
        .send()
        .await
        .map_err(|_| "The ClippiBoy server is not reachable right now.".to_string())?;
    if response.status() != reqwest::StatusCode::NOT_FOUND {
        read(app, token, response).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_link_offers_the_friend_button_only_under_a_shown_name() {
        let pairs = |name, friend| super::link_identity(name, friend);
        assert!(pairs(false, true).is_empty());
        assert!(pairs(false, false).is_empty());
        assert_eq!(pairs(true, true), vec![("name", "1".to_string())]);
        assert_eq!(
            pairs(true, false),
            vec![("name", "1".to_string()), ("friend", "0".to_string())]
        );
    }

    use super::*;
    use std::path::Path;

    #[test]
    fn a_link_copy_keeps_one_picture_and_one_sound() {
        let args: Vec<String> = faststart_args(Path::new("in.mp4"), Path::new("out.mp4"))
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        for pair in [
            ["-map", "0:v:0"],
            ["-map", "0:a:0?"],
            ["-map_metadata", "-1"],
            ["-map_chapters", "-1"],
        ] {
            assert!(
                args.windows(2).any(|w| w == pair),
                "{pair:?} missing in {args:?}"
            );
        }
        let input = args.iter().position(|a| a == "-i").unwrap();
        assert_eq!(
            args[input - 4..input],
            crate::muxer::clip_input(),
            "a clip may come from a friend"
        );
        assert!(!args.windows(2).any(|w| w == ["-map", "0"]), "{args:?}");
    }

    #[test]
    fn a_link_copy_without_voice_or_music_mixes_the_kept_tracks() {
        let remix = crate::stems::Remix {
            tracks: vec![(Path::new("t/0.m4a").into(), 0.0)],
            start_ms: 0,
            length_ms: 30_000,
        };
        let args = remix_args(Path::new("in.mp4"), Path::new("out.mp4"), &remix);
        let joined = args.join(" ");
        let guard = crate::muxer::clip_input().join(" ");
        assert!(
            joined.starts_with(&format!(
                "-y -hide_banner -loglevel error -progress pipe:1 -nostats {guard} -i in.mp4 {guard} -t 30.000 -i t/0.m4a -map 0:v:0"
            )),
            "{joined}"
        );
        assert!(args.windows(2).any(|w| w == ["-map", "[aout]"]), "{joined}");
        assert!(
            args.windows(2).any(|w| w == ["-c:v", "copy"]),
            "the picture is not encoded again: {joined}"
        );
        assert!(
            !joined.contains("0:a"),
            "the clip's own sound has Discord in it: {joined}"
        );
        assert_eq!(args.last().unwrap(), "out.mp4");

        let silent = crate::stems::Remix {
            tracks: Vec::new(),
            ..remix
        };
        let args = remix_args(Path::new("in.mp4"), Path::new("out.mp4"), &silent);
        assert!(
            args.iter().any(|a| a == "-an") && !args.iter().any(|a| a == "-c:a"),
            "{args:?}"
        );
    }

    #[test]
    fn the_quota_message_counts_in_days_then_hours() {
        let in_days = quota_message(Some(now_ms() + 50 * 3_600_000));
        assert!(in_days.contains("in 3 days"), "{in_days}");
        let in_hours = quota_message(Some(now_ms() + 5 * 3_600_000 + 60_000));
        assert!(in_hours.contains("in 5 hours"), "{in_hours}");
        assert!(quota_message(None).contains("shortly"));
        let one_day = quota_message(Some(now_ms() + 24 * 3_600_000 + 60_000));
        assert!(one_day.contains("in 1 day."), "{one_day}");
        let one_hour = quota_message(Some(now_ms() + 3_600_000 + 60_000));
        assert!(one_hour.contains("in 1 hour."), "{one_hour}");
        assert_eq!(plural(1, "day"), "1 day");
    }
}
