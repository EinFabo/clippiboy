import { mix } from "./curves.ts";

/** A box with round corners, in px of the 416 × 128 window. */
export interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
  r: number;
}

/** The window, as `overlay.rs` makes it. */
export const WINDOW = { w: 416, h: 128 };
/** The big card. */
export const CARD: Box = { x: 12, y: 16, w: 392, h: 96, r: 20 };
/** Where every sign of the big card sits, and the coin under it. */
export const COIN = { x: 60, y: 64, d: 76 };
/** The logo's 250 units across the coin: its C is an arc of radius 64, 28 thick. */
const UNIT = COIN.d / 250;
export const C = { r: 64 * UNIT, w: 28 * UNIT };

export type Corner = "topLeft" | "topRight" | "bottomLeft" | "bottomRight";

/** The half card lies along the edge its corner is on. */
export function halfCard(corner: Corner): Box {
  return { x: 12, y: corner.startsWith("top") ? 12 : 52, w: 392, h: 64, r: 16 };
}

export const mixBox = (a: Box, b: Box, k: number): Box => ({
  x: mix(a.x, b.x, k),
  y: mix(a.y, b.y, k),
  w: mix(a.w, b.w, k),
  h: mix(a.h, b.h, k),
  r: mix(a.r, b.r, k),
});

export const circleBox = (x: number, y: number, r: number): Box => ({
  x: x - r,
  y: y - r,
  w: 2 * r,
  h: 2 * r,
  r,
});

/** The middle of a line that runs along the inside of the edge. */
export const inset = (box: Box, by = 0.75): Box => ({
  x: box.x + by,
  y: box.y + by,
  w: box.w - 2 * by,
  h: box.h - 2 * by,
  r: box.r - by,
});

/** The straight runs and corners of a box, in the order the light takes: from
 *  the middle of the right side against the clock. */
function runs({ w, h, r }: Box): number[] {
  const corner = (Math.PI * r) / 2;
  return [h / 2 - r, corner, w - 2 * r, corner, h - 2 * r, corner, w - 2 * r, corner, h / 2 - r];
}

export const around = (box: Box) => runs(box).reduce((sum, run) => sum + run, 0);

/** The point `u` (0 to 1) of the way around the box. */
export function onBox(box: Box): (u: number) => [number, number] {
  const lengths = runs(box);
  const total = lengths.reduce((sum, run) => sum + run, 0);
  const { x, y, w, h, r } = box;
  const right = x + w;
  const bottom = y + h;
  return (u) => {
    let d = (((u % 1) + 1) % 1) * total;
    let i = 0;
    while (i < 8 && d > lengths[i]) d -= lengths[i++];
    const corner = (cx: number, cy: number, from: number): [number, number] => {
      const angle = from - d / r;
      return [cx + r * Math.cos(angle), cy + r * Math.sin(angle)];
    };
    switch (i) {
      case 0:
        return [right, y + h / 2 - d];
      case 1:
        return corner(right - r, y + r, 0);
      case 2:
        return [right - r - d, y];
      case 3:
        return corner(x + r, y + r, -Math.PI / 2);
      case 4:
        return [x, y + r + d];
      case 5:
        return corner(x + r, bottom - r, Math.PI);
      case 6:
        return [x + r + d, bottom];
      case 7:
        return corner(right - r, bottom - r, Math.PI / 2);
      default:
        return [right, bottom - r - d];
    }
  };
}

export const rad = (deg: number) => (deg * Math.PI) / 180;

/** `deg` of the way around a circle, 0 being the right, clockwise. */
export const onCircle = (x: number, y: number, r: number, deg: number): [number, number] => [
  x + r * Math.cos(rad(deg)),
  y + r * Math.sin(rad(deg)),
];

/** Where everything on the REC badge sits, for a corner and the widths of its
 *  words: the recording's card folds up into exactly this. */
export interface BadgeLayout {
  box: Box;
  /** The middle of the dot. */
  dot: { x: number; y: number; d: number };
  /** Left edges. */
  rec: number;
  clock: number;
  middle: number;
}

export function badgeLayout(corner: Corner, recWidth: number, clockWidth: number): BadgeLayout {
  const [pad, dot, gap] = [12, 10, 8];
  const w = Math.ceil(pad + dot + gap + recWidth + gap + clockWidth + pad);
  const x = corner.endsWith("Left") ? 12 : WINDOW.w - 12 - w;
  const y = corner.startsWith("top") ? 12 : WINDOW.h - 12 - 32;
  // From the right, like the clock on the card.
  const clock = x + w - pad - clockWidth;
  const rec = clock - gap - recWidth;
  return {
    box: { x, y, w, h: 32, r: 12 },
    dot: { x: rec - gap - dot / 2, y: y + 16, d: dot },
    rec,
    clock,
    middle: y + 16,
  };
}
