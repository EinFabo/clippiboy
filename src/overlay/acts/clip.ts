import { REST, swingAt, turnAt } from "@/lib/logoMotion";
import type { OverlayBanner } from "@/lib/types";
import { Act, bigGround, gone, leaving, type Frame, type Ground, type Kit } from "../act.ts";
import { mixRun } from "../colours.ts";
import { mix, out, part, smooth } from "../curves.ts";
import { style } from "../dom.ts";
import { Switch } from "../loops.ts";
import { Picture, RestLine } from "../picture.ts";
import { Serious, TEXT } from "../serious.ts";
import { C, CARD, COIN } from "../shapes.ts";
import { QuietTurn, TO_C, coin, cross, drawC, gather, runningCircle, turnC } from "../signs.ts";
import { Pulled, measure, type Line } from "../text.ts";
import { actOf, isWorking, type Turn } from "../turns.ts";
import { cut, shorten } from "../words.ts";

/** Beside a picture the text ends here; up to 250 px the picture is still so
 *  faint there that it can stay where it is. */
export const BESIDE_PICTURE = 200;
const PICTURE_MOVES_FROM = 134;

/** Title and detail of a big card, made to fit. */
export function bigText(
  banner: OverlayBanner,
  kit: Kit,
  room: number,
  { from, dur, late = 0.06 }: { from: number; dur?: number; late?: number },
): { lines: Line[]; width: number } {
  const { ink, detail } = kit.colours;
  const [title, second] = [measure("title"), measure("detail")];
  const head = cut(banner.title, room, title);
  const body = banner.detail && shorten(banner.detail.replace(/\n/g, " "), banner.game, room, second);
  const lines: Line[] = [
    { text: head, font: "title", y: body ? 45 : 55.5, colour: ink, from, dur },
  ];
  if (body) lines.push({ text: body, font: "detail", y: 70, colour: detail, from: from + late, dur });
  return { lines, width: Math.max(title(head), body ? second(body) : 0) };
}

/** The still of a big card with its text already measured. */
export const bigPicture = (kit: Kit, clip: Element, banner: OverlayBanner, width: number, how: "slide" | "shutter") =>
  new Picture(kit, clip, banner.thumbPath, how, false, Math.min(66, Math.max(0, width - PICTURE_MOVES_FROM)));

/** What a banner's result brings: its words, its still, and the line that
 *  says how long it stays. */
export class Result {
  readonly words: Pulled;
  readonly picture: Picture;
  private readonly rest: RestLine;
  private readonly act: Act;

  constructor(act: Act, banner: OverlayBanner, how: "slide" | "shutter", times: { from: number; dur?: number }) {
    this.act = act;
    const { kit } = act;
    const text = bigText(banner, kit, banner.thumbPath ? BESIDE_PICTURE : TEXT.room, times);
    this.picture = bigPicture(kit, act.clip, banner, text.width, how);
    this.words = new Pulled(act.words, text.lines, kit.colours, COIN.x, TEXT.x);
    this.rest = new RestLine(kit, act.root, CARD);
  }

  /** `t` since the result; the picture comes `pictureAt`, the line begins
   *  `restAt`, both on the real clock. */
  draw(f: Frame, t: number, pictureAt: number, restAt: number) {
    const { turn } = this.act;
    this.words.draw(t, f.b, t > 0 ? 1 : 0);
    this.picture.draw(f.now, pictureAt, turn.leave, smooth(part(f.b, 0, 0.2)), f.still);
    this.rest.draw(f.now, restAt, turn.leave, f.b, f.still);
  }
}

/** Where the C begins to turn: exactly in the place it was put down in. */
const TURNS_FROM = TO_C.by;

/**
 * The clip: the light goes once around the card, pulls together and becomes
 * the logo's C. It turns while the clip is being saved and swings home when it
 * is; then its play mark comes on. If that failed it closes to a red ring.
 */
export class ClipAct extends Act {
  private readonly waiting = new Map<number, Pulled>();
  private result: Result | null = null;
  private failed: Serious | null = null;
  /** The step that brought the result; -1 while there is none. */
  private over = -1;
  private readonly circle: SVGElement;
  private readonly turning: Switch;
  private readonly quiet: QuietTurn;

  constructor(kit: Kit, turn: Turn) {
    super(kit, turn);
    const box = this.layer();
    this.circle = runningCircle(box, kit.colours.mark, { r: C.r, width: C.w });
    this.turning = new Switch(() => turnC(kit.loops, this.circle, this.sinceBuilt(TURNS_FROM)));
    this.quiet = new QuietTurn(kit.loops, kit.colours, box, (t) => this.when(t, this.over));
    this.follow(turn);
  }

