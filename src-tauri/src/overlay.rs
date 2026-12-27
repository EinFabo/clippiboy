//! The banner shown over the game — Medal/ShadowPlay style.
//!
//! Technically a second window: borderless, transparent, always on top, taking
//! no focus and catching no mouse clicks. As long as there is nothing to show,
//! it stays hidden.
//!
//! The limit: over a game in *exclusive* fullscreen a WebView2 window cannot
//! draw — that would need a present hook inside the game process, and that is
//! exactly what ClippiBoy deliberately does not do. In borderless fullscreen and
//! in windowed mode, so in practically every current game, it works.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use tauri::{Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

use crate::model::{OverlayConfig, OverlayCorner};
use crate::state::AppState;

pub const LABEL: &str = "overlay";

// A little larger than the card: the outline's glow needs margin, otherwise the
// window edge clips it.
const WIDTH: f64 = 416.0;
const HEIGHT: f64 = 128.0;
const MARGIN: f64 = 24.0;

/// What the webview is started with.
///
/// Chromium — and with it WebView2 — stops drawing a window that is hidden or
/// completely covered by another one, and backgrounds its renderer. That is
/// exactly this window's life: hidden between banners, and over a fullscreen
/// game covered as well. Waking up costs frames, and a banner that runs for two
/// seconds can be over before the first one arrives; that is why it used to
/// appear only sometimes. The three switches keep the drawing going. wry's
/// default list has to be carried along, otherwise the mini menu and SmartScreen
/// come back with it.
///
/// Dazu `--disable-gpu`: alles, was über dem Spiel steht, zeichnet auf der CPU.
/// Ein Spiel ohne FPS-Grenze hat bei der GPU immer ein paar Bilder in der
/// Schlange, und jeder Auftrag von WebView2 reiht sich dahinter ein, ganz gleich
/// wie klein — Konsole und Player ruckelten, sobald das Spiel die Karte ganz
/// auslastete, und liefen glatt mit FPS-Grenze. Eine höhere Scheduler-Klasse für
/// den GPU-Prozess (*High*) half nur ab und an, *Realtime* verlangt Adminrechte.
/// Ohne GPU rastert Chromium mit WARP; auf die Karte kommt nur noch das
/// Zusammensetzen durch den DWM, und das läuft ohnehin vorn. Die Clips sind
/// H.264, das dekodiert Chromium auch ohne GPU.
///
/// Das Hauptfenster behält die GPU und darum seine eigenen Argumente in
/// `tauri.conf.json`. Webviews mit verschiedenen Argumenten brauchen getrennte
/// Datenordner, sonst startet die zweite nicht — siehe `DATA_DIR`.
pub(crate) const BROWSER_ARGS: &str = concat!(
    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion",
    " --disable-backgrounding-occluded-windows",
    " --disable-renderer-backgrounding",
    " --disable-gpu",
);

/// Der Datenordner von Banner und Konsole, neben dem `EBWebView` des
/// Hauptfensters. Beide teilen sich damit einen Browser-Prozess, der keine GPU
/// anfasst. Keins der Fenster legt etwas im Browser-Speicher ab, getrennt geht
/// also nichts verloren.
pub(crate) fn data_dir(app: &tauri::AppHandle) -> Option<std::path::PathBuf> {
    app.path()
        .app_local_data_dir()
        .ok()
        .map(|dir| dir.join("EBWebView-overlay"))
}

/// How long the webview gets between the window appearing and the banner being
/// sent, when it was hidden until then. The window is transparent and still
/// empty during it, so nothing is to be seen — the pause only means the first
/// frame falls inside the banner's lifetime instead of after it.
const WAKE_MS: u64 = 150;

/// How long the window outlasts the banner's time: the exit runs up to 480 ms,
/// and the page may have got its banner `WAKE_MS` late. Hidden too early, the
/// window would cut the exit off; a moment too long, it stands there empty.
const EXIT_MS: u64 = 900;

/// How long a note of the app's own waits behind an error that has just come
/// up. The last banner wins otherwise, and "Moment marked" would wipe out why
/// nothing is being recorded before it was read.
const ERROR_FIRST_MS: u64 = 2500;

/// Which kind of message — decides which switch in the settings turns it off,
/// and how long it stands at least.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BannerKind {
    Clip,
    Screenshot,
    Recording,
    Buffer,
    Error,
    /// A note from the app itself.
    Info,
    /// Everything about a friend.
    Friend,
}

/// What happened. The page draws every one of these in its own way, and it is
/// how it knows that a banner goes on from the one standing — "Saving clip…"
/// turns into "Clip saved" instead of making way for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BannerEvent {
    ClipSaving,
    ClipSaved,
    ClipFailed,
    /// Quitting waits for a clip.
    ClipFinishing,
    /// Quitting waits for the passes over the library.
    UpkeepFinishing,
    MomentMarked,
    MarkerFailed,
    ShotTaking,
    ShotSaved,
    ShotFailed,
    RecordingStarted,
    RecordingSaving,
    RecordingSaved,
    RecordingWontStart,
    RecordingFailed,
    /// The encoder gave up under it.
    RecordingBroke,
    /// Stopped while it still fit on the drive.
    RecordingCutShort,
    BufferOn,
    BufferOff,
    BufferWontStart,
    BufferRestarted,
    ScreenResized,
    ScreenMoved,
    BufferStopped,
    PictureFroze,
    AudioMissing,
    AudioMismatch,
    CaptureBroke,
    CameraStopped,
    EncoderFailing,
    DriveFilling,
    DriveFull,
    SettingsUnreadable,
    ConsoleBlocked,
    KeepsRunning,
    HotkeysBlocked,
    FriendOnline,
    FriendPlays,
    FriendRequest,
    FriendAccepted,
    /// Friends without a request, through a group link.
    FriendsNow,
    ClipOffered,
    ClipArrived,
    ClipDelivered,
    ClipDeclined,
    ClipUnanswered,
    ClipUndelivered,
    /// It waited for a friend who never came online.
    ClipExpired,
    ClipReaction,
    /// Several clip notices in one.
    ClipBundle,
}

