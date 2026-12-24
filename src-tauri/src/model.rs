//! Data types of the IPC interface. Must match src/lib/types.ts.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DeviceKind {
    Output,
    Input,
}

/// Now, in milliseconds since 1970 — how every stamp the app stores counts.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

/// A camera Windows lists. `id` is its symbolic link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraDevice {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioProcess {
    pub pid: u32,
    pub name: String,
    pub exe: String,
    /// How many processes of the application hold an audio session.
    #[serde(default)]
    pub count: u32,
    /// Is any of them rendering sound right now?
    #[serde(default)]
    pub active: bool,
    /// The program's icon as a PNG data URL, for the picker
    /// (`list_audio_processes`); `None` when the process will not say.
    #[serde(default)]
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ProcessMode {
    Include,
    Exclude,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SourceKind {
    /// The audio of whichever game is detected right now. Deliberately without
    /// a PID: a stored one is dead after the first restart of the game.
    /// [`crate::audio::resolve`] puts the current one in.
    Game,
    /// Only ever **read**, never written: one version stored the leftovers as a
    /// kind of their own. `config::migrate_sources` turns it back into a plain
    /// output device. Removing it here would make those configurations
    /// unreadable — and an unreadable one is thrown away whole.
    Leftovers,
    #[serde(rename_all = "camelCase")]
    OutputDevice { device_id: String },
    #[serde(rename_all = "camelCase")]
    InputDevice { device_id: String },
    #[serde(rename_all = "camelCase")]
    Process {
        pid: u32,
        /// The exe behind that pid, so the source can be found again.
        ///
        /// A pid is dead the moment the application restarts, and the one
        /// stored here then points at nothing — or, once Windows has recycled
        /// it, at something else entirely. The exe name is what survives, and
        /// [`crate::audio::resolve`] rebinds to the live pid by it. `None` for
        /// sources written before this existed and for the streams that
        /// leftovers assemble, which are worked out fresh every time anyway.
        #[serde(default)]
        exe: Option<String>,
        mode: ProcessMode,
    },
}

impl SourceKind {
    /// The device a device source is pinned to (empty: the Windows default)
    /// and its kind; `None` for the other kinds.
    pub fn device(&self) -> Option<(&str, DeviceKind)> {
        match self {
            SourceKind::OutputDevice { device_id } => Some((device_id, DeviceKind::Output)),
            SourceKind::InputDevice { device_id } => Some((device_id, DeviceKind::Input)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSource {
    pub id: String,
    pub label: String,
    pub kind: SourceKind,
    pub enabled: bool,
    pub gain_db: f32,
    pub muted: bool,
    pub solo: bool,
    /// Its own audio track in the MP4 instead of the main mix.
    pub separate_track: bool,
    /// What the source carries, for what leaves the PC: friends' voices or
    /// music (Settings → Sharing). Only a separate track can be left out of a
    /// copy, so setting a role turns the track on.
    #[serde(default)]
    pub role: SourceRole,
    /// The device's name as Windows gave it, for a device source: to find
    /// it again when it comes back under another id — a USB headset in
    /// another port is a new endpoint to Windows. Kept up to date while the
    /// device is there (`audio::device_names`); `None` before that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
}

fn default_true() -> bool {
    true
}

/// What an audio source carries — see [`AudioSource::role`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceRole {
    #[default]
    None,
    /// Friends talking: a Discord, GoXLR or Sonar "Chat" output.
    Voice,
    /// Music that a platform may take a clip down for.
    Music,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EncoderId {
    Nvenc,
    Amf,
    Qsv,
    X264,
}

/// How the encoder decides how many bits a frame is worth.
///
/// Which one is really in force is not a matter of asking: a Media Foundation
/// transform accepts a mode it then quietly ignores. `mft::configure` therefore
/// reads it back and falls down this list until one sticks — and the answer
/// belongs in the status display, because it decides how big clips get.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RateControl {
    /// Constant quality: the bitrate follows the picture. A menu screen costs a
    /// fraction of a firefight. What ClippiBoy asks for.
    Quality,
    /// A bitrate target with a peak the encoder actually honours.
    PeakConstrainedVbr,
    /// A bitrate target and no ceiling at all — the transform's own default, and
    /// the last resort.
    UnconstrainedVbr,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncoderInfo {
    pub id: EncoderId,
    pub name: String,
    pub available: bool,
    pub hardware: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetKind {
    Monitor,
    Window,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureTarget {
    pub kind: TargetKind,
    pub id: String,
    /// A monitor's identity that survives a reboot — the device interface path
    /// of the panel itself (`\\?\DISPLAY#HKC1292#…#{guid}`).
    ///
    /// `id` is the name Windows hands out by enumeration order (`\\.\DISPLAY2`)
    /// and that order is not promised to be the same after the next boot: a
    /// monitor waking up more slowly than the others is enough to shuffle it.
    /// This one is tied to the panel and its connector, so it still points at
    /// the same screen tomorrow. `None` for windows, and for a monitor Windows
    /// will not describe.
    #[serde(default)]
    pub stable_id: Option<String>,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub is_primary: bool,
    /// The screen's refresh rate in hertz — for a window, that of the screen
    /// it sits on. `None` if Windows does not report it.
    pub refresh_hz: Option<u32>,
    /// A monitor's top-left corner on the virtual desktop, in the same physical
    /// pixels as `width` and `height` (`rcMonitor`). The primary screen sits at
    /// 0,0; a screen to its left or above has negative numbers. 0 for windows.
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    /// A window's application icon as a PNG data URL. Filled in only for the
    /// Video page (`list_capture_targets`), not for the lookups the core makes
    /// for itself; `None` for monitors and when the process will not say.
    #[serde(default)]
    pub icon: Option<String>,
    /// The window belongs to the process the game detection is bound to.
    /// Like `icon`, only set for the Video page.
    #[serde(default)]
    pub is_game: bool,
}

/// Where the chosen monitor last stood, see [`RecordingConfig::target_rect`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingConfig {
    pub target_kind: TargetKind,
    pub target_id: Option<String>,
    /// The chosen monitor's stable identity, see [`CaptureTarget::stable_id`].
    ///
    /// Written alongside `target_id` and taking precedence over it when the two
    /// disagree. `serde(default)` because every configuration written before
    /// this existed has to keep loading; it fills itself in the first time the
    /// saved monitor is found.
    #[serde(default)]
    pub target_stable_id: Option<String>,
    /// The chosen monitor's place on the virtual desktop when it was picked.
    /// Only for the Video page: a screen that is unplugged is still drawn
    /// where it was. Not part of the capture, see `state::capture_changed`.
    #[serde(default)]
    pub target_rect: Option<TargetRect>,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Only a fallback now: with constant quality the encoder ignores it (MSDN is
    /// explicit that `AVEncCommonMeanBitRate` does not apply in quality mode).
    /// It still decides the memory budget and still governs if the encoder
    /// refuses quality mode.
    pub bitrate_kbps: u32,
    /// What the picture is worth, 1 (smallest) to 100 (best). The encoder's own
    /// default is 70, which it maps to a quantiser of 24.
    #[serde(default = "default_quality")]
    pub quality: u32,
    pub encoder: EncoderId,
    pub keyframe_seconds: u32,
}

/// The encoder's own default. A config written before this setting existed gets
/// it, so the first run after an update is the encoder at its normal quality
/// rather than at some number nobody chose.
pub fn default_quality() -> u32 {
    70
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BufferConfig {
    /// Switch the buffer on by itself — at ClippiBoy's start, or only once a
    /// game is in the foreground (see `only_buffer_in_game`).
    #[serde(default)]
    pub auto_start: bool,
    pub seconds: u32,
    /// How much of the buffer a save actually writes. `0` means "all of it",
    /// which is what every version up to here did — so an existing config keeps
    /// behaving exactly as before without a migration.
    ///
    /// The two are deliberately separate: a long buffer is insurance against
    /// pressing the key late, and that is a different question from how long the
    /// finished clip should be. Tying them together meant a 2-minute buffer could
    /// only ever produce 2-minute clips.
    #[serde(default)]
    pub clip_seconds: u32,
    /// Ceiling on what the packet ring may occupy, in megabytes. `0` derives it
    /// from bitrate and buffer length.
    ///
    /// It exists because the encoder now aims at a quality rather than a
    /// bitrate: how many bytes a minute costs depends on what is on screen, so
    /// the length alone no longer bounds the memory. The UI has always shown an
    /// "at most X MB" line here — this is what finally makes it true.
    #[serde(default)]
    pub memory_mb: u32,
}

/// Which screen corner the overlay banner appears in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OverlayCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// The banner shown over the game (Medal/ShadowPlay style). Every kind of
/// message can be switched off on its own — in doubt it gets in the way while
/// playing.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlayConfig {
    pub enabled: bool,
    pub on_clip_saved: bool,
    pub on_buffer_toggle: bool,
    pub on_error: bool,
    #[serde(default = "yes")]
    pub on_screenshot: bool,
    #[serde(default = "yes")]
    pub on_recording: bool,
    /// The small REC badge that stands in the corner for as long as a recording
    /// runs, rather than only reporting its start.
    #[serde(default = "yes")]
    pub rec_badge: bool,
    pub corner: OverlayCorner,
    pub duration_ms: u32,
    /// The screen the banner sticks to (device name like `\\.\DISPLAY1`).
    /// `None` means the primary screen.
    #[serde(default)]
    pub monitor: Option<String>,
    /// That screen's stable identity, see [`CaptureTarget::stable_id`]. The
    /// device name above moves between panels across a reboot; this does not,
    /// and it is what the banner is really pinned to.
    #[serde(default)]
    pub monitor_stable_id: Option<String>,
    /// Follow the foreground window instead of a fixed screen. Handy when
    /// playing across changing monitors, but the banner jumps around then.
    #[serde(default)]
    pub follow_active_screen: bool,
    /// Banner and error sound when recording breaks on its own — the buffer
    /// stops, a source or the picture is lost (`health`).
    #[serde(default = "yes")]
    pub warn_on_trouble: bool,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            on_clip_saved: true,
            on_buffer_toggle: true,
            on_error: true,
            on_screenshot: true,
            on_recording: true,
            rec_badge: true,
            corner: OverlayCorner::BottomRight,
            duration_ms: 3500,
            monitor: None,
            monitor_stable_id: None,
            follow_active_screen: false,
            warn_on_trouble: true,
        }
    }
}

/// The local control port a Stream Deck — or anything else on this machine —
/// presses the same buttons through that hotkey and tray already press.
///
/// It listens on `127.0.0.1` only and every request has to carry the token, so
/// nothing reaches it from outside this machine. The token is made anew at
/// every start (`control::start`); `port` is only in here because 47653 might
/// already belong to something else.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlConfig {
    pub enabled: bool,
    pub port: u16,
    /// Replaced by `control::start` at every start; empty only before the first.
    #[serde(default)]
    pub token: String,
}

/// Nothing well-known, and above the range Windows hands out for outgoing
/// connections by itself.
pub const DEFAULT_CONTROL_PORT: u16 = 47653;

impl Default for ControlConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            port: DEFAULT_CONTROL_PORT,
            token: String::new(),
        }
    }
}

/// What friends see of you, and what you hear about them. The account itself
/// lives on the friends server; only these choices live here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FriendsConfig {
    /// Look offline to everyone while still seeing them.
    pub invisible: bool,
    /// Friends see which game runs, not just that you are online.
    pub share_game: bool,
    pub notify_requests: bool,
    pub notify_online: bool,
    pub notify_games: bool,
    /// "A friend starts a game" only for the friends pinned to the top.
    pub notify_games_favorites_only: bool,
    /// Banners about clips between friends: an offer, one that arrived, one
    /// that reached them or did not. The console and the window still show
    /// them all.
    pub notify_clips: bool,
    /// All friend banners while one's own game runs. Off ("Clips only"):
    /// over the game only the clip banners come, which an offer needs to be
    /// answered in time — no one coming online, no game, no request, and no
    /// Windows notification at all. One's own banners ("Clip saved") stay.
    pub notify_while_playing: bool,
    /// A line of one's own under the name, empty for none. The server cuts it
    /// to 60 characters.
    pub status: String,
    /// Do not disturb: friends see it, no notices pop up, and clips sent
    /// meanwhile are turned down without asking.
    pub busy: bool,
    /// Friend ids pinned to the top. Only here — the server never hears of it.
    pub favorites: Vec<String>,
    /// Friends whose coming online and starting a game make no banner and
    /// no sound; their clips still do. Only here, like the favourites.
    pub muted: Vec<String>,
    /// Whose clips may be offered at all.
    pub accept_clips: AcceptClips,
    /// Clips from those `accept_clips` lets through are taken without
    /// asking — in a match nobody answers in time. Not one over 2 GiB, nor
    /// one there is no room for: those still ask. A config from before 1.1
    /// gets it on, like a new one. Only for friends in [`Self::accepted_from`]:
    /// a friend's first clip always asks.
    pub auto_accept: bool,
    /// Friends one took a clip from by hand. Their clips may come in without
    /// asking; anyone else's first one asks — a group link posted in a public
    /// Discord makes friends nobody chose. Only on this PC.
    pub accepted_from: Vec<String>,
    /// Friends playing the same game when a clip is saved go onto it as tags
    /// ("with Luca").
    pub tag_friends: bool,
    /// Your Discord name and picture on the page of a share link.
    pub name_on_links: bool,
    /// "Add <name> as friend" under that name on a share link's page. Only
    /// with `name_on_links`; links keep what was set when they went up.
    pub friend_on_links: bool,
    /// "Using ClippiBoy" in your Discord status, through the Discord app on
    /// this PC (`presence.rs`).
    pub discord_status: bool,
    /// The Overview's "Show it to your friends" card, shown once: for the
    /// first clip saved while signed in without friends (`coldStart.ts`).
    pub share_card: ShareCard,
}

