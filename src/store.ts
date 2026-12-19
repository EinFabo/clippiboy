import { create } from "zustand";
import { useStorageInfo } from "./lib/storageInfo";
import { changedPart } from "./lib/same";
import { coalesce } from "./lib/coalesce";
import { settleInPool } from "./lib/pool";
import { Outbox } from "./lib/outbox";
import { removeSourceWrite, sourceWrite } from "./lib/sourceWrite";
import { simulatedLevel } from "./lib/meter";
import { api, events, inTauri } from "./lib/ipc";
import { toast } from "./lib/toastBus";
import * as mock from "./lib/mock";
import type {
  HotkeyField,
  PadProfiles,
  AppConfig,
  AudioDevice,
  CameraDevice,
  CamStatus,
  FacecamEdit,
  PortraitLayout,
  VcamStatus,
  AudioProcess,
  Tap,
  AudioSource,
  CaptureTarget,
  Clip,
  Trashed,
  EncoderInfo,
  LevelMap,
  MixLevel,
  RateControl,
  ShotRect,
  ShotStep,
  TrackMix,
  TrimOriginals,
  UpdateInfo,
  UpdateProgress,
  FfmpegStatus,
  LowSpace,
  Trouble,
} from "./lib/types";

export type SettingsTab =
  | "hotkeys"
  | "general"
  | "notifications"
  | "console"
  | "facecam"
  | "storage"
  | "sharing"
  | "friends"
  | "about"
  | "colors";

export interface EngineState {
  ready: boolean;
  config: AppConfig;
  /** The cameras Windows lists; loaded when Settings opens. */
  cameras: CameraDevice[];
  /** The list was read at least once, so an empty one means "none", not "not asked". */
  camerasLoaded: boolean;
  /** The app's version, read once at the start; `null` until then. */
  appVersion: string | null;
  refreshCameras: () => Promise<void>;
  /** What the webcam is doing; `null` while it is off. */
  camStatus: CamStatus | null;
  vcamStatus: VcamStatus | null;
  /** ClippiBoy Camera on or off; on runs the elevated setup when needed. */
  setVirtualCamera: (on: boolean) => Promise<void>;
  removeVirtualCamera: () => Promise<void>;
  devices: AudioDevice[];
  processes: AudioProcess[];
  /** Can a single application be recorded here (Windows 11)? Browser mode: yes.
   *  `null` until the core has answered. */
  appCapture: boolean | null;
  targets: CaptureTarget[];
  encoders: EncoderInfo[];
  clips: Clip[];
  /** Recently deleted, the latest deletion first. */
  trash: Trashed[];
  levels: LevelMap;
  /** The clip's main track, beside `levels`. */
  mix: MixLevel;
  sourceErrors: Record<string, string>;
  /** The source runs, but doubled or on a fallback clock — not an error, but
   *  something you want to know before recording. */
  sourceWarnings: Record<string, string>;
  /** Notes for the mixer's rows alone — an application closed for now is no
   *  trouble to raise over a game or on the Video page. */
  sourceNotes: Record<string, string>;
  /** Which processes each source taps. Only the leftovers have no other way of
   *  showing what is actually in the track. */
  taps: Record<string, Tap[]>;
  bufferActive: boolean;
  /** A recording started by hand is running. */
  recording: boolean;
  recordingSeconds: number;
  recordingBytes: number;
  recordingDiskBytes: number;
  recordingRoomNeeded: number | null;
  /** Free room on the clip drive; `null` when unknown. */
  freeBytes: number | null;
  /** Stopping writes the file out — seconds for a long one. */
  recordingSaving: boolean;
  /** How far that has got, 0 to 1; `null` while nothing is being written.
      Comes from the core, so a stop by hotkey shows as well. */
  recordingProgress: number | null;
  bufferedSeconds: number;
  /** The screen standing in for a chosen one that is not connected — see
      `EngineStatus.screenFallback`. */
  screenFallback: string | null;
  /** What broke on its own and stands right now — `EngineStatus.trouble`. */
  trouble: Trouble[];
  /** The clip drive is low on room — `EngineStatus.lowSpace`. */
  lowSpace: LowSpace | null;
  /** Bytes the packet ring currently holds — against the memory budget. */
  bufferBytes: number;
  /** What the encoder really does about bitrate. `null` while nothing runs. */
  rateControl: RateControl | null;
  /** Game detected in the foreground, reported by the core. */
  detectedGame: string | null;
  /**
   * When this window first saw `detectedGame`, ms since the epoch; `null`
   * without one. The automatic start sets off then — the Overview gives it a
   * moment before it calls an off buffer a warning.
   */
  detectedGameSince: number | null;
  /** A newer version the core has found and not yet installed. */
  update: UpdateInfo | null;
  /** The running download of `update`; `null` while none runs. */
  updateProgress: UpdateProgress | null;
  /** ffmpeg is fetched on first start; clips wait for it. */
  ffmpeg: FfmpegStatus;
  lastError: string | null;
  /** The open tab in the settings. Here rather than in the page, so it is still
      standing when you come back from another page. */
  settingsTab: SettingsTab;
  /** The setup asked for again from the settings; on first start the config's
      `setupDone` opens it by itself. */
  setupOpen: boolean;