  follow(turn: Turn) {
    super.follow(turn);
    const { kit } = this;
    turn.steps.forEach(({ banner }, i) => {
      // The first words come out with the C, the next ones take their place.
      const times = i === 0 ? { from: 0.6 } : { from: 0, dur: 0.46 };
      if (isWorking(banner.event)) {
        if (this.waiting.has(i)) return;
        const { lines } = bigText(banner, kit, TEXT.room, times);
        this.waiting.set(i, new Pulled(this.words, lines, kit.colours, COIN.x, TEXT.x));
      } else if (this.over < 0) {
        this.over = i;
        if (actOf(banner.event) === "warning") {
          this.failed = new Serious(kit, this.clip, this.words, banner.title, banner.detail);
        } else {
          this.result = new Result(this, banner, "slide", times);
        }
      }
    });
    // A result that came in time takes the place of words nobody has seen.
    this.waiting.forEach((words, i) => {
      if (turn.steps[i] && isWorking(turn.steps[i].banner.event)) return;
      words.box.remove();
      this.waiting.delete(i);
    });
  }

  ground(f: Frame): Ground {
    if (!this.failed) return bigGround(this.turn, f);
    const { box, opacity, scale } = bigGround(this.turn, { ...f, b: 0 });
    return { box, opacity: opacity * gone(f.b), scale };
  }

  draw(f: Frame) {
    const { light, kit, turn, over } = this;
    const { colours } = kit;
    const { t, b, now } = f;
    const e = over < 0 ? -1 : this.since(over, now);
    const { off } = leaving(b);
    const failed = this.failed && e >= 0;

    this.waiting.forEach((words, i) => {
      const next = turn.steps[i + 1] ? this.since(i + 1, now) : -1;
      const last = i === turn.steps.length - 1;
      const seen = next >= 0 ? 1 - (this.failed ? part(next, 0, 0.045) : smooth(part(next, 0, 0.12))) : 1;
      words.draw(this.since(i, now), last ? b : 0, seen);
    });
    this.result?.draw(
      f,
      e,
      this.when(over > 0 ? 0.2 : 0.72, over),
      this.when(1, over),
    );

    // What turns by itself while the banner stands takes over from the canvas.
    const once = this.quiet.set(!f.drawn && this.result?.picture.ready === false, turn.leave);
    const turns = !f.drawn && over < 0;
    this.turning.set(turns);
    style(this.circle, { visibility: turns ? "visible" : "hidden" });

    light.begin();
    const tint = failed ? smooth(part(e, 0, 0.15)) : 0;
    coin(light, colours, t, off, 1 - tint);
    if (t < TO_C.by) gather(light, colours, t, f.card, TO_C);
    else if (failed) this.close(e, tint);
    else if (!turns && !once) {
      drawC(light, colours, t, f.still || over === 0 ? REST : e < 0 ? this.pose(now) : swingAt(this.pose(turn.steps[over].at), e * 1000));
    }
    if (over >= 0 && !this.failed) {
      const from = over > 0 ? 0.3 : 0.68;
      const size = mix(0.5, 1, out(part(e, from, from + 0.28))) * mix(1, 0.85, off);
      light.play(colours, size, smooth(part(e, from, from + 0.12)));
    }
    if (this.failed) this.failed.draw(light, e, f.card, false);
    light.end(1 - off);
    if (this.failed) style(this.root, { opacity: gone(b) });
  }

  /** The C on its round. */
  private pose(now: number) {
    return turnAt((this.since(0, now) - TURNS_FROM) * 1000);
  }

  /** Its gap closes, it thins out and goes red: a ring, and a cross in it. */
  private close(e: number, tint: number) {
    const { light, turn, over } = this;
    const { mark, live } = this.kit.colours;
    const from = this.pose(turn.steps[over].at);
    const q = smooth(part(e, 0, 0.2));
    const half = mix(140 * from.length, 180, q);
    const middle = 180 + from.deg;
    light.arc(COIN.x, COIN.y, mix(C.r, 19.5, q), middle - half, middle + half, mix(C.w, 3.5, q), mixRun(mark, live, tint));
    cross(light, e, [0.1, 0.19], [0.17, 0.28], live);
  }

  busy(now: number) {
    return this.result?.picture.busy(now) ?? false;
  }
}
