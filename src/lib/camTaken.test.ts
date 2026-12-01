import { test } from "node:test";
import assert from "node:assert/strict";
import { camTakenHelp } from "./camTaken.ts";

const DISCORD = "Discord is using your camera. In Discord, pick ClippiBoy Camera — then both can use it.";

test("Discord holding the camera gets the way out, word for word", () => {
  assert.equal(camTakenHelp("Discord", { kind: "ready" }, true).line, DISCORD);
});

test("Discord's other builds count as Discord", () => {
  for (const by of ["DiscordPTB", "DiscordCanary", "discord"]) {
    assert.equal(camTakenHelp(by, { kind: "live" }, true).line, DISCORD, by);
  }
});

test("another app is named the same way", () => {
  assert.equal(
    camTakenHelp("Zoom", { kind: "ready" }, true).line,
    "Zoom is using your camera. In Zoom, pick ClippiBoy Camera — then both can use it.",
  );
});

test("an app nobody could name still gets the way out", () => {
  assert.equal(
    camTakenHelp(null, { kind: "ready" }, true).line,
    "Another app is using your camera. Pick ClippiBoy Camera there — then both can use it.",
  );
});

test("without ClippiBoy Camera installed, installing it comes first", () => {
  assert.equal(camTakenHelp("Discord", { kind: "notInstalled" }, false).setup, "install");
  // The switch can be on in the settings while the DLL is gone.
  assert.equal(camTakenHelp("Discord", { kind: "notInstalled" }, true).setup, "install");
});

test("installed but switched off, it is turned on first", () => {
  assert.equal(camTakenHelp("Discord", { kind: "off" }, false).setup, "turnOn");
  assert.equal(camTakenHelp("Discord", { kind: "ready" }, false).setup, "turnOn");
  assert.equal(camTakenHelp("Discord", { kind: "needsUpdate", installed: "1", bundled: "2" }, false).setup, "turnOn");
});

test("listed already, nothing to set up: Retry alone", () => {
  assert.equal(camTakenHelp("Discord", { kind: "ready" }, true).setup, null);
  assert.equal(camTakenHelp("Discord", { kind: "live" }, true).setup, null);
  assert.equal(camTakenHelp("Discord", { kind: "needsUpdate", installed: "1", bundled: "2" }, true).setup, null);
});

test("no word on the virtual camera yet: nothing offered", () => {
  assert.equal(camTakenHelp("Discord", null, false).setup, null);
});