  init: () => Promise<void>;
  setUpdate: (update: UpdateInfo | null) => void;
  setSettingsTab: (tab: SettingsTab) => void;
  setSetupOpen: (open: boolean) => void;
  dismissError: () => void;
  /**
   * Download and install `update`. Only comes back if that failed — on
   * success Windows quits the app and starts the installer.
   */
  installUpdate: () => Promise<void>;
  refreshSources: () => Promise<void>;
  refreshTargets: () => Promise<void>;
  patchConfig: (patch: Partial<AppConfig>) => Promise<void>;
  /** Change some hotkeys and, with `pads`, the controller profiles; all go to
      the core together, it only accepts them so. */
  setHotkeys: (
    changes: Partial<Pick<AppConfig, HotkeyField>>,
    pads?: PadProfiles,
  ) => Promise<void>;
  /** The core asks for the folder in its own dialog; `false` when cancelled. */
  pickClipDir: () => Promise<boolean>;
  resetClipDir: () => Promise<void>;
  /** New token for the Stream Deck port; the old one stops working at once. */
  regenerateControlToken: () => Promise<void>;
  upsertSource: (source: AudioSource) => Promise<void>;
  removeSource: (id: string) => Promise<void>;
  toggleBuffer: () => Promise<void>;
  saveClip: () => Promise<void>;
  takeScreenshot: () => Promise<void>;
  toggleRecording: () => Promise<void>;
  deleteClip: (id: string) => Promise<void>;
  /** Several at once: the gallery drops them in one go, the core moves a few at
   *  a time. A refused one comes back, like with `deleteClip`. */
  deleteClips: (ids: string[]) => Promise<void>;
  /** Back from Recently deleted into the gallery. */
  restoreClip: (id: string) => Promise<void>;
  /** One clip out of Recently deleted, for good. */
  purgeClip: (id: string) => Promise<void>;
  /** All of Recently deleted, for good. */
  emptyTrash: () => Promise<void>;
  updateClip: (id: string, meta: ClipMeta) => Promise<void>;
  /** Set or take away the heart. */
  setFavorite: (id: string, favorite: boolean) => Promise<void>;
  /** Replace a clip's tags — the whole list, not one tag. */
  setClipTags: (id: string, tags: string[]) => Promise<void>;
  /**
   * Move the file into its folder — after a change of game or heart. Kept apart
   * from editing so the player does not lose its file mid-playback: it only calls
   * this on close.
   */
  fileClip: (id: string) => Promise<void>;
  /** Remove one game from every clip — the clips themselves stay. */
  clearGame: (game: string) => Promise<void>;
  /**
   * Den Clip so schreiben, wie er im Editor steht: Mischung eingerechnet,
   * trim carried out. Touches the file itself, not just the database.
   */
  applyClipEdit: (
    id: string,
    startMs: number,
    endMs: number,
    tracks: TrackMix[],
    facecam?: FacecamEdit | null,
  ) => Promise<Clip | undefined>;
  /** Undo the trim and pull the whole recording back. */
  restoreClipOriginal: (id: string) => Promise<void>;
  /** Throw the untouched recording away, keep the trimmed clip. */
  discardClipOriginal: (id: string) => Promise<void>;
  bakeClipCam: (id: string) => Promise<void>;
  /** Where a clip's 9:16 export cuts; stored at once. */
  setClipPortrait: (id: string, portrait: PortraitLayout) => Promise<void>;
  /** The same for every trimmed clip at once. Returns what was freed. */
  discardAllOriginals: () => Promise<TrimOriginals>;
  /**
   * Write a screenshot from its original, its marks and its crop — see
   * `api.writeScreenshot`.
   */
  writeScreenshot: (
    id: string,
    crop: ShotRect | null,
    steps: ShotStep[],
    marks: string,
  ) => Promise<void>;
}

