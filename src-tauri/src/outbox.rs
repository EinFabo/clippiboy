//! Clips for friends who cannot take them right now.
//!
//! Sending to a friend who is offline or busy keeps the clip here instead of
//! refusing it, and this PC offers it by itself once they are back: online,
//! not busy, the friends connection up, and that for [`SETTLED`] — a friend
//! who just came online is often gone again the next moment. Still PC to PC:
//! nothing is uploaded, the clip goes out of this PC's library through the
//! usual send (`share.rs`), with `queued` in the offer so it waits longer for
//! an answer. So this PC has to be on for it to leave.
//!
//! The list lives in `%APPDATA%\ClippiBoy\outbox.json` and outlasts a restart.
//! One clip at a time per friend; the next once the last one is over. A no
//! drops the clip, as does no answer at all; a failure on the way counts as
//! an attempt, and after [`ATTEMPTS`] of them the clip stays home. One that
//! waited [`KEEP_MS`] stays home too, with a banner that says so. A live
//! send to the friend calls the waiting offer off and goes first; the clip
//! waits again ([`put_back`]).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

use crate::share::Stage;

/// How long a clip waits for its friend at most.
pub const KEEP_MS: i64 = 7 * 24 * 3600 * 1000;
/// How many clips wait for one friend at most.
pub const PER_FRIEND: usize = 20;
/// How long a friend has to stay reachable before the next clip goes.
pub const SETTLED: Duration = Duration::from_secs(20);
/// Tries on the way before a clip stays home.
pub const ATTEMPTS: u32 = 3;
/// How often the list is looked at.
const TICK: Duration = Duration::from_secs(2);
/// After a send that could not even start (the cam still being added, a
/// live send to them asking first), the clip waits this long before the next try.
const COOL_DOWN: Duration = Duration::from_secs(30);

/// One clip waiting for one friend.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub friend_id: String,
    pub clip_id: String,
    /// When it was queued, ms since the epoch.
    pub queued_at: i64,
    /// Sends of it that failed on the way.
    #[serde(default)]
    pub attempts: u32,
}

/// The file. An object rather than a bare list, so it can grow.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Stored {
    #[serde(default)]
    entries: Vec<Entry>,
}

/// A waiting clip as the page draws it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Waiting {
    pub id: String,
    pub friend_id: String,
    pub clip_id: String,
    pub queued_at: i64,
    /// Being offered right now: the transfer stands in the list besides.
    pub delivering: bool,
}

/// The send of one entry that is under way.
#[derive(Debug, Clone)]
struct Delivery {
    transfer: String,
    /// `share::offer` has come back: from here on the transfer's stage tells
    /// how it went. Before, the transfer may not be in the list yet.
    returned: bool,
}

#[derive(Default)]
pub struct Outbox {
    entries: Mutex<Vec<Entry>>,
    /// Since when each friend has been reachable, by id.
    reachable: Mutex<HashMap<String, Instant>>,
    /// Entry id → its send under way.
    delivering: Mutex<HashMap<String, Delivery>>,
    /// Entry id → no try before then.
    cooling: Mutex<HashMap<String, Instant>>,
    /// Transfers called off for a live send to the same friend
    /// (`share::offer`): their entries wait again, as they were.
    put_back: Mutex<HashSet<String>>,
    /// Looks at the list at once — a send just ended.
    nudge: tokio::sync::Notify,
}

// --- Rules -------------------------------------------------------------------------

/// Waited too long for its friend.
pub fn expired(entry: &Entry, now_ms: i64) -> bool {
    now_ms.saturating_sub(entry.queued_at) >= KEEP_MS
}

/// What became of a clip put into the list.
#[derive(Debug, PartialEq, Eq)]
pub enum Added {
    Queued,
    /// The same clip waits for that friend already.
    AlreadyWaiting,
    /// [`PER_FRIEND`] clips wait for them already.
    Full,
}

pub fn add(entries: &mut Vec<Entry>, entry: Entry) -> Added {
    if entries
        .iter()
        .any(|e| e.friend_id == entry.friend_id && e.clip_id == entry.clip_id)
    {
        return Added::AlreadyWaiting;
    }
    if entries
        .iter()
        .filter(|e| e.friend_id == entry.friend_id)
        .count()
        >= PER_FRIEND
    {
        return Added::Full;
    }
    entries.push(entry);
    Added::Queued
}

