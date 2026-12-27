//! Sending a clip to a friend, straight from one PC to the other.
//!
//! Like Quick Share: both have to be online, the sender offers, the receiver
//! says yes — or the receiver's app does, by itself ([`auto_accept`]) — and
//! the file goes across. For a friend who is away the clip waits on the
//! sender's PC and is offered once they are back (`outbox.rs`). Nothing is
//! uploaded anywhere — the friends server only carries the few hundred bytes
//! of the handshake (`friends::send_relay`), and the file itself travels
//! over an iroh connection: QUIC, end-to-end encrypted, direct wherever the
//! two routers let it through and via iroh's relays where they do not.
//!
//! The protocol on top is small on purpose. The receiver dials the sender,
//! opens one stream and says which offer, the secret from the offer, and from
//! which byte on; the sender answers with the length that follows and the
//! bytes. Should the line drop, the receiver dials again and asks for the rest.
//! At the end the SHA-256 from the offer decides whether the file is whole, and
//! one byte back tells the sender it arrived.
//!
//! Each installation keeps its iroh key (`share-key.bin`, sealed with DPAPI),
//! so its id stays the same across runs. The offer says so (`stable`) and the
//! answer names the receiver's id (`node`); `peers.rs` keeps the ids a clip
//! really went to or came from, per friend. For now a device that does not fit
//! is only logged.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use iroh::endpoint::{presets, Connection};
use iroh::protocol::{AcceptError, ProtocolHandler, Router};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMap, SecretKey, TransportAddr};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};

use crate::model::{AcceptClips, Clip, ClipEdit, ClipKind, FriendsConfig, TrackMix};
use crate::state::AppState;

const ALPN: &[u8] = b"clippiboy/share/1";
/// An offer nobody answers is gone after this — like a call that rings out.
const ANSWER_WITHIN: Duration = Duration::from_secs(60);
/// An offer from the outbox may come in the middle of a match, where nobody
/// answers within a minute: it waits ten.
const ANSWER_QUEUED: Duration = Duration::from_secs(600);

/// How long an offer stays open — on both sides, as far as the receiver is
/// 1.1 or later.
fn answer_within(queued: bool) -> Duration {
    if queued {
        ANSWER_QUEUED
    } else {
        ANSWER_WITHIN
    }
}
/// Dialling again after a dropped line; a clip that cannot get through in
/// this many tries will not in the next.
const ATTEMPTS: u32 = 6;
/// How long a peer may take to open the stream or send the header or the ask.
const HANDSHAKE: Duration = Duration::from_secs(10);
/// The sender's close for a device of the friend's other than the one whose
/// yes it took — they said yes on two PCs. That one stops at once instead of
/// trying again and then calling off the send, which would have cut off the
/// transfer to the device that does get it.
const CLOSE_OTHER_DEVICE: u32 = 3;
/// What [`fetch`] answers then; the receive ends on it without telling the
/// sender to stop.
const TAKEN_ELSEWHERE: &str = "You accepted it on another device first.";
/// How long a peer may go without sending or taking a chunk before it is given up on.
const IDLE: Duration = Duration::from_secs(30);
/// How long a send under way may go without the receiver dialling in before
/// the sender counts it as failed. Longer than the receiver's longest pause
/// between two tries: a stall it notices after the sender does ([`IDLE`]),
/// its longest back-off, a dial and a handshake.
const NO_REDIAL: Duration = Duration::from_secs(120);
/// The iroh endpoint closes once no transfer has been open for this long, and
/// comes up again for the next. While it is up, whoever knows this PC's
/// lasting id — a former friend, the friends server — can tell it is online,
/// "Appear offline" or not, and learn its address. A send waiting for its
/// receiver to dial again is open ([`NO_REDIAL`]), so this never cuts a resume.
const CLOSE_IDLE: Duration = Duration::from_secs(120);
/// How often the endpoint looks whether it is still needed.
const IDLE_CHECK: Duration = Duration::from_secs(15);
const CHUNK: usize = 256 * 1024;
/// Progress reaches the page at most this often.
const EMIT_EVERY: Duration = Duration::from_millis(250);

// --- What the page sees ----------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    Out,
    In,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    /// Hashing the file and getting the connection ready.
    Preparing,
    /// Out: the friend has been asked. In: waiting for the user's answer.
    Asking,
    /// Bytes are moving.
    Moving,
    Done,
    Declined,
    /// Nobody answered in time.
    Expired,
    Cancelled,
    Failed,
}

impl Stage {
    pub fn over(self) -> bool {
        matches!(
            self,
            Stage::Done | Stage::Declined | Stage::Expired | Stage::Cancelled | Stage::Failed
        )
    }
}

/// One transfer as the page draws it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transfer {
    pub id: String,
    pub direction: Direction,
    pub friend_id: String,
    pub friend_name: String,
    /// What the clip is called — its title, or the file name.
    pub name: String,
    pub size: u64,
    pub moved: u64,
    pub stage: Stage,
    pub error: Option<String>,
    /// The clip in one's own library once a received one is in.
    pub clip_id: Option<String>,
    pub game: Option<String>,
    pub duration_ms: u64,
    pub screenshot: bool,
    pub recording: bool,
    /// Out, done: every byte went out, but the friend's app never confirmed
    /// that it arrived ([`end_quiet`]).
    pub unconfirmed: bool,
    /// Declined: whether the friend said no themselves or their app did,
    /// busy or not taking clips from us. `None` from an app before 1.0.2,
    /// which does not say.
    pub refusal: Option<Refusal>,
    /// In, asking: when the offer runs out, in ms since the epoch — for the
    /// countdown, which would otherwise start when the page first saw it, late
    /// for an offer held until the friends lists were loaded. `None` out.
    pub expires_at: Option<i64>,
    /// Offered from the outbox (`outbox.rs`) rather than by hand, so it
    /// waits [`ANSWER_QUEUED`] for an answer. In: the offer said so.
    pub queued: bool,
}

/// Who said no to an offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Refusal {
    /// Their app, on its own: Do not disturb, or "Who can send me clips".
    Auto,
    /// They pressed Decline.
    Manual,
}

impl Refusal {
    fn wire(self) -> String {
        match self {
            Refusal::Auto => "auto",
            Refusal::Manual => "manual",
        }
        .to_owned()
    }

    /// What `ShareAnswer.refusal` says, if it is a word this app knows.
    fn from_wire(word: Option<&str>) -> Option<Self> {
        match word {
            Some("auto") => Some(Refusal::Auto),
            Some("manual") => Some(Refusal::Manual),
            _ => None,
        }
    }
}

impl Transfer {
    /// What to call the thing in a sentence — a banner must not say "clip"
    /// about a screenshot or a recording.
    fn noun(&self) -> &'static str {
        noun(self.screenshot, self.recording)
    }
}

pub(crate) fn noun(screenshot: bool, recording: bool) -> &'static str {
    if screenshot {
        "screenshot"
    } else if recording {
        "recording"
    } else {
        "clip"
    }
}

/// "clip" → "Clip", for the start of a sentence.
fn capital(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

// --- On the wire -------------------------------------------------------------------

/// What describes the clip in an offer, so the receiver can file it like one
/// of its own.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Meta {
    file_name: String,
    title: Option<String>,
    game: Option<String>,
    duration_ms: u64,
    width: u32,
    height: u32,
    #[serde(default)]
    screenshot: bool,
    #[serde(default)]
    recording: bool,
    /// The individual tracks, so the mixer works on the other side too
    /// (`stems.rs`). Cut to the clip already, so they start where it starts.
    /// Empty for a clip with a single track, and from senders before 0.7.3.
    #[serde(default)]
    tracks: Vec<TrackOffer>,
    /// The sender's levels for those tracks — the mix the clip file carries.
    #[serde(default)]
    mix: Vec<TrackMix>,
}

/// One individual track in an offer. It is fetched like the clip itself,
/// on a connection of its own, before the clip.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TrackOffer {
    label: String,
    size: u64,
    sha256: String,
}

/// More would be a strange clip, or not a clip at all.
const MAX_TRACKS: usize = 16;
/// What of a title, a game and a track's name goes into an offer, in
/// characters: the friends server passes on an offer of at most
/// `friends::RELAY_MAX`, and a title can be any text pasted in.
const TITLE_MAX: usize = 200;
const GAME_MAX: usize = 100;
const LABEL_MAX: usize = 40;
/// An offer the friends server would not pass on ("too big").
const TOO_BIG: &str =
    "This clip's details are too long to send — shorten its title or the names of its tracks.";

/// `text` trimmed and cut to `max` characters.
fn capped(text: &str, max: usize) -> String {
    text.trim()
        .chars()
        .take(max)
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// Makes an offer fit what the friends server passes on: past the limit the
/// title and game go (the friend sees the file name), then direct addresses
/// one by one, and if that is not enough, the offer fails here with a reason
/// — sent anyway, it failed with "did not pass the offer on", or, larger
/// still, waited a minute for an answer that could not come.
fn fit_offer(offer: &mut Signal) -> Result<(), String> {
    use crate::friends::{relay_size, RELAY_MAX};
    if relay_size(offer) <= RELAY_MAX {
        return Ok(());
    }
    if let Signal::ShareOffer { meta, .. } = offer {
        meta.title = None;
        meta.game = None;
    }
    // Then direct addresses, from the back of their order (IPv6 after IPv4):
    // a PC with many adapters has dozens, and the relay alone still connects.
    while relay_size(offer) > RELAY_MAX {
        let Signal::ShareOffer { addr, .. } = offer else {
            break;
        };
        let Some(last) = addr
            .addrs
            .iter()
            .rev()
            .find(|a| !matches!(a, TransportAddr::Relay(_)))
            .cloned()
        else {
            break;
        };
        addr.addrs.remove(&last);
    }
    if relay_size(offer) <= RELAY_MAX {
        Ok(())
    } else {
        Err(TOO_BIG.to_string())
    }
}
/// Largest clip or recording an offer may announce. Recordings have no length
/// limit, and at the highest bitrate (100 Mbit/s) 64 GiB were reached after an
/// hour and a half; 2 TiB is some 44 hours of that. The limit is not what keeps
/// the disk from filling up (`receive` checks the free space), it only turns
/// sizes that cannot be right away.
const MAX_OFFER_BYTES: u64 = 2 << 40;
/// Largest single track an offer may announce.
const MAX_TRACK_BYTES: u64 = 2 << 30;
/// Left free on a drive after a download, so receiving never fills it.
const SPACE_MARGIN: u64 = 512 << 20;

/// The handshake, passed through the friends server as the body of a relay.
// The variant names are the `kind` tags on the wire, and a signal lives only
// as long as one relay message.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[allow(clippy::enum_variant_names, clippy::large_enum_variant)]
enum Signal {
    #[serde(rename_all = "camelCase")]
    ShareOffer {
        id: String,
        size: u64,
        sha256: String,
        secret: String,
        addr: EndpointAddr,
        meta: Meta,
        /// `addr.id` stays the same across the sender's runs and may be kept
        /// (`peers.rs`). Missing before 1.0.1.
        #[serde(default)]
        stable: bool,
        /// Sent from the sender's outbox once we came online, not by hand
        /// just now: it stays open [`ANSWER_QUEUED`] instead of a minute.
        /// Missing before 1.1, and left out when false, so a live offer is
        /// what it always was; an older app skips it and keeps its minute.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        queued: bool,
    },
    #[serde(rename_all = "camelCase")]
    ShareAnswer {
        id: String,
        accept: bool,
        /// The receiver's lasting iroh id, on a yes — the id that will dial in.
        /// A string, not an `EndpointId`: an id that does not parse must not
        /// cost the answer. Missing before 1.0.1, and for a key not kept.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        node: Option<String>,
        /// On a no: "auto" or "manual" ([`Refusal`]). A string, so a word
        /// from a later app does not cost the answer. Missing before 1.0.2.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refusal: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    ShareCancel { id: String },
    /// Receiver to sender, any time after: a reaction to the clip that came
    /// with `offer` (`reactions.rs`). `id` is this message's own, for a
    /// `relayFailed`; `emoji` none takes the reaction back. New in 1.1 — an
    /// older app cannot read the kind and skips it.
    #[serde(rename_all = "camelCase")]
    ClipReaction {
        id: String,
        offer: String,
        #[serde(default)]
        emoji: Option<String>,
    },
}

/// The first line on the stream, receiver to sender.
#[derive(Debug, Serialize, Deserialize)]
struct Ask {
    id: String,
    secret: String,
    offset: u64,
    /// Which individual track, or `None` for the clip. Left out on the wire
    /// for the clip, so a sender before 0.7.3 reads the ask it always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    track: Option<u32>,
}

// --- State ---------------------------------------------------------------------

struct Outgoing {
    transfer: Transfer,
    path: PathBuf,
    /// The clip file's size. `transfer.size` counts the tracks as well.
    size: u64,
    secret: String,
    /// The individual tracks, cut to the clip, in the order of the offer.
    tracks: Vec<Cut>,
    /// The receiver's device as their yes named it (`ShareAnswer.node`).
    answered: Option<String>,
    /// The device that took the clip, once it arrived.
    reached: Option<String>,
    /// Connections of the receiver being served right now.
    serving: u32,
    /// Since when none has been — see [`NO_REDIAL`].
    quiet_since: std::time::Instant,
    /// The clip's last byte went out on the latest connection that asked for
    /// it ([`end_quiet`]).
    all_out: bool,
}

/// An individual track cut for sending — a file of its own in the temp folder.
struct Cut {
    label: String,
    path: PathBuf,
    size: u64,
    sha256: String,
}

struct Incoming {
    transfer: Transfer,
    size: u64,
    sha256: String,
    secret: String,
    addr: EndpointAddr,
    meta: Meta,
    /// `ShareOffer.stable`.
    stable: bool,
}

#[derive(Default)]
pub struct Share {
    /// The iroh side while a transfer needs it ([`router`], [`CLOSE_IDLE`]).
    router: tokio::sync::Mutex<Option<Live>>,
    outgoing: Mutex<HashMap<String, Outgoing>>,
    incoming: Mutex<HashMap<String, Incoming>>,
    /// Set for a transfer the user called off, read by the loop moving it.
    cancelled: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Offers that came before the friends lists were ever loaded ([`Held`]).
    held: Mutex<Vec<Held<Offer>>>,
}

/// The router that is up, and which one it is: each gets a watcher of its own
/// that closes it once idle ([`close_when_idle`]).
struct Live {
    generation: u64,
    router: Router,
}

// --- Commands ------------------------------------------------------------------

#[tauri::command]
pub fn share_state(app: AppHandle) -> Vec<Transfer> {
    transfers(&app)
}

/// What became of "Send": offered right now, or kept for later.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Sent {
    Sent,
    /// The friend is offline or busy: the clip waits in the outbox and goes
    /// once they can take it (`outbox.rs`).
    Queued,
}

/// Offers a clip to a friend who is online; for one who is offline or busy,
/// it waits in the outbox instead.
#[tauri::command]
pub async fn share_send(
    app: AppHandle,
    clip_id: String,
    friend_id: String,
) -> Result<Sent, String> {
    let reachable = crate::friends::connected(&app)
        && crate::friends::presence_of(&app, &friend_id).is_some_and(|p| !p.busy);
    if !reachable {
        crate::outbox::queue(&app, std::slice::from_ref(&clip_id), &friend_id)?;
        return Ok(Sent::Queued);
    }
    let id = uuid::Uuid::new_v4().simple().to_string();
    offer(&app, clip_id, friend_id, id, false).await?;
    Ok(Sent::Sent)
}

/// Offers a clip to a friend who is online, as the transfer `id`. `queued`:
/// from the outbox, so the offer waits longer ([`answer_within`]).
pub async fn offer(
    app: &AppHandle,
    clip_id: String,
    friend_id: String,
    id: String,
    queued: bool,
) -> Result<(), String> {
    // A cam still being added goes in first: the friend gets the clip with it.
    let waiting = clip_id.clone();
    let settled = tauri::async_runtime::spawn_blocking(move || {
        crate::composite::wait_settled(&waiting, std::time::Duration::from_secs(300))
    })
    .await
    .unwrap_or(false);
    if !settled {
        return Err("The cam is still being added to this clip — try again in a moment.".into());
    }
    let clip = {
        let state = app.state::<AppState>();
        let guard = state.library.lock();
        let library = guard
            .as_ref()
            .ok_or("The clip database is not available.")?;
        let clip = library
            .get(&clip_id)
            .map_err(|err| err.to_string())?
            .ok_or("That clip is gone.")?;
        // Which clip this offer is, for a reaction to it later on — kept
        // whether it arrives or not: a reaction only comes if it did.
        if let Err(err) = library.note_sent(&id, &clip.id, &friend_id, crate::model::now_ms()) {
            log::warn!("share: could not note the offer {id}: {err}");
        }
        clip
    };
    let presence = crate::friends::presence_of(app, &friend_id)
        .ok_or("They are offline — clips go across only while both of you are online.")?;
    if presence.busy {
        return Err("They are busy right now.".into());
    }
    let path = PathBuf::from(&clip.path);
    let size = std::fs::metadata(&path)
        .map_err(|_| {
            format!(
                "The {}'s file is missing.",
                noun(clip.screenshot, clip.recording)
            )
        })?
        .len();
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "clip.mp4".into());
    let mut meta = Meta {
        file_name: file_name.clone(),
        title: clip.title.as_deref().map(|title| capped(title, TITLE_MAX)),
        game: clip.game.as_deref().map(|game| capped(game, GAME_MAX)),
        duration_ms: clip.duration_ms,
        width: clip.width,
        height: clip.height,
        screenshot: clip.screenshot,
        recording: clip.recording,
        tracks: Vec::new(),
        mix: Vec::new(),
    };
    let transfer = Transfer {
        id: id.clone(),
        direction: Direction::Out,
        friend_name: crate::friends::friend_name(app, &friend_id)
            .unwrap_or_else(|| "Friend".into()),
        friend_id: friend_id.clone(),
        name: clip.title.clone().unwrap_or(file_name),
        size,
        moved: 0,
        stage: Stage::Preparing,
        error: None,
        clip_id: Some(clip.id.clone()),
        game: clip.game.clone(),
        duration_ms: clip.duration_ms,
        screenshot: clip.screenshot,
        recording: clip.recording,
        unconfirmed: false,
        refusal: None,
        expires_at: None,
        queued,
    };
    let secret = uuid::Uuid::new_v4().simple().to_string();
    let replaced = {
        // Checked and entered under one lock, so two quick clicks cannot both pass.
        let share = app.state::<Share>();
        let mut outgoing = share.outgoing.lock();
        let replaced =
            match before_send(outgoing.values().map(|o| &o.transfer), &friend_id, !queued) {
                Before::Go => None,
                Before::Wait(waiting) => {
                    return Err(format!(
                        "Wait until {} has answered the last {}.",
                        waiting.friend_name,
                        waiting.noun()
                    ))
                }
                Before::Replace(waiting) => Some(waiting),
            };
        outgoing.insert(
            id.clone(),
            Outgoing {
                transfer,
                path: path.clone(),
                size,
                secret: secret.clone(),
                tracks: Vec::new(),
                answered: None,
                reached: None,
                serving: 0,
                quiet_since: std::time::Instant::now(),
                all_out: false,
            },
        );
        replaced
    };
    if let Some(waiting) = replaced {
        log::info!("share: {waiting} from the outbox called off for a live send — it waits again");
        crate::outbox::put_back(app, &waiting);
        share_cancel(app.clone(), waiting.clone());
        drop_cuts(&waiting);
        // Its card goes at once rather than at the outbox's next look.
        crate::outbox::nudge(app);
    }
    emit(app);

    // The individual tracks lie in coordinates of the untouched recording;
    // the clip is the stretch from `original.start_ms` on.
    // Tracks the user muted or turned right down stay home. A mix saved into
    // the file leaves no trace of what was muted, so a baked clip sends none.
    let baked = clip.edit.as_ref().is_some_and(|edit| edit.baked);
    let (stems, mix) = match crate::stems::stored(&clip.id) {
        Some(stems) if !clip.screenshot && !baked => {
            let levels = clip
                .edit
                .as_ref()
                .map(|edit| edit.tracks.as_slice())
                .unwrap_or(&[]);
            let (kept, mix) = audible_stems(stems, levels);
            ((!kept.is_empty()).then_some(kept), mix)
        }
        _ => (None, Vec::new()),
    };
    let start_ms = clip.original.map(|original| original.start_ms).unwrap_or(0);
    let length_ms = clip.duration_ms;
    let cut_id = id.clone();
    let copy = copy_path(&id);
    let (screenshot, what) = (clip.screenshot, noun(clip.screenshot, clip.recording));
    let prepared = async {
        let hashing =
            tokio::task::spawn_blocking(move || file_to_send(&path, &copy, screenshot, what));
        let cutting = tokio::task::spawn_blocking(move || match stems {
            Some(stems) => cut_tracks(&cut_id, &stems, start_ms, length_ms),
            None => Vec::new(),
        });
        let router = router(app).await;
        let file = hashing
            .await
            .map_err(|err| err.to_string())
            .and_then(|file| file);
        // The cutter is always awaited, error or not: it must be done before
        // a failure clears its folder, or it would make the folder again.
        let tracks = cutting.await.unwrap_or_default();
        let router = router?;
        Ok::<_, String>((router.endpoint().addr(), file?, tracks))
    };
    let (addr, (sent, size, sha256), tracks) = match prepared.await {
        Ok(ok) => ok,
        Err(err) => {
            set_out(app, &id, |t| fail(t, &err));
            drop_cuts(&id);
            return Err(err);
        }
    };
    if out_stage(app, &id) != Some(Stage::Preparing) {
        drop_cuts(&id);
        return Ok(()); // Called off meanwhile.
    }
    if !tracks.is_empty() {
        meta.tracks = tracks
            .iter()
            .map(|cut| TrackOffer {
                label: capped(&cut.label, LABEL_MAX),
                size: cut.size,
                sha256: cut.sha256.clone(),
            })
            .collect();
        meta.mix = mix;
    }
    // What goes may be a copy of the clip (`file_to_send`), and the tracks
    // count too.
    let extra: u64 = tracks.iter().map(|cut| cut.size).sum();
    if let Some(entry) = app.state::<Share>().outgoing.lock().get_mut(&id) {
        entry.path = sent;
        entry.size = size;
        entry.transfer.size = size + extra;
        entry.tracks = tracks;
    }
    emit(app);
    let stable = identity(app).stable;
    let mut offer = Signal::ShareOffer {
        id: id.clone(),
        size,
        sha256,
        secret,
        addr,
        meta,
        stable,
        queued,
    };
    if let Err(err) = fit_offer(&mut offer) {
        set_out(app, &id, |t| fail(t, &err));
        drop_cuts(&id);
        return Err(err);
    }
    if !crate::friends::send_relay(app, &friend_id, &offer) {
        let err = "Not connected to the friends server.".to_string();
        set_out(app, &id, |t| fail(t, &err));
        drop_cuts(&id);
        return Err(err);
    }
    set_out(app, &id, |t| t.stage = Stage::Asking);

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(answer_within(queued)).await;
        if out_stage(&app, &id) == Some(Stage::Asking) {
            set_out(&app, &id, |t| t.stage = Stage::Expired);
            tell_missed(&app, &id);
            crate::friends::send_relay(&app, &friend_id, &Signal::ShareCancel { id });
        }
    });
    crate::telemetry::used(crate::telemetry::Feature::SendFriend);
    Ok(())
}

