import { test } from "node:test";
import assert from "node:assert/strict";
import { labelToSave, settlesWithoutChange, titleToSave } from "./draft.ts";

test("a field that was never edited saves nothing", () =>
  assert.equal(labelToSave(null, "Game"), null));
test("an unchanged name saves nothing", () => {
  assert.equal(labelToSave("Game", "Game"), null);
  assert.equal(labelToSave("  Game ", "Game"), null);
});
test("an emptied name is not saved", () => assert.equal(labelToSave("  ", "Game"), null));
test("a new name is saved trimmed", () => assert.equal(labelToSave(" Mic ", "Game"), "Mic"));

test("a knob let go where it was pressed leaves a draft no change event clears", () => {
  assert.equal(settlesWithoutChange("10", "10"), true);
  assert.equal(settlesWithoutChange("-3.5", "-3.5"), true);
});
test("a knob let go elsewhere is cleared by the change event", () =>
  assert.equal(settlesWithoutChange("10", "15"), false));
test("a release without a press settles nothing", () =>
  assert.equal(settlesWithoutChange(null, "10"), false));

test("Enter on an untitled clip saves nothing — the file name is only a placeholder", () => {
  assert.equal(titleToSave("", null), undefined);
  assert.equal(titleToSave("   ", null), undefined);
});

test("a typed title is trimmed; the same title saves nothing", () => {
  assert.equal(titleToSave(" B ", "A"), "B");
  assert.equal(titleToSave("A", "A"), undefined);
  assert.equal(titleToSave(" A ", "A"), undefined);
  assert.equal(titleToSave("New", null), "New");
});

test("emptying a title clears it back to the file name", () => {
  assert.equal(titleToSave("  ", "A"), null);
});
