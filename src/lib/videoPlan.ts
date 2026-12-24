import { formatBufferSeconds } from "./format.ts";
import type { CamResolution } from "./types.ts";

/** The buffer lengths offered as steps, in seconds. Anything else is "Custom". */
export const BUFFER_PRESETS = [30, 60, 120, 300] as const;

/** The step a buffer length sits on, or `null` when it is none of them. */
export function bufferPreset(seconds: number): number | null {
  return BUFFER_PRESETS.find((p) => p === seconds) ?? null;
}

/** "30 s", "1 min", "2 min", "5 min" — short enough for a segment. */
export function bufferPresetLabel(seconds: number): string {
  return seconds < 60 ? `${seconds} s` : `${seconds / 60} min`;
}

/**
 * What the packet ring is allowed to hold, in megabytes.
 *
 * Mirrors `config::effective_memory_bytes`: `0` derives it from bitrate and
 * buffer length with half again on top for the peaks a variable bitrate makes.
 */
export function memoryBudgetMb(
  rec: { bitrateKbps: number },
  buffer: { seconds: number; memoryMb: number },
): number {
  if (buffer.memoryMb > 0) return buffer.memoryMb;
  return Math.max(64, memoryNeededMb(rec.bitrateKbps, buffer.seconds));
}

const MIB = 1024 * 1024;

/** What a buffer of this length takes at this bitrate, peaks included — as
 *  the core counts it: kbit/s × 1000 / 8 bytes, at least one second, in MiB. */
export function memoryNeededMb(bitrateKbps: number, seconds: number): number {
  return Math.round(exactMemoryMb(bitrateKbps, seconds));
}

function exactMemoryMb(bitrateKbps: number, seconds: number): number {
  return (((bitrateKbps * 1000) / 8) * Math.max(1, seconds) * 1.5) / MIB;
}

/**
 * The cam ring's memory, in MB, on top of the game's. Mirrors
 * `config::cam_ring_seconds`, `cam_bitrate_kbps` and
 * `effective_cam_memory_bytes`: the buffer plus a keyframe interval plus 12 s,
 * 3 or 6 Mbit/s, half again on top, at least 16 MiB.
 */
export function camMemoryMb(bufferSeconds: number, keyframeSeconds: number, resolution: CamResolution): number {
  const seconds = bufferSeconds + keyframeSeconds + 12;
  const kbps = resolution === "p1080" ? 6000 : 3000;
  return Math.round(Math.max(((kbps * 1000) / 8) * seconds * 1.5, 16 * MIB) / MIB);
}

/**
 * How long a saved clip is. Mirrors `config::effective_clip_seconds`: `0` means
 * the whole buffer, and nothing can be longer than what is buffered.
 */
export function clipLength(buffer: { seconds: number; clipSeconds: number }): number {
  if (buffer.clipSeconds === 0) return buffer.seconds;
  return Math.min(buffer.clipSeconds, buffer.seconds);
}

/**
 * What the finished file costs. The picture is copied straight out of the
 * buffer, so its bitrate is exactly the recording bitrate — the only thing on
 * top is the one AAC track carrying the mix.
 */
export function clipMegabytes(bitrateKbps: number, seconds: number): number {
  return Math.round(((bitrateKbps + 192) / 8 / 1024) * seconds);
}

/** "about N MB per minute" — the same maths as a clip, for 60 s. */
export function megabytesPerMinute(bitrateKbps: number): number {
  return clipMegabytes(bitrateKbps, 60);
}

/** The memory limit's header line: reassurance, or how short the buffer falls. */
export function memoryLimitSummary(
  limitMb: number,
  bitrateKbps: number,
  seconds: number,
): { text: string; warn: boolean } {
  // Exact, not rounded: 429 MB is short of the 429.15 MiB the core reserves
  // and holds a second less than the full buffer.
  const needed = exactMemoryMb(bitrateKbps, seconds);
  if (limitMb >= Math.ceil(needed)) {
    return { text: `${limitMb} MB · enough for the full ${formatBufferSeconds(seconds)}`, warn: false };
  }
  // Seconds the limit holds at this bitrate, rounded down to whole seconds.
  const holds = Math.max(1, Math.floor((seconds * limitMb) / needed));
  return { text: `${limitMb} MB · only about ${formatBufferSeconds(holds)} at this quality`, warn: true };
}

/** The quality steps offered, and what to call them. */
export const QUALITY_STEPS: Array<{ value: number; label: string }> = [
  { value: 55, label: "Smallest" },
  { value: 62, label: "Small" },
  { value: 70, label: "Balanced" },
  { value: 78, label: "High" },
  { value: 85, label: "Highest" },
];

/** The step the stored quality is closest to. */
export function nearestStep(quality: number) {
  return QUALITY_STEPS.reduce((best, step) =>
    Math.abs(step.value - quality) < Math.abs(best.value - quality) ? step : best,
  );
}

/** What the Video page calls the encoder in use: the chosen one's name, or x264 when it is not available. */
export function encoderShown(
  encoders: Array<{ id: string; name: string; available: boolean }>,
  id: string,
): string {
  const chosen = encoders.find((e) => e.id === id);
  if (chosen && !chosen.available) return encoders.find((e) => e.id === "x264")?.name ?? "x264";
  return chosen?.name ?? id;
}
