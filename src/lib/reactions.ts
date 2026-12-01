import { invoke } from "@tauri-apps/api/core";
import type { Clip, Reaction } from "./types";

/**
 * Reactions to clips between friends (`reactions.rs`): whoever got a clip
 * answers it with one of five emoji — no text, so no chat — and the sender
 * sees them on the clip's tile.
 */

/** The five, in the order they stand. */
export const REACTIONS = ["👍", "😂", "🔥", "😮", "💀"] as const;

export const reactionsApi = {
  /** Reacts to a clip from a friend; `null` takes the reaction back. */
  react: (clipId: string, emoji: string | null) => invoke<void>("share_react", { clipId, emoji }),
};

/** Came from a friend with the offer the sender knows it by — from 1.1 on. */
export function canReact(clip: Pick<Clip, "received">): boolean {
  return !!clip.received;
}

/** One reaction per clip: the chosen one again takes it back. */
export function nextReaction(current: string | null, picked: string): string | null {
  return current === picked ? null : picked;
}

const oldestFirst = (reactions: Reaction[]) => [...reactions].sort((a, b) => a.at - b.at);

/** On the sender's tile: the emoji, in the order they came. */
export function reactionsBadge(reactions: Reaction[]): string {
  return oldestFirst(reactions)
    .map((r) => r.emoji)
    .join("");
}

/** Its hover text: "Marvin reacted 😂 · Luca reacted 🔥" — no names in streamer mode. */
export function reactionsTitle(reactions: Reaction[], streamer = false): string {
  if (streamer) return `${reactions.length} ${reactions.length === 1 ? "reaction" : "reactions"}`;
  return oldestFirst(reactions)
    .map((r) => `${r.name} reacted ${r.emoji}`)
    .join(" · ");
}
