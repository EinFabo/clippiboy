import type { Kit } from "./act.ts";
import { css, mixRgb, type Rgb } from "./colours.ts";
import { mix, part, smooth } from "./curves.ts";
import { el, fade, set, style, svg } from "./dom.ts";
import type { Light } from "./light.ts";
import { sampled } from "./loops.ts";
import { CARD, inset, onBox, type Box } from "./shapes.ts";
import { Plain, measure, type Line } from "./text.ts";
import { pair, wrap } from "./words.ts";

/** Where text beside the coin begins, and how much room it has there. */
export const TEXT = { x: 116, room: 276 };

/** A text over two lines at most; a line break in it always breaks. */
export function twoLines(detail: string | null, room = TEXT.room): string[] {
  if (!detail) return [];
  const width = measure("warnDetail");
  const rows = detail.split("\n").filter(Boolean);
  return rows.length > 1
    ? rows.slice(0, 2).map((row) => wrap(row, 1, room, width)[0] ?? "")
    : pair(detail, room, width);
}

/** The light that runs along a warning's frame once more, while it stands. */
const LOOK = { from: 2, seconds: 1.2 };

/**
 * What every warning has in common, laid over whatever card stands: the ground
 * takes its colour, the words are there at once — readable after 0.2 s — and
 * two lights run from the sign around the card and close the frame, which then
 * stays.
 */
export class Serious {
  readonly colour: Rgb;
  private readonly kit: Kit;
  private readonly tint: HTMLDivElement;
  private readonly words: Plain;
  private looked = false;

  constructor(kit: Kit, clip: Element, words: Element, title: string, detail: string | null, yellow = false) {
    this.kit = kit;
    this.colour = yellow ? kit.colours.warn : kit.colours.live;
    this.tint = el(yellow ? "cb-tint cb-tint-warn" : "cb-tint", clip);
    const rows = twoLines(detail);
    const two = rows.length > 1;
    const quiet = mixRgb(kit.colours.detail, kit.colours.ink, 0.32);
    const lines: Omit<Line, "from">[] = [
      {
        text: wrap(title, 1, TEXT.room, measure("warnTitle"))[0] ?? "",
        font: "warnTitle",
        y: rows.length === 0 ? 56 : two ? 37 : 45.5,
        colour: kit.colours.ink,
      },
      ...rows.map((text, i): Omit<Line, "from"> => ({
        text,
        font: "warnDetail",
        y: (two ? 62 : 70.5) + 16.5 * i,
        colour: quiet,
      })),
    ];
    this.words = new Plain(words, lines, kit.colours, TEXT.x);
  }

  /** `e` seconds after it took over; `tinted` as fast as a card of its own comes. */
  draw(light: Light, e: number, card: Box, tinted: boolean) {
    fade(this.tint, tinted ? part(e, 0, 0.08) : smooth(part(e, 0, 0.15)));
    this.words.draw(part(e, 0.04, 0.16));
    if (e <= 0) return;
    const { colour } = this;
    const { ink } = this.kit.colours;
    const k = 1 - (1 - part(e, 0, 0.3)) ** 2.2;
    const quiet = smooth(part(e, 0.3, 1.2));
    if (k < 1) {
      const full = smooth(part(e, 0.16, 0.3));
      const at = onBox(inset(card));
      for (const way of [-1, 1]) {
        light.trail(
          (q) => at(0.5 + way * 0.5 * k * q),
          1.6,
          (q) => mix(0.12 + 0.88 * q ** 2, 1, full),
          (q) => css(mixRgb(colour, ink, 0.45 * q ** 6 * (1 - full))),
          { glow: 0.55 * part(e, 0, 0.1), glowColour: colour },
        );
      }
      return;
    }
    const alpha = mix(1, 0.45, quiet);
    light.box(inset(card), 1.6, css(colour), {
      alpha,
      glow: mix(0.55, 0.12, quiet) / alpha,
      glowColour: colour,
    });
  }

  /** Once, quietly, for whoever was in the middle of a fight. `start` on the
   *  real clock. */
  look(parent: Element, start: number) {
    if (this.looked) return;
    this.looked = true;
    const { loops, colours } = this.kit;
    const box = svg("svg", { viewBox: "0 0 416 128", class: "cb-layer cb-svg", fill: "none" }, parent);
    const paint = css(mixRgb(this.colour, colours.ink, 0.45));
    const at = onBox(inset(CARD));
    for (const way of [-1, 1]) {
      let d = "";
      for (let i = 0; i <= 120; i++) {
        const [x, y] = at(0.5 + (way * i) / 240);
        d += `${i ? "L" : "M"}${x.toFixed(2)} ${y.toFixed(2)}`;
      }
      // Fainter towards both of its ends: strokes over each other, each
      // shorter than the last.
      for (const [length, alpha, width] of [
        [200, 0.03, 6],
        [180, 0.14, 1.6],
        [130, 0.18, 1.6],
        [70, 0.2, 1.6],
      ]) {
        const line = svg("path", { d, stroke: paint, "stroke-width": width, "stroke-opacity": alpha }, box);
        set(line, { pathLength: 1000 });
        loops.play(
          line,
          sampled(LOOK.seconds, 60, (t) => {
            const m = t / LOOK.seconds;
            const middle = 1000 * smooth(m) - 100;
            const from = Math.max(0, middle - length / 2);
            const to = Math.min(1000, middle + length / 2);
            return {
              strokeDasharray: `${Math.max(0, to - from).toFixed(1)} 3000`,
              strokeDashoffset: (-from).toFixed(1),
              opacity: to > from ? smooth(part(m, 0, 0.2)) * (1 - smooth(part(m, 0.8, 1))) : 0,
            };
          }),
          { start: start + 1000 * LOOK.from, duration: 1000 * LOOK.seconds },
        );
      }
    }
    style(box, { opacity: 1 });
  }
}
