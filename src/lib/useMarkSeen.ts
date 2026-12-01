import { useEffect } from "react";
import { api, inTauri } from "./ipc";
import type { Clip } from "./types";

/** Tells the core these clips were opened: they leave the Inbox. Every
 *  window hears of it through `clips-changed`. */
export function markSeen(ids: string[]): Promise<void> {
  if (!inTauri || ids.length === 0) return Promise.resolve();
  return api.markSeen(ids);
}

/** A clip on screen in a player or viewer counts as opened — wherever that is. */
export function useMarkSeen(clip: Pick<Clip, "id" | "unseen"> | null | undefined): void {
  const id = clip?.unseen ? clip.id : null;
  useEffect(() => {
    if (id) void markSeen([id]).catch(() => {});
  }, [id]);
}
