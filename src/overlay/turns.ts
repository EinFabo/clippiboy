import type { BannerEvent, OverlayBanner } from "@/lib/types";
import { inside, outside } from "./curves.ts";

/**
 * Who has the stage: which banner stands, what it goes on to, and from when.
 *
 * No drawing in here, and no clock — every step takes the time, so it can be
 * tested without either. All times are in ms on whatever clock the caller
 * keeps.
 */

/** Who draws it. Several events share one, and a banner that goes on to the
 *  next — "Saving clip…" to "Clip saved" — stays with the same. */
export type ActName =
  | "clip"
  | "shot"
  | "recording"
  | "bufferOn"
  | "bufferOff"
  | "bufferBack"
  | "screen"
  | "mouse"
  | "logo"
  | "warning"
  | "marker"
  | "friend";

const ACTS: Record<BannerEvent, ActName> = {
  clipSaving: "clip",
  clipSaved: "clip",
  clipFailed: "warning",
  clipFinishing: "clip",
  upkeepFinishing: "clip",
  momentMarked: "marker",
  markerFailed: "warning",
  shotTaking: "shot",
  shotSaved: "shot",
  shotFailed: "warning",
  recordingStarted: "recording",
  recordingSaving: "recording",
  // Alone it is a clip like any other.
  recordingSaved: "clip",
  recordingWontStart: "warning",
  recordingFailed: "warning",
  recordingBroke: "warning",
  recordingCutShort: "warning",
  bufferOn: "bufferOn",
  bufferOff: "bufferOff",
  bufferWontStart: "warning",
  bufferRestarted: "bufferBack",
  screenResized: "screen",
  screenMoved: "screen",
  bufferStopped: "warning",
  pictureFroze: "warning",
  audioMissing: "warning",
  audioMismatch: "warning",
  captureBroke: "warning",
  cameraStopped: "warning",
  encoderFailing: "warning",
  driveFilling: "warning",
  driveFull: "warning",
  settingsUnreadable: "warning",
  consoleBlocked: "screen",
  keepsRunning: "logo",
  hotkeysBlocked: "mouse",
  friendOnline: "friend",
  friendPlays: "friend",
  friendRequest: "friend",
  friendAccepted: "friend",
  friendsNow: "friend",
  clipOffered: "friend",
  clipArrived: "friend",
  clipDelivered: "friend",
  clipDeclined: "friend",
  clipUnanswered: "friend",
  clipUndelivered: "friend",
  clipExpired: "friend",
  clipReaction: "friend",
  clipBundle: "friend",
};

/** They stand until their result comes. */
const WORKING: BannerEvent[] = [
  "clipSaving",
  "clipFinishing",
  "upkeepFinishing",
  "shotTaking",
  "recordingSaving",
];

export const isWorking = (event: BannerEvent) => WORKING.includes(event);
export const actOf = (event: BannerEvent) => ACTS[event];
export const isHalf = (act: ActName) => act === "friend" || act === "marker";

/** One thing a banner says, and from when it is shown. */
export interface Step {
  banner: OverlayBanner;
  at: number;
}

/** One banner on the stage, with everything it has gone on to. */
export interface Turn {
  id: number;
  /** Two banners in a row on the same card have the same one. */
  card: number;
  act: ActName;
  steps: Step[];
  start: number;
  /** `swap`: the card stood already. `badge`: it opens out of the REC badge. */
  entry: "fresh" | "swap" | "badge";
  /** How the build-up runs, 1 being its normal time — see `inside`. */
  pace: number;
  /** The same for what a later step does. */
  stepPace: number;
  leave: number;
  gone: number;
  /** When it began to fold up into the REC badge, if it did. */
  fold: number | null;
  /** Reduced motion: everything stands at once. */
  still: boolean;
}

/** A banner another one has taken over from; its last picture fades. */
export interface Past {
  turn: Turn;
  cut: number;
  /** With its card, which the new one does not use. */
  whole: boolean;
  /** From when that card waits for the new one: the last time one took over. */
  held: number;
}

export interface Stage {
  /** Counts turns and cards. */
  ids: number;
  turn: Turn | null;
  past: Past[];
  badge: {
    on: boolean;
    since: number;
    /** It is there or gone at once: a card has become it, or it a card. */
    snap: boolean;
  };
  recording: boolean;
  /** The core has said the recording is over; the badge waits this long. */
  recordingOver: number | null;
  recBadge: boolean;
}

/** What is taken over fades in this time: its content, and its card if the new
 *  one has another. That one stays beneath until the new card is there — with
 *  both half gone the game would shine through between them. */
