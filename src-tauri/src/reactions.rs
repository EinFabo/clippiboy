//! Reactions to clips between friends.
//!
//! Whoever got a clip can answer it with one of five emoji ([`EMOJI`]) — no
//! text, so no chat. One per clip, changed or taken back at will. It goes to
//! the sender over the friends server's relay as a signal of its own
//! (`clipReaction`, `share.rs`) naming the offer the clip came with: the
//! receiver keeps that offer on the clip (`Clip::received`), the sender which
//! clip each offer sent (`Library::note_sent`) — both on disk, so a restart
//! on either side costs nothing. An app before 1.1 skips the signal.
//!
//! A reaction for a sender who is not online waits on this PC, in
//! `%APPDATA%\ClippiBoy\reactions.json`, for at most [`KEEP_MS`], and goes
//! once they are. The server says only when a relay did *not* get through
//! (`relayFailed`), so one counts as delivered after [`SETTLE_MS`] without
//! such word.

use std::time::Duration;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::model::{Reaction, Received};
use crate::state::AppState;

/// The five, in the order they stand.
pub const EMOJI: [&str; 5] = ["👍", "😂", "🔥", "😮", "💀"];
/// How long a reaction waits for its sender at most.
pub const KEEP_MS: i64 = 7 * 24 * 3600 * 1000;
/// No word of a failure for this long after sending: it got there.
pub const SETTLE_MS: i64 = 30_000;
/// A reaction goes this long after the last change, so a quick change of
/// mind sends one signal, not three.
pub const QUIET_MS: i64 = 1_500;
/// After a relay that failed, the next try waits this long.
pub const RETRY_MS: i64 = 30_000;
/// Sent per look at most: the relay budget is shared with the clip offers.
const PER_TICK: usize = 3;
/// How often the list is looked at.
const TICK: Duration = Duration::from_secs(2);

/// One of the five?
pub fn valid(emoji: &str) -> bool {
    EMOJI.contains(&emoji)
}

/// A reaction on its way to the friend who sent the clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    pub friend_id: String,
    /// The offer the clip came with.
    pub offer: String,
    /// None: taken back.
    #[serde(default)]
    pub emoji: Option<String>,
    /// When it was chosen, Unix ms.
    pub at: i64,
    /// Relayed as this message, at this time — waiting for [`SETTLE_MS`].
    /// Not kept on disk: after a restart it simply goes again.
    #[serde(skip)]
    pub sent: Option<(String, i64)>,
    /// No try before then, after a relay that failed.
    #[serde(skip)]
    pub retry_at: i64,
}

/// The file. An object rather than a bare list, so it can grow.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Stored {
    #[serde(default)]
    pending: Vec<Pending>,
}

#[derive(Default)]
pub struct Reactions {
    pending: Mutex<Vec<Pending>>,
    /// Looks at the list at once — a reaction was just chosen.
    nudge: tokio::sync::Notify,
}

// --- Rules -------------------------------------------------------------------------

/// Waited too long for its friend.
pub fn expired(pending: &Pending, now_ms: i64) -> bool {
    now_ms.saturating_sub(pending.at) >= KEEP_MS
}

/// A reaction chosen: it takes the place of one still waiting for the same
/// clip, sent or not — only the latest counts.
pub fn put(
    list: &mut Vec<Pending>,
    friend_id: &str,
    offer: &str,
    emoji: Option<&str>,
    now_ms: i64,
) {
    list.retain(|p| !(p.friend_id == friend_id && p.offer == offer));
    list.push(Pending {
        friend_id: friend_id.to_owned(),
        offer: offer.to_owned(),
        emoji: emoji.map(str::to_owned),
        at: now_ms,
        sent: None,
        retry_at: 0,
    });
}

/// Which to send now, by index: not on the way already, not cooling after a
/// failure, settled for [`QUIET_MS`], not expired, and their friend online.
pub fn due(list: &[Pending], now_ms: i64, online: impl Fn(&str) -> bool) -> Vec<usize> {
    list.iter()
        .enumerate()
        .filter(|(_, p)| {
            p.sent.is_none()
                && now_ms >= p.retry_at
                && now_ms.saturating_sub(p.at) >= QUIET_MS
                && !expired(p, now_ms)
                && online(&p.friend_id)
        })
        .map(|(index, _)| index)
        .take(PER_TICK)
        .collect()
}

/// The server could not pass `message` on: it waits and goes again later.
/// False when no reaction went as that message.
pub fn failed(list: &mut [Pending], message: &str, now_ms: i64) -> bool {
    let Some(pending) = list
        .iter_mut()
        .find(|p| p.sent.as_ref().is_some_and(|(id, _)| id == message))
    else {
        return false;
    };
    pending.sent = None;
    pending.retry_at = now_ms + RETRY_MS;
    true
}

