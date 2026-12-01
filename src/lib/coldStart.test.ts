import { test } from "node:test";
import assert from "node:assert/strict";
import { groupLine, inviteMessage, shareCard, showsColdStart, type ShareCardInput } from "./coldStart.ts";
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

const friend = { id: "f", username: "f", displayName: "F", avatar: null };

test("the invite card stands in for the list only signed in, loaded and without friends", () => {
  const view = (signedIn: boolean, loaded: boolean, friends: (typeof friend)[]) => ({ signedIn, loaded, lists: { friends } });
  assert.equal(showsColdStart(view(true, true, [])), true);
  assert.equal(showsColdStart(view(true, true, [friend])), false);
  // Before the first fetch an empty list says nothing.
  assert.equal(showsColdStart(view(true, false, [])), false);
  assert.equal(showsColdStart(view(false, true, [])), false);
});

test("the message for Discord carries the link", () => {
  const text = inviteMessage("https://clippiboy.com/i/ABCD2345");
  assert.match(text, /https:\/\/clippiboy\.com\/i\/ABCD2345$/);
  assert.match(text, /ClippiBoy/);
});

test("a group link says how many are in and how long it has", () => {
  const now = 1_000_000_000;
  const day = 86_400_000;
  assert.equal(groupLine({ members: 1, expiresAt: now + 7 * day }, now), "1 in · 7 days left");
  assert.equal(groupLine({ members: 4, expiresAt: now + day + 1 }, now), "4 in · 2 days left");
  assert.equal(groupLine({ members: 4, expiresAt: now + day }, now), "4 in · 1 day left");
  assert.equal(groupLine({ members: 25, expiresAt: now + 5 * 3_600_000 }, now), "25 in · 5 h left");
  assert.equal(groupLine({ members: 2, expiresAt: now + 60_000 }, now), "2 in · 1 h left");
});

const base = (over: Partial<ShareCardInput> = {}): ShareCardInput => ({
  card: { clip: null, done: false },
  clips: [clip("old", { createdAt: 1 })],
  before: new Set(["old"]),
  signedIn: true,
  loaded: true,
  friends: 0,
  ...over,
});

test("the first clip saved signed in without friends gets the card", () => {
  const clips = [clip("old", { createdAt: 1 }), clip("new", { createdAt: 2 })];
  assert.deepEqual(shareCard(base({ clips })), { show: null, claim: "new", finish: false });
});

test("no card for a clip saved signed out, with friends, before the lists, or on the first look", () => {
  const clips = [clip("old", { createdAt: 1 }), clip("new", { createdAt: 2 })];
  const none = { show: null, claim: null, finish: false };
  assert.deepEqual(shareCard(base({ clips, signedIn: false })), none);
  assert.deepEqual(shareCard(base({ clips, friends: 1 })), none);
  assert.deepEqual(shareCard(base({ clips, loaded: false })), none);
  // The library as it was at start is nothing new.
  assert.deepEqual(shareCard(base({ clips, before: null })), none);
});

test("a screenshot, a recording or a clip from a friend is not a saved clip", () => {
  const none = { show: null, claim: null, finish: false };
  for (const extra of [
    clip("shot", { createdAt: 2, screenshot: true }),
    clip("rec", { createdAt: 2, recording: true }),
    clip("got", { createdAt: 2, unseen: true, tags: ["from Luca"] }),
    clip("opened", { createdAt: 2, tags: ["from Luca"] }),
  ]) {
    assert.deepEqual(shareCard(base({ clips: [clip("old", { createdAt: 1 }), extra] })), none, extra.id);
  }
});

test("the claimed clip shows while it is the newest, then the card is over for good", () => {
  const mine = clip("new", { createdAt: 2 });
  const card = { clip: "new", done: false };
  const shown = shareCard(base({ card, clips: [clip("old", { createdAt: 1 }), mine], before: new Set(["old", "new"]) }));
  assert.deepEqual(shown, { show: mine, claim: null, finish: false });
  // Another item came after it.
  const later = shareCard(base({ card, clips: [mine, clip("shot", { createdAt: 3, screenshot: true })] }));
  assert.deepEqual(later, { show: null, claim: null, finish: true });
  // Deleted.
  assert.deepEqual(shareCard(base({ card, clips: [clip("old")] })), { show: null, claim: null, finish: true });
  // A friend came meanwhile: nothing to show them how.
  assert.deepEqual(shareCard(base({ card, clips: [mine], friends: 1 })), { show: null, claim: null, finish: true });
  // Signed out for now: hidden, not over.
  assert.deepEqual(shareCard(base({ card, clips: [mine], signedIn: false })), { show: null, claim: null, finish: false });
});

test("done is done", () => {
  const clips = [clip("old", { createdAt: 1 }), clip("new", { createdAt: 2 })];
  assert.deepEqual(shareCard(base({ card: { clip: "new", done: true }, clips })), { show: null, claim: null, finish: false });
  assert.deepEqual(shareCard(base({ card: { clip: null, done: true }, clips })), { show: null, claim: null, finish: false });
});