impl BannerEvent {
    pub fn kind(self) -> BannerKind {
        use BannerEvent::*;
        match self {
            ClipSaving | ClipSaved | ClipFinishing | UpkeepFinishing => BannerKind::Clip,
            ShotTaking | ShotSaved => BannerKind::Screenshot,
            RecordingStarted | RecordingSaving | RecordingSaved => BannerKind::Recording,
            BufferOn | BufferOff => BannerKind::Buffer,
            MomentMarked | BufferRestarted | ScreenResized | ScreenMoved | ConsoleBlocked
            | KeepsRunning | HotkeysBlocked => BannerKind::Info,
            ClipFailed | MarkerFailed | ShotFailed | RecordingWontStart | RecordingFailed
            | RecordingBroke | RecordingCutShort | BufferWontStart | BufferStopped
            | PictureFroze | AudioMissing | AudioMismatch | CaptureBroke | CameraStopped
            | EncoderFailing | DriveFilling | DriveFull | SettingsUnreadable => BannerKind::Error,
            FriendOnline | FriendPlays | FriendRequest | FriendAccepted | FriendsNow
            | ClipOffered | ClipArrived | ClipDelivered | ClipDeclined | ClipUnanswered
            | ClipUndelivered | ClipExpired | ClipReaction | ClipBundle => BannerKind::Friend,
        }
    }

    /// The quiet friend notices: shorter, and never in the way of a banner
    /// that matters more.
    fn is_notice(self) -> bool {
        matches!(self, BannerEvent::FriendOnline | BannerEvent::FriendPlays)
    }

    /// For a banner that says something is under way: how long it stands at
    /// most. It stays until its result takes over; this is for a result that
    /// never comes. The page is told the same number, so neither side is left
    /// with it. Writing out a long recording takes minutes, a clip seconds, and
    /// quitting waits no longer than `QUIT_WAIT`.
    fn works_for(self) -> Option<u32> {
        match self {
            BannerEvent::ClipSaving | BannerEvent::ShotTaking => Some(60_000),
            BannerEvent::ClipFinishing | BannerEvent::UpkeepFinishing => Some(30_000),
            BannerEvent::RecordingSaving => Some(600_000),
            _ => None,
        }
    }

    /// Whether this is the result `working` stands there waiting for.
    fn answers(self, working: BannerEvent) -> bool {
        use BannerEvent::*;
        match working {
            ClipSaving | ClipFinishing => matches!(self, ClipSaved | ClipFailed),
            ShotTaking => matches!(self, ShotSaved | ShotFailed),
            RecordingSaving => matches!(self, RecordingSaved | RecordingFailed),
            _ => false,
        }
    }

    /// Whether `detail` names the console's hotkey: the page sets it off from
    /// the text around it.
    fn names_hotkey(self) -> bool {
        use BannerEvent::*;
        matches!(
            self,
            MomentMarked
                | FriendRequest
                | ClipOffered
                | ClipUnanswered
                | ClipUndelivered
                | ClipBundle
        )
    }

    /// How long the banner stands when the settings say `set`.
    ///
    /// Errors stay longer, otherwise they are simply missed while playing; an
    /// offer from a friend waits for an answer, so it has to be read. The
    /// notices are the other way round: said, and gone. So is a marker — it
    /// comes in the middle of a fight.
    fn stands_for(self, set: u32) -> u32 {
        if let Some(most) = self.works_for() {
            return most;
        }
        match self {
            BannerEvent::FriendOnline => 3000,
            BannerEvent::FriendPlays => 4500,
            BannerEvent::MomentMarked => set.min(2500),
            _ => match self.kind() {
                BannerKind::Error => set.max(6000),
                BannerKind::Friend => set.max(7000),
                _ => set,
            },
        }
    }

    /// How long the quiet friend notices stay away from it. Not for as long as
    /// something is under way: a long recording takes minutes to write out, and
    /// after its normal time nobody waits for that banner any more.
    fn keeps_quiet_for(self, set: u32) -> u32 {
        if self.works_for().is_some() {
            set
        } else {
            self.stands_for(set)
        }
    }

    fn wanted(self, config: &OverlayConfig) -> bool {
        config.enabled
            && match self.kind() {
                BannerKind::Clip => config.on_clip_saved,
                BannerKind::Buffer => config.on_buffer_toggle,
                BannerKind::Error => config.on_error,
                BannerKind::Screenshot => config.on_screenshot,
                BannerKind::Recording => config.on_recording,
                BannerKind::Info | BannerKind::Friend => true,
            }
    }
}

