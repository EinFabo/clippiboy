import { test } from "node:test";
import assert from "node:assert/strict";
import { agoText, clampRange, clipMarkerSeconds, defaultRange, nudge, placeOn, SECOND, shownLabels } from "./markers.ts";

const S = SECOND;

test("a marker opens 15 s before to 5 s after it", () => {
  assert.deepEqual(defaultRange(100 * S, 0, 200 * S), { from: 85 * S, to: 105 * S });
});

test("the default range is clamped to the buffer", () => {
  // Set 3 s ago: the end stops at the newest moment.
  assert.deepEqual(defaultRange(197 * S, 0, 200 * S), { from: 182 * S, to: 200 * S });
  // Near the oldest moment: the start stops there.
  assert.deepEqual(defaultRange(10 * S, 0, 200 * S), { from: 0, to: 15 * S });
});

test("a range is put in order, inside the buffer, a second at least", () => {
  const [oldest, newest] = [100 * S, 200 * S];
  assert.deepEqual(clampRange(140 * S, 120 * S, oldest, newest), { from: 120 * S, to: 140 * S });
  assert.deepEqual(clampRange(80 * S, 250 * S, oldest, newest), { from: 100 * S, to: 200 * S });
  assert.deepEqual(clampRange(150 * S, 150 * S, oldest, newest), { from: 150 * S, to: 151 * S });
  assert.deepEqual(clampRange(200 * S, 200 * S, oldest, newest), { from: 199 * S, to: 200 * S });
  assert.equal(clampRange(0, 1, 200 * S, 100 * S), null);
});

test("a handle moves by the step and never past the other one", () => {
  const range = { from: 120 * S, to: 140 * S };
  assert.deepEqual(nudge(range, "from", -1, 100 * S, 200 * S), { from: 119 * S, to: 140 * S });
  assert.deepEqual(nudge(range, "to", 1, 100 * S, 200 * S), { from: 120 * S, to: 141 * S });
  // Up against the other handle: a second stays between them.
  assert.deepEqual(nudge({ from: 120 * S, to: 121 * S }, "from", 1, 100 * S, 200 * S), {
    from: 120 * S,
    to: 121 * S,
  });
  // And against the buffer's ends.
  assert.deepEqual(nudge({ from: 100 * S, to: 140 * S }, "from", -1, 100 * S, 200 * S), {
    from: 100 * S,
    to: 140 * S,
  });
});

test("a moment sits on the bar by its share of the buffer", () => {
  assert.equal(placeOn(150 * S, 100 * S, 200 * S), 0.5);
  assert.equal(placeOn(250 * S, 100 * S, 200 * S), 1);
  assert.equal(placeOn(50 * S, 100 * S, 200 * S), 0);
  assert.equal(placeOn(100 * S, 100 * S, 100 * S), 1);
});

test("how long ago, as minutes and seconds", () => {
  assert.equal(agoText(5), "0:05 ago");
  assert.equal(agoText(84), "1:24 ago");
  assert.equal(agoText(3723), "1:02:03 ago");
  assert.equal(agoText(-2), "0:00 ago");
});

test("a clip's markers, in seconds on the file as it stands", () => {
  const clip = { markers: [4_000, 12_500, 40_000], original: null };
  assert.deepEqual(clipMarkerSeconds(clip, 30), [4, 12.5]);
  // Trimmed: counted from where the excerpt begins.
  const trimmed = { markers: [4_000, 12_500], original: { startMs: 10_000, endMs: 20_000, durationMs: 30_000 } };
  assert.deepEqual(clipMarkerSeconds(trimmed, 10), [2.5]);
  // A clip from before 1.1 has none.
  assert.deepEqual(clipMarkerSeconds({ original: null }, 30), []);
  assert.deepEqual(clipMarkerSeconds(clip, 0), [], "no length known yet");
});

test("labels too close to a neighbour stay off, the newest and the picked one first", () => {
  assert.deepEqual(shownLabels([0.1, 0.5, 0.52, 0.9], null), [true, false, true, true]);
  assert.deepEqual(shownLabels([0.1, 0.5, 0.52, 0.9], 1), [true, true, false, true]);
  assert.deepEqual(shownLabels([], null), []);
});
