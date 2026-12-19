import { test } from "node:test";
import assert from "node:assert/strict";
import { followingDefault, NO_PICKS, QUICK_PICKS, quickAdds, quickOffer, setupPicks, skipAddsSources, type QuickFacts } from "./quickSetup.ts";
import type { AudioDevice, AudioSource, SourceKind } from "./types.ts";

const dev = (id: string, kind: "output" | "input", isDefault = true): AudioDevice => ({
  id,
  name: `Name ${id}`,
  kind,
  isDefault,
});
const src = (kind: SourceKind): AudioSource => ({
  id: "s",
  label: "s",
  kind,
  enabled: true,
  gainDb: 0,
  muted: false,
  solo: false,
  separateTrack: true,
  role: "none",
});
const discord = { pid: 7, name: "Discord", exe: "Discord.exe" };
const facts = (over: Partial<QuickFacts> = {}): QuickFacts => ({
  devices: [dev("spk", "output"), dev("other", "output", false), dev("mic", "input")],
  sources: [],
  processes: [],
  appCapture: true,
  ...over,
});

test("a fresh install follows the Windows default output and microphone", () => {
  assert.deepEqual(quickAdds(facts(), QUICK_PICKS), [
    { label: "PC audio", kind: { type: "outputDevice", deviceId: "" } },
    { label: "Microphone", kind: { type: "inputDevice", deviceId: "" } },
  ]);
});

test("a source that follows the default counts as the default device added", () => {
  const sources = [src({ type: "outputDevice", deviceId: "" })];
  assert.equal(quickOffer(facts({ sources })).output?.added, true);
});

test("a switch turned off is left out", () => {
  const adds = quickAdds(facts(), { ...QUICK_PICKS, input: false });
  assert.deepEqual(adds.map((a) => a.kind.type), ["outputDevice"]);
  assert.deepEqual(quickAdds(facts(), { output: false, input: false, discord: false }), []);
});

test("what the list holds already is not added a second time", () => {
  const sources = [src({ type: "outputDevice", deviceId: "spk" })];
  const offer = quickOffer(facts({ sources }));
  assert.equal(offer.output?.added, true);
  assert.equal(offer.input?.added, false);
  assert.deepEqual(quickAdds(facts({ sources }), QUICK_PICKS).map((a) => a.kind.type), ["inputDevice"]);
});

test("a running Discord comes along on its own track, only with per-app capture", () => {
  const adds = quickAdds(facts({ processes: [discord] }), QUICK_PICKS);
  assert.deepEqual(adds[2], {
    label: "Discord",
    kind: { type: "process", pid: 7, exe: "Discord.exe", mode: "include" },
  });
  assert.equal(quickAdds(facts({ processes: [discord], appCapture: false }), QUICK_PICKS).length, 2);
  // Not answered yet counts as possible, as the row shows it.
  assert.equal(quickAdds(facts({ processes: [discord], appCapture: null }), QUICK_PICKS).length, 3);
});

test("Discord on a track already shows as added, running or not", () => {
  const sources = [src({ type: "process", pid: 1, exe: "discord.exe", mode: "include" })];
  assert.deepEqual(quickOffer(facts({ sources })).discord, { process: undefined, added: true });
  assert.equal(quickAdds(facts({ sources, processes: [discord] }), QUICK_PICKS).length, 2);
});

test("without default devices there is nothing to offer", () => {
  const none = facts({ devices: [dev("x", "output", false)] });
  assert.deepEqual(quickOffer(none), {});
  assert.deepEqual(quickAdds(none, QUICK_PICKS), []);
});

test("Skip setup fills an empty list only while the audio step is unanswered", () => {
  assert.equal(skipAddsSources(false, []), true);
  assert.equal(skipAddsSources(true, []), false);
  assert.equal(skipAddsSources(false, [src({ type: "inputDevice", deviceId: "mic" })]), false);
});

test("the setup's switches start on for an empty list and off over sources set up", () => {
  assert.deepEqual(setupPicks([]), QUICK_PICKS);
  const sources = [src({ type: "outputDevice", deviceId: "spk" })];
  assert.deepEqual(setupPicks(sources), NO_PICKS);
  // Run again with Discord running and not on a track: Next adds nothing unasked.
  assert.deepEqual(quickAdds(facts({ sources, processes: [discord] }), setupPicks(sources)), []);
  // A switch turned on there is still added.
  assert.deepEqual(
    quickAdds(facts({ sources, processes: [discord] }), { ...setupPicks(sources), discord: true }).map((a) => a.label),
    ["Discord"],
  );
});

test("a pinned source following Windows loses the device's name, not its own", () => {
  const devices = [dev("spk", "output", false), dev("phones", "output")];
  const pinned = {
    ...src({ type: "outputDevice", deviceId: "spk" }),
    label: "Name spk",
    deviceName: "Name spk",
  };
  const follower = followingDefault(pinned, [pinned], devices)!;
  assert.equal(follower.label, "PC audio");
  assert.ok("deviceName" in follower && follower.deviceName === undefined, "the write has to carry it");
  assert.deepEqual(follower.kind, { type: "outputDevice", deviceId: "" });
  assert.equal(followingDefault({ ...pinned, label: "Game sound" }, [pinned], devices)!.label, "Game sound");
});

test("no second source on the device that is the default", () => {
  const devices = [dev("spk", "output", false), dev("phones", "output")];
  const pinned = src({ type: "outputDevice", deviceId: "spk" });
  const other = (deviceId: string) => ({ ...src({ type: "outputDevice", deviceId }), id: "o" });
  assert.equal(followingDefault(pinned, [pinned, other("phones")], devices), null);
  assert.equal(followingDefault(pinned, [pinned, other("")], devices), null);
  assert.notEqual(followingDefault(pinned, [pinned, other("third")], devices), null);
  assert.equal(followingDefault(src({ type: "outputDevice", deviceId: "" }), [], devices), null);
});
