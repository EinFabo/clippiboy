import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  HotkeySet,
  PadProfileKey,
  Controllers,
  CameraDevice,
  FacecamEdit,
  FacecamView,
  PortraitLayout,
  AppConfig,
  AudioDevice,
  AudioProcess,
  Tap,
  AudioSource,
  CaptureTarget,
  CaptureThumb,
  Clip,
  ClipProgress,
  ClipTrack,
  MarkerTimeline,
  EncoderInfo,
  EngineStatus,
  LevelMap,
  MixLevel,
  StorageUsage,
  Trashed,
  TrimOriginals,
  TrackMix,
  UpdateInfo,
  UpdateProgress,
  FfmpegStatus,
  ShotEdit,
  ShotRect,
  ShotStep,
  SoundKind,
} from "./types";

/** Is the app running inside the Tauri container? (Plain browser Vite has no IPC.) */
export const inTauri = "__TAURI_INTERNALS__" in window;

/// Translate a local file into a URL the WebView can load.
export function fileUrl(path: string | null): string | undefined {
  if (!path || !inTauri) return undefined;
  return convertFileSrc(path);
}

export const api = {
  listAudioDevices: () => invoke<AudioDevice[]>("list_audio_devices"),
  listCameras: () => invoke<CameraDevice[]>("list_cameras"),
  /** The newest small cam frame after `after`; an empty buffer means none yet. */
  camPreviewFrame: (after: number) => invoke<ArrayBuffer | number[]>("cam_preview_frame", { after }),
  /** The facecam's master switch alone; answers with the saved settings. */
  setFacecamEnabled: (enabled: boolean) => invoke<AppConfig>("set_facecam_enabled", { enabled }),
  openCameraPrivacy: () => invoke<void>("open_camera_privacy"),
  openMicrophonePrivacy: () => invoke<void>("open_microphone_privacy"),
  /** Another try at opening the camera now, without waiting out the back-off. */
  retryCamera: () => invoke<void>("retry_camera"),
  /** ClippiBoy Camera's switch; turning it on may ask Windows for admin rights once. */
  setVirtualCamera: (on: boolean) => invoke<AppConfig>("set_virtual_camera", { on }),
  removeVirtualCamera: () => invoke<AppConfig>("remove_virtual_camera"),
  /** Whether a clip has a live share link (deleting the clip takes it down). */
  linkExists: (id: string) => invoke<boolean>("link_exists", { id }),
  /** False before Windows 11 (build 20348): no per-application capture there. */
  appCaptureSupported: () => invoke<boolean>("app_capture_supported"),
  listAudioProcesses: () => invoke<AudioProcess[]>("list_audio_processes"),
  listCaptureTargets: () => invoke<CaptureTarget[]>("list_capture_targets"),
  /** Small still images of the screens in `ids`, in that order. */
  captureThumbs: (ids: string[]) => invoke<CaptureThumb[]>("capture_thumbs", { ids }),
  listEncoders: () => invoke<EncoderInfo[]>("list_encoders"),

  getConfig: () => invoke<AppConfig>("get_config"),
  /** The logo as RGBA pixels, square, for the tray and the task bar. */
  setLogoIcon: (rgba: number[], size: number) => invoke<void>("set_logo_icon", { rgba, size }),
  /** Answers with the settings as the core keeps them — it corrects some. */
  setConfig: (config: AppConfig) => invoke<AppConfig>("set_config", { config }),
  /** A render or promise error, for the app log. */
  uiError: (message: string) => invoke<void>("ui_error", { message }),
  /** Play a notification sound at `volume` (0–1), switched on or not. */
  previewSound: (kind: SoundKind, volume: number) => invoke<void>("preview_sound", { kind, volume }),
  /** The download link the installer came from, if its name carried one. */
  usageSource: () => invoke<string | null>("usage_source"),
  usageSetHeard: (heard: string | null) => invoke<void>("usage_set_heard", { heard }),
  /** Throws when a combination is invalid or already taken. */
  /** All four at once — the core only accepts them together. */
  setHotkeys: (hotkeys: HotkeySet) => invoke<AppConfig>("set_hotkeys", { hotkeys }),
  /** Opens the core's folder dialog; `null` when it was cancelled. Throws when
   *  the folder is refused or cannot be created or written to. */
  pickClipDir: () => invoke<AppConfig | null>("pick_clip_dir"),
  /** Back to the suggested folder, which the core knows itself. */
  resetClipDir: () => invoke<AppConfig>("reset_clip_dir"),
  defaultClipDir: () => invoke<string>("default_clip_dir"),
  /** Suspend the hotkeys while the settings record a combination. */
  suspendHotkeys: () => invoke<void>("suspend_hotkeys"),
  resumeHotkeys: () => invoke<void>("resume_hotkeys"),
  /** While recording a binding: the core reports the next mouse button or
   *  controller combo as `input-captured` — `keys` listens to mouse buttons
   *  only, `all` to any pad, a type to a pad of that type. */
  captureInput: (on: boolean, filter?: "keys" | PadProfileKey) =>
    invoke<void>("capture_input", { on, filter }),
  /** The controllers ClippiBoy sees. Ask again every few seconds while they
   *  are shown — the core reads them only as long as someone looks; changes
   *  in between come as `controllers-changed`. */
  watchControllers: () => invoke<Controllers>("watch_controllers"),

  /** `revision`: of the settings the row was built on — the core merges the
   *  row against that copy, so what changed elsewhere since stays. */
  addAudioSource: (source: AudioSource, revision?: number) =>
    invoke<AppConfig>("add_audio_source", { source, revision }),
  updateAudioSource: (source: AudioSource, revision?: number) =>
    invoke<AppConfig>("update_audio_source", { source, revision }),
  removeAudioSource: (id: string, revision?: number) =>
    invoke<AppConfig>("remove_audio_source", { id, revision }),

  startBuffer: () => invoke<void>("start_buffer"),
  stopBuffer: () => invoke<void>("stop_buffer"),
  saveClip: (seconds?: number) => invoke<Clip>("save_clip", { seconds }),
  /** The buffer's span and the markers in it; `null` without a buffer. */
  markerTimeline: () => invoke<MarkerTimeline | null>("marker_timeline"),
  /** Save exactly this range (QPC, 100 ns), like any other clip. */
  saveMarkedRange: (from100ns: number, to100ns: number) =>
    invoke<Clip>("save_marked_range", { from: from100ns, to: to100ns }),
  takeScreenshot: () => invoke<Clip>("take_screenshot"),
  /** Start or stop a recording; says whether one runs afterwards. Stopping
      only comes back once the file is written. */
  toggleRecording: () => invoke<boolean>("toggle_recording"),
  /** Close the console over the game and give the focus back to it. */
  closeConsole: () => invoke<void>("close_console"),
  /** The intro on the first start of a version: how far the main window is. */
  introStatus: () =>
    invoke<{ mainReady: boolean; glow: boolean; slow: boolean; running: boolean }>("intro_status"),
  /** The intro's video has started playing. */
  introPlaying: () => invoke<void>("intro_playing"),
  /** The main window has its settings, clips and devices, or gave up on them. */
  introMainReady: () => invoke<void>("intro_main_ready"),
  /** The intro is over: the main window comes up under it. */
  introFinish: () => invoke<void>("intro_finish"),
  /** The intro has faded out above the main window: its window goes. */
  introClose: () => invoke<void>("intro_close"),
  /** Bring the app window up on this clip and close the console. `at` is the
      second the console stood at, so the app carries on there. */
  showClipInApp: (id: string, at: number) =>
    invoke<void>("show_clip_in_app", { id, at }),
  /** Shrink a clip under `megabytes` and put the file on the clipboard. The
      result is the path of that second file, which lies beside the clip. */
  exportForDiscord: (id: string, megabytes: number) =>
    invoke<string>("export_for_discord", { id, megabytes }),
  /** A screenshot under `megabytes` — the PNG if it fits, else a JPEG — as a
      file on the clipboard. */
  exportShotForDiscord: (id: string, megabytes: number) =>
    invoke<string>("export_shot_for_discord", { id, megabytes }),
  status: () => invoke<EngineStatus>("engine_status"),

  appVersion: () => invoke<string>("app_version"),
  /** Throw the Stream Deck token away and generate a new one. */
  regenerateControlToken: () => invoke<AppConfig>("regenerate_control_token"),
  checkUpdate: () => invoke<UpdateInfo | null>("check_update"),
  /** The player let go of a clip: a cam swap it held up goes ahead now. */
  playerReleased: (id: string) => invoke<void>("player_released", { id }),
  /** What the hourly check found — asked for on start, since the event may
   *  have gone out while the window was hidden. */
  pendingUpdate: () => invoke<UpdateInfo | null>("pending_update"),
  installUpdate: () => invoke<void>("install_update"),
  ffmpegStatus: () => invoke<FfmpegStatus>("ffmpeg_status"),
  retryFfmpeg: () => invoke<void>("retry_ffmpeg"),

  listClips: () => invoke<Clip[]>("list_clips"),
  /** Clips from friends that were opened: out of the Inbox. */
  markSeen: (ids: string[]) => invoke<void>("clips_mark_seen", { ids }),
  deleteClip: (id: string) => invoke<void>("delete_clip", { id }),
  listTrash: () => invoke<Trashed[]>("list_trash"),
  restoreClip: (id: string) => invoke<Clip>("restore_clip", { id }),
  purgeClip: (id: string) => invoke<void>("purge_clip", { id }),
  emptyTrash: () => invoke<number>("empty_trash"),
  revealClip: (id: string) => invoke<void>("reveal_clip", { id }),
  updateClip: (
    id: string,
    meta: { title: string | null; description: string | null; game: string | null },
  ) => invoke<Clip>("update_clip", { id, ...meta }),
  /** Replace a clip's tags; comes back with them as the core kept them. */
  setClipTags: (id: string, tags: string[]) =>
    invoke<Clip>("set_clip_tags", { id, tags }),
  /**
   * Put the video file on the clipboard — not the path, the file. In Discord,
   * Ctrl+V then attaches the clip.
   */
  copyClipFile: (id: string) => invoke<void>("copy_clip_file", { id }),
  /** Screenshots only: the picture itself, not the file. */
  copyClipImage: (id: string) => invoke<void>("copy_clip_image", { id }),
  /**
   * Write a screenshot from its original, its marks and its crop.
   *
   * Everything is rebuilt from the untouched picture every time — that is what
   * lets the crop be taken back without losing the marks, and the other way
   * round. Marks and crop are both in pixels of the **original**.
   *
   * A layer is a PNG with alpha at the original's size; only those travel,
   * never the finished picture, so they weigh kilobytes. A blur is an area
   * instead, because a layer can only cover while blurring has to read what is
   * under it — and the order between the two decides what ends up on top.
   */
  writeScreenshot: (
    id: string,
    crop: ShotRect | null,
    steps: ShotStep[],
    marks: string,
  ) => invoke<Clip>("write_screenshot", { id, crop, steps, marks }),
  screenshotEdit: (id: string) => invoke<ShotEdit>("screenshot_edit", { id }),
  /** Open the clip in the Windows default player. */
  openClip: (id: string) => invoke<void>("open_clip", { id }),
  clipboardWriteText: (text: string) =>
    invoke<void>("clipboard_write_text", { text }),
  /** An empty string means there is no text on the clipboard. */
  clipboardReadText: () => invoke<string>("clipboard_read_text"),
  /** Set or take away the heart. The file stays where it is. */
  setClipFavorite: (id: string, favorite: boolean) =>
    invoke<Clip>("set_clip_favorite", { id, favorite }),
  /** Take a game off every clip that has it and file those clips back. */
  clearGame: (game: string) => invoke<void>("clear_game", { game }),
  /**
   * Move the file into the folder it belongs in (game or `Favorites`).
   * Deliberately separate from editing: while the clip is playing in the player,
   * nobody may pull its file out from under it.
   */
  fileClip: (id: string) => invoke<Clip>("file_clip", { id }),
  clipTracks: (id: string) => invoke<ClipTrack[]>("clip_tracks", { id }),
  clipWaveform: (id: string) => invoke<string>("clip_waveform", { id }),
  /**
   * Write the clip exactly as it stands in the editor: mix applied, trim carried
   * out. `startMs`/`endMs` refer to the **current** file's timeline.
   *
   * The clip is replaced in the process — the player must not hold it open while
   * that happens, or the replace fails on Windows.
   */
  applyClipEdit: (
    id: string,
    startMs: number,
    endMs: number,
    tracks: TrackMix[],
    /** The camera the editor asks for; `null` leaves it as it is. */
    facecam: FacecamEdit | null = null,
  ) => invoke<Clip>("apply_clip_edit", { id, startMs, endMs, tracks, facecam }),
  /** Undo the trim: the whole recording back, keep the mix. */
  restoreClipOriginal: (id: string) =>
    invoke<Clip>("restore_clip_original", { id }),
  /**
   * Throw the untouched recording away and keep the trimmed clip. Undo is gone
   * afterwards; the trim stays, and so does the mix.
   */
  discardClipOriginal: (id: string) =>
    invoke<Clip>("discard_clip_original", { id }),
  /** Bakes a clip's cam in for good; the cam can no longer be moved. */
  bakeClipCam: (id: string) => invoke<Clip>("bake_clip_cam", { id }),
  /** What the player needs to show the clip's camera movable; null when it cannot move. */
  clipFacecamView: (id: string) => invoke<FacecamView | null>("clip_facecam_view", { id }),
  /** Where the 9:16 export cuts; stored at once, no file is rewritten. */
  setClipPortrait: (id: string, portrait: PortraitLayout) => invoke<Clip>("set_clip_portrait", { id, portrait }),
  retryRecordingCam: (id: string) => invoke<Clip>("retry_recording_cam", { id }),
  /** Bakes every clip's cam; returns what was freed. */
  bakeAllCams: () => invoke<TrimOriginals>("bake_all_cams"),
  /** What the originals, tracks and thumbnails occupy in the app data folder. */
  storageUsage: () => invoke<StorageUsage>("storage_usage"),
  /** How many trimmed clips keep their untouched recording, and their size. */
  trimOriginals: () => invoke<TrimOriginals>("trim_originals"),
  /** Throw all of those away at once; returns what was freed. */
  discardAllOriginals: () => invoke<TrimOriginals>("discard_all_originals"),
  /**
   * Write a copy of the clip that comes in under `targetBytes`. The clip itself
   * is not touched — this is a second file wherever the user puts it in the
   * save dialog the core opens; the core names the file too, from the title
   * or the file's name (`manual_export_name`). Resolves to the path written,
   * `null` when the user cancelled.
   */
  exportClip: (
    id: string,
    targetBytes: number,
    orientation: "landscape" | "portrait" = "landscape",
    /** The editor's unsaved cam, which a 9:16 export lays out as previewed. */
    facecam: FacecamEdit | null = null,
  ) =>
    invoke<string | null>("export_clip", {
      id,
      targetBytes: Math.floor(targetBytes),
      orientation,
      facecam,
    }),
};

