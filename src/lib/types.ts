// Must match src-tauri/src/model.rs (serde camelCase).

export type DeviceKind = "output" | "input";

/** A camera Windows lists; `id` is its symbolic link. */
export interface CameraDevice {
  id: string;
  name: string;
}

export interface AudioDevice {
  id: string;
  name: string;
  kind: DeviceKind;
  isDefault: boolean;
}

export interface AudioProcess {
  /** The application's root process. */
  pid: number;
  name: string;
  exe: string;
  /** Processes of the application holding an audio session. */
  count?: number;
  /** Any of them playing sound right now. */
  active?: boolean;
  /** The program's icon as a PNG data URL, `null` when Windows will not say. */
  icon?: string | null;
}

/** A process a source taps, named by the core. */
export interface Tap {
  pid: number;
  name: string;
}

/** The mixer's source types. */
export type SourceKind =
  /** The detected game — the backend puts the current process in. */
  | { type: "game" }
  | { type: "outputDevice"; deviceId: string }
  | { type: "inputDevice"; deviceId: string }
  | {
      type: "process";
      pid: number;
      /**
       * The exe behind that pid. A pid dies with the application; this is what
       * lets the backend find the source again after a restart.
       */
      exe: string | null;
      mode: "include" | "exclude";
    };

export interface AudioSource {
  id: string;
  label: string;
  kind: SourceKind;
  enabled: boolean;
  gainDb: number;
  muted: boolean;
  solo: boolean;
  /** Its own audio track in the MP4 instead of the main mix. */
  separateTrack: boolean;
  /** What it carries, for what goes public (Settings → Sharing). */
  role: SourceRole;
  /** A device source's device name, to find it again under another id
   *  (another USB port). Kept up to date by the core. */
  deviceName?: string;
}

/** Voice chat and music can be left out of share links, Copy for Discord and the channel post. */
export type SourceRole = "none" | "voice" | "music";

export type EncoderId = "nvenc" | "amf" | "qsv" | "x264";

/** How the encoder decides how many bits a frame is worth. */
export type RateControl =
  | "quality"
  | "peakConstrainedVbr"
  | "unconstrainedVbr";

export interface EncoderInfo {
  id: EncoderId;
  name: string;
  available: boolean;
  hardware: boolean;
}

export type TargetKind = "monitor" | "window";

/** Die Gestalt des Docks über dem Spiel. Muss zu `ConsoleStyle` in `model.rs`
    passen — der Kern reicht den Wert nur durch, gezeichnet wird er hier. */
export type ConsoleStyle = "dock" | "pill" | "radial";

/** How the accent is laid on. Has to match `AccentMode` in `model.rs`. */
export type AccentMode = "solid" | "gradient" | "rgb";

/** How long one turn of the hue takes in RGB. Matches `RgbSpeed` in `model.rs`. */
export type RgbSpeed = "slow" | "medium";

/** Everything about the accent, as `accent-changed` carries it (`Accent` in `model.rs`). */
export interface Accent {
  mode: AccentMode;
  color: string | null;
  color2: string | null;
  speed: RgbSpeed;
}

export interface CaptureTarget {
  kind: TargetKind;
  id: string;
  /**
   * A monitor's identity that survives a reboot — the panel's device interface
   * path. `id` is the name Windows hands out by enumeration order
   * (`\\.\DISPLAY2`), and that can point at a different screen after the next
   * boot. `null` for windows, and for a monitor Windows will not describe.
   */
  stableId: string | null;
  title: string;
  width: number;
  height: number;
  isPrimary: boolean;
  /**
   * Refresh rate in hertz — for a window, that of the screen it sits on. `null`
   * when Windows does not report it.
   */
  refreshHz: number | null;
  /** A monitor's top-left corner on the virtual desktop, physical pixels; 0 for windows. */
  x: number;
  y: number;
  /** A window's application icon as a PNG data URL, `null` when Windows will not say. */
  icon: string | null;
  /** The window belongs to the detected game. */
  isGame: boolean;
}

/** A screen's small still image for the monitor map (`Thumb` in `stills.rs`). */
export interface CaptureThumb {
  id: string;
  /** A JPEG data URL; `null` for a window, in streamer mode, or with the lock screen in front. */
  jpeg: string | null;
}

