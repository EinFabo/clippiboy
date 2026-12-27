import { turnAt, type Pose } from "@/lib/logoMotion";
import { css, mixRun, type Colours, type Rgb, type Run } from "./colours.ts";
import { mix, out, part, pull, smooth } from "./curves.ts";
import { set, svg, unique } from "./dom.ts";
import type { Light } from "./light.ts";
import { Switch, sampled, type Loops } from "./loops.ts";
import { C, COIN, inset, mixBox, onBox, type Box } from "./shapes.ts";

/** The signs on the coin of a big card, and the light that becomes them. */

/** How far the light has cooled down to the sign's own colour. */
export const heatAt = (t: number) => 1 - smooth(part(t, 0.66, 1.05));

export const warm = ({ mark, hot }: Colours, heat: number) => mixRun(mark, hot, heat);

const CIRCLE = (r: number): Box => ({ x: COIN.x - r, y: COIN.y - r, w: 2 * r, h: 2 * r, r });

export interface Target {
  box: Box;
  /** How thick the line is once it has got there, and when that is. */
  width: number;
  by: number;
  /** Degrees left open on its right. */
  gap: number;
}

export const TO_C: Target = { box: CIRCLE(C.r), width: C.w, by: 0.86, gap: 80 };
export const toRing = (r: number, width: number, by: number): Target => ({ box: CIRCLE(r), width, by, gap: 0 });

/**
 * The stroke of light: once around the card, then together into `target`. From
 * `target.by` on the sign is the banner's own business.
 */
export function gather(light: Light, colours: Colours, t: number, card: Box, target: Target) {
  if (t < 0.34) {
    light.lap(card, smooth(part(t, 0.02, 0.34)), smooth(part(t, 0.2, 0.34)), colours);
    return;
  }
  const k = pull(part(t, 0.34, target.by));
  const edge = inset(card);
  const to = target.box;
  // The corners follow a curve of their own, so that it never looks pinched.
  const box = { ...mixBox(edge, to, k), r: mix(edge.r, to.r, smooth(k)) };
  const heat = heatAt(t);
  const open = target.gap ? smooth(part(k, 0.45, 1)) : 0;
  const width = mix(1.6, target.width, smooth(part(k, 0.25, 1)));
  const paint = light.diagonal(warm(colours, heat), to.w / 2);
  const look = { glow: heat * mix(1, 0.45, k), glowColour: colours.accent };
  if (open <= 0) return light.box(box, width, paint, look);
  const at = onBox(box);
  const length = mix(1, 1 - target.gap / 360, open);
  const start = mix(0, target.gap / 720, open) + 0.9 * k - 0.9;
  const points = 96;
  light.line(
    (g) => {
      for (let i = 0; i <= points; i++) {
        const [x, y] = at(start + (length * i) / points);
        if (i) g.lineTo(x, y);
        else g.moveTo(x, y);
      }
    },
    width,
    paint,
    look,
  );
}

/** The coin beneath the sign. */
export function coin(light: Light, colours: Colours, t: number, off: number, alpha = 1) {
  const size = mix(0.8, 1, out(part(t, 0.5, 0.86))) * mix(1, 0.85, off);
  light.disc(colours, size, COIN.x, COIN.y, smooth(part(t, 0.5, 0.74)) * (1 - off) * alpha);
}

/** The C, turned and pulled together as `pose` says. */
export function drawC(light: Light, colours: Colours, t: number, pose: Pose) {
  const cut = (1 - pose.length) * 140;
  const heat = heatAt(t);
  light.arc(COIN.x, COIN.y, C.r, 40 + pose.deg + cut, 320 + pose.deg - cut, C.w, warm(colours, heat), {
    glow: heat * 0.45,
    glowColour: colours.accent,
  });
}

/** The light's colours for what is drawn as an SVG. */
export function gradient(parent: Element, run: Run, r: number, x: number, y: number): string {
  const id = unique("run");
  const q = r + 4;
  const made = svg(
    "linearGradient",
    { id, gradientUnits: "userSpaceOnUse", x1: x - q, y1: y - q, x2: x + q, y2: y + q },
    parent,
  );
  [0, 0.45, 1].forEach((offset, i) => svg("stop", { offset, "stop-color": css(run[i]) }, made));
  return `url(#${id})`;
}

