import { REST } from "@/lib/logoMotion";
import { Act, bigGround, leaving, type Frame, type Ground, type Kit } from "../act.ts";
import { css, mixRgb, mixRun, type Rgb } from "../colours.ts";
import { mix, out, part, smooth } from "../curves.ts";
import { style, svg } from "../dom.ts";
import { Switch, sampled } from "../loops.ts";
import { TEXT } from "../serious.ts";
import { C, COIN, circleBox, mixBox, type Box } from "../shapes.ts";
import { QuietTurn, TO_C, coin, drawC, gather, heatAt, warm, type Target } from "../signs.ts";
import { Pulled, measure, type Line } from "../text.ts";
import type { Turn } from "../turns.ts";
import { cut, wrap } from "../words.ts";
import { bigText } from "./clip.ts";
import { threeLines } from "./buffer.ts";

/** The app's own notes: grey signs on the coin, no picture, no hurry. */

const PALE: Rgb = [208, 206, 220];
/** The light becomes the sign, and grey, by then. */
const greyed = (t: number) => smooth(part(t, 0.7, 1));

const later = (lines: Omit<Line, "from">[]): Line[] =>
  lines.map((line, i) => ({ ...line, from: 0.6 + 0.06 * i }));

const middle = (w: number, h: number, r: number, y = COIN.y): Box => ({
  x: COIN.x - w / 2,
  y: y - h / 2,
  w,
  h,
  r,
});

/** The line of a monitor and its foot. */
const LINE = 3;
const SCREENS = {
  /** It grows: the resolution is another one. */
  screenResized: { from: middle(34, 26, 4, 62), to: middle(46, 26, 4, 62) },
  /** It moves on and leaves its outline behind: another screen. */
  screenMoved: { from: middle(34, 26, 4, 62), to: { ...middle(34, 26, 4, 62), x: COIN.x - 9 } },
  /** The game fills it all by itself. */
  consoleBlocked: { from: middle(46, 28, 4, 62), to: middle(46, 28, 4, 62) },
} as const;

/** What has to do with the screen: the light becomes a monitor. */
export class ScreenAct extends Act {
  private readonly text: Pulled;
  private readonly target: Target;

  constructor(kit: Kit, turn: Turn) {
    super(kit, turn);
    const { title, detail } = this.first;
    const [head, ...rows] = threeLines(title, detail, kit.colours);
    const small: Omit<Line, "from"> = {
      ...head,
      font: "smallTitle",
      text: cut(title, TEXT.room, measure("smallTitle")),
      y: head.y + 1,
    };
    this.text = new Pulled(this.words, later([small, ...rows]), kit.colours, COIN.x, TEXT.x);
    this.target = { box: this.screen.from, width: LINE, by: 0.8, gap: 0 };
  }

  private get screen() {
    const { event } = this.first;
    return event === "screenMoved" || event === "consoleBlocked" ? SCREENS[event] : SCREENS.screenResized;
  }

  ground(f: Frame): Ground {
    return bigGround(this.turn, f);
  }

  draw(f: Frame) {
    const { light } = this;
    const { colours } = this.kit;
    const { t, b } = f;
    const { off } = leaving(b);
    const { event } = this.first;
    this.text.draw(t, b);
    light.begin();
    coin(light, colours, t, off);
    if (t < 0.8) gather(light, colours, t, f.card, this.target);
    else {
      const heat = heatAt(t);
      const run = mixRun(warm(colours, heat), PALE, greyed(t));
      const paint = light.diagonal(run, 23);
      const look = { glow: heat * 0.45, glowColour: colours.accent };
      const { from, to } = this.screen;
      const k = smooth(part(t, 0.95, 1.35));
      const box = mixBox(from, to, k);
      const foot = 7 * out(part(t, 0.8, 0.92), 2);
      const base = box.y + box.h + 5;
      if (event === "screenMoved") {
        light.box(from, LINE, css(PALE), { alpha: 0.2 * part(k, 0.1, 0.5) });
      }
      if (event === "consoleBlocked") {
        const fill = smooth(part(t, 0.92, 1.25));
        const inner = mixBox(middle(4, 3, 1, 62), from, fill);
        light.over((g) => {
          g.globalAlpha = part(t, 0.92, 1);
          g.fillStyle = css(PALE);
          g.beginPath();
          g.roundRect(inner.x, inner.y, inner.w, inner.h, inner.r);
          g.fill();
        });
      }
      light.box(box, LINE, paint, look);
      const x = box.x + box.w / 2;
      if (foot > 0) light.line((g) => (g.moveTo(x - foot, base), g.lineTo(x + foot, base)), LINE, paint, look);
    }
    light.end(1 - off);
  }
}

const MOUSE = middle(26, 38, 13);

/** A mouse whose clicks do not get through: its button lights up and goes out
 *  again, and once more while the banner stands. */