/** Where the chosen monitor last stood on the desktop (`TargetRect` in `model.rs`). */
export interface TargetRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface RecordingConfig {
  targetKind: TargetKind;
  targetId: string | null;
  /** The chosen monitor's stable identity; wins over `targetId`. */
  targetStableId: string | null;
  /** The chosen monitor's place when it was picked — an unplugged one is drawn there. */
  targetRect: TargetRect | null;
  width: number;
  height: number;
  fps: number;
  /**
   * Derived from resolution and frame rate, not set by hand. With constant
   * quality the encoder ignores it — it still sizes the memory budget and still
   * governs on an encoder that refuses quality mode.
   */
  bitrateKbps: number;
  /** What the picture is worth, 1 (smallest) to 100 (best). The encoder's own default is 70. */
  quality: number;
  encoder: EncoderId;
  keyframeSeconds: number;
}

export interface BufferConfig {
  /** Switch the buffer on by itself — see `onlyBufferInGame`. */
  autoStart: boolean;
  seconds: number;
  /**
   * How much of the buffer a save writes. `0` means all of it — the behaviour
   * of every version before this setting, and therefore what an existing config
   * keeps doing.
   */
  clipSeconds: number;
  /**
   * Ceiling on what the packet ring may occupy, in megabytes. `0` derives it
   * from bitrate and buffer length.
   */
  memoryMb: number;
}

export type OverlayCorner =
  | "topLeft"
  | "topRight"
  | "bottomLeft"
  | "bottomRight";

/** The banner over the game — every kind of message can be switched off. */
export interface OverlayConfig {
  enabled: boolean;
  onClipSaved: boolean;
  onBufferToggle: boolean;
  onError: boolean;
  onScreenshot: boolean;
  onRecording: boolean;
  /** The REC badge that stands for the whole recording. */
  recBadge: boolean;
  corner: OverlayCorner;
  durationMs: number;
  /** Device name of the screen (`\\.\DISPLAY1`); null = primary. */
  monitor: string | null;
  /** That screen's stable identity; wins over `monitor`. */
  monitorStableId: string | null;
  /** Follow the foreground window instead of a fixed screen. */
  followActiveScreen: boolean;
  /** Banner and error sound when recording breaks on its own. */
  warnOnTrouble: boolean;
}

/**
 * The local port a Stream Deck presses ClippiBoy's buttons through. Listens on
 * 127.0.0.1 only, and every request has to carry the token.
 */
export interface ControlConfig {
  enabled: boolean;
  port: number;
  token: string;
}

/**
 * Was „In der App öffnen" aus der Konsole über dem Spiel mitbringt: der Clip und
 * die Sekunde, an der dort gerade geschaut wurde.
 */
export interface FocusClip {
  id: string;
  at: number;
}