/// One banner: what happened, the words for it, and the parts of those words
/// the page has to know apart — it shortens a long game or name rather than
/// what is said about it, and some of them are drawn as a sign of their own.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Banner {
    pub(crate) event: BannerEvent,
    pub(crate) title: String,
    /// More than one line only from [`Banner::lines`].
    pub(crate) detail: Option<String>,
    thumb_path: Option<String>,
    /// The game as it stands in `detail`.
    game: Option<String>,
    /// How long the clip is, or how much the buffer keeps.
    seconds: Option<u32>,
    /// The friend as they stand in `title` or `detail`; never in streamer mode.
    name: Option<String>,
    /// Their picture (a Discord URL); never in streamer mode.
    avatar: Option<String>,
    /// The console's hotkey as it stands in `detail`.
    hotkey: Option<String>,
    /// How many clips, friends or reactions it is about.
    count: Option<u32>,
    emoji: Option<String>,
    /// One of several clips waits for an answer.
    offer: bool,
    /// Everybody named in the text, for streamer mode to hide.
    #[serde(skip)]
    people: Vec<String>,
    /// Filled in on the way out, from here on.
    duration_ms: u32,
    /// The shortest standing time is set: the build-up has to hurry.
    brisk: bool,
    /// The half cards hug the screen edge this corner is on, and the badge
    /// leans into it.
    corner: OverlayCorner,
}

impl Banner {
    pub fn new(event: BannerEvent, title: impl Into<String>) -> Self {
        Self {
            event,
            title: title.into(),
            detail: None,
            thumb_path: None,
            game: None,
            seconds: None,
            name: None,
            avatar: None,
            hotkey: None,
            count: None,
            emoji: None,
            offer: false,
            people: Vec::new(),
            duration_ms: 0,
            brisk: false,
            corner: OverlayCorner::BottomRight,
        }
    }

    /// The line under the title. Errors from ffmpeg run over several lines;
    /// here they become one, and the page breaks it where it has to.
    pub fn detail(mut self, text: impl Into<String>) -> Self {
        let one = one_line(&text.into());
        self.detail = (!one.is_empty()).then_some(one);
        self
    }

    /// Like [`Banner::detail`], for what is best read as a line each.
    pub fn lines(mut self, lines: &[String]) -> Self {
        self.detail = (!lines.is_empty()).then(|| lines.join("\n"));
        self
    }

    pub fn thumb(mut self, path: Option<String>) -> Self {
        self.thumb_path = path;
        self
    }

    /// "Carrot Planet · 32 s", or what stands behind the dot alone without a
    /// game.
    pub fn in_game(mut self, game: Option<String>, rest: impl std::fmt::Display) -> Self {
        self = match &game {
            Some(game) => self.detail(format!("{game} · {rest}")),
            None => self.detail(rest.to_string()),
        };
        self.game(game)
    }

    /// The game, where the detail names it in words of its own.
    pub fn game(mut self, game: Option<String>) -> Self {
        // As the detail has it.
        self.game = game.map(|game| one_line(&game));
        self
    }

    pub fn seconds(mut self, seconds: u32) -> Self {
        self.seconds = Some(seconds);
        self
    }

    /// The friend it is about. In streamer mode "a friend" stands in the text
    /// instead, and the picture stays away.
    pub fn friend(mut self, name: &str, avatar: Option<String>) -> Self {
        self.name = (!name.trim().is_empty()).then(|| name.trim().to_owned());
        self.people.push(name.to_owned());
        self.avatar = avatar;
        self
    }

    /// Others named in the text.
    pub fn also(mut self, names: &[&str]) -> Self {
        self.people
            .extend(names.iter().map(|name| (*name).to_owned()));
        self
    }

    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count as u32);
        self
    }

    pub fn emoji(mut self, emoji: impl Into<String>) -> Self {
        let emoji: String = emoji.into();
        self.emoji = (!emoji.is_empty()).then_some(emoji);
        self
    }

    pub fn offer(mut self, offer: bool) -> Self {
        self.offer = offer;
        self
    }

    /// As it goes over a stream: no name, no picture of anybody.
    fn masked(mut self) -> Self {
        // The title has a name as it is, the detail with its spaces folded.
        let mut names: Vec<String> = self
            .people
            .iter()
            .flat_map(|name| [name.trim().to_owned(), one_line(name)])
            .collect();
        // "Kim Lee" before "Kim", or the "Lee" would stay.
        names.sort_unstable_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        names.dedup();
        for name in &names {
            self.title = crate::streamer::mask_name(&self.title, name);
            self.detail = self
                .detail
                .map(|text| crate::streamer::mask_name(&text, name));
        }
        self.name = None;
        self.avatar = None;
        self
    }
}

/// Every run of white space, line breaks too, as one space.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What stands in the window right now.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Standing {
    ticket: u64,
    event: BannerEvent,
    since: u64,
    /// The banner's time and its exit.
    until: u64,
    /// Until when the friend notices stay away.
    quiet_until: u64,
}

/// What becomes of a banner that wants up.
#[derive(Debug, PartialEq)]
enum Turn {
    /// Now, under this ticket.
    Now(u64),
    /// Not before that time: an error has only just come up.
    Later { at: u64, ticket: u64 },
    /// Not at all.
    Never,
}