/// Takes out what has no business waiting any more: too old, its clip gone,
/// or its friend no longer one — the last only once the friends list is
/// known (`friends` is `None` until then). Entries being sent stay: their
/// send ends them. Returns what went.
pub fn prune(
    entries: &mut Vec<Entry>,
    now_ms: i64,
    clip_exists: impl Fn(&str) -> bool,
    friends: Option<&HashSet<String>>,
    sending: &HashSet<String>,
) -> Vec<Entry> {
    let mut gone = Vec::new();
    entries.retain(|entry| {
        if sending.contains(&entry.id) {
            return true;
        }
        let stale = expired(entry, now_ms)
            || !clip_exists(&entry.clip_id)
            || friends.is_some_and(|friends| !friends.contains(&entry.friend_id));
        if stale {
            gone.push(entry.clone());
        }
        !stale
    });
    gone
}

/// Whether a clip that leaves the list is worth a word: it waited its
/// [`KEEP_MS`] — its friend never came online, or stayed invisible — while
/// its clip is still there and its friend still one. A clip deleted or a
/// friend removed is the user's own doing.
pub fn told_on_expiry(entry: &Entry, now_ms: i64, clip_exists: bool, friend_known: bool) -> bool {
    expired(entry, now_ms) && clip_exists && friend_known
}

/// What the banner says about such a clip: title and line under it.
pub fn expiry_note(name: &str, what: &str) -> (String, String) {
    (
        format!("{name} didn't come online"),
        format!("Your {what} waited 7 days · it stayed home"),
    )
}

/// Notes whether a friend can take a clip right now: since when, kept while
/// they stay so, forgotten the moment they do not.
pub fn note_reachable(
    since: &mut HashMap<String, Instant>,
    friend: &str,
    reachable: bool,
    now: Instant,
) {
    if reachable {
        since.entry(friend.to_owned()).or_insert(now);
    } else {
        since.remove(friend);
    }
}

/// Whether a friend reachable since `since` has been so long enough.
pub fn due(since: Option<Instant>, now: Instant) -> bool {
    since.is_some_and(|since| now.saturating_duration_since(since) >= SETTLED)
}

/// The clips to offer now: for every friend who is [`due`], who has nothing
/// of ours under way (`busy`) and none of whose clips is being sent, the one
/// waiting longest that is not cooling down. One per friend.
pub fn ready<'a>(
    entries: &'a [Entry],
    since: &HashMap<String, Instant>,
    sending: &HashSet<String>,
    busy: &HashSet<String>,
    cooling: &HashMap<String, Instant>,
    now: Instant,
) -> Vec<&'a Entry> {
    let mut taken: HashSet<&str> = entries
        .iter()
        .filter(|entry| sending.contains(&entry.id))
        .map(|entry| entry.friend_id.as_str())
        .collect();
    let mut out = Vec::new();
    for entry in entries {
        let friend = entry.friend_id.as_str();
        if taken.contains(friend)
            || busy.contains(friend)
            || !due(since.get(friend).copied(), now)
            || cooling.get(&entry.id).is_some_and(|until| now < *until)
        {
            continue;
        }
        taken.insert(friend);
        out.push(entry);
    }
    out
}

/// What happens to a clip once its send is over.
#[derive(Debug, PartialEq, Eq)]
pub enum After {
    /// Out of the list: it arrived, they said no, nobody answered, or it was
    /// called off — or it failed for the last time.
    Drop,
    /// Failed on the way: it waits for the next go, with this many attempts.
    Again(u32),
    /// Called off for a live send to the same friend: it waits again as it
    /// was, no attempt spent.
    Back,
}

/// `put_back`: the send was called off for a live one ([`put_back`]).
pub fn after(stage: Stage, attempts: u32, put_back: bool) -> After {
    match stage {
        Stage::Cancelled if put_back => After::Back,
        Stage::Failed => {
            let attempts = attempts.saturating_add(1);
            if attempts >= ATTEMPTS {
                After::Drop
            } else {
                After::Again(attempts)
            }
        }
        _ => After::Drop,
    }
}

