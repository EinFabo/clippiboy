//! Say so over the game when recording breaks — and only then.
//!
//! The angriest complaints about clipping apps are "replay was off", "beep but
//! no clip" and "clip without sound": something broke mid-game and nobody
//! said a word. The opposite is just as bad: a banner over a match for
//! something that is no fault at all. So only hard failures count, never
//! silence — a muted microphone or a quiet game is normal, and WASAPI's
//! loopback sends nothing when nothing plays. A cause has to stand for a few
//! seconds before it is believed, and nothing counts while the app itself is
//! busy bringing the capture back, while the screen is locked, asleep or
//! dark, between games, or while the app is starting.
//!
//! The rule is pure: [`present`] reads one look at the state, [`Health`]
//! remembers what was said and when. `lib.rs` gathers the look on the
//! two-second tick and does the talking.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// How long a cause has to stand before it counts. Two or three looks at the
/// two-second cadence: whatever one look catches in passing is gone by then.
pub const HOLD: Duration = Duration::from_secs(6);

/// The same for a sound source. Longer: a source that failed to start is
/// tried again every ten seconds (`AudioEngine::retry_failed`), and one that
/// comes back on that try was never worth a banner.
pub const AUDIO_HOLD: Duration = Duration::from_secs(15);

/// Quiet after anything the app did itself or could not see through — a
/// restart, a start, the lock screen, a sleep, the display going dark, the
/// buffer coming on: whatever stands right after needs a moment to settle.
pub const GRACE: Duration = Duration::from_secs(20);

/// Nothing at all for this long after the app has started: the buffer, the
/// sources and the game detection are all still coming up.
pub const STARTUP: Duration = Duration::from_secs(30);

/// A cause is announced once until it clears, and even then at most once in
/// this long.
pub const REPEAT: Duration = Duration::from_secs(10 * 60);

/// What can break.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Cause {
    /// The buffer is off though it is meant to run and a game is in front.
    Buffer,
    /// The capture has delivered no picture since its recovery — see
    /// [`Check::video_stalled`].
    Video,
    /// This source (its id) cannot record: it failed to start, or its device
    /// is gone.
    Audio(String),
}

impl Cause {
    fn hold(&self) -> Duration {
        match self {
            Cause::Audio(_) => AUDIO_HOLD,
            _ => HOLD,
        }
    }
}

/// One look at the state, taken on the two-second tick.
#[derive(Debug, Clone, Default)]
pub struct Check {
    /// The app is bringing the capture up or back on its own right now: the
    /// automation's start, a watcher's restart, a restart for new settings.
    pub busy: bool,
    /// The session is locked, the secure desktop is in front, the machine
    /// just woke, or the display is off or its own restart is still owed.
    pub dark: bool,
    /// The buffer runs (`EngineStatus::buffer_active`).
    pub buffer_on: bool,
    /// The user started the buffer by hand and has not stopped it since.
    pub by_hand: bool,
    /// The automation stands back: the user stopped the buffer by hand (or
    /// the automation gave up after its failed starts, which said so).
    pub held_off: bool,
    /// "Start the buffer automatically" is on.
    pub auto_start: bool,
    /// … and only while a game runs.
    pub only_in_game: bool,
    /// The user is at a game (`GameTick::playing`).
    pub playing: bool,
    /// The ids of the sources that cannot record: switched on, not muted, and
    /// failed to start or their device is not connected.
    pub broken_audio: Vec<String>,
    /// The stall watch found the capture dead and its recovery did not bring
    /// it back: the restart was refused, or the fresh capture stayed dead.
    pub video_stalled: bool,
}