/** A circle as an SVG path, clockwise from `from` degrees. */
export function circlePath(x: number, y: number, r: number, from = 0): string {
  const at = (deg: number) =>
    `${(x + r * Math.cos((deg * Math.PI) / 180)).toFixed(3)} ${(y + r * Math.sin((deg * Math.PI) / 180)).toFixed(3)}`;
  return `M${at(from)}A${r} ${r} 0 1 1 ${at(from + 180)}A${r} ${r} 0 1 1 ${at(from)}`;
}

/** A circle in the light's colours for what turns by itself; 360 long. */
export function runningCircle(
  parent: Element,
  run: Run | Rgb,
  { x = COIN.x, y = COIN.y, r, width, from = 0 }: { x?: number; y?: number; r: number; width: number; from?: number },
): SVGElement {
  const paint = Array.isArray(run[0]) ? gradient(parent, run as Run, r, x, y) : css(run as Rgb);
  return svg(
    "path",
    { d: circlePath(x, y, r, from), stroke: paint, "stroke-width": width, "stroke-linecap": "round", pathLength: 360 },
    parent,
  );
}

/** The piece of such a circle between two angles. */
export const between = (from: number, to: number): Keyframe => ({
  strokeDasharray: `${(to - from).toFixed(2)} ${(360 - to + from).toFixed(2)}`,
  strokeDashoffset: (-from).toFixed(2),
});

/** The C turning by itself, one round after the other from `start` on. */
export function turnC(loops: Loops, circle: Element, start: number): () => void {
  const frames = sampled(1.6, 60, (t) => {
    const { deg, length } = turnAt(t * 1000);
    const cut = (1 - length) * 140;
    return between(40 + deg + cut, 320 + deg - cut);
  });
  return loops.play(circle, frames, { start, duration: 1600, rounds: Infinity });
}

/** Over by then, or it does not begin. */
const ONCE = { from: 1.75, seconds: 1.3 };

/**
 * One quiet turn of the C, for a banner that has no picture to live by. While
 * it is `on` the C is this one, and nobody else has to draw it.
 */
export class QuietTurn {
  private readonly circle: SVGElement;
  private readonly turning: Switch;
  private readonly when: (t: number) => number;

  /** `when` says at what time on the real clock the banner is `t` old. */
  constructor(loops: Loops, colours: Colours, parent: Element, when: (t: number) => number) {
    this.when = when;
    this.circle = runningCircle(parent, colours.mark, { r: C.r, width: C.w });
    set(this.circle, { visibility: "hidden" });
    // Worked out when it is about to begin: most banners have a picture and
    // never need it.
    this.turning = new Switch(() => {
      const frames = sampled(ONCE.seconds, 60, (t) => {
        const k = t / ONCE.seconds;
        const cut = 0.72 * Math.sin(k * Math.PI) ** 2 * 140;
        const deg = 360 * (k < 0.5 ? 4 * k ** 3 : 1 - (-2 * k + 2) ** 3 / 2);
        return between(40 + deg + cut, 320 + deg - cut);
      });
      return loops.play(this.circle, frames, { start: when(ONCE.from), duration: 1000 * ONCE.seconds });
    });
  }

  /** Whether it draws the C now; `until` the banner leaves. */
  set(wanted: boolean, until: number): boolean {
    const on = wanted && this.when(ONCE.from + ONCE.seconds) < until;
    this.turning.set(on);
    set(this.circle, { visibility: on ? "visible" : "hidden" });
    return on;
  }
}

/** Two strokes, one after the other. */
export function cross(light: Light, t: number, first: [number, number], second: [number, number], colour: Rgb) {
  for (const [side, [from, to]] of [
    [-1, first],
    [1, second],
  ] as const) {
    const k = out(part(t, from, to), 2);
    if (k <= 0) continue;
    const { x, y } = COIN;
    light.polyline(
      [
        [x + 5 * side, y - 5],
        [x + mix(5 * side, -5 * side, k), y + mix(-5, 5, k)],
      ],
      3.5,
      colour,
    );
  }
}

