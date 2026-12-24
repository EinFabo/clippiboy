/** What stands for a friend's name while streamer mode is on. */
export const HIDDEN_NAME = "A friend";

/** A friend's name, or {@link HIDDEN_NAME} in streamer mode. */
export function shownName(name: string, streamer: boolean): string {
  return streamer ? HIDDEN_NAME : name;
}

/** One's friend code as the screen shows it: `XXXX-XXXX`, or nothing of it in
 *  streamer mode — copying still hands out the real one. */
export function shownCode(formatted: string, streamer: boolean): string {
  return streamer ? "Code hidden" : formatted;
}

/** Whether friends' names and pictures are hidden: streamer mode is on and
 *  they are not shown for a moment. */
export function hidesNames(state: { active: boolean; revealed: boolean }): boolean {
  return state.active && !state.revealed;
}

/** A friend's name inside a line — "a friend" while names are hidden; pass
 *  the line through {@link sentence} when it may start with it. */
export function nameInLine(name: string, hidden: boolean): string {
  return hidden ? "a friend" : name;
}

/** The line with its first letter up. */
export function sentence(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}