/** A clip's hand-editable fields. */
export interface ClipMeta {
  title: string | null;
  description: string | null;
  game: string | null;
}

/**
 * The real settings were read from the core. Until then `config` is the mock;
 * writing it would put its values (a made-up token, say) over the real ones.
 */
let configLoaded = false;

/**
 * This window's settings writes, one at a time (see `Outbox`): each goes out
 * on the core's answer to the one before, so a switch flipped and flipped
 * back, or a slider dragged back to where it started, is not merged away as
 * "unchanged". What is done meanwhile shows at once and waits; settings the
 * core hands over meanwhile wait until the last answer is in.
 */
const outbox = new Outbox<AppConfig>({
  // Null until the real settings are in: the mock shown before that is
  // nothing to build a write on (revision 0, made-up sources and hotkeys).
  shown: () => (configLoaded ? useEngine.getState().config : null),
  // Whatever it shows is the core's (an answer, or settings handed over),
  // or built on them.
  show: (config) => {
    configLoaded = true;
    useEngine.setState({ config });
  },
  read: () => api.getConfig(),
});

/** A refused source write: said where it happened, and the core's copy read back over the optimistic one. */
function sourceFailed(err: unknown): boolean {
  useEngine.setState({ lastError: fail("Apply source", err) });
  return true;
}

/**
 * True once `config` holds the core's settings. If the start could not read
 * them it still holds the mock: read them now, or report that nothing may be
 * written (an `Error` for the callers that show it on the row).
 */
async function settingsReadable(
  set: (state: { config: AppConfig }) => void,
): Promise<boolean> {
  if (configLoaded) return true;
  try {
    set({ config: await api.getConfig() });
    configLoaded = true;
    return true;
  } catch {
    return false;
  }
}

/**
 * A failed action: the Settings card keeps the text, and a toast says it where
 * the user acted. Only for commands that raise no notice of their own.
 */
function fail(what: string, err: unknown): string {
  console.error(`${what} failed`, err);
  const message = `${what}: ${String(err)}`;
  toast("error", message);
  return message;
}

let camerasPending: Promise<void> | null = null;

/**
 * Clips a delete from this window is still moving into Recently deleted. A
 * re-read of the library in the meantime (every delete announces a change)
 * still lists them, and without this they would come back for a moment and go
 * again — across the whole gallery, for every clip of a bulk delete.
 */
const deleting = new Set<string>();
const notDeleting = (clips: Clip[]) =>
  deleting.size === 0 ? clips : clips.filter((clip) => !deleting.has(clip.id));
/** How many clip moves a bulk delete keeps going at once. */
const DELETE_POOL = 4;

