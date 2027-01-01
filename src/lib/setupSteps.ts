/**
 * The steps of the setup and where in them one is.
 *
 * The current step is held by its name, not by its position: the list changes
 * while the setup is open — "heard" comes later, "screen" drops out or comes
 * back as soon as the screens are loaded or one is plugged in or out. By
 * position every later step slipped by one; "audio" became "hotkeys", and a
 * fresh install recorded without audio sources.
 */
export const STEPS = ["welcome", "heard", "screen", "audio", "hotkeys", "ready", "signin"] as const;
export type StepName = (typeof STEPS)[number];

export interface StepFacts {
  /** Ask "Where did you hear about ClippiBoy?". */
  askHeard: boolean;
  /** End with "Sign in with Discord". */
  askSignIn: boolean;
  /** Exactly one monitor listed — nothing to choose, so no screen step. */
  oneScreen: boolean;
}

/** The steps shown, in order. */
export function setupSteps({ askHeard, askSignIn, oneScreen }: StepFacts): StepName[] {
  return STEPS.filter(
    (s) => (s !== "heard" || askHeard) && (s !== "signin" || askSignIn) && (s !== "screen" || !oneScreen),
  );
}

/**
 * Where `name` stands in `steps`. A step left out since counts as the one now
 * in its place — the next one still shown, else the last.
 */
export function stepAt(steps: readonly StepName[], name: StepName): number {
  const at = steps.indexOf(name);
  if (at >= 0) return at;
  const order = STEPS.indexOf(name);
  const after = steps.findIndex((s) => STEPS.indexOf(s) > order);
  return after >= 0 ? after : steps.length - 1;
}

/** The step `delta` places from `name` (as `stepAt` places it), kept inside the list. */
export function stepBeside(steps: readonly StepName[], name: StepName, delta: number): StepName {
  const at = Math.min(Math.max(stepAt(steps, name) + delta, 0), steps.length - 1);
  return steps[at];
}
