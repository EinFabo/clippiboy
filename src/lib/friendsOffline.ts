import type { LinkReason } from "./linkReason";

/**
 * Signed in, but the friends server can't be reached: nobody's presence is
 * known then, so the pickers and the console's friends panel say that
 * instead of "nobody online", and what needs the server — a new share link —
 * is off with that reason in its hover text.
 */

/** What the picker and the console's panel say on top. */
export const OFFLINE_LINE = "Offline — can't reach the friends server";

/** Why a link can't be had meanwhile, as `linkReason` words its reasons. */
export const OFFLINE_REASON = "can't reach the friends server";

/** What a friends list shows: sign-in, offline, the invite card, or the list. */
export type FriendsReach = "signedOut" | "offline" | "noFriends" | "list";

/**
 * `down` is the connection gone for longer than a reconnect takes. Offline
 * comes before "No friends yet": that card's invite link needs the server too.
 */
export function friendsReach(state: { signedIn: boolean; down: boolean; friends: number }): FriendsReach {
  if (!state.signedIn) return "signedOut";
  if (state.down) return "offline";
  return state.friends === 0 ? "noFriends" : "list";
}

/** How long the connection has to be gone before it counts: a reconnect takes a moment. */
export const DOWN_AFTER_MS = 4000;

/**
 * Gone since `lostSince` (ms, null while connected): down once that has held
 * for {@link DOWN_AFTER_MS}. Counted from the loss, not from when a panel
 * opened — a console opened later says it at once.
 */
export function downNow(lostSince: number | null, now: number): boolean {
  return lostSince !== null && now - lostSince >= DOWN_AFTER_MS;
}

/** A link action with the server gone: off, saying why — unless a live link is only copied. */
export function offlineLink(link: LinkReason, down: boolean): LinkReason {
  if (!down || link.live) return link;
  return { live: null, reason: OFFLINE_REASON, enabled: false };
}