/// Yes to an offer: dial the sender and fetch the clip. The user's own yes:
/// that friend's clips may come in by themselves from now on
/// ([`auto_accept`]).
#[tauri::command]
pub fn share_accept(app: AppHandle, id: String) -> Result<(), String> {
    let from = app
        .state::<Share>()
        .incoming
        .lock()
        .get(&id)
        .map(|entry| entry.transfer.friend_id.clone());
    accept(app.clone(), id)?;
    if let Some(from) = from {
        remember_accepted(&app, &from);
    }
    Ok(())
}

/// Notes a friend whose clip the user took by hand; true when they were
/// not noted yet.
fn note_accepted_by_hand(friends: &mut FriendsConfig, from: &str) -> bool {
    if friends.accepted_from.iter().any(|id| id == from) {
        return false;
    }
    friends.accepted_from.push(from.to_owned());
    true
}

/// [`note_accepted_by_hand`] in the settings, saved, and told to the windows
/// — off the caller's thread: the config's writers take their time.
fn remember_accepted(app: &AppHandle, from: &str) {
    if app
        .state::<AppState>()
        .config_snapshot()
        .friends
        .accepted_from
        .iter()
        .any(|id| id == from)
    {
        return;
    }
    let (app, from) = (app.clone(), from.to_owned());
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let mut next = state.config_snapshot();
        if !note_accepted_by_hand(&mut next.friends, &from) {
            return;
        }
        let saved = state.replace_config(next);
        let _ = app.emit("config-changed", saved);
    });
}

/// Yes to an offer — the user's, or the app's own ([`auto_accept`]).
fn accept(app: AppHandle, id: String) -> Result<(), String> {
    let friend = {
        let share = app.state::<Share>();
        let mut incoming = share.incoming.lock();
        let entry = incoming.get_mut(&id).ok_or("That offer is gone.")?;
        if entry.transfer.stage != Stage::Asking {
            return Err("That offer is no longer open.".into());
        }
        entry.transfer.stage = Stage::Moving;
        entry.transfer.friend_id.clone()
    };
    emit(&app);
    crate::friends::clip_settled(&app, &id);
    let node = identity(&app).node();
    crate::friends::send_relay(
        &app,
        &friend,
        &Signal::ShareAnswer {
            id: id.clone(),
            accept: true,
            node,
            refusal: None,
        },
    );
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match receive(&app, &id).await {
            Ok(clip) => {
                let name = in_friend_name(&app, &id);
                let thing = noun(clip.screenshot, clip.recording);
                let what = capital(thing);
                set_in(&app, &id, |t| {
                    t.stage = Stage::Done;
                    t.moved = t.size;
                    t.clip_id = Some(clip.id.clone());
                });
                // No toast besides: the window shows it as a card, or in the
                // friend's row.
                crate::friends::clip_alert(
                    &app,
                    crate::friends::ClipNotice {
                        event: crate::friends::ClipEvent::Arrived,
                        id: id.clone(),
                        avatar: crate::friends::friend_avatar(&app, &friend),
                        friend,
                        who: name.clone(),
                        title: format!("{what} from {name}"),
                        detail: Some("In your clips".into()),
                        thumb: clip.thumb_path.clone(),
                        toast: format!("{what} from {name} received"),
                        what: thing,
                    },
                );
                let _ = app.emit("clip-saved", clip);
                crate::sounds::play(&app, crate::model::SoundKind::ClipReceived);
            }
            Err(err) if cancel_flag(&app, &id).load(Ordering::SeqCst) => {
                log::info!("share: receive of {id} called off: {err}");
            }
            // Their yes from another device of this account came first: that
            // one is getting it, and a cancel from here would call it off.
            Err(err) if err == TAKEN_ELSEWHERE => {
                log::info!("share: {id} goes to another device of this account");
                set_in(&app, &id, |t| fail(t, &err));
            }
            Err(err) => {
                log::warn!("share: receive of {id} failed: {err}");
                set_in(&app, &id, |t| fail(t, &err));
                // Otherwise the sender stands at whatever percentage it got to.
                let friend = app
                    .state::<Share>()
                    .incoming
                    .lock()
                    .get(&id)
                    .map(|i| i.transfer.friend_id.clone());
                if let Some(friend) = friend {
                    crate::friends::send_relay(
                        &app,
                        &friend,
                        &Signal::ShareCancel { id: id.clone() },
                    );
                }
            }
        }
    });
    Ok(())
}

#[tauri::command]
pub fn share_decline(app: AppHandle, id: String) {
    let friend = {
        let share = app.state::<Share>();
        let mut incoming = share.incoming.lock();
        let Some(entry) = incoming.get_mut(&id) else {
            return;
        };
        if entry.transfer.stage != Stage::Asking {
            return;
        }
        entry.transfer.stage = Stage::Declined;
        entry.transfer.refusal = Some(Refusal::Manual);
        entry.transfer.friend_id.clone()
    };
    emit(&app);
    crate::friends::clip_settled(&app, &id);
    crate::friends::send_relay(
        &app,
        &friend,
        &Signal::ShareAnswer {
            id,
            accept: false,
            node: None,
            refusal: Some(Refusal::Manual.wire()),
        },
    );
}

/// Calls a transfer off, in either direction.
#[tauri::command]
pub fn share_cancel(app: AppHandle, id: String) {
    cancel_flag(&app, &id).store(true, Ordering::SeqCst);
    let mut friend = None;
    let mut cancel = |t: &mut Transfer| {
        if !t.stage.over() {
            t.stage = Stage::Cancelled;
            friend = Some(t.friend_id.clone());
        }
    };
    set_out(&app, &id, &mut cancel);
    set_in(&app, &id, &mut cancel);
    if let Some(friend) = friend {
        crate::friends::send_relay(&app, &friend, &Signal::ShareCancel { id });
    }
}

/// The clip went to the bin: its sends still on their way are called off, as
/// if each had been cancelled by hand. A friend could otherwise still say yes
/// to an offer of a deleted clip and get it, or watch it fail after minutes
/// of retries once its file was gone.
pub fn clip_deleted(app: &AppHandle, clip_id: &str) {
    // Nor does it wait for anyone any more.
    crate::outbox::clip_deleted(app, clip_id);
    let ids = sends_of(&app.state::<Share>().outgoing.lock(), clip_id);
    for id in ids {
        log::info!("share: {id} called off, its clip was deleted");
        share_cancel(app.clone(), id.clone());
        drop_cuts(&id);
    }
}

/// The sends of `clip_id` not over yet.
fn sends_of(outgoing: &HashMap<String, Outgoing>, clip_id: &str) -> Vec<String> {
    outgoing
        .iter()
        .filter(|(_, o)| !o.transfer.stage.over() && o.transfer.clip_id.as_deref() == Some(clip_id))
        .map(|(id, _)| id.clone())
        .collect()
}

/// Takes one finished transfer off the list — the page does it a few seconds
/// after the end, so the cards do not pile up.
#[tauri::command]
pub fn share_dismiss(app: AppHandle, id: String) {
    let share = app.state::<Share>();
    share
        .outgoing
        .lock()
        .retain(|key, o| key != &id || !o.transfer.stage.over());
    share
        .incoming
        .lock()
        .retain(|key, i| key != &id || !i.transfer.stage.over());
    share.cancelled.lock().remove(&id);
    // Whatever way the transfer ended, its cut tracks have no use any more —
    // but a stray dismiss for one still running must not take them away.
    if may_drop_cuts(out_stage(&app, &id)) {
        drop_cuts(&id);
    }
    emit(&app);
}

/// Clears finished transfers off the list.
#[tauri::command]
pub fn share_clear(app: AppHandle) {
    let share = app.state::<Share>();
    let mut ended = Vec::new();
    share.outgoing.lock().retain(|key, o| {
        let over = o.transfer.stage.over();
        if over {
            ended.push(key.clone());
        }
        !over
    });
    for id in &ended {
        drop_cuts(id);
    }
    share
        .incoming
        .lock()
        .retain(|_, i| !i.transfer.stage.over());
    emit(&app);
}

// --- From the friends server --------------------------------------------------------

/// A relay from a friend arrived. Only friends can send one — the server
/// checks — but what they send is still only data.
pub fn handle_relay(app: &AppHandle, from: &str, body: serde_json::Value) {
    let Ok(signal) = serde_json::from_value::<Signal>(body) else {
        log::info!("share: unknown relay from {from}");
        return;
    };
    match signal {
        Signal::ShareOffer {
            id,
            size,
            sha256,
            secret,
            addr,
            meta,
            stable,
            queued,
        } => {
            let offer = Offer {
                id,
                size,
                sha256,
                secret,
                addr,
                meta,
                stable,
                queued,
            };
            offered(app, from, offer, std::time::Instant::now())
        }
        Signal::ShareAnswer {
            id,
            accept,
            node,
            refusal,
        } => {
            let asking = {
                let share = app.state::<Share>();
                let mut outgoing = share.outgoing.lock();
                let Some(entry) = outgoing
                    .get_mut(&id)
                    .filter(|o| o.transfer.friend_id == from)
                else {
                    return;
                };
                // Kept even when their dial beat the answer here (Moving, or
                // Done already): it only names the device to keep.
                if accept && entry.answered.is_none() {
                    entry.answered = node.filter(|n| crate::peers::is_node(n));
                }
                entry.transfer.stage == Stage::Asking
            };
            settle_pin(app, &id);
            if !asking {
                return;
            }
            // Accepted: the bytes start moving once they dial in.
            set_out(app, &id, |t| {
                if accept {
                    t.stage = Stage::Moving;
                } else {
                    t.stage = Stage::Declined;
                    t.refusal = Refusal::from_wire(refusal.as_deref());
                }
            });
            if !accept {
                tell_missed(app, &id);
            }
            if accept {
                // A yes from an app that closes before it dials is no transfer.
                if let Some(entry) = app.state::<Share>().outgoing.lock().get_mut(&id) {
                    entry.quiet_since = std::time::Instant::now();
                }
                watch_redial(app, &id);
            }
        }
        Signal::ShareCancel { id } => {
            let theirs = |t: &Transfer| t.friend_id == from;
            let share = app.state::<Share>();
            let ours = share
                .outgoing
                .lock()
                .get(&id)
                .is_some_and(|o| theirs(&o.transfer))
                || share
                    .incoming
                    .lock()
                    .get(&id)
                    .is_some_and(|i| theirs(&i.transfer));
            if !ours {
                return;
            }
            cancel_flag(app, &id).store(true, Ordering::SeqCst);
            let cancel = |t: &mut Transfer| {
                if !t.stage.over() {
                    t.stage = Stage::Cancelled;
                }
            };
            // Mid-transfer, their end gave up — worth saying, not hiding.
            let mut failed = false;
            set_out(app, &id, |t| {
                if t.stage == Stage::Moving {
                    fail(t, "It didn't get through to them.");
                    failed = true;
                } else {
                    cancel(t);
                }
            });
            if failed {
                tell_missed(app, &id);
            }
            set_in(app, &id, cancel);
            crate::friends::clip_settled(app, &id);
        }
        Signal::ClipReaction { offer, emoji, .. } => {
            crate::reactions::came(app, from, &offer, emoji.as_deref())
        }
    }
}

/// Hands the friend who sent a clip our reaction to it. False when there is
/// no connection to send it on.
pub fn send_reaction(
    app: &AppHandle,
    to: &str,
    message: &str,
    offer: &str,
    emoji: Option<&str>,
) -> bool {
    crate::friends::send_relay(
        app,
        to,
        &Signal::ClipReaction {
            id: message.to_owned(),
            offer: offer.to_owned(),
            emoji: emoji.map(str::to_owned),
        },
    )
}

/// The server could not pass one of our messages on.
pub fn relay_failed(app: &AppHandle, reference: Option<&str>, reason: &str) {
    let Some(id) = reference else { return };
    let message = match reason {
        "offline" => "They went offline.",
        "not a friend" => "You are no longer friends.",
        "too big" => TOO_BIG,
        _ => "The friends server did not pass the offer on.",
    };
    let mut failed = false;
    set_out(app, id, |t| {
        if matches!(t.stage, Stage::Preparing | Stage::Asking) {
            fail(t, message);
            failed = true;
        }
    });
    if failed {
        tell_missed(app, id);
    }
}

/// What an offer comes to with its tracks, or `None` when its sizes cannot be
/// right.
///
/// Added up with checks: the release build has no overflow checks, and a track
/// of 2^64 − 1 bytes wrapped the sum round to the clip's own size — the banner
/// said "1 MB", and the download wrote until the disk was full.
fn offer_total(size: u64, tracks: &[TrackOffer]) -> Option<u64> {
    tracks
        .iter()
        .try_fold(size, |sum, track| sum.checked_add(track.size))
        .filter(|_| {
            size <= MAX_OFFER_BYTES && tracks.iter().all(|track| track.size <= MAX_TRACK_BYTES)
        })
}

/// An offer's address with only the relays this app uses itself: a relay of
/// the sender's choosing would have this PC dial a server of theirs, telling
/// it its address. Direct addresses stay — the connection is to the key in
/// `addr.id` either way.
fn our_relays_only(mut addr: EndpointAddr, ours: &RelayMap) -> EndpointAddr {
    addr.addrs.retain(|transport| match transport {
        TransportAddr::Relay(url) => ours.contains(url),
        _ => true,
    });
    addr
}

/// What to do with an offer before looking at what it holds.
#[derive(Debug, PartialEq)]
enum Verdict {
    Ask,
    Decline,
    /// No answer at all: not while invisible — an answer would show the user is
    /// there — not for a second offer from a friend whose first still waits,
    /// and not for an offer that cannot be taken at its word (see [`Known`]).
    Ignore,
    /// Not yet: the friends lists were never loaded, so whether the sender is
    /// a friend cannot be told. Held until they are ([`Held`]).
    Hold,
}

/// What is known here about an offer's sender and id, before it is looked at.
#[derive(Debug, Clone, Copy)]
struct Known {
    /// The friends lists have been loaded at least once. Until then nobody is
    /// on them — a refresh that failed after the connection stood left an
    /// offer from a friend unanswered.
    lists_loaded: bool,
    /// The sender is on our own friends list. The server checks that too, but
    /// only what it says it checked is known here.
    friend: bool,
    /// The id is in use already — by an offer still open or running, by one of
    /// our own, or by one called off. A second offer under it would overwrite
    /// the first one's entry mid-transfer.
    id_taken: bool,
    /// An offer from the same friend still waits for an answer.
    asking_already: bool,
}

fn verdict(friends: &FriendsConfig, from: &str, known: Known, sane: bool) -> Verdict {
    if friends.invisible {
        return Verdict::Ignore;
    }
    if !known.lists_loaded {
        return Verdict::Hold;
    }
    if !known.friend || known.id_taken || known.asking_already {
        return Verdict::Ignore;
    }
    let welcome = match friends.accept_clips {
        AcceptClips::All => true,
        AcceptClips::Favorites => friends.favorites.iter().any(|fav| fav == from),
        AcceptClips::Off => false,
    };
    if friends.busy || !welcome || !sane {
        Verdict::Decline
    } else {
        Verdict::Ask
    }
}

/// A `ShareOffer` as it came in.
struct Offer {
    id: String,
    size: u64,
    sha256: String,
    secret: String,
    addr: EndpointAddr,
    meta: Meta,
    stable: bool,
    queued: bool,
}