export class MouseAct extends Act {
  private readonly text: Pulled;
  private readonly button: SVGElement;
  private readonly clicks: Switch;

  constructor(kit: Kit, turn: Turn) {
    super(kit, turn);
    const { colours, loops } = kit;
    const { title, detail } = this.first;
    const head = wrap(title, 2, TEXT.room, measure("smallTitle"));
    const top = (detail ? 38 : 46) + (head.length > 1 ? 0 : 9);
    const lines: Omit<Line, "from">[] = head.map((text, i) => ({
      text,
      font: "smallTitle",
      y: top + 18.5 * i - 5,
      colour: colours.ink,
      whole: head.length > 1,
    }));
    if (detail) {
      lines.push({
        text: cut(detail, TEXT.room, measure("warnDetail")),
        font: "warnDetail",
        y: top + 18.5 * head.length - 1,
        colour: colours.detail,
      });
    }
    this.text = new Pulled(this.words, later(lines), colours, COIN.x, TEXT.x);
    const { x, y } = COIN;
    this.button = svg(
      "path",
      {
        d: `M${x - 1.8} ${y - 15.8}A11.2 11.2 0 0 0 ${x - 11.2} ${y - 6}V${y - 2.5}H${x - 1.8}Z`,
        fill: css(colours.bright),
        opacity: 0,
      },
      this.layer(),
    );
    this.clicks = new Switch(() => {
      // Sharply on, slowly out; the second time weaker.
      const click = (from: number, strength: number) =>
        loops.play(
          this.button,
          sampled(0.45, 30, (t) => ({
            opacity: strength * (t < 0.15 ? out(t / 0.15, 2) : 1 - smooth(part(t, 0.15, 0.45))),
          })),
          { start: this.when(from), duration: 450 },
        );
      const stops = [click(0.95, 1), click(2.4, 0.5)];
      return () => stops.forEach((stop) => stop());
    });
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
    this.clicks.set(!f.still && t >= 0.9);
    style(this.button.parentNode as SVGElement, { opacity: 1 - off });
    light.begin();
    coin(light, colours, t, off);
    if (t < 0.8) {
      gather(light, colours, t, f.card, { box: { ...MOUSE, r: 12.99 }, width: LINE, by: 0.8, gap: 0 });
    } else {
      const heat = heatAt(t);
      const run = mixRun(warm(colours, heat), PALE, greyed(t));
      light.box(MOUSE, LINE, light.diagonal(run, 19), { glow: heat * 0.45, glowColour: colours.accent });
      const wheel = 6 * out(part(t, 0.8, 0.95), 2);
      const { x, y } = COIN;
      light.polyline([[x, y - 10], [x, y - 10 + wheel]], 2.5, mixRgb(colours.mark[0], PALE, greyed(t)), {
        alpha: part(t, 0.8, 0.84),
      });
    }
    light.end(1 - off);
  }
}

/** ClippiBoy goes on running: its own logo, whose C turns once — and in the end
 *  it is as small as in the tray. */
export class LogoAct extends Act {
  private readonly text: Pulled;
  private readonly quiet: QuietTurn;

  constructor(kit: Kit, turn: Turn) {
    super(kit, turn);
    const { lines } = bigText(this.first, kit, TEXT.room, { from: 0.6 });
    this.text = new Pulled(this.words, lines, kit.colours, COIN.x, TEXT.x);
    this.quiet = new QuietTurn(kit.loops, kit.colours, this.layer(), (t) => this.when(t));
  }

  /** How small the coin has become. */
  private shrunk(b: number) {
    return mix(1, 16 / COIN.d, smooth(part(b, 0.2, 0.44)));
  }

  ground(f: Frame): Ground {
    const ground = bigGround(this.turn, f, circleBox(COIN.x, COIN.y, (COIN.d / 2) * this.shrunk(f.b)));
    return { ...ground, opacity: ground.opacity > 0 && f.b > 0 ? 1 - smooth(part(f.b, 0.36, 0.48)) : ground.opacity };
  }

  draw(f: Frame) {
    const { light } = this;
    const { colours } = this.kit;
    const { t, b } = f;
    const size = this.shrunk(b);
    this.text.draw(t, b);
    const once = this.quiet.set(!f.drawn, this.turn.leave);
    light.begin();
    if (b > 0) {
      const { x, y } = COIN;
      light.disc(colours, size, x, y, 1);
      light.arc(x, y, C.r * size, 40, 320, C.w * size, colours.mark);
      light.play(colours, 1, 1, size);
    } else {
      coin(light, colours, t, 0);
      if (t < TO_C.by) gather(light, colours, t, f.card, TO_C);
      else if (!once) drawC(light, colours, t, REST);
      light.play(colours, mix(0.5, 1, out(part(t, 0.68, 0.96))), smooth(part(t, 0.68, 0.8)));
    }
    light.end(1 - smooth(part(b, 0.36, 0.48)));
  }
}

