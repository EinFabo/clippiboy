import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { createPortal } from "react-dom";

import { BusyCover } from "@/components/ui/BusyVeil";
import { Button } from "@/components/ui/Button";
import { Pill } from "@/components/ui/Card";
import { Segmented, Slider } from "@/components/ui/Controls";
import { ConfirmDelete } from "@/components/ui/ConfirmDelete";
import { HeartBurst } from "@/components/ui/HeartBurst";
import { ClipMeta } from "@/components/ClipMeta";
import { ColorPicker } from "@/components/ui/ColorPicker";
import {
  AnnotateLayer,
  COLORS,
  TOOLS,
  BLUR_SHAPES,
  LOOKS,
  hasAltColor,
  hasColor,
  hasLook,
  hasShape,
  lookOf,
  paint,
  range,
  rimColor,
  toSteps,
  sizeLabel,
  type Shape,
  type Style,
  type Tool,
} from "@/components/ShotAnnotate";
import { ShareMenuButton, discordTarget, useClipMenu } from "@/components/clipMenu";
import { discordMb } from "@/lib/discord";
import { IconTrash } from "@/components/icons";
import { api, fileUrl, inTauri } from "@/lib/ipc";
import { formatAgo, formatSize } from "@/lib/format";
import { EASE_EXIT, prefersReducedMotion } from "@/lib/motion";
import { cn } from "@/lib/cn";
import { sliderOwns, typesText } from "@/lib/viewer";
import { guardViewer } from "@/lib/viewerGuard";
import { useShare } from "@/lib/share";
import { ShotHistory } from "@/lib/shotHistory";
import { keyOf, shortcut } from "@/lib/shotKeys";
import { toast } from "@/lib/toastBus";
import { useGrants } from "@/lib/useGrants";
import {
  PictureViewContext,
  WHOLE,
  boxFor,
  clampView,
  useStageSize,
  type PictureView,
} from "@/lib/pictureBox";
import { WATERMARK_OPACITY, WATERMARK_SRC, markRect } from "@/lib/watermark";
import { RectLayer } from "@/components/ui/RectLayer";
import { useEngine } from "@/store";
import { ReactionBar, ReactionsPill } from "@/components/Reactions";
import { useMarkSeen } from "@/lib/useMarkSeen";
import type { Clip, ShotEdit } from "@/lib/types";

/** Has to match `cb-player-out` in styles/motion.css. */
const LEAVE_MS = 200;

/** As far as the wheel zooms in. */
const MAX_ZOOM_STEP = 8;

/** Below this a crop is a slip of the hand, not an intention. */
const MIN_EDGE = 16;

/** A rectangle in pixels of the picture — never of the preview. */
interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/**
 * The shapes to crop to. `Free` holds no ratio at all, `Original` keeps the
 * picture's own — useful for shrinking without changing the shape. The rest
 * read as `w:h` and are parsed as such, so the list stays a list.
 */
const PRESETS = [
  "Free",
  "Original",
  "16:9",
  "9:16",
  "4:3",
  "3:2",
  "1:1",
  "21:9",
  "4:5",
] as const;

function ratioOf(preset: string, width: number, height: number): number | null {
  if (preset === "Free") return null;
  if (preset === "Original") return width / height;
  const [w, h] = preset.split(":").map(Number);
  return w / h;
}

/**
 * Reshape a selection to a ratio, keeping its centre.
 *
 * Shrinking, never growing: the picture is the limit, and a selection that grew
 * to meet its ratio would run over the edge on the very first click.
 */
function fitRatio(rect: Rect, ratio: number, width: number, height: number): Rect {
  // Nothing to reshape yet — a selection that was started but never dragged has
  // no edges, and `w / h` would be a NaN that travels all the way into the
  // crop. The whole picture is what a preset means at that point.
  let w = rect.width > 0 ? rect.width : width;
  let h = rect.height > 0 ? rect.height : height;
  if (w / h > ratio) w = h * ratio;
  else h = w / ratio;
  if (w > width) {
    w = width;
    h = w / ratio;
  }
  if (h > height) {
    h = height;
    w = h * ratio;
  }
  const centreX = rect.x + rect.width / 2;
  const centreY = rect.y + rect.height / 2;
  return {
    x: Math.min(Math.max(centreX - w / 2, 0), width - w),
    y: Math.min(Math.max(centreY - h / 2, 0), height - h),
    width: w,
    height: h,
  };
}

interface Props {
  clips: Clip[];
  index: number;
  onIndexChange: (index: number) => void;
  onClose: () => void;
  onDelete: (id: string) => void;
  /** Where the tile sits on screen, for the shrink-back on close. */
  originOf?: (clipId: string) => DOMRect | null;
}

/**
 * The viewer for screenshots, with the crop built in.
 *
 * A file of its own rather than a branch inside `ClipPlayer`: that one is a
 * thousand lines about duration, trim handles, separate audio tracks and a
 * waveform, and a still has none of those. What the two share — the name, the
 * description and the game — sits in {@link ClipMeta}.
 */
