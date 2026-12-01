import type { Clip, FriendUser, ShareCard } from "./types.ts";

/**
 * Friends from a cold start, apart from the screen: when the invite card
 * stands in for an empty friends list, the message it copies for Discord, the
 * group link's line, and the Overview's once-only "Show it to your friends"
 * card after the first clip saved without friends.
 */

/** Signed in, the lists fetched, and nobody in them. */
export function showsColdStart(view: { signedIn: boolean; loaded: boolean; lists: { friends: FriendUser[] } }): boolean {
  return view.signedIn && view.loaded && view.lists.friends.length === 0;
}

/** What "Copy message" puts on the clipboard, ready to paste into Discord. */
export function inviteMessage(link: string): string {
  return `I clip my games with ClippiBoy — add me and we can send each other clips straight to the PC: ${link}`;
}

/** "4 in · 6 days left", "25 in · 5 h left". */
export function groupLine(group: { members: number; expiresAt: number }, now: number): string {
  const left = Math.max(0, group.expiresAt - now);
  const hours = Math.max(1, Math.ceil(left / 3_600_000));
  const days = Math.ceil(left / 86_400_000);
  const time = hours < 24 ? `${hours} h` : days === 1 ? "1 day" : `${days} days`;
  return `${group.members} in · ${time} left`;
}

export interface ShareCardInput {
  card: ShareCard;
  clips: Clip[];
  /** The library's ids at the last look, or null on the first: what is new. */
  before: ReadonlySet<string> | null;
  signedIn: boolean;
  /** The friends lists have been fetched: before that, no friends means nothing. */
  loaded: boolean;
  friends: number;
}

export interface ShareCardStep {
  /** The clip the card shows, or null. */
  show: Clip | null;
  /** A clip just saved that the card is now for — to be written down. */
  claim: string | null;
  /** The card is over for good — to be written down. */
  finish: boolean;
}

/** A clip one saved oneself — not a still, a recording or one a friend sent. */
function ownClip(clip: Clip): boolean {
  return !clip.screenshot && !clip.recording && clip.unseen !== true && !clip.tags.some((t) => t.toLowerCase().startsWith("from "));
}

/**
 * The Overview's card, once: the first clip saved while signed in with no
 * friends is claimed, the card shows while that clip is the newest item, and
 * it is over once it was used or closed, another item came, the clip went, or
 * a friend came. Signed out it only hides.
 */
export function shareCard(input: ShareCardInput): ShareCardStep {
  const { card, clips, before, signedIn, loaded, friends } = input;
  const nothing: ShareCardStep = { show: null, claim: null, finish: false };
  if (card.done) return nothing;
  if (card.clip === null) {
    if (!before || !signedIn || !loaded || friends > 0) return nothing;
    const fresh = clips
      .filter((clip) => !before.has(clip.id) && ownClip(clip))
      .sort((a, b) => b.createdAt - a.createdAt)[0];
    return fresh ? { ...nothing, claim: fresh.id } : nothing;
  }
  const mine = clips.find((clip) => clip.id === card.clip);
  const newer = mine ? clips.some((clip) => clip.id !== mine.id && clip.createdAt > mine.createdAt) : false;
  if (!mine || newer || (loaded && friends > 0)) return { ...nothing, finish: true };
  if (!signedIn) return nothing;
  return { ...nothing, show: mine };
}
