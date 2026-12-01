import { test } from "node:test";
import assert from "node:assert/strict";
import { answerLeftText, queuedNote, waitingFor, waitingLine, waitingTotal } from "./waiting.ts";
import type { Waiting } from "./types.ts";

const entry = (id: string, friendId: string, delivering = false): Waiting => ({
  id,
  friendId,
  clipId: `clip-${id}`,
  queuedAt: 0,
  delivering,
});

test("a friend's waiting clips leave out the one being sent", () => {
  const list = [entry("a", "luca"), entry("b", "luca", true), entry("c", "luca"), entry("d", "marvin")];
  assert.deepEqual(
    waitingFor(list, "luca").map((w) => w.id),
    ["a", "c"],
  );
  assert.equal(waitingFor(list, "nobody").length, 0);
  assert.equal(waitingTotal(list), 3);
});

test("the waiting line counts the clips", () => {
  assert.equal(waitingLine(1), "1 clip waiting");
  assert.equal(waitingLine(2), "2 clips waiting");
});

test("an offer's time left reads in seconds for the last minute, in minutes before", () => {
  assert.equal(answerLeftText(45), "45 s left");
  assert.equal(answerLeftText(60), "60 s left");
  assert.equal(answerLeftText(61), "2 min left");
  assert.equal(answerLeftText(600), "10 min left");
  assert.equal(answerLeftText(0), "0 s left");
});

test("queueing says where the clips go and when", () => {
  assert.equal(queuedNote("Luca", 1), "Goes to Luca once they're online");
  assert.equal(queuedNote("Luca", 3), "3 clips go to Luca once they're online");
  assert.equal(queuedNote("Luca", 0), "Already waiting for Luca");
});
