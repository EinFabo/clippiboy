import type { BannerEvent, OverlayBanner } from "@/lib/types";
import { Act, coming, type Frame, type Ground, type Kit } from "../act.ts";
import { css, flat, isLight, mixRgb, mixRun, type Rgb, type Run } from "../colours.ts";
import { breath, mix, out, part, pull, smooth } from "../curves.ts";
import { el, fade, style, svg } from "../dom.ts";
import { Switch, sampled } from "../loops.ts";
import { Picture, RestLine, photo } from "../picture.ts";
import { C, COIN, circleBox, halfCard, inset, mixBox, onCircle, rad, type Box } from "../shapes.ts";
import { between, runningCircle } from "../signs.ts";
import { Pulled, measure, type Line } from "../text.ts";
import type { Turn } from "../turns.ts";
import { answerLine, cut, shorten } from "../words.ts";

/** Where the face sits on the half card, the ring around it, and the text. */
export const FACE = { x: 46, size: 40, ring: 22.5, line: 2.25, text: 82 };
/** Beside a picture the text ends here. */
const BESIDE_PICTURE = 250 - FACE.text;
/** Where the badge sits on the ring, in degrees. */
const LOWER_RIGHT = 60;

/** What the ring has to say. Open it waits for an answer, closed it is done,
 *  grey and unwound nothing came of it. */
type Says =
  | "online"
  | "away"
  | "plays"
  | "asks"
  | "offers"
  | "agreed"
  | "arrived"
  | "delivered"
  | "declined"
  | "unanswered"
  | "undelivered"
  | "pieces";

const SAYS: Partial<Record<BannerEvent, Says>> = {
  friendOnline: "online",
  friendPlays: "plays",
  friendRequest: "asks",
  friendAccepted: "agreed",
  friendsNow: "agreed",
  clipOffered: "offers",
  clipArrived: "arrived",
  clipDelivered: "delivered",
  clipDeclined: "declined",
  clipUnanswered: "unanswered",
  clipUndelivered: "undelivered",
  clipExpired: "away",
  clipReaction: "arrived",
};

function says(banner: OverlayBanner): Says {
  if (banner.event !== "clipBundle") return SAYS[banner.event] ?? "arrived";
  if (banner.offer) return "offers";
  return banner.emoji ? "arrived" : "pieces";
}

/** More clips than this are not counted out along the ring. */
const MOST_PIECES = 6;
/** Seconds one breath of the waiting point takes. */
const BREATH = { asks: 1.8, offers: 1.4, unanswered: 0.8 };
const WAITS_FROM = 0.95;

type Glyph = "plus" | "down" | "play" | "check" | "mark" | "number";

/** Head and shoulders, for whoever has no picture — or is not to be shown. */
function nobody(parent: Element) {
  const box = svg("svg", { viewBox: "0 0 40 40", class: "cb-face-fill" }, parent);
  svg("circle", { cx: 20, cy: 15.6, r: 6.4 }, box);
  svg("path", { d: "M7.4 40C7.4 30.4 12.6 25.4 20 25.4C27.4 25.4 32.6 30.4 32.6 40Z" }, box);
}

/**
 * Everything about a friend, on a card half as high: the light goes round it
 * and closes to a ring around their face. All of them look alike up to there;
 * what the ring does then is the news.
 */
export class FriendAct extends Act {
  private readonly says: Says;
  private readonly card: Box;
  private readonly y: number;
  private readonly text: Pulled;
  private readonly face: HTMLDivElement;
  private readonly second: HTMLDivElement | null = null;
  private readonly tag: HTMLDivElement | null = null;
  private readonly badge: { glyph: Glyph; colour: Rgb; from: number } | null;
  private readonly picture: Picture | null = null;
  private readonly rest: RestLine | null = null;
  /** The logo stands in for a face that is not there. */
  private readonly logo: boolean;
  private readonly waits: SVGElement | null = null;
  private readonly breathing: Switch | null = null;
  private readonly passing: Switch | null = null;
  private readonly passes: SVGElement | null = null;
  /** Second at which the face and the words begin, and the ring is round. */
  private readonly times: { round: number; shut: number; face: number; words: number };

