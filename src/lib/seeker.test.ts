import { test } from "node:test";
import assert from "node:assert/strict";
import { createSeeker } from "./seeker.ts";

function rig() {
  const seeks: number[] = [];
  const media = {
    seeking: false,
    set currentTime(at: number) {
      seeks.push(at);
      this.seeking = true;
    },
    get currentTime() {
      return seeks.at(-1) ?? 0;
    },
  };
  const follower = { currentTime: 0, seeking: false };
  const queue: Array<() => void> = [];
  const clock = { now: 1_000 };
  const seeker = createSeeker(() => media, () => [follower, null], (run) => queue.push(run), () => clock.now);
  const frame = () => queue.splice(0).forEach((run) => run());
  return { seeks, media, follower, seeker, frame, clock, queue };
}

test("a drag seeks once at a time, always to the newest place", () => {
  const { seeks, media, seeker, frame, queue } = rig();
  for (const at of [9, 8, 7, 6]) seeker.to(at);
  assert.deepEqual(seeks, [9]);
  assert.equal(queue.length, 1, "one wait, however many moves");
  frame();
  assert.deepEqual(seeks, [9], "still on its way");
  media.seeking = false;
  frame();
  assert.deepEqual(seeks, [9, 6]);
  media.seeking = false;
  frame();
  assert.deepEqual(seeks, [9, 6], "nothing left to do");
});

test("the picture on top is waited for too", () => {
  const { seeks, media, follower, seeker, frame } = rig();
  seeker.to(5);
  media.seeking = false;
  follower.seeking = true;
  seeker.to(4);
  assert.deepEqual(seeks, [5]);
  follower.seeking = false;
  frame();
  assert.deepEqual(seeks, [5, 4]);
});

test("letting go lands at once, and nothing older follows", () => {
  const { seeks, media, seeker, frame } = rig();
  seeker.to(5);
  seeker.to(4);
  seeker.land(3);
  media.seeking = false;
  frame();
  assert.deepEqual(seeks, [5, 3]);
});

test("a seek that hangs does not hold the drag up for good", () => {
  const { seeks, seeker, frame, clock } = rig();
  seeker.to(5);
  seeker.to(4);
  clock.now += 500;
  frame();
  assert.deepEqual(seeks, [5, 4]);
});
