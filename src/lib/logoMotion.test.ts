import { test } from "node:test";
import assert from "node:assert/strict";
import { Count, REST, SWING_MS, TURN_MS, swingAt, turnAt } from "./logoMotion.ts";

const near = (a: number, b: number) => assert.ok(Math.abs(a - b) < 0.01, `${a} is not ${b}`);

test("a turn starts and ends on the logo itself", () => {
  assert.deepEqual(turnAt(0), REST);
  assert.deepEqual(turnAt(TURN_MS), REST);
  const last = turnAt(TURN_MS - 1);
  near(last.deg, 360);
  near(last.length, 1);
});

test("halfway round the C is at its shortest and still there", () => {
  const half = turnAt(TURN_MS / 2);
  near(half.deg, 180);
  near(half.length, 0.28);
  near(half.play, 0.9);
});

test("the way home starts where the C is and ends on the logo", () => {
  for (const ms of [30, 400, 800, 1200, 1580]) {
    const from = turnAt(ms);
    const start = swingAt(from, 0);
    near(start.deg, from.deg);
    near(start.length, from.length);
    near(start.play, from.play);
    assert.deepEqual(swingAt(from, SWING_MS), REST);
    assert.deepEqual(swingAt(from, SWING_MS * 5), REST);
  }
});

test("the way home goes on forwards, not back through the turn", () => {
  const from = turnAt(TURN_MS / 2);
  assert.ok(swingAt(from, SWING_MS / 4).deg > from.deg);
});

test("nothing is counted before the first number", () => {
  const count = new Count();
  assert.equal(count.at(0), null);
  count.report(null, 10);
  count.report(0, 10);
  assert.equal(count.at(20), null);
});

test("between two numbers the count moves, and it never runs backwards", () => {
  const count = new Count();
  count.report(0.5, 1000);
  near(count.at(1000)!, 0);
  near(count.at(1310)!, 0.25);
  near(count.at(9000)!, 0.5);
  count.report(0.3, 9000);
  near(count.at(9900)!, 0.5);
});

test("a later number carries on from what is shown", () => {
  const count = new Count();
  count.report(0.5, 0);
  count.report(0.9, 310);
  near(count.at(310)!, 0.25);
  near(count.at(930)!, 0.9);
});

test("the end carries the count home, also when nothing was ever reported", () => {
  const silent = new Count();
  near(silent.at(silent.home(0))!, 1);
  const almost = new Count();
  almost.report(0.99, 0);
  const ms = almost.home(5000);
  assert.ok(ms < 200);
  near(almost.at(5000 + ms)!, 1);
});

test("a share past the end stays at the end", () => {
  const count = new Count();
  count.report(1.4, 0);
  near(count.at(5000)!, 1);
});