/// The list as the page draws it, oldest first.
fn view(entries: &[Entry], sending: &HashSet<String>) -> Vec<Waiting> {
    entries
        .iter()
        .map(|entry| Waiting {
            id: entry.id.clone(),
            friend_id: entry.friend_id.clone(),
            clip_id: entry.clip_id.clone(),
            queued_at: entry.queued_at,
            delivering: sending.contains(&entry.id),
        })
        .collect()
}

// --- Commands --------------------------------------------------------------------

#[tauri::command]
pub fn share_outbox(app: AppHandle) -> Vec<Waiting> {
    waiting(&app)
}

/// Puts clips into the list for a friend, whatever their state: they go once
/// that friend can take them. Returns how many were added.
#[tauri::command]
pub fn share_queue(
    app: AppHandle,
    clip_ids: Vec<String>,
    friend_id: String,
) -> Result<u32, String> {
    queue(&app, &clip_ids, &friend_id)
}

/// Calls off the clips still waiting for a friend. One being sent right now
/// has its own Cancel.
#[tauri::command]
pub fn share_unqueue(app: AppHandle, friend_id: String) {
    let Some(outbox) = app.try_state::<Outbox>() else {
        return;
    };
    let sending = sending(&outbox);
    {
        let mut entries = outbox.entries.lock();
        let before = entries.len();
        entries.retain(|entry| entry.friend_id != friend_id || sending.contains(&entry.id));
        if entries.len() == before {
            return;
        }
        save(&entries);
    }
    emit(&app);
}

// --- For the rest of the app ------------------------------------------------------

/// Adds `clip_ids` for `friend_id`. An error when the friend is unknown, a
/// clip is not in the library, or the list for them is full.
pub fn queue(app: &AppHandle, clip_ids: &[String], friend_id: &str) -> Result<u32, String> {
    let name = crate::friends::friend_name(app, friend_id)
        .ok_or("That friend is not on your list any more.")?;
    for clip_id in clip_ids {
        if !clip_exists(app, clip_id) {
            return Err("That clip is gone.".into());
        }
    }
    let outbox = app.state::<Outbox>();
    let mut added = 0;
    let mut full = false;
    {
        let mut entries = outbox.entries.lock();
        for clip_id in clip_ids {
            let entry = Entry {
                id: uuid::Uuid::new_v4().simple().to_string(),
                friend_id: friend_id.to_owned(),
                clip_id: clip_id.clone(),
                queued_at: now_ms(),
                attempts: 0,
            };
            match add(&mut entries, entry) {
                Added::Queued => added += 1,
                Added::AlreadyWaiting => {}
                Added::Full => full = true,
            }
        }
        if added > 0 {
            save(&entries);
        }
    }
    if added > 0 {
        log::info!("outbox: {added} clip(s) wait for {friend_id}");
        emit(app);
        outbox.nudge.notify_one();
    }
    if full {
        return Err(format!(
            "{PER_FRIEND} clips are waiting for {name} already."
        ));
    }
    Ok(added)
}

/// The clip went to the bin: it waits for nobody any more.
pub fn clip_deleted(app: &AppHandle, clip_id: &str) {
    let Some(outbox) = app.try_state::<Outbox>() else {
        return;
    };
    let sending = sending(&outbox);
    {
        let mut entries = outbox.entries.lock();
        let before = entries.len();
        entries.retain(|entry| entry.clip_id != clip_id || sending.contains(&entry.id));
        if entries.len() == before {
            return;
        }
        save(&entries);
    }
    emit(app);
}

/// The send `transfer` of a waiting clip is called off for a live send to
/// the same friend: the clip waits again, as it was, and goes once that one
/// is over.
pub fn put_back(app: &AppHandle, transfer: &str) {
    if let Some(outbox) = app.try_state::<Outbox>() {
        outbox.put_back.lock().insert(transfer.to_owned());
    }
}

/// A send from the list ended: look at once rather than at the next tick, so
/// a failure that will be tried again is off the screen before it is drawn.
pub fn nudge(app: &AppHandle) {
    if let Some(outbox) = app.try_state::<Outbox>() {
        outbox.nudge.notify_one();
    }
}

/// At start: the list from the last run, and the loop that works it off.
pub fn start(app: &AppHandle) {
    let entries = load();
    if !entries.is_empty() {
        log::info!("outbox: {} clip(s) still waiting", entries.len());
    }
    *app.state::<Outbox>().entries.lock() = entries;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let outbox = app.state::<Outbox>();
            tokio::select! {
                _ = tokio::time::sleep(TICK) => {}
                _ = outbox.nudge.notified() => {}
            }
            tick(&app);
        }
    });
}

