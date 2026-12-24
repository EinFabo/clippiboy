import { test } from "node:test";
import assert from "node:assert/strict";
import { beforeSharing, leaving, menuOwns, playerKey, seekTarget, sliderOwns, typesText } from "./viewer.ts";

test("Escape and the arrows belong to an open menu", () =>
  assert.deepEqual(["Escape", "ArrowUp", "ArrowDown"].map((k) => menuOwns(k, -1)), [true, true, true]));
test("Enter belongs to the menu only with an entry picked", () => {
  assert.equal(menuOwns("Enter", -1), false);
  assert.equal(menuOwns("Enter", 0), true);
});
test("other keys pass on", () => assert.equal(menuOwns("k", 2), false));
test("a slider is not a text field", () => {
  assert.equal(typesText({ tagName: "INPUT", type: "range" }), false);
  assert.equal(typesText({ tagName: "INPUT", type: "text" }), true);
  assert.equal(typesText({ tagName: "TEXTAREA" }), true);
  assert.equal(typesText(null), false);
});
test("a focused slider keeps the keys that move it", () => {
  const slider = { tagName: "INPUT", type: "range" };
  for (const key of ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"]) {
    assert.equal(sliderOwns(slider, key), true, key);
  }
  assert.equal(sliderOwns(slider, " "), false);
  assert.equal(sliderOwns(slider, "i"), false);
  assert.equal(sliderOwns({ tagName: "VIDEO" }, "ArrowLeft"), false);
  assert.equal(sliderOwns(null, "ArrowLeft"), false);
});
test("unapplied edits are asked about before the player closes", () => assert.equal(leaving(false, true), "ask"));
test("a running write keeps the player open", () => assert.equal(leaving(true, false), "wait"));
test("with nothing changed it just closes", () => assert.equal(leaving(false, false), "go"));
test("sharing saves what is set and not applied, and asks first for a final cut", () => {
  assert.equal(beforeSharing(false, false, false), "go");
  assert.equal(beforeSharing(false, true, false), "save");
  assert.equal(beforeSharing(false, true, true), "ask");
});
test("sharing while the file is being written waits for the write, whatever is set", () => {
  assert.equal(beforeSharing(true, false, false), "wait");
  assert.equal(beforeSharing(true, true, true), "wait");
});

test("a jump stays inside the file, and waits for its length", () => {
  assert.equal(seekTarget(12, 30), 12);
  assert.equal(seekTarget(-4, 30), 0);
  assert.equal(seekTarget(45, 30), 30);
  // Before the metadata the length is NaN, and `currentTime = NaN` throws.
  assert.equal(seekTarget(5, Number.NaN), null);
  assert.equal(seekTarget(Number.NaN, 30), null);
  // A stream without a known end reports Infinity: only the start holds.
  assert.equal(seekTarget(5, Number.POSITIVE_INFINITY), 5);
});

test("both players read the same keys", () => {
  assert.deepEqual(playerKey("ArrowRight", false), { kind: "seek", by: 5 });
  assert.deepEqual(playerKey("ArrowRight", true), { kind: "seek", by: 1 });
  assert.deepEqual(playerKey("ArrowLeft", true), { kind: "seek", by: -1 });
  assert.deepEqual(playerKey("K", false), { kind: "toggle" });
  assert.deepEqual(playerKey(" ", false), { kind: "toggle" });
  assert.deepEqual(playerKey("j", false), { kind: "seek", by: -10 });
  assert.deepEqual(playerKey("L", true), { kind: "seek", by: 10 });
  assert.deepEqual(playerKey(",", false), { kind: "frame", by: -1 });
  assert.deepEqual(playerKey("End", false), { kind: "seekTo", to: "end" });
  assert.deepEqual(playerKey("ArrowDown", false), { kind: "volume", by: -0.1 });
  assert.deepEqual(playerKey("M", false), { kind: "mute" });
});

test("other keys are left to the player's own extras", () => {
  for (const key of ["x", "f", "Escape", "Enter", "toString", "constructor"]) assert.equal(playerKey(key, false), null);
});
