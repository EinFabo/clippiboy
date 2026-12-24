import type { DiscordLimit } from "./types.ts";
import { planExport } from "./exportPlan.ts";

/** What Discord takes per file, by account (setting "Discord upload limit"). */
export const DISCORD_LIMITS: Record<DiscordLimit, { label: string; mb: number }> = {
  free: { label: "Free", mb: 20 },
  nitroBasic: { label: "Nitro Basic", mb: 50 },
  nitro: { label: "Nitro", mb: 500 },
};

/**
 * What a "Copy for Discord" aims at, in MB: 95 % of the limit, whole MB. An
 * encode lands near its target rather than on it, and a copy one byte over is
 * refused at the door. A config from before the setting counts as free.
 */
export function discordMb(limit: DiscordLimit | undefined): number {
  return Math.floor((DISCORD_LIMITS[limit ?? "free"] ?? DISCORD_LIMITS.free).mb * 0.95);
}

/**
 * Whether a clip cannot get under `mb` even at the export's floor — the core
 * then encodes it anyway, larger than asked, and Discord refuses the file. A
 * screenshot always fits (it is shrunk as a picture, not encoded).
 */
export function discordTooLong(
  clip: { durationMs: number; width: number; height: number; screenshot?: boolean },
  mb: number,
): boolean {
  if (clip.screenshot) return false;
  return planExport(clip, mb * 1024 * 1024).tooLong;
}