/// Who has the window. One banner at a time, the last one wins — apart from
/// the friend notices, which stay away from anything that matters more, and
/// the app's own notes, which let an error be read first.
///
/// All times in ms, as `now_ms` counts them.
#[derive(Debug, Default)]
struct Board {
    /// Counts the banners, so a late order does not clear away one that has
    /// appeared in the meantime.
    tickets: u64,
    standing: Option<Standing>,
    /// Until the webview has woken up after the window was hidden.
    awake_at: u64,
}

impl Board {
    fn ask(&mut self, event: BannerEvent, set: u32, now: u64) -> Turn {
        if let Some(standing) = self.standing.filter(|standing| now < standing.until) {
            if event.is_notice() && now < standing.quiet_until {
                return Turn::Never;
            }
            let read = standing.since + ERROR_FIRST_MS;
            if event.kind() == BannerKind::Info
                && standing.event.kind() == BannerKind::Error
                && now < read
            {
                self.tickets += 1;
                return Turn::Later {
                    at: read,
                    ticket: self.tickets,
                };
            }
        }
        self.tickets += 1;
        let ticket = self.tickets;
        let quiet_until = if event.is_notice() {
            0
        } else {
            now + u64::from(event.keeps_quiet_for(set)) + EXIT_MS
        };
        self.standing = Some(Standing {
            ticket,
            event,
            since: now,
            until: now + u64::from(event.stands_for(set)) + EXIT_MS,
            quiet_until,
        });
        Turn::Now(ticket)
    }

    /// Whether nothing newer has asked since `ticket` was given out.
    fn newest(&self, ticket: u64) -> bool {
        self.tickets == ticket
    }

    /// Whether the banner under `ticket` still has the window. One that waits
    /// its turn behind an error leaves the error standing.
    fn holds(&self, ticket: u64) -> bool {
        self.standing.is_some_and(|s| s.ticket == ticket)
    }

    /// Whether what stands is in its last moments.
    fn ending(&self, now: u64) -> bool {
        self.standing.is_none_or(|s| s.until <= now + EXIT_MS)
    }

    /// Takes the standing banner down early if it says something is under way
    /// and `over` says that is so no more. True if the page has to be told.
    fn settle(&mut self, over: impl Fn(BannerEvent) -> bool, now: u64) -> bool {
        match &mut self.standing {
            Some(standing)
                if standing.event.works_for().is_some()
                    && now + EXIT_MS < standing.until
                    && over(standing.event) =>
            {
                standing.until = now + EXIT_MS;
                standing.quiet_until = 0;
                true
            }
            _ => false,
        }
    }
}

static BOARD: Mutex<Board> = Mutex::new(Board {
    tickets: 0,
    standing: None,
    awake_at: 0,
});

/// Whoever waits for a banner's time to run out hears of a change here.
static CHANGED: Condvar = Condvar::new();

/// Is the recording badge standing? While it is, the window stays up after a
/// banner instead of hiding — the badge lives in the same window.
static BADGE: AtomicBool = AtomicBool::new(false);

/// Since the first banner, on a clock that nobody sets: with the time of day a
/// banner stood too long when Windows put it back.
fn now_ms() -> u64 {
    static BEGAN: OnceLock<Instant> = OnceLock::new();
    BEGAN.get_or_init(Instant::now).elapsed().as_millis() as u64
}

/// Create the overlay window. Called once at startup.
pub fn create(app: &tauri::AppHandle) {
    if app.get_webview_window(LABEL).is_some() {
        return;
    }
    let mut builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("overlay.html".into()));
    if let Some(dir) = data_dir(app) {
        builder = builder.data_directory(dir);
    }
    let window = builder
        .title("ClippiBoy Overlay")
        .inner_size(WIDTH, HEIGHT)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        // Keeps the banner drawing, and off the GPU — see `BROWSER_ARGS`.
        .additional_browser_args(BROWSER_ARGS)
        // The banner belongs on the screen, not in the clip. Windows excludes a
        // window with this display affinity from every screen capture — including
        // Windows.Graphics.Capture, which is what records here. As a result it is
        // only visible live.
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
            // Clicks pass through the window into the game.
            if let Err(err) = window.set_ignore_cursor_events(true) {
                log::warn!("Overlay bleibt klickbar: {err}");
            }
            // Place it once now: nothing should be computed or moved when it
            // fades in.
            reposition(app);
        }
        Err(err) => log::error!("could not create the overlay window: {err}"),
    }
}

/// Wait until the window under `label` is gone, so a new one may take the
/// label. `destroy` only asks the event loop; never call this on its thread.
pub(crate) fn wait_gone(app: &tauri::AppHandle, label: &str) -> bool {
    for _ in 0..60 {
        if app.get_webview_window(label).is_none() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    false
}

/// Make the banner window anew, after the graphics adapters changed under it.
///
/// A driver update or a graphics reset while ClippiBoy ran left the banner a
/// black box until the next start: the transparent webview had lost what it
/// draws through. A new window starts on the new device. Off the event loop's
/// thread — see [`wait_gone`].
pub fn recreate(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        if let Err(err) = window.destroy() {
            log::warn!("overlay: could not close the old window: {err}");
            return;
        }
    }
    if !wait_gone(app, LABEL) {
        log::warn!("overlay: the old window did not go away \u{2014} keeping it");
        return;
    }
    create(app);
    // The REC badge lives in the window; the new one has to be told.
    if BADGE.load(Ordering::SeqCst) {
        set_recording(app, true);
    }
    log::info!("overlay: window made anew");
}

