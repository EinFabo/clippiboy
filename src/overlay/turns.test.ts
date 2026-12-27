import { test } from "node:test";
import assert from "node:assert/strict";
import type { BannerEvent, OverlayBanner } from "@/lib/types";
import {
  EMPTY,
  badgeSeen,
  due,
  finish,
  folding,
  record,
  settle,
  take,
  timeIn,
  timeSince,
  wantBadge,
  type Stage,
} from "./turns.ts";

const banner = (event: BannerEvent, more: Partial<OverlayBanner> = {}): OverlayBanner => ({
  event,
  title: event,
  detail: null,
  thumbPath: null,
  game: null,
  seconds: null,
  name: null,
  avatar: null,
  hotkey: null,
  count: null,
  emoji: null,
  offer: false,
  durationMs: 3500,
  brisk: false,
  corner: "bottomRight",
  ...more,
});
const saving = banner("clipSaving", { durationMs: 60_000 });
const saved = banner("clipSaved");
const failed = banner("clipFailed", { durationMs: 6000 });
const events = (stage: Stage) => stage.turn?.steps.map((step) => step.banner.event) ?? [];
const near = (a: number, b: number) => assert.ok(Math.abs(a - b) < 0.5, `${a} is not ${b}`);

test("a banner stands for its time, leaves, and nothing is left to wake up for", () => {
  let stage = take(EMPTY, saved, 1000);
  assert.equal(due(stage), 4500);
  stage = settle(stage, 4500);
  assert.equal(due(stage), 4920);
  stage = settle(stage, 4920);
  assert.equal(stage.turn, null);
  assert.equal(due(stage), Infinity);
});

test("a clip saved at once never says that it is being saved", () => {
  const stage = take(take(EMPTY, saving, 0), saved, 300);
  assert.deepEqual(events(stage), ["clipSaved"]);
  assert.equal(stage.turn!.steps[0].at, 0);
  // Its time counts from the result.
  assert.equal(stage.turn!.leave, 3800);
});

test("words that are coming out are let out before they change", () => {
  const stage = take(take(EMPTY, saving, 0), saved, 700);
  assert.deepEqual(events(stage), ["clipSaving", "clipSaved"]);
  near(stage.turn!.steps[1].at, 1100);
});

test("a clip that took long goes on at once, on the same card", () => {
  const before = take(EMPTY, saving, 0);
  const stage = take(before, saved, 8000);
  assert.equal(stage.turn!.id, before.turn!.id);
  assert.equal(stage.turn!.steps[1].at, 8000);
  assert.deepEqual(stage.past, []);
});

test("a failure waits for nothing", () => {
  const stage = take(take(EMPTY, saving, 0), failed, 900);
  assert.equal(stage.turn!.steps[1].at, 900);
  // Before the C stands there is nothing to close: a warning of its own.
  const early = take(take(EMPTY, saving, 0), failed, 400);
  assert.equal(early.turn!.act, "warning");
  assert.equal(early.turn!.start, 400);
  assert.equal(early.turn!.entry, "swap");
});

test("saving, quitting and the result are one banner", () => {
  let stage = take(EMPTY, saving, 0);
  stage = take(stage, banner("clipFinishing", { durationMs: 30_000 }), 3000);
  stage = take(stage, saved, 3100);
  assert.deepEqual(events(stage), ["clipSaving", "clipFinishing", "clipSaved"]);
  near(stage.turn!.steps[2].at, 3500);
});

test("a second save right after the first begins anew on the card that stands", () => {
  let stage = take(take(EMPTY, saving, 0), saved, 2000);
  const first = stage.turn!;
  stage = take(stage, saving, 2500);
  assert.notEqual(stage.turn!.id, first.id);
  assert.equal(stage.turn!.card, first.card);
  assert.equal(stage.turn!.entry, "swap");
  assert.equal(stage.past.length, 1);
  assert.equal(stage.past[0].whole, false);
  // And its result belongs to it.
  stage = take(stage, saved, 5000);
  assert.deepEqual(events(stage), ["clipSaving", "clipSaved"]);
});

test("pressing twice does not start the same banner twice", () => {
  const shot = banner("shotTaking", { durationMs: 60_000 });
  const before = take(EMPTY, shot, 0);
  const stage = take(before, shot, 2000);
  assert.equal(stage.turn!.id, before.turn!.id);
  assert.equal(stage.turn!.leave, 62_000);
});

test("a screenshot during a save takes the card, and the clip's result comes as its own", () => {
  let stage = take(EMPTY, saving, 0);
  stage = take(stage, banner("shotTaking", { durationMs: 60_000 }), 1500);
  assert.equal(stage.turn!.act, "shot");
  stage = take(stage, saved, 3000);
  assert.deepEqual(events(stage), ["clipSaved"]);
  assert.equal(stage.turn!.entry, "swap");
});

