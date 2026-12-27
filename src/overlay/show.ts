import type { OverlayBanner, OverlayCorner } from "@/lib/types";
import { formatDuration } from "@/lib/format";
import { fileUrl } from "@/lib/ipc";
import { Count } from "@/lib/logoMotion";
import { prefersReducedMotion } from "@/lib/motion";
import type { Act, Frame, Ground, Kit, Outside, Running } from "./act.ts";
import { BufferBackAct, BufferOffAct, BufferOnAct } from "./acts/buffer.ts";
import { ClipAct } from "./acts/clip.ts";
import { FriendAct } from "./acts/friend.ts";
import { MarkerAct } from "./acts/marker.ts";
import { LogoAct, MouseAct, ScreenAct } from "./acts/notes.ts";
import { BEAT_S, RecordingAct, beating } from "./acts/recording.ts";
import { ShotAct } from "./acts/shot.ts";
import { WarningAct } from "./acts/warning.ts";
import { dress, readColours } from "./colours.ts";
import { mix, part, smooth } from "./curves.ts";
import { el, fade, style } from "./dom.ts";
import { Loops, Switch } from "./loops.ts";
import { WINDOW, badgeLayout, mixBox } from "./shapes.ts";
import {
  EMPTY,
  FADE_MS,
  STILL_MS,
  badgeSeen,
  due,
  finish,
  record,
  settle,
  take,
  wantBadge,
  type ActName,
  type Stage,
  type Turn,
} from "./turns.ts";

const ACTS: Record<ActName, new (kit: Kit, turn: Turn) => Act> = {
  clip: ClipAct,
  shot: ShotAct,
  recording: RecordingAct,
  bufferOn: BufferOnAct,
  bufferOff: BufferOffAct,
  bufferBack: BufferBackAct,
  screen: ScreenAct,
  mouse: MouseAct,
  logo: LogoAct,
  warning: WarningAct,
  marker: MarkerAct,
  friend: FriendAct,
};

/** A card that is taken over is where the next banner wants it after this. */
const SETTLES_MS = 160;
/** A 240 Hz screen does not need 240 pictures of a banner. */
const FRAME_MS = 12;

/** The ground of a card. It stays when the banner on it changes, and is then
 *  brought from where it was to where the new one wants it. */
interface Card {
  id: number;
  el: HTMLDivElement;
  now: Ground;
  from: { ground: Ground; at: number } | null;
}

const opacityOf = ({ style }: HTMLElement) => Number(style.opacity || 1);

interface Playing {
  act: Act;
  loops: Loops;
  card: Card;
  /** How much of it was to be seen when another one took over. */
  last?: { root: number; card: number; held: number };
}

const LIVE: Outside = {
  now: () => performance.now(),
  byHand: false,
  scale: () => window.devicePixelRatio || 1,
  picture: fileUrl,
};

/**
 * The stage: draws what `turns.ts` says stands on it. As long as something is
 * moving it draws frame by frame; a banner that only stands costs no script at
 * all, and with nothing on the stage nothing runs and nothing is left in the
 * document.
 */
export class Show {
  private readonly host: HTMLElement;
  private readonly outside: Outside;
  private stage: Stage = EMPTY;
  private playing = new Map<number, Playing>();
  private readonly grounds: HTMLDivElement;
  private readonly acts: HTMLDivElement;
  private readonly badge: Badge;
  private corner: OverlayCorner = "bottomRight";
  private frame = 0;
  private timer = 0;
  private drawn = -Infinity;
  /** How long the recording has been going, as the core says it. */
  private seconds: number | null = null;
  private readonly running: Running;

  constructor(host: HTMLElement, outside: Outside = LIVE) {
    this.host = host;
    this.outside = outside;
    this.grounds = el("cb-layer", host);
    this.acts = el("cb-layer", host);
    this.running = {
      clock: () => formatDuration(1000 * (this.seconds ?? 0)),
      badge: (corner) => this.badge.layout(corner, this.running.clock()),
      written: new Count(),
      share: null,
      beat: 0,
    };
    this.badge = new Badge(host, new Loops(outside.byHand));
    // The first banner measures its words before it draws them.
    for (const weight of [450, 600, 700]) document.fonts.load(`${weight} 17px Inter`).catch(() => {});
    window.addEventListener("resize", this.wake);
  }

  destroy() {
    window.removeEventListener("resize", this.wake);
    cancelAnimationFrame(this.frame);
    clearTimeout(this.timer);
    this.playing.forEach(({ loops }) => loops.end());
    this.badge.end();
    this.host.replaceChildren();
  }

  show(banner: OverlayBanner) {
    const now = this.outside.now();
    this.corner = banner.corner;
    if (banner.event === "recordingStarted") this.seconds = 0;
    if (banner.event === "recordingSaving") {
      this.running.written = new Count();
      this.running.share = null;
    }
    const { turn } = this.stage;
    this.stage = take(this.stage, banner, now, prefersReducedMotion(), !turn || this.playing.has(turn.id));
    this.wake();
  }