/// Show or take down the badge that stands for the whole recording.
///
/// The window is the banner's; the page decides what it draws in it (see
/// `Overlay.tsx`). All that is needed here is keeping it up, and out of the
/// way of the banner's own hide timer.
pub fn set_recording(app: &tauri::AppHandle, recording: bool) {
    let config = app.state::<AppState>().config_snapshot().overlay;
    let wanted = recording && config.enabled && config.rec_badge;
    BADGE.store(wanted, Ordering::SeqCst);
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    // Also on the way down: whoever draws the badge has to know the corner
    // and whether it is switched on at all.
    announce(&window, &config);
    if wanted {
        if let Err(err) = place(&window, &config) {
            log::warn!("could not position the overlay: {err}");
        }
        let _ = window.show();
        to_top(&window);
    } else {
        // Whatever comes next brings the window back up by itself.
        //
        // Unless a banner is standing at this very moment: a recording that
        // starts while the badge is switched off would otherwise pull "Clip
        // saved" off the screen mid-display. Its own thread takes it down when
        // its time is up, and it now finds `BADGE` false and does so. Under the
        // lock, so a banner coming up right now is not hidden again.
        let board = BOARD.lock();
        if board.standing.is_none() {
            let _ = window.hide();
        }
    }
}

/// Which screen a window over the game belongs on.
///
/// Both of them ask the same way: follow whatever has the focus, or a screen
/// picked by hand — looked up by the panel's own identity first, because
/// `\\.\DISPLAYn` can have moved to another panel since it was saved. When
/// neither answers, the primary one.
pub(crate) fn choose_monitor(
    window: &tauri::WebviewWindow,
    follow: bool,
    monitor: Option<&str>,
    stable: Option<&str>,
) -> tauri::Result<Option<tauri::window::Monitor>> {
    let chosen = if follow {
        match crate::game::foreground_center() {
            Some((x, y)) => window.monitor_from_point(x, y)?,
            None => None,
        }
    } else if monitor.is_some() || stable.is_some() {
        // Ask which screen is meant before looking for it: Tauri knows monitors
        // only by their device name, and that name can have moved to another
        // panel since this was saved. The panel identity resolves back to
        // whatever the name is today.
        let wanted = crate::capture::pick(
            &crate::capture::list_targets(),
            crate::model::TargetKind::Monitor,
            monitor,
            stable,
        )
        .filter(|choice| choice.how != crate::capture::Match::Fallback)
        .map(|choice| choice.target.id)
        .or_else(|| monitor.map(str::to_string));
        match wanted {
            Some(wanted) => window
                .available_monitors()?
                .into_iter()
                .find(|m| m.name().map(|n| *n == wanted).unwrap_or(false)),
            None => None,
        }
    } else {
        None
    };
    Ok(chosen.or(window.primary_monitor()?))
}

/// Put the banner at the configured spot. Called at startup and after every
/// change to the settings — not for every banner.
pub fn reposition(app: &tauri::AppHandle) {
    let config = app.state::<AppState>().config_snapshot().overlay;
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    if let Err(err) = place(&window, &config) {
        log::warn!("could not position the overlay: {err}");
    }
    announce(&window, &config);
    // A switch turned off while its banner stands and works: the result will
    // not come up either, so nothing would take it down for a long time.
    end_if(app, |event| !event.wanted(&config));
}

/// What the page needs for the badge: which corner of the window it leans
/// into, and whether it is wanted at all. The window already stands in the
/// chosen screen corner, but the badge is far smaller than the window — without
/// this it sat top right inside it, a window's width away from a left corner.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Placement {
    corner: OverlayCorner,
    rec_badge: bool,
}

fn announce(window: &tauri::WebviewWindow, config: &OverlayConfig) {
    let _ = window.emit(
        "overlay-place",
        Placement {
            corner: config.corner,
            rec_badge: config.rec_badge,
        },
    );
}

/// Show the banner, provided it is not switched off in the settings.
///
/// Whether a friend's banner is wanted at all — per occasion, and over a game —
/// is decided before it gets here (`friends.rs`).
pub fn show(app: &tauri::AppHandle, banner: Banner) {
    let config = app.state::<AppState>().config_snapshot();
    let event = banner.event;
    if !event.wanted(&config.overlay) {
        // The result stays quiet, but what stood there waiting for it is over.
        end_if(app, |working| event.answers(working));
        return;
    }
    let mut banner = if crate::streamer::active() {
        banner.masked()
    } else {
        banner
    };
    if event.names_hotkey() {
        let hotkey = config.console_hotkey_spoken();
        let named = |text: &String| !hotkey.is_empty() && text.contains(&hotkey);
        banner.hotkey = banner.detail.as_ref().is_some_and(named).then_some(hotkey);
    }
    banner.duration_ms = event.stands_for(config.overlay.duration_ms);
    banner.brisk = config.overlay.duration_ms <= 2000;
    banner.corner = config.overlay.corner;

    let asked = BOARD
        .lock()
        .ask(event, config.overlay.duration_ms, now_ms());
    match asked {
        Turn::Never => {}
        Turn::Now(ticket) => put_up(app, banner, &config.overlay, ticket),
        Turn::Later { at, ticket } => {
            let app = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(at.saturating_sub(now_ms())));
                // Anything that came up meanwhile is newer than this note.
                if BOARD.lock().newest(ticket) {
                    show(&app, banner);
                }
            });
        }
    }
}

