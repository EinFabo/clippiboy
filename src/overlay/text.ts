import { css, mixRgb, type Colours, type Rgb } from "./colours.ts";
import { part, pull, smooth } from "./curves.ts";
import { el, fade, style } from "./dom.ts";
import { letters, oneByOne, pieces } from "./words.ts";

/** The kinds of lines there are: size, weight and spacing, as in the CSS. */
const FONTS = {
  title: { size: 17, weight: 600, spacing: -0.01 },
  smallTitle: { size: 15, weight: 600, spacing: -0.01 },
  detail: { size: 12.5, weight: 450, spacing: 0 },
  warnTitle: { size: 16, weight: 600, spacing: -0.01 },
  warnDetail: { size: 12, weight: 450, spacing: 0 },
  name: { size: 14, weight: 600, spacing: -0.005 },
  note: { size: 12, weight: 450, spacing: 0 },
} as const;
export type Font = keyof typeof FONTS;

let ruler: CanvasRenderingContext2D | null = null;

/** How wide text in this font comes out. */
export function measure(font: Font): (text: string) => number {
  const { size, weight, spacing } = FONTS[font];
  return (text) => {
    ruler ??= document.createElement("canvas").getContext("2d")!;
    ruler.font = `${weight} ${size}px ${getComputedStyle(document.body).fontFamily}`;
    ruler.letterSpacing = `${spacing * size}px`;
    return ruler.measureText(text).width;
  };
}

export interface Line {
  text: string;
  font: Font;
  /** Its upper edge, in px of the window. */
  y: number;
  colour: Rgb;
  /** Set off in white. */
  hotkey?: string | null;
  /** Second at which it begins to come out, and how long that takes. */
  from: number;
  dur?: number;
  /** It moves as a whole, however short: one of several lines that go on from
   *  each other. */
  whole?: boolean;
}

function write(line: Line, parent: Element, x: number): HTMLDivElement {
  const made = el(`cb-line cb-${line.font}`, parent);
  style(made, { left: x, top: line.y });
  return made;
}

/**
 * Lines that are drawn out from behind the sign, and go back behind it at the
 * end — letter by letter, the last one first, or as a whole (`oneByOne`).
 */
export class Pulled {
  readonly box: HTMLDivElement;
  private readonly rows: { line: Line; parts: { el: HTMLElement; colour: Rgb; way: number }[] }[];
  private readonly lilac: Rgb;

  /** They come out at `edge` and stand from `x` on. */
  constructor(parent: Element, lines: Line[], colours: Colours, edge: number, x: number) {
    this.lilac = colours.lilac;
    this.box = el("cb-cut", parent);
    style(this.box, { left: edge, width: 404 - edge });
    this.rows = lines.map((line) => {
      const row = write(line, this.box, x - edge);
      const split = !line.whole && !line.hotkey && oneByOne(line.text);
      const texts = split
        ? letters(line.text).map((text) => ({ text: text === " " ? " " : text, strong: false }))
        : pieces(line.text, line.hotkey ?? null);
      const parts = texts.map(({ text, strong }) => {
        const span = document.createElement("span");
        span.textContent = text;
        if (strong) span.className = "cb-strong";
        row.append(span);
        return { el: span, colour: strong ? colours.ink : line.colour, way: 0 };
      });
      // How far each has to go to be behind the sign.
      const ends = split ? parts.map((one) => one.el.offsetLeft + one.el.offsetWidth) : [];
      parts.forEach((one, i) => (one.way = x - edge + 4 + (split ? ends[i] : row.offsetWidth)));
      return { line, parts };
    });
  }

  /** `t` on the clock the lines' `from` counts on, `back` the seconds since the
   *  banner began to leave. */
  draw(t: number, back = 0, opacity = 1) {
    fade(this.box, opacity);
    if (opacity <= 0) return;
    for (const { line, parts } of this.rows) {
      const { from, dur = 0.56 } = line;
      const alone = parts.length <= 3;
      parts.forEach(({ el: span, colour, way }, i) => {
        const q = alone ? 0 : i / parts.length;
        const start = from + (alone ? 0 : 0.16 * (1 - q));
        const out = pull(part(t, start, start + dur)) * (1 - smooth(part(back, 0.05 * q, 0.05 * q + 0.2)));
        style(span, {
          transform: out >= 1 ? "none" : `translateX(${(-way * (1 - out)).toFixed(2)}px)`,
          color: css(mixRgb(this.lilac, colour, smooth(part(out, 0.5, 1)))),
        });
      });
    }
  }
}

/** Lines that are simply there. */
export class Plain {
  readonly box: HTMLDivElement;

  constructor(parent: Element, lines: Omit<Line, "from">[], colours: Colours, x: number) {
    this.box = el("cb-layer", parent);
    for (const line of lines) {
      const row = write({ ...line, from: 0 }, this.box, x);
      for (const { text, strong } of pieces(line.text, line.hotkey ?? null)) {
        const span = document.createElement("span");
        span.textContent = text;
        if (strong) span.className = "cb-strong";
        span.style.color = css(strong ? colours.ink : line.colour);
        row.append(span);
      }
    }
  }

  draw(opacity: number) {
    fade(this.box, opacity);
  }
}