  constructor(kit: Kit, turn: Turn) {
    super(kit, turn);
    const { colours, loops } = kit;
    const banner = this.first;
    const { event, avatar, emoji, count, name, thumbPath } = banner;
    this.says = says(banner);
    this.card = halfCard(banner.corner);
    this.y = this.card.y + 32;
    // An offer runs out: it is there a little earlier.
    this.times =
      event === "clipOffered"
        ? { round: 0.24, shut: 0.54, face: 0.25, words: 0.3 }
        : { round: 0.28, shut: 0.62, face: 0.4, words: 0.42 };

    const bundle = event === "clipBundle";
    const counts = bundle && !emoji && !name && count !== null;
    this.logo = event === "clipArrived" && !avatar;
    const pictured = event === "clipArrived" || event === "clipReaction";

    if (event === "friendsNow" && count !== null && count > 1) {
      this.second = el("cb-face cb-face-second", this.root);
    }
    this.face = el("cb-face", this.root);
    if (emoji) this.face.append(el("cb-emoji", undefined, emoji));
    else if (counts) this.face.append(el("cb-count", undefined, String(count)));
    else if (!this.logo) {
      nobody(this.face);
      if (avatar) this.portrait(avatar);
    }
    if (emoji || counts || this.logo) this.face.classList.add("cb-face-bare");
    for (const one of [this.second, this.face]) if (one) style(one, { left: FACE.x - 20, top: this.y - 20 });

    this.badge = this.badgeOf(banner);
    if (this.badge?.glyph === "number") {
      this.tag = el("cb-line cb-tag", undefined, String(count));
      style(this.tag, { color: css(isLight(this.badge.colour) ? colours.card : colours.ink) });
    }

    const lines = this.lines(pictured && thumbPath ? BESIDE_PICTURE : 392 - FACE.text);
    this.text = new Pulled(this.words, lines, colours, FACE.x + FACE.ring, FACE.text + (this.second ? 10 : 0));

    if (pictured) {
      this.picture = new Picture(kit, this.clip, thumbPath, "uncover", true);
      if (thumbPath) this.rest = new RestLine(kit, this.root, this.card);
    }
    this.root.append(this.light.canvas);

    if (this.says === "asks" || this.says === "offers" || this.says === "unanswered") {
      const box = this.layer();
      this.waits = this.point(box);
      const nobodyCame = this.says === "unanswered";
      const seconds = BREATH[this.says];
      // Nobody came: it breathes twice more and goes out.
      const frames = nobodyCame
        ? sampled(2 * seconds, 20, (t) => ({
            opacity: (mix(1, 0.2, breath(t, seconds)) * (1 - smooth(part(t, 1.55 * seconds, 2 * seconds)))).toFixed(3),
          }))
        : sampled(seconds, 20, (t) => ({ opacity: mix(1, 0.45, breath(t, seconds)).toFixed(3) }));
      this.breathing = new Switch(() =>
        loops.play(this.waits!, frames, {
          start: this.sinceBuilt(WAITS_FROM),
          duration: 1000 * seconds * (nobodyCame ? 2 : 1),
          rounds: nobodyCame ? 1 : Infinity,
        }),
      );
    }
    if (this.says === "plays") {
      this.passes = this.layer();
      this.passing = this.pass(this.passes);
    }
    if (this.tag) this.root.append(this.tag);
  }

  private portrait(url: string) {
    const image = photo("cb-portrait");
    const began = this.kit.now();
    image.onload = () => {
      // Another banner has taken over meanwhile, or this one is gone.
      if (this.kit.loops.held) return;
      this.face.append(image);
      // Late, it comes in over the figure that stands there already.
      if (this.kit.now() - began > 300 && !this.turn.still) {
        this.kit.loops.play(
          image,
          sampled(0.2, 30, (t) => ({ opacity: t / 0.2 })),
          { start: this.kit.now(), duration: 200 },
        );
      }
      this.kit.wake();
    };
    image.src = url;
  }