fn put_up(app: &tauri::AppHandle, banner: Banner, config: &OverlayConfig, ticket: u64) {
    // The thread of the banner before this one has nothing left to wait for.
    CHANGED.notify_all();
    let Some(window) = app.get_webview_window(LABEL) else {
        log::warn!("overlay window missing — dropping the banner");
        let mut board = BOARD.lock();
        if board.holds(ticket) {
            board.standing = None;
        }
        return;
    };

    // With a fixed screen the position already stands — that saves a resize plus
    // a move on fade-in, and with it visible stutter.
    if config.follow_active_screen {
        if let Err(err) = place(&window, config) {
            log::warn!("could not position the overlay: {err}");
        }
    }
    // A banner that follows one already standing — "Saving clip…" and then "Clip
    // saved" — finds the webview awake and can go out right away.
    if !window.is_visible().unwrap_or(false) {
        BOARD.lock().awake_at = now_ms() + WAKE_MS;
    }
    let _ = window.show();
    // Bring it to the top again after showing: games like to grab the z-order
    // when they switch modes, and the console may have come up since.
    to_top(&window);

    // Sending, and hiding again afterwards, happen off the caller's thread: the
    // window needs its moment to draw first, and a save must not wait for it.
    let handle = app.clone();
    std::thread::spawn(move || {
        let awake_at = BOARD.lock().awake_at;
        let sleep = awake_at.saturating_sub(now_ms());
        if sleep > 0 {
            std::thread::sleep(Duration::from_millis(sleep));
        }
        let mut board = BOARD.lock();
        if !board.holds(ticket) {
            return; // A newer banner is on its way; this one is stale.
        }
        // Under the lock, so two banners reach the page in the order they were
        // given out. Not one that is over before it was seen (`end_if`).
        if !board.ending(now_ms()) {
            if let Some(window) = handle.get_webview_window(LABEL) {
                let _ = window.emit("overlay-banner", banner);
            }
        }

        // Hide once the banner has faded out (plus time for the animation).
        // Its time can be cut short on the way (`end_if`).
        while let Some(standing) = board.standing.filter(|s| s.ticket == ticket) {
            let left = standing.until.saturating_sub(now_ms());
            if left > 0 {
                CHANGED.wait_for(&mut board, Duration::from_millis(left));
                continue;
            }
            board.standing = None;
            // The recording badge lives in this window too, and it stays for
            // the whole recording — hiding here would take it with the banner.
            if !BADGE.load(Ordering::SeqCst) {
                if let Some(window) = handle.get_webview_window(LABEL) {
                    let _ = window.hide();
                }
            }
        }
    });
}

/// Takes down a banner that says something is under way, if `over` says it is
/// so no more — the result will not come up to replace it.
pub fn end_if(app: &tauri::AppHandle, over: impl Fn(BannerEvent) -> bool) {
    // Under the lock like the banners themselves, or a new one could get to the
    // page in between and be ended in place of the one that is over.
    let mut board = BOARD.lock();
    if !board.settle(over, now_ms()) {
        return;
    }
    CHANGED.notify_all();
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.emit("overlay-end", ());
    }
}

/// Put the banner back above the console, if it is up at all.
///
/// Both windows are topmost, and among topmost windows the one shown last
/// wins — the console, opening over a banner or a REC badge that was already
/// standing. The banner is click-through, so lying on top takes nothing from
/// the console.
pub fn raise(app: &tauri::AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    if window.is_visible().unwrap_or(false) {
        to_top(&window);
    }
}

/// The very top of the topmost band, without taking the focus.
///
/// Not `set_always_on_top(true)`: tao only calls `SetWindowPos` when that flag
/// changes, so on a window that is topmost already it does nothing at all.
#[cfg(windows)]
fn to_top(window: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_TOPMOST, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };
    let Ok(handle) = window.hwnd() else {
        return;
    };
    // Tauri hands out its own `windows` version's HWND; both are the same
    // raw pointer underneath.
    let hwnd = HWND(handle.0);
    // Asynchronous, like tao's own call: this runs on whatever thread raised
    // the banner, and must not wait on the window's.
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    if let Err(err) = unsafe { SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags) } {
        log::warn!("could not raise the overlay: {err}");
    }
}

#[cfg(not(windows))]
fn to_top(_window: &tauri::WebviewWindow) {}

