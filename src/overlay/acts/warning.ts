import type { BannerEvent } from "@/lib/types";
import { Act, gone, type Frame, type Ground, type Kit } from "../act.ts";
import { css, type Rgb } from "../colours.ts";
import { mix, out, part, smooth } from "../curves.ts";
import { style, svg } from "../dom.ts";
import type { Light } from "../light.ts";
import { sampled } from "../loops.ts";
import { Serious } from "../serious.ts";
import { CARD, COIN } from "../shapes.ts";
import { cross } from "../signs.ts";
import type { Turn } from "../turns.ts";

/** Four signs and no more: whoever sees a warning should know it, not learn it. */
type Sign = "cross" | "triangle" | "silence" | "mismatch" | "filling" | "full" | "stopped" | "camera";

const SIGNS: Partial<Record<BannerEvent, Sign>> = {
  recordingBroke: "triangle",
  bufferStopped: "triangle",
  pictureFroze: "triangle",
  captureBroke: "triangle",
  encoderFailing: "triangle",
  settingsUnreadable: "triangle",
  audioMissing: "silence",
  audioMismatch: "mismatch",
  driveFilling: "filling",
  driveFull: "full",
  recordingCutShort: "stopped",
  cameraStopped: "camera",
};
/** What goes on, but wants a look. Red is only for what is being lost. */
const YELLOW: BannerEvent[] = [
  "audioMismatch",
  "cameraStopped",
  "driveFilling",
  "driveFull",
  "settingsUnreadable",
  "recordingCutShort",
];

const { x: X, y: Y } = COIN;

function triangle(light: Light, t: number, colour: Rgb) {
  const y = Y - 1.5;
  const points = [
    [X, y - 14.5],
    [X + 17, y + 14.5],
    [X - 17, y + 14.5],
  ];
  const r = 3.25;
  light.line(
    (g) => {
      // Its corners are round: every side is moved out by their radius.
      points.forEach(([px, py], i) => {
        const [qx, qy] = points[(i + 1) % 3];
        const angle = Math.atan2(qy - py, qx - px) - Math.PI / 2;
        const before = points[(i + 2) % 3];
        const last = Math.atan2(py - before[1], px - before[0]) - Math.PI / 2;
        g.arc(px, py, r, last, angle);
      });
      g.closePath();
    },
    3.5,
    css(colour),
    { alpha: part(t, 0.04, 0.14) },
  );
  const k = out(part(t, 0.1, 0.21), 2);
  if (k > 0) light.polyline([[X, y - 6.2], [X, y - 6.2 + 9.8 * k]], 3.6, colour, { alpha: part(t, 0.1, 0.115) });
  light.dot(X, y + 9.6, 2.15 * out(part(t, 0.2, 0.26), 2), colour);
}

const bar = (light: Light, x: number, half: number, colour: Rgb, alpha: number) =>
  light.polyline([[x, Y - half - 0.01], [x, Y + half]], 4, colour, { alpha });

/** Five bars of sound that fall flat, one after the other. */
function silence(light: Light, t: number, colour: Rgb) {
  const on = part(t, 0.02, 0.08);
  [16, 26, 32, 22, 13].forEach((height, i) => {
    const half = (height - 4) / 2;
    const x = X - 18 + 9 * i;
    bar(light, x, half, colour, 0.2 * on);
    bar(light, x, half * (1 - smooth(part(t, 0.1 + 0.035 * i, 0.26 + 0.035 * i))), colour, on);
  });
}

const MIXED = [12, 24, 32, 20, 12];
/** There is sound, but one of the bars is hollow: not the one it should be. */
function mismatch(light: Light, t: number, colour: Rgb, moving: boolean) {
  const on = part(t, 0.02, 0.08);
  const hollow = smooth(part(t, 0.1, 0.3));
  MIXED.forEach((height, i) => {
    const x = X - 18 + 9 * i;
    if (i !== 2) {
      if (!moving) bar(light, x, (height - 4) / 2, colour, on);
      return;
    }
    bar(light, x, (height - 4) / 2, colour, on * (1 - hollow));
    light.box({ x: x - 2.75, y: Y - height / 2, w: 5.5, h: height, r: 2.75 }, 1.4, css(colour), { alpha: on * hollow });
  });
}

const DRIVE = { x: X - 23, y: Y - 8, w: 46, h: 16 };
/** A lying box that is nearly full. It is a sign, not a gauge: the number is in
 *  the text. */
function drive(light: Light, t: number, colour: Rgb, to: number, stopped: boolean) {
  const alpha = part(t, 0.03, 0.1);
  const { x, y, w, h } = DRIVE;
  light.box({ x: x + 1.5, y: y + 1.5, w: w - 3, h: h - 3, r: 3.5 }, 3, css(colour), { alpha });
  const filled = 37 * to * out(part(t, 0.08, 0.45), 3);
  light.over((g) => {
    g.globalAlpha = alpha;
    g.fillStyle = css(colour);
    g.beginPath();
    g.roundRect(x + 4.5, y + 4.5, filled, 7, 1.2);
    g.fill();
  });
  const k = out(part(t, 0.45, 0.6), 2);
  if (stopped && k > 0) {
    light.polyline([[x + w + 5, Y - 12 * k], [x + w + 5, Y + 12 * k]], 3, colour, { alpha: part(t, 0.45, 0.48) });
  }
}

