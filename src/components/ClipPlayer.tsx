import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { Button } from "@/components/ui/Button";
import { Pill } from "@/components/ui/Card";
import { CameraSection, ClipEditor, type EditorCam, type Trim } from "@/components/ClipEditor";
import { FLOATING } from "@/components/ui/Menu";
import { SaveVeil, type SaveVeilHandle } from "@/components/ui/BusyVeil";
import { ExportDialog } from "@/components/ExportDialog";
import { CamStage } from "@/components/CamStage";
import { usePictureBox, useStageSize } from "@/lib/pictureBox";
import { RectLayer } from "@/components/ui/RectLayer";
import { camBox, layoutFromRect, sameFacecam, snapLayout, type FacecamDraft } from "@/lib/camGeometry";
import { ShareMenuButton, useClipMenu } from "@/components/clipMenu";
import { useLinks } from "@/lib/links";
import { IconCamera, IconTrash } from "@/components/icons";
import { HeartBurst } from "@/components/ui/HeartBurst";
import { ConfirmDelete } from "@/components/ui/ConfirmDelete";
import {
  PlayButton,
  Scrubber,
  Volume,
  clock,
  jump,
  useVolume,
} from "@/components/ui/PlayerControls";
import { EASE_ENTRANCE, EASE_EXIT, prefersReducedMotion } from "@/lib/motion";
import { useEngine } from "@/store";
import { api, events, fileUrl, inTauri } from "@/lib/ipc";
import { formatAgo, formatSize } from "@/lib/format";
import { useClipMix } from "@/lib/useClipMix";
import { useScrub } from "@/lib/useScrub";
import { isHidden, onHidden } from "@/lib/hidden";
import { cn } from "@/lib/cn";
import { asksBeforeTrim, sameCut, snapTrim } from "@/lib/editRules";
import { clipMarkerSeconds } from "@/lib/markers";
import { FRAME, beforeSharing, leaving as closing, playerKey, sliderOwns, typesText, type PlayerKey } from "@/lib/viewer";
import { guardViewer } from "@/lib/viewerGuard";
import { useShare } from "@/lib/share";
import { useGrants } from "@/lib/useGrants";
import { ReactionBar, ReactionsPill } from "@/components/Reactions";
import { useMarkSeen } from "@/lib/useMarkSeen";
import { mockFacecamView } from "@/lib/mock";
import type { Clip, ClipEdit, FacecamView, PortraitLayout } from "@/lib/types";

interface Props {
  clips: Clip[];
  index: number;
  onIndexChange: (index: number) => void;
  onClose: () => void;
  onDelete: (id: string) => void;
  /** Switch to the audio mixer — that is where the separated tracks come from. */
  onOpenMixer: () => void;
  /**
   * Where the clip's tile sits on screen, if the caller shows tiles at all.
   * That is what lets the picture grow out of the gallery instead of the player
   * simply being there. The dashboard passes nothing and gets a plain fade.
   */
  originOf?: (clipId: string) => DOMRect | null;
  /**
   * Wo der Clip anfangen soll — die Konsole über dem Spiel reicht die Stelle
   * mit, an der dort gerade geschaut wurde. Gilt einmal, für den Clip, mit dem
   * der Player aufgeht.
   */
  startAt?: number;
}

/** The picture on its way between the tile and the stage. */
interface Flight {
  src: string;
  from: DOMRect;
  to: DOMRect;
}


/** Has to match the length of `cb-player-out` in styles/motion.css. */
const LEAVE_MS = 200;

/**
 * Full-bleed player over the gallery, with the editing pane beside it.
 *
 * There is no edit mode: name, audio tracks and trim lie open, and whatever is
 * set the core remembers on the clip. The video track always stays untouched in
 * the process — only the audio gets baked in, and only at the press of a button.
 *
 * A note on multiple audio tracks: WebView2 does not provide
 * `HTMLMediaElement.audioTracks`, so the video element only ever plays back the
 * main mix. The core extracts the remaining tracks individually and `useClipMix`
 * runs them along in sync — that is the only way a mix can be judged at all.
 */
