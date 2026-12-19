import { test } from "node:test";
import assert from "node:assert/strict";
import { formatTimeLeft, recordingSecondsLeft } from "./recordingLeft.ts";

const MB = 1024 ** 2;
const GB = 1024 ** 3;

test("the gap closes by what is written and by what saving needs", () => {
  // 100 s: 3000 MB of working files for a file of 1000 MB; 100 GB free.
  const left = recordingSecondsLeft(100 * GB, 3000 * MB, 1000 * MB, 100)!;
  const expected = (100 * GB - 1000 * MB - 512 * MB) / (40 * MB);
  assert.equal(left, expected);
});

test("no number before the rate settles or without the free room", () => {
  assert.equal(recordingSecondsLeft(100 * GB, 100 * MB, 100 * MB, 10), null);
  assert.equal(recordingSecondsLeft(100 * GB, 0, 0, 60), null);
  assert.equal(recordingSecondsLeft(100 * GB, 100 * MB, null, 60), null);
  assert.equal(recordingSecondsLeft(null, 100 * MB, 100 * MB, 60), null);
  assert.equal(recordingSecondsLeft(0, 100 * MB, 100 * MB, 60), null);
});

test("a drive already past the line says nothing is left", () => {
  assert.equal(recordingSecondsLeft(1 * GB, 800 * MB, 800 * MB, 60), 0);
});

test("the time left reads coarse and rounds down", () => {
  assert.equal(formatTimeLeft(30), "less than a minute left");
  assert.equal(formatTimeLeft(7 * 60 + 50), "≈ 7 min left");
  assert.equal(formatTimeLeft(47 * 60), "≈ 45 min left");
  assert.equal(formatTimeLeft(2 * 3600 + 19 * 60), "≈ 2 h 10 min left");
  assert.equal(formatTimeLeft(3 * 3600 + 5 * 60), "≈ 3 h left");
  assert.equal(formatTimeLeft(14 * 3600 + 50 * 60), "≈ 14 h left");
});
