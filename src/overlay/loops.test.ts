import { test } from "node:test";
import assert from "node:assert/strict";
import { Loops } from "./loops.ts";

/** Stands in for what the browser keeps until it is told that it is over. */
class Played {
  state: "running" | "paused" | "idle" = "running";
  startTime = 0;
  currentTime = 0;
  onfinish: (() => void) | null = null;
  pause() {
    this.state = "paused";
  }
  cancel() {
    this.state = "idle";
  }
}

function stage() {
  const played: Played[] = [];
  const target = {
    animate() {
      const one = new Played();
      played.push(one);
      return one;
    },
  } as unknown as Element;
  return { target, played, states: () => played.map((one) => one.state) };
}
const course = { start: 0, duration: 1000 };

test("what another banner took over from is stopped, not only paused", () => {
  const { target, states } = stage();
  const loops = new Loops(false);
  loops.play(target, [], { ...course, rounds: Infinity });
  loops.play(target, [], { ...course, passes: true });
  // Once for every frame in which it fades.
  loops.hold();
  loops.hold();
  assert.deepEqual(states(), ["paused", "paused"]);
  loops.end();
  // One that is left paused is never over: it would keep the whole banner.
  assert.deepEqual(states(), ["idle", "idle"]);
});

test("what loads late begins nothing on a banner that is over", () => {
  for (const over of ["hold", "end"] as const) {
    const { target, played } = stage();
    const loops = new Loops(false);
    loops[over]();
    loops.play(target, [], course)();
    assert.equal(played.length, 0, over);
  }
});

test("the badge plays again after it was gone", () => {
  const { target, states } = stage();
  const loops = new Loops(false);
  loops.play(target, [], course);
  loops.stop();
  loops.play(target, [], course);
  assert.deepEqual(states(), ["idle", "running"]);
});