// --- The loop ---------------------------------------------------------------------

fn tick(app: &AppHandle) {
    let outbox = app.state::<Outbox>();
    let now = Instant::now();
    let mut changed = settle(app, &outbox);

    // Who can take a clip now, and since when.
    let connected = crate::friends::connected(app);
    let friends: HashSet<String> = outbox
        .entries
        .lock()
        .iter()
        .map(|entry| entry.friend_id.clone())
        .collect();
    {
        let mut since = outbox.reachable.lock();
        since.retain(|friend, _| friends.contains(friend));
        for friend in &friends {
            let reachable =
                connected && crate::friends::presence_of(app, friend).is_some_and(|p| !p.busy);
            note_reachable(&mut since, friend, reachable, now);
        }
    }

    // Out with what has no business waiting. The library is asked first,
    // with the list not held: no lock is taken while another is.
    let sending = sending(&outbox);
    if !friends.is_empty() {
        let known = crate::friends::friend_ids(app);
        let clips: HashSet<String> = outbox
            .entries
            .lock()
            .iter()
            .map(|entry| entry.clip_id.clone())
            .collect();
        let missing: HashSet<String> = clips
            .into_iter()
            .filter(|clip| !clip_exists(app, clip))
            .collect();
        let gone = {
            let mut entries = outbox.entries.lock();
            let gone = prune(
                &mut entries,
                now_ms(),
                |clip| !missing.contains(clip),
                known.as_ref(),
                &sending,
            );
            if !gone.is_empty() {
                save(&entries);
            }
            gone
        };
        let wall = now_ms();
        for entry in &gone {
            log::info!(
                "outbox: the clip {} for {} no longer waits",
                entry.clip_id,
                entry.friend_id
            );
            let known_friend = known
                .as_ref()
                .is_none_or(|known| known.contains(&entry.friend_id));
            if told_on_expiry(entry, wall, !missing.contains(&entry.clip_id), known_friend) {
                tell_expired(app, entry);
            }
        }
        changed |= !gone.is_empty();
    }
    outbox.cooling.lock().retain(|_, until| now < *until);

    // And off with the next clip for whoever is ready.
    let busy: HashSet<String> = friends
        .iter()
        .filter(|friend| crate::share::busy_with(app, friend))
        .cloned()
        .collect();
    let starting: Vec<Entry> = {
        let entries = outbox.entries.lock();
        let since = outbox.reachable.lock();
        let cooling = outbox.cooling.lock();
        ready(&entries, &since, &sending, &busy, &cooling, now)
            .into_iter()
            .cloned()
            .collect()
    };
    for entry in starting {
        deliver(app, entry);
        changed = true;
    }
    if changed {
        emit(app);
    }
}

/// Looks at the sends under way: what ended leaves the list or waits for
/// the next go. True when anything changed.
fn settle(app: &AppHandle, outbox: &Outbox) -> bool {
    let delivering: Vec<(String, Delivery)> = outbox
        .delivering
        .lock()
        .iter()
        .map(|(id, delivery)| (id.clone(), delivery.clone()))
        .collect();
    let mut changed = false;
    for (entry_id, delivery) in delivering {
        if !delivery.returned {
            continue;
        }
        // Gone from the list: dismissed by hand, so over.
        let stage = crate::share::out_stage_of(app, &delivery.transfer).unwrap_or(Stage::Cancelled);
        if !stage.over() {
            continue;
        }
        outbox.delivering.lock().remove(&entry_id);
        let back = outbox.put_back.lock().remove(&delivery.transfer);
        changed = true;
        let next = {
            let mut entries = outbox.entries.lock();
            let Some(at) = entries.iter().position(|e| e.id == entry_id) else {
                continue;
            };
            let next = after(stage, entries[at].attempts, back);
            match next {
                After::Drop => {
                    entries.remove(at);
                }
                After::Again(attempts) => entries[at].attempts = attempts,
                After::Back => {}
            }
            save(&entries);
            next
        };
        match next {
            After::Again(attempts) => {
                log::info!(
                    "outbox: {} failed on the way ({attempts} of {ATTEMPTS}) — it waits for the next go",
                    delivery.transfer
                );
                // Not a failure on the screen: the clip is still waiting.
                crate::share::forget(app, &delivery.transfer);
            }
            After::Back => {
                log::info!(
                    "outbox: {} called off for a live send — it waits for the next go",
                    delivery.transfer
                );
                crate::share::forget(app, &delivery.transfer);
            }
            After::Drop if stage == Stage::Failed => {
                log::info!("outbox: {} failed for the last time", delivery.transfer);
                crate::share::missed_for_good(app, &delivery.transfer);
            }
            After::Drop => {}
        }
    }
    changed
}