  private badgeOf({ event, count, name, emoji }: OverlayBanner) {
    const { accent, warn } = this.kit.colours;
    const badge = (glyph: Glyph, from: number, colour = accent) => ({ glyph, colour, from });
    switch (event) {
      case "friendPlays":
        return badge("play", 0.66);
      case "friendRequest":
        return badge("plus", 0.7);
      case "clipOffered":
        return badge("down", 0.68);
      case "clipDelivered":
        return badge("check", 1.05);
      case "clipUndelivered":
        return badge("mark", 0.95, warn);
      case "clipBundle":
        return name && !emoji && count !== null ? badge("number", 0.7) : null;
      default:
        return null;
    }
  }

  private lines(room: number): Line[] {
    const { title, detail, name, game, hotkey, event } = this.first;
    const { ink, detail: grey, detailBright } = this.kit.colours;
    const top = this.card.y;
    const from = this.times.words;
    const [wide, small] = [measure("name"), measure("note")];
    const space = room - (this.second ? 10 : 0);
    const head = name ? shorten(title, name, space, wide) : cut(title, space, wide);
    const lines: Line[] = [
      { text: head, font: "name", y: top + (detail ? 15.5 : 25), colour: ink, from, dur: 0.5, whole: true },
    ];
    if (detail) {
      const text = hotkey || event === "clipBundle" ? answerLine(detail, hotkey, space, small) : shorten(detail, game, space, small);
      const colour = this.first.thumbPath ? detailBright : grey;
      lines.push({ text, font: "note", y: top + 37, colour, hotkey, from: from + 0.03, dur: 0.5, whole: true });
    }
    return lines;
  }

  /** The point of light that waits in the ring's gap, and its shine. */
  private point(box: SVGElement): SVGElement {
    const { bright, hot, ink } = this.kit.colours;
    const grey = this.says === "unanswered";
    const group = svg("g", {}, box);
    const [x, y] = [FACE.x + FACE.ring, this.y];
    const colour = grey ? this.kit.colours.detail : mixRgb(hot, ink, 0.3);
    if (!grey) {
      for (const [r, alpha] of [
        [6, 0.1],
        [4.4, 0.16],
        [3.2, 0.24],
      ]) {
        svg("circle", { cx: x, cy: y, r, fill: css(bright), "fill-opacity": alpha }, group);
      }
    }
    svg("circle", { cx: x, cy: y, r: 2, fill: css(colour) }, group);
    return group;
  }

  /** A piece of light goes quietly round the ring, once. */
  private pass(box: SVGElement): Switch {
    const { colours, loops } = this.kit;
    const at = { x: FACE.x, y: this.y, r: FACE.ring, width: FACE.line, from: -90 };
    const strokes = [70, 46, 24].map((length) => ({
      length,
      line: runningCircle(box, mixRgb(colours.ok, colours.ink, 0.7), at),
    }));
    const seconds = 2.8;
    return new Switch(() => {
      const stops = strokes.map(({ line, length }) =>
        loops.play(
          line,
          sampled(seconds, 30, (t) => {
            const m = t / seconds;
            const middle = 360 * smooth(m);
            return {
              ...between(middle - length / 2, middle + length / 2),
              opacity: 0.32 * smooth(part(m, 0, 0.12)) * (1 - smooth(part(m, 0.88, 1))),
            };
          }),
          { start: this.when(1.2), duration: 1000 * seconds },
        ),
      );
      return () => stops.forEach((stop) => stop());
    });
  }

  ground(f: Frame): Ground {
    const back = smooth(part(f.b, 0.05, 0.29));
    const off = smooth(part(f.b, 0.22, 0.36));
    const { opacity, scale } = coming(this.turn, f.t);
    const shut = circleBox(FACE.x, this.y, FACE.ring + 1);
    return { box: mixBox(this.card, shut, back), opacity: opacity * (1 - off), scale };
  }