export const events = {
  onLevels: (cb: (levels: LevelMap) => void): Promise<UnlistenFn> =>
    // Window-scoped: only the main window's own stream, under its own name.
    listen<LevelMap>("audio-levels:main", (e) => cb(e.payload), { target: "main" }),
  /** The main track's level beside the sources', for the mixer. */
  onMix: (cb: (mix: MixLevel) => void): Promise<UnlistenFn> =>
    listen<MixLevel>("audio-mix:main", (e) => cb(e.payload), { target: "main" }),
  onStatus: (cb: (s: EngineStatus) => void): Promise<UnlistenFn> =>
    listen<EngineStatus>("engine-status", (e) => cb(e.payload)),
  onClipSaved: (cb: (c: Clip) => void): Promise<UnlistenFn> =>
    listen<Clip>("clip-saved", (e) => cb(e.payload)),
  /** A clip was deleted, from whichever window — every window keeps its own list. */
  onClipDeleted: (cb: (id: string) => void): Promise<UnlistenFn> =>
    listen<string>("clip-deleted", (e) => cb(e.payload)),
  /**
   * Clips changed in the database, from whichever window. No clip comes along:
   * read the list back, a copy could be older than what this window has.
   */
  onClipsChanged: (cb: () => void): Promise<UnlistenFn> => listen("clips-changed", () => cb()),
  /** A mouse button or controller button pressed while recording a binding;
   *  no binding when the core ended the recording itself. */
  onInputCaptured: (cb: (captured: { binding: string | null }) => void): Promise<UnlistenFn> =>
    listen<{ binding: string | null }>("input-captured", (e) => cb(e.payload)),
  onControllersChanged: (cb: (controllers: Controllers) => void): Promise<UnlistenFn> =>
    listen<Controllers>("controllers-changed", (e) => cb(e.payload)),
  /** The core changed the settings by itself (a screen came back under a new name). */
  onConfigChanged: (cb: (config: AppConfig) => void): Promise<UnlistenFn> =>
    listen<AppConfig>("config-changed", (e) => cb(e.payload)),
  onClipProgress: (cb: (p: ClipProgress) => void): Promise<UnlistenFn> =>
    listen<ClipProgress>("clip-progress", (e) => cb(e.payload)),
  /** Writing a stopped recording out, 0 to 1; 1 means done, either way. */
  onRecordingProgress: (cb: (share: number) => void): Promise<UnlistenFn> =>
    listen<number>("recording-progress", (e) => cb(e.payload)),
  onUpdateAvailable: (cb: (info: UpdateInfo) => void): Promise<UnlistenFn> =>
    listen<UpdateInfo>("update-available", (e) => cb(e.payload)),
  onUpdateProgress: (
    cb: (progress: Omit<UpdateProgress, "finished">) => void,
  ): Promise<UnlistenFn> =>
    listen<Omit<UpdateProgress, "finished">>("update-progress", (e) =>
      cb(e.payload),
    ),
  onUpdateDownloaded: (cb: () => void): Promise<UnlistenFn> =>
    listen("update-downloaded", () => cb()),
  onFfmpegStatus: (cb: (status: FfmpegStatus) => void): Promise<UnlistenFn> =>
    listen<FfmpegStatus>("ffmpeg-status", (e) => cb(e.payload)),
  onAudioErrors: (
    cb: (errors: Record<string, string>) => void,
  ): Promise<UnlistenFn> =>
    listen<Record<string, string>>("audio-errors", (e) => cb(e.payload)),
  /** Sources that do run, but not the way one expects. */
  onAudioWarnings: (
    cb: (warnings: Record<string, string>) => void,
  ): Promise<UnlistenFn> =>
    listen<Record<string, string>>("audio-warnings", (e) => cb(e.payload)),
  /** Notes only the mixer's rows show (an application not running). */
  onAudioNotes: (
    cb: (notes: Record<string, string>) => void,
  ): Promise<UnlistenFn> =>
    listen<Record<string, string>>("audio-notes", (e) => cb(e.payload)),
  /**
   * Which processes each source is tapping. For the leftovers there is no
   * device to look at, so this is the only way to see what is in the track.
   */
  onAudioTaps: (
    cb: (taps: Record<string, Tap[]>) => void,
  ): Promise<UnlistenFn> =>
    listen<Record<string, Tap[]>>("audio-taps", (e) => cb(e.payload)),
};