/// An offer held back until the friends lists are loaded ([`Verdict::Hold`]),
/// and when it came: it is taken up again after the next refresh that worked
/// ([`retry_held`]), and lasts no longer than it would have anyway.
struct Held<T> {
    from: String,
    id: String,
    arrived: std::time::Instant,
    /// How long it is open from `arrived` ([`answer_within`]).
    window: Duration,
    offer: T,
}

/// How many offers wait for the lists at most; the oldest makes room.
const MAX_HELD: usize = 8;

/// How long an offer that came at `arrived` is still open at `now` — `None`
/// once the `window` the sender waits for an answer ([`answer_within`]) is up.
fn open_for(
    arrived: std::time::Instant,
    now: std::time::Instant,
    window: Duration,
) -> Option<Duration> {
    window
        .checked_sub(now.saturating_duration_since(arrived))
        .filter(|left| !left.is_zero())
}

/// When an offer that came at `arrived` runs out, in ms since the epoch,
/// with the clock reading `now_ms` at `now`.
fn deadline_ms(
    now_ms: i64,
    arrived: std::time::Instant,
    now: std::time::Instant,
    window: Duration,
) -> i64 {
    let left = open_for(arrived, now, window).unwrap_or_default();
    now_ms.saturating_add(i64::try_from(left.as_millis()).unwrap_or(i64::MAX))
}

/// Puts an offer aside. Offers that have run out go first; an id held
/// already is not held twice. False when this one was not held.
fn hold<T>(held: &mut Vec<Held<T>>, offer: Held<T>, now: std::time::Instant) -> bool {
    held.retain(|h| open_for(h.arrived, now, h.window).is_some());
    if held
        .iter()
        .any(|h| h.id == offer.id && h.from == offer.from)
    {
        return false;
    }
    if held.len() >= MAX_HELD {
        held.remove(0);
    }
    held.push(offer);
    true
}

/// The lists have been loaded: the offers held for them are looked at again,
/// in the order they came, those that have not run out meanwhile.
pub(crate) fn retry_held(app: &AppHandle) {
    let Some(share) = app.try_state::<Share>() else {
        return;
    };
    let held = std::mem::take(&mut *share.held.lock());
    let now = std::time::Instant::now();
    for entry in held {
        if open_for(entry.arrived, now, entry.window).is_some() {
            log::info!(
                "share: taking up the offer {} from {} held for the friends lists",
                entry.id,
                entry.from
            );
            offered(app, &entry.from, entry.offer, entry.arrived);
        }
    }
}

/// An offer from `from`, which came at `arrived` — now, or earlier when it
/// was held.
fn offered(app: &AppHandle, from: &str, offer: Offer, arrived: std::time::Instant) {
    let Offer {
        id,
        size,
        sha256,
        secret,
        addr,
        meta,
        stable,
        queued,
    } = offer;
    let window = answer_within(queued);
    let relays = addr.relay_urls().count();
    let addr = our_relays_only(addr, &iroh::endpoint::default_relay_mode().relay_map());
    if addr.relay_urls().count() < relays {
        log::info!("share: the offer {id} from {from} named a relay that is not ours — left out");
    }
    let config = app.state::<AppState>().config_snapshot().friends;
    let share = app.state::<Share>();
    // Relays come in one after another on the one connection to the server,
    // so nothing can slip in between this check and the insert below.
    let (in_taken, asking_already) = {
        let incoming = share.incoming.lock();
        let asking = incoming
            .values()
            .any(|entry| entry.transfer.friend_id == from && entry.transfer.stage == Stage::Asking);
        (incoming.contains_key(&id), asking)
    };
    let known = Known {
        lists_loaded: crate::friends::lists_loaded(app),
        friend: crate::friends::friend_name(app, from).is_some(),
        id_taken: in_taken
            || share.outgoing.lock().contains_key(&id)
            || share.cancelled.lock().contains_key(&id),
        asking_already,
    };
    let verdict = verdict(&config, from, known, id.len() <= 64 && sha256.len() == 64);
    match verdict {
        Verdict::Ask => {}
        Verdict::Ignore => {
            log::info!(
                "share: an offer from {from} left unanswered (friend: {}, id taken: {})",
                known.friend,
                known.id_taken
            );
            return;
        }
        Verdict::Hold => {
            let entry = Held {
                from: from.to_owned(),
                id: id.clone(),
                arrived,
                window,
                offer: Offer {
                    id,
                    size,
                    sha256,
                    secret,
                    addr,
                    meta,
                    stable,
                    queued,
                },
            };
            if hold(&mut share.held.lock(), entry, std::time::Instant::now()) {
                log::info!("share: an offer from {from} held until the friends lists are loaded");
            }
            return;
        }
        // Busy, or not from someone welcome: a quiet no, without anything popping up.
        Verdict::Decline => {
            crate::friends::send_relay(
                app,
                from,
                &Signal::ShareAnswer {
                    id,
                    accept: false,
                    node: None,
                    refusal: Some(Refusal::Auto.wire()),
                },
            );
            return;
        }
    }
    let friend_name = crate::friends::friend_name(app, from).unwrap_or_else(|| "A friend".into());
    let name = meta.title.clone().unwrap_or_else(|| meta.file_name.clone());
    let what = noun(meta.screenshot, meta.recording);
    // Tracks that do not add up are left behind; the clip still comes.
    let mut meta = meta;
    if meta.tracks.len() > MAX_TRACKS || meta.tracks.iter().any(|track| track.sha256.len() != 64) {
        meta.tracks.clear();
    }
    let Some(total) = offer_total(size, &meta.tracks) else {
        log::warn!("share: offer {id} from {from} with sizes that cannot be right — refused");
        crate::friends::send_relay(
            app,
            from,
            &Signal::ShareAnswer {
                id,
                accept: false,
                node: None,
                refusal: Some(Refusal::Auto.wire()),
            },
        );
        return;
    };
    let transfer = Transfer {
        id: id.clone(),
        direction: Direction::In,
        friend_id: from.to_owned(),
        friend_name: friend_name.clone(),
        name: name.clone(),
        size: total,
        moved: 0,
        stage: Stage::Asking,
        error: None,
        clip_id: None,
        game: meta.game.clone(),
        duration_ms: meta.duration_ms,
        screenshot: meta.screenshot,
        recording: meta.recording,
        unconfirmed: false,
        refusal: None,
        expires_at: Some(deadline_ms(
            crate::model::now_ms(),
            arrived,
            std::time::Instant::now(),
            window,
        )),
        queued,
    };
    crate::peers::note(app, from, &addr.id.to_string(), stable, "an offer");
    let looked_at = meta.clone();
    // In the list before it is told: a second offer from them meanwhile
    // finds this one asking. The page hears of it once it is decided below.
    app.state::<Share>().incoming.lock().insert(
        id.clone(),
        Incoming {
            transfer,
            size,
            sha256,
            secret,
            addr,
            meta,
            stable,
        },
    );
    // A yes without asking, or the question: the free space decides too, and
    // asking the disk is not for the friends connection's thread.
    let worth_a_look = config.auto_accept && total <= AUTO_MAX_BYTES;
    let notice = OfferNotice {
        id: id.clone(),
        from: from.to_owned(),
        friend_name,
        name,
        what,
        total,
    };
    let deciding = app.clone();
    tauri::async_runtime::spawn(async move {
        let app = deciding;
        let room = if worth_a_look {
            let (app, id) = (app.clone(), notice.id.clone());
            tauri::async_runtime::spawn_blocking(move || {
                let dir = clip_dir_for(&app, &looked_at);
                room_for(&app, &id, size, &looked_at, &dir)
            })
            .await
            .unwrap_or(Room::None)
        } else {
            Room::None
        };
        // Answered or called off while the disk was asked.
        let open = app
            .state::<Share>()
            .incoming
            .lock()
            .get(&notice.id)
            .is_some_and(|i| i.transfer.stage == Stage::Asking);
        if !open {
            emit(&app);
            return;
        }
        if auto_accept(&config, &notice.from, &verdict, total, &room) {
            log::info!(
                "share: took the offer {} from {} without asking",
                notice.id,
                notice.from
            );
            match accept(app.clone(), notice.id.clone()) {
                Ok(()) => return,
                Err(err) => log::warn!("share: could not take {} on its own: {err}", notice.id),
            }
        }
        ask(&app, &notice);
    });

    let left = open_for(arrived, std::time::Instant::now(), window).unwrap_or_default();
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(left).await;
        set_in(&app, &id, |t| {
            if t.stage == Stage::Asking {
                t.stage = Stage::Expired;
            }
        });
        // A held offer taken up late can run out while its banner still
        // waits in the bundle over the game: it goes up for nothing then.
        crate::friends::clip_settled(&app, &id);
    });
}

/// Largest offer taken without asking: a bigger one is a recording of some
/// length, worth a look first.
const AUTO_MAX_BYTES: u64 = 2 << 30;

/// Whether an offer from `from` is taken without asking: "Accept clips
/// automatically" is on, the user took a clip from them by hand before
/// ([`note_accepted_by_hand`]), "Who can send me clips" let it through
/// ([`verdict`] asks), it is at most [`AUTO_MAX_BYTES`] with its tracks, and
/// it fits with them.
fn auto_accept(
    friends: &FriendsConfig,
    from: &str,
    verdict: &Verdict,
    total: u64,
    room: &Room,
) -> bool {
    friends.auto_accept
        && friends.accepted_from.iter().any(|id| id == from)
        && *verdict == Verdict::Ask
        && total <= AUTO_MAX_BYTES
        && *room == Room::Fits
}

/// What the question about an offer says.
struct OfferNotice {
    id: String,
    from: String,
    friend_name: String,
    name: String,
    what: &'static str,
    total: u64,
}

/// Puts an offer to the user: the card, the sound, the banner.
fn ask(app: &AppHandle, notice: &OfferNotice) {
    let OfferNotice {
        id,
        from,
        friend_name,
        name,
        what,
        total,
    } = notice;
    let (what, total) = (*what, *total);
    emit(app);
    // Over the game too: the banner cannot be clicked, so it says where the
    // answer goes — the console has the buttons.
    let hotkey = app
        .state::<AppState>()
        .config_snapshot()
        .console_hotkey_spoken();
    crate::sounds::play(app, crate::model::SoundKind::ClipReceived);
    crate::friends::clip_alert(
        app,
        crate::friends::ClipNotice {
            event: crate::friends::ClipEvent::Offer,
            id: id.clone(),
            friend: from.clone(),
            who: friend_name.clone(),
            title: format!("{friend_name} wants to send you a {what}"),
            detail: Some(if hotkey.is_empty() {
                megabytes(total)
            } else {
                format!("{} · {hotkey} to answer", megabytes(total))
            }),
            thumb: None,
            avatar: crate::friends::friend_avatar(app, from),
            toast: format!(
                "{friend_name} wants to send you {name} ({})",
                megabytes(total)
            ),
            what,
        },
    );
}

// --- Receiving -----------------------------------------------------------------

async fn receive(app: &AppHandle, id: &str) -> Result<Clip, String> {
    let (size, sha256, secret, addr, meta, from, (friend_id, stable)) = {
        let share = app.state::<Share>();
        let incoming = share.incoming.lock();
        let entry = incoming.get(id).ok_or("That offer is gone.")?;
        (
            entry.size,
            entry.sha256.clone(),
            entry.secret.clone(),
            entry.addr.clone(),
            entry.meta.clone(),
            entry.transfer.friend_name.clone(),
            (entry.transfer.friend_id.clone(), entry.stable),
        )
    };
    let what = noun(meta.screenshot, meta.recording);
    let dir = clip_dir_for(app, &meta);
    std::fs::create_dir_all(&dir).map_err(|err| format!("Could not create the folder: {err}"))?;
    let mut meta = meta;
    match room_for(app, id, size, &meta, &dir) {
        Room::Fits => {}
        Room::WithoutTracks => {
            // Tracks are a bonus everywhere else as well: the clip still comes.
            log::warn!("share: no room for the tracks of {id} — receiving the {what} alone");
            meta.tracks.clear();
            // The size shown counted them; without, the bar would stop short.
            set_in(app, id, |transfer| transfer.size = size);
        }
        Room::None => {
            return Err(format!(
                "Not enough free space for this {what} ({}).",
                megabytes(size)
            ))
        }
    }
    let name = safe_file_name(&meta.file_name);
    let part = part_path(&dir, id);

    let router = router(app).await?;
    let cancelled = cancel_flag(app, id);
    // The tracks first: small, and the sender counts the transfer as done
    // once the clip is in — after that it would not hand them out any more.
    let clip_id = uuid::Uuid::new_v4().to_string();
    let has_tracks = fetch_tracks(
        app,
        router.endpoint(),
        &addr,
        id,
        &secret,
        &meta.tracks,
        &clip_id,
        &cancelled,
    )
    .await;
    let base: u64 = meta.tracks.iter().map(|track| track.size).sum();
    let mut last_error = String::new();
    for attempt in 0..ATTEMPTS {
        if cancelled.load(Ordering::SeqCst) {
            let _ = std::fs::remove_file(&part);
            crate::stems::remove(&clip_id);
            return Err("cancelled".into());
        }
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(2u64.pow(attempt.min(4)))).await;
        }
        match fetch(
            app,
            router.endpoint(),
            &addr,
            id,
            &secret,
            None,
            size,
            base,
            &part,
            &cancelled,
        )
        .await
        {
            Ok(connection) => {
                let file = part.clone();
                let expected = sha256.clone();
                let whole = tokio::task::spawn_blocking(move || hash_file(&file, u64::MAX))
                    .await
                    .map_err(|err| err.to_string())??;
                if whole != expected {
                    let _ = std::fs::remove_file(&part);
                    crate::stems::remove(&clip_id);
                    connection.close(1u32.into(), b"bad hash");
                    return Err(format!(
                        "The {what} arrived damaged — ask them to send it again."
                    ));
                }
                // The whole clip came from the key `addr.id` names — the
                // connection proved it — so that is a device of theirs.
                if stable {
                    crate::peers::pin(app, &friend_id, &addr.id.to_string());
                }
                if let Ok((mut send, _)) = connection.open_bi().await {
                    let _ = send.write_all(b"k").await;
                    let _ = send.finish();
                }
                // Closing drops whatever is still unsent — the "k" with it,
                // and the sender stood at 100 % for good. The sender hangs up
                // once it has read it; until then, wait (not forever).
                let _ = tokio::time::timeout(Duration::from_secs(5), connection.closed()).await;
                // Chosen only now: two offers of one name no longer pick the
                // same free name while both are still on their way.
                // Under the lock `claim_free` holds: two received copies of
                // one clip finishing together each keep their own.
                let target = match crate::filing::claim_free(&dir, &name, |target| {
                    std::fs::rename(&part, target)
                }) {
                    Ok(target) => target,
                    Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                        let _ = std::fs::remove_file(&part);
                        crate::stems::remove(&clip_id);
                        return Err(format!(
                            "There is no free name for this {what} in its folder."
                        ));
                    }
                    Err(err) => {
                        crate::stems::remove(&clip_id);
                        return Err(format!("Could not keep the {what}: {err}"));
                    }
                };
                // ffmpeg makes the thumbnail: seconds, not for an async worker.
                let app = app.clone();
                // What a reaction to it will name (`reactions.rs`).
                let received = crate::model::Received {
                    friend_id: friend_id.clone(),
                    offer: id.to_owned(),
                    reaction: None,
                };
                return tokio::task::spawn_blocking(move || {
                    file_clip(
                        &app, &clip_id, &target, &meta, size, &from, received, has_tracks,
                    )
                })
                .await
                .map_err(|err| err.to_string())?;
            }
            Err(err) if err == TAKEN_ELSEWHERE => {
                let _ = std::fs::remove_file(&part);
                crate::stems::remove(&clip_id);
                return Err(err);
            }
            Err(err) => {
                log::info!("share: attempt {} for {id}: {err}", attempt + 1);
                last_error = err;
            }
        }
    }
    let _ = std::fs::remove_file(&part);
    crate::stems::remove(&clip_id);
    Err(format!("The {what} did not get through: {last_error}"))
}

/// The folder an offered clip goes to — its game's, like one of one's own.
fn clip_dir_for(app: &AppHandle, meta: &Meta) -> PathBuf {
    let config = app.state::<AppState>().config_snapshot();
    let kind = if meta.screenshot {
        ClipKind::Screenshot
    } else if meta.recording {
        ClipKind::Recording
    } else {
        ClipKind::Clip
    };
    crate::filing::dir_for(
        Path::new(&config.clip_dir),
        meta.game.as_deref(),
        false,
        kind,
    )
}

/// Whether the offer `id` — a clip of `size` going to `dir`, with the tracks
/// in `meta` — fits now. Room for it on both drives: the clip goes to the
/// clip folder, its tracks to the app data folder — usually both on C:.
/// Other offers on their way take their share of the same drives: each alone
/// fitting is not enough when they all land. Asks the disk, which on a share
/// that is gone can take a while: not for the friends connection's thread.
fn room_for(app: &AppHandle, id: &str, size: u64, meta: &Meta, dir: &Path) -> Room {
    let tracks_size: u64 = meta.tracks.iter().map(|track| track.size).sum();
    let pending = app
        .state::<Share>()
        .incoming
        .lock()
        .iter()
        .filter(|(key, entry)| key.as_str() != id && entry.transfer.stage == Stage::Moving)
        .map(|(_, entry)| still_to_come(entry.size, entry.transfer.size, entry.transfer.moved))
        .fold((0u64, 0u64), |sum, left| {
            (sum.0.saturating_add(left.0), sum.1.saturating_add(left.1))
        });
    let data_dir = crate::config::data_dir();
    let tracks_anywhere = tracks_size > 0 || pending.1 > 0;
    let same_drive = tracks_anywhere && crate::disk::same_volume(dir, &data_dir);
    let data_free = if tracks_size > 0 {
        crate::disk::free_bytes(&data_dir)
    } else {
        None
    };
    room(
        size,
        tracks_size,
        crate::disk::free_bytes(dir),
        data_free,
        same_drive,
        pending,
    )
}

/// Whether an offer fits on the drives it goes to.
#[derive(Debug, PartialEq, Eq)]
enum Room {
    Fits,
    /// The clip fits, its tracks do not.
    WithoutTracks,
    None,
}

/// Room for a clip of `size` and its tracks, with [`SPACE_MARGIN`] left over
/// on each drive. A free size that cannot be read counts as room: refusing a
/// clip over a question nobody could answer helps nobody.
///
/// `pending` is what other receives still have to write, clips and tracks
/// ([`still_to_come`]): the free space is theirs already.
fn room(
    size: u64,
    tracks_size: u64,
    clip_free: Option<u64>,
    data_free: Option<u64>,
    same_drive: bool,
    pending: (u64, u64),
) -> Room {
    let on_clip_drive = pending
        .0
        .saturating_add(if same_drive { pending.1 } else { 0 });
    let clip_free = clip_free.map(|free| free.saturating_sub(on_clip_drive));
    let data_free = data_free.map(|free| free.saturating_sub(pending.1));
    let short = |free: Option<u64>, need: u64| {
        free.is_some_and(|free| free < need.saturating_add(SPACE_MARGIN))
    };
    if short(clip_free, size) {
        return Room::None;
    }
    if tracks_size == 0 {
        return Room::Fits;
    }
    let tracks_short = if same_drive {
        short(clip_free, size.saturating_add(tracks_size))
    } else {
        short(data_free, tracks_size)
    };
    if tracks_short {
        Room::WithoutTracks
    } else {
        Room::Fits
    }
}

