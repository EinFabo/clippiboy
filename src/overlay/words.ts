/**
 * Making a banner's words fit. What is measured, and how, is the caller's
 * business: every function takes `width`, the width of a text in px.
 */

type Measure = (text: string) => number;

const SEGMENTS = new Intl.Segmenter("en", { granularity: "grapheme" });

/** What a reader takes for one letter — an emoji with its colour is one. */
export const letters = (text: string) => [...SEGMENTS.segment(text)].map((part) => part.segment);

/**
 * Whether the letters may come out one after the other. Longer lines move as
 * a whole, to keep the number of moving parts down; so do scripts whose
 * letters join up, which would fall apart, and emoji.
 */
export const oneByOne = (text: string) =>
  letters(text).length <= 26 &&
  /^[\p{Script=Latin}\p{Script=Greek}\p{Script=Cyrillic}\p{Script=Common}]*$/u.test(text) &&
  !/\p{Extended_Pictographic}/u.test(text);

/** The longest beginning of `text` that fits with an ellipsis. */
export function cut(text: string, room: number, width: Measure): string {
  if (width(text) <= room) return text;
  const all = letters(text);
  let [low, high] = [0, all.length - 1];
  while (low < high) {
    const middle = Math.ceil((low + high) / 2);
    if (width(`${all.slice(0, middle).join("").trimEnd()}…`) <= room) low = middle;
    else high = middle - 1;
  }
  // "Warfare III –…" would look torn.
  return `${all.slice(0, low).join("").replace(/[\s·:,–—-]+$/u, "")}…`;
}

/** Makes `text` fit by shortening `part` inside it — a long game or name — and
 *  leaves what is said about it alone. Without one the end goes. */
export function shorten(text: string, part: string | null, room: number, width: Measure): string {
  const at = part ? text.indexOf(part) : -1;
  if (width(text) <= room || !part || at < 0) return cut(text, room, width);
  const [before, after] = [text.slice(0, at), text.slice(at + part.length)];
  const all = letters(part);
  for (let keep = all.length - 1; keep >= 3; keep--) {
    const short = `${before}${all.slice(0, keep).join("").trimEnd()}…${after}`;
    if (width(short) <= room) return short;
  }
  return cut(text, room, width);
}

/** `text` over at most `max` lines, broken between words. */
export function wrap(text: string, max: number, room: number, width: Measure): string[] {
  const words = text.split(" ");
  const lines: string[] = [];
  let line = "";
  while (words.length > 0) {
    const next = line ? `${line} ${words[0]}` : words[0];
    if (width(next) <= room) {
      line = next;
      words.shift();
      continue;
    }
    if (lines.length === max - 1) return [...lines, cut([line, ...words].filter(Boolean).join(" "), room, width)];
    if (line) {
      lines.push(line);
      line = "";
    } else {
      // One word wider than the line: a path, say. Broken where it ends.
      const all = letters(words[0]);
      let keep = all.length;
      while (keep > 1 && width(all.slice(0, keep).join("")) > room) keep--;
      lines.push(all.slice(0, keep).join(""));
      words[0] = all.slice(keep).join("");
    }
  }
  return line ? [...lines, line] : lines;
}

/** The same for two lines, without a word or two left over in the second: then
 *  the first one ends earlier. */
export function pair(text: string, room: number, width: Measure): string[] {
  const rows = wrap(text, 2, room, width);
  if (rows.length < 2 || width(rows[1]) >= room / 3) return rows;
  const even = wrap(text, 3, 0.6 * width(text), width);
  return even.length === 2 ? even : rows;
}

/**
 * The second line of a friend's banner. How to answer is the last thing to go:
 * whom several clips are from is dropped first, then the reason is shortened.
 */
export function answerLine(text: string, hotkey: string | null, room: number, width: Measure): string {
  if (width(text) <= room) return text;
  const parts = text.split(" · ");
  const rest = parts.filter((part) => !part.startsWith("From "));
  const shorter = rest.length > 0 ? rest.join(" · ") : text;
  if (width(shorter) <= room) return shorter;
  const how = hotkey ? rest[rest.length - 1] : undefined;
  if (how?.includes(hotkey!) && rest.length > 1) {
    const tail = ` · ${how}`;
    return `${cut(rest.slice(0, -1).join(" · "), room - width(tail), width)}${tail}`;
  }
  return cut(shorter, room, width);
}

/** A line in pieces, the hotkey set off from the rest. */
export function pieces(text: string, hotkey: string | null): { text: string; strong: boolean }[] {
  // From the end: a reason before it could say the same letters.
  const at = hotkey ? text.lastIndexOf(hotkey) : -1;
  if (at < 0) return [{ text, strong: false }];
  return [
    { text: text.slice(0, at), strong: false },
    { text: hotkey!, strong: true },
    { text: text.slice(at + hotkey!.length), strong: false },
  ].filter((piece) => piece.text !== "");
}