export interface AppConfig {
  recording: RecordingConfig;
  buffer: BufferConfig;
  sources: AudioSource[];
  clipDir: string;
  saveClipHotkey: string;
  toggleBufferHotkey: string;
  screenshotHotkey: string;
  /** Start and stop a recording. */
  recordHotkey: string;
  /** Open the console over the game. */
  consoleHotkey: string;
  /** Set a marker in the buffer, to cut around in the console. */
  markHotkey: string;
  /** A second binding per action beside the first; empty is none. Both take
      keys and mouse buttons only — controllers have {@link padProfiles}. */
  saveClipHotkeyAlt: string;
  toggleBufferHotkeyAlt: string;
  screenshotHotkeyAlt: string;
  recordHotkeyAlt: string;
  consoleHotkeyAlt: string;
  markHotkeyAlt: string;
  /** Controller bindings: one set for every pad, and optionally one per pad
      type standing in for it on those pads. */
  padProfiles: PadProfiles;
  /** Pad types ever connected — set by the core, only grows. */
  padFamiliesSeen: PadType[];
  /** The type of the pad a button was last pressed on — set by the core. */
  padLastUsed: PadType | null;
  /** Whether that hotkey does anything at all. */
  consoleEnabled: boolean;
  /** How big the console is drawn, 0.8 to 1.6. */
  consoleScale: number;
  /** Device name of the screen (`\\.\DISPLAY1`); null = primary. */
  consoleMonitor: string | null;
  consoleMonitorStableId: string | null;
  /** Opens on whichever screen has the focus. Beats the two above. */
  consoleFollowActiveScreen: boolean;
  /** Visible to Discord and any other screen recording — and then also inside a
      clip saved while it is open. */
  consoleInCapture: boolean;
  /** The violet wash rising from the lower corners of the screen while the
      console is open. It tints the game underneath, so it can be switched off. */
  consoleGlow: boolean;
  /** Die Gestalt des Docks — dieselben Knöpfe, anders angeordnet.
      `dock` ist die beschriftete Leiste unten, `pill` das runde Dock ohne
      Beschriftung, `radial` die Aktionen im Kreis mit dem Panel rechts. */
  consoleStyle: ConsoleStyle;
  /** Opened with a controller, the console asks for the focus too (opened
      from the keyboard it always takes it). */
  consoleTakeFocus: boolean;
  autoStartWithWindows: boolean;
  onlyBufferInGame: boolean;
  overlay: OverlayConfig;
  trayHintShown: boolean;
  /** Said once: a lone controller button the game uses reaches the game too. */
  padButtonHintShown: boolean;
  /** Said once: Guide may open Xbox Game Bar as well. */
  guideHintShown: boolean;
  /** Said once, after a clip: Discord onto a track of its own, or turned down. */
  discordHintShown: boolean;
  /** The "ClippiBoy" mark in the bottom-left corner of clips and screenshots. */
  watermark: boolean;
  /** The setup on first start was gone through or skipped. */
  setupDone: boolean;
  /** The anonymous daily usage ping — only a default until `usageStatsAsked`. */
  usageStats: boolean;
  /** Someone really chose: ticked the switch or answered the notice. */
  usageStatsAsked: boolean;
  control: ControlConfig;
  /** An accent of one's own as `#rrggbb`; `null` is the violet. */
  accentColor: string | null;
  /** Whether the Colors tab is shown in the settings. */
  colorsUnlocked: boolean;
  accentMode: AccentMode;
  /** The second colour of the gradient, `#rrggbb`; `null` is the violet. */
  accentColor2: string | null;
  rgbSpeed: RgbSpeed;
  friends: FriendsConfig;
  sounds: SoundConfig;
  facecam: FacecamConfig;
  /** The Discord account "Copy for Discord" has to fit (`model::DiscordLimit`). */
  discordLimit: DiscordLimit;
  /** Voice chat (and Discord) stays out of share links, "Copy for Discord" and the channel post. */
  publicMuteVoice: boolean;
  /** The same for music. */
  publicMuteMusic: boolean;
  /**
   * Clips, screenshots and recordings older than this many days go to Recently
   * deleted (`cleanup.rs`); favorites never. `0` is off.
   */
  deleteOlderThanDays: number;
  /** Keeps the windows, friends' names, codes and sounds out of a stream. */
  streamerMode: StreamerMode;
  /** Post every new clip and screenshot to the connected Discord channel (`webhook.rs`). */
  webhookAutoPost?: boolean;
  /**
   * Counts up with every change the core takes in. Sent back as it came: a
   * write from an older copy is merged onto what changed since, not over it.
   */
  revision: number;
}

/** Streamer mode (`streamer.rs`): `automatic` is on while OBS or Streamlabs runs. */
export type StreamerMode = "off" | "on" | "automatic";

/** Discord's upload limit by account: 20, 50 or 500 MB. */
export type DiscordLimit = "free" | "nitroBasic" | "nitro";

/** The webcam laid over clips (`model::FacecamConfig`). Off by default. */
export interface FacecamConfig {
  enabled: boolean;
  /** The camera's symbolic link; `null` for the first camera. */
  deviceId: string | null;
  deviceName: string | null;
  resolution: CamResolution;
  fps: number;
  layout: CamLayout;
  portrait: PortraitLayout;
  /** −300…300 in steps of 10. */
  delayMs: number;
  inClips: boolean;
  inRecordings: boolean;
  inScreenshots: boolean;
  consolePreview: boolean;
  virtualCamera: boolean;
}

export type CamResolution = "p720" | "p1080";
export type CamShape = "rect" | "rounded" | "circle";

/** Where the cam sits: `x`/`y` 0–1 across the free room, `size` its height over the frame's. */
export interface CamLayout {
  visible: boolean;
  x: number;
  y: number;
  size: number;
  shape: CamShape;
  mirror: boolean;
}

export interface PortraitLayout {
  split: number;
  gameX: number;
  /** The camera as a band on top, a box in a corner, or left out. */
  arrangement: PortraitArrangement;
  /** The corner box, placed like `CamLayout`: 0–1 across the free room. */
  camX: number;
  camY: number;
  /** Its height over the frame's, 0.12–0.5. */
  camSize: number;
}

export type PortraitArrangement = "band" | "corner" | "gameOnly";

export type ClockKind = "device" | "deviceReference" | "sampleTime" | "arrival";

export type CamState =
  | { kind: "starting" }
  | { kind: "live" }
  | { kind: "taken"; by: string | null }
  | { kind: "blocked" }
  | { kind: "noCamera" }
  | { kind: "failed"; message: string };