/// Where the once-only share card stands. A config from before 1.1 has
/// neither field and starts at "not shown yet".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShareCard {
    /// The clip it is for, once one was saved.
    pub clip: Option<String>,
    /// Shared, closed, or another clip came after: never again.
    pub done: bool,
}

impl Default for FriendsConfig {
    fn default() -> Self {
        Self {
            invisible: false,
            share_game: true,
            notify_requests: true,
            notify_online: false,
            notify_games: true,
            notify_games_favorites_only: false,
            notify_clips: true,
            notify_while_playing: false,
            status: String::new(),
            busy: false,
            favorites: Vec::new(),
            muted: Vec::new(),
            accept_clips: AcceptClips::All,
            auto_accept: true,
            accepted_from: Vec::new(),
            tag_friends: true,
            name_on_links: true,
            friend_on_links: true,
            discord_status: true,
            share_card: ShareCard::default(),
        }
    }
}

/// Who may send one a clip. Offers from anyone else never reach the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AcceptClips {
    #[default]
    All,
    Favorites,
    Off,
}

/// S saves, B is the buffer, P is the picture.
pub fn default_screenshot_hotkey() -> String {
    "Ctrl+Shift+P".into()
}

pub fn default_record_hotkey() -> String {
    "Ctrl+Shift+R".into()
}

/// F flags the moment. Not M: Ctrl+Shift+M is Discord's mute, and a hotkey
/// registered here takes it away from Discord's window.
pub fn default_mark_hotkey() -> String {
    "Ctrl+Shift+F".into()
}

