import type { Clip } from "./types";

export function formatDuration(ms: number): string {
  const total = Math.round(ms / 1000);
  const h = Math.floor(total / 3600);
  const m = Math.floor(total / 60) % 60;
  const s = total % 60;
  // Recordings run past the hour; a clip never does.
  if (h > 0) return `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
  return `${Math.floor(total / 60)}:${String(s).padStart(2, "0")}`;
}

/** A playhead or a length in seconds: "0:59", "72:34" is "1:12:34". Floored,
 *  never below zero, "0:00" before the video knows its length (NaN). */
export function clock(seconds: number): string {
  if (!Number.isFinite(seconds)) return "0:00";
  const total = Math.max(0, Math.floor(seconds));
  const h = Math.floor(total / 3600);
  const m = Math.floor(total / 60) % 60;
  const s = String(total % 60).padStart(2, "0");
  if (h > 0) return `${h}:${String(m).padStart(2, "0")}:${s}`;
  return `${Math.floor(total / 60)}:${s}`;
}

export function formatSize(bytes: number): string {
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(1)} GB`;
  return `${Math.round(bytes / 1024 ** 2)} MB`;
}

/** "November 20, 2026". Built once: `toLocaleDateString` with options builds a
 *  new formatter on every call, and the gallery calls it for every tile. */
const DAY = new Intl.DateTimeFormat("en-US", { day: "numeric", month: "long", year: "numeric" });

export function formatAgo(ts: number, now = Date.now()): string {
  const min = Math.round((now - ts) / 60000);
  if (min < 1) return "just now";
  if (min < 60) return `${min}m ago`;
  const h = Math.round(min / 60);
  if (h < 24) return `${h}h ago`;
  return DAY.format(ts);
}

export function formatBufferSeconds(s: number): string {
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  const rest = s % 60;
  return rest ? `${m} min ${rest} s` : `${m} min`;
}

/** The file name without its folder — Windows and Unix paths. */
export function fileName(path: string): string {
  return path.split(/[\\/]/).pop() ?? path;
}

/** What the clip is called everywhere: its given name, otherwise the file. */
export function clipName(clip: Clip): string {
  return clip.title ?? fileName(clip.path);
}