/// Offers one waiting clip.
fn deliver(app: &AppHandle, entry: Entry) {
    let outbox = app.state::<Outbox>();
    let transfer = uuid::Uuid::new_v4().simple().to_string();
    outbox.delivering.lock().insert(
        entry.id.clone(),
        Delivery {
            transfer: transfer.clone(),
            returned: false,
        },
    );
    log::info!(
        "outbox: offering the clip {} to {} ({transfer})",
        entry.clip_id,
        entry.friend_id
    );
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = crate::share::offer(
            &app,
            entry.clip_id.clone(),
            entry.friend_id.clone(),
            transfer.clone(),
            true,
        )
        .await;
        let outbox = app.state::<Outbox>();
        let started = crate::share::out_stage_of(&app, &transfer).is_some();
        if let Err(err) = &result {
            if !started {
                // It never got going — no attempt spent, a pause before the next.
                log::info!("outbox: the clip {} did not start: {err}", entry.clip_id);
                outbox.delivering.lock().remove(&entry.id);
                outbox
                    .cooling
                    .lock()
                    .insert(entry.id.clone(), Instant::now() + COOL_DOWN);
                emit(&app);
                return;
            }
        }
        if let Some(delivery) = outbox.delivering.lock().get_mut(&entry.id) {
            delivery.returned = true;
        }
        outbox.nudge.notify_one();
    });
}

// --- Bits -------------------------------------------------------------------------

/// A banner like that of a send that did not get there ([`expiry_note`]).
fn tell_expired(app: &AppHandle, entry: &Entry) {
    let clip = {
        let state = app.state::<crate::state::AppState>();
        let guard = state.library.lock();
        guard
            .as_ref()
            .and_then(|library| library.get(&entry.clip_id).ok().flatten())
    };
    let Some(clip) = clip else {
        return;
    };
    let who =
        crate::friends::friend_name(app, &entry.friend_id).unwrap_or_else(|| "Your friend".into());
    let what = crate::share::noun(clip.screenshot, clip.recording);
    let (title, detail) = expiry_note(&who, what);
    crate::friends::clip_alert(
        app,
        crate::friends::ClipNotice {
            event: crate::friends::ClipEvent::Missed,
            id: entry.id.clone(),
            avatar: crate::friends::friend_avatar(app, &entry.friend_id),
            friend: entry.friend_id.clone(),
            who,
            toast: format!("{title} · {detail}"),
            title,
            detail: Some(detail),
            thumb: None,
            what,
        },
    );
}

fn sending(outbox: &Outbox) -> HashSet<String> {
    outbox.delivering.lock().keys().cloned().collect()
}

fn waiting(app: &AppHandle) -> Vec<Waiting> {
    let Some(outbox) = app.try_state::<Outbox>() else {
        return Vec::new();
    };
    let sending = sending(&outbox);
    let entries = outbox.entries.lock();
    view(&entries, &sending)
}

fn emit(app: &AppHandle) {
    let _ = app.emit("share-outbox", waiting(app));
}

fn clip_exists(app: &AppHandle, clip_id: &str) -> bool {
    let state = app.state::<crate::state::AppState>();
    let guard = state.library.lock();
    match guard.as_ref() {
        Some(library) => !matches!(library.get(clip_id), Ok(None)),
        // Without the database nothing can be told: keep it.
        None => true,
    }
}

fn path() -> PathBuf {
    crate::config::data_dir().join("outbox.json")
}

fn load() -> Vec<Entry> {
    let Ok(text) = std::fs::read_to_string(path()) else {
        return Vec::new();
    };
    parse(&text)
}