/// Alt+Z belongs to NVIDIA on most machines, so the console takes the next
/// letter over.
pub fn default_console_hotkey() -> String {
    "Alt+C".into()
}

pub fn default_console_scale() -> f64 {
    1.0
}

/// Serde needs a function even for a plain `true`.
fn yes() -> bool {
    true
}

/// Welche Gestalt das Dock über dem Spiel annimmt.
///
/// Aus dem Konsolen-Labor, wo EinFabo 24 Entwürfe gegeneinander gestellt bekam und
/// drei davon behalten wollte. Die Wahl ist reine Darstellung: derselbe Inhalt,
/// dieselben Knöpfe, nur anders angeordnet — deshalb trägt sie das Frontend als
/// `data-style` und der Kern reicht sie nur durch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConsoleStyle {
    /// Die Leiste unten, beschriftet — der Stand, den alles andere kennt.
    #[default]
    Dock,
    /// Rundes Dock, runde Knöpfe ohne Beschriftung (v09 im Labor).
    Pill,
    /// Die Aktionen im Kreis um den Puffer-Stand, das Panel rechts daneben
    /// (v19 im Labor).
    Radial,
}

/// How the accent colour is laid on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccentMode {
    /// One colour, its lighter and darker steps mixed from it.
    #[default]
    Solid,
    /// The bright steps from the first colour, the dark ones from the second —
    /// every gradient in the app then runs from one to the other.
    Gradient,
    /// The hue turns. Only the main window moves; see `lib/accent.ts`.
    Rgb,
}

/// How long one turn of the hue takes in [`AccentMode::Rgb`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RgbSpeed {
    #[default]
    Slow,
    Medium,
}

/// The Discord account a "Copy for Discord" has to fit: free accounts take
/// 20 MB a file, Nitro Basic 50, Nitro 500. The size a copy aims at is worked
/// out in the window (`src/lib/discord.ts`), a little under the limit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DiscordLimit {
    #[default]
    Free,
    NitroBasic,
    Nitro,
}

/// Streamer mode (`streamer.rs`): off, on, or on while OBS or Streamlabs runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StreamerMode {
    #[default]
    Off,
    On,
    Automatic,
}

/// Everything about the accent, as the windows are told it in `accent-changed`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Accent {
    pub mode: AccentMode,
    pub color: Option<String>,
    pub color_2: Option<String>,
    pub speed: RgbSpeed,
}

/// The webcam laid over clips. With `enabled` off nothing of it exists: no
/// thread, no device, no encoder, no ring.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FacecamConfig {
    /// The master switch. Off by default, so an update changes nothing.
    pub enabled: bool,
    /// The camera's symbolic link; `None` for "the first camera".
    pub device_id: Option<String>,
    /// Its name, to find it again after it was plugged into another port.
    pub device_name: Option<String>,
    /// The size of the cam track the picture is scaled to.
    pub resolution: CamResolution,
    /// Always 30; the field is there so a later version can offer more.
    pub fps: u32,
    /// Where new clips get the cam.
    pub layout: CamLayout,
    /// The split of a 9:16 export.
    pub portrait: PortraitLayout,
    /// Shifts the cam against the game, −300…300 ms in steps of 10.
    pub delay_ms: i32,
    pub in_clips: bool,
    pub in_recordings: bool,
    pub in_screenshots: bool,
    pub console_preview: bool,
    pub virtual_camera: bool,
}

impl Default for FacecamConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            device_id: None,
            device_name: None,
            resolution: CamResolution::P720,
            fps: 30,
            layout: CamLayout::default(),
            portrait: PortraitLayout::default(),
            delay_ms: -40,
            in_clips: true,
            in_recordings: true,
            in_screenshots: true,
            console_preview: true,
            virtual_camera: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CamResolution {
    #[default]
    P720,
    P1080,
}

impl CamResolution {
    pub fn size(self) -> (u32, u32) {
        match self {
            Self::P720 => (1280, 720),
            Self::P1080 => (1920, 1080),
        }
    }
}

/// Where the cam sits, as fractions of the free room: `x` 0 is flush left
/// inside the margin, 1 flush right; `size` is its height over the frame's.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CamLayout {
    pub visible: bool,
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub shape: CamShape,
    pub mirror: bool,
}

impl Default for CamLayout {
    fn default() -> Self {
        Self {
            visible: true,
            x: 1.0,
            y: 1.0,
            size: 0.25,
            shape: CamShape::Rounded,
            mirror: false,
        }
    }
}

/// A shape this version does not know reads as a rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CamShape {
    #[default]
    Rounded,
    Circle,
    #[serde(other)]
    Rect,
}

/// A 9:16 export: how the cam and the game share the frame, the cam's share
/// of the height in a band, where the game window sits, and where the cam
/// box stands in a corner. Rows written before the corner and game-only
/// arrangements read as a band; a 1.0.2 app reads every row as one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PortraitLayout {
    pub split: f32,
    pub game_x: f32,
    pub arrangement: PortraitArrangement,
    /// The corner box, as `CamLayout` places a cam: 0–1 across the free room.
    pub cam_x: f32,
    pub cam_y: f32,
    /// Its height over the frame's, 12–50 %.
    pub cam_size: f32,
}

impl Default for PortraitLayout {
    fn default() -> Self {
        Self {
            split: 0.35,
            game_x: 0.5,
            arrangement: PortraitArrangement::Band,
            cam_x: 0.0,
            cam_y: 0.12,
            cam_size: 0.16,
        }
    }
}

/// Where a 9:16 export puts the cam. One this version does not know reads as
/// the band.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PortraitArrangement {
    /// The game fills the width in the middle, the cam a box over it.
    Corner,
    /// The game alone, across the width in the middle.
    GameOnly,
    /// The cam fills a band on top, the game the rest.
    #[default]
    #[serde(other)]
    Band,
}

/// Every number of a 9:16 layout inside its range; anything not a number
/// back to its default.
pub fn clean_portrait(layout: PortraitLayout) -> PortraitLayout {
    fn within(value: f32, low: f32, high: f32, default: f32) -> f32 {
        if value.is_finite() {
            value.clamp(low, high)
        } else {
            default
        }
    }
    let d = PortraitLayout::default();
    PortraitLayout {
        split: within(layout.split, 0.25, 0.5, d.split),
        game_x: within(layout.game_x, 0.0, 1.0, d.game_x),
        arrangement: layout.arrangement,
        cam_x: within(layout.cam_x, 0.0, 1.0, d.cam_x),
        cam_y: within(layout.cam_y, 0.0, 1.0, d.cam_y),
        cam_size: within(layout.cam_size, 0.12, 0.5, d.cam_size),
    }
}

/// Reads the facecam block without ever failing the whole config: `load`
/// throws everything away when a config does not parse, so a cam block it
/// cannot read costs only the cam. What it can read is clamped on the way in.
pub fn lenient_facecam<'de, D: serde::Deserializer<'de>>(d: D) -> Result<FacecamConfig, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    let mut cam = serde_json::from_value::<FacecamConfig>(value).unwrap_or_else(|err| {
        log::warn!("facecam settings unreadable ({err}) — the cam starts over from its defaults");
        FacecamConfig::default()
    });
    clean_facecam(&mut cam);
    Ok(cam)
}