/** A small webcam whose light goes out. */
function camera(light: Light, t: number, colour: Rgb) {
  const alpha = part(t, 0.03, 0.1);
  const y = Y - 4;
  const paint = css(colour);
  light.line((g) => g.arc(X, y, 13, 0, 7), 3, paint, { alpha });
  light.polyline([[X - 8, y + 20], [X + 8, y + 20]], 3, colour, { alpha });
  light.dot(X, y, 5, colour, alpha * (1 - 0.8 * smooth(part(t, 0.1, 0.3))));
  const k = smooth(part(t, 0.16, 0.34));
  if (k > 0) {
    const end: [number, number] = [mix(X - 17, X + 17, k), mix(y + 17, y - 17, k)];
    // Cut out of what it crosses, so that it reads as laid over it.
    light.over((g) => {
      g.globalCompositeOperation = "destination-out";
      g.lineWidth = 7;
      g.lineCap = "butt";
      g.beginPath();
      g.moveTo(X - 17, y + 17);
      g.lineTo(...end);
      g.stroke();
    });
    light.polyline([[X - 17, y + 17], end], 3, colour);
  }
}

/** Everything serious: readable at once, its frame stays, and nothing else
 *  puts on a show. */
export class WarningAct extends Act {
  private readonly serious: Serious;
  private readonly sign: Sign;
  private readonly moving: SVGElement | null = null;

  constructor(kit: Kit, turn: Turn) {
    super(kit, turn);
    const { event, title, detail } = this.first;
    this.sign = SIGNS[event] ?? "cross";
    this.serious = new Serious(kit, this.clip, this.words, title, detail, YELLOW.includes(event));
    if (turn.still) return;
    if (this.sign === "triangle") this.serious.look(this.root, turn.start);
    if (this.sign === "mismatch") this.moving = this.levels();
    if (this.sign === "filling") this.moving = this.creeping();
  }

  /** The four that are there move a little. */
  private levels(): SVGElement {
    const box = this.layer();
    MIXED.forEach((height, i) => {
      if (i === 2) return;
      const x = X - 18 + 9 * i;
      const line = svg(
        "line",
        { x1: x, x2: x, stroke: css(this.serious.colour), "stroke-width": 4, "stroke-linecap": "round" },
        box,
      );
      const half = (height - 4) / 2;
      this.kit.loops.play(
        line,
        sampled(1.8, 20, (t) => {
          const now = half + (i % 2 ? 1.5 : -1.5) * Math.sin((2 * Math.PI * t) / 1.8);
          return { transform: `scaleY(${(now / half).toFixed(3)})` };
        }),
        { start: this.when(1.6), duration: 1800, rounds: Infinity },
      );
      style(line, { transformOrigin: `${x}px ${Y}px` });
      line.setAttribute("y1", String(Y - half));
      line.setAttribute("y2", String(Y + half));
    });
    return box;
  }

  /** It is still getting fuller while one looks at it. */
  private creeping(): SVGElement {
    const box = this.layer();
    const { x, y } = DRIVE;
    const more = svg(
      "rect",
      { x: x + 4.5 + 37 * 0.8 - 1.5, y: y + 4.5, width: 37 * 0.08 + 1.5, height: 7, rx: 1.2, fill: css(this.serious.colour) },
      box,
    );
    const start = this.when(1.6);
    const duration = Math.max(500, this.turn.leave - start);
    this.kit.loops.play(more, [{ clipPath: "inset(0 65% 0 0)" }, { clipPath: "inset(0 0 0 0)" }], {
      start,
      duration,
      steps: Math.min(12, duration / 100),
    });
    return box;
  }

  ground(f: Frame): Ground {
    const fresh = this.turn.entry === "fresh" ? part(f.t, 0, 0.08) : 1;
    return { box: CARD, opacity: fresh * gone(f.b), scale: 1 };
  }

  draw(f: Frame) {
    const { light, serious, sign } = this;
    const { t, b } = f;
    const { colour } = serious;
    const moves = this.moving !== null && t >= 1.6;
    if (this.moving) style(this.moving, { visibility: moves ? "visible" : "hidden" });
    light.begin();
    if (sign === "triangle") triangle(light, t, colour);
    else if (sign === "silence") silence(light, t, colour);
    else if (sign === "mismatch") mismatch(light, t, colour, moves);
    else if (sign === "camera") camera(light, t, colour);
    else if (sign === "cross") {
      light.line((g) => g.arc(X, Y, 19.5, 0, 7), 3.5, css(colour), { alpha: part(t, 0.02, 0.1) });
      cross(light, t, [0.06, 0.16], [0.14, 0.26], colour);
    } else drive(light, t, colour, f.still && sign === "filling" ? 0.88 : sign === "filling" ? 0.8 : 0.94, sign === "stopped");
    serious.draw(light, t, f.card, this.turn.entry === "fresh");
    light.end();
    style(this.root, { opacity: gone(b) });
  }
}
