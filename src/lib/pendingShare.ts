/**
 * "Sign in to share as link" and "Sign in to post" in the share menu: the
 * click starts the sign-in and keeps the share; once signed in it goes on by
 * itself. Cancelled or failed, it is dropped — nothing goes anywhere without
 * that sign-in — and so is one whose sign-in comes much later.
 */

export type PendingKind = "link" | "post";

export interface PendingShare {
  kind: PendingKind;
  clipId: string;
  /** When the item was clicked, ms since the epoch. */
  at: number;
}

/** As long as a sign-in waits for Discord's answer (the server's state lives ten minutes). */
export const PENDING_SHARE_MS = 10 * 60_000;

/**
 * Whether a share has to wait for a sign-in. A share link goes up through the
 * friends server; a post to the connected channel goes with the webhook's own
 * token and needs none — only its fallback for a clip over 20 MB, a link,
 * does, and that says so itself (`webhook.rs`).
 */
export function needsSignIn(kind: PendingKind, signedIn: boolean): boolean {
  return kind === "link" && !signedIn;
}

export function signInShareLabel(kind: PendingKind): string {
  return kind === "link" ? "Sign in to share as link" : "Sign in to post";
}

/** What a change of the sign-in state does to the share that waits for it. */
export function pendingShareStep(
  pending: PendingShare | null,
  prev: { signedIn: boolean; signingIn: boolean },
  next: { signedIn: boolean; signingIn: boolean },
  now: number,
): "wait" | "run" | "drop" {
  if (!pending || now - pending.at > PENDING_SHARE_MS) return "drop";
  if (next.signedIn) return "run";
  if (prev.signingIn && !next.signingIn) return "drop";
  return "wait";
}