/// Every number of the cam inside its range before it can reach a filter
/// graph: positions 0…1, size 12–50 % of the frame, the delay on its 10 ms
/// steps, and anything not a number back to its default.
pub fn clean_facecam(cam: &mut FacecamConfig) {
    fn within(value: f32, low: f32, high: f32, default: f32) -> f32 {
        if value.is_finite() {
            value.clamp(low, high)
        } else {
            default
        }
    }
    let layout = CamLayout::default();
    cam.layout.x = within(cam.layout.x, 0.0, 1.0, layout.x);
    cam.layout.y = within(cam.layout.y, 0.0, 1.0, layout.y);
    cam.layout.size = within(cam.layout.size, 0.12, 0.5, layout.size);
    cam.portrait = clean_portrait(cam.portrait);
    cam.delay_ms = ((cam.delay_ms as f64 / 10.0).round() as i32 * 10).clamp(-300, 300);
    cam.fps = 30;
    for field in [&mut cam.device_id, &mut cam.device_name] {
        if field.as_deref().is_some_and(|text| text.trim().is_empty()) {
            *field = None;
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    pub recording: RecordingConfig,
    pub buffer: BufferConfig,
    pub sources: Vec<AudioSource>,
    pub clip_dir: String,
    pub save_clip_hotkey: String,
    pub toggle_buffer_hotkey: String,
    /// Came later than the other two, so it needs its own default — see the
    /// note below on why a missing default costs the whole config.
    #[serde(default = "default_screenshot_hotkey")]
    pub screenshot_hotkey: String,
    /// Start and stop a recording. Later still, so the same applies.
    #[serde(default = "default_record_hotkey")]
    pub record_hotkey: String,
    /// Open the console over the game.
    #[serde(default = "default_console_hotkey")]
    pub console_hotkey: String,
    /// Set a marker in the buffer, to cut around in the console later. Only
    /// a new install gets [`default_mark_hotkey`] (`config::default_config`):
    /// a config from before 1.1 gets none, so an update takes no key away
    /// from other programs or from the user's own bindings.
    #[serde(default)]
    pub mark_hotkey: String,
    /// A second binding for each action, beside the one above — a mouse
    /// button or another key. Empty is none; a config from before has none.
    /// Both slots take keys and mouse buttons only: controller bindings live
    /// in [`Self::pad_profiles`] (those written here before are moved there
    /// on loading, `config::migrate_pad_bindings`).
    #[serde(default)]
    pub save_clip_hotkey_alt: String,
    #[serde(default)]
    pub toggle_buffer_hotkey_alt: String,
    #[serde(default)]
    pub screenshot_hotkey_alt: String,
    #[serde(default)]
    pub record_hotkey_alt: String,
    #[serde(default)]
    pub console_hotkey_alt: String,
    #[serde(default)]
    pub mark_hotkey_alt: String,
    /// The controller bindings: one set for every pad, and optionally one per
    /// pad type standing in for it on those pads.
    #[serde(default)]
    pub pad_profiles: PadProfiles,
    /// The pad types ever connected (`PadType::key`: `xbox`, `playstation`,
    /// `nintendo`, `other`) — the settings show the controller section and
    /// the profile tabs by it. Only grows, set by the core.
    #[serde(default)]
    pub pad_families_seen: Vec<String>,
    /// The type of the pad a button was last pressed on — whose bindings the
    /// app names where it names one (dashboard, banners). Set by the core.
    #[serde(default)]
    pub pad_last_used: Option<String>,
    /// Whether that hotkey does anything at all. For whoever wants nothing but
    /// the banner over their game.
    #[serde(default = "yes")]
    pub console_enabled: bool,
    /// How big the console is drawn, 1.0 being the built size. A 1440p screen
    /// two metres away wants more than a 1080p one on the desk.
    #[serde(default = "default_console_scale")]
    pub console_scale: f64,
    /// The screen the console opens on (device name like `\\.\DISPLAY1`), and
    /// the panel's own identity beside it — the device name can have moved to
    /// another panel since this was saved. Same pair as the banner's.
    #[serde(default)]
    pub console_monitor: Option<String>,
    #[serde(default)]
    pub console_monitor_stable_id: Option<String>,
    /// Open on whichever screen has the focus. What the console always did, so
    /// it stays the default.
    #[serde(default = "yes")]
    pub console_follow_active_screen: bool,
    /// Take the console out of the copy protection, so Discord and every other
    /// screen recording can see it. The price is that it then also stands in a
    /// clip saved while it is open — ClippiBoy records the whole screen.
    #[serde(default)]
    pub console_in_capture: bool,
    /// Der violette Schein, der aus den unteren Bildschirmecken aufsteigt,
    /// solange die Konsole offen ist — derselbe Verlauf, in dem der Kopf der
    /// App steht. Er färbt das Spiel dahinter ein, und wem das zu viel Bild
    /// kostet, der schaltet ihn hier ab.
    #[serde(default = "yes")]
    pub console_glow: bool,
    /// Die Gestalt des Docks — siehe [`ConsoleStyle`].
    #[serde(default)]
    pub console_style: ConsoleStyle,
    /// Opened with a controller binding, the console asks Windows for the
    /// focus too, so a game that ignores its controller in the background
    /// leaves the console's steps alone. Off, it stands over the game without
    /// it. Opened from the keyboard it always takes the focus (`console::open`).
    #[serde(default)]
    pub console_take_focus: bool,
    pub auto_start_with_windows: bool,
    pub only_buffer_in_game: bool,
    // Newly added fields need `default` — otherwise `config::load()` throws away
    // the entire saved config on update (audio sources included).
    #[serde(default)]
    pub overlay: OverlayConfig,
    /// Has it already been explained that closing leaves the app in the tray?
    #[serde(default)]
    pub tray_hint_shown: bool,
    /// Has it been said that a lone controller button the game uses (South,
    /// a bumper, the D-pad …) reaches the game as well? Set by `set_hotkeys`
    /// with the first such binding.
    #[serde(default)]
    pub pad_button_hint_shown: bool,
    /// Has it been said that Guide may open Xbox Game Bar too? Set by
    /// `set_hotkeys` with the first binding on Guide.
    #[serde(default)]
    pub guide_hint_shown: bool,
    /// Has the note after the first clip been shown — Discord onto a track of
    /// its own, or turned down where it has one? Set by the main window, and
    /// only once there was Discord to speak of.
    #[serde(default)]
    pub discord_hint_shown: bool,
    /// The "ClippiBoy" mark in the bottom-left corner of clips and screenshots.
    /// On for configs written before it existed, too.
    #[serde(default = "yes")]
    pub watermark: bool,
    /// Whether the setup on first start has been gone through or skipped. A
    /// config from before it existed belongs to someone already set up.
    #[serde(default = "yes")]
    pub setup_done: bool,
    /// The anonymous daily usage ping (`telemetry.rs`). Only a wish until
    /// [`Self::usage_stats_asked`]: nothing goes out before someone said yes.
    #[serde(default = "yes")]
    pub usage_stats: bool,
    /// Whether someone has really chosen: ticked the switch in the setup or in
    /// Behaviour, or answered the notice ("Allow" / "No thanks"). A notice that
    /// only went by is no consent (GDPR, § 25 TDDDG), so the old
    /// `usage_stats_noticed` of 0.8.x is not read — everyone is asked once anew.
    #[serde(default)]
    pub usage_stats_asked: bool,
    /// The local port for the Stream Deck plugin — see [`ControlConfig`].
    #[serde(default)]
    pub control: ControlConfig,
    /// An accent of one's own, as `#rrggbb`, for the app, the banner and the
    /// console alike. `None` is the violet everything was designed in.
    #[serde(default)]
    pub accent_color: Option<String>,
    /// Whether the Colors tab is shown in the settings.
    #[serde(default)]
    pub colors_unlocked: bool,
    #[serde(default)]
    pub accent_mode: AccentMode,
    /// The second colour of [`AccentMode::Gradient`], as `#rrggbb`.
    #[serde(default)]
    pub accent_color_2: Option<String>,
    #[serde(default)]
    pub rgb_speed: RgbSpeed,
    /// Privacy and notices for the friends list — see [`FriendsConfig`].
    #[serde(default)]
    pub friends: FriendsConfig,
    /// The notification sounds — see [`SoundConfig`].
    #[serde(default)]
    pub sounds: SoundConfig,
    /// The webcam — see [`FacecamConfig`].
    #[serde(default, deserialize_with = "lenient_facecam")]
    pub facecam: FacecamConfig,
    /// What "Copy for Discord" has to fit under — see [`DiscordLimit`].
    #[serde(default)]
    pub discord_limit: DiscordLimit,
    /// The switch before 1.1 ("Mute Discord voices when sharing"). Still read
    /// and written so an older ClippiBoy finds it, but no longer decides
    /// anything: [`Self::public_mute_voice`] and [`Self::public_mute_music`] do.
    #[serde(default)]
    pub mute_discord_on_share: bool,
    /// Leave sources marked as voice chat (and Discord) out of what goes
    /// public: share links, Copy for Discord, the channel post. On by default:
    /// friends in a call never agreed to be published. The clip itself, Send
    /// to a friend and Export keep every track.
    #[serde(default = "default_true")]
    pub public_mute_voice: bool,
    /// The same for sources marked as music.
    #[serde(default = "default_true")]
    pub public_mute_music: bool,
    /// Clips, screenshots and recordings older than this many days go to
    /// Recently deleted (`cleanup.rs`); favorites never. `0` is off.
    #[serde(default)]
    pub delete_older_than_days: u32,
    /// Keeps every ClippiBoy window, friends' names, codes and sounds out of a
    /// stream — see `streamer.rs`.
    #[serde(default)]
    pub streamer_mode: StreamerMode,
    /// Post every new clip and screenshot to the connected Discord channel
    /// (`webhook.rs`). Recordings never go on their own.
    #[serde(default)]
    pub webhook_auto_post: bool,
    /// Counts up with every change the core takes in. A window sends back the
    /// one it was given, so a write built on an older copy can be told apart
    /// and merged onto what changed since (`config::accept`) instead of
    /// replacing it.
    #[serde(default)]
    pub revision: u64,
}

/// One notification's sound: on or off, and how loud against the others.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundSetting {
    pub on: bool,
    /// 0 to 1, multiplied with [`SoundConfig::volume`].
    pub volume: f32,
}

impl Default for SoundSetting {
    fn default() -> Self {
        Self {
            on: true,
            volume: 1.0,
        }
    }
}

/// The sounds that go with the notifications (`sounds.rs`). One switch and
/// one level for all of them, and each its own on top.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SoundConfig {
    pub enabled: bool,
    pub volume: f32,
    /// The output device the sounds play on, as its endpoint id; `None` is
    /// Windows' default. One apart from what the buffer records keeps them out
    /// of the clips — a device source records everything played on it.
    pub device: Option<String>,
    /// That device's name, to show it while it is unplugged.
    pub device_name: Option<String>,
    pub clip_saved: SoundSetting,
    pub screenshot: SoundSetting,
    pub recording_started: SoundSetting,
    pub recording_saved: SoundSetting,
    pub buffer_on: SoundSetting,
    pub buffer_off: SoundSetting,
    pub friend_online: SoundSetting,
    pub clip_received: SoundSetting,
    pub error: SoundSetting,
}

