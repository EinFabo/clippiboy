import { useEngine } from "@/store";
import { useFriends } from "./friends";
import { shareCard } from "./coldStart";
import type { ShareCard } from "./types";

/**
 * Follows the library and the friends lists for the Overview's once-only
 * share card (`shareCard` in coldStart.ts) and writes down what it decides —
 * from the main window, which runs all along, so a clip saved in game is
 * claimed while the Overview is not even open.
 */
let before: Set<string> | null = null;

export function shareCardState(): ShareCard {
  return useEngine.getState().config.friends.shareCard ?? { clip: null, done: false };
}

/** Writes the card's state; the rest of the friends settings as they are now. */
export function writeShareCard(card: ShareCard): void {
  const { config, patchConfig } = useEngine.getState();
  void patchConfig({ friends: { ...config.friends, shareCard: card } }).catch(() => {});
}

function look(): void {
  const { ready, clips } = useEngine.getState();
  if (!ready) return;
  const friends = useFriends.getState();
  const card = shareCardState();
  const step = shareCard({
    card,
    clips,
    before,
    signedIn: friends.signedIn,
    loaded: friends.loaded,
    friends: friends.lists.friends.length,
  });
  before = new Set(clips.map((clip) => clip.id));
  if (step.claim) writeShareCard({ clip: step.claim, done: false });
  else if (step.finish) writeShareCard({ ...card, done: true });
}

useEngine.subscribe((next, prev) => {
  if (next.ready !== prev.ready || next.clips !== prev.clips) look();
});
useFriends.subscribe((next, prev) => {
  if (next.lists !== prev.lists || next.signedIn !== prev.signedIn || next.loaded !== prev.loaded) look();
});
