import { REST } from "@/lib/logoMotion";
import { Act, bigGround, coming, gone, leaving, type Frame, type Ground, type Kit } from "../act.ts";
import { css, mixRgb, mixRun } from "../colours.ts";
import { breath, mix, out, part, pull, smooth } from "../curves.ts";
import { el, fade, style, svg } from "../dom.ts";
import { Switch, sampled } from "../loops.ts";
import { Serious, TEXT } from "../serious.ts";
import { C, CARD, COIN, mixBox } from "../shapes.ts";
import {
  QuietTurn,
  between,
  coin,
  cross,
  drawC,
  gather,
  heatAt,
  runningCircle,
  toRing,
  warm,
} from "../signs.ts";
import { Pulled } from "../text.ts";
import { actOf, folding, type Turn } from "../turns.ts";
import { Result, bigText } from "./clip.ts";

/** The light becomes a ring, and the ring fills up inwards to the red dot. */
const TO_RING = toRing(14, 4, 0.74);
const DOT_R = 16;
const FILLS = 0.72;
/** The red light beats like the badge it turns into. */
export const BEAT_S = 1.4;
/** How far it dims: on the card, and in the badge. */
const LOW = { card: 0.55, badge: 0.25 };
export const beat = (ms: number, low = LOW.badge) => 1 - (1 - low) * breath(ms / 1000, BEAT_S);
/** In 16 steps: the badge stands for as long as the recording runs. */
export const beating = (low = LOW.badge) =>
  sampled(BEAT_S, 16 / BEAT_S, (t) => ({ opacity: beat(t * 1000, low).toFixed(3) }));

/** The coin's rim counts what is written. */
const RIM = { r: 37.5, width: 3, pale: 0.6 };
/** The core reports about twice a second (`Count` in logoMotion.ts). */
const REPORT_S = 0.62;
/** Without a number a piece of light goes round there. */
const ROUND = { seconds: 1.6, length: 72 };

/** Where "Saving recording…" begins when no recording card stood before it. */
const ALONE = 0.5;
const CLOCK = { right: 388, size: 15, small: 13 };

/**
 * A recording from its start to its clip. The red light goes on and the time
 * counts; the card folds up into the REC badge and opens out of it again; the
 * dot becomes a stop square while the rim counts, and the full rim pulls
 * together into the C.
 */
export class RecordingAct extends Act {
  private started: Pulled | null = null;
  private saving: Pulled | null = null;
  private percent: HTMLDivElement | null = null;
  private result: Result | null = null;
  private failed: Serious | null = null;
  /** The steps, -1 where there is none. */
  private stop = -1;
  private over = -1;
  private readonly dark: HTMLDivElement;
  private readonly clock: HTMLDivElement;
  private readonly rec: HTMLDivElement;
  private readonly lamp: SVGElement;
  private readonly rim: SVGElement;
  private readonly round: SVGElement;
  private readonly beats: Switch;
  private readonly rounds: Switch;
  private readonly quiet: QuietTurn;
  private stopRim: (() => void) | null = null;

  constructor(kit: Kit, turn: Turn) {
    super(kit, turn);
    const { colours, loops, running } = kit;
    this.dark = el("cb-dark", this.clip);
    const box = this.layer();
    this.lamp = svg("circle", { cx: COIN.x, cy: COIN.y, r: DOT_R, fill: css(colours.live) }, box);
    const pale = mixRun(colours.mark, colours.mark[0], RIM.pale);
    this.rim = runningCircle(box, pale, { ...RIM, from: -90 });
    this.round = runningCircle(box, pale, { ...RIM, from: -90 });
    this.quiet = new QuietTurn(loops, colours, box, (t) => this.when(t, this.over));
    this.clock = el("cb-line cb-clock", this.root);
    this.rec = el("cb-line cb-rec", this.root, "REC");
    for (const one of [this.lamp, this.rim, this.round]) style(one, { visibility: "hidden" });
    if (turn.steps[0].banner.event === "recordingStarted") running.beat = this.sinceBuilt(1);
    this.beats = new Switch(() =>
      loops.play(this.lamp, beating(LOW.card), { start: running.beat, duration: 1000 * BEAT_S, rounds: Infinity }),
    );
    this.rounds = new Switch(() =>
      loops.play(
        this.round,
        sampled(ROUND.seconds, 60, (t) => {
          const from = (360 * t) / ROUND.seconds;
          return between(from, from + ROUND.length);
        }),
        { start: turn.start, duration: 1000 * ROUND.seconds, rounds: Infinity },
      ),
    );
    this.follow(turn);
  }

