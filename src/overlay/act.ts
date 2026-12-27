import type { OverlayBanner } from "@/lib/types";
import type { Count } from "@/lib/logoMotion";
import type { Colours } from "./colours.ts";
import { BUILD_S, mix, out, outside, part, smooth } from "./curves.ts";
import { el, svg } from "./dom.ts";
import { Light } from "./light.ts";
import type { Loops } from "./loops.ts";
import { CARD, COIN, mixBox, type BadgeLayout, type Box, type Corner } from "./shapes.ts";
import { timeIn, timeSince, type Turn } from "./turns.ts";

/** What a card looks like, beneath everything that is on it. */
export interface Ground {
  box: Box;
  opacity: number;
  scale: number;
}

/** What the recording is at, for the banners that show it. */
export interface Running {
  /** How long it has been going, as the badge says it. */
  clock(): string;
  badge(corner: Corner): BadgeLayout;
  /** The share of it that is written, and the last number that came in. */
  written: Count;
  share: number | null;
  /** The beat of the red light, which goes on in the badge. */
  beat: number;
}

/** Where the time and the pictures come from, and what the screen is like. The
 *  test page (`tools/banner-lab`) brings its own. */
export interface Outside {
  now(): number;
  /** The time is moved by hand, and nothing may run by itself. */
  byHand: boolean;
  /** Pixels of the screen for one of the window. */
  scale(): number;
  picture(path: string | null): string | undefined;
}

export interface Kit extends Outside {
  /** Where the banner goes. It is in there from the start: words are measured
   *  as they are written. */
  stage: Element;
  colours: Colours;
  loops: Loops;
  running: Running;
  /** Have the banner drawn once more: something on it has changed by itself. */
  wake(): void;
}

/** One moment of a banner. All times in seconds. */
export interface Frame {
  now: number;
  /** Since it began, at the pace of its build-up. */
  t: number;
  /** Since it began to leave, 0 until then. */
  b: number;
  /** The card as it stands at this moment. */
  card: Box;
  /** Nothing moves by itself: it is building up, leaving, or never meant to. */
  drawn: boolean;
  still: boolean;
}

/** With reduced motion every banner stands as it does at this time. */
const STILL_T = 60;

/**
 * One banner on the stage. It is drawn as a function of the time; what goes on
 * while it stands runs by itself (`loops.ts`).
 */
export abstract class Act {
  readonly kit: Kit;
  readonly root: HTMLDivElement;
  /** Exactly as large as the card: what is in here ends at its edge. */
  readonly clip: HTMLDivElement;
  readonly words: HTMLDivElement;
  readonly light: Light;
  turn: Turn;

  constructor(kit: Kit, turn: Turn) {
    this.kit = kit;
    this.turn = turn;
    this.root = el("cb-layer cb-act", kit.stage);
    this.clip = el("cb-clip", this.root);
    this.words = el("cb-layer", this.root);
    this.light = new Light(this.root, kit.scale);
  }

  abstract ground(f: Frame): Ground;
  abstract draw(f: Frame): void;

  /** It has gone on to another banner. */
  follow(turn: Turn) {
    this.turn = turn;
  }

  /** Whether something beside the build-up and the exit is moving. */
  busy(_now: number): boolean {
    return false;
  }

  get first(): OverlayBanner {
    return this.turn.steps[0].banner;
  }

  frame(now: number, card: Box): Frame {
    const { turn } = this;
    const { still } = turn;
    const t = still ? STILL_T : timeIn(turn, now);
    const b = still ? 0 : Math.max(0, (now - turn.leave) / 1000);
    const building = t < BUILD_S || this.since(turn.steps.length - 1, now) < BUILD_S;
    return { now, t, b, card, still, drawn: still || building || b > 0 };
  }

  /** The time since step `index` began, on its own clock; before it, below 0. */
  since(index: number, now: number): number {
    const { turn } = this;
    const step = turn.steps[index];
    if (!step) return -1e3;
    if (turn.still) return STILL_T;
    return index === 0 ? timeIn(turn, now) : timeSince(turn, step.at, now);
  }

  /** When, on the real clock, step `index` is `t` seconds old. */
  when(t: number, index = 0): number {
    const { start, pace, stepPace, steps } = this.turn;
    return index === 0 ? start + 1000 * outside(t, pace) : steps[index].at + 1000 * outside(t, stepPace);
  }

  /**
   * When something that turns evenly must have begun at `t` to be where it is
   * once the build-up is over — which runs faster on some banners, and what
   * goes on after it does not.
   */
  sinceBuilt(t: number): number {
    return this.when(BUILD_S) - 1000 * (BUILD_S - t);
  }

  /** An SVG over the whole window, for what goes on by itself. */
  layer(parent: Element = this.root): SVGElement {
    return svg("svg", { viewBox: "0 0 416 128", class: "cb-layer cb-svg", fill: "none" }, parent);
  }
}

/** The big card as it comes, and as it closes to the coin: how far closed, and
 *  how far gone. */
export const leaving = (b: number) => ({
  back: smooth(part(b, 0.06, 0.34)),
  off: smooth(part(b, 0.26, 0.42)),
});

export const coming = (turn: Turn, t: number) =>
  turn.entry === "fresh"
    ? { opacity: part(t, 0, 0.12), scale: mix(0.95, 1, out(part(t, 0, 0.26))) }
    : { opacity: 1, scale: 1 };

const SHUT: Box = { x: COIN.x - COIN.d / 2, y: COIN.y - COIN.d / 2, w: COIN.d, h: COIN.d, r: COIN.d / 2 };

export function bigGround(turn: Turn, f: Frame, end: Box = SHUT): Ground {
  const { back, off } = leaving(f.b);
  const { opacity, scale } = coming(turn, f.t);
  return { box: mixBox(CARD, end, back), opacity: opacity * (1 - off), scale };
}

/** A warning does not close to anything: it fades. */
export const gone = (b: number) => 1 - smooth(part(b, 0, 0.24));
