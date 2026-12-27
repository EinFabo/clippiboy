import { clamp, mix } from "./curves.ts";

/**
 * The colours the light is drawn with. A canvas knows no CSS variables, so the
 * tokens are read here — at every banner, because the accent may have changed,
 * and in RGB it always has.
 */

export type Rgb = [number, number, number];
/** The logo's own run of colour, from the upper left to the lower right. */
export type Run = [Rgb, Rgb, Rgb];

export interface Colours {
  /** The light itself, and words that are just coming out. */
  hot: Rgb;
  lilac: Rgb;
  mark: Run;
  accent: Rgb;
  bright: Rgb;
  deep: Rgb;
  live: Rgb;
  warn: Rgb;
  ok: Rgb;
  ink: Rgb;
  /** The second line of a banner. */
  detail: Rgb;
  /** The same where a picture stands beside it. */
  detailBright: Rgb;
  /** What is over or empty. */
  grey: Rgb;
  /** The card itself, for the rim around what sits on it. */
  card: Rgb;
  disc: Run;
  rim: Run;
  play: [Rgb, Rgb];
}

export const mixRgb = (a: Rgb, b: Rgb, k: number): Rgb => [
  mix(a[0], b[0], k),
  mix(a[1], b[1], k),
  mix(a[2], b[2], k),
];
export const mixRun = (run: Run, to: Rgb, k: number): Run => [
  mixRgb(run[0], to, k),
  mixRgb(run[1], to, k),
  mixRgb(run[2], to, k),
];
/** How bright it looks, from 0 to 1. */
export const luminance = (c: Rgb) => {
  const [r, g, b] = c.map((x) => (x / 255) ** 2.2);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
/** White on it would not be read. */
export const isLight = (c: Rgb) => luminance(c) > 0.4;
/** The logo's C lies on its near-black disc: an accent almost as dark is
 *  lifted until it can be seen. */
const FAINT = 0.05;
export const lift = (accent: Rgb) => 0.45 * clamp(1 - luminance(accent) / FAINT);
export const flat = (colour: Rgb): Run => [colour, colour, colour];
export const css = (c: Rgb, alpha = 1) =>
  `rgba(${Math.round(c[0])},${Math.round(c[1])},${Math.round(c[2])},${clamp(alpha)})`;

let known: { at: string; colours: Colours } | null = null;

/** The tokens as they stand on the document now. */
export function readColours(): Colours {
  const root = document.documentElement;
  const at = root.style.cssText;
  if (known?.at === at) return known.colours;

  // The browser does the arithmetic: a token may be mixed in a colour space of
  // its own, and a pixel is always plain red, green and blue.
  const probe = document.createElement("i");
  root.append(probe);
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 1;
  const g = canvas.getContext("2d", { willReadFrequently: true })!;
  const token = (name: string): Rgb => {
    probe.style.color = `var(${name})`;
    g.fillStyle = getComputedStyle(probe).color;
    g.fillRect(0, 0, 1, 1);
    const [red, green, blue] = g.getImageData(0, 0, 1, 1).data;
    return [red, green, blue];
  };
  const run = (name: string): Run => [token(`${name}-1`), token(`${name}-2`), token(`${name}-3`)];
  const [accent, bright, ink, muted] = [
    "--color-accent",
    "--color-accent-bright",
    "--color-ink",
    "--color-ink-muted",
  ].map(token);
  const by = lift(accent);
  const mark = mixRun(run("--logo-mark"), ink, by);
  const colours: Colours = {
    hot: mixRgb(bright, ink, 0.43),
    lilac: mixRgb(accent, mark[0], 0.4),
    mark,
    accent,
    bright,
    deep: token("--color-accent-deep"),
    live: token("--color-live"),
    warn: token("--cb-warn"),
    ok: token("--color-ok"),
    ink,
    detail: mixRgb(muted, ink, 0.1),
    detailBright: mixRgb(muted, ink, 0.45),
    grey: mixRgb(muted, [0, 0, 0], 0.38),
    card: [16, 14, 22],
    disc: run("--logo-disc"),
    rim: run("--logo-rim"),
    play: [mixRgb(token("--logo-play-1"), ink, by), mixRgb(token("--logo-play-2"), ink, by)],
  };
  probe.remove();
  known = { at, colours };
  return colours;
}

/**
 * A banner keeps the colours it began with, the ones the browser paints like
 * the ones on the canvas: in RGB the window's tokens move on with every banner
 * that comes in, and the result of what stands is one.
 */
export function dress(target: HTMLElement, { bright, deep }: Colours) {
  target.style.setProperty("--color-accent-bright", css(bright));
  target.style.setProperty("--color-accent-deep", css(deep));
}