/// The causes that stand in `check`, before any holding or repeating.
///
/// "Meant to run" is the user's start, not stopped since, or the automatic
/// start the user did not stop by hand. A buffer stopped by hand never warns.
pub fn present(check: &Check) -> Vec<Cause> {
    if check.busy || check.dark {
        return Vec::new();
    }
    // Between games the automation keeps the buffer off, or runs it out for
    // half a minute: nothing in that is anybody's fault.
    if check.auto_start && check.only_in_game && !check.playing {
        return Vec::new();
    }
    let mut out = Vec::new();
    let meant_to_run = check.by_hand || (check.auto_start && !check.held_off);
    if !check.buffer_on && check.playing && meant_to_run {
        out.push(Cause::Buffer);
    }
    if check.buffer_on {
        if check.video_stalled {
            out.push(Cause::Video);
        }
        let mut broken = check.broken_audio.clone();
        broken.sort();
        broken.dedup();
        out.extend(broken.into_iter().map(Cause::Audio));
    }
    out
}

/// [`Check::broken_audio`]: the sources that failed to start (`errored`, the
/// engine's errors) or whose device is gone (`gone`, `audio::disconnected`) —
/// only those switched on and not muted. A muted source records silence
/// whatever its device does, and one switched off records nothing.
pub fn broken_audio(
    sources: &[crate::model::AudioSource],
    errored: &[String],
    gone: &[String],
) -> Vec<String> {
    sources
        .iter()
        .filter(|source| source.enabled && !source.muted)
        .filter(|source| errored.contains(&source.id) || gone.contains(&source.id))
        .map(|source| source.id.clone())
        .collect()
}

/// What the banner and the Overview's card say about `causes`: one line each
/// for the buffer and the picture, one for all the sources together, in that
/// order. `label` names a source by its id.
pub fn troubles(causes: &[Cause], label: impl Fn(&str) -> String) -> Vec<crate::model::Trouble> {
    use crate::model::{Trouble, TroubleCause};
    let mut out = Vec::new();
    if causes.contains(&Cause::Buffer) {
        out.push(Trouble {
            cause: TroubleCause::Buffer,
            title: "Replay buffer stopped".into(),
            detail: "It went off by itself \u{2014} start it again".into(),
        });
    }
    if causes.contains(&Cause::Video) {
        out.push(Trouble {
            cause: TroubleCause::Video,
            title: "Recording froze".into(),
            detail: "No new picture from the screen \u{2014} stop and start the buffer".into(),
        });
    }
    let mut names: Vec<String> = causes
        .iter()
        .filter_map(|cause| match cause {
            Cause::Audio(id) => Some(label(id)),
            _ => None,
        })
        .collect();
    if !names.is_empty() {
        names.sort();
        // The same words as the line at the buffer's start (`report_audio_trouble`).
        out.push(Trouble {
            cause: TroubleCause::Audio,
            title: "Audio source not recording".into(),
            detail: format!("{} \u{2014} see the mixer", names.join(", ")),
        });
    }
    out
}

/// The one banner for what is announced together: a single trouble as it is;
/// several share it, the first one's title and a line for each, since only one
/// banner stands at a time. `None` when there is nothing to say.
pub fn banner(troubles: &[crate::model::Trouble]) -> Option<crate::overlay::Banner> {
    use crate::model::TroubleCause;
    use crate::overlay::{Banner, BannerEvent};
    let (first, rest) = troubles.split_first()?;
    let event = match first.cause {
        TroubleCause::Buffer => BannerEvent::BufferStopped,
        TroubleCause::Video => BannerEvent::PictureFroze,
        TroubleCause::Audio => BannerEvent::AudioMissing,
    };
    let mut lines = vec![first.detail.clone()];
    for trouble in rest {
        lines.push(format!("{}: {}", trouble.title, trouble.detail));
    }
    Some(Banner::new(event, first.title.clone()).lines(&lines))
}

/// What one look decided.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Verdict {
    /// To say now, over the game: banner and error sound.
    pub announce: Vec<Cause>,
    /// To show on the Overview's status card: every cause that stands.
    pub showing: Vec<Cause>,
}

#[derive(Debug, Default)]
struct Memory {
    /// Since when the cause has stood this time; `None` while it does not.
    since: Option<Instant>,
    /// Announced, or noted as announced, since it last cleared.
    said: bool,
    /// When it was last announced.
    last: Option<Instant>,
}

/// What has been said about which cause, and when.
#[derive(Debug)]
pub struct Health {
    born: Instant,
    /// The last moment the app was busy, the screen dark, or the buffer came
    /// on — [`GRACE`] runs from here.
    calm_from: Option<Instant>,
    was_on: bool,
    causes: HashMap<Cause, Memory>,
}

