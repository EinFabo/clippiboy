/**
 * The Mark Moment key does two things on one key: a tap marks a moment, a hold
 * saves the clip around the newest marker. Kept apart from the action so the
 * decision can be tested without the Stream Deck SDK.
 */

/** From how long a press counts as held. The clip fires right then, not on release. */
export const HOLD_MS = 500;

/** What letting go of the key does: a short press marks, after a hold the clip already went out. */
export function onRelease(held: boolean): "marker" | "nothing" {
	return held ? "nothing" : "marker";
}
