import { formatSize } from "./format.ts";
import type { LowSpace } from "./types.ts";

/** The drive a folder is on, as the core's messages name it: `D:`, or
 *  `\\server\share` for a network folder (`room::drive_label`). */
export function driveLabel(dir: string): string {
  if (dir.startsWith("\\\\")) {
    const [server, share] = dir.slice(2).split("\\").filter(Boolean);
    if (server && share) return `\\\\${server}\\${share}`;
  }
  if (/^[a-z]:/i.test(dir)) return `${dir[0]!.toUpperCase()}:`;
  return dir;
}

/** The notice card for a clip drive below its line: once per drop (the core
 *  counts them), until "Later" puts that drop away. `empty` is the button that
 *  empties Recently deleted, when it holds anything. */
export function spaceCard(
  low: LowSpace | null,
  trashBytes: number,
  dismissedDrop: number | null,
  drive: string,
): { title: string; detail: string; empty: string | null } | null {
  if (!low || low.drop === dismissedDrop) return null;
  return {
    title: "Clip drive almost full",
    detail: `${formatSize(low.freeBytes)} left on ${drive}`,
    empty: trashBytes > 0 ? `Empty Recently deleted (${formatSize(trashBytes)})` : null,
  };
}
