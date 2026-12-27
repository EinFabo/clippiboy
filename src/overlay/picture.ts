import type { Kit } from "./act.ts";
import { clamp, mix, out, part, pull, smooth } from "./curves.ts";
import { el, style, svg } from "./dom.ts";
import { onBeat, sampled } from "./loops.ts";
import { around, inset, onBox, type Box } from "./shapes.ts";

/** How the still comes: in from the right, opened like a shutter, or uncovered
 *  from the left. */
type Coming = "slide" | "shutter" | "uncover";

const SECONDS = { slide: 0.78, shutter: 0.45, uncover: 0.65 };

/**
 * A picture that is painted in one go or not at all: `sync` has the frame wait
 * for it. `decode()` would have it ready before, but the browser then keeps
 * what it unpacked, for every picture there ever was.
 */
export function photo(cls: string): HTMLImageElement {
  const image = new Image();
  image.className = cls;
  image.alt = "";
  image.decoding = "sync";
  return image;
}

/**
 * The still on the right of a card, running out into it on the left. What
 * covers it there is the card's colour, painted once — a mask would have to be
 * applied to every frame of the drift.
 */
export class Picture {
  /** Whether there is one: `null` until it has loaded or turned out missing. */
  ready: boolean | null = null;
  private readonly kit: Kit;
  private readonly coming: Coming;
  private readonly box: HTMLDivElement;
  private readonly ground: HTMLDivElement;
  private readonly still: HTMLDivElement;
  private readonly flash: HTMLDivElement | null = null;
  private readonly veil: HTMLDivElement | null = null;
  private readonly image: HTMLImageElement;
  private loaded = Infinity;
  /** When it was to come, and when it did. */
  private from = Infinity;
  private drifting = false;

  /** `shift`: how much further right it runs out, for a longer text. */
  constructor(kit: Kit, clip: Element, path: string | null, coming: Coming, half = false, shift = 0) {
    this.kit = kit;
    this.coming = coming;
    this.box = el("cb-pic", clip);
    this.ground = el("cb-pic-ground", this.box);
    this.still = el(half ? "cb-still cb-still-half" : "cb-still", this.box);
    const frame = el("cb-frame", this.still);
    this.image = photo("cb-image");
    frame.append(this.image);
    if (coming === "shutter") {
      this.flash = el("cb-flash", frame);
      style(this.image, { transform: "scale(1.02) translateX(1.6%)" });
    }
    const cover = el(half ? "cb-cover cb-cover-half" : "cb-cover", this.still);
    cover.style.setProperty("--shift", `${shift}px`);
    if (coming === "uncover") this.veil = el("cb-veil", this.still);
    style(this.box, { visibility: "hidden" });
    this.load(path);
  }

  private load(path: string | null) {
    const url = this.kit.picture(path);
    if (!url) {
      this.ready = false;
      return;
    }
    const over = (ready: boolean) => {
      if (this.kit.loops.held) return;
      if (ready) this.loaded = this.kit.now();
      this.ready = ready;
      this.kit.wake();
    };
    this.image.onload = () => over(true);
    this.image.onerror = () => over(false);
    this.image.src = url;
  }

