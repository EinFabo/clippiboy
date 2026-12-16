/**
 * The lines of an update's release notes that say what changed.
 *
 * The notes are the release body: the version's section of CHANGELOG.md,
 * followed by text for the GitHub page (where the installer is, what the
 * Stream Deck file is). Only the `- ` lines are changes; the rest is left to
 * the page. Notes from before the changelog have no such lines, and then the
 * notice shows nothing extra.
 */
export function whatsNew(notes: string | null | undefined): string[] {
  if (!notes) return [];
  return notes
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => /^[-*] /.test(line))
    .map((line) => line.slice(2).trim())
    .filter((line) => line.length > 0);
}
