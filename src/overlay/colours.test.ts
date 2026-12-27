import { test } from "node:test";
import assert from "node:assert/strict";
import { isLight, lift, luminance, mixRgb, type Rgb } from "./colours.ts";

const violet: Rgb = [139, 92, 246];

test("a sign on a light accent is dark, on the violet it stays white", () => {
  assert.equal(isLight([248, 250, 252]), true);
  assert.equal(isLight([251, 191, 36]), true);
  assert.equal(isLight(violet), false);
  assert.equal(isLight([37, 99, 235]), false);
});

test("only an accent nobody would see on the disc is lifted", () => {
  assert.equal(lift(violet), 0);
  assert.equal(lift([0, 0, 255]), 0);
  const night: Rgb = [17, 24, 39];
  assert.ok(luminance(mixRgb(night, [255, 255, 255], lift(night))) > 0.1);
});
