import { test } from "node:test";
import assert from "node:assert/strict";
import { leaveOutEntries } from "./leaveOutEntry.ts";

test("a clip's share list starts with the voice chat switch, a still has none", () => {
  let patched: unknown;
  const clip = leaveOutEntries(false, true, (patch) => void (patched = patch));
  assert.equal(clip[0].kind, "item");
  assert.deepEqual(
    clip[0].kind === "item" && [clip[0].label, clip[0].checked],
    ["Leave out voice chat", true],
  );
  assert.equal(clip[1].kind, "separator");
  if (clip[0].kind === "item") clip[0].onSelect();
  assert.deepEqual(patched, { publicMuteVoice: false });
  assert.deepEqual(leaveOutEntries(true, true, () => {}), []);
});
