import { startSignIn, useFriends } from "./friends";
import { pendingShareStep, type PendingKind, type PendingShare } from "./pendingShare";

/**
 * The share a "Sign in to …" item keeps while the browser is open
 * (`pendingShare.ts`). One at a time: a second click replaces the first.
 */
let pending: (PendingShare & { go: () => void }) | null = null;

/** Starts the sign-in; `go` runs once it is through, and never if it is not. */
export function shareAfterSignIn(kind: PendingKind, clipId: string, go: () => void): void {
  pending = { kind, clipId, at: Date.now(), go };
  if (!useFriends.getState().signingIn) startSignIn();
}

useFriends.subscribe((next, prev) => {
  if (!pending) return;
  const step = pendingShareStep(pending, prev, next, Date.now());
  if (step === "wait") return;
  const { go } = pending;
  pending = null;
  if (step === "run") go();
});