  /** `start` on the real clock, `gone` how far it has left; it drifts until
   *  `until`. */
  draw(now: number, start: number, until: number, gone: number, still: boolean) {
    // With reduced motion nothing draws once more at `start`: it is there as soon as it has loaded.
    this.from = still ? this.loaded : Math.max(start, this.loaded);
    if (!this.ready || now < this.from) return style(this.box, { visibility: "hidden" });
    // Loaded late it comes at its normal speed all the same.
    const t = still ? 10 : (now - this.from) / 1000;
    const k = pull(part(t, 0, SECONDS.slide));
    style(this.box, {
      visibility: "visible",
      // Uncovered, it is still all beneath the veil while it fades in.
      opacity: (this.coming === "slide" ? k : this.coming === "uncover" ? smooth(part(t, 0, 0.15)) : 1) * (1 - gone),
    });
    // It is denser than the card, which would darken from one frame to the next.
    if (this.coming === "shutter") style(this.ground, { opacity: smooth(part(t, 0, 0.15)) });
    if (this.coming === "slide") {
      style(this.still, { transform: k >= 1 ? "none" : `translateX(${mix(34, 0, k).toFixed(2)}px)` });
    } else if (this.coming === "shutter") {
      const open = out(part(t, 0, 0.28), 3);
      style(this.still, { clipPath: open >= 1 ? "none" : `inset(${(50 * (1 - open)).toFixed(2)}% 0 ${(50 * (1 - open)).toFixed(2)}% -2px)` });
      style(this.flash!, { opacity: 0.3 * (1 - smooth(part(t, 0.04, 0.39))) });
    } else {
      // The card's ground lies on it and moves away to the right, softly.
      const open = pull(part(t, 0, SECONDS.uncover));
      style(this.veil!, {
        transform: `translateX(${mix(-70, 202, open).toFixed(2)}px)`,
        visibility: open >= 1 ? "hidden" : "inherit",
      });
    }
    // A screenshot is a photo and keeps still.
    if (this.coming === "shutter" || still || this.drifting) return;
    this.drifting = true;
    const duration = onBeat(Math.max(1000, until + 500 - this.from));
    // About a tenth of a pixel a step; more of them would show nothing. The
    // outline paints nothing — it keeps the drift on the page's own thread.
    // Handed to the compositor it came a frame apart from the rest line's
    // steps, and the two made 60 pictures a second out of 30.
    this.kit.loops.play(
      this.image,
      [
        { transform: "scale(1.02) translateX(1.6%)", outlineOffset: "0px" },
        { transform: "scale(1.16) translateX(-1.6%)", outlineOffset: "1px" },
      ],
      { start: this.from, duration, steps: true },
    );
  }

  busy(now: number) {
    return this.ready === true && now >= this.from && now < this.from + 1000 * SECONDS[this.coming] + 50;
  }
}

/** Brightest at its moving end: strokes over each other, each this share of
 *  what is left of the line, this strong and this wide. */
const REST = [
  { share: 1, alpha: 0.05, width: 6 },
  { share: 1, alpha: 0.315, width: 1.5 },
  { share: 0.3, alpha: 0.2, width: 1.5 },
  { share: 0.16, alpha: 0.28, width: 1.5 },
  { share: 0.07, alpha: 0.4, width: 1.5 },
];

/**
 * What is left of a banner's time, on its edge: the line winds back until the
 * banner goes. It starts at the top and its loose end runs against the clock
 * around the card.
 */
export class RestLine {
  private readonly box: SVGElement;
  private readonly kit: Kit;
  private readonly line: SVGElement;
  private readonly strokes: SVGElement[];
  private started = false;

  constructor(kit: Kit, parent: Element, card: Box) {
    this.kit = kit;
    this.box = svg("svg", { viewBox: "0 0 416 128", class: "cb-layer cb-svg", fill: "none" }, parent);
    const edge = inset(card);
    const at = onBox(edge);
    const count = Math.round(around(edge) / 4);
    // From a quarter of the way back round to it, the way the line is wound up.
    let d = "";
    for (let i = 0; i <= count; i++) {
      const [x, y] = at(0.25 - i / count);
      d += `${i ? "L" : "M"}${x.toFixed(2)} ${y.toFixed(2)}`;
    }
    this.line = svg("g", {}, this.box);
    this.strokes = REST.map(({ alpha, width }) =>
      svg("path", { d, class: "cb-rest", "stroke-width": width, "stroke-opacity": alpha, pathLength: 1000 }, this.line),
    );
    style(this.box, { visibility: "hidden" });
  }

  /** It runs from `start` to `end` on the real clock. */
  draw(now: number, start: number, end: number, b: number, still: boolean) {
    if (still || now < start - 50) return;
    style(this.box, { opacity: 1 - smooth(part(b, 0, 0.1)), visibility: b < 0.1 ? "visible" : "hidden" });
    if (this.started) return;
    this.started = true;
    const { loops } = this.kit;
    const duration = onBeat(Math.max(500, end - start));
    this.strokes.forEach((stroke, i) => {
      // Its length and where it begins both run evenly: two key frames do.
      const length = 1000 * REST[i].share;
      loops.play(
        stroke,
        [
          { strokeDasharray: `${length} 2000`, strokeDashoffset: `${length - 1000}` },
          { strokeDasharray: "0 2000", strokeDashoffset: "0" },
        ],
        { start, duration, steps: true },
      );
    });
    loops.play(
      this.line,
      sampled(0.3, 30, (t) => ({ opacity: smooth(clamp(t / 0.3)) })),
      { start: start - 50, duration: 300, passes: true },
    );
  }
}