impl Default for SoundConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            volume: 0.5,
            device: None,
            device_name: None,
            clip_saved: SoundSetting::default(),
            screenshot: SoundSetting::default(),
            recording_started: SoundSetting::default(),
            recording_saved: SoundSetting::default(),
            buffer_on: SoundSetting::default(),
            buffer_off: SoundSetting::default(),
            friend_online: SoundSetting::default(),
            clip_received: SoundSetting::default(),
            error: SoundSetting::default(),
        }
    }
}

/// Which notification a sound belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SoundKind {
    ClipSaved,
    Screenshot,
    RecordingStarted,
    RecordingSaved,
    BufferOn,
    BufferOff,
    FriendOnline,
    ClipReceived,
    Error,
}

impl SoundConfig {
    pub fn setting(&self, kind: SoundKind) -> SoundSetting {
        match kind {
            SoundKind::ClipSaved => self.clip_saved,
            SoundKind::Screenshot => self.screenshot,
            SoundKind::RecordingStarted => self.recording_started,
            SoundKind::RecordingSaved => self.recording_saved,
            SoundKind::BufferOn => self.buffer_on,
            SoundKind::BufferOff => self.buffer_off,
            SoundKind::FriendOnline => self.friend_online,
            SoundKind::ClipReceived => self.clip_received,
            SoundKind::Error => self.error,
        }
    }
}

/// One controller profile: a binding per action, empty for none — always a
/// `Pad:` binding, optionally behind `Hold:`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PadBindings {
    #[serde(default)]
    pub save_clip: String,
    #[serde(default)]
    pub toggle_buffer: String,
    #[serde(default)]
    pub screenshot: String,
    #[serde(default)]
    pub record: String,
    #[serde(default)]
    pub console: String,
    #[serde(default)]
    pub mark: String,
}

impl PadBindings {
    pub fn get(&self, action: crate::inputpoll::Action) -> &str {
        use crate::inputpoll::Action;
        match action {
            Action::SaveClip => &self.save_clip,
            Action::ToggleBuffer => &self.toggle_buffer,
            Action::Screenshot => &self.screenshot,
            Action::Record => &self.record,
            Action::Console => &self.console,
            Action::Mark => &self.mark,
        }
    }

    pub fn get_mut(&mut self, action: crate::inputpoll::Action) -> &mut String {
        use crate::inputpoll::Action;
        match action {
            Action::SaveClip => &mut self.save_clip,
            Action::ToggleBuffer => &mut self.toggle_buffer,
            Action::Screenshot => &mut self.screenshot,
            Action::Record => &mut self.record,
            Action::Console => &mut self.console,
            Action::Mark => &mut self.mark,
        }
    }

    pub fn is_empty(&self) -> bool {
        crate::inputpoll::Action::ALL
            .iter()
            .all(|action| self.get(*action).trim().is_empty())
    }
}

/// The controller bindings: `all` for every pad, and a profile per pad type
/// that, once there (`Some`), stands in for `all` on those pads entirely.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PadProfiles {
    #[serde(default)]
    pub all: PadBindings,
    #[serde(default)]
    pub xbox: Option<PadBindings>,
    #[serde(default)]
    pub playstation: Option<PadBindings>,
    #[serde(default)]
    pub nintendo: Option<PadBindings>,
}

impl PadProfiles {
    /// The profile, `None` for a type without one of its own.
    pub fn get(&self, profile: crate::bindings::Profile) -> Option<&PadBindings> {
        use crate::bindings::Profile;
        match profile {
            Profile::All => Some(&self.all),
            Profile::Xbox => self.xbox.as_ref(),
            Profile::PlayStation => self.playstation.as_ref(),
            Profile::Nintendo => self.nintendo.as_ref(),
        }
    }

    /// Every profile there is, `all` first.
    pub fn present(&self) -> Vec<(crate::bindings::Profile, &PadBindings)> {
        use crate::bindings::Profile;
        [
            Profile::All,
            Profile::Xbox,
            Profile::PlayStation,
            Profile::Nintendo,
        ]
        .into_iter()
        .filter_map(|profile| self.get(profile).map(|set| (profile, set)))
        .collect()
    }

    /// The bindings a pad of type `ty` goes by: its type's own, else `all`.
    pub fn governing(&self, ty: crate::bindings::PadType) -> &PadBindings {
        self.get(ty.profile()).unwrap_or(&self.all)
    }
}