export function ClipPlayer({
  clips,
  index,
  onIndexChange,
  onClose,
  onDelete,
  onOpenMixer,
  originOf,
  startAt,
}: Props) {
  const clip = clips[index];
  // Opened: a clip from a friend leaves the Inbox.
  useMarkSeen(clip);
  const video = useRef<HTMLVideoElement>(null);
  /**
   * Closing is held for as long as the exit runs. The gallery moves files
   * around the moment the player is gone (Clips.tsx), so the wait has to happen
   * here rather than there — every caller gets it that way.
   */
  const [leaving, setLeaving] = useState(false);
  /** Set while the stage is travelling back onto its tile. */
  const [shrinking, setShrinking] = useState(false);
  const goodbye = useRef(0);
  const [flight, setFlight] = useState<Flight | null>(null);
  const ghost = useRef<HTMLImageElement>(null);
  const frame = useRef<HTMLDivElement>(null);
  const applyClipEdit = useEngine((state) => state.applyClipEdit);
  const bakeClipCam = useEngine((state) => state.bakeClipCam);
  const setFavorite = useEngine((state) => state.setFavorite);
  const clipMenu = useClipMenu();
  const restoreClipOriginal = useEngine((state) => state.restoreClipOriginal);
  const discardClipOriginal = useEngine((state) => state.discardClipOriginal);

  const [playing, setPlaying] = useState(false);
  const [time, setTime] = useState(0);
  const [duration, setDuration] = useState(0);
  const volume = useVolume();
  const [broken, setBroken] = useState(false);
  const [trim, setTrim] = useState<Trim>({ start: 0, end: 0 });
  const [waveform, setWaveform] = useState<string | undefined>(undefined);
  const [saving, setSaving] = useState(false);
  const [restoring, setRestoring] = useState(false);
  const [baking, setBaking] = useState(false);
  const stageElements = useRef<{ clean: HTMLVideoElement | null; cam: HTMLVideoElement | null }>({ clean: null, cam: null });
  /**
   * A save or an undo is writing this clip. Paging, closing and deleting wait
   * for it: the result used to land on whichever clip was shown by then — a
   * "Saved" and a frozen frame on the next one — and closing let the gallery
   * move the file the job was writing. A ref, so the callbacks below see it
   * without being rebuilt.
   */
  const writing = useRef(false);
  /** Whether trim or mix are not applied yet; `close` is defined above `dirty`. */
  const dirtyRef = useRef(false);
  const [askingDiscard, setAskingDiscard] = useState(false);
  /** What follows once the discard question is confirmed: which way to page,
   *  0 to close, "mixer" to go set up tracks in the mixer, or "away" for a way
   *  out from outside (`away`). */
  const [pendingStep, setPendingStep] = useState<number | "mixer" | "away">(0);
  /** A step "Discard changes" asked for while a write ran; see `leaveTo`. */
  const leaveAfterWrite = useRef<number | "mixer" | "away" | null>(null);
  /** A way out that started outside the player — the console handing over a
   *  clip, another page — waiting for the question or a running write. */
  const away = useRef<(() => void) | null>(null);
  /** `away` came while a write ran: asked again once it is done. */
  const awayAfterWrite = useRef(false);
  writing.current = saving || restoring;
  const [writeProgress, setWriteProgress] = useState<number | null>(null);
  const [justSaved, setJustSaved] = useState(false);
  /**
   * Whether the question about deleting stands. The file goes off the disk and
   * does not come back, so the button asks first — in its own place, like
   * everything else that asks in this app.
   */
  const [askingDelete, setAskingDelete] = useState(false);
  /**
   * Whether the question before cutting a recording stands. A recording keeps
   * no untouched copy, so its trim cannot be undone — Save asks once, in its
   * own place.
   */
  const [askingTrim, setAskingTrim] = useState(false);
  /** A share waiting on that question: a yes saves and it goes on, anything else drops it. */
  const afterTrim = useRef<((ok: boolean) => void) | null>(null);
  const settleTrim = (ok: boolean) => {
    const go = afterTrim.current;
    afterTrim.current = null;
    go?.(ok);
  };
  /** Trim, mix or camera set and not applied — what a share would leave out. */
  const unappliedRef = useRef(false);
  /**
   * Shares asked for while a save or an undo wrote the file — from the
   * right-click menu, which stays open to them. They go on once it is through,
   * with the file it wrote, and are dropped with a write that failed: its
   * notice says why.
   */
  const afterWrite = useRef<Array<(ok: boolean) => void>>([]);
  /**
   * A write went through and the new file is still loading: until its length
   * is in, trim and length are the old file's, and what is set would read as
   * not applied — a share would cut the new file a second time.
   */
  const freshFile = useRef(false);
  /** A write is over: the shares waiting on it go on, or not at all. */
  const endWrite = (ok: boolean) => {
    // Now, not at the next render: a share asked for in between would wait for nothing.
    writing.current = false;
    freshFile.current = ok;
    const waiting = afterWrite.current;
    afterWrite.current = [];
    for (const go of waiting) go(ok);
  };
  const links = useLinks((s) => s.links);
  const [exporting, setExporting] = useState(false);
  // Counts the video element's restarts. Serves as a `key`: after saving, the
  // player gets a fresh element rather than one whose source we pulled out from
  // under it. The audio tracks re-attach to it as well.
  const [reload, setReload] = useState(0);
  // The movable camera's sources, asked for when a clip opens and after every
  // write; `null` shows the clip file as it is.
  const [camView, setCamView] = useState<FacecamView | null>(null);
  const camId = clip?.facecam ? clip.id : null;
  const camState = clip?.facecam?.state;
  useEffect(() => {
    setCamView(null);
    if (!camId) return;
    if (!inTauri) {
      setCamView(mockFacecamView(useEngine.getState().clips.find((c) => c.id === camId)));
      return;
    }
    let gone = false;
    void api
      .clipFacecamView(camId)
      .then((view) => !gone && setCamView(view))
      .catch(() => undefined);
    return () => {
      gone = true;
    };
  }, [camId, camState, reload]);
  const picture = usePictureBox(frame, clip?.width ?? 1, clip?.height ?? 1);
  // Where the camera stands in the editor: the saved one until it is moved.
  const savedCam: FacecamDraft | null = clip?.facecam
    ? { layout: clip.facecam.layout, delayMs: clip.facecam.delayMs }
    : null;
  const [camDraft, setCamDraft] = useState<FacecamDraft | null>(savedCam);
  const savedCamKey = savedCam ? JSON.stringify(savedCam) : "";
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => setCamDraft(savedCam), [clip?.id, savedCamKey]);
  const camChanged = !!(camView && camDraft && savedCam && !sameFacecam(camDraft, savedCam));
  const defaultCam = useEngine((s) => s.config.facecam);
  // The 9:16 preview: what the portrait export will cut, dragged in place and
  // stored as soon as it is let go — it rewrites no file.
  const [portraitOn, setPortraitOn] = useState(false);
  const savedPortrait = clip?.facecam?.portrait ?? null;
  const [portraitDraft, setPortraitDraft] = useState<PortraitLayout | null>(savedPortrait);
  const savedPortraitKey = savedPortrait ? JSON.stringify(savedPortrait) : "";
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => setPortraitDraft(savedPortrait), [clip?.id, savedPortraitKey]);
  useEffect(() => setPortraitOn(false), [clip?.id]);
  // Leaving a clip (closing, or paging on) lets go of its file. A cam swap
  // that found it held tries again only every five minutes — tell the core
  // now, a moment later, once the video element has really closed the file.
  useEffect(() => {
    const left = clip?.id;
    if (!left || !inTauri) return;
    return () => {
      window.setTimeout(() => void api.playerReleased(left).catch(() => {}), 1500);
    };
  }, [clip?.id]);
  // The areas TikTok and Shorts cover, drawn over the 9:16 preview only.
  const [safeZones, setSafeZones] = useState(false);
  const setClipPortrait = useEngine((s) => s.setClipPortrait);
  const stageSize = useStageSize(frame);
  /**
   * The write is through, but the fresh element has not reported a picture yet.
   * The veil stays up for that stretch — letting it go the moment the core is
   * finished would put a black frame between the still and the new video.
   */
  const [settling, setSettling] = useState(false);
  /** The last write did not get through. */
  const [writeFailed, setWriteFailed] = useState(false);
  /** The still of a save stands over the picture. */
  const [covered, setCovered] = useState(false);
  /** Where to jump back to after reloading. */
  const resumeAt = useRef<{ time: number; playing: boolean; shift: number } | null>(null);
  /** Playback goes on once the still is gone — nothing of it runs unseen. */
  const playOnReveal = useRef(false);
  /** A save failed: the file is unchanged, so the trim stays as the user left it. */
  const keepTrim = useRef(false);
  /**
   * Die übergebene Startzeit, einmal zu verbrauchen. Ohne das Aufbrauchen
   * spränge auch der nächste Clip beim Weiterblättern auf dieselbe Sekunde.
   */
  const startOnce = useRef<number | null>(startAt ?? null);
  // Der Player bleibt zwischen zwei Clips aus der Konsole stehen — beim zweiten
  // wäre die Stelle sonst schon vom ersten aufgebraucht, und er finge bei 0 an.
  useEffect(() => {
    if (startAt !== undefined) startOnce.current = startAt;
  }, [startAt]);
  /** Failed attempts at loading the current file. */
  const loadFailures = useRef(0);
  // A file refused before its folder was granted loads once the grant is in:
  // every attempt gets its chance again, and a player that already gave up
  // tries once more — without being reopened.
  const grants = useGrants();
  const brokenRef = useRef(broken);
  brokenRef.current = broken;
  useEffect(() => {
    if (grants === 0) return;
    loadFailures.current = 0;
    if (brokenRef.current) {
      setBroken(false);
      setReload((n) => n + 1);
    }
  }, [grants]);
  /** Holds the last frame while the file underneath is being replaced. */
  const veil = useRef<SaveVeilHandle>(null);

  // A file that never loads must not leave the veil standing over the stage
  // for good. Nothing else can end `settling` if no picture ever arrives.
  useEffect(() => {
    if (!settling) {
      // The new file is in (or never came): the editor reads from it again.
      freshFile.current = false;
      return;
    }
    const timer = window.setTimeout(() => setSettling(false), 4000);
    return () => clearTimeout(timer);
  }, [settling]);

  /** Play the exit, then really go. Everything that closes goes through here. */
  const close = useCallback(() => {
    if (writing.current) return;
    if (prefersReducedMotion()) {
      onClose();
      return;
    }

    // The stage travels back onto the tile it came from. Not the thumbnail this
    // time but the stage itself, so what shrinks is the frame you were actually
    // watching — a thumbnail here would jump the clip back to its first second
    // at the very moment you close it.
    const stage = frame.current;
    const target = clip ? originOf?.(clip.id) : null;
    if (stage && target && target.width > 0) {
      const box = stage.getBoundingClientRect();
      stage.style.transformOrigin = "top left";
      stage.animate(
        [
          { transform: "none" },
          {
            transform:
              `translate(${target.left - box.left}px, ${target.top - box.top}px) ` +
              `scale(${target.width / box.width}, ${target.height / box.height})`,
          },
        ],
        { duration: LEAVE_MS, easing: EASE_EXIT, fill: "forwards" },
      );
      setShrinking(true);
    }

    setLeaving((already) => {
      if (already) return already;
      goodbye.current = window.setTimeout(onClose, LEAVE_MS);
      return true;
    });
  }, [clip, onClose, originOf]);

  useEffect(() => () => clearTimeout(goodbye.current), []);

  // Measured once, at the first layout: the tile is still where it was, and the
  // stage already knows how big it will be.
  useLayoutEffect(() => {
    const from = clip ? originOf?.(clip.id) : null;
    const to = frame.current?.getBoundingClientRect();
    if (!clip?.thumbPath || !from || !to || from.width === 0) return;
    if (prefersReducedMotion()) return;
    setFlight({ src: `${fileUrl(clip.thumbPath)}?v=${clip.sizeBytes}`, from, to });
    // Only for the clip the player opened with — paging on happens inside the
    // gallery's own list and has nothing to fly from.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const node = ghost.current;
    if (!flight || !node) return;

    const box = (rect: DOMRect) => ({
      left: `${rect.left}px`,
      top: `${rect.top}px`,
      width: `${rect.width}px`,
      height: `${rect.height}px`,
    });
    const fly = node.animate([box(flight.from), box(flight.to)], {
      duration: 350,
      easing: EASE_ENTRANCE,
      fill: "forwards",
    });
    // Hands over shortly before it lands, so the video is already underneath
    // rather than appearing after a gap.
    const hand = node.animate([{ opacity: 1 }, { opacity: 0 }], {
      delay: 250,
      duration: 150,
      fill: "forwards",
    });

    void Promise.all([fly.finished, hand.finished])
      .then(() => setFlight(null))
      .catch(() => {});

    return () => {
      fly.cancel();
      hand.cancel();
    };
  }, [flight]);

  // The video element's volume belongs to the mixer: it plays the clip's own
  // audio track, and that has to match the individual tracks.
  const mix = useClipMix(clip, video, volume.value, reload);

  // The success message belongs to exactly one clip — when paging through, it
  // would otherwise be a claim about a clip nobody saved. The same goes for the
  // question about deleting: it was asked about the clip that was on screen.
  useEffect(() => {
    setJustSaved(false);
    setAskingDelete(false);
    setAskingDiscard(false);
    setAskingTrim(false);
    settleTrim(false);
    freshFile.current = false;
  }, [clip?.id]);

  /** Delete and move on within the player — if the last clip is gone, there is
      nothing left to show. */
  const removeClip = useCallback(() => {
    if (!clip || writing.current) return;
    setAskingDelete(false);
    onDelete(clip.id);
    if (clips.length <= 1) close();
    else onIndexChange(Math.min(index, clips.length - 2));
  }, [clip, clips.length, index, close, onDelete, onIndexChange]);

  /** Close from the user's side: unapplied trim or mix are asked about first. */
  const requestClose = useCallback(() => {
    const next = closing(writing.current, dirtyRef.current);
    if (next === "ask") {
      setPendingStep(0);
      setAskingDiscard(true);
    } else if (next === "go") close();
  }, [close]);

  /** Off to the mixer — a navigation that drops the player, so unapplied trim
   *  or mix are asked about first, as on closing. */
  const requestMixer = useCallback(() => {
    const next = closing(writing.current, dirtyRef.current);
    if (next === "ask") {
      setPendingStep("mixer");
      setAskingDiscard(true);
    } else if (next === "go") onOpenMixer();
  }, [onOpenMixer]);

  const step = useCallback(
    (delta: number, confirmed = false) => {
      const next = index + delta;
      if (next < 0 || next >= clips.length) return;
      const verdict = closing(writing.current, !confirmed && dirtyRef.current);
      if (verdict === "wait") return;
      if (verdict === "ask") {
        setPendingStep(delta);
        setAskingDiscard(true);
        return;
      }
      onIndexChange(next);
    },
    [clips.length, index, onIndexChange],
  );

  // Into the tray while saving: the fresh element must not pick playback back
  // up out of sight.
  useEffect(
    () =>
      onHidden(() => {
        if (resumeAt.current) resumeAt.current.playing = false;
        playOnReveal.current = false;
        if (veil.current?.covers()) setPlaying(false);
      }),
    [],
  );

  // Reset everything when switching clips.
  useEffect(() => {
    setBroken(false);
    // Otherwise the next clip would jump to where the previous one stood.
    resumeAt.current = null;
    playOnReveal.current = false;
    setCovered(false);
    keepTrim.current = false;
    loadFailures.current = 0;
    setTime(0);
    setDuration(0);
    setTrim({ start: 0, end: 0 });
    setWaveform(undefined);
  }, [clip?.id]);

  // The picture of the audio track for the timeline. It arrives later than the
  // video and then simply appears — if it is missing, the bar stays as it is.
  const clipId = clip?.id;
  const sizeBytes = clip?.sizeBytes;
  // The core reports how far along it is. Without this the button would stand
  // there for minutes with no sign of life on a cut at the start.
  useEffect(() => {
    if (!clipId || !inTauri) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    void events
      .onClipProgress((update) => {
        if (update.clipId === clipId) setWriteProgress(update.progress);
      })
      .then((off) => {
        // Closed before the listener was registered: let go of it at once.
        if (cancelled) off();
        else unlisten = off;
      });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [clipId]);

  useEffect(() => {
    if (!clipId || !inTauri) return;
    let cancelled = false;
    api
      .clipWaveform(clipId)
      .then((path) => !cancelled && setWaveform(`${fileUrl(path)}?v=${sizeBytes ?? 0}`))
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
    // A cut or undo changes the file: the picture is drawn again for the new length.
  }, [clipId, sizeBytes, reload]);

  // While playing, the position is drawn without React: the frame loop writes
  // bar, handle and clock straight into the DOM.
  //
  // This used to be a `setTime` per frame, i.e. sixty renders a second. WebView2
  // renders React and the video on the same thread and dropped video frames over
  // it — the clip looked like it stuttered and ran away from the audio. Measured
  // afterwards, the file is impeccable: 1973 of 1975 frame intervals exactly
  // 17 ms, video and audio 18 ms apart.
  const fill = useRef<HTMLDivElement>(null);
  const knob = useRef<HTMLDivElement>(null);
  const clockLabel = useRef<HTMLSpanElement>(null);
  // The same three again for the bar over the picture in fullscreen.
  const fullFill = useRef<HTMLDivElement>(null);
  const fullKnob = useRef<HTMLDivElement>(null);
  const fullClock = useRef<HTMLSpanElement>(null);

  const paint = useCallback((seconds: number, total: number) => {
    const ratio = total > 0 ? Math.min(1, Math.max(0, seconds / total)) : 0;
    const percent = `${ratio * 100}%`;
    for (const bar of [fill.current, fullFill.current]) if (bar) bar.style.width = percent;
    for (const grip of [knob.current, fullKnob.current]) if (grip) grip.style.left = percent;
    for (const label of [clockLabel.current, fullClock.current]) {
      if (label) label.textContent = clock(seconds);
    }
  }, []);

  const { scrub: drag, held } = useScrub({
    video,
    followers: () => [stageElements.current.clean, stageElements.current.cam],
    paint,
    settle: setTime,
  });
  const scrub = useCallback<typeof drag>(
    (ratio, phase) => {
      drag(ratio, phase);
      // The still went while the hand was on the timeline: only now.
      if (phase !== "end" || !playOnReveal.current || veil.current?.covers()) return;
      playOnReveal.current = false;
      void video.current?.play();
    },
    [drag],
  );

  // `timeupdate` fires only about four times a second — the bar would visibly
  // jump. While playing, a frame loop reads the position straight off the
  // element. The trim is enforced here along the way.
  useEffect(() => {
    if (!playing) return;
    let raf = 0;
    const tick = () => {
      const element = video.current;
      // A hand on the timeline draws it, until the pause it asked for is in.
      if (element && !held.current) {
        // Stay inside the selection: at the set end, back to its start — while
        // trimming you want to hear that spot several times, not the rest of the
        // clip. If playback ran in from before the selection, it is pulled to the
        // start as well.
        if (trim.end > trim.start) {
          const at = element.currentTime;
          if (at >= trim.end || at < trim.start - 0.25) {
            element.currentTime = trim.start;
          }
        }
        paint(element.currentTime, element.duration);
      }
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [playing, trim.start, trim.end, paint, held]);

  const toggle = useCallback(() => {
    const element = video.current;
    if (!element) return;
    // Under the still the video waits, paused, whatever it did before: what
    // changes is only how it goes on.
    if (veil.current?.covers()) {
      const waiting = resumeAt.current;
      const next = !(waiting ? waiting.playing : playOnReveal.current);
      if (waiting) waiting.playing = next;
      else playOnReveal.current = next;
      setPlaying(next);
      return;
    }
    playOnReveal.current = false;
    if (!element.paused) {
      element.pause();
      return;
    }
    // If the playhead sits outside the selection, playback starts at its start —
    // otherwise the first thing to run would be exactly what was cut away.
    if (trim.end > trim.start) {
      const at = element.currentTime;
      if (at < trim.start - 0.05 || at >= trim.end - 0.05) {
        element.currentTime = trim.start;
      }
    }
    void element.play();
  }, [trim.start, trim.end]);

  const seek = useCallback((seconds: number) => {
    const element = video.current;
    if (!element || !Number.isFinite(element.duration)) return;
    jump(element, element.currentTime + seconds);
  }, []);

  /** Jump to a fixed position and pull the display along right away. */
  const seekTo = useCallback((seconds: number) => {
    const element = video.current;
    if (!element || !Number.isFinite(element.duration)) return;
    jump(element, seconds);
  }, []);

  const fullscreen = useCallback(() => {
    if (document.fullscreenElement) void document.exitFullscreen();
    else void frame.current?.requestFullscreen();
  }, []);

  /**
   * In fullscreen only the frame is left, and with it went the footer — no
   * bar, no pause button. The frame carries its own then, which steps aside
   * when the mouse rests while the clip plays, as in any player.
   */
  const [isFull, setIsFull] = useState(false);
  const [chrome, setChrome] = useState(true);
  const restTimer = useRef<number | undefined>(undefined);
  useEffect(() => {
    const onChange = () => setIsFull(document.fullscreenElement === frame.current);
    document.addEventListener("fullscreenchange", onChange);
    return () => document.removeEventListener("fullscreenchange", onChange);
  }, []);
  const wake = useCallback(() => {
    setChrome(true);
    clearTimeout(restTimer.current);
    restTimer.current = window.setTimeout(() => setChrome(false), 2500);
  }, []);
  useEffect(() => {
    wake();
    return () => clearTimeout(restTimer.current);
  }, [isFull, playing, wake]);
  /** The pointer is on the bar or the cam panel: resting there is aiming, not
   *  leaving it alone. */
  const [onBar, setOnBar] = useState(false);
  /** The camera's panel and handles in fullscreen, behind their button in the
   *  bar: open on their own they lay over the clip whenever it was paused. */
  const [camOpen, setCamOpen] = useState(false);
  // Bar and panel unmount and never report the pointer leaving.
  useEffect(() => {
    setOnBar(false);
    setCamOpen(false);
  }, [isFull, clip?.id, camState]);
  /** Shown while paused, while the mouse is moving or on the bar, and while the
   *  camera is being placed. */
  const fullChrome = isFull && (chrome || !playing || onBar || camOpen);

  /** Put the selection's start or end at the current position. */
  const mark = useCallback((which: "start" | "end") => {
    const element = video.current;
    if (!element) return;
    const at = element.currentTime;
    setTrim((current) =>
      snapTrim(
        which === "start" ? Math.min(at, current.end - 0.5) : current.start,
        which === "start" ? current.end : Math.max(at, current.start + 0.5),
        element.duration,
      ),
    );
  }, []);

  useEffect(() => {
    // The keys both players share (`playerKey`); Home and End mean the trim here.
    function playerAction(action: PlayerKey) {
      if (action.kind === "toggle") toggle();
      else if (action.kind === "seek") seek(action.by);
      else if (action.kind === "frame") seek(action.by * FRAME);
      else if (action.kind === "seekTo") {
        seekTo(action.to === "start" ? trim.start : Math.max(trim.start, trim.end - FRAME));
      } else if (action.kind === "volume") volume.nudge(action.by);
      else volume.toggle();
    }
    function onKey(event: KeyboardEvent) {
      // An open menu took this key.
      if (event.defaultPrevented) return;
      // The export dialog and the friend picker over the player have the keys.
      if (exporting || useShare.getState().picking) return;
      // In text fields, space and letters stay what they are.
      // Sliders are not text: the volume keeps the focus after a drag, and
      // would otherwise swallow every shortcut.
      if (typesText(event.target as HTMLElement | null)) return;
      // Only the arrows and their kin stay with a focused slider.
      if (sliderOwns(event.target as HTMLInputElement | null, event.key)) return;
      const shared = playerKey(event.key, event.shiftKey);
      const handlers: Record<string, () => void> = {
        f: fullscreen,
        i: () => mark("start"),
        o: () => mark("end"),
        n: () => step(1),
        p: () => step(-1),
        // Escape works its way outwards: first the fullscreen, then the
        // question about deleting, and only then the player itself.
        Escape: () => {
          if (document.fullscreenElement) return;
          if (askingDelete) return; // the question takes it — see ConfirmDelete
          if (exporting) return; // likewise the export dialog
          if (askingDiscard) return; // and the one about discarding trim and mix
          if (askingTrim) return; // and the one before cutting a recording
          requestClose();
        },
      };
      const handler = shared
        ? () => playerAction(shared)
        : (handlers[event.key] ?? handlers[event.key.toLowerCase()]);
      if (!handler) return;
      event.preventDefault();
      if (document.fullscreenElement) wake();
      handler();
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [
    toggle,
    seek,
    seekTo,
    fullscreen,
    mark,
    step,
    requestClose,
    askingDelete,
    askingDiscard,
    askingTrim,
    exporting,
    trim.start,
    trim.end,
    wake,
  ]);

  const base = clip ? fileUrl(clip.path) : undefined;
  // After saving the file is a different one — usually shorter, because the
  // audio was recomputed. Under the same address the WebView keeps serving the
  // video element from its cache and issues range requests past the new end of
  // file. The element reports that as an error, and the player then claims the
  // file is gone. For the file path Tauri only evaluates `uri().path()`, so the
  // suffix does no harm there.
  const source = base && reload > 0 ? `${base}?v=${reload}` : base;
  const current: ClipEdit = {
    startMs: Math.round(trim.start * 1000),
    endMs: Math.round(trim.end * 1000),
    tracks: mix.toRequest(),
  };
  // A clip without sound has no tracks and can still be trimmed — only the
  // trim is compared then. A list that could not be read is something else:
  // saving would send no levels and reset the stored mix, so nothing counts as
  // changed until it can be read.
  const saved = savedEdit(clip?.edit ?? null, duration, current.tracks);
  // A cam that failed to go in counts as a change: Save is the "try again
  // from the editor" its notice promises.
  // A recording's camera is tried again from the gallery's menu instead.
  const camMissing = clip?.facecam?.state === "failed" && !clip.recording;
  const editChanged =
    mix.tracks.length > 0
      ? !sameEdit(current, saved, duration)
      : !sameEdit({ ...current, tracks: [] }, { ...saved, tracks: [] }, duration);
  const dirty = duration > 0 && !mix.loading && !mix.failed && (camMissing || camChanged || editChanged);
  dirtyRef.current = dirty;
  // A cam that failed to go in is no reason to hold a share back: the file
  // is whole without it, and every share would retry it.
  unappliedRef.current = dirty && (camChanged || editChanged);
  /** Where "Discard changes" leads: the mixer, a clip to either side, or out (0). */
  const leaveTo = (where: number | "mixer" | "away") => {
    if (where === "away") {
      const go = away.current;
      away.current = null;
      go?.();
    } else if (where === "mixer") onOpenMixer();
    else if (where) step(where, true);
    else close();
  };
  /** A way out from outside: the same as the player's own — wait for a write,
   *  ask about unapplied trim and mix, or go. */
  const leaveFromOutside = (go: () => void) => {
    away.current = go;
    const verdict = closing(writing.current, dirtyRef.current);
    if (verdict === "wait") awayAfterWrite.current = true;
    else if (verdict === "ask") {
      setPendingStep("away");
      setAskingDiscard(true);
    } else leaveTo("away");
  };
  // Asked about paging or closing instead: that question is the one answered.
  useEffect(() => {
    if (pendingStep !== "away") away.current = null;
  }, [pendingStep]);
  const outside = useRef(leaveFromOutside);
  outside.current = leaveFromOutside;
  useEffect(() => guardViewer((go) => outside.current(go)), []);
  // "Discard changes" confirmed while a save ran: closing, paging and the
  // mixer all wait for a write, and the click used to be dropped. It is
  // carried out once the write is done.
  const writingNow = saving || restoring;
  useEffect(() => {
    if (writingNow) return;
    if (awayAfterWrite.current && away.current) {
      awayAfterWrite.current = false;
      leaveFromOutside(away.current);
      return;
    }
    if (leaveAfterWrite.current === null) return;
    const where = leaveAfterWrite.current;
    leaveAfterWrite.current = null;
    leaveTo(where);
    // Only the end of a write starts it; `leaveTo` is this render's.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [writingNow]);
  // Edits that were applied meanwhile need no question any more.
  // A way out from outside that was waiting on the question goes ahead then.
  useEffect(() => {
    if (!dirty) {
      setAskingDiscard(false);
      setAskingTrim(false);
      // Not during the save a yes started: that is what made it clean, and
      // the share waiting on it goes ahead once it is done.
      if (!writing.current) settleTrim(false);
      if (pendingStep === "away" && away.current && !writing.current && !awayAfterWrite.current) leaveTo("away");
    }
    // Only a change of `dirty` starts it; `leaveTo` is this render's.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dirty]);

  /**
   * Write the mix into the file.
   *
   * The player has to let go of the file for that: Windows will not replace an
   * open file, and the core rewrites the clip. Position and playback are restored
   * afterwards.
   */
  async function save(): Promise<boolean> {
    if (!clip || saving || restoring) return false;
    writing.current = true;
    freshFile.current = false;
    let ok = false;
    const element = video.current;
    // After a real cut the file is shorter and starts elsewhere — the same number
    // of seconds would then sit past the new end. The offset is exactly the start
    // that was cut away, and only counts once the save went through.
    keepTrim.current = false;
    resumeAt.current = {
      time: element?.currentTime ?? 0,
      // Right after the last save it may still wait under that one's still.
      playing: playOnReveal.current || (element ? !element.paused : false),
      shift: 0,
    };
    playOnReveal.current = false;
    setCovered(true);

    setSaving(true);
    setWriteProgress(0);
    setWriteFailed(false);
    setJustSaved(false);
    // Take the picture first — a moment later there is nothing left to take.
    // With a movable camera: the clean picture with the camera where it is
    // going, not the file's old one.
    const stage = stageElements.current;
    if (camView && camDraft && stage.clean && clip.facecam) {
      const box = camBox(camDraft.layout, clip.width, clip.height);
      const shape = camDraft.layout.shape;
      veil.current?.freeze(
        stage.clean,
        camDraft.layout.visible && stage.cam
          ? {
              video: stage.cam,
              x: box.left,
              y: box.top,
              width: box.width,
              height: box.height,
              radius: shape === "circle" ? box.height / 2 : shape === "rounded" ? 0.12 * box.height : 0,
              mirror: camDraft.layout.mirror,
            }
          : null,
      );
    } else {
      veil.current?.freeze(element);
    }
    // Let go of the file: Windows will not replace a file that is still open.
    element?.pause();
    element?.removeAttribute("src");
    element?.load();
    try {
      const facecam = camView && camDraft ? camDraft : null;
      const written = await applyClipEdit(clip.id, current.startMs, current.endMs, current.tracks, facecam);
      // A mix baked into the file (a single track without its untouched copy)
      // is stored as level zero: the sliders follow, or the next save would
      // apply the same −6 dB a second time.
      const kept = written?.edit?.tracks;
      if (kept && !sameEdit({ ...current, tracks: kept }, current, duration)) mix.adopt(kept);
      if (resumeAt.current) resumeAt.current.shift = trim.start;
      setJustSaved(true);
      ok = true;
      return true;
    } catch {
      // The store has already raised the error as a notice. The file is
      // unchanged, so selection and playhead stay as they were; the player gets
      // a playable element back below.
      keepTrim.current = true;
      setWriteFailed(true);
      return false;
    } finally {
      setSaving(false);
      setSettling(true);
      setWriteProgress(null);
      // A fresh element instead of the detached one. That is the only route that
      // does not depend on whatever state the old one is in.
      setBroken(false);
      setReload((n) => n + 1);
      endWrite(ok);
    }
  }

  /**
   * Before the clip leaves the player — copied, sent, linked, exported — what
   * is set and not applied goes into the file first, as the screenshot viewer
   * does with its marks; until now the old file went out. False when it did
   * not get there: then nothing is shared.
   */
  function saveFirst(): Promise<boolean> {
    if (!clip) return Promise.resolve(false);
    const finalCut = asksBeforeTrim(clip, trim.start, trim.end, duration);
    // Right after a write the file holds what was set, whatever the editor
    // still reads from the old one.
    const unapplied = unappliedRef.current && !freshFile.current;
    const verdict = beforeSharing(writing.current, unapplied, finalCut);
    if (verdict === "wait") {
      return new Promise((resolve) => {
        afterWrite.current.push(resolve);
      });
    }
    if (verdict === "go") return Promise.resolve(true);
    if (verdict === "save") return save();
    // A cut on a recording is final: its question first, the share after a yes.
    settleTrim(false);
    // The question stands in the editor pane, and fullscreen hides that.
    if (document.fullscreenElement) void document.exitFullscreen();
    setAskingTrim(true);
    return new Promise((resolve) => {
      afterTrim.current = resolve;
    });
  }
  // The menus call the one of the latest render: the trim may have moved since they opened.
  const saveFirstRef = useRef(saveFirst);
  saveFirstRef.current = saveFirst;
  const beforeShare = useCallback(() => saveFirstRef.current(), []);

  /** Save — but a cut on a recording is final, so that asks first. */
  function requestSave() {
    if (clip && asksBeforeTrim(clip, trim.start, trim.end, duration)) setAskingTrim(true);
    else void save();
  }

  /**
   * Undo the trim. Like [save]: release the file first, then a fresh video
   * element — the file underneath is a different and longer one.
   */
  async function restoreOriginal() {
    if (!clip || saving || restoring) return;
    writing.current = true;
    freshFile.current = false;
    let ok = false;
    const element = video.current;
    // The position you stand at sits later in the original by the start that was
    // cut away.
    resumeAt.current = {
      time: (element?.currentTime ?? 0) + (clip.original?.startMs ?? 0) / 1000,
      playing: false,
      shift: 0,
    };
    playOnReveal.current = false;
    setCovered(true);

    setRestoring(true);
    setWriteProgress(0);
    setWriteFailed(false);
    setJustSaved(false);
    veil.current?.freeze(element);
    element?.pause();
    element?.removeAttribute("src");
    element?.load();
    try {
      await restoreClipOriginal(clip.id);
      ok = true;
    } catch {
      setWriteFailed(true);
      // The notice is already in the store.
    } finally {
      setRestoring(false);
      setSettling(true);
      setWriteProgress(null);
      setBroken(false);
      setReload((n) => n + 1);
      endWrite(ok);
    }
  }

  /**
   * Throw the untouched recording away. Nothing about the file being played
   * changes — only what lies beside it in the app data folder — so unlike
   * [save] and [restoreOriginal] the video element can stay where it is.
   */
  /** Bakes the camera in. The stage lets go of the clean picture and the cam
   *  first: Windows will not delete a file that is still open. */
  async function bakeCam() {
    if (!clip || saving || restoring || baking) return;
    setBaking(true);
    await new Promise((resolve) => setTimeout(resolve, 100));
    try {
      await bakeClipCam(clip.id);
    } catch {
      // The notice is already in the store.
    } finally {
      setBaking(false);
    }
  }

  async function discardOriginal() {
    if (!clip || saving || restoring) return;
    try {
      await discardClipOriginal(clip.id);
    } catch {
      // The notice is already in the store.
    }
  }

  // A new state makes the success message obsolete.
  const showSaved = justSaved && !dirty;

  if (!clip) return null;

  const progress = duration > 0 ? (time / duration) * 100 : 0;
  // Ticks on the timeline, on the file as it stands (after a trim too).
  const marks = clipMarkerSeconds(clip, duration);

  // The camera's controls: in the editing pane, and in fullscreen over the
  // picture, where the pane is gone.
  const editorCam: EditorCam | null =
    clip.facecam?.state === "baked"
      ? { baked: true }
      : camView && camDraft
        ? {
            baked: false,
            draft: camDraft,
            changed: camChanged,
            atDefault: sameFacecam(camDraft, {
              layout: { ...defaultCam.layout, visible: true },
              delayMs: defaultCam.delayMs,
            }),
            canBake: clip.facecam?.state === "ready" && !clip.original,
            onChange: (patch) => setCamDraft((draft) => draft && { ...draft, ...patch }),
            onReset: () =>
              setCamDraft({ layout: { ...defaultCam.layout, visible: true }, delayMs: defaultCam.delayMs }),
            onBake: () => void bakeCam(),
            portrait: portraitOn,
            onPortrait: setPortraitOn,
            portraitLayout: portraitDraft,
            onPortraitLayout: (layout) => {
              setPortraitDraft(layout);
              void setClipPortrait(clip.id, layout);
            },
            safeZones,
            onSafeZones: setSafeZones,
          }
        : null;

  // Hung under <body> rather than where it is written. The route wrapper it
  // would otherwise sit in animates a transform, and in Chromium that makes it
  // the frame of reference for every `fixed` descendant — the player would then
  // start below the nav bar instead of covering the window.
  return createPortal(
    <div
      data-fullview
      className={cn(
        "fixed inset-0 z-50 bg-black/80 backdrop-blur-xl",
        leaving ? "cb-backdrop-out" : "cb-backdrop-in",
      )}
      onClick={requestClose}
    >
      {/* The scale sits on this wrapper, not on the backdrop: a backdrop that
          scales drags the whole screen with it. */}
      <div
        className={cn(
          "flex h-full flex-col",
          leaving ? (shrinking ? "cb-chrome-out" : "cb-player-out") : "cb-player-in",
        )}
      >
      {/* The clip's name lives in the editing pane and is editable there — up
          here it would stand a second time, but untouchable.
          The bar is also what moves the window: the player covers the title
          bar, and without this there was nothing left to grab. The button
          stays out of it, like the ones in `TitleBar`. */}
      <header
        data-tauri-drag-region
        className="flex shrink-0 items-center justify-between gap-6 px-8 pt-12 pb-4"
      >
        <div
          data-tauri-drag-region
          className="flex min-w-0 items-center gap-2"
          onClick={(e) => e.stopPropagation()}
        >
          <p className="truncate text-xs text-ink-muted">
            {clip.game ?? "Unknown game"} · {formatAgo(clip.createdAt)} ·{" "}
            {formatSize(clip.sizeBytes)}
          </p>
          <Pill className="bg-white/10">{clip.height}p</Pill>
        </div>
        {askingDiscard ? (
          <ConfirmDelete
            question="Discard trim and mix?"
            origin="right"
            confirmLabel="Discard changes"
            confirmTitle="Close without applying them"
            cancelLabel="Keep editing"
            cancelTitle="Back to the player — Escape does the same"
            onConfirm={() => {
              setAskingDiscard(false);
              // A save still running would swallow the step: it waits for it.
              if (writing.current) leaveAfterWrite.current = pendingStep;
              else leaveTo(pendingStep);
            }}
            onCancel={() => {
              setAskingDiscard(false);
              away.current = null;
            }}
          />
        ) : (
          <div className="flex shrink-0 items-center gap-3">
            <ReactionBar clip={clip} />
            <ReactionsPill clip={clip} className="bg-elevated" />
            <ShareMenuButton
              clip={clip}
              disabled={saving || restoring}
              before={beforeShare}
              onExport={() => setExporting(true)}
            />
            <button
              aria-label="Close player"
              onClick={requestClose}
              className="grid h-9 w-9 shrink-0 place-items-center rounded-pill border border-line
                text-ink-muted transition-colors hover:bg-elevated hover:text-ink"
            >
              <svg viewBox="0 0 14 14" className="h-3.5 w-3.5" stroke="currentColor" strokeWidth="1.4">
                <path d="M3.5 3.5l7 7M10.5 3.5l-7 7" />
              </svg>
            </button>
          </div>
        )}
      </header>

      <div
        className="flex min-h-0 flex-1 gap-4 px-8"
        onClick={(e) => e.stopPropagation()}
      >
        <div
          ref={frame}
          onContextMenu={(event) =>
            clip &&
            clipMenu(event, clip, {
              onDelete: () => setAskingDelete(true),
              // No `onDiscardOriginal`: the editor pane beside the picture has
              // that button already, with its question in place.
              onExport: () => setExporting(true),
              before: beforeShare,
            })
          }
          onMouseMove={isFull ? wake : undefined}
          className={cn(
            "relative min-h-0 min-w-0 flex-1 overflow-hidden rounded-card bg-black",
            isFull && !fullChrome && "cursor-none",
          )}
        >
          {broken || !source ? (
            <div className="grid h-full place-items-center px-8 text-center">
              <div>
                <p className="text-sm font-medium">File not found</p>
                <p className="mx-auto mt-2 max-w-md text-xs text-ink-muted">
                  {inTauri
                    ? `The file at ${clip.path} cannot be opened — it was probably moved or deleted outside of ClippiBoy.`
                    : "There are no real clips in browser mode."}
                </p>
              </div>
            </div>
          ) : (
            <video
              // A new element after saving — see `reload`.
              key={reload}
              ref={video}
              src={source}
              autoPlay
              // With a movable camera the stage below shows the picture; this
              // element stays the clock and the sound.
              className={cn("h-full w-full bg-black object-contain", camView && "opacity-0")}
              // With the bar gone, a click is someone reaching for it — the mouse
              // rested on a button, or the bar was still fading out. It brings
              // the bar back instead of pausing behind it.
              // With the camera panel open a click beside it closes that.
              onClick={() => (isFull && camOpen ? setCamOpen(false) : isFull && !fullChrome ? wake() : toggle())}
              onDoubleClick={fullscreen}
              onPlay={() => setPlaying(true)}
              // On pause React takes the position back over — otherwise it would
              // jump back on the next render to where it stood before playback.
              onPause={(e) => {
                setPlaying(false);
                if (!held.current) setTime(e.currentTarget.currentTime);
              }}
              onTimeUpdate={(e) => {
                // Only relevant for the paused state and for seeking now.
                if (e.currentTarget.paused && !held.current) setTime(e.currentTarget.currentTime);
              }}
              onSeeked={(e) => {
                if (!held.current) setTime(e.currentTarget.currentTime);
              }}
              onLoadedMetadata={(e) => {
                const element = e.currentTarget;
                loadFailures.current = 0;
                // There is a picture again — the still can go.
                setSettling(false);
                const length = element.duration;
                setDuration(length);
                const restored = Number.isFinite(length)
                  ? restoreTrim(clip.edit, length)
                  : null;
                if (keepTrim.current) keepTrim.current = false;
                else if (restored) setTrim(restored);

                // After saving, carry on where you were.
                const resume = resumeAt.current;
                if (resume) {
                  resumeAt.current = null;
                  element.currentTime = Math.max(0, resume.time - resume.shift);
                  if (resume.playing && !veil.current?.covers()) void element.play();
                  else {
                    element.pause();
                    playOnReveal.current = resume.playing;
                  }
                  // The element let go of its file without a word of a pause.
                  setPlaying(resume.playing);
                } else if (startOnce.current !== null) {
                  // Aus der Konsole über dem Spiel herübergereicht: dort stand
                  // der Clip an dieser Stelle, und hier steht er weiter.
                  const at = startOnce.current;
                  startOnce.current = null;
                  if (Number.isFinite(length)) {
                    element.currentTime = Math.min(Math.max(at, 0), length);
                  }
                } else if (restored && restored.start > 0.05) {
                  // A trimmed clip starts at its mark, not at zero — otherwise
                  // the first thing you see is what was cut away.
                  element.currentTime = restored.start;
                }
                // `autoPlay` would start it in the tray; a pause before playback
                // begins clears that.
                if (isHidden()) element.pause();
              }}
              onEnded={(e) => {
                setPlaying(false);
                setTime(e.currentTarget.currentTime);
              }}
              // An element with no source cannot fail on the file — that is the
              // deliberate release during save. A flag for it would be a race
              // against this event, which arrives later; asking the source itself
              // cannot go wrong.
              onError={(e) => {
                if (!e.currentTarget.getAttribute("src")) return;
                loadFailures.current += 1;
                // Just replaced: a single failed attempt does not yet mean the
                // file is gone. Try once more with a fresh address before the
                // player claims that.
                if (loadFailures.current < 2) {
                  setReload((n) => n + 1);
                  return;
                }
                setBroken(true);
                setSettling(false);
              }}
            />
          )}
          {camView && clip?.facecam && camDraft && source && !broken && (
            <CamStage
              // A changed delay moves the camera against the game at once.
              view={{ ...camView, camLeadMs: camView.camLeadMs - (camDraft.delayMs - clip.facecam.delayMs) }}
              layout={camDraft.layout}
              master={video}
              bindKey={reload}
              box={picture}
              frame={{ width: clip.width, height: clip.height }}
              released={saving || restoring || baking}
              elements={stageElements}
              stageSize={stageSize}
              portrait={
                portraitOn && portraitDraft
                  ? {
                      layout: portraitDraft,
                      onChange: setPortraitDraft,
                      onCommit: (layout) => void setClipPortrait(clip.id, layout),
                      safeZones,
                    }
                  : null
              }
            />
          )}
          {(!isFull || camOpen) && camView && clip && camDraft?.layout.visible && !portraitOn && source && !broken && !covered && (
            <RectLayer
              mode="box"
              stage={frame}
              width={clip.width}
              height={clip.height}
              ratio={camDraft.layout.shape === "circle" ? 1 : 16 / 9}
              rect={(() => {
                const b = camBox(camDraft.layout, clip.width, clip.height);
                return { x: b.left, y: b.top, width: b.width, height: b.height };
              })()}
              onRect={(rect) =>
                setCamDraft((draft) =>
                  draft && {
                    ...draft,
                    layout: snapLayout({ ...draft.layout, ...layoutFromRect(rect, clip, draft.layout.shape) }),
                  },
                )
              }
            />
          )}

          {/* Sits over the picture, inside the frame that goes fullscreen, so
              it stays centred there too. Always mounted: `freeze` has to find
              its canvas in the document before React has heard that anything is
              being saved at all. */}
          <SaveVeil
            ref={veil}
            // Another clip never sees the still of the last one.
            key={clip?.id}
            writing={saving || restoring}
            failed={writeFailed}
            holding={settling}
            progress={writeProgress}
            label={restoring ? "Restoring" : "Saving"}
            ready={() => {
              if (broken || !camView) return broken || (video.current?.readyState ?? 0) >= 2;
              const { clean, cam } = stageElements.current;
              return [clean, camDraft?.layout.visible ? cam : null].every(
                (shown) => !shown || shown.readyState >= 2,
              );
            }}
            onReveal={() => {
              setCovered(false);
              // A hand on the timeline: letting go plays on.
              if (!playOnReveal.current || held.current) return;
              playOnReveal.current = false;
              void video.current?.play();
            }}
          />

          {isFull && camOpen && editorCam && !editorCam.baked && (
            <div
              data-cam-panel
              style={{ background: FLOATING, backdropFilter: "blur(20px)" }}
              className={cn(
                "absolute top-6 w-[340px] rounded-[16px] border border-white/10 p-4",
                "shadow-[0_8px_32px_rgba(0,0,0,0.4)] transition-opacity duration-300",
                // Across from the camera, so it never lies over what it moves.
                camDraft && camDraft.layout.x > 0.5 ? "left-6" : "right-6",
                fullChrome ? "opacity-100" : "pointer-events-none opacity-0",
              )}
              onPointerEnter={() => setOnBar(true)}
              onPointerLeave={() => {
                setOnBar(false);
                wake();
              }}
            >
              <CameraSection cam={editorCam} busy={saving || restoring} />
            </div>
          )}

          {isFull && (
            // Only the row of controls takes the pointer. The shade above it
            // passes it through: the camera sits in a bottom corner by
            // default, half under it, and could not be grabbed there.
            <div
              className={cn(
                "pointer-events-none absolute inset-x-0 bottom-0 bg-gradient-to-t",
                "from-black/85 via-black/40 to-transparent px-8 pt-20 pb-7",
                "transition-opacity duration-300",
                fullChrome ? "opacity-100" : "opacity-0",
              )}
            >
              <div
                className={cn("flex items-center gap-4", fullChrome && "pointer-events-auto")}
                onPointerEnter={() => setOnBar(true)}
                onPointerLeave={() => {
                  setOnBar(false);
                  wake();
                }}
              >
                <PlayButton playing={playing} disabled={broken} onClick={toggle} />
                <Scrubber
                  progress={progress}
                  fillRef={fullFill}
                  knobRef={fullKnob}
                  duration={duration}
                  trim={trim}
                  waveform={waveform}
                  marks={marks}
                  onScrub={scrub}
                  onTrim={setTrim}
                />
                <span className="shrink-0 font-mono text-xs text-ink-muted tabular-nums">
                  <span ref={fullClock}>{clock(time)}</span> / {clock(duration)}
                </span>
                <Volume
                  value={volume.value}
                  onChange={volume.set}
                  onToggleMute={volume.toggle}
                />
                {editorCam && !editorCam.baked && (
                  <button
                    aria-label="Camera"
                    aria-expanded={camOpen}
                    title="Camera"
                    onClick={() => setCamOpen((open) => !open)}
                    className={cn(
                      "grid h-9 w-9 shrink-0 place-items-center rounded-pill transition-colors",
                      camOpen ? "bg-white/15 text-ink" : "text-ink-muted hover:bg-white/10 hover:text-ink",
                    )}
                  >
                    <IconCamera className="h-4 w-4" />
                  </button>
                )}
                <button
                  aria-label="Exit fullscreen"
                  onClick={fullscreen}
                  className="grid h-9 w-9 shrink-0 place-items-center rounded-pill text-ink-muted
                    transition-colors hover:bg-white/10 hover:text-ink"
                >
                  <svg viewBox="0 0 24 24" className="h-4 w-4" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round">
                    <path d="M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5" />
                  </svg>
                </button>
              </div>
            </div>
          )}
        </div>

        <ClipEditor
          clip={clip}
          duration={duration}
          tracks={mix.tracks}
          mix={mix.mix}
          mixTouched={mix.touched}
          loadingTracks={mix.loading}
          tracksFailed={mix.failed}
          onTrack={mix.setTrack}
          onResetMix={mix.reset}
          trim={trim}
          onTrim={setTrim}
          onMark={mark}
          separateTracks={mix.separate}
          dirty={dirty}
          progress={writeProgress}
          onRestore={() => void restoreOriginal()}
          onDiscard={() => void discardOriginal()}
          restoring={restoring}
          saving={saving}
          justSaved={showSaved}
          onSave={requestSave}
          askingTrim={askingTrim}
          onConfirmTrim={() => {
            setAskingTrim(false);
            void save().then(settleTrim);
          }}
          onCancelTrim={() => {
            setAskingTrim(false);
            settleTrim(false);
          }}
          onOpenMixer={requestMixer}
          cam={editorCam}
        />
      </div>

      <footer
        className="shrink-0 space-y-3 px-8 pt-4 pb-6"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center gap-4">
          <PlayButton playing={playing} disabled={broken} onClick={toggle} />

          <Scrubber
            progress={progress}
            fillRef={fill}
            knobRef={knob}
            duration={duration}
            trim={trim}
            waveform={waveform}
            marks={marks}
            onScrub={scrub}
            onTrim={setTrim}
          />

          <span className="shrink-0 font-mono text-xs text-ink-muted tabular-nums">
            <span ref={clockLabel}>{clock(time)}</span> / {clock(duration)}
          </span>

          <Volume
            value={volume.value}
            onChange={volume.set}
            onToggleMute={volume.toggle}
          />

          <button
            aria-label="Fullscreen"
            onClick={fullscreen}
            className="grid h-9 w-9 shrink-0 place-items-center rounded-pill text-ink-muted
              transition-colors hover:bg-elevated hover:text-ink"
          >
            <svg viewBox="0 0 24 24" className="h-4 w-4" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round">
              <path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5" />
            </svg>
          </button>
        </div>

        <div className="flex items-center gap-2">
          {/* The file only moves into the favorites folder on close — mid
              playback it would be pulled out from under the player. The gallery
              takes care of it. */}
          <Button
            size="sm"
            variant={clip.favorite ? "primary" : "secondary"}
            aria-pressed={clip.favorite}
            icon={
              <HeartBurst
                favorite={clip.favorite}
                className={cn(!clip.favorite && "text-live")}
              />
            }
            onClick={() => void setFavorite(clip.id, !clip.favorite)}
          >
            {clip.favorite ? "Favorite" : "Add to favorites"}
          </Button>
          <Button
            size="sm"
            variant="secondary"
            onClick={() => inTauri && api.revealClip(clip.id)}
          >
            Show in folder
          </Button>
          {askingDelete ? (
            <ConfirmDelete
              // Its share link goes along, as in the gallery.
              question={links[clip.id] ? "Delete with its link?" : "Delete clip?"}
              onConfirm={removeClip}
              onCancel={() => setAskingDelete(false)}
            />
          ) : (
            <Button
              size="sm"
              variant="danger"
              icon={<IconTrash className="h-4 w-4" />}
              disabled={saving || restoring}
              onClick={() => setAskingDelete(true)}
            >
              Delete
            </Button>
          )}

          <span className="ml-auto text-xs text-ink-faint">
            Space · ←/→ 5 s, 1 s with shift · J/L 10 s · ,/. single frame · I/O start
            &amp; end · M mute · F fullscreen
          </span>

          <div className="flex items-center gap-1">
            <Step
              label="Previous clip"
              disabled={saving || restoring || index === 0}
              onClick={() => step(-1)}
            >
              ‹
            </Step>
            <span className="w-16 text-center text-xs text-ink-muted tabular-nums">
              {index + 1} / {clips.length}
            </span>
            <Step
              label="Next clip"
              disabled={saving || restoring || index >= clips.length - 1}
              onClick={() => step(1)}
            >
              ›
            </Step>
          </div>
        </div>
      </footer>
      </div>

      {flight && (
        <img
          ref={ghost}
          src={flight.src}
          alt=""
          aria-hidden
          className="pointer-events-none fixed z-[60] rounded-card bg-black object-contain"
          style={{
            left: flight.from.left,
            top: flight.from.top,
            width: flight.from.width,
            height: flight.from.height,
          }}
        />
      )}

      {exporting && clip && (
        <ExportDialog
          clip={clip}
          camDraft={camChanged && camDraft ? camDraft : null}
          onClose={() => setExporting(false)}
        />
      )}
    </div>,
    document.body,
  );
}

/**
 * The stored trim, clamped to the actual length. With no stored state the whole
 * clip is selected.
 */
function restoreTrim(edit: ClipEdit | null, duration: number): Trim {
  if (!edit) return { start: 0, end: duration };
  const start = Math.min(Math.max(edit.startMs / 1000, 0), duration);
  const end = Math.min(Math.max(edit.endMs / 1000, start), duration);
  return { start, end: end > start ? end : duration };
}

/**
 * The state to be saved — or `null` when nothing is set. An untouched clip should
 * get no record, otherwise every clip that was merely viewed would count as
 * edited.
 */
/**
 * The state currently sitting in the file. A clip with no stored state is the
 * whole clip with untouched sliders.
 */
function savedEdit(
  edit: ClipEdit | null,
  duration: number,
  tracks: ClipEdit["tracks"],
): ClipEdit {
  return (
    edit ?? {
      startMs: 0,
      endMs: Math.round(duration * 1000),
      tracks: tracks.map((track) => ({ ...track, gainDb: 0, muted: false })),
    }
  );
}

/**
 * Same state? The cut is compared as the core would save it (an edge cut under
 * a quarter second is no cut), with a few milliseconds of slack: the length the
 * video element reports varies by fractions between two loads — without slack
 * every freshly opened clip would count as changed.
 */
function sameEdit(a: ClipEdit, b: ClipEdit, duration: number): boolean {
  return (
    sameCut(
      { start: a.startMs / 1000, end: a.endMs / 1000 },
      { start: b.startMs / 1000, end: b.endMs / 1000 },
      duration,
    ) &&
    a.tracks.length === b.tracks.length &&
    a.tracks.every((track, i) => {
      const other = b.tracks[i];
      return (
        track.index === other.index &&
        track.gainDb === other.gainDb &&
        track.muted === other.muted
      );
    })
  );
}

function Step({
  label,
  disabled,
  onClick,
  children,
}: {
  label: string;
  disabled: boolean;
  onClick: () => void;
  children: React.ReactNode;
}) {
  return (
    <button
      aria-label={label}
      disabled={disabled}
      onClick={onClick}
      className="grid h-8 w-8 place-items-center rounded-pill border border-line text-lg
        text-ink-muted transition-colors hover:bg-elevated hover:text-ink
        disabled:pointer-events-none disabled:opacity-30"
    >
      {children}
    </button>
  );
}
