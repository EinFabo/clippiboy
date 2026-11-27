import { test } from "node:test";
import assert from "node:assert/strict";
import { effectiveRole, ownTrackLocked, startsAsVoice, withRole } from "./sourceRole.ts";
import type { AudioSource, SourceKind } from "./types.ts";

const device: SourceKind = { type: "outputDevice", deviceId: "d" };
const row = (change: Partial<AudioSource> = {}): AudioSource => ({
  id: "a",
  label: "a",
  kind: device,
  enabled: true,
  gainDb: 0,
  muted: false,
  solo: false,
  separateTrack: false,
  role: "none",
  ...change,
});

test("a device named for chat, voice or discord starts as voice chat", () => {
  for (const name of ["GoXLR Chat", "Chat (GoXLR)", "Sonar - Chat", "discord", "Voice", "Game-Chat"]) {
    assert.ok(startsAsVoice(name, device), name);
  }
});

test("only whole words count, and only on devices", () => {
  for (const name of ["Chatterbox", "Invoice", "Headphones", "Speakers (Realtek)"]) {
    assert.ok(!startsAsVoice(name, device), name);
  }
  assert.ok(!startsAsVoice("Chat", { type: "game" }));
  assert.ok(startsAsVoice("Chat", { type: "inputDevice", deviceId: "i" }));
});

test("a role turns the source's own track on, and picking it again clears it", () => {
  const voice = withRole(row(), "voice");
  assert.equal(voice.role, "voice");
  assert.equal(voice.separateTrack, true);
  const music = withRole(voice, "music");
  assert.equal(music.role, "music");
  const cleared = withRole(music, "music");
  assert.equal(cleared.role, "none");
  assert.equal(cleared.separateTrack, true, "the track stays as it is");
});

test("the Discord app counts as voice chat unless a role says otherwise", () => {
  const discord = row({ label: "Discord", kind: { type: "process", pid: 1, exe: "Discord.exe", mode: "include" } });
  assert.equal(effectiveRole(discord), "voice");
  assert.equal(effectiveRole({ ...discord, role: "music" }), "music");
  const renamed = { ...discord, label: "Friends" };
  assert.equal(effectiveRole(renamed), "voice", "the program, not the name");
  assert.equal(effectiveRole(row({ label: "My Discord mix" })), "voice", "the core also reads the name");
  assert.equal(effectiveRole(row()), "none");
  assert.equal(effectiveRole(row({ role: "music" })), "music");
});

test("a source with a role keeps its own track on; clearing the role unlocks it", () => {
  assert.equal(ownTrackLocked(row({ role: "voice", separateTrack: true })), true);
  assert.equal(ownTrackLocked(row({ role: "music", separateTrack: true })), true);
  assert.equal(ownTrackLocked(row({ separateTrack: true })), false);
  assert.equal(ownTrackLocked(row({ role: "none", separateTrack: false })), false);
  const cleared = withRole(row({ role: "voice", separateTrack: true }), "voice");
  assert.equal(ownTrackLocked(cleared), false);
});
