import { Act, bigGround, leaving, type Frame, type Ground, type Kit } from "../act.ts";
import { css, flat, mixRgb, mixRun, type Rgb } from "../colours.ts";
import { mix, out, part, smooth } from "../curves.ts";
import { el, fade, style, svg } from "../dom.ts";
import type { Light } from "../light.ts";
import { Switch, sampled, type Loops } from "../loops.ts";
import { TEXT, twoLines } from "../serious.ts";
import { COIN, inset, onBox, onCircle } from "../shapes.ts";
import { coin, gather, heatAt, toRing, warm } from "../signs.ts";
import { Plain, Pulled, measure, type Line } from "../text.ts";
import type { Turn } from "../turns.ts";
import { wrap } from "../words.ts";
import { bigText } from "./clip.ts";

/** The replay buffer's sign: a thin ring with an arrow against the clock — the
 *  rewind everybody knows from players — and in it how much is kept. */
const RING = { r: 19.5, width: 3.5 };
/** The arrow stands on top, the ring ends on the left of it. */
const HEAD = -90;
const TAIL = 210;
const RING_LONG = TAIL - HEAD - 1;
const EMPTY_RING: Rgb = [82, 80, 94];

function arrow(light: Light, at: number, size: number, colour: Rgb, alpha = 1) {
  if (size <= 0 || alpha <= 0) return;
  const { x, y } = COIN;
  const points = [
    onCircle(x, y, RING.r + 5 * size, at + 1),
    onCircle(x, y, RING.r - 5 * size, at + 1),
    onCircle(x, y, RING.r + 0.4, at - 24 * size),
  ];
  light.over((g) => {
    g.globalAlpha = alpha;
    g.lineJoin = "round";
    g.lineWidth = 1.6 * size;
    g.fillStyle = g.strokeStyle = css(colour);
    g.beginPath();
    points.forEach(([px, py], i) => (i ? g.lineTo(px, py) : g.moveTo(px, py)));
    g.closePath();
    g.fill();
    g.stroke();
  });
}

/** The seconds in the ring. */
function number(parent: Element, seconds: number | null): HTMLDivElement {
  return el("cb-line cb-number", parent, seconds === null ? "" : String(seconds));
}

/** A piece of light that keeps going round the ring, against the clock: the
 *  buffer makes its rounds. Off the ring's gap, where the arrow is. */
const GLINT_S = 3;
class Glint {
  private readonly parent: SVGElement;
  private readonly box: SVGElement;
  private readonly going: Switch;

  constructor(loops: Loops, parent: SVGElement, colour: Rgb, ink: Rgb, start: () => number) {
    this.parent = parent;
    this.box = svg("g", {}, parent);
    const { x, y } = COIN;
    // From the tail back to the head, so that it runs the way the arrow points.
    const points: string[] = [];
    for (let deg = TAIL; deg >= HEAD + 1; deg -= 3) {
      points.push(onCircle(x, y, RING.r, deg).map((v) => v.toFixed(2)).join(" "));
    }
    const strokes = [
      { length: 40, alpha: 0.2 },
      { length: 28, alpha: 0.32 },
      { length: 15, alpha: 0.55 },
    ].map(({ length, alpha }) => ({
      length,
      line: svg(
        "path",
        {
          d: `M${points.join("L")}`,
          stroke: css(mixRgb(colour, ink, 0.86)),
          "stroke-width": RING.width,
          "stroke-opacity": alpha,
          pathLength: RING_LONG,
        },
        this.box,
      ),
    }));
    this.going = new Switch(() => {
      const stops = strokes.map(({ line, length }) =>
        loops.play(
          line,
          sampled(GLINT_S, 30, (t) => {
            const middle = ((278 + (360 * t) / GLINT_S) % 360) - 30;
            const from = Math.max(0, middle - length / 2);
            const to = Math.min(RING_LONG, middle + length / 2);
            return { strokeDasharray: `${Math.max(0, to - from).toFixed(1)} 2000`, strokeDashoffset: (-from).toFixed(1) };
          }),
          { start: start(), duration: 1000 * GLINT_S, rounds: Infinity },
        ),
      );
      stops.push(
        loops.play(this.box, sampled(0.4, 30, (t) => ({ opacity: smooth(t / 0.4) })), {
          start: start(),
          duration: 400,
        }),
      );
      return () => stops.forEach((stop) => stop());
    });
  }

