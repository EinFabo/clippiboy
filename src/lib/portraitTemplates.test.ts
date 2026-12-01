import { test } from "node:test";
import assert from "node:assert/strict";
import { portraitBoxes } from "./camGeometry.ts";
import {
  PORTRAIT_TEMPLATES,
  SHORTS_LIMIT_MS,
  applyTemplate,
  overShortsLimit,
  safeZoneRects,
  templateOf,
} from "./portraitTemplates.ts";
import type { PortraitLayout } from "./types.ts";

const game = { width: 1920, height: 1080 };
const cam = { width: 1280, height: 720 };
const start: PortraitLayout = { split: 0.35, gameX: 0.2, arrangement: "band", camX: 1, camY: 1, camSize: 0.3 };

test("the picker offers the three templates by name", () => {
  assert.deepEqual(
    PORTRAIT_TEMPLATES.map((t) => t.label),
    ["Camera top · game below", "Game full · camera in a corner", "Game only"],
  );
});

// The same vectors as composite.rs `each_arrangement_lays_the_frame_out`.
test("camera top is a 30 % band over a 70 % game, at any output size", () => {
  const layout = applyTemplate("camTop", { ...start, gameX: 0.5 });
  assert.equal(layout.arrangement, "band");
  assert.equal(layout.split, 0.3);
  const g = portraitBoxes(game, cam, layout, { width: 1080, height: 1920 });
  assert.deepEqual(g.camAt, { x: 0, y: 0, width: 1080, height: 576 });
  assert.deepEqual(g.gameScaled, { width: 2390, height: 1344 });
  assert.deepEqual([g.gameCrop.x, g.gameCrop.height, g.gameAt.y], [656, 1344, 576]);
  const small = portraitBoxes(game, cam, layout, { width: 720, height: 1280 });
  assert.equal(small.camAt?.height, 384);
  assert.deepEqual([small.gameScaled.width, small.gameScaled.height, small.gameCrop.x], [1592, 896, 436]);
});

test("game full keeps the whole game across the width with the camera in a corner", () => {
  const layout = applyTemplate("camCorner", start);
  assert.equal(layout.arrangement, "corner");
  const g = portraitBoxes(game, cam, layout, { width: 1080, height: 1920 });
  assert.deepEqual(g.camAt, { x: 48, y: 230, width: 548, height: 308 });
  assert.deepEqual(g.gameScaled, { width: 1080, height: 608 });
  assert.deepEqual(g.gameAt, { x: 0, y: 656 });
  const small = portraitBoxes(game, cam, layout, { width: 720, height: 1280 });
  assert.deepEqual(small.camAt, { x: 32, y: 154, width: 362, height: 204 });
  assert.deepEqual([small.gameScaled.height, small.gameAt.y], [406, 438]);
});

test("the corner camera clears the top safe zone", () => {
  const g = portraitBoxes(game, cam, applyTemplate("camCorner", start), { width: 1080, height: 1920 });
  const top = safeZoneRects({ width: 1080, height: 1920 }).find((r) => r.y === 0)!;
  assert.ok(g.camAt!.y >= top.height, `${g.camAt!.y} under ${top.height}`);
});

test("game only leaves the camera out", () => {
  const layout = applyTemplate("gameOnly", start);
  const g = portraitBoxes(game, cam, layout, { width: 1080, height: 1920 });
  assert.equal(g.camAt, null);
  assert.deepEqual(g, portraitBoxes(game, null, start, { width: 1080, height: 1920 }));
});

test("a template keeps where the game window was slid to", () => {
  assert.equal(applyTemplate("camTop", start).gameX, 0.2);
  assert.equal(applyTemplate("gameOnly", start).gameX, 0.2);
});

test("the picker marks the template the layout came from", () => {
  for (const { key } of PORTRAIT_TEMPLATES) assert.equal(templateOf(applyTemplate(key, start)), key);
  // Adjusted afterwards, it still shows where it came from.
  assert.equal(templateOf({ ...applyTemplate("camTop", start), split: 0.45 }), "camTop");
});

test("only a clip over three minutes is too long for Shorts", () => {
  assert.equal(SHORTS_LIMIT_MS, 180_000);
  assert.equal(overShortsLimit(179_999), false);
  assert.equal(overShortsLimit(180_000), false);
  assert.equal(overShortsLimit(180_001), true);
  assert.equal(overShortsLimit(600_000), true);
});

test("safe zones scale with the frame and stay inside it", () => {
  const big = safeZoneRects({ width: 1080, height: 1920 });
  const small = safeZoneRects({ width: 540, height: 960 });
  assert.equal(big.length, small.length);
  big.forEach((r, i) => {
    assert.ok(r.x >= 0 && r.y >= 0 && r.x + r.width <= 1080 && r.y + r.height <= 1920, JSON.stringify(r));
    assert.ok(Math.abs(small[i].height * 2 - r.height) <= 1 && Math.abs(small[i].width * 2 - r.width) <= 1);
  });
});