/// Put the window in the desired corner — on the monitor currently being played
/// on, otherwise on the primary one.
fn place(window: &tauri::WebviewWindow, config: &OverlayConfig) -> tauri::Result<()> {
    let chosen = choose_monitor(
        window,
        config.follow_active_screen,
        config.monitor.as_deref(),
        config.monitor_stable_id.as_deref(),
    )?;
    let Some(monitor) = chosen else {
        return Ok(());
    };
    let corner = config.corner;
    // Physical pixels, not logical: with two monitors at different scaling,
    // Tauri converts logical values using the *old* monitor's factor — the banner
    // then lands beside where it should.
    // Work area instead of monitor size — otherwise the banner sits behind the
    // taskbar at the bottom.
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let origin = area.position;
    let size = area.size;
    let width = (WIDTH * scale).round() as i32;
    let height = (HEIGHT * scale).round() as i32;
    let margin = (MARGIN * scale).round() as i32;
    let (right, bottom) = (
        size.width as i32 - width - margin,
        size.height as i32 - height - margin,
    );

    let (x, y) = match corner {
        OverlayCorner::TopLeft => (margin, margin),
        OverlayCorner::TopRight => (right, margin),
        OverlayCorner::BottomLeft => (margin, bottom),
        OverlayCorner::BottomRight => (right, bottom),
    };
    window.set_size(PhysicalSize::new(width, height))?;
    window.set_position(PhysicalPosition::new(origin.x + x, origin.y + y))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SET: u32 = 3500;

    fn config() -> OverlayConfig {
        crate::config::default_config().overlay
    }

    #[test]
    fn a_banner_that_waits_for_its_result_stands_until_it_comes() {
        let mut board = Board::default();
        assert_eq!(board.ask(BannerEvent::ClipSaving, SET, 0), Turn::Now(1));
        assert!(!board.ending(50_000));
        // The result takes its place, with its normal time.
        assert_eq!(board.ask(BannerEvent::ClipSaved, SET, 50_000), Turn::Now(2));
        assert!(!board.holds(1) && board.holds(2));
        assert_eq!(board.standing.unwrap().until, 50_000 + 3500 + EXIT_MS);
    }

    #[test]
    fn nothing_under_way_stands_for_ever() {
        for (event, most) in [
            (BannerEvent::ClipSaving, 60_000),
            (BannerEvent::ShotTaking, 60_000),
            (BannerEvent::ClipFinishing, 30_000),
            (BannerEvent::UpkeepFinishing, 30_000),
            (BannerEvent::RecordingSaving, 600_000),
        ] {
            assert_eq!(event.stands_for(2000), most);
            assert_eq!(event.stands_for(8000), most);
        }
        assert_eq!(BannerEvent::ClipSaved.stands_for(SET), SET);
        assert_eq!(BannerEvent::ClipFailed.stands_for(SET), 6000);
        assert_eq!(BannerEvent::ClipFailed.stands_for(8000), 8000);
        assert_eq!(BannerEvent::ClipOffered.stands_for(SET), 7000);
        assert_eq!(BannerEvent::FriendOnline.stands_for(8000), 3000);
        assert_eq!(BannerEvent::FriendPlays.stands_for(2000), 4500);
        assert_eq!(BannerEvent::MomentMarked.stands_for(8000), 2500);
        assert_eq!(BannerEvent::MomentMarked.stands_for(2000), 2000);
    }

    #[test]
    fn a_result_that_stays_quiet_takes_the_waiting_banner_down() {
        let mut board = Board::default();
        board.ask(BannerEvent::ClipSaving, SET, 0);
        // Somebody else's result is none of its business.
        assert!(!board.settle(|e| BannerEvent::ShotFailed.answers(e), 1000));
        assert!(board.settle(|e| BannerEvent::ClipFailed.answers(e), 1000));
        assert!(board.ending(1000));
        assert_eq!(board.standing.unwrap().until, 1000 + EXIT_MS);
        // Once is enough.
        assert!(!board.settle(|e| BannerEvent::ClipFailed.answers(e), 1001));
    }

    #[test]
    fn a_finished_banner_is_not_taken_down_early() {
        let mut board = Board::default();
        board.ask(BannerEvent::ClipSaved, SET, 0);
        assert!(!board.settle(|_| true, 1000));
        // Nor is anything, once nothing stands.
        assert!(!Board::default().settle(|_| true, 1000));
    }

    #[test]
    fn a_switch_turned_off_ends_what_it_would_have_kept_waiting() {
        let mut board = Board::default();
        board.ask(BannerEvent::RecordingSaving, SET, 0);
        let mut settings = config();
        assert!(!board.settle(|e| !e.wanted(&settings), 1000));
        settings.on_recording = false;
        assert!(board.settle(|e| !e.wanted(&settings), 1000));
    }

    #[test]
    fn friend_notices_stay_away_from_what_matters_more() {
        let mut board = Board::default();
        board.ask(BannerEvent::ClipSaved, SET, 0);
        assert_eq!(board.ask(BannerEvent::FriendOnline, SET, 3000), Turn::Never);
        // They do not count, so the banner keeps its window.
        assert!(board.holds(1));
        let after = 3500 + EXIT_MS;
        assert_eq!(
            board.ask(BannerEvent::FriendOnline, SET, after),
            Turn::Now(2)
        );
        // Among themselves the last one wins.
        assert_eq!(
            board.ask(BannerEvent::FriendPlays, SET, after + 100),
            Turn::Now(3)
        );
    }

    #[test]
    fn a_long_write_out_does_not_keep_friends_quiet_for_minutes() {
        let mut board = Board::default();
        board.ask(BannerEvent::RecordingSaving, SET, 0);
        assert_eq!(board.ask(BannerEvent::FriendOnline, SET, 2000), Turn::Never);
        assert_eq!(
            board.ask(BannerEvent::FriendOnline, SET, 5000),
            Turn::Now(2)
        );
    }

    #[test]
    fn a_note_lets_an_error_be_read_first() {
        let mut board = Board::default();
        board.ask(BannerEvent::BufferStopped, SET, 1000);
        let Turn::Later { at, ticket } = board.ask(BannerEvent::MomentMarked, SET, 1500) else {
            panic!("the note came up at once");
        };
        assert_eq!(at, 1000 + ERROR_FIRST_MS);
        assert!(board.holds(1) && board.newest(ticket));
        assert_eq!(board.ask(BannerEvent::MomentMarked, SET, at), Turn::Now(3));

        // Anything else takes over at once, and the note is dropped.
        let mut board = Board::default();
        board.ask(BannerEvent::BufferStopped, SET, 0);
        let Turn::Later { ticket, .. } = board.ask(BannerEvent::MomentMarked, SET, 100) else {
            panic!("the note came up at once");
        };
        assert_eq!(board.ask(BannerEvent::ClipSaving, SET, 200), Turn::Now(3));
        assert!(!board.newest(ticket));
    }

    #[test]
    fn a_screenshot_during_a_save_leaves_both_results_to_come() {
        let mut board = Board::default();
        board.ask(BannerEvent::ClipSaving, SET, 0);
        board.ask(BannerEvent::ShotTaking, SET, 500);
        // The clip's result is quiet: the screenshot goes on waiting for its own.
        assert!(!board.settle(|e| BannerEvent::ClipFailed.answers(e), 800));
        assert_eq!(board.ask(BannerEvent::ShotSaved, SET, 900), Turn::Now(3));
        assert_eq!(board.ask(BannerEvent::ClipSaved, SET, 2000), Turn::Now(4));
    }

    #[test]
    fn streamer_mode_takes_everybody_out_of_a_banner() {
        let banner = Banner::new(
            BannerEvent::ClipDeclined,
            "You are friends with Sam and Kim now",
        )
        .detail("Sam's ace.mp4")
        .friend("Sam", Some("https://cdn.discordapp.com/a.png".into()))
        .also(&["Sam", "Kim"])
        .masked();
        assert_eq!(
            banner.title,
            "You are friends with a friend and a friend now"
        );
        assert_eq!(banner.detail.as_deref(), Some("A friend's ace.mp4"));
        let sent = serde_json::to_string(&banner).unwrap();
        assert!(!sent.contains("Sam") && !sent.contains("Kim") && !sent.contains("discordapp"));
    }

    #[test]
    fn a_name_is_hidden_however_it_is_spaced() {
        for name in ["山田\u{3000}太郎", "Big\u{a0}Joe", "Big  Joe"] {
            let banner = Banner::new(BannerEvent::ClipBundle, format!("2 clips from {name}"))
                .detail(format!("From {name} · 1 reaction"))
                .friend(name, None)
                .masked();
            assert_eq!(banner.title, "2 clips from a friend", "{name}");
            assert_eq!(
                banner.detail.as_deref(),
                Some("From a friend · 1 reaction"),
                "{name}"
            );
        }
    }

    #[test]
    fn a_name_within_another_leaves_nothing_of_it() {
        for names in [["Kim", "Kim Lee"], ["Kim Lee", "Kim"]] {
            let banner = Banner::new(
                BannerEvent::FriendsNow,
                "You are friends with Kim and Kim Lee now",
            )
            .detail("From Kim Lee")
            .also(&names)
            .masked();
            assert_eq!(
                banner.title,
                "You are friends with a friend and a friend now"
            );
            assert_eq!(banner.detail.as_deref(), Some("From a friend"));
        }
    }

    #[test]
    fn a_game_stands_before_what_is_said_about_it() {
        let with = Banner::new(BannerEvent::ClipSaved, "Clip saved")
            .in_game(Some("Carrot  Planet".into()), "32 s");
        assert_eq!(with.detail.as_deref(), Some("Carrot Planet · 32 s"));
        assert_eq!(with.game.as_deref(), Some("Carrot Planet"));
        let without = Banner::new(BannerEvent::ClipSaved, "Clip saved").in_game(None, "32 s");
        assert_eq!(without.detail.as_deref(), Some("32 s"));
        assert_eq!(without.game, None);
    }

    #[test]
    fn an_error_over_several_lines_becomes_one() {
        let banner = Banner::new(BannerEvent::ClipFailed, "Clip failed")
            .detail("ffmpeg failed at 'mux':\r\n  no space\n");
        assert_eq!(
            banner.detail.as_deref(),
            Some("ffmpeg failed at 'mux': no space")
        );
        let two = Banner::new(BannerEvent::DriveFull, "Clip drive almost full").lines(&[
            "4.8 GB left on D:".into(),
            "12 GB in Recently deleted".into(),
        ]);
        assert_eq!(
            two.detail.as_deref(),
            Some("4.8 GB left on D:\n12 GB in Recently deleted")
        );
    }

    #[test]
    fn the_page_gets_the_names_it_knows() {
        let sent = serde_json::to_value(
            Banner::new(BannerEvent::ClipSaved, "Clip saved")
                .thumb(Some("a.jpg".into()))
                .seconds(32),
        )
        .unwrap();
        assert_eq!(sent["event"], "clipSaved");
        assert_eq!(sent["thumbPath"], "a.jpg");
        assert_eq!(sent["seconds"], 32);
        assert_eq!(sent["corner"], "bottomRight");
        assert!(sent.get("people").is_none());
    }
}
