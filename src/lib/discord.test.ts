import { test } from "node:test";
import assert from "node:assert/strict";
import { discordMb, discordTooLong } from "./discord.ts";
import { planExport } from "./exportPlan.ts";

test("a Discord copy aims at 95 % of the account's limit", () => {
  assert.equal(discordMb("free"), 19);
  assert.equal(discordMb("nitroBasic"), 47);
  assert.equal(discordMb("nitro"), 475);
});

test("a config from before the setting counts as a free account", () => {
  assert.equal(discordMb(undefined), 19);
});

const HD = { width: 1920, height: 1080 };

test("a long clip is too long for a free account, a short one is not", () => {
  assert.equal(discordTooLong({ ...HD, durationMs: 10 * 60_000 }, 19), true);
  assert.equal(discordTooLong({ ...HD, durationMs: 30_000 }, 19), false);
});

test("a screenshot is never too long", () => {
  assert.equal(discordTooLong({ ...HD, durationMs: 0, screenshot: true }, 19), false);
});

test("the console and the clip menu ask the same plan", () => {
  for (const minutes of [0.5, 1, 2, 4, 6, 8, 10, 30]) {
    const clip = { ...HD, durationMs: minutes * 60_000 };
    for (const mb of [19, 47, 475]) {
      assert.equal(discordTooLong(clip, mb), planExport(clip, mb * 1024 * 1024).tooLong);
    }
  }
});