export function ShotViewer({
  clips,
  index,
  onIndexChange,
  onClose,
  onDelete,
  originOf,
}: Props) {
  const clip = clips[index];
  // Opened: a clip from a friend leaves the Inbox.
  useMarkSeen(clip);
  const setFavorite = useEngine((state) => state.setFavorite);
  const writeScreenshot = useEngine((state) => state.writeScreenshot);
  const discordLimitMb = useEngine((state) => discordMb(state.config.discordLimit));
  const clipMenu = useClipMenu();

  const [leaving, setLeaving] = useState(false);
  const [shrinking, setShrinking] = useState(false);
  const [askingDelete, setAskingDelete] = useState(false);
  const [broken, setBroken] = useState(false);
  // A picture refused before its folder was granted is asked for again once
  // the grant is in (`useGrants`), under a fresh address.
  const grants = useGrants();
  const [retry, setRetry] = useState(0);
  const brokenRef = useRef(broken);
  brokenRef.current = broken;
  useEffect(() => {
    if (grants === 0 || !brokenRef.current) return;
    setBroken(false);
    setRetry((n) => n + 1);
  }, [grants]);
  /** Looking, cropping or drawing — never two of them at once. */
  const [mode, setMode] = useState<"view" | "crop" | "draw">("view");
  const [ratio, setRatio] = useState<string>("Free");
  const [sel, setSel] = useState<Rect | null>(null);
  const [busy, setBusy] = useState(false);
  /** The last write did not get through. */
  const [writeFailed, setWriteFailed] = useState(false);
  /** "Copy" or "Copy for Discord" is under way. */
  const [sharing, setSharing] = useState<"copy" | "discord" | null>(null);
  /** Why the stored edit could not be read — the tools stay off until it is. */
  const [loadError, setLoadError] = useState<string | null>(null);
  const [askingRemoveAll, setAskingRemoveAll] = useState(false);
  /** The picture on screen, for a save that finishes after it changed. */
  const shownId = useRef<string | undefined>(undefined);
  /**
   * What has been done to this picture so far, as the core keeps it.
   *
   * Nothing is ever flattened into the file for good: crop and marks are held
   * apart and the picture is rebuilt from the untouched original on every save.
   * Only that lets either of them be taken back without the other.
   */
  const [edit, setEdit] = useState<ShotEdit | null>(null);
  const [tool, setTool] = useState<Tool>("arrow");
  /** Every tool keeps its own settings — a red arrow does not make the text red. */
  const [styles, setStyles] = useState<Record<string, Style>>(() =>
    defaultStyles(clips[index]?.width ?? 1920),
  );
  const [shapes, setShapes] = useState<Shape[]>([]);
  /**
   * Marks drawn since the last save.
   *
   * Whoever leaves the picture takes them with them, and there is no undo for
   * that — so every way out that is not the button labelled "Discard" has to
   * ask first.
   */
  const [unsaved, setUnsaved] = useState(false);
  const [askingDiscard, setAskingDiscard] = useState(false);
  const [selected, setSelected] = useState<number | null>(null);
  const [open, setOpen] = useState({ annotate: true, crop: false });

  const frame = useRef<HTMLDivElement>(null);
  const goodbye = useRef<number | undefined>(undefined);
  /** Zoomed in with the wheel, pushed aside by dragging — see `PictureView`. */
  const [view, setView] = useState<PictureView>(WHOLE);
  const stageSize = useStageSize(frame);
  /** A drag that moves the zoomed picture, while it lasts. */
  const pan = useRef<{ pointer: number; fromX: number; fromY: number; x: number; y: number } | null>(
    null,
  );

  /** Play the exit, then really go. Everything that closes goes through here. */
  const close = useCallback(() => {
    if (prefersReducedMotion()) {
      onClose();
      return;
    }
    // The stage travels back onto the tile it came from, like the player's.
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

  /** Delete and move on — if the last picture is gone, there is nothing left. */
  const removeClip = useCallback(() => {
    if (!clip) return;
    setAskingDelete(false);
    onDelete(clip.id);
    if (clips.length <= 1) close();
    else onIndexChange(Math.min(index, clips.length - 2));
  }, [clip, clips.length, index, close, onDelete, onIndexChange]);

  /**
   * Undo and redo over the marks (`shotHistory.ts`). Nothing to undo means: as
   * loaded or last saved.
   *
   * Undo used to take the *last mark of the list* away, whatever had happened.
   * After deleting a mark it deleted a second one; after moving or recolouring
   * one it deleted the newest instead of putting the change back.
   */
  const history = useRef(new ShotHistory<Shape[]>());
  /**
   * The marks right now, readable outside a render. `editShapes` needs the value
   * it replaces to keep it, and a state updater is no place for that: React runs
   * those twice in StrictMode, which would record every step twice.
   */
  const current = useRef<Shape[]>([]);

  /** Marks from outside — loaded, saved, thrown away. Nothing to undo there. */
  const resetShapes = useCallback((next: Shape[]) => {
    current.current = next;
    history.current.clear();
    setShapes(next);
  }, []);

  /**
   * Every change to the marks that comes from the user — and only those.
   *
   * A change carrying the same `gesture` as the one before it joins that step
   * instead of starting a new one: a drag writes the marks on every pointer
   * move, a slider on every notch, and each is still one thing to undo.
   */
  const editShapes = useCallback(
    (next: Shape[] | ((drawn: Shape[]) => Shape[]), gesture?: string) => {
      const before = current.current;
      const after = typeof next === "function" ? next(before) : next;
      history.current.record(before, gesture);
      current.current = after;
      setShapes(after);
      setUnsaved(true);
    },
    [],
  );

  /** One step back or forward. Back at the start, nothing is unsaved any more. */
  const walk = useCallback((direction: "undo" | "redo") => {
    const marks =
      direction === "undo"
        ? history.current.undo(current.current)
        : history.current.redo(current.current);
    if (marks === null) return;
    current.current = marks;
    setShapes(marks);
    setUnsaved(!history.current.atStart);
    // Or the panel keeps offering the options of a mark that may be gone, and
    // its handles stay lying over the picture.
    setSelected(null);
  }, []);
  const undo = useCallback(() => walk("undo"), [walk]);
  const redo = useCallback(() => walk("redo"), [walk]);

  const step = useCallback(
    (delta: number) => {
      const next = index + delta;
      if (next >= 0 && next < clips.length) onIndexChange(next);
    },
    [clips.length, index, onIndexChange],
  );

  const id = clip?.id;
  shownId.current = id;
  const pictureWidth = clip?.width ?? 1920;

  // Everything about the previous picture says nothing about this one.
  //
  // Deliberately on the id alone. A crop changes `pictureWidth` too, and hanging
  // this on it would empty the marks, close the editor and put every tool back
  // to its default in the middle of working on one and the same picture — while
  // `write` is already loading the very same thing.
  useEffect(() => {
    setBroken(false);
    setMode("view");
    setSel(null);
    resetShapes([]);
    setUnsaved(false);
    setAskingDiscard(false);
    setSelected(null);
    setEdit(null);
    setLoadError(null);
    setAskingRemoveAll(false);
    // The defaults are reckoned from the picture: a stroke that reads well on
    // 4K is a bar on 1080p. Provisional — the edges that count are the
    // original's, and those only arrive with the store below.
    setStyles(defaultStyles(pictureWidth));
    if (!id || !inTauri) return;
    let current = true;
    api
      .screenshotEdit(id)
      .then((loaded) => {
        if (!current) return;
        setEdit(loaded);
        resetShapes(readMarks(loaded));
        setUnsaved(false);
        // Now from the original's width rather than the cropped picture's.
        // Marks are drawn, stored and painted in the original's coordinates,
        // and the thickness slider is ranged from them too. On a 3840 picture
        // cropped to 800, the defaults came out at 2 while the slider began at
        // 3.2 — every tool started as a hairline on a 4K canvas, with the knob
        // pinned to the left and the reading beside it disagreeing with it.
        setStyles(defaultStyles(loaded.originalWidth ?? pictureWidth));
      })
      // Not swallowed: without the stored edit the tools would draw on the
      // finished picture, and saving would drop its crop and marks.
      .catch((err) => current && setLoadError(String(err)));
    return () => {
      current = false;
    };
    // `pictureWidth` is only read to size the defaults, and on a new picture it
    // is already the new one. See the note above.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [id]);

  // A picture that would not load says nothing about the next one — and the
  // stage shows a different file in each mode: the finished one while looking,
  // the ground without the marks while drawing, the original while cropping.
  useEffect(() => setBroken(false), [mode, id, edit?.basePath, edit?.originalPath]);

  // Each of those is another picture on the stage, and a zoom into one says
  // nothing about where to look in the next.
  useEffect(() => setView(WHOLE), [mode, id, edit]);

  /**
   * What the keys below reach that is made later in the render — the tool
   * buttons' conditions, saving, copying. Read through a ref, so the handler
   * always acts on this render's picture and marks.
   */
  const keyActions = useRef<{
    canDraw: boolean;
    pick: (tool: Tool) => void;
    save: () => void;
    copy: () => void;
  } | null>(null);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      // An open menu took this key.
      if (event.defaultPrevented) return;
      // The friend picker over the viewer has the keys.
      if (useShare.getState().picking) return;
      // While a name is being typed the keys belong to the field (a slider is not one).
      if (typesText(event.target as HTMLElement | null)) return;
      if (sliderOwns(event.target as HTMLInputElement | null, event.key)) return;
      // A save is running: it rebuilds the marks and the picture under them
      // when it is done, and closing or paging now would land it elsewhere.
      if (busy) return;
      if (event.key === "Escape") {
        if (askingDelete || askingDiscard) return; // the question takes it
        // One step at a time: Escape leaves the crop, and only the next one
        // closes the viewer. Otherwise a mis-drawn rectangle would cost the
        // whole picture you were looking at.
        if (mode === "crop") leaveCrop();
        else if (mode !== "view") tryLeaveEditing();
        else close();
      } else if (
        mode === "draw" &&
        selected !== null &&
        (event.key === "Delete" || event.key === "Backspace")
      ) {
        event.preventDefault();
        dropSelected();
      } else if (mode === "view" && event.key === "ArrowLeft") {
        step(-1);
      } else if (mode === "view" && event.key === "ArrowRight") {
        step(1);
      } else if (!askingDelete && !askingDiscard) {
        const action = shortcut(event);
        const keys = keyActions.current;
        if (action === null || keys === null) return;
        if (action === "undo" || action === "redo") {
          if (mode !== "draw") return;
          event.preventDefault();
          if (action === "undo") undo();
          else redo();
        } else if (action === "save") {
          if (mode !== "draw") return;
          event.preventDefault();
          keys.save();
        } else if (action === "copy") {
          // Selected text — the name, the description — is what Ctrl+C means.
          if (mode === "crop" || window.getSelection()?.toString()) return;
          event.preventDefault();
          keys.copy();
        } else if (mode !== "crop" && keys.canDraw) {
          event.preventDefault();
          keys.pick(action.tool);
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
    // `dropSelected` is stable enough for this: it only reads state setters.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  // `unsaved`, `askingDiscard` and `edit` are in here because the handler reads
  // them through `tryLeaveEditing`. Without them Escape would keep asking a
  // closure from an earlier render whether anything is unsaved, and act on its
  // stale answer — which is the very loss this is meant to prevent.
  }, [askingDelete, askingDiscard, busy, close, edit, mode, redo, selected, step, undo, unsaved]);

  /** A way out that started outside the viewer — the console handing over a
   *  clip, another page — waiting for the question about the marks or a save. */
  const away = useRef<(() => void) | null>(null);
  /** `away` came during a save: asked again once it is done. */
  const awayAfterSave = useRef(false);
  /** Set further down, where the editor's state is known. */
  const outside = useRef<(go: () => void) => void>((go) => go());
  useEffect(() => guardViewer((go) => outside.current(go)), []);
  useEffect(() => {
    if (busy || !awayAfterSave.current || !away.current) return;
    awayAfterSave.current = false;
    outside.current(away.current);
  }, [busy]);
  /** "Discard the marks" or "Keep drawing" answered a way out from outside. */
  const answerAway = (go: boolean) => {
    const then = away.current;
    away.current = null;
    if (go) then?.();
  };

  if (!clip) return null;



  /** The edges every mark and every crop is reckoned in. */
  const full = {
    width: edit?.originalWidth ?? clip.width,
    height: edit?.originalHeight ?? clip.height,
  };
  /** Where the picture being drawn on sits inside the original. */
  const origin = edit?.crop ?? { x: 0, y: 0 };
  /**
   * The picture on the stage, and what is shown of it — see `ShotEdit`.
   *
   * The cache buster is the file size: after an edit there is a new picture
   * under the same path, and the WebView would otherwise keep showing the old
   * one out of its cache.
   */
  const ground =
    mode === "crop"
      ? { src: edit?.originalPath ?? clip.path, ...full }
      : mode === "draw"
        ? {
            src: edit?.basePath ?? clip.path,
            width: edit?.crop?.width ?? full.width,
            height: edit?.crop?.height ?? full.height,
          }
        : { src: clip.path, width: clip.width, height: clip.height };
  const source = inTauri
    ? `${fileUrl(ground.src)}?v=${clip.sizeBytes}${retry > 0 ? `&r=${retry}` : ""}`
    : null;

  // The window changed size: a view panned to a corner of the big stage would
  // leave the smaller one mostly black.
  useEffect(() => {
    if (!stageSize) return;
    setView((was) => {
      const kept = clampView(stageSize, ground.width, ground.height, was);
      return kept.zoom === was.zoom && kept.x === was.x && kept.y === was.y ? was : kept;
    });
  }, [stageSize, ground.width, ground.height]);

  /** When the badge last reset the zoom — see the stage's double-click. */
  const badgeReset = useRef(0);

  /** Where the picture sits on the stage right now, zoom included. */
  const box = stageSize ? boxFor(stageSize, ground.width, ground.height, view) : null;

  /**
   * Zoom by `factor`, keeping the spot under the pointer where it is — the way
   * every picture viewer does it, so the wheel walks into what you point at.
   */
  const zoomAt = (clientX: number, clientY: number, factor: number) => {
    const stage = frame.current;
    if (!stage || !stageSize) return;
    const rect = stage.getBoundingClientRect();
    const pointerX = clientX - rect.left;
    const pointerY = clientY - rect.top;
    setView((was) => {
      const before = boxFor(stageSize, ground.width, ground.height, was);
      const spotX = (pointerX - before.left) / before.scale;
      const spotY = (pointerY - before.top) / before.scale;
      let zoom = Math.min(Math.max(was.zoom * factor, 1), MAX_ZOOM_STEP);
      // Wheel steps in and out again never multiply back to exactly 1 — and a
      // view at 1.0000000000000002 counts as zoomed for panning and the
      // double-click, though the badge already hides.
      if (zoom < 1.01) zoom = 1;
      const scale = (before.scale / was.zoom) * zoom;
      return clampView(stageSize, ground.width, ground.height, {
        zoom,
        x: pointerX - spotX * scale - (stageSize.width - ground.width * scale) / 2,
        y: pointerY - spotY * scale - (stageSize.height - ground.height * scale) / 2,
      });
    });
  };

  /** The middle button anywhere, the left one while only looking. */
  const startPan = (event: ReactPointerEvent<HTMLDivElement>) => {
    // The middle button never draws, zoomed in or not.
    if (event.button === 1) {
      event.preventDefault();
      event.stopPropagation();
    }
    if (view.zoom <= 1) return false;
    if (event.button !== 1 && !(event.button === 0 && mode === "view")) return false;
    // The zoom badge is a button, and a captured pointer would swallow its click.
    if ((event.target as HTMLElement).closest("button")) return false;
    event.preventDefault();
    event.stopPropagation();
    event.currentTarget.setPointerCapture(event.pointerId);
    pan.current = {
      pointer: event.pointerId,
      fromX: event.clientX,
      fromY: event.clientY,
      x: view.x,
      y: view.y,
    };
    return true;
  };

  /** The watermark the finished picture will carry — see `ShotEdit.underRect`. */
  const under = edit?.underRect && edit.underPath && inTauri ? edit.underRect : null;
  /** The frame the mark lands in, in the coordinates of the stage's picture. */
  const finished: Rect | null = !under
    ? null
    : mode === "crop"
      ? (sel && sel.width >= 1 && sel.height >= 1 ? sel : null) ??
        edit?.crop ?? { x: 0, y: 0, ...full }
      : mode === "draw"
        ? { x: 0, y: 0, width: ground.width, height: ground.height }
        : null;
  const mark = finished && markRect(finished.width, finished.height);

  const edited = Boolean(edit?.crop) || shapes.length > 0;

  /**
   * A preset both starts the crop and shapes it.
   *
   * From standing still that means one click for the whole job: the selection
   * begins as whatever is cropped right now — or the whole picture — and the
   * ratio trims it to shape around its centre.
   */
  const pickPreset = (preset: string) => {
    const base: Rect =
      (mode === "crop" ? sel : null) ?? edit?.crop ?? { x: 0, y: 0, ...full };
    const wanted = ratioOf(preset, full.width, full.height);
    setRatio(preset);
    setSel(wanted ? fitRatio(base, wanted, full.width, full.height) : base);
    setMode("crop");
    setSelected(null);
  };

  /** Back to plain looking. Unsaved marks go, saved ones stay saved. */
  const leaveEditing = () => {
    setMode("view");
    setSel(null);
    setSelected(null);
    if (edit) resetShapes(readMarks(edit));
    setUnsaved(false);
    setAskingDiscard(false);
  };

  /**
   * Out of the crop and nothing else.
   *
   * "Cancel" there used to be `leaveEditing`, which also put the marks back to
   * their saved state — draw a dozen, try a crop, cancel it, and all of them were
   * gone without a question. Unsaved marks now wait in the drawing they came from.
   */
  const leaveCrop = () => {
    setSel(null);
    setAskingDiscard(false);
    setMode(unsaved ? "draw" : "view");
  };

  /**
   * The same, but for the ways out that were not asked for in words.
   *
   * "Discard" says what it does and needs no question. Escape does not: in the
   * crop it costs a rectangle, among the marks it costs every one of them.
   */
  const tryLeaveEditing = () => {
    if (unsaved) setAskingDiscard(true);
    else leaveEditing();
  };

  /**
   * The ✕ in the header. It closed straight away, and unsaved marks went with
   * it without the question Escape asks. While a save runs it waits: the save
   * writes into the file the gallery moves away on close.
   */
  const requestClose = () => {
    if (busy) return;
    if (editing && unsaved) setAskingDiscard(true);
    else close();
  };

  const pickTool = (next: Tool) => {
    setTool(next);
    setMode("draw");
    setSel(null);
    // A drawing tool means: the next thing is new. Keeping the old selection
    // would leave its handles lying over the picture you are drawing on.
    if (next !== "select") setSelected(null);
  };

  /**
   * Write the picture: original, then marks, then crop.
   *
   * Both halves of the editor come through here, and that is the point — the
   * core rebuilds from the untouched picture every time, so the crop can go
   * without taking the marks with it and the other way round.
   *
   * The marks travel as layers rendered at the **original's** size: they are
   * kept in its coordinates, so a changed crop leaves them where they were.
   */
  const write = async (crop: Rect | null, marks: Shape[]): Promise<boolean> => {
    // Without the stored edit the origin and the edges are guesses.
    if (inTauri && !edit) return false;
    const savedId = clip.id;
    setBusy(true);
    setWriteFailed(false);
    try {
      // From the ground they were drawn on into the original's coordinates.
      const placed = shift(marks, origin.x, origin.y);
      const steps = await Promise.all(
        toSteps(placed).map(async (step) =>
          step.kind === "blur"
            ? step
            : {
                kind: "layer" as const,
                png: await layerBytes(step.shapes, full.width, full.height),
              },
        ),
      );
      await writeScreenshot(
        clip.id,
        crop && {
          x: Math.round(crop.x),
          y: Math.round(crop.y),
          width: Math.round(crop.width),
          height: Math.round(crop.height),
        },
        steps,
        placed.length ? JSON.stringify(placed) : "",
      );
      // Read back rather than guessed: the crop may have moved the marks into
      // another frame of reference, and the core is the one that knows.
      const loaded = await api.screenshotEdit(clip.id);
      // Another picture by now: its own load has run, this one's marks are
      // not for it.
      if (shownId.current !== savedId) return false;
      setEdit(loaded);
      resetShapes(readMarks(loaded));
      setUnsaved(false);
      setSelected(null);
      setSel(null);
      setMode("view");
      return true;
    } catch {
      // The notice is already in the store.
      setWriteFailed(true);
      return false;
    } finally {
      setBusy(false);
    }
  };

  /**
   * The picture onto the clipboard — as it is, or under Discord's limit as a
   * file. Marks not saved yet are saved first: what goes out is the file, and a
   * copy without the marks just drawn would be the wrong picture.
   */
  const share = async (how: "copy" | "discord") => {
    if (!inTauri || busy || sharing !== null || mode === "crop") return;
    const id = clip.id;
    setSharing(how);
    try {
      if (mode === "draw" && unsaved && !(await write(edit?.crop ?? null, shapes))) return;
      if (how === "copy") {
        await api.copyClipImage(id);
        toast("ok", "Picture copied");
      } else {
        await api.exportShotForDiscord(id, discordTarget());
        toast("ok", "Copied · Ctrl+V in Discord");
      }
    } catch (err) {
      toast("error", String(err));
    } finally {
      setSharing(null);
    }
  };

  /**
   * What the options below act on: the selected mark if there is one, otherwise
   * what the next mark will be. One panel for both — a separate "properties"
   * pane would say the same things twice.
   */
  const chosen = shapes.find((shape) => shape.id === selected) ?? null;
  const active: Tool = chosen?.tool ?? tool;
  /**
   * Is there anything for the controls below to act on?
   *
   * `active` is the chosen mark's tool, and a mark is never a "select" — so
   * `active === "select"` means exactly: the Select tool, with nothing picked.
   * The controls were shown all the same and wrote into `styles.select`, an
   * entry that only exists to keep the index complete and that no mark ever
   * reads. Every adjustment made there went nowhere.
   */
  const styling = active !== "select";
  const style: Style = chosen
    ? {
        color: chosen.color,
        altColor:
          chosen.altColor ??
          (chosen.tool === "text" ? rimColor(chosen.color) : chosen.color),
        size: chosen.size,
        fill: chosen.fill ?? false,
        outline: chosen.outline !== false,
        round: chosen.round ?? false,
      }
    : (styles[tool] ?? defaultStyles(full.width).arrow);

  const restyle = (patch: Partial<Style>) => {
    if (chosen) {
      editShapes(
        (drawn) =>
          drawn.map((shape) => (shape.id === chosen.id ? { ...shape, ...patch } : shape)),
        // The slider writes on every notch; one pull is one step to undo.
        `style-${chosen.id}-${Object.keys(patch).join()}`,
      );
      return;
    }
    setStyles((all) => ({ ...all, [tool]: { ...style, ...patch } }));
  };

  const sizeRange = range(active, full.width);

  /** The editor is open — the picture underneath must not change now. */
  const editing = mode !== "view";

  // The same as the ✕: wait for a save, ask about unsaved marks, or go.
  outside.current = (go) => {
    away.current = go;
    if (busy) {
      awayAfterSave.current = true;
    } else if (editing && unsaved) {
      // The question stands among the marks, not in the crop.
      if (mode === "crop") {
        setSel(null);
        setMode("draw");
      }
      setAskingDiscard(true);
    } else answerAway(true);
  };
  /** The stored edit is in — before that, tools would draw on the wrong ground. */
  const ready = !inTauri || edit !== null;

  keyActions.current = {
    // The same as the tool buttons' own condition.
    canDraw: inTauri && !broken && ready,
    pick: pickTool,
    save: () => {
      if (!busy && shapes.length > 0) void write(edit?.crop ?? null, shapes);
    },
    copy: () => void share("copy"),
  };

  const dropSelected = () => {
    if (selected === null) return;
    editShapes((drawn) => drawn.filter((shape) => shape.id !== selected));
    setSelected(null);
  };

  const whole =
    !sel ||
    (sel.x === 0 &&
      sel.y === 0 &&
      Math.round(sel.width) >= full.width &&
      Math.round(sel.height) >= full.height);

  // Hung under <body> for the same reason as the player — see the note there.
  return createPortal(
    <div
      data-fullview
      className={cn(
        "fixed inset-0 z-50 bg-black/80 backdrop-blur-xl",
        leaving ? "cb-backdrop-out" : "cb-backdrop-in",
      )}
      onClick={mode === "view" ? close : undefined}
    >
      <div
        className={cn(
          "flex h-full flex-col",
          leaving ? (shrinking ? "cb-chrome-out" : "cb-player-out") : "cb-player-in",
        )}
      >
        {/* Moves the window, as the player's bar does — see there. */}
        <header
          data-tauri-drag-region
          className="flex shrink-0 items-center justify-between gap-6 px-8 pt-12 pb-4"
        >
          <div
            data-tauri-drag-region
            className="flex min-w-0 items-center gap-2"
            onClick={(event) => event.stopPropagation()}
          >
            <p className="truncate text-xs text-ink-muted">
              {clip.game ?? "Unknown game"} · {formatAgo(clip.createdAt)} ·{" "}
              {formatSize(clip.sizeBytes)}
            </p>
            <Pill className="bg-white/10">
              {clip.width} × {clip.height}
            </Pill>
            {edited && (
              <Pill
                className="bg-white/10 text-ink-muted"
                title="Edited — the untouched picture sits beside it"
              >
                Edited
              </Pill>
            )}
          </div>
          <div className="flex shrink-0 items-center gap-3">
            <ReactionBar clip={clip} />
            <ReactionsPill clip={clip} className="bg-elevated" />
            <ShareMenuButton clip={clip} disabled={busy || mode !== "view"} />
            <button
              aria-label="Close viewer"
              onClick={requestClose}
              disabled={busy}
              className="grid h-9 w-9 shrink-0 place-items-center rounded-pill border border-line
                text-ink-muted transition-colors hover:bg-elevated hover:text-ink"
            >
              <svg viewBox="0 0 14 14" className="h-3.5 w-3.5" stroke="currentColor" strokeWidth="1.4">
                <path d="M3.5 3.5l7 7M10.5 3.5l-7 7" />
              </svg>
            </button>
          </div>
        </header>

        <div
          className="flex min-h-0 flex-1 gap-4 px-8"
          onClick={(event) => event.stopPropagation()}
        >
          <div
            ref={frame}
            onContextMenu={(event) =>
              mode === "view" &&
              clipMenu(event, clip, { onDelete: () => setAskingDelete(true) })
            }
            onWheel={(event) => {
              if (event.deltaY === 0) return;
              // Windows can be set to scroll by lines or a whole page per notch;
              // in pixels it would then barely move.
              const pixels =
                event.deltaY *
                (event.deltaMode === 1 ? 40 : event.deltaMode === 2 ? stageSize?.height ?? 800 : 1);
              zoomAt(event.clientX, event.clientY, Math.pow(1.0015, -pixels));
            }}
            // Before the layers hear of it: a middle-button drag pans whatever
            // tool is picked, and must not start a mark or a crop.
            onPointerDownCapture={startPan}
            onPointerMove={(event) => {
              const drag = pan.current;
              if (!drag || drag.pointer !== event.pointerId || !stageSize) return;
              // Let go somewhere the stage never heard of it (Alt+Tab mid-drag).
              if (event.buttons === 0) {
                pan.current = null;
                return;
              }
              setView((was) =>
                clampView(stageSize, ground.width, ground.height, {
                  zoom: was.zoom,
                  x: drag.x + event.clientX - drag.fromX,
                  y: drag.y + event.clientY - drag.fromY,
                }),
              );
            }}
            onPointerUp={(event) => {
              if (pan.current?.pointer === event.pointerId) pan.current = null;
            }}
            onPointerCancel={() => (pan.current = null)}
            onLostPointerCapture={() => (pan.current = null)}
            // Zoomed in, typing at the edge makes Chromium scroll the stage to
            // the caret. Nothing here reckons with a scrolled stage — the
            // picture moves by the view alone.
            onScroll={(event) => {
              event.currentTarget.scrollTop = 0;
              event.currentTarget.scrollLeft = 0;
            }}
            // The middle button would otherwise start the browser's autoscroll.
            onMouseDown={(event) => event.button === 1 && event.preventDefault()}
            onDoubleClick={(event) => {
              if (mode !== "view") return;
              // The badge's reset took the first click; the badge is gone, and
              // the double-click lands here. It meant "whole picture", not
              // "zoom in again".
              if (performance.now() - badgeReset.current < 600) return;
              if (view.zoom > 1) setView(WHOLE);
              else zoomAt(event.clientX, event.clientY, 2.5);
            }}
            className={cn(
              "relative min-h-0 min-w-0 flex-1 overflow-hidden rounded-card bg-black",
              mode === "view" && view.zoom > 1 && "cursor-grab active:cursor-grabbing",
            )}
          >
            {broken || !source ? (
              <div className="grid h-full place-items-center px-8 text-center">
                <div>
                  <p className="text-sm font-medium">File not found</p>
                  <p className="mx-auto mt-2 max-w-md text-xs text-ink-muted">
                    {inTauri
                      ? `The file at ${ground.src} cannot be opened — it was probably moved or deleted outside of ClippiBoy.`
                      : "There are no real screenshots in browser mode."}
                  </p>
                </div>
              </div>
            ) : (
              <PictureViewContext.Provider value={view}>
                <img
                  src={source}
                  alt={clip.title ?? "Screenshot"}
                  onError={() => setBroken(true)}
                  draggable={false}
                  className={cn(
                    "bg-black object-contain select-none",
                    box ? "absolute max-w-none" : "h-full w-full",
                  )}
                  style={
                    box
                      ? { left: box.left, top: box.top, width: box.width, height: box.height }
                      : undefined
                  }
                />
                {/* The grounds carry the old mark; this lays bare what was
                    under it, so a stroke over the corner looks as it will. In
                    the cropped ground it is already bare, and the piece merely
                    lands on the same pixels again. */}
                {/* Inside the picture's box: cropped, the piece may lie partly
                    or wholly outside it, and must not float in the black. */}
                {under && box && mode !== "view" && (
                  <div
                    className="pointer-events-none absolute overflow-hidden"
                    style={{ left: box.left, top: box.top, width: box.width, height: box.height }}
                  >
                    <img
                      src={fileUrl(edit!.underPath!)}
                      alt=""
                      draggable={false}
                      className="absolute max-w-none select-none"
                      style={{
                        left: (under.x - (mode === "draw" ? origin.x : 0)) * box.scale,
                        top: (under.y - (mode === "draw" ? origin.y : 0)) * box.scale,
                        width: under.width * box.scale,
                        height: under.height * box.scale,
                      }}
                    />
                  </div>
                )}
                {mode === "draw" && (
                  // Inert while saving: marks drawn now were thrown away when
                  // the save put back what it had written.
                  <div className={cn("contents", busy && "pointer-events-none")}>
                  <AnnotateLayer
                    stage={frame}
                    width={ground.width}
                    height={ground.height}
                    tool={tool}
                    style={style}
                    shapes={shapes}
                    onShapes={editShapes}
                    selected={selected}
                    onSelect={setSelected}
                  />
                  </div>
                )}
                {mode === "crop" && (
                  <RectLayer
                    stage={frame}
                    width={full.width}
                    height={full.height}
                    ratio={ratioOf(ratio, full.width, full.height)}
                    rect={sel}
                    onRect={setSel}
                    onRelease={(rect) => {
                      // A click without a drag means "start over", not a
                      // rectangle of nothing. Starting over keeps the chosen
                      // ratio: dropping back to the picture's own edges left
                      // the 16:9 button lit over a selection that was not
                      // 16:9, and the Crop button greyed out because the whole
                      // picture counts as no crop.
                      if (rect && (rect.width < MIN_EDGE || rect.height < MIN_EDGE)) {
                        const whole = { x: 0, y: 0, width: full.width, height: full.height };
                        const fixed = ratioOf(ratio, full.width, full.height);
                        setSel(fixed ? fitRatio(whole, fixed, full.width, full.height) : whole);
                      }
                    }}
                  />
                )}
                {/* Over everything, as it will lie over everything: no mark
                    and no crop takes it off the finished picture. */}
                {finished && mark && box && (
                  <img
                    src={WATERMARK_SRC}
                    alt=""
                    draggable={false}
                    title="The watermark stays on the picture"
                    className="pointer-events-none absolute max-w-none select-none"
                    style={{
                      left: box.left + (finished.x + mark.x) * box.scale,
                      top: box.top + (finished.y + mark.y) * box.scale,
                      width: mark.width * box.scale,
                      height: mark.height * box.scale,
                      opacity: WATERMARK_OPACITY,
                    }}
                  />
                )}
                {view.zoom > 1.01 && (
                  <button
                    onClick={() => {
                      badgeReset.current = performance.now();
                      setView(WHOLE);
                    }}
                    title="Back to the whole picture"
                    className="absolute right-3 bottom-3 rounded-pill bg-black/60 px-2.5 py-1
                      font-mono text-xs text-ink tabular-nums backdrop-blur transition-colors
                      hover:bg-black/80"
                  >
                    {Math.round(view.zoom * 100)} %
                  </button>
                )}
              </PictureViewContext.Provider>
            )}
            <BusyCover
              key={clip.id}
              busy={busy}
              failed={writeFailed}
              delay={250}
              label="Saving"
              className="absolute inset-0 bg-black/45"
            />
          </div>

          <aside
            className="flex w-[380px] shrink-0 flex-col gap-6 overflow-y-auto rounded-card
              border border-line bg-surface/80 p-5 backdrop-blur-xl"
          >
            <ClipMeta clip={clip} />

            <Disclosure
              title="Annotate"
              open={open.annotate}
              onToggle={() => setOpen((was) => ({ ...was, annotate: !was.annotate }))}
              badge={shapes.length > 0 ? String(shapes.length) : undefined}
            >
              {loadError && (
                <p className="mb-2 text-xs text-warn">
                  This picture's edits could not be read, so it cannot be edited right now:{" "}
                  {loadError}
                </p>
              )}
              <div className="grid grid-cols-4 gap-1.5">
                {TOOLS.map(([key, label]) => (
                  <PanelButton
                    key={key}
                    title={`${label} (${keyOf(key)})`}
                    active={mode === "draw" && tool === key}
                    disabled={!inTauri || broken || !ready}
                    onClick={() => pickTool(key)}
                  >
                    {label}
                  </PanelButton>
                ))}
              </div>

              {/* Only what this tool actually has. A colour for the blur or a
                  fill for an arrow would be a control that does nothing. */}
              {styling && hasColor(active) && (
                <div className="space-y-1.5">
                  <span className="text-xs text-ink-faint">
                    {active === "text" ? "Text" : "Colour"}
                  </span>
                  <ColorPicker
                    value={style.color}
                    swatches={COLORS}
                    onChange={(color) => restyle({ color })}
                  />
                </div>
              )}

              {styling && hasAltColor(active, style) && (
                <div className="space-y-1.5">
                  <span className="text-xs text-ink-faint">
                    {active === "text" ? "Rim" : "Border"}
                  </span>
                  <ColorPicker
                    value={style.altColor}
                    swatches={COLORS}
                    onChange={(altColor) => restyle({ altColor })}
                  />
                </div>
              )}

              {styling ? (
                <div className="flex items-center gap-2">
                  <span className="w-16 shrink-0 text-xs text-ink-faint">
                    {sizeLabel(active)}
                  </span>
                  <Slider
                    label={sizeLabel(active)}
                    value={style.size}
                    min={sizeRange[0]}
                    max={sizeRange[1]}
                    onChange={(size) => restyle({ size })}
                  />
                  <span className="w-8 shrink-0 text-right text-xs text-ink-muted tabular-nums">
                    {Math.round(style.size)}
                  </span>
                </div>
              ) : (
                <p className="text-xs text-ink-faint">
                  Pick a mark on the picture — colour and size then belong to it.
                </p>
              )}

              {styling && hasLook(active) && (
                <div className="flex items-center gap-2">
                  <span className="w-16 shrink-0 text-xs text-ink-faint">Look</span>
                  <Segmented
                    value={lookOf(style)}
                    options={LOOKS.map(([label]) => ({ key: label, label }))}
                    onChange={(next) => {
                      const look = LOOKS.find(([label]) => label === next)?.[1];
                      if (look) restyle(look);
                    }}
                  />
                </div>
              )}

              {styling && hasShape(active) && (
                <div className="flex items-center gap-2">
                  <span className="w-16 shrink-0 text-xs text-ink-faint">Shape</span>
                  <Segmented
                    value={style.round ? "Ellipse" : "Rectangle"}
                    options={BLUR_SHAPES.map(([label]) => ({ key: label, label }))}
                    onChange={(next) =>
                      restyle({
                        round: BLUR_SHAPES.find(([label]) => label === next)?.[1] ?? false,
                      })
                    }
                  />
                </div>
              )}

              {chosen && (
                <div className="flex items-center gap-2">
                  <span className="text-xs text-ink-muted">
                    {TOOLS.find(([key]) => key === chosen.tool)?.[1]} selected
                  </span>
                  <Button
                    size="sm"
                    variant="ghost"
                    className="ml-auto"
                    onClick={dropSelected}
                  >
                    Remove
                  </Button>
                </div>
              )}

              {mode === "draw" && (
                <>
                  <div className="flex gap-2">
                    <Button
                      size="sm"
                      variant="primary"
                      disabled={busy || shapes.length === 0}
                      title="Save marks (Ctrl+S)"
                      onClick={() => write(edit?.crop ?? null, shapes)}
                    >
                      {busy ? "Saving …" : "Save marks"}
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      disabled={!history.current.canUndo}
                      title="Undo (Ctrl+Z)"
                      onClick={undo}
                    >
                      Undo
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      disabled={!history.current.canRedo}
                      title="Redo (Ctrl+Y)"
                      onClick={redo}
                    >
                      Redo
                    </Button>
                    {askingDiscard ? (
                      <ConfirmDelete
                        question="Discard unsaved marks?"
                        confirmLabel="Discard the marks"
                        confirmTitle="Throw them away"
                        cancelLabel="Keep drawing"
                        cancelTitle="Back to the marks — Escape does the same"
                        onConfirm={() => {
                          leaveEditing();
                          answerAway(true);
                        }}
                        onCancel={() => {
                          setAskingDiscard(false);
                          answerAway(false);
                        }}
                      />
                    ) : (
                      <Button size="sm" variant="ghost" onClick={leaveEditing}>
                        Discard
                      </Button>
                    )}
                  </div>
                  {/* Only the marks go — the crop is kept apart from them. */}
                  {edit?.marks &&
                    (askingRemoveAll ? (
                      <ConfirmDelete
                        question="Remove every mark from the picture?"
                        confirmLabel="Remove them"
                        confirmTitle="Saves the picture without its marks"
                        cancelLabel="Keep them"
                        cancelTitle="Leave the marks as they are"
                        onConfirm={() => {
                          setAskingRemoveAll(false);
                          void write(edit?.crop ?? null, []);
                        }}
                        onCancel={() => setAskingRemoveAll(false)}
                      />
                    ) : (
                      <Button
                        size="sm"
                        variant="ghost"
                        disabled={busy}
                        onClick={() => setAskingRemoveAll(true)}
                      >
                        Remove all marks
                      </Button>
                    ))}
                  <p className="text-xs text-ink-faint">
                    {tool === "blur"
                      ? "Drag over what should not be readable. What you see here is what lands in the file. For passwords and addresses, a filled box hides more than any blur."
                      : tool === "text"
                        ? "Click and write — at the size and in the colour it will have. Enter makes a line, Escape is done, an empty text removes it again."
                        : "A finished mark stays selected — drag it, or pull its corners. Select picks up an older one, double-click a text to rewrite it. Nothing is written until you save."}
                  </p>
                </>
              )}
            </Disclosure>

            <Disclosure
              title="Crop"
              open={open.crop}
              onToggle={() => setOpen((was) => ({ ...was, crop: !was.crop }))}
            >
              {/* The presets are the way in: clicking one starts the crop with
                  that shape, rather than a button that only unlocks another
                  button. */}
              <div className="grid grid-cols-3 gap-1.5">
                {PRESETS.map((preset) => (
                  <PanelButton
                    key={preset}
                    active={mode === "crop" && ratio === preset}
                    disabled={!inTauri || broken || !ready}
                    onClick={() => pickPreset(preset)}
                  >
                    {preset}
                  </PanelButton>
                ))}
              </div>

              {mode === "crop" ? (
                <>
                  <p className="text-xs text-ink-muted tabular-nums">
                    {sel
                      ? `${Math.round(sel.width)} × ${Math.round(sel.height)} px`
                      : "Nothing selected"}
                    {sel && whole && " · the whole picture"}
                  </p>
                  <div className="flex gap-2">
                    <Button
                      size="sm"
                      variant="primary"
                      disabled={busy || whole}
                      onClick={() => sel && write(sel, shapes)}
                    >
                      {busy ? "Cropping …" : "Crop"}
                    </Button>
                    <Button size="sm" variant="ghost" onClick={leaveCrop}>
                      Cancel
                    </Button>
                  </div>
                  <p className="text-xs text-ink-faint">
                    Drag on the picture to select, drag inside it to move it.
                    Escape leaves the crop.
                  </p>
                </>
              ) : edit?.crop ? (
                <>
                  <p className="text-xs text-ink-muted tabular-nums">
                    Cropped to {edit.crop.width} × {edit.crop.height} px
                  </p>
                  {/* Only the crop goes — the marks are kept apart from it and
                      are drawn again onto the whole picture. */}
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={busy}
                    onClick={() => write(null, shapes)}
                  >
                    {busy ? "Restoring …" : "Undo crop"}
                  </Button>
                </>
              ) : (
                <p className="text-xs text-ink-faint">
                  The untouched picture is kept beside it, so a crop can be
                  taken back at any time — the marks stay where they are.
                </p>
              )}
            </Disclosure>
          </aside>
        </div>

        <footer
          className="flex shrink-0 items-center gap-2 px-8 pt-4 pb-6"
          onClick={(event) => event.stopPropagation()}
        >
          {/* The file only moves into the favorites folder once the viewer is
              closed — the gallery takes care of that. */}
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
          <Button
            size="sm"
            variant="secondary"
            disabled={!inTauri || broken || busy || sharing !== null || mode === "crop"}
            title={editing && unsaved ? "Saves the marks, then copies (Ctrl+C)" : "Copy (Ctrl+C)"}
            onClick={() => void share("copy")}
          >
            {sharing === "copy" ? "Copying …" : "Copy"}
          </Button>
          <Button
            size="sm"
            variant="secondary"
            disabled={!inTauri || broken || busy || sharing !== null || mode === "crop"}
            title={`Under ${discordLimitMb} MB, as a file to paste`}
            onClick={() => void share("discord")}
          >
            {sharing === "discord" ? "Copying …" : "Copy for Discord"}
          </Button>
          {askingDelete ? (
            <ConfirmDelete
              question="Delete screenshot?"
              onConfirm={removeClip}
              onCancel={() => setAskingDelete(false)}
            />
          ) : (
            <Button
              size="sm"
              variant="danger"
              icon={<IconTrash className="h-4 w-4" />}
              disabled={busy}
              onClick={() => setAskingDelete(true)}
            >
              Delete
            </Button>
          )}

          <span className="ml-auto text-xs text-ink-faint">
            {editing
              ? "Save or discard first · wheel to zoom, middle button to move"
              : "←/→ next picture · wheel to zoom"}
          </span>

          {/*
            Disabled while the editor is open, exactly as the arrow keys are.
            They ask `mode === "view"` and always have; these two did not, and a
            click on › changed the picture, on which the effect below empties the
            marks — a dozen of them gone without a question and with nothing to
            undo it with.
          */}
          <div className="flex items-center gap-1">
            <Step
              label="Previous"
              disabled={editing || busy || index === 0}
              onClick={() => step(-1)}
            >
              ‹
            </Step>
            <span className="w-16 text-center text-xs text-ink-muted tabular-nums">
              {index + 1} / {clips.length}
            </span>
            <Step
              label="Next"
              disabled={editing || busy || index >= clips.length - 1}
              onClick={() => step(1)}
            >
              ›
            </Step>
          </div>
        </footer>
      </div>
    </div>,
    document.body,
  );
}

/**
 * The saved marks, moved into the coordinates of the picture they are shown on.
 *
 * They are kept in the original's, so a changed crop leaves them where they
 * were — what shifts is only the frame they are looked at through.
 */
function readMarks(edit: ShotEdit): Shape[] {
  if (!edit.marks) return [];
  try {
    const marks = JSON.parse(edit.marks) as Shape[];
    return shift(marks, -(edit.crop?.x ?? 0), -(edit.crop?.y ?? 0));
  } catch {
    // A note we cannot read is not worth losing the picture over.
    return [];
  }
}

function shift(shapes: Shape[], dx: number, dy: number): Shape[] {
  if (dx === 0 && dy === 0) return shapes;
  return shapes.map((shape) => ({
    ...shape,
    x1: shape.x1 + dx,
    y1: shape.y1 + dy,
    x2: shape.x2 + dx,
    y2: shape.y2 + dy,
    points: shape.points?.map(([x, y]) => [x + dx, y + dy] as [number, number]),
  }));
}

/** What every tool starts out as on a picture of this width. */
function defaultStyles(width: number): Record<string, Style> {
  const entry = (tool: Tool): Style => ({
    color: COLORS[0],
    // Text starts with the rim that keeps it readable; a border starts as the
    // same ink as the fill, which is the shape you drew before there was a
    // choice at all.
    altColor: tool === "text" ? rimColor(COLORS[0]) : COLORS[0],
    size: range(tool, width)[2],
    fill: false,
    outline: true,
    round: false,
  });
  return {
    arrow: entry("arrow"),
    box: entry("box"),
    ellipse: entry("ellipse"),
    pen: entry("pen"),
    text: entry("text"),
    blur: entry("blur"),
    select: entry("arrow"),
  };
}

/**
 * A section of the side column that can be folded away.
 *
 * Two editors under one another are a lot at once, and most of the time you
 * only want one of them — so whichever you are not using gets out of the way.
 */
function Disclosure({
  title,
  badge,
  open,
  onToggle,
  children,
}: {
  title: string;
  badge?: string;
  open: boolean;
  onToggle: () => void;
  children: React.ReactNode;
}) {
  return (
    <section>
      <button
        type="button"
        aria-expanded={open}
        onClick={onToggle}
        className="flex w-full items-center gap-2 py-1 text-xs font-medium tracking-wide
          text-ink-faint uppercase transition-colors hover:text-ink-muted"
      >
        <svg
          viewBox="0 0 24 24"
          className={cn(
            "h-3.5 w-3.5 transition-transform duration-200 ease-[var(--ease-out-soft)]",
            open && "rotate-90",
          )}
          fill="none"
          stroke="currentColor"
          strokeWidth="2.4"
          strokeLinecap="round"
          strokeLinejoin="round"
        >
          <path d="M9 6l6 6-6 6" />
        </svg>
        {title}
        {badge && (
          <span className="rounded-pill bg-accent/25 px-2 py-0.5 text-xs text-accent-bright">
            {badge}
          </span>
        )}
      </button>
      {open && <div className="mt-3 space-y-3">{children}</div>}
    </section>
  );
}

/** A small pressable in the side column — presets, tools, sizes. */
function PanelButton({
  active,
  disabled,
  onClick,
  className,
  title,
  children,
}: {
  active: boolean;
  disabled?: boolean;
  title?: string;
  onClick: () => void;
  className?: string;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      aria-pressed={active}
      title={title}
      onClick={onClick}
      className={cn(
        "h-8 rounded-inner border text-[13px] font-medium tabular-nums",
        "transition-colors duration-150 ease-[var(--ease-out-soft)]",
        "disabled:pointer-events-none disabled:opacity-40",
        active
          ? "border-accent-bright bg-accent/20 text-ink"
          : "border-line bg-elevated text-ink-muted hover:border-line-strong hover:text-ink",
        className,
      )}
    >
      {children}
    </button>
  );
}

/**
 * A run of marks as PNG bytes.
 *
 * Rendered afresh rather than read off the preview: both go through the same
 * `paint`, so there is nothing that could drift apart, and the preview keeps
 * its canvases to itself.
 */
async function layerBytes(
  shapes: Shape[],
  width: number,
  height: number,
): Promise<number[]> {
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("The marks could not be turned into a picture.");
  paint(ctx, shapes);

  const blob = await new Promise<Blob | null>((resolve) =>
    canvas.toBlob(resolve, "image/png"),
  );
  if (!blob) throw new Error("The marks could not be turned into a picture.");
  return Array.from(new Uint8Array(await blob.arrayBuffer()));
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
