import { test } from "node:test";
import assert from "node:assert/strict";
import { badgeCount, badgeTitle, newClipsLine, sender, unseenClips } from "./inbox.ts";
import type { Clip } from "./types.ts";

const clip = (id: string, over: Partial<Clip> = {}): Clip => ({
  id,
  path: `C:/clips/${id}.mp4`,
  createdAt: 0,
  durationMs: 1000,
  game: null,
  width: 1920,
  height: 1080,
  sizeBytes: 1,
  thumbPath: null,
  title: null,
  description: null,
  favorite: false,
  edit: null,
  original: null,
  originalAvailable: false,
  facecam: null,
  screenshot: false,
  recording: false,
  tags: [],
  ...over,
});

test("the inbox holds the unseen clips, newest first", () => {
  const clips = [
    clip("own", { createdAt: 5 }),
    clip("older", { createdAt: 1, unseen: true }),
    clip("newer", { createdAt: 3, unseen: true }),
    clip("opened", { createdAt: 4, unseen: false }),
  ];
  assert.deepEqual(
    unseenClips(clips).map((c) => c.id),
    ["newer", "older"],
  );
  assert.deepEqual(unseenClips([clip("from-before")]), [], "a clip without the flag counts as seen");
});

test("who sent a clip comes from its tag, in any case", () => {
  assert.equal(sender(clip("a", { tags: ["ace", "from Luca"] })), "Luca");
  assert.equal(sender(clip("b", { tags: ["From Marvin Meier"] })), "Marvin Meier");
  assert.equal(sender(clip("c", { tags: ["with Luca", "fromage"] })), null);
  assert.equal(sender(clip("d")), null);
});

test("the badge counts requests, open offers and unseen clips", () => {
  assert.equal(badgeCount(1, 2, 3), 6);
  assert.equal(badgeCount(0, 0, 0), 0);
  assert.equal(badgeTitle(2, 0), "2 waiting for your answer");
  assert.equal(badgeTitle(0, 1), "1 new clip");
  assert.equal(badgeTitle(1, 3), "1 waiting for your answer · 3 new clips");
});

test("the console says how many clips are new", () => {
  assert.equal(newClipsLine(1), "1 new clip");
  assert.equal(newClipsLine(4), "4 new clips");
});