/// Out with what got there and what waited too long. True when anything went.
pub fn settle(list: &mut Vec<Pending>, now_ms: i64) -> bool {
    let before = list.len();
    list.retain(|p| {
        let delivered = p
            .sent
            .as_ref()
            .is_some_and(|(_, at)| now_ms.saturating_sub(*at) >= SETTLE_MS);
        !delivered && !expired(p, now_ms)
    });
    list.len() != before
}

/// A friend's reaction onto one's own clip: theirs replaced, or taken out
/// for none. True when it changed anything.
pub fn react(
    reactions: &mut Vec<Reaction>,
    friend_id: &str,
    name: &str,
    emoji: Option<&str>,
    at: i64,
) -> bool {
    let before = reactions
        .iter()
        .find(|r| r.friend_id == friend_id)
        .map(|r| r.emoji.clone());
    if before.as_deref() == emoji {
        return false;
    }
    reactions.retain(|r| r.friend_id != friend_id);
    if let Some(emoji) = emoji {
        reactions.push(Reaction {
            friend_id: friend_id.to_owned(),
            name: name.to_owned(),
            emoji: emoji.to_owned(),
            at,
        });
    }
    true
}

/// "Chris reacted 😂 to your clip".
pub fn reacted_line(name: &str, emoji: &str, what: &str) -> String {
    format!("{name} reacted {emoji} to your {what}")
}

// --- Commands ------------------------------------------------------------------

/// Reacts to a clip from a friend, or takes the reaction back (`emoji` none).
#[tauri::command]
pub async fn share_react(
    app: AppHandle,
    clip_id: String,
    emoji: Option<String>,
) -> Result<(), String> {
    if emoji.as_deref().is_some_and(|e| !valid(e)) {
        return Err("That reaction isn't one of the five.".into());
    }
    let changed = {
        let state = app.state::<AppState>();
        crate::clips::with_library(&state.library, |library| {
            let clip = library
                .get(&clip_id)
                .map_err(|err| err.to_string())?
                .ok_or("That clip is gone.")?;
            let received = clip
                .received
                .ok_or("Only a clip from a friend takes a reaction.")?;
            if received.reaction == emoji {
                return Ok::<_, String>(None);
            }
            let next = Received {
                reaction: emoji.clone(),
                ..received
            };
            library
                .set_received(&clip_id, Some(&next))
                .map_err(|err| err.to_string())?;
            Ok(Some(next))
        })
        .ok_or("The clip database is not available.")??
    };
    let Some(received) = changed else {
        return Ok(());
    };
    crate::commands::announce_change(&app);
    let reactions = app.state::<Reactions>();
    {
        let mut list = reactions.pending.lock();
        put(
            &mut list,
            &received.friend_id,
            &received.offer,
            emoji.as_deref(),
            now_ms(),
        );
        save(&list);
    }
    reactions.nudge.notify_one();
    Ok(())
}

// --- Coming in ---------------------------------------------------------------------

/// A friend reacted to one of our clips (`Signal::ClipReaction`). Only a
/// clip whose offer went to that very friend takes it; the banner comes for a new
/// or changed reaction, not for one taken back or sent again.
pub fn came(app: &AppHandle, from: &str, offer: &str, emoji: Option<&str>) {
    if emoji.is_some_and(|e| !valid(e)) {
        log::info!("reactions: an unknown reaction from {from}");
        return;
    }
    // The server relays between friends only, and the offer has to have
    // gone to `from`: no list needed to trust it. Just after the start the
    // lists may not be in yet — the reaction must not be lost for a name.
    let name = crate::friends::friend_name(app, from).unwrap_or_else(|| "A friend".into());
    let state = app.state::<AppState>();
    let found = crate::clips::with_library(&state.library, |library| {
        let clip_id = library.sent_clip(offer, from).ok().flatten()?;
        let mut clip = library.get(&clip_id).ok().flatten()?;
        if !react(&mut clip.reactions, from, &name, emoji, now_ms()) {
            return None;
        }
        match library.set_reactions(&clip.id, &clip.reactions) {
            Ok(()) => Some(clip),
            Err(err) => {
                log::warn!("reactions: could not keep one: {err}");
                None
            }
        }
    })
    .flatten();
    let Some(clip) = found else {
        return;
    };
    crate::commands::announce_change(app);
    // One of the five, checked above: as the bundle keeps it.
    let Some(emoji) = emoji.and_then(|emoji| EMOJI.into_iter().find(|e| *e == emoji)) else {
        return;
    };
    let what = crate::share::noun(clip.screenshot, clip.recording);
    let line = reacted_line(&name, emoji, what);
    crate::friends::clip_alert(
        app,
        crate::friends::ClipNotice {
            event: crate::friends::ClipEvent::Reacted(emoji),
            id: format!("reaction-{offer}"),
            friend: from.to_owned(),
            who: name.clone(),
            title: line.clone(),
            detail: None,
            thumb: clip.thumb_path.clone(),
            avatar: None,
            toast: line,
            what,
        },
    );
}