  draw(f: Frame) {
    const { light, kit, times, y } = this;
    const { colours } = kit;
    const { t, b, now } = f;
    const off = smooth(part(b, 0.22, 0.36));
    const size = mix(1, 0.85, off);
    const closing = pull(part(t, times.round, times.shut));

    // The words are seen only where the closing light has been.
    this.text.draw(t, b);
    const covered = t < times.shut ? mix(this.card.w + this.card.x, FACE.x + FACE.ring, closing) - (FACE.x + FACE.ring) : 0;
    style(this.text.box, { clipPath: covered > 0.5 ? `inset(0 0 0 ${covered.toFixed(1)}px)` : "none" });

    const shown = smooth(part(t, times.face, times.face + 0.2)) * (1 - off);
    const grown = mix(0.85, 1, out(part(t, times.face, times.face + 0.26), 3)) * size;
    fade(this.face, shown * this.dim(t));
    if (this.first.emoji) {
      const pop = mix(0.6, 1, out(part(t, 0.55, 0.8), 3));
      fade(this.face, smooth(part(t, 0.55, 0.7)) * (1 - off));
      style(this.face, { transform: `scale(${(pop * size).toFixed(3)})` });
    } else style(this.face, { transform: grown === 1 ? "none" : `scale(${grown.toFixed(3)})` });
    if (this.second) {
      const k = smooth(part(t, 0.8, 1.05)) * (1 - smooth(part(b, 0, 0.2)));
      fade(this.second, k * (1 - off));
      style(this.second, { transform: `translateX(${(10 * k).toFixed(2)}px)` });
    }
    const wake = smooth(part(b, 0, 0.17));
    this.picture?.draw(now, this.when(0.6), this.turn.leave, wake, f.still);
    this.rest?.draw(now, this.when(1), this.turn.leave, b, f.still);

    light.begin();
    if (this.logo) {
      const k = 48 / COIN.d;
      light.disc(colours, k * grown, FACE.x, y, shown);
      light.arc(FACE.x, y, C.r * k * grown, 40, 320, C.w * k * grown, colours.mark, { alpha: shown });
      light.play(colours, 1, shown, k * grown, FACE.x, y);
    }
    if (t < times.shut) this.gather(f, closing);
    else this.ring(f, size);
    this.drawBadge(t, size);
    light.end(1 - off);
    this.standing(f, off);
  }

  /** Whoever is not here yet, or any more, is dimmer. */
  private dim(t: number) {
    if (this.says === "online") return mix(0.45, 1, smooth(part(t, 0.66, 0.92)));
    if (this.says === "away") return mix(0.45, 0.6, smooth(part(t, 0.66, 0.92)));
    if (this.says === "declined") return mix(1, 0.7, smooth(part(t, 0.66, 1.05)));
    return 1;
  }

  private heat(t: number) {
    const { shut } = this.times;
    return 1 - smooth(part(t, shut - 0.16, shut + 0.23));
  }

  private run(t: number): Run {
    const { mark, hot } = this.kit.colours;
    return mixRun([mark[0], mixRgb(mark[0], mark[1], 0.55), mark[1]], hot, this.heat(t));
  }

  private gather(f: Frame, k: number) {
    const { light, kit, times, y } = this;
    const { t } = f;
    if (t < times.round) {
      light.lap(f.card, smooth(part(t, 0.02, times.round)), smooth(part(t, times.round - 0.12, times.round)), kit.colours);
      return;
    }
    const heat = this.heat(t);
    const edge = inset(f.card);
    const to = circleBox(FACE.x, y, FACE.ring);
    const box = { ...mixBox(edge, to, k), r: mix(edge.r, to.r - 0.01, smooth(k)) };
    light.box(box, mix(1.6, FACE.line, k), light.diagonal(this.run(t), FACE.ring, FACE.x, y), {
      glow: heat * mix(1, 0.4, k),
      glowColour: kit.colours.accent,
    });
  }

