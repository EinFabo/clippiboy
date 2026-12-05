/**
 * The Mark Moment key does two things on one key: a tap marks a moment, a hold
 * saves the clip around the newest marker. Kept apart from the action so the
 * decision can be tested without the Stream Deck SDK.
 */

/** From how long a press counts as held. The clip fires right then, not on release. */
export const HOLD_MS = 500;

/**
 * What letting go of the key does, by whether its hold timer was still
 * running: then it was a short press and marks. Otherwise the hold already
 * sent the clip — or the key never went down here at all, as when a key in
 * the same spot on another page switched pages and its release lands on this
 * one — and nothing happens.
 */
export function onRelease(pending: boolean): "marker" | "nothing" {
	return pending ? "marker" : "nothing";
}