/** The camera a save in the editor asks for (`model::FacecamEdit`). */
export interface FacecamEdit {
  layout: CamLayout;
  delayMs: number;
}

/** What the player needs to show a clip's camera movable (`facecam::FacecamView`).
    Element time = clip time + lead. */
export interface FacecamView {
  cleanPath: string;
  camPath: string;
  camWidth: number;
  camHeight: number;
  cleanLeadMs: number;
  camLeadMs: number;
  gapsMs: [number, number][];
  /** The clip file has the camera in it. */
  showsCam: boolean;
}

/** ClippiBoy Camera, the virtual camera (`vcam::VcamStatus`). */
export type VcamStatus =
  | { kind: "notInstalled" }
  | { kind: "needsUpdate"; installed: string; bundled: string }
  | { kind: "off" }
  | { kind: "ready" }
  | { kind: "live" };

/** What the cam track is doing (`model::CamStatus`). */
export interface CamStatus {
  state: CamState;
  camera: string | null;
  fpsIn: number;
  fpsOut: number;
  duplicates: number;
  fillers: number;
  gaps: number;
  clock: ClockKind | null;
  encoder: EncoderId | null;
  ringSeconds: number;
  ringBytes: number;
  /** Camera pictures let go because the cam's worker was behind. */
  dropped: number;
  /** Pictures the encoder had no room for. */
  skipped: number;
}

/** One notification's sound. `volume` is 0–1, on top of `SoundConfig.volume`. */
export interface SoundSetting {
  on: boolean;
  volume: number;
}

/** The notification sounds (`sounds.rs`). */
export interface SoundConfig {
  enabled: boolean;
  volume: number;
  /** Output endpoint id the sounds play on; `null` is Windows' default. */
  device: string | null;
  /** Its name, shown while it is unplugged. */
  deviceName: string | null;
  clipSaved: SoundSetting;
  screenshot: SoundSetting;
  recordingStarted: SoundSetting;
  recordingSaved: SoundSetting;
  bufferOn: SoundSetting;
  bufferOff: SoundSetting;
  friendOnline: SoundSetting;
  clipReceived: SoundSetting;
  error: SoundSetting;
}

export type SoundKind = Exclude<keyof SoundConfig, "enabled" | "volume" | "device" | "deviceName">;

/** What friends see of you, and what you hear about them. */
export interface FriendsConfig {
  invisible: boolean;
  shareGame: boolean;
  /** Discord name and picture on the page of a share link. */
  nameOnLinks: boolean;
  /** "Add <name> as friend" under that name on a share link's page. */
  friendOnLinks: boolean;
  notifyRequests: boolean;
  notifyOnline: boolean;
  notifyGames: boolean;
  /** "A friend starts a game" only for favorites. */
  notifyGamesFavoritesOnly: boolean;
  /** Banners about clips between friends: offered, arrived, delivered, missed. */
  notifyClips: boolean;
  /** All friend banners while one's own game runs; off keeps only the clip banners there. */
  notifyWhilePlaying: boolean;
  /** A line of one's own under the name; empty for none. */
  status: string;
  /** Do not disturb: no notices, and clips sent meanwhile are turned down. */
  busy: boolean;
  /** Friend ids pinned to the top — kept only on this PC. */
  favorites: string[];
  /** Friends whose coming online and starting a game stay quiet — only on this PC. */
  muted: string[];
  acceptClips: AcceptClips;
  /** Clips from those `acceptClips` lets through come in without asking
   *  (not over 2 GiB, and only with room for them) — from friends in `acceptedFrom` only. */
  autoAccept: boolean;
  /** Friends a clip was taken from by hand; anyone else's first clip asks. Only on this PC. */
  acceptedFrom: string[];
  /** Friends in the same game go onto a new clip as tags ("with Luca"). */
  tagFriends: boolean;
  /** "Using ClippiBoy" in one's Discord status (`presence.rs`). */
  discordStatus: boolean;
  /** The Overview's once-only "Show it to your friends" card (`coldStart.ts`). */
  shareCard: ShareCard;
}

/** One of the user's own group links, as the server lists it. */
export interface GroupLink {
  code: string;
  url: string;
  createdAt: number;
  expiresAt: number;
  /** People in it, the owner included. */
  members: number;
}

/** Where that card stands: the clip it is for, and whether it is over. */
export interface ShareCard {
  clip: string | null;
  done: boolean;
}

/** Whose clips may be offered at all. */
export type AcceptClips = "all" | "favorites" | "off";

export interface FriendUser {
  id: string;
  username: string;
  displayName: string;
  avatar: string | null;
}