/// `config` with the pad types in `seen` among the ones ever seen and `used`
/// as the pad last used — `None` when it has all that already.
pub fn remember_pads(
    config: &AppConfig,
    seen: &[crate::bindings::PadType],
    used: Option<crate::bindings::PadType>,
) -> Option<AppConfig> {
    let mut next = config.clone();
    for ty in seen.iter().chain(used.iter()) {
        if !next.pad_families_seen.iter().any(|known| known == ty.key()) {
            next.pad_families_seen.push(ty.key().to_string());
        }
    }
    if let Some(used) = used {
        next.pad_last_used = Some(used.key().to_string());
    }
    (next.pad_families_seen != config.pad_families_seen
        || next.pad_last_used != config.pad_last_used)
        .then_some(next)
}

impl AppConfig {
    /// The pad type a button was last pressed on, if any ever was.
    pub fn pad_last_used(&self) -> Option<crate::bindings::PadType> {
        self.pad_last_used
            .as_deref()
            .and_then(crate::bindings::PadType::from_key)
    }

    /// The binding the app names for `action`: the controller's, from the
    /// profile of the pad last used, when there is one and it binds the
    /// action; else the keyboard's first or second; else the controller's
    /// anyway. Empty when nothing is bound.
    pub fn hotkey_shown(&self, action: crate::inputpoll::Action) -> &str {
        use crate::inputpoll::Action;
        let pad = self
            .pad_profiles
            .governing(self.pad_last_used().unwrap_or_default())
            .get(action);
        let (first, second) = match action {
            Action::SaveClip => (&self.save_clip_hotkey, &self.save_clip_hotkey_alt),
            Action::ToggleBuffer => (&self.toggle_buffer_hotkey, &self.toggle_buffer_hotkey_alt),
            Action::Screenshot => (&self.screenshot_hotkey, &self.screenshot_hotkey_alt),
            Action::Record => (&self.record_hotkey, &self.record_hotkey_alt),
            Action::Console => (&self.console_hotkey, &self.console_hotkey_alt),
            Action::Mark => (&self.mark_hotkey, &self.mark_hotkey_alt),
        };
        if self.pad_last_used().is_some() && !pad.trim().is_empty() {
            pad
        } else if !first.trim().is_empty() {
            first
        } else if !second.trim().is_empty() {
            second
        } else {
            pad
        }
    }

    /// The console's binding as a banner names it ([`Self::hotkey_shown`]).
    /// Empty when there is none.
    pub fn console_hotkey_shown(&self) -> &str {
        self.hotkey_shown(crate::inputpoll::Action::Console)
    }

    /// [`Self::console_hotkey_shown`] as a banner says it — a controller's
    /// buttons named as on the pad last used, this session or before.
    pub fn console_hotkey_spoken(&self) -> String {
        let family = crate::inputpoll::family_pressed()
            .or(self.pad_last_used().map(crate::bindings::PadType::family))
            .unwrap_or_else(crate::inputpoll::family);
        crate::bindings::spoken_for(self.console_hotkey_shown(), family)
    }

    pub fn accent(&self) -> Accent {
        Accent {
            mode: self.accent_mode,
            color: self.accent_color.clone(),
            color_2: self.accent_color_2.clone(),
            speed: self.rgb_speed,
        }
    }
}

/// An accent colour as the config keeps it: `#rrggbb`, lower case — or nothing.
///
/// It ends up in a CSS custom property in three windows, so only this one form
/// gets through; anything else counts as "back to violet".
pub fn clean_accent(color: Option<&str>) -> Option<String> {
    let color = color?.trim();
    let hex = color.strip_prefix('#')?;
    (hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()))
        .then(|| format!("#{}", hex.to_ascii_lowercase()))
}

/// A clip's cam: where it sits, its delay, and whether the file shows it yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipFacecam {
    #[serde(default)]
    pub layout: CamLayout,
    #[serde(default)]
    pub portrait: PortraitLayout,
    pub delay_ms: i32,
    #[serde(default)]
    pub state: FacecamState,
}

/// The camera a save in the editor asks for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FacecamEdit {
    pub layout: CamLayout,
    pub delay_ms: i32,
}

/// `pending` while the cam is being added, `ready` once the file shows what the
/// layout says, `failed` when adding it failed (the file is the clean clip),
/// `baked` when the clean picture is gone and the cam can no longer move.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FacecamState {
    #[default]
    Pending,
    Ready,
    Failed,
    Baked,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    pub id: String,
    pub path: String,
    /// Unix milliseconds.
    pub created_at: i64,
    pub duration_ms: u64,
    pub game: Option<String>,
    pub width: u32,
    pub height: u32,
    pub size_bytes: u64,
    pub thumb_path: Option<String>,
    /// A name given by hand. Without it the gallery shows the file name.
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// Marked with the heart. Doubles as its own category: the file then lives
    /// in the `Favorites` folder, while inside the app the clip stays findable
    /// under its game.
    #[serde(default)]
    pub favorite: bool,
    /// Trim and track mix as they last stood in the editor. `None` means
    /// untouched, i.e. the whole clip with all tracks.
    #[serde(default)]
    pub edit: Option<ClipEdit>,
    /// Where the delivered excerpt sits inside the untouched recording.
    ///
    /// This record **outlives the file**. The individual tracks are stored in
    /// coordinates of the original, so the offset here is what keeps a later
    /// remix in sync — `edit::repair` deliberately keeps it when the recording
    /// itself has gone, and so does discarding one by hand. Whether undo is
    /// still possible is therefore a different question: [`Self::original_available`].
    #[serde(default)]
    pub original: Option<ClipOriginal>,
    /// Is the untouched recording still on disk, so the trim can be undone?
    ///
    /// Derived when the clip is read, not stored — the file can go without the
    /// database hearing about it. Until this existed the editor offered "undo
    /// trim" whenever [`Self::original`] stood, and then failed on a file that
    /// was no longer there.
    #[serde(default)]
    pub original_available: bool,
    /// The cam laid over the clip — its own column, not part of `edit`.
    #[serde(default)]
    pub facecam: Option<ClipFacecam>,
    /// A still instead of a recording. Everything to do with time — trimming,
    /// the tracks, the waveform — does not apply to it.
    #[serde(default)]
    pub screenshot: bool,
    /// Started and stopped by hand rather than cut out of the buffer. It can
    /// run for an hour, so it lives in a folder of its own and keeps no
    /// untouched copy when trimmed.
    #[serde(default)]
    pub recording: bool,
    /// Free labels, set by hand in the player; the gallery filters by one of
    /// them. Each spelling once regardless of case, sorted. They live in a table
    /// of their own (`tags`), not in a column — see `Library::set_tags`.
    #[serde(default)]
    pub tags: Vec<String>,
    /// The markers set inside it (`markers`), in ms from the start of the
    /// file as it was saved — the untouched one, as [`Self::original`] counts:
    /// after a trim the player shifts them by `original.start_ms`. Its
    /// chapters say the same.
    #[serde(default)]
    pub markers: Vec<u64>,
    /// Came from a friend and was not opened yet — it stands in the Inbox
    /// on the Friends page. Everything from before the Inbox counts as seen.
    #[serde(default)]
    pub unseen: bool,
    /// Came from a friend, since 1.1: who, the offer it came with — what a
    /// reaction names — and one's own reaction to it (`reactions.rs`).
    #[serde(default)]
    pub received: Option<Received>,
    /// Friends' reactions to this clip, one per friend it went to.
    #[serde(default)]
    pub reactions: Vec<Reaction>,
}

/// Where a clip from a friend came from, and how one reacted to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Received {
    pub friend_id: String,
    /// The offer's id: the sender knows its own clip by it.
    pub offer: String,
    /// One of the five (`reactions::EMOJI`), or none.
    #[serde(default)]
    pub reaction: Option<String>,
}

/// A friend's reaction to a clip one sent them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reaction {
    pub friend_id: String,
    /// Their name when it came — they may have left the list since.
    pub name: String,
    pub emoji: String,
    /// When, Unix ms.
    pub at: i64,
}

