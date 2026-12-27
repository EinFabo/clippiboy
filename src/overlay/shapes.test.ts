import { test } from "node:test";
import assert from "node:assert/strict";
import { BUILD_S, inside, outside, pull, smooth } from "./curves.ts";
import { CARD, around, badgeLayout, circleBox, halfCard, onBox } from "./shapes.ts";

const near = (a: number, b: number, by = 0.01) => assert.ok(Math.abs(a - b) < by, `${a} is not ${b}`);

test("the curves begin at 0 and end at 1", () => {
  for (const curve of [pull, smooth]) {
    near(curve(0), 0);
    near(curve(1), 1);
  }
  let before = 0;
  for (let k = 0; k <= 1; k += 0.01) {
    assert.ok(pull(k) >= before);
    before = pull(k);
  }
});

test("a hurried build-up joins the normal time without a jump", () => {
  for (const pace of [0.525, 0.65, 1]) {
    near(inside(BUILD_S * pace, pace), BUILD_S);
    for (const t of [-0.2, 0, 0.6, 1.1, 1.6, 5]) near(inside(outside(t, pace), pace), t);
  }
});

test("the way around a box has no gaps and ends where it began", () => {
  for (const box of [CARD, halfCard("topLeft"), circleBox(60, 64, 19.5)]) {
    const at = onBox(box);
    const step = around(box) / 400;
    for (let i = 0; i < 400; i++) {
      const [a, b] = [at(i / 400), at((i + 1) / 400)];
      assert.ok(Math.hypot(a[0] - b[0], a[1] - b[1]) < step * 1.01);
    }
  }
  // From the right against the clock: up first.
  assert.deepEqual(onBox(CARD)(0), [404, 64]);
  assert.ok(onBox(CARD)(0.02)[1] < 64);
});

test("the badge stands in its corner with room for its words", () => {
  const words = [28, 26] as const;
  const right = badgeLayout("topRight", ...words);
  assert.equal(right.box.x + right.box.w, 404);
  assert.equal(right.box.y, 12);
  const left = badgeLayout("bottomLeft", ...words);
  assert.equal(left.box.x, 12);
  assert.equal(left.box.y + left.box.h, 116);
  for (const { box, dot, rec, clock } of [left, right]) {
    assert.ok(dot.x - dot.d / 2 >= box.x + 12);
    assert.ok(dot.x < rec && rec + 28 < clock);
    assert.ok(clock + 26 <= box.x + box.w - 12 + 0.001);
  }
});
