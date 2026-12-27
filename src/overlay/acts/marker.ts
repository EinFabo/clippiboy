import { Act, gone, type Frame, type Ground, type Kit } from "../act.ts";
import { css, mixRgb } from "../colours.ts";
import { part, smooth } from "../curves.ts";
import { set, style, svg } from "../dom.ts";
import { halfCard } from "../shapes.ts";
import { Plain, measure } from "../text.ts";
import type { Turn } from "../turns.ts";
import { answerLine, cut } from "../words.ts";
import { FACE } from "./friend.ts";

/** How far the mark wanders while the banner stands. */
const DRIFT = 4;

/**
 * Moment marked: a line and a stroke on it — the marker on the buffer, as it
 * will stand on the console's timeline. It comes in the middle of a fight and
 * is the quietest of all: no round of light, and no show at the end. The stroke
 * wanders to the left, because the buffer runs on.
 */
export class MarkerAct extends Act {
  private readonly text: Plain;
  private readonly line: SVGElement;
  private readonly mark: SVGElement;
  private readonly gap: SVGElement;
  private readonly stroke: SVGElement;
  private readonly y: number;

  constructor(kit: Kit, turn: Turn) {
    super(kit, turn);
    const { colours } = kit;
    const { title, detail, hotkey, corner } = this.first;
    const top = halfCard(corner).y;
    this.y = top + 32;
    const room = 392 - FACE.text;
    this.text = new Plain(
      this.words,
      [
        { text: cut(title, room, measure("name")), font: "name", y: top + (detail ? 15.5 : 25), colour: colours.ink },
        ...(detail
          ? [
              {
                text: answerLine(detail, hotkey, room, measure("note")),
                font: "note" as const,
                y: top + 37,
                colour: colours.detail,
                hotkey,
              },
            ]
          : []),
      ],
      colours,
      FACE.text,
    );
    const box = this.layer();
    set(box, { "stroke-linecap": "round" });
    this.line = svg("path", { "stroke-width": 2 }, box);
    this.mark = svg("g", {}, box);
    this.gap = svg("path", { stroke: css(colours.card), "stroke-width": 7, "stroke-linecap": "butt" }, this.mark);
    this.stroke = svg("path", { "stroke-width": 3 }, this.mark);
    if (turn.still) return;
    const start = this.when(0.38);
    const duration = Math.max(500, turn.leave + 240 - start);
    kit.loops.play(this.mark, [{ transform: "none" }, { transform: `translateX(-${DRIFT}px)` }], {
      start,
      duration,
      steps: DRIFT * 5,
    });
  }

  ground(f: Frame): Ground {
    const opacity = this.turn.entry === "fresh" ? part(f.t, 0, 0.12) : 1;
    return { box: halfCard(this.first.corner), opacity: opacity * gone(f.b), scale: 1 };
  }

  draw(f: Frame) {
    const { t, b } = f;
    const { bright, hot, grey } = this.kit.colours;
    const { y } = this;
    this.text.draw(smooth(part(t, 0.1, 0.28)));
    const drawn = smooth(part(t, 0.06, 0.26));
    const up = smooth(part(t, 0.22, 0.38));
    const quiet = mixRgb(grey, this.kit.colours.detail, 0.25);
    set(this.line, {
      d: `M32 ${y}H${(32 + 28 * drawn).toFixed(2)}`,
      stroke: css(mixRgb(bright, quiet, smooth(part(t, 0.24, 0.44)))),
    });
    style(this.line, { opacity: part(t, 0.06, 0.09) });
    set(this.gap, { d: `M53 ${y - 2}V${y + 2}` });
    style(this.gap, { opacity: up });
    const half = (6.5 * up).toFixed(2);
    set(this.stroke, {
      d: `M53 ${y}m0 -${half}V${(y + Number(half)).toFixed(2)}`,
      stroke: css(mixRgb(hot, bright, smooth(part(t, 0.3, 0.7)))),
    });
    style(this.stroke, { opacity: part(t, 0.22, 0.25) });
    style(this.root, { opacity: gone(b) });
  }
}
