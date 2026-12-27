import { css, type Colours, type Rgb, type Run } from "./colours.ts";
import { clamp, mix } from "./curves.ts";
import { COIN, WINDOW, inset, onBox, rad, type Box } from "./shapes.ts";
import { style } from "./dom.ts";

type Draw = CanvasRenderingContext2D;
type AnyDraw = CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D;
type Trace = ((g: AnyDraw) => void) | Path2D;

function stroke(g: AnyDraw, trace: Trace) {
  if (trace instanceof Path2D) return g.stroke(trace);
  g.beginPath();
  trace(g);
  g.stroke();
}

interface Look {
  alpha?: number;
  /** How strongly it shines, and in which colour. */
  glow?: number;
  glowColour?: Rgb;
  cap?: CanvasLineCap;
}

/** The glow is drawn half as large and spread out there: a blur costs by the
 *  pixel, and at this size a fraction of what it does on the whole window. */
const HALF = { w: WINDOW.w / 2, h: WINDOW.h / 2 };
/** And spread out in half of that again: only the faint and even part of it is
 *  to be seen beside the line itself. */
const QUARTER = { w: WINDOW.w / 4, h: WINDOW.h / 4 };
/**
 * A bell curve, taken at these distances with these weights — the outer ones
 * between two pixels, so that each counts for both.
 *
 * Not the canvas's own `blur()`: the browser keeps the result of every one of
 * those, 128 MB of them, and no frame of a banner ever comes a second time.
 */
const SPREAD: [number, number][] = [
  [0, 0.445],
  [1.14, 0.2775],
  [-1.14, 0.2775],
];
/** The light's tail: this many pieces, each fainter than the one before it. */
const PIECES = 64;

type Small = OffscreenCanvasRenderingContext2D;
let small: { source: Small; across: Small; blurred: Small; result: Small } | null = null;
/** One set for all banners — each is done with it before the next one draws. */
function shine() {
  if (!small) {
    const make = ({ w, h }: typeof HALF, colorType: string) =>
      new OffscreenCanvas(w, h).getContext("2d", { colorType } as CanvasRenderingContext2DSettings)!;
    const source = make(HALF, "unorm8");
    source.setTransform(0.5, 0, 0, 0.5, 0, 0);
    source.lineJoin = source.lineCap = "round";
    // The faint end of the shine is a few shares of one step in 8 bits: summed
    // up in those it broke off at an edge one could see.
    const [across, blurred] = [0, 1].map(() => make(QUARTER, "float16"));
    across.globalCompositeOperation = blurred.globalCompositeOperation = "lighter";
    small = { source, across, blurred, result: make(QUARTER, "unorm8") };
  }
  return small;
}

/** What was drawn on `source`, spread out: sideways first, then up and down. */
function spread(): OffscreenCanvas {
  const { source, across, blurred, result } = shine();
  const { w, h } = QUARTER;
  for (const [to, from, x, y] of [
    [across, source, 1, 0],
    [blurred, across, 0, 1],
  ] as const) {
    to.clearRect(0, 0, w, h);
    for (const [distance, weight] of SPREAD) {
      to.globalAlpha = weight;
      to.drawImage(from.canvas, x * distance, y * distance, w, h);
    }
  }
  // Back in 8 bits before it is drawn sixteen times as large: from the fine
  // ones that is what costs.
  result.clearRect(0, 0, w, h);
  result.drawImage(blurred.canvas, 0, 0);
  return result.canvas;
}

/**
 * Everything on a banner that is a line of light: one canvas, as many pixels
 * as the screen has. What a banner draws in one frame is collected first, so
 * that all of the glow lies under all of the lines.
 */
export class Light {
  readonly canvas: HTMLCanvasElement;
  private readonly g: Draw;
  private readonly scale: () => number;
  private shines = false;
  private lines: (() => void)[] = [];