export const useEngine = create<EngineState>((set, get) => ({
  ready: false,
  config: mock.mockConfig,
  devices: [],
  processes: [],
  appCapture: null,
  targets: [],
  encoders: [],
  clips: [],
  trash: [],
  levels: {},
  mix: { l: 0, r: 0 },
  sourceErrors: {},
  sourceWarnings: {},
  sourceNotes: {},
  taps: {},
  bufferActive: false,
  recording: false,
  recordingSeconds: 0,
  recordingBytes: 0,
  recordingDiskBytes: 0,
  recordingRoomNeeded: null,
  freeBytes: null,
  recordingSaving: false,
  recordingProgress: null,
  bufferedSeconds: 0,
  screenFallback: null,
  trouble: [],
  lowSpace: null,
  cameras: [],
  camerasLoaded: false,
  appVersion: null,
  camStatus: null,
  vcamStatus: null,
  async refreshCameras() {
    if (!inTauri) {
      set({ cameras: mock.mockCameras, camerasLoaded: true });
      return;
    }
    // Settings and the Camera tab ask together on one mount: one read serves both.
    camerasPending ??= (async () => {
      try {
        set({ cameras: await api.listCameras(), camerasLoaded: true });
      } catch (err) {
        set({ lastError: `Cameras: ${String(err)}` });
      } finally {
        camerasPending = null;
      }
    })();
    await camerasPending;
  },
  bufferBytes: 0,
  rateControl: null,
  detectedGame: null,
  detectedGameSince: null,
  update: null,
  updateProgress: null,
  ffmpeg: { state: "checking" },
  lastError: null,
  settingsTab: "hotkeys",
  setupOpen: false,

  setUpdate(update) {
    set({ update });
  },

  setSettingsTab(settingsTab) {
    set({ settingsTab });
  },

  setSetupOpen(setupOpen) {
    set({ setupOpen });
  },

  async installUpdate() {
    // Shows at once, before the first chunk: finding the package can take a
    // moment by itself.
    set({ updateProgress: { downloaded: 0, total: null, finished: false } });
    try {
      await api.installUpdate();
    } catch (err) {
      set({ updateProgress: null });
      throw err;
    }
  },

  async init() {
    if (!inTauri) {
      // Browser mode: load the mocks, simulate levels.
      set({
        ready: true,
        // `?mock=lonely,shared` sets the Overview's share card on the newest clip.
        config: mock.mockShareConfig(mock.mockConfig, mock.mockClips, window.location.search),
        devices: mock.mockDevices,
        processes: mock.mockProcesses,
        appCapture: true,
        targets: mock.mockTargets,
        encoders: mock.mockEncoders,
        // `?mock=friends` puts two of them into the Friends page's Inbox.
        clips: mock.mockInbox(mock.mockClips, window.location.search),
        trash: mock.mockTrash,
        appVersion: "0.1.0",
        // `?mock=…` shows the warning states the core can report.
        ...mock.mockStatus(window.location.search),
      });
      setInterval(() => {
        const levels: LevelMap = {};
        let left = 0;
        let right = 0;
        const sources = get().config.sources;
        const anySolo = sources.some((s) => s.solo);
        for (const s of sources) {
          // After the volume, like the core's: the mixer takes it back out.
          const level = simulatedLevel(s, anySolo, Math.random() * 0.55 + 0.15);
          levels[s.id] = level;
          // The core's power sum over every track, roughly — the gain is in
          // `level` already.
          left += level ** 2;
          right += (level * (0.8 + Math.random() * 0.2)) ** 2;
        }
        set({ levels, mix: { l: Math.sqrt(left), r: Math.sqrt(right) } });
      }, 80);
      return;
    }

    // Asked first and on its own: the Apps list of the add menu waits for it,
    // and a default of yes showed Windows 10 the lists it cannot record for a
    // moment. Where the core cannot say, it assumes yes itself.
    void api
      .appCaptureSupported()
      .then((appCapture) => set({ appCapture }))
      .catch(() => set({ appCapture: true }));

    // Every query on its own: if one fails — the process list, say, for which
    // Windows does not always grant rights — that must not take the rest down
    // with it. Previously the target list stayed empty in that case too and no
    // source could be picked on the recording page.
    const loadFailed = (what: string, err: unknown) => {
      console.error(`${what} failed`, err);
      set({ lastError: `${what}: ${String(err)}` });
    };
    const load = async <T>(
      what: string,
      call: () => Promise<T>,
      fallback: T,
    ): Promise<T> => {
      try {
        return await call();
      } catch (err) {
        loadFailed(what, err);
        return fallback;
      }
    };

    // Set only together with the settings it vouches for: flagged as soon
    // as they were read, a switch flipped while the other reads still ran
    // sent the mock still on screen, and the core took it whole.
    let configRead = false;
    try {
      const [config, devices, processes, targets, encoders, clips] =
        await Promise.all([
          load(
            "Reading the settings",
            async () => {
              const config = await api.getConfig();
              configRead = true;
              return config;
            },
            get().config,
          ),
          load("Reading audio devices", api.listAudioDevices, []),
          load("Reading applications", api.listAudioProcesses, []),
          load("Reading capture sources", api.listCaptureTargets, []),
          load("Reading encoders", api.listEncoders, []),
          load("Reading clips", api.listClips, []),
        ]);
      // A write in the meantime read the settings itself (`settingsReadable`)
      // and may already be built on: that copy stands.
      const readMeanwhile = configLoaded;
      set({
        ready: true,
        config: readMeanwhile ? get().config : config,
        devices,
        processes,
        targets,
        encoders,
        clips,
      });
      if (configRead) configLoaded = true;

      await events.onLevels((levels) => set({ levels }));
      await events.onMix((mix) => set({ mix }));
      // The engine tick arrives every second, mostly unchanged; set only what moved.
      const setChanged = (patch: Partial<EngineState>) => {
        const part = changedPart(get(), patch);
        if (part) set(part);
      };
      await events.onStatus((s) => {
        const seen = get();
        setChanged({
          bufferActive: s.bufferActive,
          recording: s.recording,
          recordingSeconds: s.recordingSeconds,
          recordingBytes: s.recordingBytes,
          recordingDiskBytes: s.recordingDiskBytes,
          recordingRoomNeeded: s.recordingRoomNeeded ?? null,
          freeBytes: s.freeBytes ?? null,
          bufferedSeconds: s.bufferedSeconds,
          screenFallback: s.screenFallback,
          trouble: s.trouble ?? [],
          lowSpace: s.lowSpace ?? null,
          camStatus: s.cam ?? null,
          vcamStatus: s.vcam ?? null,
          bufferBytes: s.bufferBytes,
          rateControl: s.rateControl,
          detectedGame: s.game,
          // A new game, or the same one back after a tab away: its start is now.
          detectedGameSince:
            s.game === seen.detectedGame ? seen.detectedGameSince : s.game === null ? null : Date.now(),
        });
      });
      // Hotkey, tray and button all run through the same path in the core and
      // report back here — which is why the clip is only added at this one spot.
      await events.onRecordingProgress((share) =>
        set({ recordingProgress: share >= 1 ? null : share }),
      );
      await events.onClipSaved((clip) => {
        useStorageInfo.getState().invalidate();
        set((st) => ({
          clips: [clip, ...st.clips.filter((c) => c.id !== clip.id)],
        }));
      });
      // The console deletes, renames and hearts clips too; its changes land here.
      await events.onClipDeleted((id) => {
        useStorageInfo.getState().invalidate();
        set((st) => ({ clips: st.clips.filter((c) => c.id !== id) }));
      });
      // The core changed the settings without this window asking: the
      // console muted a source, a screen went away. Never an echo of a write
      // from here; held while a write is out, then the later revision wins.
      await events.onConfigChanged((config) => outbox.offer(config));
      // One read at a time, one more after a burst: a run of changes would
      // otherwise stack up full-list reads.
      await events.onClipsChanged(
        coalesce(async () => {
          useStorageInfo.getState().invalidate();
          const [clips, trash] = await Promise.all([api.listClips(), api.listTrash()]);
          set({ clips: notDeleting(clips), trash });
        }),
      );
      // Cheap and synchronous in the core; About shows it without a flash of a placeholder.
      api
        .appVersion()
        .then((appVersion) => set({ appVersion }))
        .catch(() => {});
      // Not part of the start: the gallery shows without it.
      api
        .listTrash()
        .then((trash) => set({ trash }))
        .catch(() => {});
      await events.onAudioErrors((sourceErrors) => setChanged({ sourceErrors }));
      await events.onAudioWarnings((sourceWarnings) => setChanged({ sourceWarnings }));
      await events.onAudioNotes((sourceNotes) => setChanged({ sourceNotes }));
      await events.onAudioTaps((taps) => setChanged({ taps }));
      // The core checks every hour and says so by event; a find from before
      // this window existed is asked for once.
      await events.onFfmpegStatus((ffmpeg) => set({ ffmpeg }));
      api
        .ffmpegStatus()
        .then((ffmpeg) => set({ ffmpeg }))
        .catch(() => {});
      await events.onUpdateAvailable((update) => set({ update }));
      await events.onUpdateProgress((progress) =>
        set({ updateProgress: { ...progress, finished: false } }),
      );
      await events.onUpdateDownloaded(() =>
        set((st) => ({
          updateProgress: st.updateProgress && {
            ...st.updateProgress,
            finished: true,
          },
        })),
      );
      api
        .pendingUpdate()
        .then((update) => update && set({ update }))
        .catch(() => {});
    } catch (err) {
      set({ ready: true, lastError: String(err) });
    }
  },

  async refreshSources() {
    if (!inTauri) return;
    const [devices, processes, targets] = await Promise.all([
      api.listAudioDevices().catch(() => get().devices),
      api.listAudioProcesses().catch(() => get().processes),
      api.listCaptureTargets().catch(() => get().targets),
    ]);
    set({ devices, processes, targets });
  },

  /** Re-read only the video sources — monitors and open windows. */
  async refreshTargets() {
    if (!inTauri) return;
    try {
      set({ targets: await api.listCaptureTargets() });
    } catch (err) {
      set({ lastError: `Reading capture sources: ${String(err)}` });
    }
  },

  async patchConfig(patch) {
    if (!inTauri) {
      set({ config: { ...get().config, ...patch } });
      return;
    }
    // The start may not have read the settings, so `config` can be the mock.
    if (!(await settingsReadable(set))) {
      set({
        lastError:
          "Apply setting: the settings could not be read, so nothing was saved",
      });
      return;
    }
    await outbox.push({
      // Patches waiting together go out as one write.
      key: "settings",
      change: (config) => ({ ...config, ...patch }),
      // The core's answer is what is shown and built on, not what was sent:
      // it puts back a source changed mid-recording, swaps an encoder that is
      // not there, cleans colours. Kept as sent, the uncorrected copy went
      // back with the next change.
      send: (next) => api.setConfig(next),
      failed: (err) => {
        // Somebody has to see a setting that did not take, rather than have
        // it fail silently; the display goes back to the core's copy.
        set({ lastError: `Apply setting: ${String(err)}` });
        return false;
      },
    });
  },

  async setHotkeys(changes, pads) {
    if (!inTauri) {
      set((st) => ({
        config: { ...st.config, ...changes, padProfiles: pads ?? st.config.padProfiles },
      }));
      return;
    }
    if (!(await settingsReadable(set))) {
      throw new Error("the settings could not be read, so nothing was saved");
    }
    // Deliberately without an optimistic update: if registering fails, the old
    // assignment should stand, and the error belongs on that row.
    // All twelve go together: the core checks them against each other.
    const next = { ...get().config, ...changes };
    outbox.offer(
      await api.setHotkeys({
        saveClip: next.saveClipHotkey,
        toggleBuffer: next.toggleBufferHotkey,
        screenshot: next.screenshotHotkey,
        record: next.recordHotkey,
        console: next.consoleHotkey,
        mark: next.markHotkey,
        saveClipAlt: next.saveClipHotkeyAlt,
        toggleBufferAlt: next.toggleBufferHotkeyAlt,
        screenshotAlt: next.screenshotHotkeyAlt,
        recordAlt: next.recordHotkeyAlt,
        consoleAlt: next.consoleHotkeyAlt,
        markAlt: next.markHotkeyAlt,
        pads: pads ?? next.padProfiles,
      }),
    );
  },

  async regenerateControlToken() {
    if (!inTauri) return;
    // Without an optimistic update: the token is generated by the core, so
    // there is nothing here to guess at.
    outbox.offer(await api.regenerateControlToken());
  },

  async setVirtualCamera(on) {
    if (!inTauri) return;
    try {
      outbox.offer(await api.setVirtualCamera(on));
    } catch (err) {
      // A declined UAC prompt is the user's answer, not a failure.
      if (String(err) !== "Cancelled") set({ lastError: fail("Virtual camera", err) });
    }
  },

  async removeVirtualCamera() {
    if (!inTauri) return;
    try {
      outbox.offer(await api.removeVirtualCamera());
    } catch (err) {
      if (String(err) !== "Cancelled") set({ lastError: fail("Remove virtual camera", err) });
    }
  },

  async pickClipDir() {
    if (!inTauri) return false;
    const next = await api.pickClipDir();
    if (next) outbox.offer(next);
    return next !== null;
  },

  async resetClipDir() {
    if (!inTauri) return;
    outbox.offer(await api.resetClipDir());
  },

  async upsertSource(source) {
    if (inTauri && !(await settingsReadable(set))) {
      set({ lastError: "Apply source: the settings could not be read, so nothing was saved" });
      return;
    }
    const shown = get().config.sources.find((s) => s.id === source.id);
    const write = sourceWrite(
      source,
      shown,
      (row, revision) =>
        shown ? api.updateAudioSource(row, revision) : api.addAudioSource(row, revision),
      sourceFailed,
    );
    if (!inTauri) {
      set({ config: write.change(get().config) });
      return;
    }
    await outbox.push(write);
  },

  async removeSource(id) {
    if (inTauri && !(await settingsReadable(set))) {
      set({ lastError: "Remove source: the settings could not be read, so nothing was saved" });
      return;
    }
    const write = removeSourceWrite(id, (id, revision) => api.removeAudioSource(id, revision), sourceFailed);
    if (!inTauri) {
      set({ config: write.change(get().config) });
      return;
    }
    await outbox.push(write);
  },

  dismissError() {
    set({ lastError: null });
  },

  async toggleBuffer() {
    const active = get().bufferActive;
    set({ bufferActive: !active });
    if (inTauri) {
      try {
        active ? await api.stopBuffer() : await api.startBuffer();
      } catch (err) {
        set({ bufferActive: active, lastError: String(err) });
      }
    }
  },

  async saveClip() {
    if (!inTauri) return;
    try {
      // The core reports the finished clip back via `clip-saved`.
      await api.saveClip();
    } catch (err) {
      set({ lastError: String(err) });
    }
  },

  async toggleRecording() {
    if (!inTauri) {
      set((st) => ({ recording: !st.recording, recordingSeconds: 0 }));
      return;
    }
    const was = get().recording;
    // Stopping waits for the file, and that can take a while — the button has
    // to show it is working instead of looking stuck.
    if (was) set({ recordingSaving: true });
    try {
      // The finished recording comes back through `clip-saved`.
      set({ recording: await api.toggleRecording() });
    } catch (err) {
      set({ lastError: String(err) });
    } finally {
      set({ recordingSaving: false });
    }
  },

  async takeScreenshot() {
    if (!inTauri) return;
    try {
      // Comes back through `clip-saved`, like a clip — for the gallery the two
      // are the same thing.
      await api.takeScreenshot();
    } catch (err) {
      set({ lastError: String(err) });
    }
  },

  async deleteClip(id) {
    await get().deleteClips([id]);
  },

  async deleteClips(ids) {
    if (ids.length === 0) return;
    const gone = new Set(ids);
    set((st) => ({ clips: st.clips.filter((c) => !gone.has(c.id)) }));
    if (!inTauri) return;
    for (const id of ids) deleting.add(id);
    const results = await settleInPool(ids, DELETE_POOL, (id) => api.deleteClip(id));
    for (const id of ids) deleting.delete(id);
    const refused = results.find((r): r is PromiseRejectedResult => r.status === "rejected");
    if (!refused) return;
    // Refused (a player holds the file): the clip is still there, so show it.
    set({ lastError: String(refused.reason) });
    try {
      set({ clips: notDeleting(await api.listClips()) });
    } catch {
      // The error above already says it failed.
    }
  },

  async restoreClip(id) {
    const before = get().trash;
    set({ trash: before.filter((t) => t.clip.id !== id) });
    if (!inTauri) return;
    try {
      const clip = await api.restoreClip(id);
      set((st) => ({
        clips: [clip, ...st.clips.filter((c) => c.id !== id)].sort((a, b) => b.createdAt - a.createdAt),
      }));
    } catch (err) {
      set({ lastError: fail("Could not restore the clip", err), trash: before });
    }
  },

  async purgeClip(id) {
    const before = get().trash;
    set({ trash: before.filter((t) => t.clip.id !== id) });
    if (!inTauri) return;
    try {
      await api.purgeClip(id);
    } catch (err) {
      set({ lastError: fail("Could not delete the clip", err) });
      try {
        set({ trash: await api.listTrash() });
      } catch {
        /* the next change event reads again */
      }
    }
  },

  async emptyTrash() {
    set({ trash: [] });
    if (!inTauri) return;
    try {
      await api.emptyTrash();
    } catch (err) {
      set({ lastError: fail("Could not empty Recently deleted", err) });
    }
    try {
      set({ trash: await api.listTrash() });
    } catch {
      /* the next change event reads again */
    }
  },

  async updateClip(id, meta) {
    // Apply locally first: typing happens in a field that should show every
    // keystroke right away, saving runs alongside.
    set((st) => ({
      clips: st.clips.map((c) => (c.id === id ? { ...c, ...meta } : c)),
    }));
    if (!inTauri) return;
    try {
      const clip = await api.updateClip(id, meta);
      set((st) => ({ clips: st.clips.map((c) => (c.id === id ? clip : c)) }));
    } catch (err) {
      set({ lastError: fail("Could not save the change", err) });
    }
  },

  async setClipTags(id, tags) {
    // Like the heart: the chip has to be there on Enter, not once the database
    // has answered. What comes back replaces it — cleaned up by the core.
    const before = get().clips.find((c) => c.id === id)?.tags ?? [];
    set((st) => ({
      clips: st.clips.map((c) => (c.id === id ? { ...c, tags } : c)),
    }));
    if (!inTauri) return;
    try {
      const clip = await api.setClipTags(id, tags);
      set((st) => ({ clips: st.clips.map((c) => (c.id === id ? clip : c)) }));
    } catch (err) {
      set((st) => ({
        clips: st.clips.map((c) => (c.id === id ? { ...c, tags: before } : c)),
        lastError: fail("Could not save the tags", err),
      }));
    }
  },

  async setFavorite(id, favorite) {
    // The heart has to flip with no delay — a click you only see once the
    // database has answered feels broken.
    set((st) => ({
      clips: st.clips.map((c) => (c.id === id ? { ...c, favorite } : c)),
    }));
    if (!inTauri) return;
    try {
      const clip = await api.setClipFavorite(id, favorite);
      set((st) => ({ clips: st.clips.map((c) => (c.id === id ? clip : c)) }));
    } catch (err) {
      set((st) => ({
        clips: st.clips.map((c) =>
          c.id === id ? { ...c, favorite: !favorite } : c,
        ),
        lastError: fail("Could not change the favorite", err),
      }));
    }
  },

  async fileClip(id) {
    if (!inTauri) return;
    try {
      const clip = await api.fileClip(id);
      set((st) => ({ clips: st.clips.map((c) => (c.id === id ? clip : c)) }));
    } catch (err) {
      // The folder is cosmetic; the clip itself is right either way.
      fail("Could not move the clip into its game folder", err);
    }
  },

  /**
   * Clears away a filter that is not one: misdetections like a browser window
   * would otherwise stand in the gallery forever. The clips stay untouched and
   * are called "Unknown" afterwards.
   */
  async clearGame(game) {
    const affected = get().clips.filter((c) => c.game === game);
    if (affected.length === 0) return;

    set((st) => ({
      clips: st.clips.map((c) => (c.game === game ? { ...c, game: null } : c)),
    }));
    if (!inTauri) return;
    try {
      await api.clearGame(game);
    } catch (err) {
      set({ lastError: fail("Could not clear the game", err) });
      // The optimistic change may not have happened; show what is stored.
      try {
        set({ clips: await api.listClips() });
      } catch {
        /* the next change event reads again */
      }
    }
  },

  async applyClipEdit(id, startMs, endMs, tracks, facecam = null) {
    if (!inTauri) return;
    // Deliberately without an optimistic update: a file is rewritten here. If
    // that fails — because it is still open, say — the UI must not claim it was
    // saved.
    try {
      const clip = await api.applyClipEdit(id, startMs, endMs, tracks, facecam);
      set((st) => ({ clips: st.clips.map((c) => (c.id === id ? clip : c)) }));
      return clip;
    } catch (err) {
      set({ lastError: String(err) });
      throw err;
    }
  },

  async writeScreenshot(id, crop, steps, marks) {
    if (!inTauri) return;
    // Deliberately not optimistic, like `applyClipEdit`: a file is rewritten
    // here, and if that fails the UI must not claim otherwise.
    try {
      const clip = await api.writeScreenshot(id, crop, steps, marks);
      set((st) => ({ clips: st.clips.map((c) => (c.id === id ? clip : c)) }));
    } catch (err) {
      set({ lastError: fail("Could not save the picture", err) });
      throw err;
    }
  },

  async discardClipOriginal(id) {
    if (!inTauri) return;
    try {
      const clip = await api.discardClipOriginal(id);
      set((st) => ({ clips: st.clips.map((c) => (c.id === id ? clip : c)) }));
    } catch (err) {
      set({ lastError: fail("Could not free up the space", err) });
      throw err;
    }
  },

  async setClipPortrait(id, portrait) {
    if (!inTauri) return;
    try {
      const clip = await api.setClipPortrait(id, portrait);
      set((st) => ({ clips: st.clips.map((c) => (c.id === id ? clip : c)) }));
    } catch (err) {
      set({ lastError: fail("9:16 layout", err) });
    }
  },

  async bakeClipCam(id) {
    if (!inTauri) return;
    try {
      const clip = await api.bakeClipCam(id);
      set((st) => ({ clips: st.clips.map((c) => (c.id === id ? clip : c)) }));
    } catch (err) {
      set({ lastError: fail("Could not free up the space", err) });
      throw err;
    }
  },

  async discardAllOriginals() {
    if (!inTauri) return { count: 0, bytes: 0 };
    let freed: TrimOriginals;
    try {
      freed = await api.discardAllOriginals();
    } catch (err) {
      set({ lastError: fail("Could not free up the space", err) });
      throw err;
    }
    // Every clip's `originalAvailable` may have changed — read them all again
    // rather than guess which. The originals are gone either way: a failed
    // read here must not make a clear that worked look like one that did not.
    try {
      set({ clips: await api.listClips() });
    } catch (err) {
      set({ lastError: String(err) });
    }
    return freed;
  },

  async restoreClipOriginal(id) {
    if (!inTauri) return;
    try {
      const clip = await api.restoreClipOriginal(id);
      set((st) => ({ clips: st.clips.map((c) => (c.id === id ? clip : c)) }));
    } catch (err) {
      set({ lastError: String(err) });
      throw err;
    }
  },
}));