  /** What is under way will show no result. */
  end() {
    this.stage = finish(this.stage, this.outside.now());
    this.wake();
  }

  /** The status, once a second: how long the recording has been going, `null`
   *  without one. */
  recording(seconds: number | null) {
    const before = this.running.clock();
    if (seconds !== null) this.seconds = seconds;
    const stage = record(this.stage, seconds !== null, this.outside.now());
    const same = stage === this.stage && before === this.running.clock();
    this.stage = stage;
    if (!same) this.wake();
  }

  /** How much of a recording is written, from 0 to 1. */
  written(share: number) {
    const now = this.outside.now();
    this.running.written.report(share, now);
    if (this.running.share === null || share > this.running.share) this.running.share = share;
    for (const { act } of this.playing.values()) if (act instanceof RecordingAct) act.report(now);
    this.wake();
  }

  place(corner: OverlayCorner, recBadge: boolean) {
    this.corner = corner;
    this.stage = wantBadge(this.stage, recBadge, this.outside.now());
    this.wake();
  }

  /** Draw once more, and go on for as long as something moves. */
  private wake = () => {
    if (this.outside.byHand) return;
    this.next(true);
  };

  private next(moving: boolean) {
    clearTimeout(this.timer);
    const now = this.outside.now();
    // Beside the frames: a window that is hidden gets none, and a banner has
    // to be gone there too.
    const wait = due(this.stage) - now;
    if (wait < Infinity) this.timer = window.setTimeout(() => this.draw(), Math.max(0, wait) + 1);
    if (moving && !this.frame) this.frame = requestAnimationFrame(this.tick);
  }

  private tick = () => {
    this.frame = 0;
    if (this.outside.now() - this.drawn < FRAME_MS) {
      this.frame = requestAnimationFrame(this.tick);
      return;
    }
    this.draw();
  };

  /** The stage as it is now. Only the test page calls it from outside. */
  draw() {
    const now = this.outside.now();
    this.drawn = now;
    this.stage = settle(this.stage, now);
    let moving = false;
    const { turn, past } = this.stage;

    const wanted = new Set(past.map((one) => one.turn.id));
    if (turn) wanted.add(turn.id);
    for (const [id, one] of this.playing) if (!wanted.has(id)) this.drop(id, one);

    for (const { turn: old, cut, whole, held } of past) {
      const one = this.playing.get(old.id);
      if (!one) continue;
      // Its last picture, and nothing in it moves any more.
      one.loops.hold();
      const { root } = one.act;
      one.last ??= { root: opacityOf(root), card: 0, held: -1 };
      if (one.last.held !== held) Object.assign(one.last, { card: opacityOf(one.card.el), held });
      style(root, { opacity: one.last.root * (1 - part(now, cut, cut + FADE_MS.content)) });
      if (whole) style(one.card.el, { opacity: one.last.card * (1 - part(now, held + FADE_MS.holds, held + FADE_MS.card)) });
      moving = true;
    }

    if (turn) {
      const one = this.playing.get(turn.id) ?? this.open(turn, now);
      if (one.act.turn !== turn) one.act.follow(turn);
      const f = one.act.frame(now, one.card.now.box);
      this.put(one, f, now);
      f.card = one.card.now.box;
      if (now >= turn.start) one.act.draw(f);
      const { root } = one.act;
      if (turn.still) {
        const here = part(now, turn.start, turn.start + STILL_MS);
        const left = 1 - part(now, turn.leave, turn.leave + STILL_MS);
        style(root, { opacity: here * left });
        style(one.card.el, { opacity: (turn.entry === "swap" ? 1 : here) * left });
        moving ||= now < turn.start + STILL_MS || now >= turn.leave;
      } else {
        moving ||= f.drawn || one.act.busy(now);
      }
      style(root, { visibility: now >= turn.start ? "visible" : "hidden" });
      one.loops.seek(now);
    }

    moving = this.badge.draw(this.stage, this.corner, this.running, now) || moving;
    if (!this.outside.byHand) this.next(moving);
  }

  private open(turn: Turn, now: number): Playing {
    let card = [...this.playing.values()].find((one) => one.card.id === turn.card)?.card;
    if (card) card.from = { ground: card.now, at: now };
    else {
      const made = el("cb-ground", this.grounds);
      card = { id: turn.card, el: made, now: { box: { x: 0, y: 0, w: 0, h: 0, r: 0 }, opacity: 0, scale: 1 }, from: null };
    }
    const loops = new Loops(this.outside.byHand);
    const colours = readColours();
    const kit = { ...this.outside, stage: this.acts, colours, loops, running: this.running, wake: this.wake };
    const act = new ACTS[turn.act](kit, turn);
    for (const own of [act.root, card.el]) dress(own, colours);
    const one: Playing = { act, loops, card };
    this.playing.set(turn.id, one);
    return one;
  }

