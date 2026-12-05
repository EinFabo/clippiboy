import assert from "node:assert/strict";
import { test } from "node:test";

import { HOLD_MS, onRelease } from "./hold.ts";

test("a hold starts at half a second", () => assert.equal(HOLD_MS, 500));
test("a short press sets a marker", () => assert.equal(onRelease(false), "marker"));
test("release after a hold sets no marker", () => assert.equal(onRelease(true), "nothing"));
