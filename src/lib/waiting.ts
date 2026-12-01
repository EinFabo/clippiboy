import type { Waiting } from "./types.ts";

/**
 * Clips waiting in the outbox (`outbox.rs`) for a friend who is offline or
 * busy: they leave this PC by themselves once that friend can take them.
 */

/** What still waits for a friend — the clip being offered right now has its
 *  own line, as any send. */
export function waitingFor(waiting: Waiting[], friendId: string): Waiting[] {
  return waiting.filter((w) => w.friendId === friendId && !w.delivering);
}

/** Everything still waiting, for anyone. */
export function waitingTotal(waiting: Waiting[]): number {
  return waiting.filter((w) => !w.delivering).length;
}

/** "1 clip waiting", "2 clips waiting". */
export function waitingLine(count: number): string {
  return count === 1 ? "1 clip waiting" : `${count} clips waiting`;
}

/** The short word on it: the clip goes from here, not from a server. */
export const FROM_THIS_PC = "from this PC";

/** The rest of it, on hover. */
export function fromThisPc(name: string): string {
  return `ClippiBoy sends it from this PC once ${name} is online — keep it running until then.`;
}

/** "45 s left" for the last minute; before that "9 min left" — an offer from
 *  the outbox stays open ten minutes. */
export function answerLeftText(seconds: number): string {
  return seconds > 60 ? `${Math.ceil(seconds / 60)} min left` : `${seconds} s left`;
}

/** What queueing `count` clips for a friend says — none added means they
 *  were waiting already. */
export function queuedNote(name: string, count: number): string {
  if (count === 0) return `Already waiting for ${name}`;
  return count === 1 ? `Goes to ${name} once they're online` : `${count} clips go to ${name} once they're online`;
}