  private drop(id: number, one: Playing) {
    one.loops.end();
    one.act.root.remove();
    this.playing.delete(id);
    const used = [...this.playing.values()].some((other) => other.card === one.card);
    if (!used) one.card.el.remove();
  }

  /** The ground beneath a banner, and the frame that cuts off what is on it. */
  private put({ act, card }: Playing, f: Frame, now: number) {
    const own = act.ground(f);
    let ground = now < act.turn.start ? { ...own, opacity: 0 } : own;
    let cut = "none";
    if (card.from) {
      const k = smooth(part(now, card.from.at, card.from.at + SETTLES_MS));
      const { ground: from } = card.from;
      ground = {
        box: mixBox(from.box, own.box, k),
        opacity: mix(from.opacity, own.opacity, k),
        scale: mix(from.scale, own.scale, k),
      };
      // A warning's words are there at once, but only where its card is: that
      // may still be as small as the badge.
      if (k < 1 && act.turn.act === "warning" && from.box.w < own.box.w - 1) {
        const { x, y, w, h, r } = ground.box;
        // In the end there is room for the shine around it.
        const spare = 16 * part(k, 0.94, 1);
        const sides = [y, WINDOW.w - x - w, WINDOW.h - y - h, x].map((side) => `${(side - spare).toFixed(1)}px`);
        cut = `inset(${sides.join(" ")} round ${(r + spare).toFixed(1)}px)`;
      }
      if (k >= 1) card.from = null;
    }
    card.now = ground;
    const { box, opacity, scale } = ground;
    for (const one of [card.el, act.clip]) {
      style(one, {
        left: box.x,
        top: box.y,
        width: box.w,
        height: box.h,
        borderRadius: box.r,
        transform: scale === 1 ? "none" : `scale(${scale.toFixed(4)})`,
      });
    }
    style(card.el, { opacity });
    style(act.root, { clipPath: cut });
  }
}

/** The badge that stands while a recording runs. It looks exactly like the card
 *  that folds up into it, so that the one can take the other's place. */
class Badge {
  private readonly host: HTMLElement;
  private readonly loops: Loops;
  private el: HTMLDivElement | null = null;
  private dot: HTMLDivElement | null = null;
  private rec: HTMLDivElement | null = null;
  private clock: HTMLDivElement | null = null;
  private beats: Switch | null = null;
  private readonly rulers = new Map<string, number>();

  constructor(host: HTMLElement, loops: Loops) {
    this.host = host;
    this.loops = loops;
  }

  private width(cls: string, text: string) {
    // The digits are all as wide as each other.
    const key = `${cls}${text.replace(/\d/g, "0")}`;
    let width = this.rulers.get(key);
    if (width === undefined) {
      const ruler = el(`cb-line ${cls}`, this.host, text);
      width = ruler.offsetWidth;
      ruler.remove();
      // Measured with the font still on its way it would stay wrong.
      if (document.fonts.status !== "loading") this.rulers.set(key, width);
    }
    return width;
  }

  layout(corner: OverlayCorner, clock: string) {
    return badgeLayout(corner, this.width("cb-rec", "REC"), this.width("cb-badge-clock", clock));
  }

  end() {
    this.loops.end();
  }

  /** Says whether it is still coming or going. */
  draw({ badge }: Stage, corner: OverlayCorner, running: Running, now: number): boolean {
    const seen = badgeSeen(badge, now);
    if (seen <= 0 && !badge.on) {
      if (this.el) {
        this.loops.stop();
        this.el.remove();
        this.el = this.dot = this.rec = this.clock = this.beats = null;
      }
      return false;
    }
    if (!this.el) {
      this.el = el("cb-badge", this.host);
      this.dot = el("cb-badge-dot", this.el);
      this.rec = el("cb-line cb-rec", this.el, "REC");
      this.clock = el("cb-line cb-badge-clock", this.el);
      const dot = this.dot;
      this.beats = new Switch(() =>
        this.loops.play(dot, beating(), { start: running.beat, duration: 1000 * BEAT_S, rounds: Infinity }),
      );
    }
    const text = running.clock();
    if (this.clock!.textContent !== text) this.clock!.textContent = text;
    const { box, dot, rec, clock } = this.layout(corner, text);
    style(this.el, { left: box.x, top: box.y, width: box.w, height: box.h, borderRadius: box.r });
    style(this.dot!, { left: dot.x - box.x - dot.d / 2, top: dot.y - box.y - dot.d / 2 });
    style(this.rec!, { left: rec - box.x, top: box.h / 2 - 6.5 });
    style(this.clock!, { left: clock - box.x, top: box.h / 2 - 6.5 });
    fade(this.el, seen);
    this.beats!.set(!prefersReducedMotion());
    this.loops.seek(now);
    return badge.on ? seen < 1 : seen > 0;
  }
}
