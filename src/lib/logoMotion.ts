/**
 * How the logo moves while the app works: the C turns and pulls itself
 * together, the logo's own rim counts, and at the end the C swings back into
 * its place. Only the numbers — `ui/LogoLoader.tsx` draws them.
 */

const clamp = (value: number) => Math.min(1, Math.max(0, value));
const mix = (from: number, to: number, k: number) => from + (to - from) * k;
const inOut = (k: number) => (k < 0.5 ? 4 * k ** 3 : 1 - (-2 * k + 2) ** 3 / 2);
const out = (k: number) => 1 - (1 - k) ** 4;
/** One small overshoot before it rests. */
const spring = (k: number) => 1 + 2.4 * (k - 1) ** 3 + 1.4 * (k - 1) ** 2;

export interface Pose {
  /** How far the C is turned, in degrees. */
  deg: number;
  /** How much of the C is drawn, 1 being all of it. */
  length: number;
  /** The size of the play triangle, 1 being the logo's own. */
  play: number;
}

/** The logo as it always looks. */
export const REST: Pose = { deg: 0, length: 1, play: 1 };

/** One turn. It starts and ends on the logo itself. */
export const TURN_MS = 1600;
/** From wherever the C is back into its place. */
export const SWING_MS = 620;
/** The finished logo stands for this long before anything leaves. */
export const HOLD_MS = 120;

/** The C `ms` after it began to turn. */
export function turnAt(ms: number): Pose {
  const k = (Math.max(0, ms) % TURN_MS) / TURN_MS;
  const pulled = Math.sin(k * Math.PI) ** 2;
  return { deg: 360 * inOut(k), length: 1 - 0.72 * pulled, play: 1 - 0.1 * pulled };
}

/** The way home from `from`, `ms` after the work ended: always on forwards. */
export function swingAt(from: Pose, ms: number): Pose {
  const k = clamp(ms / SWING_MS);
  if (k === 1) return REST;
  // Barely off its place it goes back instead of once around.
  const target = from.deg < 20 ? 0 : 360;
  return {
    deg: mix(from.deg, target, spring(k)),
    length: mix(from.length, 1, out(k)),
    play: mix(from.play, 1, out(k)),
  };
}

/**
 * The core reports about twice a second. A little longer than that, so the rim
 * is still moving when the next number lands and never stands still.
 */
const REPORT_MS = 620;

/** The share on the rim, moving smoothly between the numbers that come in. */
export class Count {
  private from = 0;
  private to = 0;
  private since = 0;
  private span = 1;
  private counting = false;

  /** A number from the core. It never runs backwards. */
  report(share: number | null, now: number) {
    if (share === null || !(share > this.to)) return;
    this.go(clamp(share), now, REPORT_MS);
  }

  /** Done: up to the full rim. ffmpeg itself stops short at 99 %. Says how long it takes. */
  home(now: number): number {
    const ms = 160 + 240 * (1 - (this.at(now) ?? 0));
    this.go(1, now, ms);
    return ms;
  }

  /** The share right now, or `null` while nothing has been reported. */
  at(now: number): number | null {
    if (!this.counting) return null;
    return mix(this.from, this.to, clamp((now - this.since) / this.span));
  }

  private go(to: number, now: number, span: number) {
    this.from = this.at(now) ?? 0;
    this.to = to;
    this.since = now;
    this.span = span;
    this.counting = true;
  }
}