test("the picture is not shown before the finder stands", () => {
  // The finder's own time holds it back (`ShotAct`), and nothing is said of
  // taking it.
  let stage = take(take(EMPTY, banner("shotTaking"), 0), banner("shotSaved"), 100);
  assert.deepEqual(events(stage), ["shotSaved"]);
  assert.equal(stage.turn!.steps[0].at, 0);
  // On a card that stood already everything comes sooner, those words too.
  const taking = take(take(EMPTY, saved, 0), banner("shotTaking"), 2000);
  stage = take(taking, banner("shotSaved"), 2450);
  assert.deepEqual(events(stage), ["shotSaved"]);
  stage = take(taking, banner("shotSaved"), 2550);
  assert.deepEqual(events(stage), ["shotTaking", "shotSaved"]);
});

test("a card of another size makes way, one of the same size stays", () => {
  const clip = take(EMPTY, saved, 0);
  const friend = take(clip, banner("clipOffered"), 1000);
  assert.equal(friend.past[0].whole, true);
  assert.equal(friend.turn!.entry, "fresh");
  assert.equal(friend.turn!.start, 1080);
  const next = take(friend, banner("clipArrived"), 3000);
  assert.equal(next.past.at(-1)!.whole, false);
  // On the other edge it is another card.
  const moved = take(friend, banner("clipArrived", { corner: "topLeft" }), 3000);
  assert.equal(moved.past.at(-1)!.whole, true);
});

test("a card stays beneath until the one after it is there", () => {
  const stage = take(take(EMPTY, saved, 0), banner("clipOffered"), 1000);
  assert.equal(settle(stage, 1250).past.length, 1);
  assert.equal(settle(stage, 1260).past.length, 0);
  assert.equal(due(stage), 1260);
});

test("a banner taken over before it began is left out", () => {
  const friend = take(take(EMPTY, saved, 0), banner("clipOffered"), 1000);
  // Back to the size of the card that still stands: it stays.
  const shot = take(friend, banner("shotTaking"), 1040);
  assert.equal(shot.turn!.entry, "swap");
  assert.equal(shot.turn!.card, friend.past[0].turn.card);
  assert.deepEqual(shot.past.map((one) => [one.turn.id, one.whole]), [[1, false]]);
  // The same size as the one left out: in its place, at its time.
  const other = take(friend, banner("clipArrived"), 1040);
  assert.equal(other.turn!.entry, "fresh");
  assert.equal(other.turn!.start, 1080);
  assert.deepEqual(other.past.map((one) => [one.turn.id, one.whole]), [[1, true]]);
});

test("a banner that was never drawn hands on what it had taken over", () => {
  // Alone: nothing is there to take over, so the next one fades in.
  const saves = take(EMPTY, saving, 0);
  const alone = take(saves, failed, 2, false, false);
  assert.equal(alone.turn!.entry, "fresh");
  assert.deepEqual(alone.past, []);
  // The card it had from another is still there to be had …
  const again = take(take(EMPTY, saved, 0), saving, 2000);
  const warns = take(again, failed, 2002, false, false);
  assert.equal(warns.turn!.entry, "swap");
  assert.equal(warns.turn!.card, again.turn!.card);
  assert.deepEqual(warns.past.map((one) => [one.turn.id, one.whole]), [[1, false]]);
  // … or goes with the one it belongs to.
  const friend = take(again, banner("clipOffered"), 2002, false, false);
  assert.equal(friend.turn!.entry, "fresh");
  assert.deepEqual(friend.past.map((one) => [one.turn.id, one.whole]), [[1, true]]);
  // Only the last one on a card says what becomes of it.
  const third = take(take(take(take(EMPTY, saved, 0), saved, 2000), saving, 2040), failed, 2042, false, false);
  assert.deepEqual(third.past.map((one) => one.whole), [false, false]);
  // And the badge fades instead of being gone.
  const stops = take(record(EMPTY, true, 0), banner("recordingSaving"), 5000);
  assert.equal(stops.turn!.entry, "badge");
  const broke = take(stops, banner("recordingFailed"), 5002, false, false);
  assert.equal(broke.turn!.entry, "fresh");
  assert.deepEqual(broke.badge, { on: false, since: 5002, snap: false });
});

test("a warning takes over at once, whatever stands", () => {
  for (const event of ["clipSaved", "clipOffered", "recordingStarted"] as const) {
    const stage = take(take(EMPTY, banner(event), 0), banner("bufferStopped"), 500);
    assert.equal(stage.turn!.start, 500);
    assert.equal(stage.turn!.pace, 1);
  }
});

test("what comes during an exit does not go on from it", () => {
  let stage = take(EMPTY, banner("clipSaving", { durationMs: 1000 }), 0);
  stage = take(stage, saved, 1200);
  assert.deepEqual(events(stage), ["clipSaved"]);
  assert.equal(stage.turn!.entry, "swap");
});

test("everything taken over is dropped again, however often it happens", () => {
  let stage: Stage = EMPTY;
  for (let i = 0; i < 20; i++) stage = take(stage, i % 2 ? saved : banner("clipOffered"), i * 30);
  assert.ok(stage.past.length <= 5);
  assert.equal(settle(stage, 1000).past.length, 0);
});

