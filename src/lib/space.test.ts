import { test } from "node:test";
import assert from "node:assert/strict";
import { driveLabel, spaceCard } from "./space.ts";

const GB = 1024 ** 3;

test("the drive is named as Windows shows it", () => {
  assert.equal(driveLabel("D:\\Clips\\ClippiBoy"), "D:");
  assert.equal(driveLabel("c:\\Users\\x\\Videos"), "C:");
  assert.equal(driveLabel("\\\\nas\\clips\\ClippiBoy"), "\\\\nas\\clips");
  assert.equal(driveLabel("clips"), "clips");
});

test("no card while there is room", () => {
  assert.equal(spaceCard(null, 2 * GB, null, "D:"), null);
});

test("a drop shows the free room and offers Recently deleted", () => {
  assert.deepEqual(spaceCard({ freeBytes: 3.4 * GB, drop: 1 }, 2.1 * GB, null, "D:"), {
    title: "Clip drive almost full",
    detail: "3.4 GB left on D:",
    empty: "Empty Recently deleted (2.1 GB)",
  });
});

test("with Recently deleted empty there is nothing to offer", () => {
  assert.equal(spaceCard({ freeBytes: 3.4 * GB, drop: 1 }, 0, null, "D:")?.empty, null);
});

test("dismissed, the card stays away until the next drop", () => {
  assert.equal(spaceCard({ freeBytes: 3 * GB, drop: 2 }, 0, 2, "D:"), null);
  assert.notEqual(spaceCard({ freeBytes: 3 * GB, drop: 3 }, 0, 2, "D:"), null);
});