  /** `scale`: how many pixels of the screen make one of the window. */
  constructor(parent: Element, scale: () => number) {
    this.scale = scale;
    this.canvas = document.createElement("canvas");
    this.canvas.className = "cb-light";
    parent.append(this.canvas);
    this.g = this.canvas.getContext("2d")!;
  }

  /** An empty canvas, sized for the screen it is on now. */
  begin() {
    const { canvas, g } = this;
    const scale = this.scale();
    const [w, h] = [Math.round(WINDOW.w * scale), Math.round(WINDOW.h * scale)];
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w;
      canvas.height = h;
    }
    g.setTransform(scale, 0, 0, scale, 0, 0);
    g.clearRect(0, 0, WINDOW.w, WINDOW.h);
    this.lines = [];
    this.shines = false;
  }

  end(opacity = 1) {
    if (this.shines) this.g.drawImage(spread(), 0, 0, WINDOW.w, WINDOW.h);
    for (const line of this.lines) line();
    this.lines = [];
    style(this.canvas, { opacity });
  }

  /** Straight onto the canvas, beneath every glow and line. */
  under(draw: (g: Draw) => void) {
    this.g.save();
    draw(this.g);
    this.g.restore();
  }

  /** On top of what came before it. */
  over(draw: (g: Draw) => void) {
    this.lines.push(() => {
      this.g.save();
      draw(this.g);
      this.g.restore();
    });
  }

  private source() {
    const { source } = shine();
    if (!this.shines) source.clearRect(0, 0, WINDOW.w, WINDOW.h);
    this.shines = true;
    return source;
  }

  /** One line in one go. */
  line(trace: Trace, width: number, paint: string | CanvasGradient, look: Look = {}) {
    const { alpha = 1, glow = 0, glowColour, cap = "round" } = look;
    if (alpha <= 0.003 || width <= 0) return;
    if (glow > 0.01 && glowColour) {
      const g = this.source();
      g.globalAlpha = clamp(glow * alpha);
      g.lineWidth = width + 1.5;
      g.lineCap = cap;
      g.strokeStyle = css(glowColour);
      stroke(g, trace);
    }
    this.over((g) => {
      g.globalAlpha = clamp(alpha);
      g.lineWidth = width;
      g.lineCap = cap;
      g.lineJoin = "round";
      g.strokeStyle = paint;
      stroke(g, trace);
    });
  }

  /** A line whose strength and colour change along it, from its tail (0) to
   *  its head (1). `at` says where `q` of the way is. */
  trail(
    at: (q: number) => [number, number],
    width: number,
    alpha: (q: number) => number,
    colour: (q: number) => string,
    { glow = 0, glowColour }: Look = {},
  ) {
    const draw = (g: AnyDraw, strength: number, paint: (q: number) => string) => {
      g.lineCap = "butt";
      for (let i = 0; i < PIECES; i++) {
        const q = (i + 1) / PIECES;
        const a = alpha(q) * strength;
        if (a <= 0.004) continue;
        g.globalAlpha = clamp(a);
        g.strokeStyle = paint(q);
        g.beginPath();
        // A few points each, so that the corners stay round.
        for (let j = 0; j <= 4; j++) {
          const [x, y] = at((i + j / 4) / PIECES);
          if (j) g.lineTo(x, y);
          else g.moveTo(x, y);
        }
        g.stroke();
      }
    };
    if (glow > 0.01 && glowColour) {
      const g = this.source();
      g.lineWidth = width + 1.5;
      const paint = css(glowColour);
      draw(g, glow, () => paint);
    }
    this.over((g) => {
      g.lineWidth = width;
      g.lineJoin = "round";
      draw(g, 1, colour);
    });
  }

  /** The logo's colours laid over a sign of radius `r`, from its upper left to
   *  its lower right. */
  diagonal(run: Run, r: number, x = COIN.x, y = COIN.y): CanvasGradient {
    const q = r + 4;
    const made = this.g.createLinearGradient(x - q, y - q, x + q, y + q);
    [0, 0.45, 1].forEach((stop, i) => made.addColorStop(stop, css(run[i])));
    return made;
  }

  /** Part of a circle in those colours, clockwise in degrees. */
  arc(x: number, y: number, r: number, from: number, to: number, width: number, run: Run, look: Look = {}) {
    if (to <= from || r <= 0) return;
    this.line((g) => g.arc(x, y, r, rad(from), rad(to)), width, this.diagonal(run, r, x, y), look);
  }

  box(box: Box, width: number, paint: string | CanvasGradient, look: Look = {}) {
    this.line((g) => g.roundRect(box.x, box.y, box.w, box.h, box.r), width, paint, look);
  }

  dot(x: number, y: number, r: number, colour: Rgb, alpha = 1) {
    if (r <= 0 || alpha <= 0.003) return;
    this.over((g) => {
      g.globalAlpha = clamp(alpha);
      g.fillStyle = css(colour);
      g.beginPath();
      g.arc(x, y, r, 0, 7);
      g.fill();
    });
  }

  polyline(points: [number, number][], width: number, colour: Rgb, look: Look = {}) {
    this.line((g) => points.forEach(([x, y], i) => (i ? g.lineTo(x, y) : g.moveTo(x, y))), width, css(colour), look);
  }

  /** The logo's dark disc. `size` 1 is the coin of the big card. */
  disc({ disc, rim }: Colours, size: number, x: number, y: number, alpha: number) {
    if (alpha <= 0.003 || size <= 0) return;
    this.under((g) => {
      const k = (COIN.d / 250) * size;
      g.globalAlpha = clamp(alpha);
      g.translate(x, y);
      g.scale(k, k);
      const fill = g.createRadialGradient(-41, -64, 0, -41, -64, 230);
      const edge = g.createLinearGradient(-125, -125, -12.5, 125);
      [0, 0.55, 1].forEach((stop, i) => fill.addColorStop(stop, css(disc[i])));
      [0, 0.5, 1].forEach((stop, i) => edge.addColorStop(stop, css(rim[i])));
      g.fillStyle = fill;
      g.beginPath();
      g.arc(0, 0, 125, 0, 7);
      g.fill();
      g.strokeStyle = edge;
      g.lineWidth = 3;
      g.beginPath();
      g.arc(0, 0, 123.5, 0, 7);
      g.stroke();
    });
  }

  /** The logo's play triangle, `size` 1 being its own. */
  play({ play }: Colours, size: number, alpha: number, coin = 1, x = COIN.x, y = COIN.y) {
    if (alpha <= 0.003) return;
    this.over((g) => {
      const k = (COIN.d / 250) * coin;
      g.globalAlpha = clamp(alpha);
      g.translate(x, y);
      g.scale(k, k);
      // About its own middle, which is not the coin's.
      g.translate(-6, 0);
      g.scale(size, size);
      const fill = g.createLinearGradient(-7.2, -25.9, 18, 25.9);
      fill.addColorStop(0, css(play[0]));
      fill.addColorStop(1, css(play[1]));
      g.fillStyle = g.strokeStyle = fill;
      g.lineWidth = 9;
      g.lineJoin = "round";
      g.beginPath();
      g.moveTo(-10.4, -25.9);
      g.lineTo(21.2, 0);
      g.lineTo(-10.4, 25.9);
      g.closePath();
      g.fill();
      g.stroke();
    });
  }

  /** The light on its way around `box`, with `h` of the way behind it and its
   *  tail brightening to `full` as it closes. */
  lap(box: Box, h: number, full: number, { hot, accent }: Colours, strength = 1) {
    if (h <= 0) return;
    const at = onBox(inset(box));
    const paint = css(hot);
    this.trail(
      (q) => at(-q * h),
      1.6,
      (q) => strength * mix(q ** 3, 1, full),
      () => paint,
      { glow: strength, glowColour: accent },
    );
  }
}