/// The server could not pass one of our messages on; if it was a reaction,
/// it waits for the next try.
pub fn relay_failed(app: &AppHandle, reference: &str) {
    let Some(reactions) = app.try_state::<Reactions>() else {
        return;
    };
    failed(&mut reactions.pending.lock(), reference, now_ms());
}

// --- The loop ---------------------------------------------------------------------

/// At start: what waited from the last run, and the loop that sends it.
pub fn start(app: &AppHandle) {
    let pending = load();
    if !pending.is_empty() {
        log::info!("reactions: {} still waiting", pending.len());
    }
    *app.state::<Reactions>().pending.lock() = pending;
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            let reactions = app.state::<Reactions>();
            tokio::select! {
                _ = tokio::time::sleep(TICK) => {}
                _ = reactions.nudge.notified() => {
                    // A quick change of mind: one signal for the last choice.
                    tokio::time::sleep(Duration::from_millis(QUIET_MS as u64)).await;
                }
            }
            tick(&app);
        }
    });
}

fn tick(app: &AppHandle) {
    let reactions = app.state::<Reactions>();
    let now = now_ms();
    let friends: Vec<String> = {
        let mut list = reactions.pending.lock();
        if settle(&mut list, now) {
            save(&list);
        }
        list.iter().map(|p| p.friend_id.clone()).collect()
    };
    if friends.is_empty() || !crate::friends::connected(app) {
        return;
    }
    // Asked before the list is held: no lock is taken while another is.
    let online: std::collections::HashSet<String> = friends
        .into_iter()
        .filter(|friend| crate::friends::presence_of(app, friend).is_some())
        .collect();
    let mut list = reactions.pending.lock();
    for index in due(&list, now, |friend| online.contains(friend)) {
        let pending = &mut list[index];
        let message = uuid::Uuid::new_v4().simple().to_string();
        if crate::share::send_reaction(
            app,
            &pending.friend_id,
            &message,
            &pending.offer,
            pending.emoji.as_deref(),
        ) {
            pending.sent = Some((message, now));
        }
    }
}

fn path() -> std::path::PathBuf {
    crate::config::data_dir().join("reactions.json")
}

fn load() -> Vec<Pending> {
    let Ok(text) = std::fs::read_to_string(path()) else {
        return Vec::new();
    };
    parse(&text)
}

/// The file as written; anything unreadable is an empty list, never a crash.
fn parse(text: &str) -> Vec<Pending> {
    match serde_json::from_str::<Stored>(text) {
        Ok(stored) => stored.pending,
        Err(err) => {
            log::warn!("reactions: reactions.json could not be read: {err}");
            Vec::new()
        }
    }
}

