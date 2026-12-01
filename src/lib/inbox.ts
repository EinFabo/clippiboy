import type { Clip } from "./types.ts";

/**
 * The Inbox on the Friends page: clips friends sent that were not opened yet
 * (`unseen`, kept in the library), and what the nav badge counts with them.
 */

/** The clips not opened yet, newest first. */
export function unseenClips(clips: Clip[]): Clip[] {
  return clips.filter((clip) => clip.unseen === true).sort((a, b) => b.createdAt - a.createdAt);
}

/** Who sent a clip, from the tag it came with ("from Luca"). */
export function sender(clip: Pick<Clip, "tags">): string | null {
  const tag = clip.tags.find((t) => t.slice(0, 5).toLowerCase() === "from ");
  return tag ? tag.slice(5) : null;
}

/** The number on Friends in the nav: requests and offers to answer, and new clips. */
export function badgeCount(requests: number, offers: number, unseen: number): number {
  return requests + offers + unseen;
}

/** The badge's hover text. */
export function badgeTitle(answer: number, unseen: number): string {
  const parts: string[] = [];
  if (answer > 0) parts.push(`${answer} waiting for your answer`);
  if (unseen > 0) parts.push(newClipsLine(unseen));
  return parts.join(" · ");
}

/** "1 new clip", "3 new clips". */
export function newClipsLine(count: number): string {
  return count === 1 ? "1 new clip" : `${count} new clips`;
}