/// The file as written; anything unreadable is an empty list, never a crash.
fn parse(text: &str) -> Vec<Entry> {
    match serde_json::from_str::<Stored>(text) {
        Ok(stored) => stored.entries,
        Err(err) => {
            log::warn!("outbox: outbox.json could not be read: {err}");
            Vec::new()
        }
    }
}

fn save(entries: &[Entry]) {
    let stored = Stored {
        entries: entries.to_vec(),
    };
    let text = match serde_json::to_string_pretty(&stored) {
        Ok(text) => text,
        Err(err) => {
            log::warn!("outbox: could not write the list: {err}");
            return;
        }
    };
    let file = path();
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(err) = crate::config::write_synced(&file, &text) {
        log::warn!("outbox: could not save outbox.json: {err}");
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, friend: &str, clip: &str, queued_at: i64) -> Entry {
        Entry {
            id: id.into(),
            friend_id: friend.into(),
            clip_id: clip.into(),
            queued_at,
            attempts: 0,
        }
    }

    #[test]
    fn a_clip_waits_seven_days_at_most() {
        let e = entry("a", "f", "c", 1_000);
        assert!(!expired(&e, 1_000 + KEEP_MS - 1));
        assert!(expired(&e, 1_000 + KEEP_MS));
        assert!(!expired(&e, 0), "a clock set back keeps it");
    }

    #[test]
    fn a_friend_gets_twenty_clips_at_most_and_each_once() {
        let mut entries = Vec::new();
        for n in 0..PER_FRIEND {
            assert_eq!(
                add(
                    &mut entries,
                    entry(&format!("e{n}"), "f", &format!("c{n}"), 0)
                ),
                Added::Queued
            );
        }
        assert_eq!(add(&mut entries, entry("x", "f", "c99", 0)), Added::Full);
        assert_eq!(
            add(&mut entries, entry("y", "f", "c3", 0)),
            Added::AlreadyWaiting,
            "the same clip for the same friend"
        );
        assert_eq!(
            add(&mut entries, entry("z", "g", "c3", 0)),
            Added::Queued,
            "another friend has a list of their own"
        );
        assert_eq!(entries.len(), PER_FRIEND + 1);
    }

    #[test]
    fn old_entries_deleted_clips_and_former_friends_go() {
        let now = 10 * KEEP_MS;
        let mut entries = vec![
            entry("old", "f", "c1", now - KEEP_MS),
            entry("deleted", "f", "gone", now),
            entry("unfriended", "x", "c1", now),
            entry("fine", "f", "c2", now),
            entry("sending", "x", "gone", now - KEEP_MS),
        ];
        let friends: HashSet<String> = ["f".to_string()].into();
        let sending: HashSet<String> = ["sending".to_string()].into();
        let gone = prune(
            &mut entries,
            now,
            |clip| clip != "gone",
            Some(&friends),
            &sending,
        );
        let ids = |list: &[Entry]| list.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&gone), ["old", "deleted", "unfriended"]);
        assert_eq!(
            ids(&entries),
            ["fine", "sending"],
            "a send under way ends it itself"
        );
    }

    #[test]
    fn friends_are_not_dropped_before_the_list_is_known() {
        let mut entries = vec![entry("a", "f", "c", 0)];
        let gone = prune(&mut entries, 0, |_| true, None, &HashSet::new());
        assert!(gone.is_empty());
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn a_friend_is_due_after_twenty_seconds_without_a_break() {
        let start = Instant::now();
        let mut since = HashMap::new();
        note_reachable(&mut since, "f", true, start);
        assert!(!due(
            since.get("f").copied(),
            start + SETTLED - Duration::from_secs(1)
        ));
        note_reachable(&mut since, "f", true, start + Duration::from_secs(10));
        assert!(
            due(since.get("f").copied(), start + SETTLED),
            "staying reachable keeps the first moment"
        );
        note_reachable(&mut since, "f", false, start + SETTLED);
        note_reachable(
            &mut since,
            "f",
            true,
            start + SETTLED + Duration::from_secs(1),
        );
        assert!(
            !due(since.get("f").copied(), start + SETTLED * 2),
            "a break starts the wait anew"
        );
        assert!(!due(None, start + SETTLED * 10), "offline is never due");
    }

    #[test]
    fn one_clip_goes_per_friend_and_only_when_nothing_else_is_on_its_way() {
        let start = Instant::now();
        let now = start + SETTLED;
        let entries = vec![
            entry("a1", "a", "c1", 1),
            entry("a2", "a", "c2", 2),
            entry("b1", "b", "c1", 1),
            entry("c1", "c", "c1", 1),
            entry("d1", "d", "c1", 1),
            entry("d2", "d", "c2", 2),
            entry("e1", "e", "c1", 1),
            entry("e2", "e", "c2", 2),
        ];
        let since: HashMap<String, Instant> = [
            ("a".to_string(), start),
            ("b".to_string(), start),
            ("c".to_string(), start + Duration::from_secs(5)),
            ("d".to_string(), start),
            ("e".to_string(), start),
        ]
        .into();
        let sending: HashSet<String> = ["d1".to_string()].into();
        let busy: HashSet<String> = ["b".to_string()].into();
        let cooling: HashMap<String, Instant> = [("e1".to_string(), now + COOL_DOWN)].into();
        let ids: Vec<&str> = ready(&entries, &since, &sending, &busy, &cooling, now)
            .into_iter()
            .map(|e| e.id.as_str())
            .collect();
        // a: the oldest only; b: a send to them under way; c: not settled
        // yet; d: one of theirs is being sent; e: the first cools down, the
        // next may go meanwhile.
        assert_eq!(ids, ["a1", "e2"]);
    }

    #[test]
    fn a_failure_on_the_way_is_tried_three_times_in_all() {
        assert_eq!(after(Stage::Failed, 0, false), After::Again(1));
        assert_eq!(after(Stage::Failed, 1, false), After::Again(2));
        assert_eq!(after(Stage::Failed, 2, false), After::Drop);
        for stage in [
            Stage::Done,
            Stage::Declined,
            Stage::Expired,
            Stage::Cancelled,
        ] {
            assert_eq!(after(stage, 0, false), After::Drop, "{stage:?}");
        }
    }

    /// A live send to the friend called the waiting offer off: the clip
    /// goes back into the list as it was, no attempt spent, and goes again
    /// once the live one is over.
    #[test]
    fn a_clip_called_off_for_a_live_send_waits_again() {
        assert_eq!(after(Stage::Cancelled, 0, true), After::Back);
        assert_eq!(after(Stage::Cancelled, 2, true), After::Back);
        // Cancelled by hand, it goes.
        assert_eq!(after(Stage::Cancelled, 0, false), After::Drop);
    }

    /// A clip that waited its seven days says so; one whose clip was deleted
    /// or whose friend is no longer one goes quietly — that was the user's
    /// own doing.
    #[test]
    fn a_clip_that_waited_too_long_is_told() {
        let now = 10 * KEEP_MS;
        let old = entry("a", "f", "c", now - KEEP_MS);
        let young = entry("b", "f", "c", now - 1);
        assert!(told_on_expiry(&old, now, true, true));
        assert!(!told_on_expiry(&young, now, true, true));
        assert!(
            !told_on_expiry(&old, now, false, true),
            "its clip was deleted"
        );
        assert!(
            !told_on_expiry(&old, now, true, false),
            "no longer a friend"
        );
        assert_eq!(
            expiry_note("Luca", "clip"),
            (
                "Luca didn't come online".to_string(),
                "Your clip waited 7 days · it stayed home".to_string()
            )
        );
    }

    #[test]
    fn the_file_survives_the_roundtrip_and_a_broken_one_is_empty() {
        let stored = Stored {
            entries: vec![Entry {
                attempts: 2,
                ..entry("a", "f", "c", 42)
            }],
        };
        let text = serde_json::to_string(&stored).unwrap();
        assert!(text.contains("\"friendId\":\"f\""), "{text}");
        assert_eq!(parse(&text), stored.entries);
        assert_eq!(
            parse(
                r#"{"entries":[{"id":"a","friendId":"f","clipId":"c","queuedAt":1}],"later":true}"#
            )[0]
            .attempts,
            0,
            "a field from a later app is skipped, a missing one is 0"
        );
        assert!(parse("{not json").is_empty());
    }

    #[test]
    fn the_page_sees_which_clip_is_being_sent() {
        let entries = vec![entry("a", "f", "c1", 1), entry("b", "f", "c2", 2)];
        let sending: HashSet<String> = ["a".to_string()].into();
        let shown = view(&entries, &sending);
        assert!(shown[0].delivering);
        assert!(!shown[1].delivering);
    }
}