fn save(list: &[Pending]) {
    let stored = Stored {
        pending: list.to_vec(),
    };
    let text = match serde_json::to_string_pretty(&stored) {
        Ok(text) => text,
        Err(err) => {
            log::warn!("reactions: could not write the list: {err}");
            return;
        }
    };
    let file = path();
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(err) = crate::config::write_synced(&file, &text) {
        log::warn!("reactions: could not save reactions.json: {err}");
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

    const T: i64 = 1_800_000_000_000;

    fn list_with(friend: &str, offer: &str, emoji: &str, at: i64) -> Vec<Pending> {
        let mut list = Vec::new();
        put(&mut list, friend, offer, Some(emoji), at);
        list
    }

    #[test]
    fn only_the_five_count() {
        for emoji in EMOJI {
            assert!(valid(emoji));
        }
        assert!(!valid("❤️"));
        assert!(!valid(""));
        assert!(!valid("😂😂"));
    }

    /// One reaction per clip: a change takes the place of the one waiting,
    /// even of one sent already, and starts the quiet wait again.
    #[test]
    fn only_the_latest_reaction_to_a_clip_waits() {
        let mut list = list_with("luca", "o1", "😂", T);
        put(&mut list, "luca", "o2", Some("🔥"), T);
        list[0].sent = Some(("m1".into(), T + 2_000));
        put(&mut list, "luca", "o1", Some("💀"), T + 3_000);
        assert_eq!(list.len(), 2);
        let o1 = list.iter().find(|p| p.offer == "o1").unwrap();
        assert_eq!(o1.emoji.as_deref(), Some("💀"));
        assert_eq!(o1.at, T + 3_000);
        assert!(o1.sent.is_none());
        // Taken back is a reaction of its own: none.
        put(&mut list, "luca", "o2", None, T + 4_000);
        assert_eq!(list.iter().find(|p| p.offer == "o2").unwrap().emoji, None);
        // The same offer id from someone else is another clip.
        put(&mut list, "marvin", "o1", Some("👍"), T);
        assert_eq!(list.len(), 3);
    }

    /// It goes once the friend is online and the choice has settled, one
    /// message at a time — and not after a week.
    #[test]
    fn a_reaction_waits_for_its_friend_to_be_online() {
        let list = list_with("luca", "o1", "😂", T);
        let online = |friend: &str| friend == "luca";
        let offline = |_: &str| false;
        assert!(due(&list, T + QUIET_MS, offline).is_empty());
        assert!(
            due(&list, T + QUIET_MS - 1, online).is_empty(),
            "still settling"
        );
        assert_eq!(due(&list, T + QUIET_MS, online), vec![0]);
        assert_eq!(due(&list, T + KEEP_MS - 1, online), vec![0]);
        assert!(due(&list, T + KEEP_MS, online).is_empty(), "a week old");

        let mut sent = list.clone();
        sent[0].sent = Some(("m1".into(), T + QUIET_MS));
        assert!(
            due(&sent, T + QUIET_MS + 1, online).is_empty(),
            "on its way"
        );

        // Never more than a few at once: the relay budget is shared.
        let mut many = Vec::new();
        for n in 0..10 {
            put(&mut many, "luca", &format!("o{n}"), Some("🔥"), T);
        }
        assert_eq!(due(&many, T + QUIET_MS, online).len(), PER_TICK);
    }

    /// The server only says when a relay failed: then it waits and goes
    /// again; without such word it got there after a while.
    #[test]
    fn a_reaction_is_kept_until_it_got_through() {
        let mut list = list_with("luca", "o1", "😂", T);
        list[0].sent = Some(("m1".into(), T + 2_000));
        assert!(!failed(&mut list, "other", T + 2_500));
        assert!(failed(&mut list, "m1", T + 2_500));
        assert!(list[0].sent.is_none());
        let online = |_: &str| true;
        assert!(due(&list, T + 2_500 + RETRY_MS - 1, online).is_empty());
        assert_eq!(due(&list, T + 2_500 + RETRY_MS, online), vec![0]);

        list[0].sent = Some(("m2".into(), T + 40_000));
        assert!(!settle(&mut list, T + 40_000 + SETTLE_MS - 1));
        assert_eq!(list.len(), 1);
        assert!(settle(&mut list, T + 40_000 + SETTLE_MS));
        assert!(list.is_empty());

        // Unsent and a week old: gone too.
        let mut old = list_with("luca", "o1", "😂", T);
        assert!(!settle(&mut old, T + KEEP_MS - 1));
        assert!(settle(&mut old, T + KEEP_MS));
        assert!(old.is_empty());
    }

    /// What waits outlasts a restart; what was on its way goes again.
    #[test]
    fn waiting_reactions_survive_a_restart() {
        let mut list = list_with("luca", "o1", "😂", T);
        put(&mut list, "marvin", "o2", None, T);
        list[0].sent = Some(("m1".into(), T));
        let text = serde_json::to_string(&Stored {
            pending: list.clone(),
        })
        .unwrap();
        let back = parse(&text);
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].emoji.as_deref(), Some("😂"));
        assert!(back[0].sent.is_none());
        assert_eq!(back[1].emoji, None);
        assert!(parse("not json").is_empty());
        assert_eq!(
            parse(r#"{"pending":[{"friendId":"a","offer":"b","at":1,"later":true}],"x":1}"#).len(),
            1
        );
    }

    /// The sender's side: one reaction per friend, replaced or taken back;
    /// the same one again changes nothing, so it makes no second banner.
    #[test]
    fn a_friend_has_one_reaction_on_a_clip() {
        let mut reactions = Vec::new();
        assert!(react(&mut reactions, "luca", "Luca", Some("😂"), T));
        assert!(!react(&mut reactions, "luca", "Luca", Some("😂"), T + 1));
        assert!(react(&mut reactions, "marvin", "Marvin", Some("🔥"), T));
        assert!(react(&mut reactions, "luca", "Luca", Some("💀"), T + 2));
        let luca: Vec<_> = reactions.iter().filter(|r| r.friend_id == "luca").collect();
        assert_eq!(luca.len(), 1);
        assert_eq!(luca[0].emoji, "💀");
        assert!(react(&mut reactions, "luca", "Luca", None, T + 3));
        assert!(!react(&mut reactions, "luca", "Luca", None, T + 4));
        assert_eq!(reactions.len(), 1);
        assert_eq!(reactions[0].friend_id, "marvin");
    }

    #[test]
    fn the_banner_says_who_and_what() {
        assert_eq!(
            reacted_line("Chris", "😂", "clip"),
            "Chris reacted 😂 to your clip"
        );
        assert_eq!(
            reacted_line("Chris", "🔥", "screenshot"),
            "Chris reacted 🔥 to your screenshot"
        );
    }
}
