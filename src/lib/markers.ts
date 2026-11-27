import type { Clip } from "./types.ts";

/**
 * Markers, as the console's Markers section and the player use them. The
 * buffer's moments are on the core's QPC clock in 100 ns (`markers.rs`); the
 * core clamps a range again before it saves it, these rules only place the
 * handles the same way.
 */

/** One second on the QPC clock. */
export const SECOND = 10_000_000;

/** A range picked around a marker opens this far back and forward. */
const BEFORE = 15 * SECOND;
const AFTER = 5 * SECOND;
/** The shortest range — the core's `MIN_RANGE_100NS`. */
const SHORTEST = SECOND;

export interface Range {
  from: number;
  to: number;
}

/** In order, inside the buffer, a second at least where the buffer has one.
    `null` for a buffer with no span. */
export function clampRange(from: number, to: number, oldest: number, newest: number): Range | null {
  if (newest < oldest) return null;
  const clamp = (at: number) => Math.min(newest, Math.max(oldest, at));
  let start = clamp(Math.min(from, to));
  let end = clamp(Math.max(from, to));
  if (end - start < SHORTEST) {
    end = Math.min(start + SHORTEST, newest);
    start = Math.max(end - SHORTEST, oldest);
  }
  return { from: start, to: end };
}

/** What picking a marker opens: 15 s before it to 5 s after, in the buffer. */
export function defaultRange(at: number, oldest: number, newest: number): Range {
  return clampRange(at - BEFORE, at + AFTER, oldest, newest) ?? { from: oldest, to: newest };
}

/** One handle moved by `seconds`, stopping a second short of the other one
    and at the buffer's ends. */
export function nudge(
  range: Range,
  which: "from" | "to",
  seconds: number,
  oldest: number,
  newest: number,
): Range {
  const by = seconds * SECOND;
  if (which === "from") {
    return { from: Math.min(range.to - SHORTEST, Math.max(oldest, range.from + by)), to: range.to };
  }
  return { from: range.from, to: Math.max(range.from + SHORTEST, Math.min(newest, range.to + by)) };
}

/** Where a moment sits on the bar, 0 (oldest) to 1 (newest). */
export function placeOn(at: number, oldest: number, newest: number): number {
  if (newest <= oldest) return 1;
  return Math.min(1, Math.max(0, (at - oldest) / (newest - oldest)));
}

/** "1:24 ago". */
export function agoText(seconds: number): string {
  const total = Math.max(0, Math.round(seconds));
  const h = Math.floor(total / 3600);
  const m = Math.floor(total / 60) % 60;
  const s = String(total % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${s} ago` : `${m}:${s} ago`;
}

/** A clip's markers in seconds on the file as it stands now — shifted by a
    trim, and only those inside it. */
export function clipMarkerSeconds(
  clip: Pick<Clip, "markers" | "original">,
  duration: number,
): number[] {
  if (!(duration > 0)) return [];
  const shift = clip.original?.startMs ?? 0;
  return (clip.markers ?? [])
    .map((ms) => (ms - shift) / 1000)
    .filter((seconds) => seconds >= 0 && seconds <= duration);
}

/** Which ticks carry their "ago" label: none closer than `gap` (a share of
    the bar) to one already labelled — the picked one first, then from the
    newest back. */
export function shownLabels(shares: number[], picked: number | null, gap = 0.08): boolean[] {
  const shown = shares.map(() => false);
  const order = shares.map((_, index) => index).reverse();
  if (picked !== null && picked >= 0 && picked < shares.length) {
    order.splice(order.indexOf(picked), 1);
    order.unshift(picked);
  }
  for (const index of order) {
    const clear = shares.every(
      (share, other) => !shown[other] || Math.abs(share - shares[index]) >= gap,
    );
    if (clear) shown[index] = true;
  }
  return shown;
}