  follow(turn: Turn) {
    super.follow(turn);
    const { kit } = this;
    turn.steps.forEach(({ banner }, i) => {
      if (banner.event === "recordingStarted") {
        const { lines } = bigText(banner, kit, CLOCK.right - 60 - TEXT.x, { from: 0.6 });
        this.started ??= new Pulled(this.words, lines, kit.colours, COIN.x, TEXT.x);
      } else if (banner.event === "recordingSaving") {
        if (this.saving) return;
        this.stop = i;
        // It comes out of the badge as fast as the card opens.
        const [line] = bigText(banner, kit, TEXT.room, { from: 0.24, dur: 0.42 }).lines;
        this.saving = new Pulled(this.words, [{ ...line, y: 45 }], kit.colours, COIN.x, TEXT.x);
        this.percent = el("cb-line cb-detail cb-percent", this.saving.box);
        style(this.percent, { left: TEXT.x - COIN.x, top: 70 });
        this.report(kit.now());
      } else if (this.over < 0) {
        this.over = i;
        if (actOf(banner.event) === "warning") {
          this.failed = new Serious(kit, this.clip, this.words, banner.title, banner.detail);
        } else {
          this.result = new Result(this, banner, "slide", { from: 0, dur: 0.46 });
        }
      }
    });
  }

  /** A new number from the core: the rim goes on to it. */
  report(now: number) {
    const { written, share } = this.kit.running;
    if (!this.percent || this.over >= 0 || share === null) return;
    this.percent.textContent = `${Math.floor(100 * share)} %`;
    this.stopRim?.();
    this.stopRim = this.kit.loops.play(
      this.rim,
      sampled(REPORT_S, 30, (t) => between(0, 360 * (written.at(now + 1000 * t) ?? 0))),
      { start: now, duration: 1000 * REPORT_S },
    );
  }

  /** How far it is folded up into the badge, and what that hides. */
  private folded(now: number) {
    const { turn, stop } = this;
    const badge = turn.entry === "badge";
    const opened = stop < 0 ? -1 : badge ? this.since(0, now) : this.since(stop, now);
    const until = !badge && stop >= 0 ? Math.min(now, turn.steps[stop].at) : now;
    const a = turn.fold === null ? -1 : (until - turn.fold) / 1000;
    const shut = (from: number, to: number) => (badge ? 1 : smooth(part(a, from, to)));
    const open = (from: number, to: number) => smooth(part(opened, from, to));
    return {
      badge,
      small: shut(0, 0.42) * (1 - open(0, 0.36)),
      coin: mix(1 - shut(0.04, 0.3), 1, open(0.06, 0.3)),
      words: 1 - shut(0, 0.14),
      rec: shut(0.3, 0.42) * (1 - open(0, 0.08)),
      dim: mix(LOW.card, LOW.badge, shut(0, 0.42)),
    };
  }

  ground(f: Frame): Ground {
    const { turn } = this;
    const { opacity, scale } = coming(turn, f.t);
    const { small } = this.folded(f.now);
    if (small > 0) {
      const { box } = this.kit.running.badge(this.first.corner);
      return { box: mixBox(CARD, box, small), opacity, scale };
    }
    if (this.failed) return { box: CARD, opacity: opacity * gone(f.b), scale };
    return folding(turn) ? { box: CARD, opacity, scale } : bigGround(turn, f);
  }