impl Health {
    /// `born` is the app's start: nothing is said for [`STARTUP`] after it.
    pub fn new(born: Instant) -> Self {
        Self {
            born,
            calm_from: None,
            was_on: false,
            causes: HashMap::new(),
        }
    }

    /// One look. `warn` is the switch in Settings → Notifications: off, the
    /// card still shows what stands, and nothing is announced.
    pub fn check(&mut self, check: &Check, warn: bool, now: Instant) -> Verdict {
        if check.busy || check.dark || (check.buffer_on && !self.was_on) {
            self.calm_from = Some(now);
        }
        self.was_on = check.buffer_on;
        let starting = now.saturating_duration_since(self.born) < STARTUP;
        let settling = self
            .calm_from
            .is_some_and(|at| now.saturating_duration_since(at) < GRACE);
        if starting || settling {
            // Not seen, so not cleared either: a cause said before the lock
            // screen is not said again behind it. Its time starts over.
            for memory in self.causes.values_mut() {
                memory.since = None;
            }
            return Verdict::default();
        }

        let standing = present(check);
        for (cause, memory) in self.causes.iter_mut() {
            if !standing.contains(cause) {
                memory.since = None;
                memory.said = false;
            }
        }
        // What has cleared and is past repeating is forgotten.
        self.causes.retain(|_, memory| {
            memory.since.is_some()
                || memory.said
                || memory
                    .last
                    .is_some_and(|at| now.saturating_duration_since(at) < REPEAT)
        });

        let mut verdict = Verdict::default();
        for cause in standing {
            let hold = cause.hold();
            let memory = self.causes.entry(cause.clone()).or_default();
            let since = *memory.since.get_or_insert(now);
            if now.saturating_duration_since(since) < hold {
                continue;
            }
            verdict.showing.push(cause.clone());
            if memory.said {
                continue;
            }
            // A source or the picture lost with no game in front — a headset
            // switched off on the desktop — shows on the card, no more. It is
            // said once a game is on and it still stands.
            if !matches!(cause, Cause::Buffer) && !check.playing {
                continue;
            }
            memory.said = true;
            let rested = memory
                .last
                .is_none_or(|at| now.saturating_duration_since(at) >= REPEAT);
            if warn && rested {
                memory.last = Some(now);
                verdict.announce.push(cause);
            }
        }
        verdict
    }

