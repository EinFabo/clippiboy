import { test } from "node:test";
import assert from "node:assert/strict";
import { HIDDEN_NAME, hidesNames, nameInLine, sentence, shownCode, shownName } from "./streamerText.ts";

test("streamer mode puts a friend in place of the name", () => {
  assert.equal(shownName("Luca", false), "Luca");
  assert.equal(shownName("Luca", true), HIDDEN_NAME);
});

test("streamer mode shows nothing of the friend code", () => {
  assert.equal(shownCode("ABCD-EFGH", false), "ABCD-EFGH");
  assert.ok(!shownCode("ABCD-EFGH", true).includes("ABCD"));
});

test("names hide in streamer mode until shown for a moment", () => {
  assert.equal(hidesNames({ active: false, revealed: false }), false);
  assert.equal(hidesNames({ active: true, revealed: false }), true);
  assert.equal(hidesNames({ active: true, revealed: true }), false);
  assert.equal(hidesNames({ active: false, revealed: true }), false);
});

test("a hidden name inside a line reads as a friend", () => {
  assert.equal(nameInLine("Luca", false), "Luca");
  assert.equal(nameInLine("Luca", true), "a friend");
  assert.equal(sentence(`${nameInLine("Luca", true)} has your clip`), "A friend has your clip");
  assert.equal(sentence(`Sending to ${nameInLine("Luca", true)}…`), "Sending to a friend…");
  assert.equal(sentence("luca"), "Luca");
  assert.equal(sentence(""), "");
});