  set(on: boolean, off: number) {
    this.going.set(on);
    style(this.parent, { visibility: on ? "visible" : "hidden", opacity: 1 - off });
  }
}

const TO_BUFFER = toRing(RING.r, RING.width, 0.8);
const STANDS = 0.78;

/** Replay buffer running. */
export class BufferOnAct extends Act {
  private readonly text: Pulled;
  private readonly seconds: HTMLDivElement;
  private readonly glint: Glint;

  constructor(kit: Kit, turn: Turn) {
    super(kit, turn);
    const { colours } = kit;
    const { lines } = bigText(this.first, kit, TEXT.room, { from: 0.6 });
    this.text = new Pulled(this.words, lines, colours, COIN.x, TEXT.x);
    this.seconds = number(this.root, this.first.seconds);
    this.glint = new Glint(kit.loops, this.layer(), colours.ok, colours.ink, () => this.sinceBuilt(1.1));
  }

  ground(f: Frame): Ground {
    return bigGround(this.turn, f);
  }

  draw(f: Frame) {
    const { light } = this;
    const { colours } = this.kit;
    const { t, b } = f;
    const { off } = leaving(b);
    this.text.draw(t, b);
    fade(this.seconds, smooth(part(t, 0.84, 1)) * (1 - off));
    this.glint.set(!f.still && t >= 1.1 && off < 1, off);

    light.begin();
    coin(light, colours, t, off);
    if (t < STANDS) gather(light, colours, t, f.card, TO_BUFFER);
    else {
      const open = smooth(part(t, STANDS, 0.9));
      const green = smooth(part(t, 0.7, 1));
      const heat = heatAt(t);
      const run = mixRun(warm(colours, heat), colours.ok, green);
      const head = mix(-120, HEAD, open);
      light.arc(COIN.x, COIN.y, RING.r, head, mix(240, TAIL, open), RING.width, run, {
        glow: heat * 0.45,
        glowColour: mixRgb(colours.accent, colours.ok, green),
      });
      arrow(light, head, out(part(t, 0.84, 1), 3), run[1]);
    }
    light.end(1 - off);
  }
}

/** Replay buffer off: the same, wound back. The light retreats along the edge
 *  and the ring empties with it; nothing moves after that — it is off. */
export class BufferOffAct extends Act {
  private readonly text: Plain;
  private readonly seconds: HTMLDivElement;

  constructor(kit: Kit, turn: Turn) {
    super(kit, turn);
    const { lines } = bigText(this.first, kit, TEXT.room, { from: 0 });
    this.text = new Plain(this.words, lines, kit.colours, TEXT.x);
    this.seconds = number(this.root, this.first.seconds);
  }

  ground(f: Frame): Ground {
    return bigGround(this.turn, f);
  }

  draw(f: Frame) {
    const { light } = this;
    const { colours } = this.kit;
    const { t, b } = f;
    const { off } = leaving(b);
    const there = part(t, 0, 0.12);
    const k = smooth(part(t, 0.14, 0.62));
    const full = 1 - smooth(part(t, 0.3, 0.55));
    this.text.draw(smooth(part(t, 0.16, 0.34)) * (1 - smooth(part(b, 0, 0.16))));
    fade(this.seconds, full * there * (1 - off));

    light.begin();
    light.disc(colours, mix(1, 0.85, off), COIN.x, COIN.y, there);
    light.arc(COIN.x, COIN.y, RING.r, 0, 360, 2.25, flat(EMPTY_RING), { alpha: smooth(part(t, 0.14, 0.4)) });
    const at = mix(HEAD, TAIL, k);
    const left = 1 - smooth(part(k, 0.85, 1));
    if (left > 0) {
      light.arc(COIN.x, COIN.y, RING.r, at, TAIL, RING.width, flat(colours.ok), { alpha: left });
      arrow(light, at, full, colours.ok);
    }
    if (k < 1) {
      const on = onBox(inset(f.card));
      const points = Array.from({ length: 161 }, (_, i) => on(((1 - k) * i) / 160));
      light.polyline(points, 1.6, colours.hot, {
        alpha: 1 - smooth(part(k, 0.8, 1)),
        glow: 0.8,
        glowColour: colours.accent,
      });
    }
    light.end((1 - off) * there);
  }
}

