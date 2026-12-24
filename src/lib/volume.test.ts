import { test } from "node:test";
import assert from "node:assert/strict";
import { VOLUME_START, heard, volumeAfter, type VolumeAction, type VolumeState } from "./volume.ts";

const run = (...actions: VolumeAction[]): VolumeState => actions.reduce(volumeAfter, VOLUME_START);

test("dragging to 0 mutes; the speaker button brings the sound back", () => {
  const dragged = run({ set: 0.6 }, { set: 0.3 }, { set: 0 });
  assert.equal(dragged.muted, true);
  assert.equal(heard(dragged), 0);
  const back = volumeAfter(dragged, { toggle: true });
  assert.equal(back.muted, false);
  assert.equal(heard(back), 0.3);
});

test("a drag that passed through near silence comes back at full volume", () => {
  const dragged = run({ set: 0.5 }, { set: 0.02 }, { set: 0 });
  assert.equal(heard(volumeAfter(dragged, { toggle: true })), 1);
});

test("muting with the button and unmuting keeps the volume", () => {
  const muted = run({ set: 0.7 }, { toggle: true });
  assert.equal(heard(muted), 0);
  assert.equal(heard(volumeAfter(muted, { toggle: true })), 0.7);
});

test("ArrowUp from silence is heard at once", () => {
  const up = run({ set: 0 }, { nudge: 0.1 }, { nudge: 0.1 });
  assert.equal(up.muted, false);
  assert.equal(heard(up), 0.2);
});

test("key steps stay within 0 and 1 and reach both ends", () => {
  let state = VOLUME_START;
  for (let i = 0; i < 12; i++) state = volumeAfter(state, { nudge: -0.1 });
  assert.equal(heard(state), 0);
  assert.equal(state.muted, true);
  for (let i = 0; i < 12; i++) state = volumeAfter(state, { nudge: 0.1 });
  assert.equal(heard(state), 1);
});

test("ArrowUp while muted from the button starts from silence", () => {
  assert.equal(heard(run({ set: 0.8 }, { toggle: true }, { nudge: 0.1 })), 0.1);
});

test("a NaN or infinite value leaves the volume as it was", () => {
  const before = run({ set: 0.4 });
  for (const bad of [NaN, Infinity, -Infinity]) {
    assert.deepEqual(volumeAfter(before, { set: bad }), before);
    assert.deepEqual(volumeAfter(before, { nudge: bad }), before);
  }
});