  /** An arc of the ring in its own colours, clockwise in degrees. */
  private arc(t: number, size: number, from: number, to: number, run = this.run(t), alpha = 1, width = FACE.line) {
    this.light.arc(FACE.x, this.y, FACE.ring * size, from, to, width * size, run, {
      alpha,
      glow: 0.4 * this.heat(t),
      glowColour: this.kit.colours.accent,
    });
  }

  private ring(f: Frame, size: number) {
    const { colours } = this.kit;
    const { t } = f;
    const { shut } = this.times;
    switch (this.says) {
      case "online":
      case "away":
        this.toDot(t, size);
        return;
      case "plays": {
        const green = smooth(part(t, shut, 0.9));
        this.arc(t, size, 0, 360, mixRun(this.run(t), colours.ok, green));
        return;
      }
      case "asks":
      case "offers":
      case "unanswered": {
        // The piece that comes out does not vanish: it becomes the point.
        const k = smooth(part(t, shut, shut + (this.says === "offers" ? 0.2 : 0.14)));
        const dull = this.says === "unanswered" ? smooth(part(t, 0.7, 1)) : 0;
        this.arc(t, size, 40, 320, mixRun(this.run(t), colours.grey, dull));
        if (k < 1) {
          const half = mix(40, 0.5, k);
          const bright = mixRgb(mixRgb(colours.bright, mixRgb(colours.hot, colours.ink, 0.3), k), colours.detail, dull);
          this.arc(t, size, -half, half, flat(bright), 1, mix(FACE.line, 4, k));
        }
        return;
      }
      case "agreed": {
        // It was open like the question, and closes.
        const open = smooth(part(t, shut, shut + 0.08)) * (1 - smooth(part(t, 0.7, 1.05)));
        this.arc(t, size, 40 * open, 360 - 40 * open);
        const m = part(t, 1.05, 1.45);
        if (m > 0 && m < 1) {
          const from = -90 + 360 * smooth(m);
          const { hot, ink } = colours;
          for (const [length, alpha] of [
            [80, 0.3],
            [50, 0.4],
            [22, 0.6],
          ]) {
            const paint = mixRgb(hot, ink, 0.5);
            this.arc(t, size, from - length / 2, from + length / 2, flat(paint), alpha * Math.sin(Math.PI * m));
          }
        }
        return;
      }
      case "arrived":
        this.arc(t, size, 0, 360);
        return;
      case "delivered": {
        const k = smooth(part(t, shut, 1.1));
        this.arc(t, size, 0, 360, this.run(t), mix(1, 0.2, smooth(part(t, shut, shut + 0.08))));
        this.arc(t, size, -90, -90 + 360 * k);
        return;
      }
      case "undelivered": {
        const k = 0.6 * smooth(part(t, shut, 0.95));
        const dull = smooth(part(t, 0.9, 1.15));
        this.arc(t, size, 0, 360, this.run(t), mix(1, 0.2, smooth(part(t, shut, shut + 0.08))));
        this.arc(t, size, -90, -90 + 360 * k, mixRun(this.run(t), colours.detail, dull));
        return;
      }
      case "declined": {
        const k = smooth(part(t, 0.66, 1.05));
        const open = 40 * smooth(part(t, shut, 0.7));
        this.arc(t, size, 0, 360, flat(colours.grey), smooth(part(t, 0.66, 0.9)), 1.5);
        this.arc(t, size, mix(open, 360 - open, k), 360 - open, mixRun(this.run(t), colours.grey, smooth(part(k, 0.4, 1))));
        return;
      }
      case "pieces": {
        const count = this.first.count ?? 1;
        if (count < 2 || count > MOST_PIECES) return this.arc(t, size, 0, 360);
        const gap = 14;
        const each = 360 / count;
        // The closed ring makes way for its pieces, drawn one after the other.
        this.arc(t, size, 0, 360, this.run(t), mix(1, 0.2, smooth(part(t, shut, shut + 0.08))));
        for (let i = 0; i < count; i++) {
          const from = -90 + each * i + gap / 2;
          this.arc(t, size, from, from + (each - gap) * smooth(part(t, shut + 0.12 * i, shut + 0.12 * (i + 1))));
        }
        return;
      }
    }
  }

