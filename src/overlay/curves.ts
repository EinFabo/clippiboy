/**
 * The curves the banners move on, all of them functions of 0 to 1.
 *
 * Nothing in the overlay counts frames: what stands on the screen follows from
 * the time alone, so a banner can be caught at any moment and go on from there.
 */

export const clamp = (value: number) => Math.min(1, Math.max(0, value));
export const mix = (from: number, to: number, k: number) => from + (to - from) * k;
/** How far `t` is on its way from `from` to `to`. */
export const part = (t: number, from: number, to: number) => clamp((t - from) / (to - from));
/** Rests at both ends. */
export const smooth = (k: number) => k * k * k * (k * (6 * k - 15) + 10);
/** Fast at first, then it settles. */
export const out = (k: number, power = 4) => 1 - (1 - k) ** power;

const STEPS = 400;
/** The integral of x² · (1 − x)^4.67, from 0 to 1. */
const PULL = (() => {
  const sum = [0];
  for (let i = 0; i < STEPS; i++) {
    const x = (i + 0.5) / STEPS;
    sum.push(sum[i] + x ** 2 * (1 - x) ** 4.67);
  }
  return sum.map((value) => value / sum[STEPS]);
})();

/** From rest, fastest at 30 %, a long run-out: the ident's own curve. */
export function pull(k: number): number {
  const x = clamp(k) * STEPS;
  const i = Math.min(STEPS - 1, Math.floor(x));
  return mix(PULL[i], PULL[i + 1], x - i);
}

/** Between 0 and 1 and back every `period`, beginning at 0. */
export const breath = (t: number, period: number) =>
  0.5 - 0.5 * Math.cos((2 * Math.PI * Math.max(0, t)) / period);

/** How long everything takes that a banner does while it builds itself up. */
export const BUILD_S = 1.6;

/**
 * The time inside a banner, `elapsed` seconds after it began. A hurried one
 * (`pace` below 1) runs through its build-up faster; from then on it goes at
 * the speed of everything else, so what keeps turning turns as always.
 */
export function inside(elapsed: number, pace: number): number {
  const built = BUILD_S * pace;
  return elapsed < built ? elapsed / pace : BUILD_S + elapsed - built;
}

/** The other way round: how long after the beginning `inside` reaches `t`. */
export function outside(t: number, pace: number): number {
  return t < BUILD_S ? t * pace : BUILD_S * pace + t - BUILD_S;
}