export interface FriendMe extends FriendUser {
  friendCode: string;
  allowRequests: boolean;
}

export interface FriendPending extends FriendUser {
  /** When the request was made, ms since the epoch. */
  since: number;
}

export interface FriendPresence {
  game: string | null;
  /** When the game started, ms since the epoch. */
  since: number | null;
  status: string | null;
  busy: boolean;
}

/** Everything the Friends page draws — the core sends it whole on every change. */
export interface FriendsView {
  signedIn: boolean;
  signingIn: boolean;
  connected: boolean;
  me: FriendMe | null;
  lists: {
    friends: FriendUser[];
    incoming: FriendPending[];
    outgoing: FriendPending[];
    blocked: FriendUser[];
  };
  /** Online friends by id; missing means offline. */
  presence: Record<string, FriendPresence>;
  /** When an offline friend was last seen, ms since the epoch. */
  lastSeen: Record<string, number>;
  /** The last `clippiboy://add?code=…` link — goes into the Add field once per `seq`. */
  add: { code: string; seq: number } | null;
  /** The last `clippiboy://group?code=…` link — offered to join once per `seq`. */
  group: { code: string; seq: number } | null;
  /** The lists have been fetched since signing in. */
  loaded: boolean;
}

/** A clip on its way to or from a friend — see `share.rs`. */
export interface Transfer {
  id: string;
  direction: "out" | "in";
  friendId: string;
  friendName: string;
  name: string;
  size: number;
  moved: number;
  stage: "preparing" | "asking" | "moving" | "done" | "declined" | "expired" | "cancelled" | "failed";
  error: string | null;
  /** Out: the clip sent. In: the clip in one's own library once it is in. */
  clipId: string | null;
  game: string | null;
  durationMs: number;
  screenshot: boolean;
  recording: boolean;
  /** Out, done: every byte went out, but their app never confirmed it arrived. */
  unconfirmed?: boolean;
  /** Declined: "manual" when they pressed Decline, "auto" when their app said
      no on its own (Do not disturb, "Who can send me clips"); null from an app
      before 1.0.2, which does not say. */
  refusal?: Refusal | null;
  /** In, asking: when the offer runs out, ms since the epoch. */
  expiresAt?: number | null;
  /** Offered from the outbox rather than by hand: it stays open ten minutes. */
  queued?: boolean;
}

/** What "Send" did: offered now, or kept in the outbox for later. */
export type Sent = "sent" | "queued";

/** A clip in the outbox, waiting for a friend who is offline or busy (`outbox.rs`). */
export interface Waiting {
  id: string;
  friendId: string;
  clipId: string;
  /** When it was queued, ms since the epoch. */
  queuedAt: number;
  /** Being offered right now — its transfer is in the list besides. */
  delivering: boolean;
}

/** Who said no to an offer (`share::Refusal`). */
export type Refusal = "auto" | "manual";

/** `pending` while the cam is being added, `ready` once the file shows it, `failed`, or `baked` in for good. */
export type FacecamState = "pending" | "ready" | "failed" | "baked";

/** A clip's cam (`model::ClipFacecam`). */
export interface ClipFacecam {
  layout: CamLayout;
  portrait: PortraitLayout;
  delayMs: number;
  state: FacecamState;
}

export interface Clip {
  id: string;
  path: string;
  createdAt: number;
  durationMs: number;
  game: string | null;
  width: number;
  height: number;
  sizeBytes: number;
  thumbPath: string | null;
  /** A name given by hand; without it the gallery shows the file name. */
  title: string | null;
  description: string | null;
  /**
   * Marked with the heart — and a category of its own: the file then lives in
   * the `Favorites` folder, while inside the app the clip stays under its game.
   */
  favorite: boolean;
  /** Trim and mix from the editor; `null` means untouched. */
  edit: ClipEdit | null;
  /**
   * Is the untouched recording still beside it? Then this clip is trimmed and
   * can be pulled open again with `restoreClipOriginal`.
   */
  original: ClipOriginal | null;
  /**
   * Is the untouched recording still on disk, so the trim can be undone?
   *
   * A separate question from `original` above: that record outlives the file,
   * because the individual tracks are stored in its coordinates.
   */
  originalAvailable: boolean;
  /** The cam over the clip; `null` for a clip without one. */
  facecam: ClipFacecam | null;
  /**
   * A still instead of a recording. Everything to do with time — the duration,
   * the trim, the individual tracks, the waveform — does not apply to it, and
   * the core turns those requests away.
   */
  screenshot: boolean;
  /**
   * Started and stopped by hand instead of cut out of the buffer. Has a chip
   * and a folder of its own, and can run for an hour.
   */
  recording: boolean;
  /**
   * Free labels, set in the player. The core keeps each spelling once
   * regardless of case and sorts them; the gallery filters by one at a time.
   */
  tags: string[];
  /** Markers set inside it, ms from the start of the file as saved — the
      untouched one: after a trim they shift by `original.startMs`. Empty
      for clips from before 1.1. */
  markers?: number[];
  /** Came from a friend and was not opened yet: it stands in the Inbox. */
  unseen?: boolean;
  /** Came from a friend, since 1.1: who, the offer — what a reaction names —
      and one's own reaction (`reactions.rs`). */
  received?: Received | null;
  /** Friends' reactions to one's own clip, one per friend. */
  reactions?: Reaction[];
}

