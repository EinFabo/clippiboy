/**
 * What goes on moving while a banner stands: animations the browser runs by
 * itself, so that no script does until the banner leaves. The start is always
 * given as a time, never "now" — that way a loop takes over exactly where the
 * drawn frames before it stopped.
 */

export interface Course {
  /** Of one round, in ms. */
  duration: number;
  /** On the clock of the caller. */
  start: number;
  rounds?: number;
  /** For two plain key frames: this many, or on the beat. Sampled ones step
   *  by themselves. */
  steps?: number | true;
  /** It ends on how the thing looks anyway, and is taken away then. */
  passes?: boolean;
}

/** All loops change on the same beat, 30 times a second: two of them out of step
 *  would make it 60 pictures again. */
const BEAT_MS = 1000 / 30;
export const onBeat = (ms: number) => Math.round(ms / BEAT_MS) * BEAT_MS;

/** `pose` over `seconds`, taken `fps` times a second and held in between: no
 *  more frames than it needs, however fast the screen is. */
export function sampled(seconds: number, fps: number, pose: (t: number) => Keyframe): Keyframe[] {
  const count = Math.max(1, Math.round(seconds * fps));
  const frames: Keyframe[] = [];
  for (let i = 0; i <= count; i++) {
    frames.push({ ...pose((seconds * i) / count), offset: i / count, easing: "steps(1, end)" });
  }
  return frames;
}

export class Loops {
  private readonly running = new Set<{ animation: Animation; start: number }>();
  private readonly byHand: boolean;
  /** What they belong to has its last picture: nothing new begins. */
  held = false;

  /** `byHand`: the times come from the caller alone, for the test page. */
  constructor(byHand: boolean) {
    this.byHand = byHand;
  }

  play(target: Element, frames: Keyframe[], { duration, start: from, rounds = 1, steps, passes }: Course): () => void {
    if (this.held) return () => {};
    const start = onBeat(from);
    const animation = target.animate(frames, {
      duration: Math.max(1, duration),
      iterations: rounds,
      fill: "both",
      easing: steps ? `steps(${Math.max(1, Math.round(steps === true ? duration / BEAT_MS : steps))}, end)` : "linear",
    });
    const one = { animation, start };
    this.running.add(one);
    if (this.byHand) animation.pause();
    else animation.startTime = start;
    const stop = () => {
      this.running.delete(one);
      animation.cancel();
    };
    if (passes) animation.onfinish = stop;
    return stop;
  }

  /** Only for the test page. */
  seek(now: number) {
    if (!this.byHand) return;
    for (const { animation, start } of this.running) animation.currentTime = now - start;
  }

  /** Everything stays as it is right now. They are still to be stopped: one
   *  that only pauses never ends, and the browser keeps it, with all that it
   *  moves and what that lies in, long after it is out of the document. */
  hold() {
    if (this.held) return;
    this.held = true;
    for (const { animation } of this.running) animation.pause();
  }

  /** For good: what loads late finds nothing to play on. */
  end() {
    this.held = true;
    this.stop();
  }

  stop() {
    for (const { animation } of this.running) animation.cancel();
    this.running.clear();
  }
}

/** A loop that is either on or off, however often it is asked. */
export class Switch {
  private stop: (() => void) | null = null;
  private readonly start: () => () => void;

  constructor(start: () => () => void) {
    this.start = start;
  }

  set(on: boolean) {
    if (on === (this.stop !== null)) return;
    if (on) this.stop = this.start();
    else {
      this.stop?.();
      this.stop = null;
    }
  }
}