export const FADE_MS = { content: 100, holds: 140, card: 260 };
/** The next card, of another size, begins this much later. */
const CROSS_MS = 80;
/** The badge fades in and out in this time. */
export const BADGE_MS = 160;
/** A big card closes to the coin, or into the badge. */
export const FOLD_MS = 420;
/** Reduced motion: in and out. */
export const STILL_MS = 120;
/** The status with the end of a recording can be here before "Saving
 *  recording…", which opens out of the badge: it waits for it this long. */
const BADGE_WAITS_MS = 700;

/** The build-up of a banner on a card that stands already: the light goes
 *  round in 0.2 s, and the text can be read after 0.55. */
const SWAP_PACE = { big: 0.525, half: 0.7 };
/** With the 2 s standing time. */
const BRISK_PACE = 0.65;

/** How much of the badge is to be seen. */
export function badgeSeen({ on, since, snap }: Stage["badge"], now: number): number {
  const k = snap ? 1 : Math.min(1, Math.max(0, (now - since) / BADGE_MS));
  return on ? k : 1 - k;
}

/** The badge comes or goes, from however much of it is there. */
function turned(badge: Stage["badge"], on: boolean, now: number): Stage["badge"] {
  const seen = badgeSeen(badge, now);
  return { on, since: now - BADGE_MS * (on ? seen : 1 - seen), snap: false };
}

export const EMPTY: Stage = {
  ids: 0,
  turn: null,
  past: [],
  badge: { on: false, since: -1e9, snap: true },
  recording: false,
  recordingOver: null,
  recBadge: true,
};

const last = (turn: Turn) => turn.steps[turn.steps.length - 1].banner;

/** Whether its exit is the way into the badge — not once it has opened again. */
export const folding = (turn: Turn) => turn.fold !== null && last(turn).event === "recordingStarted";

/** How long the exit of a turn takes. */
function exitMs(turn: Turn): number {
  if (turn.still) return STILL_MS;
  // A warning does not take its leave with a show.
  if (turn.act === "warning" || turn.act === "marker" || actOf(last(turn).event) === "warning") return 240;
  if (turn.act === "logo") return 480;
  return turn.act === "friend" ? 360 : FOLD_MS;
}

/** The time inside a turn, in seconds. */
export const timeIn = (turn: Turn, now: number) => inside((now - turn.start) / 1000, turn.pace);
/** The time since a later step of it, in seconds; negative before. */
export const timeSince = (turn: Turn, at: number, now: number) => {
  const elapsed = (now - at) / 1000;
  return elapsed < 0 ? elapsed : inside(elapsed, turn.stepPace);
};

/**
 * From when `next` is shown in the turn that stands, or `null` when the two
 * have nothing to do with each other.
 *
 * What stands is given the time to become readable first — words that change
 * while they are still coming out only flicker. A failure waits for nothing.
 */
function goesOn(turn: Turn, next: BannerEvent, now: number): number | null {
  if (turn.still) return null;
  const from = last(turn).event;
  const t = timeIn(turn, now);
  const at = (inner: number) => turn.start + 1000 * outside(inner, turn.pace);
  const said = turn.steps[turn.steps.length - 1].at;
  const since = (seconds: number) => said + 1000 * seconds * turn.stepPace;
  const leaving = now >= turn.leave;
  const first = turn.steps.length === 1;

  if (from === "recordingStarted" && next === "recordingSaving") {
    // Half folded into the badge it simply opens again.
    if (leaving) return folding(turn) ? now : null;
    return Math.max(now, at(1.1));
  }
  if (leaving) return null;
  if (turn.act === "clip" && isWorking(from)) {
    if (next === "clipFailed") return t >= 0.86 && now >= said ? now : null;
    if ((next === "clipSaved" || next === "clipFinishing") && from !== next) {
      if (!first) return Math.max(now, since(0.5));
      // Nothing has been said yet, so it never is.
      return t < 0.6 ? turn.start : Math.max(now, at(1.1));
    }
  }
  if (from === "shotTaking" && next === "shotSaved") {
    // Nothing has been said yet, so it never is; the finder still has to stand.
    return t < 0.95 ? turn.start : Math.max(now, at(1.45));
  }
  if (from === "recordingSaving") {
    const alone = first && turn.entry !== "badge";
    if (next === "recordingSaved") return Math.max(now, alone ? at(1.3) : since(0.9));
    if (next === "recordingFailed") {
      return now >= (alone ? at(1) : since(0.5)) ? now : null;
    }
  }
  return null;
}