/// What a running receive still has to write: of its clip and of its tracks.
/// `total` counts both (`Transfer::size`), and the tracks come first, so the
/// bytes moved so far count against them first.
fn still_to_come(clip: u64, total: u64, moved: u64) -> (u64, u64) {
    let tracks = total.saturating_sub(clip);
    (
        clip.saturating_sub(moved.saturating_sub(tracks)),
        tracks.saturating_sub(moved),
    )
}

/// The individual tracks into the stems store of the clip to be, each checked
/// against its hash. All or none: a mixer with a track missing would be worse
/// than the clip's own mixed audio. False when there are none to be had.
#[allow(clippy::too_many_arguments)]
async fn fetch_tracks(
    app: &AppHandle,
    endpoint: &Endpoint,
    addr: &EndpointAddr,
    id: &str,
    secret: &str,
    tracks: &[TrackOffer],
    clip_id: &str,
    cancelled: &AtomicBool,
) -> bool {
    if tracks.is_empty() {
        return false;
    }
    if let Err(err) = std::fs::create_dir_all(crate::stems::dir(clip_id)) {
        log::info!("share: no folder for the tracks: {err}");
        return false;
    }
    let mut base = 0;
    for (index, track) in tracks.iter().enumerate() {
        let target = crate::stems::track_path(clip_id, index as u32);
        let part = target.with_extension("m4a.part");
        let mut kept = false;
        for attempt in 0..ATTEMPTS {
            if cancelled.load(Ordering::SeqCst) {
                break;
            }
            if attempt > 0 {
                tokio::time::sleep(Duration::from_secs(2u64.pow(attempt.min(4)))).await;
            }
            match fetch(
                app,
                endpoint,
                addr,
                id,
                secret,
                Some(index as u32),
                track.size,
                base,
                &part,
                cancelled,
            )
            .await
            {
                Ok(connection) => {
                    // Every byte is in; the sender waits for this to let go.
                    connection.close(0u32.into(), b"track");
                    let file = part.clone();
                    let whole =
                        tokio::task::spawn_blocking(move || hash_file(&file, u64::MAX)).await;
                    kept = matches!(whole, Ok(Ok(hash)) if hash == track.sha256)
                        && std::fs::rename(&part, &target).is_ok();
                    break;
                }
                // Not this device's to fetch: the clip's own dial says so.
                Err(err) if err == TAKEN_ELSEWHERE => break,
                Err(err) => log::info!(
                    "share: track {index} of {id}, attempt {}: {err}",
                    attempt + 1
                ),
            }
        }
        if !kept {
            log::info!(
                "share: track {index} of {id} did not arrive — the clip comes without its tracks"
            );
            crate::stems::remove(clip_id);
            return false;
        }
        base += track.size;
    }
    let labels: Vec<String> = tracks.iter().map(|track| track.label.clone()).collect();
    if let Err(err) = crate::stems::write_index(clip_id, &labels) {
        log::info!("share: track index not written: {err}");
        crate::stems::remove(clip_id);
        return false;
    }
    true
}

/// One try: dial, ask for the rest, write it to the part file. Returns the
/// connection once every byte is in.
#[allow(clippy::too_many_arguments)]
async fn fetch(
    app: &AppHandle,
    endpoint: &Endpoint,
    addr: &EndpointAddr,
    id: &str,
    secret: &str,
    track: Option<u32>,
    size: u64,
    // Bytes of the transfer that came before this file, for the progress.
    base: u64,
    part: &Path,
    cancelled: &AtomicBool,
) -> Result<Connection, String> {
    let offset = std::fs::metadata(part)
        .map(|m| m.len())
        .unwrap_or(0)
        .min(size);
    let connection = tokio::time::timeout(
        Duration::from_secs(30),
        endpoint.connect(addr.clone(), ALPN),
    )
    .await
    .map_err(|_| "could not reach them".to_string())?
    .map_err(net)?;
    let fetched: Result<(), String> = async {
        let (mut send, mut recv) =
            within(HANDSHAKE, "opening the stream", connection.open_bi()).await?;
        let ask = serde_json::to_vec(&Ask {
            id: id.into(),
            secret: secret.into(),
            offset,
            track,
        })
        .map_err(net)?;
        send.write_all(&(ask.len() as u32).to_be_bytes())
            .await
            .map_err(net)?;
        send.write_all(&ask).await.map_err(net)?;
        let _ = send.finish();

        let mut header = [0u8; 8];
        within(
            HANDSHAKE,
            "reading the header",
            recv.read_exact(&mut header),
        )
        .await?;
        let rest = u64::from_be_bytes(header);
        if offset.checked_add(rest) != Some(size) {
            return Err("they offered a different file".into());
        }
        let mut file =
            open_part(part, offset).map_err(|err| format!("Could not write the file: {err}"))?;
        let mut moved = offset;
        let mut buf = vec![0u8; CHUNK];
        let mut last_emit = std::time::Instant::now();
        while moved < size {
            if cancelled.load(Ordering::SeqCst) {
                connection.close(2u32.into(), b"cancelled");
                return Err("cancelled".into());
            }
            let n = match within(IDLE, "they stopped sending", recv.read(&mut buf)).await? {
                Some(n) => n,
                None => break,
            };
            // Never past the size that was agreed on, whatever the other side sends.
            let n = n.min((size - moved) as usize);
            file.write_all(&buf[..n])
                .map_err(|err| format!("Could not write the file: {err}"))?;
            moved += n as u64;
            if last_emit.elapsed() >= EMIT_EVERY {
                last_emit = std::time::Instant::now();
                set_in(app, id, |t| t.moved = base + moved);
            }
        }
        file.flush().map_err(net)?;
        if moved != size {
            return Err("the line dropped".into());
        }
        Ok(())
    }
    .await;
    match fetched {
        Ok(()) => Ok(connection),
        // Whatever failed first, the sender's refusal is the reason.
        Err(_) if closed_with(&connection, CLOSE_OTHER_DEVICE) => Err(TAKEN_ELSEWHERE.into()),
        Err(err) => Err(err),
    }
}

/// Into the library, tagged with who sent it.
#[allow(clippy::too_many_arguments)]
fn file_clip(
    app: &AppHandle,
    id: &str,
    path: &Path,
    meta: &Meta,
    size: u64,
    from: &str,
    received: crate::model::Received,
    has_tracks: bool,
) -> Result<Clip, String> {
    let id = id.to_owned();
    let thumb = if meta.screenshot {
        crate::thumbs::make_still(path, &id)
    } else {
        crate::thumbs::make(path, &id)
    };
    // A screenshot's size as its file has it, not as the offer says.
    let (width, height) = if meta.screenshot {
        crate::shot::size_of_png(path).unwrap_or((meta.width, meta.height))
    } else {
        (meta.width, meta.height)
    };
    let clip = Clip {
        id: id.clone(),
        path: path.to_string_lossy().into_owned(),
        created_at: crate::model::now_ms(),
        duration_ms: meta.duration_ms,
        game: meta.game.clone(),
        width,
        height,
        size_bytes: size,
        thumb_path: thumb.ok().map(|p| p.to_string_lossy().into_owned()),
        title: meta.title.clone(),
        description: None,
        favorite: false,
        // The sender's levels, so the mixer opens where the clip's own audio
        // stands. The range is the whole file, as after any saved edit.
        edit: (has_tracks && !meta.mix.is_empty()).then(|| ClipEdit {
            start_ms: 0,
            end_ms: meta.duration_ms,
            tracks: meta.mix.clone(),
            baked: false,
        }),
        original: None,
        original_available: false,
        facecam: None,
        screenshot: meta.screenshot,
        recording: meta.recording,
        tags: vec![crate::clips::from_tag(from)],
        markers: Vec::new(),
        // Into the Inbox until it is opened.
        unseen: true,
        received: Some(received),
        reactions: Vec::new(),
    };
    let state = app.state::<AppState>();
    let guard = state.library.lock();
    let library = guard
        .as_ref()
        .ok_or("The clip database is not available.")?;
    library.insert(&clip).map_err(|err| err.to_string())?;
    library
        .set_tags(&clip.id, &clip.tags)
        .map_err(|err| err.to_string())?;
    Ok(clip)
}

// --- Who this PC is ----------------------------------------------------------------

/// This installation's iroh key, and whether it lasts beyond this run.
struct Identity {
    key: SecretKey,
    stable: bool,
}

impl Identity {
    /// The id for `ShareAnswer.node`: only one that lasts is worth keeping.
    fn node(&self) -> Option<String> {
        self.stable.then(|| self.key.public().to_string())
    }
}

/// What to do with `share-key.bin` as it was found.
#[derive(Debug)]
enum KeyFile {
    Use([u8; 32]),
    /// None there (`None`), or one that is clearly no key of ours (why): make
    /// a key and keep it. Kept as it was, a broken file would leave this PC
    /// on a key for one run only for good.
    Create(Option<String>),
    /// One there that does not open for a reason that may pass (DPAPI not
    /// working right now, the file not readable): a key for this run only,
    /// as before 1.0.1. The file stays — it may well open on the next start.
    Ephemeral(String),
}

/// `open` is [`crate::secret::unprotect_coded`]: a failure carries its
/// HRESULT, which tells a broken seal from one that cannot open just now.
fn key_file(
    read: std::io::Result<Vec<u8>>,
    open: impl FnOnce(&[u8]) -> Result<Vec<u8>, (i32, String)>,
) -> KeyFile {
    let sealed = match read {
        Ok(sealed) => sealed,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return KeyFile::Create(None),
        Err(err) => return KeyFile::Ephemeral(err.to_string()),
    };
    if !crate::secret::looks_sealed(&sealed) {
        return KeyFile::Create(Some("it is no sealed key".into()));
    }
    match open(&sealed) {
        Ok(bytes) => match <[u8; 32]>::try_from(bytes.as_slice()) {
            Ok(key) => KeyFile::Use(key),
            Err(_) => KeyFile::Create(Some(format!("it holds {} bytes, not a key", bytes.len()))),
        },
        Err((code, err)) if crate::secret::seal_broken(code) => {
            KeyFile::Create(Some(format!("it does not open: {err}")))
        }
        Err((_, err)) => KeyFile::Ephemeral(err),
    }
}

/// Loaded or made once per run; the router and every offer and answer use it.
fn identity(app: &AppHandle) -> &'static Identity {
    static IDENTITY: std::sync::OnceLock<Identity> = std::sync::OnceLock::new();
    IDENTITY.get_or_init(|| {
        let ephemeral = |reason: &str| {
            log::warn!("share: no lasting key for this PC ({reason}) — one for this run");
            Identity { key: SecretKey::generate(), stable: false }
        };
        let path = match app.path().app_local_data_dir() {
            Ok(dir) => dir.join("share-key.bin"),
            Err(err) => return ephemeral(&err.to_string()),
        };
        match key_file(std::fs::read(&path), crate::secret::unprotect_coded) {
            KeyFile::Use(bytes) => Identity { key: SecretKey::from_bytes(&bytes), stable: true },
            KeyFile::Create(replaced) => {
                if let Some(why) = replaced {
                    log::warn!("share: the kept key cannot be used ({why}) \u{2014} replacing it with a new one");
                }
                let key = SecretKey::generate();
                let kept = crate::secret::protect(&key.to_bytes())
                    .and_then(|sealed| crate::secret::write_file(&path, &sealed).map_err(|err| err.to_string()));
                match kept {
                    Ok(()) => {
                        log::info!("share: made this PC's key");
                        Identity { key, stable: true }
                    }
                    Err(err) => ephemeral(&format!("could not keep it: {err}")),
                }
            }
            KeyFile::Ephemeral(reason) => ephemeral(&reason),
        }
    })
}

/// What the sender does with the receiver's device.
#[derive(Debug, PartialEq)]
enum SenderPin {
    /// Not both known yet: the clip has not arrived, or their yes (which can
    /// come after their dial) has not, or never will (an app before 1.0.1).
    Wait,
    /// The device their yes named took the clip: keep it.
    Pin(String),
    /// Their yes named one device, another took the clip.
    Mismatch { answered: String, reached: String },
}

fn sender_pin(answered: Option<&str>, reached: Option<&str>) -> SenderPin {
    match (answered, reached) {
        (Some(answered), Some(reached)) if answered == reached => {
            SenderPin::Pin(reached.to_owned())
        }
        (Some(answered), Some(reached)) => SenderPin::Mismatch {
            answered: answered.to_owned(),
            reached: reached.to_owned(),
        },
        _ => SenderPin::Wait,
    }
}

/// Once an outgoing clip has arrived and their yes is in, in whichever order:
/// keep the device, or log that it was not the one they named.
fn settle_pin(app: &AppHandle, id: &str) {
    let (friend, verdict) = {
        let share = app.state::<Share>();
        let mut outgoing = share.outgoing.lock();
        let Some(entry) = outgoing.get_mut(id) else {
            return;
        };
        let verdict = sender_pin(entry.answered.as_deref(), entry.reached.as_deref());
        if verdict == SenderPin::Wait {
            return;
        }
        // Settled once.
        entry.answered = None;
        entry.reached = None;
        (entry.transfer.friend_id.clone(), verdict)
    };
    match verdict {
        SenderPin::Wait => {}
        SenderPin::Pin(node) => {
            crate::peers::note(app, &friend, &node, true, "a clip went");
            crate::peers::pin(app, &friend, &node);
        }
        SenderPin::Mismatch { answered, reached } => log::warn!(
            "share: {id} to {friend}: their yes named {} but {} took it — noted only",
            answered.get(..10).unwrap_or(&answered),
            reached.get(..10).unwrap_or(&reached),
        ),
    }
}

// --- Sending -------------------------------------------------------------------

/// The iroh side, started when a clip goes either way and closed again once
/// no transfer has been open for [`CLOSE_IDLE`]. Callers register their
/// transfer first, so the watcher never closes one that is about to be used.
async fn router(app: &AppHandle) -> Result<Router, String> {
    static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let share = app.state::<Share>();
    let router = {
        let mut slot = share.router.lock().await;
        match slot.as_ref() {
            Some(live) if !live.router.is_shutdown() => live.router.clone(),
            _ => {
                let endpoint = Endpoint::builder(presets::N0)
                    .secret_key(identity(app).key.clone())
                    .bind()
                    .await
                    .map_err(|err| {
                        format!("Could not open the connection for sending clips: {err}")
                    })?;
                let router = Router::builder(endpoint)
                    .accept(ALPN, Serve { app: app.clone() })
                    .spawn();
                let generation = GENERATION.fetch_add(1, Ordering::SeqCst);
                *slot = Some(Live {
                    generation,
                    router: router.clone(),
                });
                log::info!("share: connection for clips up");
                tauri::async_runtime::spawn(close_when_idle(app.clone(), generation));
                router
            }
        }
    };
    // Without a relay or a public address the other side cannot find us yet.
    let _ = tokio::time::timeout(Duration::from_secs(10), router.endpoint().online()).await;
    Ok(router)
}

/// Is a transfer open, either way? One that is over does not count; a send
/// waiting for its receiver to dial again is still moving.
fn any_open(share: &Share) -> bool {
    share
        .outgoing
        .lock()
        .values()
        .any(|o| !o.transfer.stage.over())
        || share
            .incoming
            .lock()
            .values()
            .any(|i| !i.transfer.stage.over())
}

/// Whether to close now: nothing has been open since `idle_since` for
/// [`CLOSE_IDLE`]. Something open starts the wait over.
fn idle_long_enough(
    open: bool,
    idle_since: &mut Option<std::time::Instant>,
    now: std::time::Instant,
) -> bool {
    if open {
        *idle_since = None;
        return false;
    }
    now.saturating_duration_since(*idle_since.get_or_insert(now)) >= CLOSE_IDLE
}

/// Closes the router `generation` once it has been idle long enough. Checked
/// and taken under the slot's lock, which [`router`] takes too: a transfer
/// that registered meanwhile finds the slot empty and brings up a new one.
async fn close_when_idle(app: AppHandle, generation: u64) {
    let mut idle_since = None;
    loop {
        tokio::time::sleep(IDLE_CHECK).await;
        let share = app.state::<Share>();
        let mut slot = share.router.lock().await;
        if slot.as_ref().map(|live| live.generation) != Some(generation) {
            return;
        }
        if !idle_long_enough(any_open(&share), &mut idle_since, std::time::Instant::now()) {
            continue;
        }
        if let Some(live) = slot.take() {
            // Closed before the lock goes, so no new one runs beside it.
            let closed =
                tokio::time::timeout(Duration::from_secs(10), live.router.shutdown()).await;
            log::info!("share: connection for clips closed, nothing open ({closed:?})");
        }
        return;
    }
}

#[derive(Clone)]
struct Serve {
    app: AppHandle,
}

impl std::fmt::Debug for Serve {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Serve")
    }
}

impl ProtocolHandler for Serve {
    async fn accept(&self, connection: Connection) -> Result<(), AcceptError> {
        serve(&self.app, &connection)
            .await
            .map_err(|err| AcceptError::from_err(std::io::Error::other(err)))
    }
}