  draw(f: Frame) {
    const { light, kit, turn, stop, over } = this;
    const { colours, running } = kit;
    const { t, now, still } = f;
    const b = folding(turn) ? 0 : f.b;
    const { off } = leaving(b);
    const fold = this.folded(now);
    // The clock of "Saving…": out of the badge or the running card, or after
    // the light's round when neither was there.
    const alone = stop === 0 && !fold.badge;
    const d = stop < 0 ? -1 : still ? t : alone ? t - ALONE : this.since(stop, now);
    const e = over < 0 ? -1 : this.since(over, now);
    const layout = running.badge(this.first.corner);

    // Words.
    this.started?.draw(t, stop < 0 ? b : 0, fold.words * (alone || stop < 0 ? 1 : 1 - smooth(part(d, 0, 0.12))));
    const swept = 1 - (this.failed ? part(e, 0, 0.045) : smooth(part(e, 0, 0.12)));
    if (this.saving) {
      const words = alone && !still ? t - 0.36 : d;
      this.saving.draw(words, over < 0 ? b : 0, d > -0.2 ? swept : 0);
      const q = pull(part(words, 0.34, 0.82)) * (1 - smooth(part(over < 0 ? b : 0, 0, 0.2)));
      style(this.percent!, {
        transform: q >= 1 ? "none" : `translateX(${(-90 * (1 - q)).toFixed(2)}px)`,
        color: css(mixRgb(colours.lilac, colours.detail, smooth(part(q, 0.5, 1)))),
      });
    }
    this.result?.draw(f, e, this.when(0.2, Math.max(0, over)), this.when(1, Math.max(0, over)));

    // What the badge has too: they go to their places in it, and come back.
    fade(this.dark, fold.small);
    const on =
      (this.started ? smooth(part(t, 0.95, 1.25)) : fold.badge ? 1 : 0) *
      (stop < 0 || alone ? 1 : 1 - smooth(part(d, 0, 0.12))) *
      (1 - smooth(part(b, 0, 0.16)));
    if (on > 0 && stop < 0) {
      const text = running.clock();
      if (this.clock.textContent !== text) this.clock.textContent = text;
    } else if (!this.clock.textContent) this.clock.textContent = running.clock();
    const right = mix(CLOCK.right, layout.box.x + layout.box.w - 12, fold.small);
    // Set smaller, not scaled down: fonts space small sizes differently, and the
    // badge's clock has to be exactly this one in the end.
    const size = mix(CLOCK.size, CLOCK.small, fold.small);
    style(this.clock, {
      right: 416 - right,
      top: mix(COIN.y, layout.middle, fold.small) - size / 2,
      fontSize: size,
    });
    fade(this.clock, on);
    style(this.rec, { left: layout.rec, top: layout.middle - 6.5 });
    fade(this.rec, fold.rec);

    // By itself: the dot beats, the rim counts.
    const beats = !f.drawn && stop < 0 && over < 0;
    this.beats.set(beats);
    style(this.lamp, { visibility: beats ? "visible" : "hidden" });
    const counts = stop >= 0 && e < 0 && d > 0.3;
    const known = running.written.at(now) !== null;
    const rounds = counts && !known && !still;
    this.rounds.set(rounds);
    style(this.round, { visibility: rounds ? "visible" : "hidden", opacity: smooth(part(d, 0.6, 0.8)) * (1 - off) });
    style(this.rim, {
      visibility: counts && known ? "visible" : "hidden",
      opacity: smooth(part(d, 0.3, 0.42)) * (1 - off),
    });

    light.begin();
    const tint = this.failed ? smooth(part(e, 0, 0.15)) : 0;
    this.coin(fold.small, fold.coin * (1 - tint), t, off, layout.dot, fold.badge);
    if (!fold.badge && t < FILLS) gather(light, colours, t, f.card, TO_RING);
    else if (e < 0.25 && !beats) this.dot(f, d, e, fold.small, fold.dim, layout.dot, fold.badge);
    const once = this.quiet.set(!f.drawn && this.result?.picture.ready === false, turn.leave);
    if (over >= 0) {
      const from = running.written.at(turn.steps[over].at) ?? 0;
      if (this.failed) this.close(e, from, tint);
      else if (!once) this.gather(e, mix(from, 1, part(e, 0, 0.16)));
      if (this.result) {
        light.play(colours, mix(0.5, 1, out(part(e, 0.5, 0.78))) * mix(1, 0.85, off), smooth(part(e, 0.5, 0.62)));
      }
    }
    this.failed?.draw(light, e, f.card, false);
    light.end(1 - off);
    if (this.failed) style(this.root, { opacity: gone(b) });
  }