  /** The ring runs together along its own line into a point at the lower right
   *  — full for who is there, hollow for who never came. */
  private toDot(t: number, size: number) {
    const { light, kit, y } = this;
    const { colours } = kit;
    const { shut } = this.times;
    const here = this.says === "online";
    const k = smooth(part(t, shut, 0.88));
    const grow = smooth(part(t, 0.82, 1));
    const r = mix(FACE.ring, 19.6, grow) * size;
    const half = mix(179.9, 0.5, k);
    const width = mix(FACE.line, 10, grow);
    const trace = (g: CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D) =>
      g.arc(FACE.x, y, r, rad(45 - half), rad(45 + half));
    const to = here ? colours.ok : colours.detail;
    const ring = mixRgb(this.run(t)[1], to, smooth(part(k, 0.3, 0.9)));
    light.line(trace, (width + 5 * grow) * size, css(colours.card));
    light.line(trace, width * size, css(ring));
    if (!here) light.line(trace, (width - 4) * size, css(colours.card), { alpha: smooth(part(t, 0.92, 1.06)) });
  }

  private drawBadge(t: number, size: number) {
    if (!this.badge) return;
    const { light, kit, y } = this;
    const { glyph, colour, from } = this.badge;
    const k = out(part(t, from, from + 0.2), 3);
    const [x, at] = onCircle(FACE.x, y, FACE.ring, LOWER_RIGHT);
    if (this.tag) {
      fade(this.tag, k > 0 ? 1 : 0);
      style(this.tag, { left: x - 12, top: at - 6, transform: `scale(${(k * size).toFixed(3)})` });
    }
    if (k <= 0) return;
    const { ink, card } = kit.colours;
    light.over((g) => {
      g.translate(x, at);
      g.scale(k * size, k * size);
      for (const [r, fill] of [
        [10, card],
        [8, colour],
      ] as const) {
        g.fillStyle = css(fill);
        g.beginPath();
        g.arc(0, 0, r, 0, 7);
        g.fill();
      }
      g.strokeStyle = g.fillStyle = css(isLight(colour) ? card : ink);
      g.lineWidth = 1.8;
      g.lineCap = g.lineJoin = "round";
      const path = GLYPHS[glyph];
      if (!path) return;
      const shape = new Path2D(path);
      if (glyph === "play") g.fill(shape);
      g.stroke(shape);
    });
  }

  /** What goes on by itself while the banner stands. */
  private standing(f: Frame, off: number) {
    const { t } = f;
    const rest = mix(1, 0.85, off);
    if (this.waits && this.breathing) {
      const there = t >= this.times.shut + (this.says === "offers" ? 0.2 : 0.14);
      this.breathing.set(there && !f.still);
      const box = this.waits.parentNode as SVGElement;
      fade(box, there && !(f.still && this.says === "unanswered") ? 1 - off : 0);
      style(box, { transformOrigin: `${FACE.x}px ${this.y}px`, transform: off > 0 ? `scale(${rest.toFixed(3)})` : "none" });
    }
    if (this.passes && this.passing) {
      this.passing.set(!f.still && t >= 1.2 && f.b === 0);
      fade(this.passes, !f.still && t >= 1.2 ? 1 - off : 0);
    }
  }

  busy(now: number) {
    return this.picture?.busy(now) ?? false;
  }
}

const GLYPHS: Record<Glyph, string> = {
  plus: "M0 -3.2V3.2M-3.2 0H3.2",
  down: "M0 -3.6V3.2M-3 .4L0 3.4L3 .4",
  play: "M-1.6 -2.6L2.4 0L-1.6 2.6Z",
  check: "M-3.2 .2L-1 2.5L3.3 -2.3",
  mark: "M0 -3.8V.6M0 3.3V3.4",
  number: "",
};
