import { useEffect, useState } from "react";
import { cn } from "@/lib/cn";
import { useFriends } from "@/lib/friends";
import { inTauri } from "@/lib/ipc";
import { REACTIONS, canReact, nextReaction, reactionsApi, reactionsBadge, reactionsTitle } from "@/lib/reactions";
import { useStreamer } from "@/lib/streamer";
import { toast } from "@/lib/toastBus";
import type { Clip } from "@/lib/types";
import { Pill } from "@/components/ui/Card";

/** Sends the reaction to a clip from a friend; the library follows through `clips-changed`. */
export function react(clip: Clip, picked: string): void {
  if (!inTauri) return;
  const next = nextReaction(clip.received?.reaction ?? null, picked);
  void reactionsApi.react(clip.id, next).catch((err) => toast("error", String(err)));
}

/**
 * The five on a clip from a friend: one chosen at a time, the chosen one
 * again takes it back. Shown at once — the library catches up a moment later.
 */
export function ReactionBar({ clip, className }: { clip: Clip; className?: string }) {
  const stored = clip.received?.reaction ?? null;
  const [chosen, setChosen] = useState<string | null>(stored);
  useEffect(() => setChosen(stored), [stored]);
  if (!canReact(clip)) return null;
  return (
    <span
      role="group"
      aria-label="React"
      className={cn("inline-flex shrink-0 items-center gap-0.5 rounded-pill bg-elevated p-0.5", className)}
    >
      {REACTIONS.map((emoji) => {
        const on = chosen === emoji;
        return (
          <button
            key={emoji}
            aria-pressed={on}
            title={on ? "Take back" : `React with ${emoji}`}
            onClick={(event) => {
              event.stopPropagation();
              setChosen(nextReaction(chosen, emoji));
              react(clip, emoji);
            }}
            className={cn(
              "grid h-7 w-7 place-items-center rounded-pill text-[15px] leading-none transition",
              on ? "bg-accent/30 shadow-[inset_0_0_0_1px_var(--color-accent)]" : "opacity-70 hover:bg-hover hover:opacity-100",
            )}
          >
            {emoji}
          </button>
        );
      })}
    </span>
  );
}

/** Friends' reactions on one's own clip: the emoji, and who on hover. */
export function ReactionsPill({ clip, className }: { clip: Clip; className?: string }) {
  const streamer = useStreamer((s) => s.active);
  const friends = useFriends((s) => s.lists.friends);
  // The name on the list now, before the one kept when it came.
  const reactions = (clip.reactions ?? []).map((r) => ({
    ...r,
    name: friends.find((f) => f.id === r.friendId)?.displayName ?? r.name,
  }));
  if (reactions.length === 0) return null;
  return (
    <Pill className={cn("px-2.5 tracking-[0.12em]", className)} title={reactionsTitle(reactions, streamer)}>
      {reactionsBadge(reactions)}
    </Pill>
  );
}