/** Title and up to two lines beside the coin. */
export function threeLines(title: string, detail: string | null, colours: Kit["colours"]): Omit<Line, "from">[] {
  const rows = twoLines(detail);
  const two = rows.length > 1;
  return [
    {
      text: wrap(title, 1, TEXT.room, measure("title"))[0] ?? "",
      font: "title",
      y: rows.length === 0 ? 55.5 : two ? 36 : 45,
      colour: colours.ink,
    },
    ...rows.map((text, i): Omit<Line, "from"> => ({
      text,
      font: "warnDetail",
      y: (two ? 61.5 : 70) + 16.5 * i,
      colour: colours.detail,
      whole: two,
    })),
  ];
}

/** Buffer restarted: the ring empties and fills anew. Quieter than switching
 *  it on — whatever was wrong is over. */
export class BufferBackAct extends Act {
  private readonly text: Plain;
  private readonly seconds: HTMLDivElement;
  private readonly glint: Glint;

  constructor(kit: Kit, turn: Turn) {
    super(kit, turn);
    const { colours } = kit;
    const { title, detail, seconds } = this.first;
    this.text = new Plain(this.words, threeLines(title, detail, colours), colours, TEXT.x);
    this.seconds = number(this.root, seconds);
    this.glint = new Glint(kit.loops, this.layer(), colours.ok, colours.ink, () => this.sinceBuilt(1.2));
  }

  ground(f: Frame): Ground {
    return bigGround(this.turn, f);
  }

  draw(f: Frame) {
    const { light } = this;
    const { colours } = this.kit;
    const { t, b } = f;
    const { off } = leaving(b);
    const there = part(t, 0, 0.12);
    this.text.draw(smooth(part(t, 0.16, 0.34)) * (1 - smooth(part(b, 0, 0.16))));
    fade(this.seconds, smooth(part(t, 0.84, 1)) * (1 - off));
    this.glint.set(!f.still && t >= 1.2 && off < 1, off);

    light.begin();
    light.disc(colours, mix(1, 0.85, off), COIN.x, COIN.y, there);
    light.arc(COIN.x, COIN.y, RING.r, 0, 360, 2.25, flat(EMPTY_RING), {
      alpha: there * (1 - smooth(part(t, 0.85, 1))),
    });
    const { x, y } = COIN;
    if (t < 0.5) {
      const from = mix(HEAD, TAIL, smooth(part(t, 0.15, 0.45)));
      light.arc(x, y, RING.r, from, TAIL, RING.width, flat(colours.detail), {
        alpha: there * (1 - smooth(part(t, 0.38, 0.45))),
      });
    } else {
      const k = smooth(part(t, 0.5, 1));
      const from = mix(TAIL, HEAD, k);
      const colour = mixRgb(colours.detail, colours.ok, smooth(part(k, 0, 0.7)));
      light.arc(x, y, RING.r, from, TAIL, RING.width, flat(colour), { alpha: part(t, 0.5, 0.54) });
      arrow(light, from, out(part(t, 0.84, 1), 3), colour);
    }
    const quiet = 0.5 * (1 - smooth(part(t, 0.36, 0.7)));
    light.lap(f.card, smooth(part(t, 0.02, 0.34)), smooth(part(t, 0.2, 0.34)), colours, quiet);
    light.end(1 - off);
  }
}

