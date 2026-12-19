/**
 * About how long a running recording can still go before the core stops it
 * for want of room (`guard_recording_room` in lib.rs).
 *
 * The core stops once the free room would no longer hold the finished file
 * plus 512 MB: stopping writes the file a second time next to the working
 * folder. The working files fill the same drive — with uncompressed sound for
 * every source, several times the finished file — so the gap closes by what
 * they take and by what saving needs, each second.
 *
 * `null` while the rate is not settled yet (the first half minute, or nothing
 * written) or the free room is unknown.
 */
export function recordingSecondsLeft(
  freeBytes: number | null,
  diskBytes: number,
  roomNeeded: number | null,
  recordingSeconds: number,
): number | null {
  if (freeBytes === null || freeBytes <= 0) return null;
  if (recordingSeconds < SETTLE_SECONDS || diskBytes <= 0 || roomNeeded === null) return null;
  const rate = (diskBytes + roomNeeded) / recordingSeconds;
  const gap = freeBytes - roomNeeded - SPARE_BYTES;
  return Math.max(0, gap / rate);
}

/** The first seconds write the header and a keyframe burst: no rate yet. */
const SETTLE_SECONDS = 30;
/** `RECORDING_SPARE_BYTES` in lib.rs. */
const SPARE_BYTES = 512 * 1024 * 1024;

/** "≈ 45 min left", "≈ 2 h 10 min left", "≈ 14 h left". Rounded down: it is
 *  better to stop a little early than be surprised. */
export function formatTimeLeft(seconds: number): string {
  const minutes = Math.floor(seconds / 60);
  if (minutes < 1) return "less than a minute left";
  if (minutes < 60) return `≈ ${minutes < 10 ? minutes : Math.floor(minutes / 5) * 5} min left`;
  const hours = Math.floor(minutes / 60);
  if (hours >= 10) return `≈ ${hours} h left`;
  const rest = Math.floor((minutes % 60) / 10) * 10;
  return rest ? `≈ ${hours} h ${rest} min left` : `≈ ${hours} h left`;
}