/** Where a clip from a friend came from, and one's own reaction to it. */
export interface Received {
  friendId: string;
  offer: string;
  reaction: string | null;
}

/** A friend's reaction to a clip one sent them. */
export interface Reaction {
  friendId: string;
  /** Their name when it came. */
  name: string;
  emoji: string;
  /** Unix ms. */
  at: number;
}

/** A marker in the buffer (`markers.rs`), on the QPC clock (100 ns). */
export interface Marker {
  at100ns: number;
  wallMs: number;
}

/** The buffer as the console's Markers section draws it (`marker_timeline`). */
export interface MarkerTimeline {
  oldest100ns: number;
  newest100ns: number;
  /** When this was read, on the same clock. */
  now100ns: number;
  markers: Marker[];
}

/**
 * What is set on the clip — the state that was written into the file
 * geschrieben wurde.
 */
export interface ClipEdit {
  /**
   * The full range of the **current** file, i.e. `0 .. durationMs`. Since saving,
   * the trim sits in the file itself; where it sat in the original is recorded in
   * {@link ClipOriginal}.
   */
  startMs: number;
  endMs: number;
  /** The levels currently baked into the file's audio track. */
  tracks: TrackMix[];
  /**
   * A mix sits in the file's own audio with no untouched copy beside it: the
   * levels start over at zero, and the file no longer sounds as recorded.
   */
  baked?: boolean;
}

/**
 * The untouched recording of a trimmed clip — and where the delivered
 * Ausschnitt in ihr sitzt.
 *
 * `startMs` is at the same time the offset by which the individual tracks are
 * shifted against the video: the tracks stay untrimmed and are always in
 * Koordinaten des Originals.
 */
export interface ClipOriginal {
  durationMs: number;
  startMs: number;
  endMs: number;
}

/** How far along rewriting a clip is. */
export interface ClipProgress {
  clipId: string;
  /** 0 bis 1. */
  progress: number;
}

/**
 * One individual track of a clip. The main mix comes first, then the sources
 * that were given their own track — unless nothing ever ran into the main mix,
 * in which case the clip has none and the first track is a source.
 */
export interface ClipTrack {
  index: number;
  label: string;
  channels: number;
  /**
   * The stored individual track. `null` means the clip has only one audio track
   * and that sits in the video file itself — then there is nothing to mix.
   */
  previewPath: string | null;
}

/** How a track is weighted while mixing. */
export interface TrackMix {
  index: number;
  gainDb: number;
  muted: boolean;
}

/** What ClippiBoy keeps out of sight in the app data directory. */
export interface StorageUsage {
  /** The clips, screenshots and recordings themselves. */
  clipsBytes: number;
  originalsBytes: number;
  /** Clean pictures and cams of facecam clips — what "Bake all" frees. */
  facecamBytes: number;
  shotEditsBytes: number;
  tracksBytes: number;
  thumbsBytes: number;
  /** The web views' own folders. */
  cacheBytes: number;
  /** ffmpeg, downloaded on the first start. */
  toolsBytes: number;
  /** The files in Recently deleted. */
  trashBytes: number;
}

/** A clip in Recently deleted (`model::Trashed`). */
export interface Trashed {
  clip: Clip;
  /** Unix milliseconds. */
  deletedAt: number;
  /** When it goes for good, Unix milliseconds. */
  expiresAt: number;
  fromPath: string;
}

/** Untouched recordings kept to undo trims — what "Clear all trims" frees. */
export interface TrimOriginals {
  count: number;
  bytes: number;
}

