import { test } from "node:test";
import assert from "node:assert/strict";
import {
  bufferPreset,
  bufferPresetLabel,
  camMemoryMb,
  clipLength,
  clipMegabytes,
  megabytesPerMinute,
  memoryBudgetMb,
  memoryLimitSummary,
  memoryNeededMb,
  nearestStep,
  encoderShown,
} from "./videoPlan.ts";

test("buffer presets match only the four steps", () => {
  assert.equal(bufferPreset(30), 30);
  assert.equal(bufferPreset(120), 120);
  assert.equal(bufferPreset(300), 300);
  assert.equal(bufferPreset(45), null);
  assert.equal(bufferPreset(600), null);
  assert.deepEqual([30, 60, 120, 300].map(bufferPresetLabel), ["30 s", "1 min", "2 min", "5 min"]);
});

test("megabytes per minute follow the clip maths", () => {
  assert.equal(megabytesPerMinute(20000), clipMegabytes(20000, 60));
  assert.equal(megabytesPerMinute(20000), 148);
});

test("memory budget: explicit wins, else bitrate with half on top, at least 64", () => {
  assert.equal(memoryBudgetMb({ bitrateKbps: 20000 }, { seconds: 120, memoryMb: 512 }), 512);
  // 20 000 kbit/s = 2 500 000 B/s × 120 s × 1.5 = 429.15 MiB — what the core reserves.
  assert.equal(memoryBudgetMb({ bitrateKbps: 20000 }, { seconds: 120, memoryMb: 0 }), 429);
  assert.equal(memoryBudgetMb({ bitrateKbps: 1000 }, { seconds: 15, memoryMb: 0 }), 64);
});

test("clip length is capped by the buffer; 0 means all of it", () => {
  assert.equal(clipLength({ seconds: 120, clipSeconds: 0 }), 120);
  assert.equal(clipLength({ seconds: 60, clipSeconds: 90 }), 60);
  assert.equal(clipLength({ seconds: 120, clipSeconds: 30 }), 30);
});

test("memory limit summary: enough, or only so many seconds", () => {
  assert.deepEqual(memoryLimitSummary(512, 20000, 120), { text: "512 MB · enough for the full 2 min", warn: false });
  assert.deepEqual(memoryLimitSummary(220, 20000, 120), { text: "220 MB · only about 1 min 1 s at this quality", warn: true });
});

test("nearestStep names the closest quality step", () => {
  assert.equal(nearestStep(50).label, "Smallest");
  assert.equal(nearestStep(70).label, "Balanced");
  assert.equal(nearestStep(100).label, "Highest");
});

test("encoderShown falls back to x264 when the chosen one is missing", () => {
  const list = [
    { id: "nvenc", name: "NVIDIA NVENC", available: false },
    { id: "x264", name: "x264", available: true },
  ];
  assert.equal(encoderShown(list, "nvenc"), "x264");
  assert.equal(encoderShown(list, "x264"), "x264");
  assert.equal(encoderShown([], "amf"), "amf");
});

test("memory needed counts like config::effective_memory_bytes", () => {
  assert.equal(memoryNeededMb(20000, 120), 429);
  assert.equal(memoryNeededMb(50000, 300), 2682);
  // At least one second, as the core counts it.
  assert.equal(memoryNeededMb(8000, 0), memoryNeededMb(8000, 1));
});

test("cam memory mirrors config::effective_cam_memory_bytes", () => {
  // (120 + 2 + 12) s × 375 000 B/s × 1.5 = 71.88 MiB
  assert.equal(camMemoryMb(120, 2, "p720"), 72);
  assert.equal(camMemoryMb(120, 2, "p1080"), 144);
  // The 16 MiB floor.
  assert.equal(camMemoryMb(0, 1, "p720"), 16);
});

test("memory limit summary: a limit just under what the core reserves is not enough", () => {
  // 20 000 kbit/s for 120 s needs 429.15 MiB: 429 falls short, 430 holds it all.
  assert.deepEqual(memoryLimitSummary(429, 20000, 120), { text: "429 MB · only about 1 min 59 s at this quality", warn: true });
  assert.deepEqual(memoryLimitSummary(430, 20000, 120), { text: "430 MB · enough for the full 2 min", warn: false });
});