  private coin(small: number, alpha: number, t: number, off: number, dot: { x: number; y: number }, opened: boolean) {
    const { light, kit } = this;
    if (small <= 0) return coin(light, kit.colours, opened ? 2 : t, off, alpha);
    light.disc(kit.colours, mix(1, 0.33, small), mix(COIN.x, dot.x, small), mix(COIN.y, dot.y, small), alpha);
  }

  /** Ring, dot, stop square. */
  private dot(
    f: Frame,
    d: number,
    e: number,
    small: number,
    low: number,
    at: { x: number; y: number; d: number },
    opened: boolean,
  ) {
    const { light, kit } = this;
    const { colours, running } = kit;
    const filled = opened ? 1 : smooth(part(f.t, FILLS, 0.92));
    if (filled < 1) {
      const heat = heatAt(f.t);
      const width = mix(TO_RING.width, DOT_R, filled);
      light.arc(COIN.x, COIN.y, DOT_R - width / 2, 0, 360, width, mixRun(warm(colours, heat), colours.live, filled), {
        glow: heat * 0.45 * (1 - filled),
        glowColour: colours.accent,
      });
      return;
    }
    const square = smooth(part(d, 0.3, 0.5));
    const size = mix(mix(2 * DOT_R, at.d, small), 18, square);
    const [x, y] = [mix(COIN.x, at.x, small), mix(COIN.y, at.y, small)];
    const beats = f.still ? 1 : mix(beat(f.now - running.beat, low), 1, smooth(part(d, 0, 0.2)));
    const paint = css(mixRgb(colours.live, colours.mark[1], square));
    light.over((g) => {
      g.globalAlpha = beats * (1 - smooth(part(e, 0.1, 0.25)));
      g.fillStyle = paint;
      g.beginPath();
      g.roundRect(x - size / 2, y - size / 2, size, size, Math.min(mix(size / 2, 4, square), size / 2));
      g.fill();
    });
  }

  /** The full rim pulls together into the C. */
  private gather(e: number, share: number) {
    const { light, kit } = this;
    if (e < 0) return;
    if (e >= 0.62) return drawC(light, kit.colours, 2, REST);
    const { mark } = kit.colours;
    const k = smooth(part(e, 0.14, 0.5));
    const open = smooth(part(e, 0.44, 0.6));
    const run = mixRun(mark, mark[0], (1 - k) * RIM.pale);
    const [r, width] = [mix(RIM.r, C.r, k), mix(RIM.width, C.w, k)];
    if (e < 0.16) light.arc(COIN.x, COIN.y, r, -90, -90 + 360 * share, width, run);
    else light.arc(COIN.x, COIN.y, r, mix(0, 40, open), mix(360, 320, open), width, run);
  }

  /** What was written stays where it was, goes red and is gone. */
  private close(e: number, share: number, tint: number) {
    const { light, kit } = this;
    const { mark, live } = kit.colours;
    if (e < 0) return;
    light.arc(COIN.x, COIN.y, RIM.r, -90, -90 + 360 * share, RIM.width, mixRun(mixRun(mark, mark[0], RIM.pale), live, tint), {
      alpha: 1 - part(e, 0, 0.15),
    });
    light.arc(COIN.x, COIN.y, 19.5, 0, 360, 3.5, [live, live, live], { alpha: part(e, 0.04, 0.14) });
    cross(light, e, [0.1, 0.19], [0.17, 0.28], live);
  }

  busy(now: number) {
    return this.result?.picture.busy(now) ?? false;
  }
}