    /// Something else already sounded the alarm for `cause` — a failed start's
    /// banner, the audio line at the buffer's start. Counts as said, so the
    /// same news does not come twice.
    pub fn noted(&mut self, cause: Cause, now: Instant) {
        let memory = self.causes.entry(cause).or_default();
        memory.said = true;
        memory.last = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// A buffer the automation runs, with the user at the game and nothing
    /// wrong.
    fn calm() -> Check {
        Check {
            buffer_on: true,
            auto_start: true,
            only_in_game: true,
            playing: true,
            ..Check::default()
        }
    }

    /// A `Health` past its start-up, and the moment that is.
    fn grown() -> (Health, Instant) {
        let born = Instant::now();
        let mut health = Health::new(born);
        let now = born + STARTUP;
        // The buffer came on before: its grace is over too.
        health.check(&calm(), true, now);
        (health, now + GRACE)
    }

    /// Looks every two seconds for `span`, starting at `from`; what was
    /// announced, in order, and the last verdict's `showing`.
    fn watch(
        health: &mut Health,
        check: &Check,
        from: Instant,
        span: Duration,
    ) -> (Vec<Cause>, Vec<Cause>) {
        let mut said = Vec::new();
        let mut showing = Vec::new();
        let mut at = from;
        while at <= from + span {
            let verdict = health.check(check, true, at);
            said.extend(verdict.announce);
            showing = verdict.showing;
            at += secs(2);
        }
        (said, showing)
    }

    // ---- what counts ----

    #[test]
    fn nothing_wrong_says_nothing() {
        assert!(present(&calm()).is_empty());
    }

    #[test]
    fn a_buffer_that_stopped_on_its_own_during_a_game_counts() {
        let check = Check {
            buffer_on: false,
            ..calm()
        };
        assert_eq!(present(&check), vec![Cause::Buffer]);
        // Running all the time (not only in game) and a game in front: the same.
        let always = Check {
            only_in_game: false,
            ..check.clone()
        };
        assert_eq!(present(&always), vec![Cause::Buffer]);
    }

    #[test]
    fn a_buffer_started_by_hand_that_went_off_counts_without_the_automation() {
        let check = Check {
            buffer_on: false,
            by_hand: true,
            auto_start: false,
            only_in_game: false,
            playing: true,
            ..Check::default()
        };
        assert_eq!(present(&check), vec![Cause::Buffer]);
    }

    #[test]
    fn a_buffer_off_away_from_a_game_does_not() {
        // By hand, but nobody is playing: nothing is being missed.
        let check = Check {
            buffer_on: false,
            by_hand: true,
            auto_start: false,
            only_in_game: false,
            playing: false,
            ..Check::default()
        };
        assert!(present(&check).is_empty());
    }

    #[test]
    fn a_broken_source_counts_while_the_buffer_runs() {
        let check = Check {
            broken_audio: vec!["mic".into(), "headset".into(), "mic".into()],
            ..calm()
        };
        assert_eq!(
            present(&check),
            vec![Cause::Audio("headset".into()), Cause::Audio("mic".into())]
        );
    }

    #[test]
    fn a_stalled_picture_counts_while_the_buffer_runs() {
        let check = Check {
            video_stalled: true,
            ..calm()
        };
        assert_eq!(present(&check), vec![Cause::Video]);
    }

    #[test]
    fn a_broken_source_is_one_that_is_on_and_heard() {
        use crate::model::{AudioSource, SourceKind, SourceRole};
        let source = |id: &str, enabled: bool, muted: bool| AudioSource {
            id: id.into(),
            label: id.into(),
            kind: SourceKind::Game,
            enabled,
            gain_db: 0.0,
            muted,
            solo: false,
            separate_track: false,
            role: SourceRole::default(),
            device_name: None,
        };
        let sources = vec![
            source("mic", true, false),
            source("muted", true, true),
            source("off", false, false),
            source("game", true, false),
            source("fine", true, false),
        ];
        let errored = vec!["game".to_string(), "muted".into(), "unknown".into()];
        let gone = vec!["mic".to_string(), "off".into()];
        assert_eq!(
            broken_audio(&sources, &errored, &gone),
            vec!["mic".to_string(), "game".into()]
        );
    }

    #[test]
    fn the_words_come_one_line_per_kind() {
        use crate::model::{Trouble, TroubleCause};
        let label = |id: &str| match id {
            "mic" => "Mic".to_string(),
            "headset" => "Headset".to_string(),
            other => other.to_string(),
        };
        let causes = [
            Cause::Audio("mic".into()),
            Cause::Video,
            Cause::Audio("headset".into()),
            Cause::Buffer,
        ];
        assert_eq!(
            troubles(&causes, label),
            vec![
                Trouble {
                    cause: TroubleCause::Buffer,
                    title: "Replay buffer stopped".into(),
                    detail: "It went off by itself \u{2014} start it again".into(),
                },
                Trouble {
                    cause: TroubleCause::Video,
                    title: "Recording froze".into(),
                    detail: "No new picture from the screen \u{2014} stop and start the buffer"
                        .into(),
                },
                Trouble {
                    cause: TroubleCause::Audio,
                    title: "Audio source not recording".into(),
                    detail: "Headset, Mic \u{2014} see the mixer".into(),
                },
            ]
        );
        assert!(troubles(&[], label).is_empty());
    }

    // ---- what never counts ----

    #[test]
    fn a_buffer_stopped_by_hand_never_warns() {
        let check = Check {
            buffer_on: false,
            held_off: true,
            ..calm()
        };
        assert!(present(&check).is_empty());
        let (mut health, now) = grown();
        let (said, showing) = watch(&mut health, &check, now, secs(60));
        assert!(said.is_empty() && showing.is_empty());
    }

    #[test]
    fn a_buffer_nobody_asked_for_never_warns() {
        let check = Check {
            buffer_on: false,
            auto_start: false,
            only_in_game: false,
            ..calm()
        };
        assert!(present(&check).is_empty());
    }

    #[test]
    fn nothing_counts_between_games_with_the_automatic_start() {
        let check = Check {
            playing: false,
            buffer_on: true,
            broken_audio: vec!["mic".into()],
            video_stalled: true,
            ..calm()
        };
        assert!(present(&check).is_empty());
        let off = Check {
            buffer_on: false,
            ..check
        };
        assert!(present(&off).is_empty());
    }

    #[test]
    fn nothing_counts_while_the_app_restarts_the_capture() {
        let check = Check {
            busy: true,
            buffer_on: false,
            broken_audio: vec!["mic".into()],
            ..calm()
        };
        assert!(present(&check).is_empty());
    }

    #[test]
    fn nothing_counts_behind_the_lock_screen_asleep_or_in_the_dark() {
        let check = Check {
            dark: true,
            buffer_on: false,
            ..calm()
        };
        assert!(present(&check).is_empty());
        let running = Check {
            dark: true,
            broken_audio: vec!["mic".into()],
            video_stalled: true,
            ..calm()
        };
        assert!(present(&running).is_empty());
    }

    #[test]
    fn silence_is_no_cause() {
        // A muted or quiet source is simply not handed in as broken: the look
        // has no field for levels at all, and a calm one says nothing.
        assert!(present(&calm()).is_empty());
    }

    #[test]
    fn audio_and_video_need_a_running_buffer() {
        let check = Check {
            buffer_on: false,
            held_off: true,
            broken_audio: vec!["mic".into()],
            video_stalled: true,
            ..calm()
        };
        assert!(present(&check).is_empty());
    }

    // ---- holding, grace and repeating ----

    #[test]
    fn nothing_is_said_while_the_app_is_starting() {
        let born = Instant::now();
        let mut health = Health::new(born);
        let broken = Check {
            buffer_on: false,
            ..calm()
        };
        let (said, showing) = watch(&mut health, &broken, born, STARTUP - secs(2));
        assert!(said.is_empty() && showing.is_empty());
    }

    #[test]
    fn a_cause_is_said_once_it_has_held() {
        let (mut health, now) = grown();
        let broken = Check {
            buffer_on: false,
            ..calm()
        };
        assert!(health.check(&broken, true, now).announce.is_empty());
        assert!(health
            .check(&broken, true, now + secs(4))
            .announce
            .is_empty());
        let verdict = health.check(&broken, true, now + HOLD);
        assert_eq!(verdict.announce, vec![Cause::Buffer]);
        assert_eq!(verdict.showing, vec![Cause::Buffer]);
    }

    #[test]
    fn a_blip_shorter_than_the_hold_is_never_said() {
        let (mut health, now) = grown();
        let broken = Check {
            buffer_on: false,
            ..calm()
        };
        health.check(&broken, true, now);
        health.check(&broken, true, now + secs(2));
        // Back before the hold was up: the buffer coming on brings its grace.
        let (said, _) = watch(&mut health, &calm(), now + secs(4), secs(60));
        assert!(said.is_empty());
    }

    #[test]
    fn a_source_gets_a_retry_before_it_is_said() {
        let (mut health, now) = grown();
        let broken = Check {
            broken_audio: vec!["mic".into()],
            ..calm()
        };
        let (said, _) = watch(&mut health, &broken, now, AUDIO_HOLD - secs(2));
        assert!(
            said.is_empty(),
            "the ten-second retry may still bring it back"
        );
        let verdict = health.check(&broken, true, now + AUDIO_HOLD);
        assert_eq!(verdict.announce, vec![Cause::Audio("mic".into())]);
    }

    #[test]
    fn a_standing_cause_is_said_once() {
        let (mut health, now) = grown();
        let broken = Check {
            buffer_on: false,
            ..calm()
        };
        let (said, showing) = watch(&mut health, &broken, now, secs(30 * 60));
        assert_eq!(said, vec![Cause::Buffer]);
        assert_eq!(showing, vec![Cause::Buffer], "the card goes on showing it");
    }

    #[test]
    fn a_cause_that_comes_back_waits_out_ten_minutes() {
        let (mut health, now) = grown();
        let broken = Check {
            broken_audio: vec!["mic".into()],
            ..calm()
        };
        let (said, _) = watch(&mut health, &broken, now, secs(20));
        assert_eq!(said.len(), 1);
        // Plugged back in, and out again two minutes later.
        watch(&mut health, &calm(), now + secs(22), secs(100));
        let (again, showing) = watch(&mut health, &broken, now + secs(124), secs(60));
        assert!(again.is_empty(), "within ten minutes of the last one");
        assert_eq!(showing, vec![Cause::Audio("mic".into())]);
        // Cleared again, and back after the ten minutes are up: said.
        watch(&mut health, &calm(), now + secs(190), secs(10));
        let (late, _) = watch(&mut health, &broken, now + REPEAT + secs(10), secs(20));
        assert_eq!(late, vec![Cause::Audio("mic".into())]);
    }

    #[test]
    fn each_source_is_its_own_cause() {
        let (mut health, now) = grown();
        let mic = Check {
            broken_audio: vec!["mic".into()],
            ..calm()
        };
        let (said, _) = watch(&mut health, &mic, now, secs(20));
        assert_eq!(said, vec![Cause::Audio("mic".into())]);
        let both = Check {
            broken_audio: vec!["mic".into(), "headset".into()],
            ..calm()
        };
        let (more, _) = watch(&mut health, &both, now + secs(22), secs(20));
        assert_eq!(more, vec![Cause::Audio("headset".into())]);
    }

    #[test]
    fn a_restart_by_the_app_gets_its_grace() {
        let (mut health, now) = grown();
        let busy = Check {
            busy: true,
            buffer_on: false,
            ..calm()
        };
        watch(&mut health, &busy, now, secs(6));
        // The restart failed and left the buffer off: quiet for the grace,
        // then said.
        let broken = Check {
            buffer_on: false,
            ..calm()
        };
        let after = now + secs(6);
        let (said, _) = watch(&mut health, &broken, after + secs(2), GRACE - secs(4));
        assert!(said.is_empty());
        let (said, _) = watch(&mut health, &broken, after + GRACE, HOLD);
        assert_eq!(said, vec![Cause::Buffer]);
    }

    #[test]
    fn a_cause_said_before_the_lock_screen_is_not_said_again_behind_it() {
        let (mut health, now) = grown();
        let broken = Check {
            broken_audio: vec!["mic".into()],
            ..calm()
        };
        let (said, _) = watch(&mut health, &broken, now, secs(20));
        assert_eq!(said.len(), 1);
        let locked = Check {
            dark: true,
            ..broken.clone()
        };
        watch(&mut health, &locked, now + secs(22), secs(20 * 60));
        // Unlocked an hour later — well past ten minutes — and the mic is
        // still gone: it never cleared, so it is not news.
        let back = now + secs(22 + 20 * 60 + 2);
        let (again, showing) = watch(&mut health, &broken, back, secs(60));
        assert!(again.is_empty());
        assert_eq!(showing, vec![Cause::Audio("mic".into())]);
    }

    #[test]
    fn the_buffer_coming_on_gets_its_grace() {
        let (mut health, now) = grown();
        let off = Check {
            buffer_on: false,
            held_off: true,
            ..calm()
        };
        watch(&mut health, &off, now, secs(10));
        // Started, and a source does not come up: the start's own line covers
        // the first seconds.
        let broken = Check {
            broken_audio: vec!["mic".into()],
            ..calm()
        };
        let on = now + secs(12);
        let (early, _) = watch(&mut health, &broken, on, GRACE - secs(2));
        assert!(early.is_empty());
        let (said, _) = watch(&mut health, &broken, on + GRACE, AUDIO_HOLD + secs(2));
        assert_eq!(said, vec![Cause::Audio("mic".into())]);
    }

    #[test]
    fn switched_off_it_shows_on_the_card_and_says_nothing() {
        let (mut health, now) = grown();
        let broken = Check {
            buffer_on: false,
            ..calm()
        };
        let mut at = now;
        let mut showing = Vec::new();
        while at <= now + secs(60) {
            let verdict = health.check(&broken, false, at);
            assert!(verdict.announce.is_empty());
            showing = verdict.showing;
            at += secs(2);
        }
        assert_eq!(showing, vec![Cause::Buffer]);
    }

    #[test]
    fn a_banner_already_shown_counts_as_said() {
        let (mut health, now) = grown();
        // "Buffer will not start" over the game, from the failed restart.
        health.noted(Cause::Buffer, now);
        let broken = Check {
            buffer_on: false,
            ..calm()
        };
        let (said, showing) = watch(&mut health, &broken, now, secs(60));
        assert!(said.is_empty());
        assert_eq!(showing, vec![Cause::Buffer]);
    }

    #[test]
    fn a_source_lost_on_the_desktop_shows_but_is_not_announced() {
        let (mut health, now) = grown();
        // Between games, the automation not tied to one: a headset switched
        // off at the desktop is nobody's alarm.
        let off_the_game = Check {
            only_in_game: false,
            playing: false,
            broken_audio: vec!["mic".into()],
            ..calm()
        };
        let (said, showing) = watch(&mut health, &off_the_game, now, secs(60));
        assert!(said.is_empty());
        assert_eq!(showing, vec![Cause::Audio("mic".into())]);
        // A game comes on and the mic is still gone: now it is said.
        let in_game = Check {
            playing: true,
            ..off_the_game
        };
        let verdict = health.check(&in_game, true, now + secs(62));
        assert_eq!(verdict.announce, vec![Cause::Audio("mic".into())]);
    }

    #[test]
    fn a_source_blip_shorter_than_the_audio_hold_is_never_said() {
        let (mut health, now) = grown();
        let broken = Check {
            broken_audio: vec!["mic".into()],
            ..calm()
        };
        watch(&mut health, &broken, now, AUDIO_HOLD - secs(2));
        // Back just before the hold was up: the timer starts over.
        health.check(&calm(), true, now + AUDIO_HOLD);
        let (said, _) = watch(
            &mut health,
            &broken,
            now + AUDIO_HOLD + secs(2),
            AUDIO_HOLD - secs(4),
        );
        assert!(said.is_empty(), "the hold counts from the second break");
        let verdict = health.check(&broken, true, now + AUDIO_HOLD + secs(2) + AUDIO_HOLD);
        assert_eq!(verdict.announce, vec![Cause::Audio("mic".into())]);
    }

    #[test]
    fn a_warning_does_come_once_start_up_is_over() {
        let born = Instant::now();
        let mut health = Health::new(born);
        let broken = Check {
            buffer_on: false,
            ..calm()
        };
        let (early, _) = watch(&mut health, &broken, born, STARTUP - secs(2));
        assert!(early.is_empty());
        let (said, _) = watch(&mut health, &broken, born + STARTUP, GRACE + HOLD);
        assert_eq!(said, vec![Cause::Buffer]);
    }

    #[test]
    fn two_causes_at_once_share_one_banner() {
        let troubles = troubles(&[Cause::Video, Cause::Audio("mic".into())], |_| {
            "Mic".into()
        });
        let both = banner(&troubles).unwrap();
        assert_eq!(both.title, "Recording froze");
        assert_eq!(both.event, crate::overlay::BannerEvent::PictureFroze);
        // A line each.
        let detail = both.detail.unwrap();
        let (_, second) = detail.split_once('\n').unwrap();
        assert!(
            second.starts_with("Audio source not recording: Mic"),
            "{second}"
        );
        let one = troubles_of_one();
        assert_eq!(banner(&one).unwrap().detail, Some(one[0].detail.clone()));
        assert!(banner(&[]).is_none());
    }

    fn troubles_of_one() -> Vec<crate::model::Trouble> {
        troubles(&[Cause::Buffer], |id| id.to_string())
    }
}