/// A receiver dialled in: check the ask, then stream the file from its offset.
async fn serve(app: &AppHandle, connection: &Connection) -> Result<(), String> {
    let (mut send, mut recv) =
        within(HANDSHAKE, "waiting for the ask", connection.accept_bi()).await?;
    let mut length = [0u8; 4];
    within(HANDSHAKE, "reading the ask", recv.read_exact(&mut length)).await?;
    let length = u32::from_be_bytes(length) as usize;
    if length > 4096 {
        return Err("ask too long".into());
    }
    let mut ask = vec![0u8; length];
    within(HANDSHAKE, "reading the ask", recv.read_exact(&mut ask)).await?;
    let ask: Ask = serde_json::from_slice(&ask).map_err(net)?;

    let (path, size, base) = {
        let share = app.state::<Share>();
        let mut outgoing = share.outgoing.lock();
        let entry = outgoing.get_mut(&ask.id).ok_or("unknown offer")?;
        // The secret was only ever in the offer to that one friend. Dialling
        // in is their yes — it may well beat the answer through the server.
        let open = matches!(entry.transfer.stage, Stage::Asking | Stage::Moving);
        if !crate::control::equals(&entry.secret, &ask.secret) || !open {
            return Err("not allowed".into());
        }
        // The secret went through the friends server; once their yes named
        // the device it came from, only that device may fetch.
        if !named_device(entry.answered.as_deref(), connection.remote_id()) {
            log::warn!(
                "share: {} asked for by a device their yes did not name — refused",
                ask.id
            );
            // Said so, so that device stops without calling the send off.
            connection.close(CLOSE_OTHER_DEVICE.into(), b"another device");
            return Err("not the device that said yes".into());
        }
        entry.transfer.stage = Stage::Moving;
        // A dial for the clip wants bytes it lacks: whether all of them went
        // out is this connection's to say now.
        if ask.track.is_none() {
            entry.all_out = false;
        }
        // The tracks go first, so the clip's bytes count after all of them.
        let tracks: u64 = entry.tracks.iter().map(|cut| cut.size).sum();
        let what = match ask.track {
            None => (entry.path.clone(), entry.size, tracks),
            Some(index) => {
                let index = index as usize;
                let cut = entry.tracks.get(index).ok_or("unknown track")?;
                let before = entry.tracks[..index].iter().map(|cut| cut.size).sum();
                (cut.path.clone(), cut.size, before)
            }
        };
        // Counted out again by `_serving` below, with the lock let go.
        entry.serving += 1;
        what
    };
    // Counts this connection out again however it ends, and has the sender
    // give up if the receiver does not dial again.
    let _serving = Serving {
        app: app.clone(),
        id: ask.id.clone(),
    };
    emit(app);
    let offset = ask.offset.min(size);
    send.write_all(&(size - offset).to_be_bytes())
        .await
        .map_err(net)?;

    let mut file = std::fs::File::open(&path).map_err(net)?;
    file.seek(SeekFrom::Start(offset)).map_err(net)?;
    let cancelled = cancel_flag(app, &ask.id);
    let mut moved = offset;
    let mut buf = vec![0u8; CHUNK];
    let mut last_emit = std::time::Instant::now();
    loop {
        if cancelled.load(Ordering::SeqCst) {
            connection.close(2u32.into(), b"cancelled");
            return Ok(());
        }
        let n = file.read(&mut buf).map_err(net)?;
        if n == 0 {
            break;
        }
        within(IDLE, "they stopped receiving", send.write_all(&buf[..n])).await?;
        moved += n as u64;
        if last_emit.elapsed() >= EMIT_EVERY {
            last_emit = std::time::Instant::now();
            set_out(app, &ask.id, |t| t.moved = base + moved);
        }
    }
    let _ = send.finish();
    set_out(app, &ask.id, |t| t.moved = base + moved);
    if ask.track.is_none() && moved == size {
        if let Some(entry) = app.state::<Share>().outgoing.lock().get_mut(&ask.id) {
            entry.all_out = true;
        }
    }

    // A track is done once the receiver hangs up — it checks the hash on its
    // own, and a bad one simply means the clip comes without tracks.
    if ask.track.is_some() {
        let _ = tokio::time::timeout(Duration::from_secs(30), connection.closed()).await;
        return Ok(());
    }

    // The receiver checks the hash and answers on a second stream.
    let arrived = tokio::time::timeout(hash_wait(size), async {
        let (_, mut recv) = connection.accept_bi().await.ok()?;
        let mut ok = [0u8; 1];
        recv.read_exact(&mut ok).await.ok()?;
        Some(ok[0] == b'k')
    })
    .await
    .ok()
    .flatten()
    .unwrap_or(false);
    if arrived {
        set_out(app, &ask.id, |t| {
            t.stage = Stage::Done;
            t.moved = t.size;
        });
        // The receiver waits for this before it lets go.
        connection.close(0u32.into(), b"done");
        let (name, friend, what) = app
            .state::<Share>()
            .outgoing
            .lock()
            .get_mut(&ask.id)
            .map(|o| {
                o.tracks.clear();
                o.reached = Some(connection.remote_id().to_string());
                (
                    o.transfer.friend_name.clone(),
                    o.transfer.friend_id.clone(),
                    o.transfer.noun(),
                )
            })
            .unwrap_or_else(|| ("Your friend".into(), String::new(), "clip"));
        settle_pin(app, &ask.id);
        // The cut tracks have done their job.
        drop_cuts(&ask.id);
        let avatar = crate::friends::friend_avatar(app, &friend);
        crate::friends::clip_alert(
            app,
            crate::friends::ClipNotice {
                event: crate::friends::ClipEvent::Delivered,
                id: ask.id.clone(),
                friend,
                who: name.clone(),
                title: format!("{name} has your {what}"),
                detail: None,
                thumb: None,
                avatar,
                toast: format!("{name} has your {what}"),
                what,
            },
        );
    } else if bad_hash(connection) {
        // Every byte went out, and what arrived did not match. A line that
        // merely dropped stays open instead: they dial again for the rest.
        set_out(app, &ask.id, |t| {
            fail(
                t,
                "It arrived damaged on their side — try sending it again.",
            )
        });
        tell_missed(app, &ask.id);
    }
    Ok(())
}

/// May a connection from `remote` fetch an offer whose yes named `answered`?
/// Before the yes is in — their dial can beat it through the server — or
/// when it named none (an app before 1.0.1, a key not kept), the secret alone
/// decides, as it did before.
fn named_device(answered: Option<&str>, remote: EndpointId) -> bool {
    match answered.and_then(|node| node.parse::<EndpointId>().ok()) {
        Some(named) => named == remote,
        None => true,
    }
}

/// How long the sender waits for the receiver's "k": the receiver reads the
/// whole file again for its hash first, which on a slow hard drive takes a
/// while for a recording of several gigabytes.
fn hash_wait(size: u64) -> Duration {
    /// A slow hard drive, read while it is being written to elsewhere.
    const SLOW_READ: u64 = 20 * 1024 * 1024;
    Duration::from_secs(120 + size / SLOW_READ)
}

/// A connection of the receiver being served — see [`serve`].
struct Serving {
    app: AppHandle,
    id: String,
}

impl Drop for Serving {
    fn drop(&mut self) {
        let moving = {
            let share = self.app.state::<Share>();
            let mut outgoing = share.outgoing.lock();
            outgoing.get_mut(&self.id).is_some_and(|entry| {
                entry.serving = entry.serving.saturating_sub(1);
                entry.quiet_since = std::time::Instant::now();
                entry.transfer.stage == Stage::Moving
            })
        };
        if moving {
            watch_redial(&self.app, &self.id);
        }
    }
}

/// Has the receiver of a send under way gone quiet for good? Their app
/// closed, crashed or slept mid-transfer: nobody else would ever end it, and
/// the card stood at "Moving" with its copy and tracks kept.
fn given_up(stage: Stage, serving: u32, quiet: Duration) -> bool {
    stage == Stage::Moving && serving == 0 && quiet >= NO_REDIAL
}

/// Fails the send `id` once the receiver has not dialled in for
/// [`NO_REDIAL`].
fn watch_redial(app: &AppHandle, id: &str) {
    let app = app.clone();
    let id = id.to_owned();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(NO_REDIAL).await;
        let friend = {
            let share = app.state::<Share>();
            let mut outgoing = share.outgoing.lock();
            let Some(entry) = outgoing.get_mut(&id) else {
                return;
            };
            if !given_up(
                entry.transfer.stage,
                entry.serving,
                entry.quiet_since.elapsed(),
            ) {
                return;
            }
            let all_out = entry.all_out;
            end_quiet(&mut entry.transfer, all_out).then(|| entry.transfer.friend_id.clone())
        };
        emit(&app);
        drop_cuts(&id);
        match friend {
            Some(friend) => {
                log::info!("share: {id}: the receiver has not dialled in again — given up");
                tell_missed(&app, &id);
                // Should they still be trying, they stop.
                crate::friends::send_relay(&app, &friend, &Signal::ShareCancel { id });
            }
            None => log::info!("share: {id}: all of it went out, no word that it arrived"),
        }
    });
}

/// Ends a send whose receiver went quiet ([`given_up`]). Once the clip's last
/// byte went out, only their "k" is missing — lost with a line that dropped
/// right after, or their app closed while it checked the file — so whether it
/// arrived is not known: it ends as sent but unconfirmed, not as failed, and
/// they are left to finish. Returns whether they should be told to stop.
fn end_quiet(transfer: &mut Transfer, all_out: bool) -> bool {
    if all_out {
        transfer.stage = Stage::Done;
        transfer.unconfirmed = true;
        transfer.moved = transfer.size;
        false
    } else {
        fail(transfer, "They stopped receiving it.");
        true
    }
}

/// Tells the sender that a send did not get there — a no, no answer, or a
/// failure after the click — the way "has your clip" tells them it did. The
/// console keeps a Retry for it.
///
/// Not a failure of a send from the outbox: the clip goes again by itself,
/// and the outbox tells once it gives up ([`missed_for_good`]).
fn tell_missed(app: &AppHandle, id: &str) {
    let from_outbox = app
        .state::<Share>()
        .outgoing
        .lock()
        .get(id)
        .is_some_and(|o| o.transfer.queued && o.transfer.stage == Stage::Failed);
    if from_outbox {
        crate::outbox::nudge(app);
        return;
    }
    missed_for_good(app, id);
}

/// [`tell_missed`] without the outbox's exception — for the outbox itself.
pub fn missed_for_good(app: &AppHandle, id: &str) {
    let Some(transfer) = app
        .state::<Share>()
        .outgoing
        .lock()
        .get(id)
        .map(|o| o.transfer.clone())
    else {
        return;
    };
    let hotkey = app
        .state::<AppState>()
        .config_snapshot()
        .console_hotkey_spoken();
    let Some((title, detail)) = missed_banner(&transfer, &hotkey) else {
        return;
    };
    let miss = match transfer.stage {
        Stage::Declined => crate::friends::Miss::Declined,
        Stage::Expired => crate::friends::Miss::Unanswered,
        _ => crate::friends::Miss::Failed,
    };
    let toast = match &detail {
        Some(detail) => format!("{title} · {detail}"),
        None => title.clone(),
    };
    crate::friends::clip_alert(
        app,
        crate::friends::ClipNotice {
            event: crate::friends::ClipEvent::Missed(miss),
            id: transfer.id.clone(),
            avatar: crate::friends::friend_avatar(app, &transfer.friend_id),
            friend: transfer.friend_id.clone(),
            who: transfer.friend_name.clone(),
            title,
            detail,
            thumb: None,
            toast,
            what: transfer.noun(),
        },
    );
}

/// What the banner says about a send that did not get there, or `None` for
/// one that did or is still on its way. A no their app gave on its own reads
/// as such, not as theirs.
fn missed_banner(transfer: &Transfer, hotkey: &str) -> Option<(String, Option<String>)> {
    let name = &transfer.friend_name;
    let what = transfer.noun();
    let retry = |first: &str| match (first.is_empty(), hotkey.is_empty()) {
        (_, true) => (!first.is_empty()).then(|| first.to_owned()),
        (true, false) => Some(format!("{hotkey} to retry")),
        (false, false) => Some(format!("{first} · {hotkey} to retry")),
    };
    match transfer.stage {
        Stage::Declined => Some((
            match transfer.refusal {
                Some(Refusal::Manual) => format!("{name} said no"),
                // Their app, or one before 1.0.2 that does not say whose no.
                Some(Refusal::Auto) | None => format!("{name} isn't taking {what}s right now"),
            },
            Some(transfer.name.clone()),
        )),
        Stage::Expired => Some((format!("{name} didn't answer"), retry(""))),
        Stage::Failed => {
            let why = transfer.error.as_deref().unwrap_or("").trim();
            Some((
                format!("{name} didn't get your {what}"),
                retry(why.trim_end_matches('.')),
            ))
        }
        _ => None,
    }
}

/// Did the receiver hang up with "bad hash" (code 1)?
fn bad_hash(connection: &Connection) -> bool {
    closed_with(connection, 1)
}

/// Did the other side hang up with `code`?
fn closed_with(connection: &Connection, code: u32) -> bool {
    matches!(
        connection.close_reason(),
        Some(iroh::endpoint::ConnectionError::ApplicationClosed(close)) if close.error_code == code.into()
    )
}

// --- Bits ----------------------------------------------------------------------

/// Is one of the clip's sends to a friend still under way? The clean-up by
/// age leaves such a clip for its next round (`cleanup.rs`).
pub fn sending(app: &AppHandle, clip_id: &str) -> bool {
    let Some(share) = app.try_state::<Share>() else {
        return false;
    };
    let outgoing = share.outgoing.lock();
    outgoing
        .values()
        .any(|o| !o.transfer.stage.over() && o.transfer.clip_id.as_deref() == Some(clip_id))
}

fn transfers(app: &AppHandle) -> Vec<Transfer> {
    let share = app.state::<Share>();
    let mut all: Vec<Transfer> = share
        .outgoing
        .lock()
        .values()
        .map(|o| o.transfer.clone())
        .chain(share.incoming.lock().values().map(|i| i.transfer.clone()))
        .collect();
    all.sort_by(|a, b| a.id.cmp(&b.id));
    all
}

fn emit(app: &AppHandle) {
    let _ = app.emit("share-state", transfers(app));
}

fn set_out(app: &AppHandle, id: &str, change: impl FnOnce(&mut Transfer)) {
    let changed = {
        let share = app.state::<Share>();
        let mut outgoing = share.outgoing.lock();
        outgoing
            .get_mut(id)
            .map(|o| change(&mut o.transfer))
            .is_some()
    };
    if changed {
        emit(app);
    }
}

fn set_in(app: &AppHandle, id: &str, change: impl FnOnce(&mut Transfer)) {
    let changed = {
        let share = app.state::<Share>();
        let mut incoming = share.incoming.lock();
        incoming
            .get_mut(id)
            .map(|i| change(&mut i.transfer))
            .is_some()
    };
    if changed {
        emit(app);
    }
}

/// Where a send stands, for the outbox — `None` once it is off the list.
pub fn out_stage_of(app: &AppHandle, id: &str) -> Option<Stage> {
    out_stage(app, id)
}

/// Is something of ours on its way to `friend` — being prepared, asked about
/// or moving? Then the outbox waits with the next.
pub fn busy_with(app: &AppHandle, friend: &str) -> bool {
    app.state::<Share>()
        .outgoing
        .lock()
        .values()
        .any(|o| o.transfer.friend_id == friend && !o.transfer.stage.over())
}

/// Takes an ended send off the list without a word — one the outbox will
/// make again.
pub fn forget(app: &AppHandle, id: &str) {
    share_dismiss(app.clone(), id.to_owned());
}

fn out_stage(app: &AppHandle, id: &str) -> Option<Stage> {
    app.state::<Share>()
        .outgoing
        .lock()
        .get(id)
        .map(|o| o.transfer.stage)
}

fn in_friend_name(app: &AppHandle, id: &str) -> String {
    app.state::<Share>()
        .incoming
        .lock()
        .get(id)
        .map(|i| i.transfer.friend_name.clone())
        .unwrap_or_else(|| "a friend".into())
}

fn cancel_flag(app: &AppHandle, id: &str) -> Arc<AtomicBool> {
    app.state::<Share>()
        .cancelled
        .lock()
        .entry(id.to_owned())
        .or_default()
        .clone()
}

fn fail(transfer: &mut Transfer, error: &str) {
    if !transfer.stage.over() {
        transfer.stage = Stage::Failed;
        transfer.error = Some(error.to_owned());
    }
}

/// The tracks that can be heard in the clip's mix, sorted by index, with the
/// mix renumbered `0..n` in that order — the slots `cut_tracks` writes and the
/// receiver stores. A track without a mix entry counts as 0 dB and unmuted;
/// with no mix at all everything stays.
fn audible_stems(
    mut stems: Vec<crate::model::ClipTrack>,
    mix: &[TrackMix],
) -> (Vec<crate::model::ClipTrack>, Vec<TrackMix>) {
    stems.sort_by_key(|track| track.index);
    if mix.is_empty() {
        return (stems, Vec::new());
    }
    let mut kept = Vec::new();
    let mut levels = Vec::new();
    for track in stems {
        let entry = mix.iter().find(|entry| entry.index == track.index);
        let (gain_db, muted) = entry
            .map(|entry| (entry.gain_db, entry.muted))
            .unwrap_or((0.0, false));
        if muted || !crate::stems::audible(gain_db) {
            continue;
        }
        levels.push(TrackMix {
            index: levels.len() as u32,
            gain_db,
            muted: false,
        });
        kept.push(track);
    }
    (kept, levels)
}

/// The offer to `friend` that still waits for their answer, if there is one.
/// Their side ignores a second offer from us meanwhile (`verdict`, the
/// backstop against a flood), so a second one would only end in "didn't
/// answer" — and that clip would be lost without a word.
/// What a new send to a friend does about one of ours they have not
/// answered yet.
#[derive(Debug)]
enum Before<'a> {
    /// Nothing unanswered: off it goes.
    Go,
    /// Wait until they answered this one.
    Wait(&'a Transfer),
    /// Call this offer from the outbox off and go: a live send does not wait
    /// behind it. A 1.0.2 friend drops a queued offer after a minute while
    /// this side holds it ten, and the outbox makes it again afterwards
    /// (`outbox::put_back`).
    Replace(String),
}

/// [`Before`] for a send to `friend`; `live`: a click on Send, not the outbox.
fn before_send<'a>(
    outgoing: impl IntoIterator<Item = &'a Transfer>,
    friend: &str,
    live: bool,
) -> Before<'a> {
    match unanswered(outgoing, friend) {
        None => Before::Go,
        Some(waiting) if live && waiting.queued => Before::Replace(waiting.id.clone()),
        Some(waiting) => Before::Wait(waiting),
    }
}

fn unanswered<'a>(
    outgoing: impl IntoIterator<Item = &'a Transfer>,
    friend: &str,
) -> Option<&'a Transfer> {
    outgoing
        .into_iter()
        .find(|t| t.friend_id == friend && matches!(t.stage, Stage::Preparing | Stage::Asking))
}

/// Whether a clip with `audio_streams` sound tracks in its file (`None`: could
/// not be read) goes as a copy. Clips from before the track store carry the
/// raw source tracks — microphone, Discord — next to the mix inside the MP4,
/// and muted tracks stay home: those go as a copy with the mix only.
fn sends_a_copy(audio_streams: Option<usize>) -> bool {
    audio_streams.is_none_or(|count| count > 1)
}

/// Where the copy of a clip to send lies — in the scratch folder startup
/// clears, should a crash leave it there.
fn copy_path(id: &str) -> PathBuf {
    crate::config::data_dir()
        .join("temp")
        .join(format!("share-{}.mp4", crate::muxer::sanitize(id)))
}

/// The file that goes to the friend, its size and its hash: the clip itself,
/// or — when it still carries its source tracks — a copy at `copy` with the
/// picture and the mix only, made the way a link's copy is. A copy that fails
/// stops the send: the file itself would take the tracks along.
fn file_to_send(
    source: &Path,
    copy: &Path,
    screenshot: bool,
    what: &str,
) -> Result<(PathBuf, u64, String), String> {
    let streams = (!screenshot).then(|| {
        crate::stems::tracks_in_file(source)
            .ok()
            .map(|tracks| tracks.len())
    });
    let path = match streams {
        Some(streams) if sends_a_copy(streams) => {
            if let Some(dir) = copy.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Err(err) = crate::links::faststart(source, copy, "copying a clip to send") {
                log::warn!("share: no copy of {} to send: {err}", source.display());
                let _ = std::fs::remove_file(copy);
                return Err(format!("Could not get the {what} ready to send."));
            }
            copy.to_path_buf()
        }
        _ => source.to_path_buf(),
    };
    let size = std::fs::metadata(&path)
        .map_err(|_| format!("The {what}'s file is missing."))?
        .len();
    let sha256 = hash_file(&path, u64::MAX)?;
    Ok((path, size, sha256))
}

/// Where an outgoing transfer's cut tracks lie.
fn cuts_dir(id: &str) -> PathBuf {
    std::env::temp_dir()
        .join("clippiboy-share")
        .join(crate::muxer::sanitize(id))
}

/// Whether an outgoing transfer in `stage` (`None`: not on the list) is done
/// with its cut tracks.
fn may_drop_cuts(stage: Option<Stage>) -> bool {
    stage.is_none_or(|stage| stage.over())
}

