import { test } from "node:test";
import assert from "node:assert/strict";
import { setupSteps, stepAt, stepBeside, type StepFacts } from "./setupSteps.ts";

const facts = (over: Partial<StepFacts> = {}): StepFacts => ({
  askHeard: false,
  askSignIn: false,
  oneScreen: false,
  ...over,
});

test("the screen step only shows with more or fewer than one monitor", () => {
  assert.deepEqual(setupSteps(facts()), ["welcome", "screen", "audio", "hotkeys", "ready"]);
  assert.deepEqual(setupSteps(facts({ oneScreen: true })), ["welcome", "audio", "hotkeys", "ready"]);
  assert.deepEqual(setupSteps(facts({ askHeard: true, askSignIn: true })), [
    "welcome",
    "heard",
    "screen",
    "audio",
    "hotkeys",
    "ready",
    "signin",
  ]);
});

test("the screen step vanishing under the audio step keeps the audio step on screen", () => {
  const before = setupSteps(facts());
  const after = setupSteps(facts({ oneScreen: true }));
  // Held by position (the old bug), "hotkeys" would stand there now.
  const index = before.indexOf("audio");
  assert.equal(after[index], "hotkeys");
  // Held by name it stays "audio".
  assert.equal(after[stepAt(after, "audio")], "audio");
  assert.equal(stepBeside(after, "audio", 1), "hotkeys");
  assert.equal(stepBeside(after, "audio", -1), "welcome");
});

test("the screen step coming back does not push the user back a step", () => {
  const after = setupSteps(facts());
  assert.equal(after[stepAt(after, "hotkeys")], "hotkeys");
});

test("the heard step slotting in keeps the step on screen", () => {
  const after = setupSteps(facts({ askHeard: true }));
  assert.equal(after[stepAt(after, "screen")], "screen");
  assert.equal(stepBeside(after, "welcome", 1), "heard");
});

test("a step left out while on it counts as the one in its place", () => {
  const steps = setupSteps(facts({ oneScreen: true }));
  assert.equal(steps[stepAt(steps, "screen")], "audio");
  // Next from there leaves the audio step that was shown, Back goes before it.
  assert.equal(stepBeside(steps, "screen", 1), "hotkeys");
  assert.equal(stepBeside(steps, "screen", -1), "welcome");
  // Sign-in gone with nothing behind it: the last step stays.
  assert.equal(steps[stepAt(steps, "signin")], "ready");
});

test("moving stays inside the list", () => {
  const steps = setupSteps(facts());
  assert.equal(stepBeside(steps, "welcome", -1), "welcome");
  assert.equal(stepBeside(steps, "ready", 1), "ready");
});
