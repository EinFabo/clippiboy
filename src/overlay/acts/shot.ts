import { Act, bigGround, leaving, type Frame, type Ground, type Kit } from "../act.ts";
import { mixRgb } from "../colours.ts";
import { mix, out, part, smooth } from "../curves.ts";
import { style, svg } from "../dom.ts";
import { Switch, sampled } from "../loops.ts";
import { TEXT } from "../serious.ts";
import { COIN } from "../shapes.ts";
import { coin, gather, gradient, heatAt, warm, type Target } from "../signs.ts";
import { Pulled } from "../text.ts";
import type { Turn } from "../turns.ts";
import { Result, bigText } from "./clip.ts";

/** The finder: a little frame, of which the four corners are left. */
const FINDER = { w: 46, h: 34, r: 7, leg: 11, line: 3.5 };
const TO_FINDER: Target = {
  box: { x: COIN.x - 23, y: COIN.y - 17, w: FINDER.w, h: FINDER.h, r: FINDER.r },
  width: FINDER.line,
  by: 0.86,
  gap: 0,
};
/** It opens from here, and stands. */
const OPENS = 0.8;
const STANDS = 0.94;
const SAID_FROM = 0.95;
/** While the picture is being taken it opens and closes like an autofocus. */
const FOCUS_S = 1.6;
const focus = (t: number) => 2 * Math.sin((Math.PI * Math.max(0, t)) / FOCUS_S) ** 2;
/** Without a picture it does so once, so that something lives. */
const TWITCH = { from: 1.75, seconds: 0.8 };

/** Its corners, each `lx` and `ly` long; at half the side they are a closed
 *  box. `by` is how far they have moved inwards. */
function corners(by: number, lx = FINDER.leg, ly = FINDER.leg): string {
  const [x, y] = [FINDER.w / 2 - by, FINDER.h / 2 - by];
  const { r } = FINDER;
  let d = "";
  for (const [a, b] of [
    [-1, -1],
    [1, -1],
    [1, 1],
    [-1, 1],
  ]) {
    const at = (dx: number, dy: number) => `${(COIN.x + a * dx).toFixed(2)} ${(COIN.y + b * dy).toFixed(2)}`;
    d +=
      `M${at(x, y - ly)}L${at(x, y - r)}A${r} ${r} 0 0 ${a === b ? 1 : 0} ${at(x - r, y)}` +
      `L${at(x - lx, y)}`;
  }
  return d;
}

/**
 * The screenshot: the light becomes a finder. It snaps when the picture is
 * there, and the picture opens like a shutter — and keeps still, being a photo.
 */
export class ShotAct extends Act {
  private waiting: Pulled | null = null;
  private result: Result | null = null;
  private over = -1;
  private readonly finder: SVGElement;
  private readonly seeking: Switch;
  private readonly twitch: Switch;

  constructor(kit: Kit, turn: Turn) {
    super(kit, turn);
    const box = this.layer();
    this.finder = svg(
      "path",
      {
        d: corners(0),
        stroke: gradient(box, kit.colours.mark, FINDER.w / 2, COIN.x, COIN.y),
        "stroke-width": FINDER.line,
        "stroke-linecap": "round",
        "stroke-linejoin": "round",
      },
      box,
    );
    const play = (seconds: number, start: number, rounds: number) =>
      kit.loops.play(
        this.finder,
        sampled(seconds, 30, (t) => ({ d: `path("${corners(2 * Math.sin((Math.PI * t) / seconds) ** 2)}")` })),
        { start, duration: 1000 * seconds, rounds },
      );
    this.seeking = new Switch(() => play(FOCUS_S, this.sinceBuilt(STANDS), Infinity));
    this.twitch = new Switch(() => play(TWITCH.seconds, this.after(TWITCH.from), 1));
    this.follow(turn);
  }

  follow(turn: Turn) {
    super.follow(turn);
    const { kit } = this;
    // The picture came before anything was said of taking it.
    if (this.waiting && turn.steps[0].banner.event !== "shotTaking") {
      this.waiting.box.remove();
      this.waiting = null;
    }
    turn.steps.forEach(({ banner }, i) => {
      if (banner.event === "shotTaking") {
        // The picture is mostly there before this would come out.
        const { lines } = bigText(banner, kit, TEXT.room, { from: SAID_FROM, dur: 0.5 });
        this.waiting ??= new Pulled(this.words, lines, kit.colours, COIN.x, TEXT.x);
      } else if (this.over < 0) {
        this.over = i;
        this.result = new Result(this, banner, "shutter", { from: 0, dur: 0.46 });
      }
    });
  }

  /** The result counts from here, on the clock of its step: alone, the finder
   *  has to be there first. */
  private get from() {
    return this.over === 0 ? STANDS : 0;
  }

  private after(t: number) {
    return this.when(this.from + t, this.over);
  }

  ground(f: Frame): Ground {
    return bigGround(this.turn, f);
  }

  draw(f: Frame) {
    const { light, kit, over, turn } = this;
    const { colours } = kit;
    const { t, b, now } = f;
    const e = over < 0 ? -1 : this.since(over, now) - this.from;
    const { off } = leaving(b);
    this.waiting?.draw(this.since(0, now), over < 0 ? b : 0, 1 - smooth(part(e, 0, 0.12)));
    this.result?.draw(f, e, this.after(0.06), this.after(1));

    const seeks = !f.drawn && over < 0;
    const twitches =
      !f.drawn && this.result?.picture.ready === false && this.after(TWITCH.from + TWITCH.seconds) < turn.leave;
    this.seeking.set(seeks);
    this.twitch.set(twitches);
    style(this.finder, { visibility: seeks || twitches ? "visible" : "hidden" });

    light.begin();
    coin(light, colours, t, off);
    if (t < OPENS) gather(light, colours, t, f.card, TO_FINDER);
    else {
      const heat = heatAt(t);
      const run = warm(colours, heat);
      if (!seeks && !twitches) {
        // Wherever the autofocus was, it lets go of the corners and snaps.
        const sought = over === 0 || f.still ? 0 : focus(Math.min(this.since(0, now), this.pressed()) - STANDS);
        const by = 3 * Math.sin(Math.PI * part(e, 0, 0.2)) + sought * (1 - smooth(part(e, 0, 0.2)));
        const open = smooth(part(t, OPENS, STANDS));
        const legs = [FINDER.w / 2 - by, FINDER.h / 2 - by].map((side) => mix(side, FINDER.leg, open));
        light.line(new Path2D(corners(by, legs[0], legs[1])), FINDER.line, light.diagonal(run, FINDER.w / 2), {
          glow: heat * 0.45,
          glowColour: colours.accent,
        });
      }
      const dot = 3.5 * out(part(t, 0.84, 1.04));
      light.dot(COIN.x, COIN.y, dot, mixRgb(colours.mark[1], colours.hot, 0.25 + 0.75 * heat));
    }
    light.end(1 - off);
  }

  /** The time the result came, on the banner's own clock. */
  private pressed() {
    return this.over > 0 ? this.since(0, this.turn.steps[this.over].at) : Infinity;
  }

  busy(now: number) {
    return this.result?.picture.busy(now) ?? false;
  }
}