/// Removes the cut tracks of a transfer that has ended, in whatever way, and
/// the copy of the clip if one was sent.
fn drop_cuts(id: &str) {
    let _ = std::fs::remove_dir_all(cuts_dir(id));
    let _ = std::fs::remove_file(copy_path(id));
}

/// The part file of an incoming offer, in the folder the clip will go to.
/// Named after the offer, never after the clip: two offers of one name get
/// parts of their own, and a leftover cannot lend its length to another file.
fn part_path(dir: &Path, offer_id: &str) -> PathBuf {
    dir.join(format!(
        "{PART_PREFIX}{}.part",
        crate::muxer::sanitize(offer_id)
    ))
}

const PART_PREFIX: &str = ".clippiboy-";

/// Whether `name` is a part file of ours: `.clippiboy-<letters, digits, _>.part`.
fn is_part_name(name: &str) -> bool {
    name.strip_prefix(PART_PREFIX)
        .and_then(|rest| rest.strip_suffix(".part"))
        .is_some_and(|id| {
            !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
}

/// Removes our part files, last changed more than `older_than` ago, from the
/// clip folder and up to two levels below it (as deep as `filing` goes).
/// Folders starting with a dot are not entered. Returns how many went.
pub fn sweep_parts(clip_dir: &Path, older_than: Duration) -> usize {
    let before = std::time::SystemTime::now()
        .checked_sub(older_than)
        .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
    let mut removed = 0;
    let mut dirs = vec![(clip_dir.to_path_buf(), 0)];
    while let Some((dir, depth)) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_string();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if depth < 2 && !name.starts_with('.') {
                    dirs.push((path, depth + 1));
                }
            } else if kind.is_file()
                && is_part_name(&name)
                && std::fs::metadata(&path)
                    .and_then(|m| m.modified())
                    .is_ok_and(|at| at < before)
                && std::fs::remove_file(&path).is_ok()
            {
                removed += 1;
            }
        }
    }
    removed
}

/// The individual tracks cut to the clip, into the temp folder. Best effort:
/// whatever goes wrong, the clip still goes — only without its tracks.
fn cut_tracks(
    id: &str,
    stems: &[crate::model::ClipTrack],
    start_ms: u64,
    length_ms: u64,
) -> Vec<Cut> {
    let dir = cuts_dir(id);
    let cut = || -> Result<Vec<Cut>, String> {
        if stems.len() > MAX_TRACKS {
            return Err(format!("{} tracks", stems.len()));
        }
        std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
        let mut cuts = Vec::with_capacity(stems.len());
        let mut sorted: Vec<_> = stems.iter().collect();
        sorted.sort_by_key(|track| track.index);
        for (slot, track) in sorted.into_iter().enumerate() {
            let source = track
                .preview_path
                .as_deref()
                .ok_or("track without a file")?;
            let path = dir.join(format!("{slot}.m4a"));
            // Copying AAC cuts on a frame, some 20 ms — nothing an ear hears.
            let mut command = crate::muxer::ffmpeg();
            command.args(cut_track_args(
                Path::new(source),
                &path,
                start_ms,
                length_ms,
            ));
            crate::muxer::run(
                &mut command,
                "cutting a track to send",
                crate::child::MOVING,
            )?;
            let size = std::fs::metadata(&path)
                .map_err(|err| err.to_string())?
                .len();
            let sha256 = hash_file(&path, u64::MAX)?;
            cuts.push(Cut {
                label: track.label.clone(),
                path,
                size,
                sha256,
            });
        }
        Ok(cuts)
    };
    match cut() {
        Ok(cuts) => cuts,
        Err(err) => {
            log::info!("share: tracks not sent along: {err}");
            let _ = std::fs::remove_dir_all(&dir);
            Vec::new()
        }
    }
}

/// The ffmpeg line [`cut_tracks`] runs for one track. The track file is the
/// clip's own, but read as no more than one all the same.
fn cut_track_args(source: &Path, output: &Path, start_ms: u64, length_ms: u64) -> Vec<String> {
    let seconds = |ms: u64| format!("{:.3}", ms as f64 / 1000.0);
    let mut args: Vec<String> = ["-y", "-hide_banner", "-loglevel", "error"]
        .map(String::from)
        .to_vec();
    args.extend(crate::child::PROGRESS.map(String::from));
    args.extend(crate::muxer::clip_input().map(String::from));
    args.extend([
        "-ss".into(),
        seconds(start_ms),
        "-i".into(),
        source.to_string_lossy().into_owned(),
    ]);
    args.extend(["-t".into(), seconds(length_ms)]);
    args.extend(["-map", "0:a:0", "-c", "copy", "-movflags", "+faststart"].map(String::from));
    args.push(output.to_string_lossy().into_owned());
    args
}

/// SHA-256 of the first `limit` bytes, as hex.
fn hash_file(path: &Path, limit: u64) -> Result<String, String> {
    let file =
        std::fs::File::open(path).map_err(|err| format!("Could not read the file: {err}"))?;
    let mut reader = std::io::BufReader::with_capacity(CHUNK, file.take(limit));
    let mut hasher = Sha256::new();
    std::io::copy(&mut reader, &mut hasher)
        .map_err(|err| format!("Could not read the file: {err}"))?;
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// The part file, cut back to `offset` and positioned there.
///
/// Not `append`: on Windows that grants only FILE_APPEND_DATA, and cutting the
/// file then fails with "access denied" — which dropped every connection
/// before its first byte.
fn open_part(part: &Path, offset: u64) -> std::io::Result<std::fs::File> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(part)?;
    file.set_len(offset)?;
    file.seek(SeekFrom::Start(offset))?;
    Ok(file)
}

/// Runs one network await under a limit: a peer that goes quiet becomes an error,
/// which the retry loop treats like any lost connection (and checks Cancel first).
async fn within<T, E: std::fmt::Debug>(
    limit: Duration,
    what: &str,
    work: impl std::future::Future<Output = Result<T, E>>,
) -> Result<T, String> {
    match tokio::time::timeout(limit, work).await {
        Ok(done) => done.map_err(net),
        Err(_) => Err(format!("{what} timed out")),
    }
}

/// A network error with its cause — "connection lost" alone says nothing.
fn net(err: impl std::fmt::Debug) -> String {
    format!("{err:?}")
}

/// Only a plain name with a known ending — never a path from the other side.
fn safe_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').to_owned();
    let (stem, ext) = match cleaned.rsplit_once('.') {
        Some((stem, ext)) => (stem.to_owned(), ext.to_ascii_lowercase()),
        None => (cleaned.clone(), String::new()),
    };
    let ext = match ext.as_str() {
        "mp4" | "mkv" | "mov" | "webm" | "png" | "jpg" | "jpeg" => ext,
        _ => "mp4".into(),
    };
    let stem: String = stem.chars().take(120).collect();
    let stem = if stem.trim().is_empty() {
        "clip".to_owned()
    } else {
        stem
    };
    crate::filing::unreserved(&format!("{stem}.{ext}"))
}

