import type { AudioSource, SourceKind, SourceRole } from "./types.ts";

/**
 * A device source whose name says it carries friends' voices — "GoXLR Chat",
 * "Sonar Chat", "Discord Voice" — starts as voice chat. Whole words only, so
 * "Chatterbox" does not count. Applications and the game are left to the
 * Discord rule in the core.
 */
export function startsAsVoice(label: string, kind: SourceKind): boolean {
  if (kind.type !== "inputDevice" && kind.type !== "outputDevice") return false;
  return /(^|[^\p{L}\p{N}])(chat|voice|discord)([^\p{L}\p{N}]|$)/iu.test(label);
}

/**
 * The source with `role`, picked again to clear it. A role needs a track of
 * its own: only a separate track can be left out of a copy.
 */
export function withRole(source: AudioSource, role: SourceRole): AudioSource {
  if (source.role === role) return { ...source, role: "none" };
  return { ...source, role, separateTrack: true };
}

/**
 * What the core takes the source for: its own role, else voice chat for the
 * Discord app (by program or by name, as `is_discord` reads it).
 */
export function effectiveRole(source: AudioSource): SourceRole {
  if (source.role !== "none") return source.role;
  const kind = source.kind;
  const app =
    kind.type === "process" && kind.mode === "include" && !!kind.exe && /^discord/i.test(kind.exe);
  return app || /discord/i.test(source.label) ? "voice" : "none";
}

/**
 * A role lives on the source's own track: in the main mix the sound could not
 * be left out of a public copy. So once the track is on it cannot be turned
 * off while a role is set (the Discord app counts); a source from an older
 * config with a role and no track can still switch it on.
 */
export function ownTrackLocked(source: AudioSource): boolean {
  return source.separateTrack && effectiveRole(source) !== "none";
}

/** Hover text for the Own track switch while it is locked. */
export function ownTrackLockedReason(source: AudioSource): string {
  return effectiveRole(source) === "music"
    ? "Music needs its own track to stay out of public shares"
    : "Voice chat needs its own track to stay out of public shares";
}