export interface EngineStatus {
  bufferActive: boolean;
  bufferedSeconds: number;
  bufferBytes: number;
  droppedFrames: number;
  encoder: EncoderId | null;
  /** What the encoder really does about bitrate. `null` until one is running. */
  rateControl: RateControl | null;
  fps: number;
  /** Game last detected in the foreground. */
  game: string | null;
  /**
   * How long that game has been up, in seconds; `null` when none is running.
   *
   * Counts the process, not the foreground — alt-tabbing to the browser does
   * not end a session and coming back does not start a second one.
   */
  gameSeconds: number | null;
  /** What is still free on the drive the clips go to; `null` when unknown. */
  freeBytes: number | null;
  /** A recording started by hand is running. */
  recording: boolean;
  /** How long it runs so far. */
  recordingSeconds: number;
  /** Roughly how big the finished file would be. */
  recordingBytes: number;
  /** What its working files take on the drive so far. */
  recordingDiskBytes: number;
  /** Room saving it needs on top; `null` without a recording. */
  recordingRoomNeeded: number | null;
  /** The chosen screen is not connected and capture runs on this one instead —
      its name. `null` while it runs where it was told to. */
  screenFallback: string | null;
  /** The webcam while it runs; `null` when it is off. */
  cam: CamStatus | null;
  vcam: VcamStatus | null;
  /** Streamer mode is in effect right now. */
  streamer: boolean;
  /** What broke and stands right now — the Overview's card shows it. */
  trouble: Trouble[];
  /** The clip drive is below its low line; `null` while it is not. */
  lowSpace: LowSpace | null;
}

/** Something that broke on its own: the buffer, the picture or a sound source. */
export interface Trouble {
  cause: "buffer" | "video" | "audio";
  title: string;
  detail: string;
}

/** The clip drive is low on room. `drop` counts the drops below the line: the
 *  card shows once per drop. */
export interface LowSpace {
  freeBytes: number;
  drop: number;
}

/** A rectangle in pixels of a screenshot's original. */
export interface ShotRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/**
 * One step of a screenshot's annotation, in the order it was drawn.
 *
 * A layer covers what is under it, a blur reads it — so the two cannot be
 * merged into one picture, and their order is what decides what ends up on top.
 */
export type ShotStep =
  | (ShotRect & { kind: "blur"; radius: number; ellipse: boolean })
  | { kind: "layer"; png: number[] };

/** What a screenshot's editor stands on when it opens. */
export interface ShotEdit {
  crop: ShotRect | null;
  /** The marks as the editor keeps them — opaque to the core. */
  marks: string;
  /** The original with the crop but without the marks: what is drawn on. */
  basePath: string | null;
  /** The untouched picture: what is cropped from. */
  originalPath: string | null;
  originalWidth: number;
  originalHeight: number;
  /**
   * What lies under the watermark, and where in the original. Set means the
   * finished picture gets the mark anew wherever its corner ends up — the
   * editor lays this piece over the grounds and shows the mark where it lands.
   */
  underPath: string | null;
  underRect: ShotRect | null;
}

/** What a banner is about (`BannerEvent` in `overlay.rs`): each is drawn its own way. */
export type BannerEvent =
  | "clipSaving"
  | "clipSaved"
  | "clipFailed"
  | "clipFinishing"
  | "upkeepFinishing"
  | "momentMarked"
  | "markerFailed"
  | "shotTaking"
  | "shotSaved"
  | "shotFailed"
  | "recordingStarted"
  | "recordingSaving"
  | "recordingSaved"
  | "recordingWontStart"
  | "recordingFailed"
  | "recordingBroke"
  | "recordingCutShort"
  | "bufferOn"
  | "bufferOff"
  | "bufferWontStart"
  | "bufferRestarted"
  | "screenResized"
  | "screenMoved"
  | "bufferStopped"
  | "pictureFroze"
  | "audioMissing"
  | "audioMismatch"
  | "captureBroke"
  | "cameraStopped"
  | "encoderFailing"
  | "driveFilling"
  | "driveFull"
  | "settingsUnreadable"
  | "consoleBlocked"
  | "keepsRunning"
  | "hotkeysBlocked"
  | "friendOnline"
  | "friendPlays"
  | "friendRequest"
  | "friendAccepted"
  | "friendsNow"
  | "clipOffered"
  | "clipArrived"
  | "clipDelivered"
  | "clipDeclined"
  | "clipUnanswered"
  | "clipUndelivered"
  | "clipExpired"
  | "clipReaction"
  | "clipBundle";