fn megabytes(size: u64) -> String {
    let mb = size as f64 / 1_048_576.0;
    if mb < 10.0 {
        format!("{mb:.1} MB")
    } else {
        format!("{mb:.0} MB")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// App layer #1: a receiver that went away mid-transfer ends the send.
    #[test]
    fn a_send_whose_receiver_went_quiet_is_given_up() {
        assert!(given_up(Stage::Moving, 0, NO_REDIAL));
        assert!(
            !given_up(Stage::Moving, 0, NO_REDIAL - Duration::from_secs(1)),
            "they may still dial again"
        );
        assert!(
            !given_up(Stage::Moving, 1, NO_REDIAL * 2),
            "a connection is being served"
        );
        for stage in [Stage::Asking, Stage::Done, Stage::Failed, Stage::Cancelled] {
            assert!(!given_up(stage, 0, NO_REDIAL * 2), "{stage:?}");
        }
    }

    #[test]
    fn the_wait_for_the_hash_grows_with_the_file() {
        assert_eq!(hash_wait(0), Duration::from_secs(120));
        assert_eq!(hash_wait(100 * 1024 * 1024), Duration::from_secs(125));
        assert!(hash_wait(10 * 1024 * 1024 * 1024) >= Duration::from_secs(600));
    }
    use crate::model::ClipTrack;

    #[test]
    fn a_track_is_cut_from_a_file_read_only_as_a_clip() {
        let args = cut_track_args(Path::new("t/0.m4a"), Path::new("cuts/0.m4a"), 4_000, 12_500);
        let input = args.iter().position(|a| a == "-i").unwrap();
        assert_eq!(
            args[input - 6..input - 2],
            crate::muxer::clip_input(),
            "{args:?}"
        );
        assert_eq!(
            args[input - 2..input + 4],
            ["-ss", "4.000", "-i", "t/0.m4a", "-t", "12.500"]
        );
        assert!(
            args.windows(3).any(|w| w == crate::child::PROGRESS),
            "{args:?}"
        );
        assert_eq!(args.last().map(String::as_str), Some("cuts/0.m4a"));
    }

    #[test]
    fn a_peer_that_goes_quiet_is_given_up_on() {
        let quiet = std::future::pending::<Result<(), String>>();
        let outcome =
            tauri::async_runtime::block_on(within(Duration::from_millis(50), "reading", quiet));
        assert_eq!(outcome, Err("reading timed out".to_string()));
    }

    fn stem(index: u32, label: &str) -> ClipTrack {
        ClipTrack {
            index,
            label: label.into(),
            channels: 2,
            preview_path: Some(format!("{index}.m4a")),
        }
    }
    fn level(index: u32, gain_db: f32, muted: bool) -> TrackMix {
        TrackMix {
            index,
            gain_db,
            muted,
        }
    }

    /// A friend's first offer under a new id.
    const FRESH: Known = Known {
        lists_loaded: true,
        friend: true,
        id_taken: false,
        asking_already: false,
    };
    const NO_PENDING: (u64, u64) = (0, 0);

    #[test]
    fn an_offer_from_someone_not_on_the_list_or_under_a_used_id_gets_no_answer() {
        let config = FriendsConfig::default();
        assert_eq!(
            verdict(
                &config,
                "f",
                Known {
                    friend: false,
                    ..FRESH
                },
                true
            ),
            Verdict::Ignore
        );
        assert_eq!(
            verdict(
                &config,
                "f",
                Known {
                    id_taken: true,
                    ..FRESH
                },
                true
            ),
            Verdict::Ignore
        );
        // Not even the quiet no a busy user gives: that would answer about the
        // offer whose id it took.
        let busy = FriendsConfig {
            busy: true,
            ..Default::default()
        };
        assert_eq!(
            verdict(
                &busy,
                "f",
                Known {
                    id_taken: true,
                    ..FRESH
                },
                true
            ),
            Verdict::Ignore
        );
        assert_eq!(verdict(&config, "f", FRESH, true), Verdict::Ask);
    }

    #[test]
    fn an_invisible_user_neither_asks_nor_answers() {
        let config = FriendsConfig {
            invisible: true,
            busy: true,
            ..Default::default()
        };
        assert_eq!(verdict(&config, "f", FRESH, true), Verdict::Ignore);
    }

    /// Before the lists were ever loaded nobody is a friend yet: the offer
    /// waits for them instead of going unanswered — unless the user is
    /// invisible, which no list changes.
    #[test]
    fn an_offer_before_the_lists_were_loaded_is_held() {
        let unloaded = Known {
            lists_loaded: false,
            friend: false,
            ..FRESH
        };
        assert_eq!(
            verdict(&FriendsConfig::default(), "f", unloaded, true),
            Verdict::Hold
        );
        assert_eq!(
            verdict(
                &FriendsConfig {
                    busy: true,
                    ..Default::default()
                },
                "f",
                unloaded,
                true
            ),
            Verdict::Hold
        );
        let invisible = FriendsConfig {
            invisible: true,
            ..Default::default()
        };
        assert_eq!(verdict(&invisible, "f", unloaded, true), Verdict::Ignore);
    }

    /// A held offer lasts as long as the sender waits for an answer, counted
    /// from when it came; the same offer is held once, and the oldest makes
    /// room.
    #[test]
    fn a_held_offer_runs_out_with_the_offer() {
        let start = std::time::Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let live = ANSWER_WITHIN;
        assert_eq!(open_for(at(0), at(0), live), Some(ANSWER_WITHIN));
        assert_eq!(open_for(at(0), at(45), live), Some(Duration::from_secs(15)));
        assert_eq!(open_for(at(0), at(60), live), None);
        assert_eq!(open_for(at(0), at(600), live), None);
        // The page counts down to when it runs out, counted from when it came.
        assert_eq!(deadline_ms(1_000_000, at(0), at(0), live), 1_060_000);
        assert_eq!(deadline_ms(1_000_000, at(0), at(45), live), 1_015_000);
        assert_eq!(deadline_ms(1_000_000, at(0), at(90), live), 1_000_000);

        let held_at = |id: &str, s: u64| Held {
            from: "f".into(),
            id: id.into(),
            arrived: at(s),
            window: live,
            offer: (),
        };
        let mut held = Vec::new();
        assert!(hold(&mut held, held_at("a", 0), at(0)));
        assert!(
            !hold(&mut held, held_at("a", 1), at(1)),
            "the same offer twice"
        );
        assert!(hold(&mut held, held_at("b", 30), at(30)));
        assert!(hold(&mut held, held_at("c", 70), at(70)));
        let ids: Vec<&str> = held.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(ids, ["b", "c"], "a ran out");
        for n in 0..MAX_HELD - 1 {
            hold(&mut held, held_at(&format!("n{n}"), 71), at(71));
        }
        assert_eq!(held.len(), MAX_HELD);
        assert_eq!(held[0].id, "c", "b made room first");
    }

    /// An offer from the outbox comes when it comes — maybe mid-match — so
    /// it waits ten minutes; one sent by hand just now waits one.
    #[test]
    fn a_queued_offer_stays_open_ten_minutes() {
        assert_eq!(answer_within(false), Duration::from_secs(60));
        assert_eq!(answer_within(true), Duration::from_secs(600));
        let start = std::time::Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let queued = answer_within(true);
        assert_eq!(
            open_for(at(0), at(90), queued),
            Some(Duration::from_secs(510))
        );
        assert_eq!(open_for(at(0), at(600), queued), None);
        assert_eq!(deadline_ms(0, at(0), at(0), queued), 600_000);
    }

    /// The flag on the wire: sent by the outbox, read by a 1.1 receiver, and
    /// skipped by a 1.0.2 one, which keeps its minute.
    #[test]
    fn a_queued_offer_says_so_and_an_older_app_reads_past_it() {
        let addr = EndpointAddr::new(SecretKey::from_bytes(&[5; 32]).public());
        let offer = Signal::ShareOffer {
            id: "q1".into(),
            size: 5,
            sha256: "0".repeat(64),
            secret: "s".into(),
            addr: addr.clone(),
            meta: test_meta(),
            stable: true,
            queued: true,
        };
        let text = serde_json::to_string(&offer).unwrap();
        assert!(text.contains(r#""queued":true"#), "{text}");
        match serde_json::from_str::<Signal>(&text).unwrap() {
            Signal::ShareOffer { queued, .. } => assert!(queued),
            _ => panic!("wrong kind"),
        }
        match serde_json::from_str::<OldSignal>(&text).unwrap() {
            OldSignal::ShareOffer { id, .. } => assert_eq!(id, "q1"),
            other => panic!("wrong kind: {other:?}"),
        }
    }

    /// A reaction on the wire: its own kind, the offer it is about, the
    /// emoji or none for taken back — and a kind an older app cannot read,
    /// so `handle_relay` there drops it as unknown, like any later kind.
    #[test]
    fn a_reaction_goes_as_a_kind_of_its_own() {
        let reaction = Signal::ClipReaction {
            id: "m1".into(),
            offer: "o1".into(),
            emoji: Some("😂".into()),
        };
        let text = serde_json::to_string(&reaction).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["kind"], "clipReaction");
        assert_eq!(json["id"], "m1");
        assert_eq!(json["offer"], "o1");
        assert_eq!(json["emoji"], "😂");
        match serde_json::from_str::<Signal>(&text).unwrap() {
            Signal::ClipReaction { id, offer, emoji } => {
                assert_eq!((id.as_str(), offer.as_str()), ("m1", "o1"));
                assert_eq!(emoji.as_deref(), Some("😂"));
            }
            _ => panic!("wrong kind"),
        }
        // Taken back: no emoji, written or left out.
        let back = serde_json::to_value(Signal::ClipReaction {
            id: "m2".into(),
            offer: "o1".into(),
            emoji: None,
        })
        .unwrap();
        assert!(back["emoji"].is_null());
        match serde_json::from_str::<Signal>(r#"{"kind":"clipReaction","id":"m3","offer":"o1"}"#)
            .unwrap()
        {
            Signal::ClipReaction { emoji, .. } => assert_eq!(emoji, None),
            _ => panic!("wrong kind"),
        }
        // The server takes `id` as the reference of a failed relay.
        assert!(json.get("id").is_some());
        // 1.0.2 and before: not a kind they know — skipped, nothing else.
        assert!(serde_json::from_str::<OldSignal>(&text).is_err());
    }

    /// The yes without asking: only with the setting on, only for an offer
    /// "Who can send me clips" lets through, at most 2 GiB, with room for it
    /// and its tracks — and only from a friend whose clip was taken by hand
    /// once before.
    #[test]
    fn a_clip_is_taken_without_asking_only_when_everything_fits() {
        let on = FriendsConfig {
            accepted_from: vec!["f".into(), "fav".into(), "other".into()],
            ..FriendsConfig::default()
        };
        assert!(on.auto_accept, "on by default");
        let small = 300 << 20;
        assert!(auto_accept(&on, "f", &Verdict::Ask, small, &Room::Fits));
        assert!(auto_accept(
            &on,
            "f",
            &Verdict::Ask,
            AUTO_MAX_BYTES,
            &Room::Fits
        ));
        assert!(!auto_accept(
            &on,
            "f",
            &Verdict::Ask,
            AUTO_MAX_BYTES + 1,
            &Room::Fits
        ));
        assert!(!auto_accept(&on, "f", &Verdict::Ask, small, &Room::None));
        assert!(
            !auto_accept(&on, "f", &Verdict::Ask, small, &Room::WithoutTracks),
            "losing the tracks is the user's call"
        );
        for verdict in [Verdict::Decline, Verdict::Ignore, Verdict::Hold] {
            assert!(
                !auto_accept(&on, "f", &verdict, small, &Room::Fits),
                "{verdict:?}"
            );
        }
        let off = FriendsConfig {
            auto_accept: false,
            ..on.clone()
        };
        assert!(!auto_accept(&off, "f", &Verdict::Ask, small, &Room::Fits));
        // Who may send decides first: Favorites keeps out everyone else.
        let favorites = FriendsConfig {
            accept_clips: AcceptClips::Favorites,
            favorites: vec!["fav".into()],
            ..on.clone()
        };
        let asked = |from: &str| verdict(&favorites, from, FRESH, true);
        assert!(auto_accept(
            &favorites,
            "fav",
            &asked("fav"),
            small,
            &Room::Fits
        ));
        assert!(!auto_accept(
            &favorites,
            "other",
            &asked("other"),
            small,
            &Room::Fits
        ));
    }

    /// A live send to a friend never waits behind an offer from the outbox:
    /// a 1.0.2 friend drops that one after a minute while this side would
    /// hold it ten. Behind a live one it does wait, and the outbox behind
    /// anything.
    #[test]
    fn a_live_send_replaces_a_waiting_offer_from_the_outbox() {
        let asking = |id: &str, queued: bool| Transfer {
            id: id.into(),
            direction: Direction::Out,
            friend_id: "f".into(),
            friend_name: "Luca".into(),
            name: "clip".into(),
            size: 1,
            moved: 0,
            stage: Stage::Asking,
            error: None,
            clip_id: Some("c".into()),
            game: None,
            duration_ms: 0,
            screenshot: false,
            recording: false,
            unconfirmed: false,
            refusal: None,
            expires_at: None,
            queued,
        };
        let queued = [asking("q", true)];
        assert!(matches!(before_send(&queued, "f", true), Before::Replace(id) if id == "q"));
        assert!(matches!(before_send(&queued, "f", false), Before::Wait(t) if t.id == "q"));
        assert!(matches!(before_send(&queued, "g", true), Before::Go));
        let live = [asking("l", false)];
        assert!(matches!(before_send(&live, "f", true), Before::Wait(t) if t.id == "l"));
        let over = [Transfer {
            stage: Stage::Done,
            ..asking("d", true)
        }];
        assert!(matches!(before_send(&over, "f", true), Before::Go));
    }

    /// A friend's first clip always asks — one made through a group link
    /// posted in a public Discord included. Once the user took one of theirs
    /// by hand, the next come by themselves.
    #[test]
    fn a_friends_first_clip_asks() {
        let mut friends = FriendsConfig::default();
        assert!(friends.accepted_from.is_empty());
        let small = 300 << 20;
        assert!(!auto_accept(
            &friends,
            "new",
            &Verdict::Ask,
            small,
            &Room::Fits
        ));
        assert!(note_accepted_by_hand(&mut friends, "new"));
        assert!(!note_accepted_by_hand(&mut friends, "new"), "noted once");
        assert_eq!(friends.accepted_from, ["new"]);
        assert!(auto_accept(
            &friends,
            "new",
            &Verdict::Ask,
            small,
            &Room::Fits
        ));
        assert!(!auto_accept(
            &friends,
            "other",
            &Verdict::Ask,
            small,
            &Room::Fits
        ));
    }

    #[test]
    fn a_second_offer_from_the_same_friend_waits_for_the_first() {
        assert_eq!(
            verdict(
                &FriendsConfig::default(),
                "f",
                Known {
                    asking_already: true,
                    ..FRESH
                },
                true
            ),
            Verdict::Ignore
        );
    }

    fn outgoing(friend: &str, stage: Stage) -> Transfer {
        Transfer {
            id: format!("{friend}-{stage:?}"),
            direction: Direction::Out,
            friend_id: friend.into(),
            friend_name: friend.into(),
            name: "clip".into(),
            size: 1,
            moved: 0,
            stage,
            error: None,
            clip_id: None,
            game: None,
            duration_ms: 0,
            screenshot: false,
            recording: false,
            unconfirmed: false,
            refusal: None,
            expires_at: None,
            queued: false,
        }
    }

    /// App layer #2: deleting a clip reaches every send of it still open.
    #[test]
    fn a_deleted_clip_calls_off_its_open_sends_only() {
        let entry = |stage: Stage, clip: &str| Outgoing {
            transfer: Transfer {
                clip_id: Some(clip.into()),
                ..outgoing("f", stage)
            },
            path: PathBuf::new(),
            size: 1,
            secret: String::new(),
            tracks: Vec::new(),
            answered: None,
            reached: None,
            serving: 0,
            quiet_since: std::time::Instant::now(),
            all_out: false,
        };
        let mut all = HashMap::new();
        all.insert("asking".to_string(), entry(Stage::Asking, "a"));
        all.insert("moving".to_string(), entry(Stage::Moving, "a"));
        all.insert("preparing".to_string(), entry(Stage::Preparing, "a"));
        all.insert("done".to_string(), entry(Stage::Done, "a"));
        all.insert("other".to_string(), entry(Stage::Moving, "b"));
        let mut ids = sends_of(&all, "a");
        ids.sort();
        assert_eq!(ids, ["asking", "moving", "preparing"]);
        assert!(sends_of(&all, "c").is_empty());
    }

    /// The endpoint goes once nothing has been open for [`CLOSE_IDLE`];
    /// anything open in between starts the wait over.
    #[test]
    fn the_connection_closes_only_after_two_idle_minutes() {
        let start = std::time::Instant::now();
        let at = |secs: u64| start + Duration::from_secs(secs);
        let mut since = None;
        assert!(!idle_long_enough(true, &mut since, start));
        assert!(!idle_long_enough(false, &mut since, at(0)));
        assert!(!idle_long_enough(false, &mut since, at(119)));
        assert!(
            !idle_long_enough(true, &mut since, at(120)),
            "something open starts it over"
        );
        assert!(!idle_long_enough(false, &mut since, at(121)));
        assert!(!idle_long_enough(false, &mut since, at(240)));
        assert!(idle_long_enough(false, &mut since, at(241)));
    }

    /// A send whose receiver dropped out stays Moving until [`NO_REDIAL`]
    /// gives it up: the connection stays for the redial that resumes it.
    #[test]
    fn a_send_waiting_for_a_redial_keeps_the_connection() {
        let share = Share::default();
        assert!(!any_open(&share));
        let send = |stage: Stage| Outgoing {
            transfer: outgoing("f", stage),
            path: PathBuf::new(),
            size: 1,
            secret: String::new(),
            tracks: Vec::new(),
            answered: None,
            reached: None,
            serving: 0,
            quiet_since: std::time::Instant::now(),
            all_out: false,
        };
        share
            .outgoing
            .lock()
            .insert("o".into(), send(Stage::Moving));
        assert!(any_open(&share), "waiting for the redial");
        share
            .outgoing
            .lock()
            .insert("o".into(), send(Stage::Failed));
        assert!(!any_open(&share), "given up");
        let addr = EndpointAddr::new(SecretKey::from_bytes(&[5; 32]).public());
        share.incoming.lock().insert(
            "i".into(),
            Incoming {
                transfer: Transfer {
                    direction: Direction::In,
                    ..outgoing("f", Stage::Asking)
                },
                size: 1,
                sha256: String::new(),
                secret: String::new(),
                addr,
                meta: test_meta(),
                stable: true,
            },
        );
        assert!(any_open(&share), "an offer waiting for an answer");
    }

    /// A receiver gone quiet: before the clip's last byte the send failed;
    /// after it only their "k" is missing, and the send ends as sent but
    /// unconfirmed, without telling them to stop.
    #[test]
    fn a_quiet_receiver_after_the_last_byte_leaves_the_send_unconfirmed() {
        let mut cut_short = Transfer {
            size: 10,
            moved: 4,
            ..outgoing("f", Stage::Moving)
        };
        assert!(end_quiet(&mut cut_short, false), "they are told to stop");
        assert_eq!(cut_short.stage, Stage::Failed);
        assert_eq!(
            cut_short.error.as_deref(),
            Some("They stopped receiving it.")
        );
        assert!(!cut_short.unconfirmed);

        let mut all_out = Transfer {
            size: 10,
            moved: 9,
            ..outgoing("f", Stage::Moving)
        };
        assert!(!end_quiet(&mut all_out, true), "they are left to finish");
        assert_eq!(all_out.stage, Stage::Done);
        assert!(all_out.unconfirmed);
        assert_eq!(all_out.error, None);
        assert_eq!(all_out.moved, 10);
    }

    #[test]
    fn only_the_device_their_yes_named_may_fetch() {
        let named = SecretKey::from_bytes(&[3; 32]).public();
        let other = SecretKey::from_bytes(&[4; 32]).public();
        assert!(named_device(Some(&named.to_string()), named));
        assert!(!named_device(Some(&named.to_string()), other));
        assert!(
            named_device(None, other),
            "no yes yet, or one that named none: the secret decides"
        );
        assert!(named_device(Some("no key"), other));
    }

    /// The relays an offer names are dialled: only the ones this app uses
    /// itself stay, its direct addresses stay too.
    #[test]
    fn an_offer_keeps_only_our_relays() {
        let ours = iroh::endpoint::default_relay_mode().relay_map();
        let n0 = ours.urls::<Vec<_>>().first().cloned().expect("n0 relays");
        let theirs: iroh::RelayUrl = "https://relay.example.com".parse().unwrap();
        let direct: std::net::SocketAddr = "203.0.113.5:4433".parse().unwrap();
        let addr = EndpointAddr::new(SecretKey::from_bytes(&[6; 32]).public())
            .with_relay_url(n0.clone())
            .with_relay_url(theirs)
            .with_ip_addr(direct);
        // As it comes: through the friends server, as JSON.
        let addr: EndpointAddr =
            serde_json::from_value(serde_json::to_value(&addr).unwrap()).unwrap();
        let kept = our_relays_only(addr, &ours);
        assert_eq!(kept.relay_urls().collect::<Vec<_>>(), [&n0]);
        assert_eq!(kept.ip_addrs().collect::<Vec<_>>(), [&direct]);
    }

    /// Their side ignores a second offer while the first still asks — so this
    /// side does not make one: it would only end in "didn't answer".
    #[test]
    fn a_second_clip_waits_until_the_friend_answered_the_first() {
        for stage in [Stage::Preparing, Stage::Asking] {
            assert!(
                unanswered([&outgoing("f", stage)], "f").is_some(),
                "{stage:?}"
            );
        }
        for stage in [
            Stage::Moving,
            Stage::Done,
            Stage::Declined,
            Stage::Expired,
            Stage::Cancelled,
            Stage::Failed,
        ] {
            assert!(
                unanswered([&outgoing("f", stage)], "f").is_none(),
                "{stage:?}"
            );
        }
        assert!(unanswered([&outgoing("g", Stage::Asking)], "f").is_none());
        assert!(unanswered([], "f").is_none());
    }

    /// An old clip still carries its raw source tracks (microphone, Discord)
    /// next to the mix; those must not reach a friend inside the file.
    #[test]
    fn a_clip_with_its_source_tracks_inside_goes_as_a_copy() {
        assert!(!sends_a_copy(Some(0)));
        assert!(!sends_a_copy(Some(1)));
        assert!(sends_a_copy(Some(2)));
        assert!(sends_a_copy(Some(5)));
        // Unreadable: no way to tell what is inside, so not the file itself.
        assert!(sends_a_copy(None));
    }

    /// Where startup clears whatever a crash left, one file per transfer.
    #[test]
    fn the_copy_to_send_lies_in_the_scratch_folder() {
        let copy = copy_path("abc");
        assert!(
            copy.starts_with(crate::config::data_dir().join("temp")),
            "{}",
            copy.display()
        );
        assert_ne!(copy, copy_path("abd"));
        assert!(copy_path("../x").starts_with(crate::config::data_dir().join("temp")));
    }

    #[test]
    fn busy_or_unwelcome_is_a_quiet_no() {
        let favorites = FriendsConfig {
            accept_clips: AcceptClips::Favorites,
            favorites: vec!["g".into()],
            ..Default::default()
        };
        assert_eq!(
            verdict(
                &FriendsConfig {
                    busy: true,
                    ..Default::default()
                },
                "f",
                FRESH,
                true
            ),
            Verdict::Decline
        );
        assert_eq!(
            verdict(
                &FriendsConfig {
                    accept_clips: AcceptClips::Off,
                    ..Default::default()
                },
                "f",
                FRESH,
                true
            ),
            Verdict::Decline
        );
        assert_eq!(verdict(&favorites, "f", FRESH, true), Verdict::Decline);
        assert_eq!(verdict(&favorites, "g", FRESH, true), Verdict::Ask);
        assert_eq!(
            verdict(&FriendsConfig::default(), "f", FRESH, false),
            Verdict::Decline
        );
    }

    #[test]
    fn muted_and_silent_tracks_stay_home() {
        let stems = vec![
            stem(0, "Game"),
            stem(1, "Mic"),
            stem(2, "Discord"),
            stem(3, "Music"),
        ];
        let mix = [
            level(0, 0.0, false),
            level(1, -3.0, true),
            level(2, -60.0, false),
            level(3, 4.0, false),
        ];
        let (kept, mix) = audible_stems(stems, &mix);
        assert_eq!(
            kept.iter().map(|t| t.label.as_str()).collect::<Vec<_>>(),
            ["Game", "Music"]
        );
        assert_eq!(mix, [level(0, 0.0, false), level(1, 4.0, false)]);
    }

    #[test]
    fn without_a_mix_every_track_goes() {
        let (kept, mix) = audible_stems(vec![stem(1, "Mic"), stem(0, "Game")], &[]);
        assert_eq!(kept.iter().map(|t| t.index).collect::<Vec<_>>(), [0, 1]);
        assert!(mix.is_empty());
    }

    #[test]
    fn a_clip_with_every_track_muted_goes_without_tracks() {
        let (kept, mix) = audible_stems(vec![stem(0, "Game")], &[level(0, 0.0, true)]);
        assert!(kept.is_empty() && mix.is_empty());
    }

    #[test]
    fn room_is_checked_for_the_clip_and_its_tracks_together_on_one_drive() {
        const GB: u64 = 1 << 30;
        // Without tracks the app data drive does not matter.
        assert_eq!(
            room(3 << 20, 0, Some(10 * GB), Some(0), false, NO_PENDING),
            Room::Fits
        );
        // Only the app data drive is short: the clip comes alone.
        assert_eq!(
            room(GB, GB, Some(10 * GB), Some(GB / 2), false, NO_PENDING),
            Room::WithoutTracks
        );
        // Both on C:, 11 GB free, 10 GB clip and 6 GB tracks: each alone fits,
        // together they do not.
        assert_eq!(
            room(
                10 * GB,
                6 * GB,
                Some(11 * GB),
                Some(11 * GB),
                true,
                NO_PENDING
            ),
            Room::WithoutTracks
        );
        assert_eq!(
            room(
                10 * GB,
                6 * GB,
                Some(11 * GB),
                Some(11 * GB),
                false,
                NO_PENDING
            ),
            Room::Fits
        );
        assert_eq!(
            room(10 * GB, 0, Some(10 * GB), None, false, NO_PENDING),
            Room::None,
            "the margin counts"
        );
        assert_eq!(
            room(10 * GB, 6 * GB, None, None, true, NO_PENDING),
            Room::Fits,
            "unknown counts as room"
        );
    }

    #[test]
    fn offers_on_their_way_count_against_the_free_space() {
        const GB: u64 = 1 << 30;
        // 10 GB free, two 6 GB clips: the first fits, the second does not
        // while the first still has all of its bytes to come.
        assert_eq!(
            room(6 * GB, 0, Some(10 * GB), None, false, NO_PENDING),
            Room::Fits
        );
        assert_eq!(
            room(6 * GB, 0, Some(10 * GB), None, false, (6 * GB, 0)),
            Room::None
        );
        // What has arrived is gone from the free space already and is not
        // counted twice: 5 of the first 6 GB in, 5 GB free, a 3 GB clip fits.
        let left = still_to_come(6 * GB, 6 * GB, 5 * GB);
        assert_eq!(left, (GB, 0));
        assert_eq!(room(3 * GB, 0, Some(5 * GB), None, false, left), Room::Fits);
        assert_eq!(
            room(3 * GB, 0, Some(5 * GB), None, false, (6 * GB, 0)),
            Room::None
        );
        // Their tracks weigh on the clip drive only when it is the data drive too.
        assert_eq!(
            room(GB, GB, Some(3 * GB), Some(3 * GB), true, (0, 2 * GB)),
            Room::None
        );
        assert_eq!(
            room(GB, GB, Some(3 * GB), Some(3 * GB), false, (0, 2 * GB)),
            Room::WithoutTracks
        );
        assert_eq!(
            room(GB, GB, Some(3 * GB), Some(5 * GB), false, (0, 2 * GB)),
            Room::Fits
        );
        assert_eq!(
            room(GB, 0, None, None, true, (u64::MAX, u64::MAX)),
            Room::Fits,
            "unknown still counts as room"
        );
    }

    #[test]
    fn what_is_still_to_come_counts_the_tracks_first() {
        // 100 bytes of clip, 30 of tracks.
        assert_eq!(still_to_come(100, 130, 0), (100, 30));
        assert_eq!(still_to_come(100, 130, 20), (100, 10));
        assert_eq!(still_to_come(100, 130, 50), (80, 0));
        assert_eq!(still_to_come(100, 130, 130), (0, 0));
        // A clip received without its tracks: the size shown is the clip's.
        assert_eq!(still_to_come(100, 100, 40), (60, 0));
        // Numbers that cannot be right do not wrap round.
        assert_eq!(still_to_come(100, 50, u64::MAX), (0, 0));
    }

    #[test]
    fn a_long_recording_may_be_offered_but_no_size_that_cannot_be_right() {
        let track = |size| TrackOffer {
            label: "Game".into(),
            size,
            sha256: "0".repeat(64),
        };
        // Some two and a half hours at 100 Mbit/s, with two tracks.
        let long = 100 << 30;
        assert_eq!(
            offer_total(long, &[track(300 << 20), track(300 << 20)]),
            Some(long + (600 << 20))
        );
        assert_eq!(offer_total(u64::MAX, &[]), None);
        assert_eq!(offer_total(1 << 20, &[track(MAX_TRACK_BYTES + 1)]), None);
        assert!(offer_total(MAX_OFFER_BYTES, &vec![track(MAX_TRACK_BYTES); MAX_TRACKS]).is_some());
        // The sum wraps round: refused, not counted as the clip's own size.
        let wrapping = [track(u64::MAX - (1 << 20)), track(2 << 20)];
        assert_eq!(offer_total(1 << 20, &wrapping), None);
    }

    #[test]
    fn file_names_from_a_friend_stay_names() {
        assert_eq!(safe_file_name("..\\..\\Windows\\evil.exe"), "evil.mp4");
        assert_eq!(safe_file_name("Ace on Bind.MP4"), "Ace on Bind.mp4");
        assert_eq!(safe_file_name("shot.png"), "shot.png");
        assert_eq!(safe_file_name("..."), "clip.mp4");
        assert_eq!(safe_file_name("a:b?.mkv"), "a_b_.mkv");
    }

    #[test]
    fn signals_round_trip() {
        let text = r#"{"kind":"shareAnswer","id":"o1","accept":true}"#;
        match serde_json::from_str::<Signal>(text).unwrap() {
            Signal::ShareAnswer {
                id,
                accept,
                node,
                refusal,
            } => {
                assert!(id == "o1" && accept && node.is_none() && refusal.is_none())
            }
            _ => panic!("wrong kind"),
        }
        let cancel = serde_json::to_value(Signal::ShareCancel { id: "x".into() }).unwrap();
        assert_eq!(cancel["kind"], "shareCancel");
    }

    /// The handshake as 1.0.0 has it, to check both directions against.
    #[derive(Debug, Deserialize, Serialize)]
    #[serde(tag = "kind", rename_all = "camelCase")]
    #[allow(clippy::large_enum_variant, clippy::enum_variant_names)]
    enum OldSignal {
        #[serde(rename_all = "camelCase")]
        ShareOffer {
            id: String,
            size: u64,
            sha256: String,
            secret: String,
            addr: EndpointAddr,
            meta: Meta,
        },
        #[serde(rename_all = "camelCase")]
        ShareAnswer { id: String, accept: bool },
        #[serde(rename_all = "camelCase")]
        ShareCancel { id: String },
    }

    fn test_meta() -> Meta {
        Meta {
            file_name: "clip.mp4".into(),
            title: None,
            game: None,
            duration_ms: 1000,
            width: 1920,
            height: 1080,
            screenshot: false,
            recording: false,
            tracks: Vec::new(),
            mix: Vec::new(),
        }
    }

    #[test]
    fn a_1_0_0_app_reads_the_new_handshake() {
        let key = SecretKey::from_bytes(&[7; 32]);
        let addr = EndpointAddr::new(key.public());
        let node = key.public().to_string();
        let offer = Signal::ShareOffer {
            id: "o1".into(),
            size: 5,
            sha256: "0".repeat(64),
            secret: "s".into(),
            addr: addr.clone(),
            meta: test_meta(),
            stable: true,
            queued: false,
        };
        let text = serde_json::to_string(&offer).unwrap();
        assert!(text.contains(r#""stable":true"#));
        assert!(
            !text.contains("queued"),
            "a live offer is what it always was"
        );
        match serde_json::from_str::<OldSignal>(&text).unwrap() {
            OldSignal::ShareOffer {
                id, addr: old_addr, ..
            } => assert!(id == "o1" && old_addr == addr),
            other => panic!("wrong kind: {other:?}"),
        }
        let answer = Signal::ShareAnswer {
            id: "o1".into(),
            accept: true,
            node: Some(node.clone()),
            refusal: None,
        };
        let text = serde_json::to_string(&answer).unwrap();
        assert!(text.contains(&format!(r#""node":"{node}""#)));
        match serde_json::from_str::<OldSignal>(&text).unwrap() {
            OldSignal::ShareAnswer { id, accept } => assert!(id == "o1" && accept),
            other => panic!("wrong kind: {other:?}"),
        }
        // A no names no device, and leaves the field out. Whose no it was
        // goes along, and an app before 1.0.2 reads past it.
        let no = serde_json::to_string(&Signal::ShareAnswer {
            id: "o1".into(),
            accept: false,
            node: None,
            refusal: Some(Refusal::Auto.wire()),
        })
        .unwrap();
        assert!(!no.contains("node"));
        assert!(no.contains(r#""refusal":"auto""#));
        match serde_json::from_str::<OldSignal>(&no).unwrap() {
            OldSignal::ShareAnswer { id, accept } => assert!(id == "o1" && !accept),
            other => panic!("wrong kind: {other:?}"),
        }
        // A yes says nothing of it.
        assert!(!text.contains("refusal"));
    }

    #[test]
    fn a_no_says_whose_it_was_and_an_unknown_word_costs_nothing() {
        let read = |text: &str| match serde_json::from_str::<Signal>(text) {
            Ok(Signal::ShareAnswer {
                accept: false,
                refusal,
                ..
            }) => Refusal::from_wire(refusal.as_deref()),
            other => panic!("not a no: {other:?}"),
        };
        let no = |word: &str| {
            format!(r#"{{"kind":"shareAnswer","id":"o","accept":false,"refusal":"{word}"}}"#)
        };
        assert_eq!(read(&no("auto")), Some(Refusal::Auto));
        assert_eq!(read(&no("manual")), Some(Refusal::Manual));
        // From a later app: still a no, only not whose.
        assert_eq!(read(&no("vacation")), None);
        // From an app before 1.0.2.
        assert_eq!(
            read(r#"{"kind":"shareAnswer","id":"o","accept":false}"#),
            None
        );
        // The page reads it as a word.
        let mut transfer = outgoing("f", Stage::Declined);
        transfer.refusal = Some(Refusal::Auto);
        assert_eq!(serde_json::to_value(&transfer).unwrap()["refusal"], "auto");
        transfer.refusal = None;
        assert!(serde_json::to_value(&transfer).unwrap()["refusal"].is_null());
    }

    #[test]
    fn a_send_that_did_not_get_there_tells_the_sender() {
        let mut t = outgoing("Marvin", Stage::Declined);
        t.name = "Ace on Bind".into();
        t.refusal = Some(Refusal::Manual);
        assert_eq!(
            missed_banner(&t, "Alt+C"),
            Some(("Marvin said no".into(), Some("Ace on Bind".into())))
        );
        // Their app's no, or one that does not say whose, is no one's.
        t.refusal = Some(Refusal::Auto);
        t.screenshot = true;
        assert_eq!(
            missed_banner(&t, "Alt+C").unwrap().0,
            "Marvin isn't taking screenshots right now"
        );
        t.refusal = None;
        assert_eq!(
            missed_banner(&t, "").unwrap().0,
            "Marvin isn't taking screenshots right now"
        );

        let t = outgoing("Marvin", Stage::Expired);
        assert_eq!(
            missed_banner(&t, "Alt+C"),
            Some(("Marvin didn't answer".into(), Some("Alt+C to retry".into())))
        );
        // Unbound, the console is not named.
        assert_eq!(
            missed_banner(&t, ""),
            Some(("Marvin didn't answer".into(), None))
        );

        let mut t = outgoing("Marvin", Stage::Failed);
        t.error = Some("They went offline.".into());
        assert_eq!(
            missed_banner(&t, "Alt+C"),
            Some((
                "Marvin didn't get your clip".into(),
                Some("They went offline · Alt+C to retry".into())
            ))
        );
        assert_eq!(
            missed_banner(&t, "").unwrap().1.as_deref(),
            Some("They went offline")
        );

        // What arrived, or is still on its way, is no miss.
        for stage in [
            Stage::Preparing,
            Stage::Asking,
            Stage::Moving,
            Stage::Done,
            Stage::Cancelled,
        ] {
            assert_eq!(missed_banner(&outgoing("Marvin", stage), "Alt+C"), None);
        }
    }

    #[test]
    fn the_new_app_reads_a_1_0_0_handshake() {
        let addr = EndpointAddr::new(SecretKey::from_bytes(&[9; 32]).public());
        let old = OldSignal::ShareOffer {
            id: "o2".into(),
            size: 5,
            sha256: "0".repeat(64),
            secret: "s".into(),
            addr: addr.clone(),
            meta: test_meta(),
        };
        match serde_json::from_str::<Signal>(&serde_json::to_string(&old).unwrap()).unwrap() {
            Signal::ShareOffer {
                id,
                addr: new_addr,
                stable,
                queued,
                ..
            } => assert!(id == "o2" && new_addr == addr && !stable && !queued),
            _ => panic!("wrong kind"),
        }
        let old = serde_json::to_string(&OldSignal::ShareAnswer {
            id: "o2".into(),
            accept: true,
        })
        .unwrap();
        match serde_json::from_str::<Signal>(&old).unwrap() {
            Signal::ShareAnswer { node, accept, .. } => assert!(accept && node.is_none()),
            _ => panic!("wrong kind"),
        }
        // A node that is not an id still leaves the answer standing.
        let odd = r#"{"kind":"shareAnswer","id":"o2","accept":true,"node":"?"}"#;
        assert!(matches!(
            serde_json::from_str::<Signal>(odd),
            Ok(Signal::ShareAnswer { accept: true, .. })
        ));
        // The ids pins are kept under are what `Display` writes.
        assert!(crate::peers::is_node(&addr.id.to_string()));
    }

    #[test]
    fn the_key_file_is_used_made_or_passed_over() {
        // A file that begins like a DPAPI blob; `opens` hands back what follows.
        let blob = |key: &[u8]| {
            let mut bytes = crate::secret::protect(b"head").unwrap()[..20].to_vec();
            bytes.extend_from_slice(key);
            Ok(bytes)
        };
        let opens = |bytes: &[u8]| Ok::<_, (i32, String)>(bytes[20..].to_vec());
        assert!(matches!(key_file(blob(&[3; 32]), opens), KeyFile::Use(key) if key == [3; 32]));
        let missing = Err(std::io::Error::from(std::io::ErrorKind::NotFound));
        assert!(matches!(key_file(missing, opens), KeyFile::Create(None)));
        // Opens, but is no key: broken, made again.
        assert!(matches!(
            key_file(blob(&[3; 31]), opens),
            KeyFile::Create(Some(_))
        ));
        // Not even the head of a seal: never ours, made again.
        assert!(matches!(
            key_file(Ok(vec![3; 200]), opens),
            KeyFile::Create(Some(_))
        ));
        // A seal that is broken, or sealed under a key this user no longer has.
        for code in [0x8009_0005_u32, 0x8007_000D, 0x8009_000B] {
            let broken = |_: &[u8]| Err::<Vec<u8>, _>((code as i32, "no".to_string()));
            assert!(
                matches!(key_file(blob(&[3; 200]), broken), KeyFile::Create(Some(_))),
                "{code:#x}"
            );
        }
        // Does not open just now: this run only, the file left alone.
        let fails = |_: &[u8]| Err::<Vec<u8>, _>((0x8007_0005_u32 as i32, "no".to_string()));
        assert!(matches!(
            key_file(blob(&[3; 200]), fails),
            KeyFile::Ephemeral(_)
        ));
        let denied = Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert!(matches!(key_file(denied, opens), KeyFile::Ephemeral(_)));
    }

    #[test]
    fn a_key_kept_sealed_is_the_same_key_again() {
        let key = SecretKey::generate();
        let sealed = crate::secret::protect(&key.to_bytes()).unwrap();
        let KeyFile::Use(bytes) = key_file(Ok(sealed), crate::secret::unprotect_coded) else {
            panic!("did not open")
        };
        assert_eq!(SecretKey::from_bytes(&bytes).public(), key.public());
    }

    #[test]
    fn the_sender_keeps_the_device_its_yes_named() {
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        assert_eq!(sender_pin(None, None), SenderPin::Wait);
        assert_eq!(sender_pin(Some(&a), None), SenderPin::Wait);
        // An app before 1.0.1 names none: nothing kept, nothing said.
        assert_eq!(sender_pin(None, Some(&a)), SenderPin::Wait);
        assert_eq!(sender_pin(Some(&a), Some(&a)), SenderPin::Pin(a.clone()));
        assert_eq!(
            sender_pin(Some(&a), Some(&b)),
            SenderPin::Mismatch {
                answered: a.clone(),
                reached: b.clone()
            }
        );
    }

    #[test]
    fn cuts_stay_while_the_transfer_runs() {
        assert!(may_drop_cuts(None));
        assert!(may_drop_cuts(Some(Stage::Done)));
        assert!(!may_drop_cuts(Some(Stage::Moving)));
        assert!(!may_drop_cuts(Some(Stage::Asking)));
    }

    #[test]
    fn a_device_name_from_a_friend_is_not_a_file_name() {
        assert_eq!(safe_file_name("CON.mp4"), "_CON.mp4");
        assert_eq!(safe_file_name("com1.MKV"), "_com1.mkv");
        assert_eq!(safe_file_name("Console.mp4"), "Console.mp4");
    }

    #[test]
    fn two_offers_of_one_name_get_parts_of_their_own() {
        let dir = Path::new("C:/clips/CS2/Videos");
        assert_ne!(part_path(dir, "a1"), part_path(dir, "b2"));
        assert_eq!(
            part_path(dir, "../x").file_name().unwrap(),
            ".clippiboy-___x.part"
        );
    }

    #[test]
    fn only_our_own_old_parts_are_swept() {
        let root = std::env::temp_dir().join(format!("cb-sweep-{}", uuid::Uuid::new_v4()));
        let videos = root.join("CS2").join("Videos");
        let top = root.join("Videos");
        std::fs::create_dir_all(&videos).unwrap();
        std::fs::create_dir_all(&top).unwrap();
        let hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
        let make = |path: &Path, old: bool| {
            let file = std::fs::File::create(path).unwrap();
            if old {
                file.set_modified(hour_ago).unwrap();
            }
        };
        let (a, b) = (
            videos.join(".clippiboy-a.part"),
            top.join(".clippiboy-b.part"),
        );
        let (c, movie) = (
            videos.join(".clippiboy-c.part"),
            videos.join("movie.mp4.part"),
        );
        let odd = videos.join(".clippiboy-.part");
        make(&a, true);
        make(&b, true);
        make(&c, false);
        make(&movie, true);
        make(&odd, true);
        assert_eq!(sweep_parts(&root, Duration::from_secs(600)), 2);
        assert!(c.exists() && movie.exists() && odd.exists() && !a.exists() && !b.exists());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn hashing_matches_sha256() {
        let dir = std::env::temp_dir().join(format!("cb-share-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.bin");
        std::fs::write(&file, b"abc").unwrap();
        assert_eq!(
            hash_file(&file, u64::MAX).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_part_file_resumes_where_it_was_cut() {
        let dir = std::env::temp_dir().join(format!("cb-share-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("a.part");
        std::fs::write(&part, b"abcdef").unwrap();
        // Four bytes are trusted, the rest of the last try is not.
        let mut file = open_part(&part, 4).unwrap();
        file.write_all(b"XY").unwrap();
        drop(file);
        assert_eq!(std::fs::read(&part).unwrap(), b"abcdXY");
        let mut fresh = open_part(&dir.join("b.part"), 0).unwrap();
        fresh.write_all(b"new").unwrap();
        drop(fresh);
        assert_eq!(std::fs::read(dir.join("b.part")).unwrap(), b"new");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stages_that_are_over() {
        assert!(Stage::Done.over() && Stage::Failed.over() && Stage::Expired.over());
        assert!(!Stage::Asking.over() && !Stage::Moving.over());
    }

    #[test]
    fn an_ask_for_the_clip_reads_as_before_0_7_3() {
        let ask = Ask {
            id: "a".into(),
            secret: "s".into(),
            offset: 7,
            track: None,
        };
        let text = serde_json::to_string(&ask).unwrap();
        assert!(!text.contains("track"), "{text}");
        let old: Ask = serde_json::from_str(r#"{"id":"a","secret":"s","offset":0}"#).unwrap();
        assert_eq!(old.track, None);
    }

    #[test]
    fn an_offer_from_before_0_7_3_has_no_tracks() {
        let meta: Meta = serde_json::from_str(
            r#"{"fileName":"a.mp4","title":null,"game":null,"durationMs":1000,"width":1920,"height":1080}"#,
        )
        .unwrap();
        assert!(meta.tracks.is_empty() && meta.mix.is_empty());
    }

    /// An offer as large as a real clip makes it: every track with a long
    /// name, the sender's levels, a few direct addresses.
    fn heavy_offer(tracks: usize, title: &str) -> Signal {
        let mut addr = EndpointAddr::new(SecretKey::from_bytes(&[8; 32]).public()).with_relay_url(
            "https://euc1-1.relay.n0.iroh-canary.iroh.link./"
                .parse()
                .unwrap(),
        );
        for n in 0..6u8 {
            addr = addr.with_ip_addr(format!("192.168.{n}.123:54321").parse().unwrap());
        }
        addr = addr.with_ip_addr(
            "[2001:db8:85a3:8d3:1319:8a2e:370:7348]:54321"
                .parse()
                .unwrap(),
        );
        let mut meta = test_meta();
        meta.file_name = format!("{}.mp4", "c".repeat(120));
        meta.title = Some(capped(title, TITLE_MAX));
        meta.game = Some(capped(&"g".repeat(500), GAME_MAX));
        meta.tracks = (0..tracks)
            .map(|n| TrackOffer {
                label: capped(
                    &format!("{n} {}", "Discord voice chat ".repeat(5)),
                    LABEL_MAX,
                ),
                size: 2 << 30,
                sha256: "f".repeat(64),
            })
            .collect();
        meta.mix = (0..tracks as u32)
            .map(|index| crate::model::TrackMix {
                index,
                gain_db: -12.5,
                muted: false,
            })
            .collect();
        Signal::ShareOffer {
            id: uuid::Uuid::new_v4().to_string(),
            size: 2 << 40,
            sha256: "e".repeat(64),
            secret: uuid::Uuid::new_v4().to_string(),
            addr,
            meta,
            stable: true,
            queued: true,
        }
    }

    /// The friends server passes on at most `RELAY_MAX` characters
    /// (server/src/hub.ts) and answers "too big" otherwise. A pasted title
    /// is cut, so a clip with eight long-named tracks still goes.
    #[test]
    fn a_heavy_offer_with_a_pasted_title_fits_the_relay() {
        let mut offer = heavy_offer(8, &"Ace on Bind ".repeat(400));
        assert!(fit_offer(&mut offer).is_ok());
        assert!(crate::friends::relay_size(&offer) <= crate::friends::RELAY_MAX);
        let Signal::ShareOffer { meta, .. } = &offer else {
            unreachable!()
        };
        assert_eq!(
            meta.title.as_deref().map(|t| t.chars().count()),
            Some(TITLE_MAX)
        );
    }

    /// Past the limit even so, the title and game go before the offer
    /// fails — and then it fails here, with a reason, not after a minute.
    /// A machine with many adapters (Hyper-V, WSL, VPNs, IPv6 privacy
    /// addresses) sends fewer direct addresses rather than nothing: the
    /// relay is always kept, the IPv4 ones first.
    #[test]
    fn an_offer_with_many_addresses_keeps_the_relay_and_some_of_them() {
        let mut offer = heavy_offer(8, "Ace");
        if let Signal::ShareOffer { addr, .. } = &mut offer {
            for n in 0..60u16 {
                let ip = format!("[2001:db8:85a3:8d3:1319:8a2e:{n:x}:7348]:54321");
                addr.addrs.insert(TransportAddr::Ip(ip.parse().unwrap()));
            }
        }
        assert!(crate::friends::relay_size(&offer) > crate::friends::RELAY_MAX);
        assert!(fit_offer(&mut offer).is_ok());
        assert!(crate::friends::relay_size(&offer) <= crate::friends::RELAY_MAX);
        let Signal::ShareOffer { addr, meta, .. } = &offer else {
            unreachable!()
        };
        assert_eq!(addr.relay_urls().count(), 1);
        assert!(addr.ip_addrs().any(|ip| ip.is_ipv4()));
        assert!(addr.ip_addrs().count() < 67);
        assert!(meta.title.is_none(), "the title went first");
    }

    /// fails — and then it fails here, with a reason, not after a minute.
    #[test]
    fn an_offer_too_big_for_the_relay_is_told_at_once() {
        let mut offer = heavy_offer(16, &"€".repeat(TITLE_MAX));
        let before = crate::friends::relay_size(&offer);
        match fit_offer(&mut offer) {
            Ok(()) => {
                assert!(
                    before > crate::friends::RELAY_MAX,
                    "only fitted by dropping"
                );
                let Signal::ShareOffer { meta, .. } = &offer else {
                    unreachable!()
                };
                assert!(meta.title.is_none() && meta.game.is_none());
                assert!(crate::friends::relay_size(&offer) <= crate::friends::RELAY_MAX);
            }
            Err(err) => assert_eq!(err, TOO_BIG),
        }
        let mut huge = heavy_offer(16, "x");
        if let Signal::ShareOffer { meta, .. } = &mut huge {
            meta.file_name = "f".repeat(4096);
        }
        assert_eq!(fit_offer(&mut huge), Err(TOO_BIG.to_string()));
    }

    /// The server counts UTF-16 units of JSON, as `JSON.stringify` makes it.
    #[test]
    fn the_relay_size_counts_as_the_server_does() {
        assert_eq!(crate::friends::relay_size(&"a€😀"), 6);
        assert_eq!(crate::friends::relay_size(&"\"\n"), 6);
        assert_eq!(capped("ab😀cd", 3), "ab😀");
        assert_eq!(capped("  ab  ", 10), "ab");
    }
}