/// A clip in Recently deleted (`trash.rs`): the clip as it was, its `path`
/// pointing into the `.deleted` folder, and where it came from.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trashed {
    pub clip: Clip,
    /// Unix milliseconds.
    pub deleted_at: i64,
    /// When it goes for good, Unix milliseconds.
    pub expires_at: i64,
    /// Where the file lay before; a restore puts it back there.
    pub from_path: String,
}

/// What a library entry is — decides the bottom folder level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipKind {
    Clip,
    Screenshot,
    Recording,
}

impl Clip {
    pub fn kind(&self) -> ClipKind {
        if self.screenshot {
            ClipKind::Screenshot
        } else if self.recording {
            ClipKind::Recording
        } else {
            ClipKind::Clip
        }
    }
}

/// What was set in the editor.
///
/// After saving, the trim sits **in the file** — so `start_ms` and `end_ms`
/// only describe the full range of the current file, i.e. `0 .. duration`.
/// Where that range sat in the original is recorded in [`ClipOriginal`]. The
/// levels, by contrast, are the truth here: they can be changed at any time
/// because the individual tracks stay put alongside.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipEdit {
    /// Trim in milliseconds from the start of the clip.
    pub start_ms: u64,
    pub end_ms: u64,
    #[serde(default)]
    pub tracks: Vec<TrackMix>,
    /// A mix was saved into the file's own audio, with no untouched copy
    /// beside it. The levels then start over at zero (`tracks`), and only this
    /// says that the file no longer sounds as recorded. Unset only by "Undo
    /// trim", which renders the file again from the untouched recording.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub baked: bool,
}

/// The recording that was trimmed away and lives on under
/// `<data>/originals/<clip-id>/` — and where inside it the delivered excerpt
/// sits.
///
/// These numbers are the zero point for everything else: the individual tracks
/// are always in coordinates of the **original**, while the handles in the
/// player are in coordinates of the **current** file. `start_ms` is the offset
/// between the two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipOriginal {
    /// Full length of the untouched recording.
    pub duration_ms: u64,
    /// Where the delivered excerpt starts and ends inside the original.
    pub start_ms: u64,
    pub end_ms: u64,
}

/// How far along rewriting a clip is. Travels to the UI as the `clip-progress`
/// event — a cut at the start re-encodes the picture, and that takes too long
/// for a button with no sign of life.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipProgress {
    pub clip_id: String,
    /// 0 to 1.
    pub progress: f32,
}

/// An audio track as it sits in the finished MP4 file: the main mix first, then
/// the sources that were given their own tracks. A main mix with nothing in it —
/// every source on its own track — is left out on save and is missing here too.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipTrack {
    /// Index among the file's audio tracks, not the ffmpeg stream index.
    pub index: u32,
    pub label: String,
    pub channels: u32,
    /// A file extracted for preview. Track 0 needs none — the video element
    /// plays that one anyway.
    pub preview_path: Option<String>,
}

/// How a track is weighted on export.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackMix {
    pub index: u32,
    pub gain_db: f32,
    pub muted: bool,
}

/// What ClippiBoy keeps out of sight in the app data directory.
///
/// The clips themselves are not in here — those lie in the user's own folder,
/// where they can be seen. These three grow quietly: an original per trimmed
/// clip, the individual tracks per clip with more than one source, a thumbnail
/// each.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageUsage {
    /// The clips, screenshots and recordings themselves, wherever they lie.
    pub clips_bytes: u64,
    /// The untouched recordings of trimmed clips — what "Clear all trims" frees.
    pub originals_bytes: u64,
    /// The clean pictures and cams of facecam clips — what "Bake all" frees.
    #[serde(default)]
    pub facecam_bytes: u64,
    /// Everything else in the same store: an edited screenshot's untouched
    /// picture and marks, and what lies under every screenshot's watermark.
    pub shot_edits_bytes: u64,
    pub tracks_bytes: u64,
    pub thumbs_bytes: u64,
    /// The web views' own folders (WebView2 cache and storage).
    pub cache_bytes: u64,
    /// ffmpeg, downloaded on the first start. Beside the cache in the same
    /// folder, but nothing Windows ever trims.
    pub tools_bytes: u64,
    /// The files in Recently deleted.
    #[serde(default)]
    pub trash_bytes: u64,
}

/// The untouched recordings kept for undoing trims: how many, and how much.
/// Before "Clear all trims" what there is to free, after it what was freed.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrimOriginals {
    pub count: u32,
    pub bytes: u64,
}

/// Something that broke and stands right now (`health`), as the Overview's
/// status card shows it and the banner over the game said it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trouble {
    pub cause: TroubleCause,
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TroubleCause {
    Buffer,
    Video,
    Audio,
}

/// The clip drive is below its low line (`room::low_line`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LowSpace {
    pub free_bytes: u64,
    /// Which drop below the line this is — the window shows its card once
    /// per drop.
    pub drop: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineStatus {
    pub buffer_active: bool,
    pub buffered_seconds: f32,
    pub buffer_bytes: u64,
    pub dropped_frames: u64,
    pub encoder: Option<EncoderId>,
    /// Which rate control the encoder really accepted — see [`RateControl`].
    #[serde(default)]
    pub rate_control: Option<RateControl>,
    pub fps: f32,
    /// Game last detected in the foreground, `None` when none is running.
    pub game: Option<String>,
    /// How long that game has been up, in seconds — `None` when none is
    /// running.
    ///
    /// It counts the **process**, not the foreground: alt-tabbing to the
    /// browser does not end a session, and coming back does not start a second
    /// one. That is the same rule the game audio binding follows, and for the
    /// same reason (`AppState::track_game`).
    #[serde(default)]
    pub game_seconds: Option<u32>,
    /// What is still free on the drive the clips are written to. `None` when
    /// the system would not say.
    ///
    /// Read every ten seconds rather than on every snapshot: the number moves
    /// slowly, and the call can block on a disconnected network share — which
    /// `engine_status` would hand straight to the webview.
    #[serde(default)]
    pub free_bytes: Option<u64>,
    /// A recording started by hand is running.
    #[serde(default)]
    pub recording: bool,
    /// How long it runs so far, by its frames.
    #[serde(default)]
    pub recording_seconds: f32,
    /// Roughly how big the finished file would be.
    #[serde(default)]
    pub recording_bytes: u64,
    /// What its working files take on the drive so far: uncompressed sound
    /// for every source, so far more than the finished file.
    #[serde(default)]
    pub recording_disk_bytes: u64,
    /// Room saving it needs on top (`AppState::recording_room_needed`).
    #[serde(default)]
    pub recording_room_needed: Option<u64>,
    /// The chosen screen is not connected, and the capture runs on this one
    /// instead — its name. `None` while it runs where it was told to.
    #[serde(default)]
    pub screen_fallback: Option<String>,
    /// The webcam, while it runs; `None` when it is off.
    #[serde(default)]
    pub cam: Option<CamStatus>,
    /// ClippiBoy Camera, the virtual camera.
    #[serde(default)]
    pub vcam: Option<crate::vcam::VcamStatus>,
    /// Streamer mode is in effect right now (`streamer::active`).
    #[serde(default)]
    pub streamer: bool,
    /// What broke and stands right now — see [`Trouble`].
    #[serde(default)]
    pub trouble: Vec<Trouble>,
    /// The clip drive is low on room; `None` while it is not.
    #[serde(default)]
    pub low_space: Option<LowSpace>,
}