/** Payload of the `overlay-banner` event (overlay window only). */
export interface OverlayBanner {
  event: BannerEvent;
  title: string;
  /** More than one line only where each stands for itself. */
  detail: string | null;
  thumbPath: string | null;
  /** The game as it stands in `detail`. */
  game: string | null;
  /** How long the clip is, or how much the buffer keeps. */
  seconds: number | null;
  /** The friend as they stand in the text; none in streamer mode. */
  name: string | null;
  /** A friend's picture; none in streamer mode. */
  avatar: string | null;
  /** The console's hotkey as it stands in `detail`. */
  hotkey: string | null;
  /** How many clips, friends or reactions it is about. */
  count: number | null;
  emoji: string | null;
  /** One of several clips waits for an answer. */
  offer: boolean;
  /** For something under way: the longest its banner stands without a result. */
  durationMs: number;
  /** The shortest standing time is set, so the build-up hurries. */
  brisk: boolean;
  /** The screen corner the window stands in — the half cards hug its edge. */
  corner: OverlayCorner;
}

/** Payload of the `overlay-place` event: what the REC badge has to know. */
export interface OverlayPlace {
  corner: OverlayCorner;
  recBadge: boolean;
}

export type LevelMap = Record<string, number>;

/** The level of the whole clip, left and right — a power sum over every
 *  audible source, all tracks together, worked out by the core (`audio::engine::clip_level`). */
export interface MixLevel {
  l: number;
  r: number;
}

/** What `check_update` reports about a newer version. */
export interface UpdateInfo {
  version: string;
  currentVersion: string;
  notes: string | null;
  date: string | null;
}

/** Where ffmpeg stands — fetched once on first start. */
export type FfmpegStatus =
  | { state: "checking" | "unpacking" | "ready" }
  | { state: "downloading"; downloaded: number; total: number | null }
  | { state: "failed"; error: string; retryInSecs: number };

/** How far the download of an update has come. */
export interface UpdateProgress {
  downloaded: number;
  /** `null` when the server does not say how large the package is. */
  total: number | null;
  /** The package is in; the installer is being started. */
  finished: boolean;
}

/** The config fields that hold a hotkey binding — first and second per action. */
export type HotkeyField =
  | "saveClipHotkey"
  | "toggleBufferHotkey"
  | "screenshotHotkey"
  | "recordHotkey"
  | "consoleHotkey"
  | "markHotkey"
  | "saveClipHotkeyAlt"
  | "toggleBufferHotkeyAlt"
  | "screenshotHotkeyAlt"
  | "recordHotkeyAlt"
  | "consoleHotkeyAlt"
  | "markHotkeyAlt";

/** The actions a hotkey can do, as a controller profile names them. */
export type PadAction = "saveClip" | "toggleBuffer" | "screenshot" | "record" | "console" | "mark";

/** One controller profile: a `Pad:` binding per action, "" for none. */
export type PadBindings = Record<PadAction, string>;

/** What a pad is, for the profile it goes by: one of three types, or another
    pad, which always goes by the profile for all. GameCube counts as Nintendo. */
export type PadType = "xbox" | "playstation" | "nintendo" | "other";

/** The pad types that can have a profile of their own. */
export type ProfileType = Exclude<PadType, "other">;

/** A tab of the controller section: every pad, or one type. */
export type PadProfileKey = "all" | ProfileType;

/** `all` for every pad; a type's profile, once there, replaces it on those
    pads entirely. `null`: that type goes by `all`. */
export interface PadProfiles {
  all: PadBindings;
  xbox: PadBindings | null;
  playstation: PadBindings | null;
  nintendo: PadBindings | null;
}

/** A controller ClippiBoy sees (`watch_controllers`). */
export interface Controller {
  name: string;
  /** Whose names its buttons carry. */
  family: "xbox" | "playstation" | "nintendo" | "gamecube";
  /** Which profile it goes by. */
  padType: PadType;
}

/** The controllers for the settings. */
export interface Controllers {
  /** Looked for since the page asked — before that, `pads` says nothing. */
  ready: boolean;
  /** Why controllers cannot be read at all (SDL3.dll missing …), else null. */
  unavailable: string | null;
  pads: Controller[];
  /** Whose names buttons are shown with: the pad pressed last, else the first. */
  family: Controller["family"];
  /** The type of that same pad; null with none connected. */
  inUse: PadType | null;
}

/** Every binding at once, as `set_hotkeys` takes them. */
export interface HotkeySet {
  saveClip: string;
  toggleBuffer: string;
  screenshot: string;
  record: string;
  console: string;
  mark: string;
  saveClipAlt: string;
  toggleBufferAlt: string;
  screenshotAlt: string;
  recordAlt: string;
  consoleAlt: string;
  markAlt: string;
  /** The controller profiles, checked together with the keys. */
  pads: PadProfiles;
}