test("a recording folds into its badge and opens out of it", () => {
  let stage = take(EMPTY, banner("recordingStarted"), 0);
  stage = record(stage, true, 800);
  stage = settle(stage, 3500);
  assert.ok(folding(stage.turn!));
  assert.equal(stage.badge.on, false);
  stage = settle(stage, 3920);
  assert.equal(stage.turn, null);
  assert.deepEqual(stage.badge, { on: true, since: 3920, snap: true });
  assert.equal(due(stage), Infinity);

  stage = take(stage, banner("recordingSaving", { durationMs: 600_000 }), 9000);
  assert.equal(stage.turn!.entry, "badge");
  assert.equal(stage.badge.snap, true);
  stage = take(stage, banner("recordingSaved"), 9200);
  near(stage.turn!.steps[1].at, 9900);
  assert.deepEqual(events(stage), ["recordingSaving", "recordingSaved"]);
});

test("a recording stopped half way into the badge opens again", () => {
  let stage = record(take(EMPTY, banner("recordingStarted"), 0), true, 500);
  stage = take(stage, banner("recordingSaving", { durationMs: 600_000 }), 3700);
  assert.deepEqual(events(stage), ["recordingStarted", "recordingSaving"]);
  assert.equal(stage.turn!.fold, 3500);
  assert.equal(folding(stage.turn!), false);
});

test("without the badge a recording's banner just closes", () => {
  let stage = wantBadge(EMPTY, false, 0);
  stage = record(take(stage, banner("recordingStarted"), 0), true, 500);
  stage = settle(stage, 3600);
  assert.equal(stage.turn!.fold, null);
  stage = settle(stage, 5000);
  assert.equal(stage.badge.on, false);
});

test("the badge makes way for a banner and fades back in", () => {
  let stage = record(EMPTY, true, 0);
  assert.equal(stage.badge.on, true);
  stage = take(stage, saved, 1000);
  assert.deepEqual(stage.badge, { on: false, since: 1000, snap: false });
  stage = settle(settle(stage, 4500), 4920);
  assert.deepEqual(stage.badge, { on: true, since: 4920, snap: false });
});

test("the badge turns round where it is", () => {
  let stage = take(record(EMPTY, true, 0), saved, 1000);
  stage = settle(settle(stage, 4500), 4920);
  // The next banner comes while it is still fading in.
  stage = take(stage, saving, 4960);
  near(badgeSeen(stage.badge, 4960) * 100, 25);
  near(badgeSeen(stage.badge, 4980) * 100, 12.5);
  assert.equal(badgeSeen(stage.badge, 5000), 0);
  // Not all there yet, it does not open into a card either.
  const half = settle(settle(take(record(EMPTY, true, 0), saved, 1000), 4500), 4920);
  assert.equal(take(half, banner("recordingSaving"), 4960).turn!.entry, "fresh");
  assert.equal(take(half, banner("recordingSaving"), 5100).turn!.entry, "badge");
});

test("the badge waits a moment for the banner that opens out of it", () => {
  let stage = record(record(EMPTY, true, 0), false, 5000);
  assert.equal(settle(stage, 5400).badge.on, true);
  assert.equal(take(stage, banner("recordingSaving"), 5400).turn!.entry, "badge");
  stage = settle(stage, 5700);
  assert.equal(stage.badge.on, false);
});

test("a result that is not shown ends what waited for it", () => {
  let stage = take(EMPTY, saving, 0);
  stage = finish(stage, 4000);
  assert.equal(stage.turn!.gone, 4420);
  // Anything else is left alone.
  const other = take(EMPTY, saved, 0);
  assert.equal(finish(other, 1000).turn!.leave, 3500);
});

test("the shortest standing time and a taken-over card hurry the build-up only", () => {
  const brisk = take(EMPTY, banner("clipSaved", { brisk: true, durationMs: 2000 }), 0).turn!;
  // Readable at 0.7 s instead of 1.05.
  assert.ok(timeIn(brisk, 700) > 1.05);
  // What comes after the build-up runs at its own speed.
  near((timeIn(brisk, 3000) - timeIn(brisk, 2000)) * 1000, 1000);
  assert.equal(timeSince(brisk, 500, 400), -0.1);
  const swapped = take(take(EMPTY, saved, 0), banner("bufferOn"), 2000).turn!;
  assert.ok(timeIn(swapped, 2560) > 1.05);
});

test("with reduced motion nothing turns into anything", () => {
  let stage = take(EMPTY, saving, 0, true);
  stage = take(stage, saved, 3000, true);
  assert.deepEqual(events(stage), ["clipSaved"]);
  assert.equal(stage.turn!.start, 3000);
  stage = record(take(EMPTY, banner("recordingStarted"), 0, true), true, 0);
  stage = settle(stage, 3500);
  assert.equal(stage.turn!.fold, null);
  assert.equal(stage.turn!.gone, 3620);
});