/** Everything that has come due until `now`. */
export function settle(stage: Stage, now: number): Stage {
  let { turn, badge, recording, recordingOver } = stage;
  const past = stage.past.filter((one) => now < (one.whole ? one.held + FADE_MS.card : one.cut + FADE_MS.content));
  if (recordingOver !== null && now >= recordingOver) {
    recording = false;
    recordingOver = null;
  }
  const badged = recording && stage.recBadge;
  if (turn && now >= turn.leave && turn.gone === Infinity) {
    const folds = badged && !turn.still && last(turn).event === "recordingStarted";
    turn = { ...turn, fold: folds ? turn.leave : turn.fold, gone: turn.leave + exitMs(turn) };
  }
  let folded = false;
  if (turn && now >= turn.gone) {
    folded = folding(turn);
    turn = null;
  }
  const on = badged && turn === null;
  if (on !== badge.on) badge = folded ? { on, since: now, snap: true } : turned(badge, on, now);
  const same =
    turn === stage.turn &&
    badge === stage.badge &&
    recording === stage.recording &&
    past.length === stage.past.length;
  return same ? stage : { ...stage, turn, past, badge, recording, recordingOver };
}

/** When something comes due next, if nothing else happens. */
export function due(stage: Stage): number {
  const { turn, past, recordingOver } = stage;
  return Math.min(
    turn ? (turn.gone === Infinity ? turn.leave : turn.gone) : Infinity,
    ...past.map((one) => (one.whole ? one.held + FADE_MS.card : one.cut + FADE_MS.content)),
    recordingOver ?? Infinity,
  );
}

/** A banner comes in. `drawn`: whether what stands has been on the screen yet —
 *  two can arrive between one picture and the next. */
export function take(before: Stage, banner: OverlayBanner, now: number, still = false, drawn = true): Stage {
  const stage = settle(before, now);
  const standing = stage.turn;
  const leave = now + banner.durationMs;

  if (standing && now < standing.leave && isWorking(banner.event) && last(standing).event === banner.event) {
    // The same once more: what stands says it already.
    return { ...stage, turn: { ...standing, leave } };
  }
  const at = standing ? goesOn(standing, banner.event, now) : null;
  if (standing && at !== null) {
    const steps = standing.steps.filter((step) => step.at <= now && step.at < at);
    return {
      ...stage,
      turn: { ...standing, steps: [...steps, { banner, at }], leave, gone: Infinity },
    };
  }

  const act = ACTS[banner.event];
  const half = isHalf(act);
  // One that has not begun yet was never seen: what it took over from is.
  const unseen = standing !== null && (standing.start > now || !drawn);
  const past: Past[] = stage.past.map((one) => ({ ...one, held: now }));
  // And neither card nor badge has become it.
  if (unseen && past.at(-1)?.turn.card === standing.card) past.at(-1)!.whole = true;
  const badge = unseen && standing.entry === "badge" ? { ...stage.badge, on: true } : stage.badge;
  if (standing && !unseen) past.push({ turn: standing, cut: now, whole: true, held: now });
  const shown = past.at(-1);
  const same =
    shown !== undefined &&
    standing !== null &&
    shown.whole &&
    isHalf(shown.turn.act) === half &&
    (!half || last(shown.turn).corner === banner.corner);
  if (same) shown.whole = false;
  const opens =
    !standing && badgeSeen(badge, now) === 1 && badge.on && banner.event === "recordingSaving" && !still;
  const brisk = banner.brisk && !half && act !== "warning" ? BRISK_PACE : 1;
  const swap = same && act !== "warning" ? (half ? SWAP_PACE.half : SWAP_PACE.big) : 1;
  const ids = stage.ids + 1;
  const crosses = standing !== null && !same && act !== "warning" && !still;
  const start = !crosses ? now : unseen ? Math.max(now, standing.start) : now + CROSS_MS;
  const turn: Turn = {
    id: ids,
    card: same ? shown.turn.card : ids,
    act,
    steps: [{ banner, at: start }],
    start,
    entry: opens ? "badge" : same ? "swap" : "fresh",
    pace: still ? 1 : Math.min(brisk, swap),
    stepPace: still ? 1 : brisk,
    leave,
    gone: Infinity,
    fold: null,
    still,
  };
  return {
    ...stage,
    ids,
    turn,
    past,
    badge: !badge.on ? badge : opens ? { on: false, since: now, snap: true } : turned(badge, false, now),
  };
}

/** The core says that what is under way will show no result. */
export function finish(before: Stage, now: number): Stage {
  const stage = settle(before, now);
  const { turn } = stage;
  if (!turn || now >= turn.leave || !isWorking(last(turn).event)) return stage;
  return settle({ ...stage, turn: { ...turn, leave: now } }, now);
}

/** Whether a recording runs, as the status says it once a second. */
export function record(before: Stage, running: boolean, now: number): Stage {
  if (running) {
    return before.recording && before.recordingOver === null
      ? before
      : settle({ ...before, recording: true, recordingOver: null }, now);
  }
  if (!before.recording || before.recordingOver !== null) return before;
  return { ...before, recordingOver: now + BADGE_WAITS_MS };
}

/** The badge's switch in the settings. */
export function wantBadge(before: Stage, recBadge: boolean, now: number): Stage {
  return before.recBadge === recBadge ? before : settle({ ...before, recBadge }, now);
}
