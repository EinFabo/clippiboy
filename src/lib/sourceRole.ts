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