/// What the cam track is doing, for the Facecam tab and the health log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CamStatus {
    pub state: CamState,
    /// The camera's name.
    pub camera: Option<String>,
    pub fps_in: f32,
    pub fps_out: f32,
    pub duplicates: u64,
    pub fillers: u64,
    pub gaps: u32,
    pub clock: Option<crate::camera::ClockKind>,
    pub encoder: Option<EncoderId>,
    pub ring_seconds: f32,
    pub ring_bytes: u64,
    /// The longest a frame waited for the worker in the last stretch.
    #[serde(default)]
    pub worker_lag_ms: u32,
    /// Camera pictures let go because the worker was behind.
    #[serde(default)]
    pub dropped: u64,
    /// Pictures the encoder had no room for: the one before is held.
    #[serde(default)]
    pub skipped: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum CamState {
    Starting,
    /// Running. ClippiBoy controls the camera, so other apps cannot use it meanwhile.
    Live,
    /// Another app holds the camera.
    Taken {
        by: Option<String>,
    },
    /// Windows' camera privacy blocks desktop apps.
    Blocked,
    NoCamera,
    Failed {
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every cam number is clamped in Rust before it can reach a filter graph.
    #[test]
    fn facecam_numbers_are_clamped_before_they_reach_ffmpeg() {
        let clean = |edit: &dyn Fn(&mut FacecamConfig)| {
            let mut cam = FacecamConfig::default();
            edit(&mut cam);
            clean_facecam(&mut cam);
            cam
        };
        assert_eq!(clean(&|c| c.layout.size = 0.9).layout.size, 0.5);
        assert_eq!(clean(&|c| c.layout.size = 0.01).layout.size, 0.12);
        assert_eq!(clean(&|c| c.layout.size = f32::NAN).layout.size, 0.25);
        assert_eq!(clean(&|c| c.layout.x = -1.0).layout.x, 0.0);
        assert_eq!(clean(&|c| c.layout.y = 2.0).layout.y, 1.0);
        assert_eq!(clean(&|c| c.delay_ms = 1234).delay_ms, 300);
        assert_eq!(clean(&|c| c.delay_ms = -47).delay_ms, -50);
        assert_eq!(clean(&|c| c.delay_ms = 44).delay_ms, 40);
        assert_eq!(clean(&|c| c.fps = 60).fps, 30);
        assert_eq!(clean(&|c| c.portrait.split = 0.9).portrait.split, 0.5);
        assert!((clean(&|c| c.portrait.game_x = f32::NAN).portrait.game_x - 0.5).abs() < 1e-6);
        assert_eq!(clean(&|c| c.portrait.cam_size = 0.9).portrait.cam_size, 0.5);
        assert_eq!(clean(&|c| c.portrait.cam_y = -3.0).portrait.cam_y, 0.0);
        assert_eq!(
            clean(&|c| c.device_id = Some(String::new())).device_id,
            None
        );
    }

    /// A row from before the 9:16 templates reads as the band it was, and an
    /// arrangement from a later version as a band too.
    #[test]
    fn an_old_portrait_row_reads_as_a_band() {
        let old: PortraitLayout = serde_json::from_str(r#"{"split":0.3,"gameX":0.2}"#).unwrap();
        assert_eq!(old.arrangement, PortraitArrangement::Band);
        assert_eq!((old.split, old.game_x), (0.3, 0.2));
        assert_eq!(old.cam_size, PortraitLayout::default().cam_size);
        let later: PortraitLayout =
            serde_json::from_str(r#"{"split":0.3,"gameX":0.2,"arrangement":"triple"}"#).unwrap();
        assert_eq!(later.arrangement, PortraitArrangement::Band);
        let corner = PortraitLayout {
            arrangement: PortraitArrangement::GameOnly,
            ..Default::default()
        };
        let text = serde_json::to_string(&corner).unwrap();
        assert!(text.contains(r#""arrangement":"gameOnly""#), "{text}");
        assert!(text.contains(r#""camSize":"#), "{text}");
    }

    /// Only `#rrggbb` gets into the CSS of three windows — the rest is violet.
    #[test]
    fn an_accent_is_six_hex_digits_or_nothing() {
        assert_eq!(clean_accent(Some(" #3B82F6 ")), Some("#3b82f6".into()));
        assert_eq!(clean_accent(Some("#fff")), None);
        assert_eq!(clean_accent(Some("red")), None);
        assert_eq!(clean_accent(Some("#12345g")), None);
        assert_eq!(clean_accent(Some("#123456; background: url(x)")), None);
        assert_eq!(clean_accent(None), None);
    }

    /// `config::load` throws the **whole** configuration away when it cannot be
    /// parsed — sources, hotkeys, clip directory. A file written before
    /// `excludeGame` existed therefore has to keep loading, or the feature costs
    /// everyone their setup on first start.
    #[test]
    fn a_source_written_before_this_change_still_loads() {
        let old = r#"{
            "id": "src-1",
            "label": "Headphones",
            "kind": { "type": "outputDevice", "deviceId": "dev-1" },
            "enabled": true,
            "gainDb": 0.0,
            "muted": false,
            "solo": false,
            "separateTrack": false
        }"#;
        let parsed: AudioSource = serde_json::from_str(old).expect("old source no longer loads");
        assert_eq!(
            parsed.kind,
            SourceKind::OutputDevice {
                device_id: "dev-1".into(),
            }
        );
    }

    /// The wire format the mixer in `src/lib/types.ts` is written against.
    #[test]
    fn the_source_kinds_are_tagged_the_way_the_ui_expects() {
        let json = |kind: &SourceKind| serde_json::to_string(kind).unwrap();
        assert_eq!(json(&SourceKind::Game), r#"{"type":"game"}"#);
        assert_eq!(
            json(&SourceKind::OutputDevice {
                device_id: "d".into(),
            }),
            r#"{"type":"outputDevice","deviceId":"d"}"#
        );

        // Written by one intermediate version, still has to load — see
        // `config::migrate_sources`.
        let back: SourceKind = serde_json::from_str(r#"{"type":"leftovers"}"#).unwrap();
        assert_eq!(back, SourceKind::Leftovers);
    }

    /// Friend settings written before the clip banner switch and the
    /// favourites-only game notices keep loading, with clip banners on and
    /// game notices for everyone — what they got until then.
    #[test]
    fn friend_settings_from_before_1_0_2_still_load() {
        let old = r#"{
            "invisible": false,
            "shareGame": true,
            "notifyRequests": true,
            "notifyOnline": false,
            "notifyGames": true,
            "notifyWhilePlaying": false,
            "status": "",
            "busy": false,
            "favorites": ["f1"],
            "acceptClips": "all"
        }"#;
        let parsed: FriendsConfig = serde_json::from_str(old).expect("old settings no longer load");
        assert!(parsed.notify_clips);
        assert!(parsed.notify_games);
        assert!(!parsed.notify_games_favorites_only);
        assert_eq!(parsed.favorites, vec!["f1".to_owned()]);
        let json = serde_json::to_value(&parsed).unwrap();
        assert_eq!(json["notifyClips"], true);
        assert_eq!(json["notifyGamesFavoritesOnly"], false);
        assert!(parsed.auto_accept, "accepting by itself comes on with 1.1");
        assert!(parsed.muted.is_empty(), "nobody muted before 1.1");
        assert_eq!(json["autoAccept"], true);
    }

    /// The Inbox flag: a clip written down before it — in Recently deleted,
    /// say — comes back as seen.
    #[test]
    fn a_clip_from_before_the_inbox_counts_as_seen() {
        let old = r#"{"id":"a","path":"C:/a.mp4","createdAt":1,"durationMs":1,"game":null,
            "width":1,"height":1,"sizeBytes":1,"thumbPath":null}"#;
        let clip: Clip = serde_json::from_str(old).unwrap();
        assert!(!clip.unseen);
        // Nor did it come with an offer to react to, or reactions.
        assert!(clip.received.is_none());
        assert!(clip.reactions.is_empty());
    }
}
