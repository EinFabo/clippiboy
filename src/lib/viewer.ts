// Key rules shared by the menu and the viewers. Pure, so they can be tested.

/** Whether an open menu consumes this key. Enter counts only with an entry picked. */
export function menuOwns(key: string, active: number): boolean {
  if (key === "Escape" || key === "ArrowUp" || key === "ArrowDown") return true;
  return key === "Enter" && active >= 0;
}

/** Whether the target takes typed text. Sliders do not: they keep the focus after a drag. */
export function typesText(target: { tagName?: string; type?: string } | null): boolean {
  if (!target) return false;
  if (target.tagName === "TEXTAREA") return true;
  return target.tagName === "INPUT" && target.type !== "range";
}

/** The keys a focused slider moves itself with. */
const SLIDER_KEYS = new Set(["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"]);

/**
 * Whether a focused slider keeps this key. Sliders are not text, so the
 * shortcuts reach them — but the arrows move a gain or the volume, and taken
 * for seeking they left a slider nobody could move by keyboard.
 */
export function sliderOwns(target: { tagName?: string; type?: string } | null, key: string): boolean {
  return target?.tagName === "INPUT" && target.type === "range" && SLIDER_KEYS.has(key);
}

/** What closing the player does: wait for a running write, ask about unapplied edits, or go. */
export function leaving(writing: boolean, dirty: boolean): "wait" | "ask" | "go" {
  if (writing) return "wait";
  return dirty ? "ask" : "go";
}

/**
 * What sharing from the player does first: wait while a write runs (the file
 * is being replaced; the share follows it), go with a file that holds what is
 * set, save what is not applied yet — or ask first, for a cut that is final.
 */
export function beforeSharing(writing: boolean, unapplied: boolean, finalCut: boolean): "wait" | "go" | "save" | "ask" {
  if (writing) return "wait";
  if (!unapplied) return "go";
  return finalCut ? "ask" : "save";
}

/** Where a jump to `seconds` lands inside a file of `duration` — `null` while
 *  the length is not known yet (NaN before the metadata). */
export function seekTarget(seconds: number, duration: number): number | null {
  if (!Number.isFinite(seconds) || Number.isNaN(duration)) return null;
  return Math.min(Math.max(seconds, 0), duration);
}

/** One frame at 30 fps. Enough to set a mark cleanly. */
export const FRAME = 1 / 30;

/** What a key does in a player — the app's and the console's alike. */
export type PlayerKey =
  | { kind: "toggle" }
  /** Seconds either way. */
  | { kind: "seek"; by: number }
  /** One frame either way (`FRAME`). */
  | { kind: "frame"; by: 1 | -1 }
  /** The start or end of what plays: the trim in the app, the file in the console. */
  | { kind: "seekTo"; to: "start" | "end" }
  | { kind: "volume"; by: number }
  | { kind: "mute" };

const PLAYER_KEYS: Record<string, (shift: boolean) => PlayerKey> = {
  " ": () => ({ kind: "toggle" }),
  k: () => ({ kind: "toggle" }),
  // Smaller steps with shift — 5 s regularly jumps past the spot you are
  // looking for.
  ArrowRight: (shift) => ({ kind: "seek", by: shift ? 1 : 5 }),
  ArrowLeft: (shift) => ({ kind: "seek", by: shift ? -1 : -5 }),
  // As on YouTube: ten seconds either way.
  j: () => ({ kind: "seek", by: -10 }),
  l: () => ({ kind: "seek", by: 10 }),
  // Single frames, to set start and end precisely.
  ".": () => ({ kind: "frame", by: 1 }),
  ",": () => ({ kind: "frame", by: -1 }),
  Home: () => ({ kind: "seekTo", to: "start" }),
  End: () => ({ kind: "seekTo", to: "end" }),
  ArrowUp: () => ({ kind: "volume", by: 0.1 }),
  ArrowDown: () => ({ kind: "volume", by: -0.1 }),
  m: () => ({ kind: "mute" }),
};

/** The player keys both players share; `null` for any other key. Letters
 *  count in either case (Caps Lock, Shift). */
export function playerKey(key: string, shift: boolean): PlayerKey | null {
  const rule = Object.hasOwn(PLAYER_KEYS, key)
    ? PLAYER_KEYS[key]
    : Object.hasOwn(PLAYER_KEYS, key.toLowerCase())
      ? PLAYER_KEYS[key.toLowerCase()]
      : undefined;
  return rule ? rule(shift) : null;
}
