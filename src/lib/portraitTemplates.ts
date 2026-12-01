// The 9:16 export's ready layouts, the areas TikTok and YouTube Shorts cover
// with their buttons, and the Shorts length limit. Pure, for the editor and
// the export dialog.
import type { PortraitArrangement, PortraitLayout } from "./types";

export type PortraitTemplate = "camTop" | "camCorner" | "gameOnly";

const ARRANGEMENT: Record<PortraitTemplate, PortraitArrangement> = {
  camTop: "band",
  camCorner: "corner",
  gameOnly: "gameOnly",
};

export const PORTRAIT_TEMPLATES: Array<{ key: PortraitTemplate; label: string; title: string }> = [
  { key: "camTop", label: "Camera top · game below", title: "The camera takes the top 30 %, the game the rest" },
  {
    key: "camCorner",
    label: "Game full · camera in a corner",
    title: "The whole game across the width, the camera in the top left corner",
  },
  { key: "gameOnly", label: "Game only", title: "The whole game across the width, no camera" },
];

/**
 * The layout a template stands for. Only what the template is about is set:
 * where the game window was slid to stays, and so does everything the user
 * can change afterwards in the preview.
 */
export function applyTemplate(key: PortraitTemplate, layout: PortraitLayout): PortraitLayout {
  switch (key) {
    case "camTop":
      return { ...layout, arrangement: "band", split: 0.3 };
    case "camCorner":
      // Top left, just under the area the apps cover at the top.
      return { ...layout, arrangement: "corner", camX: 0, camY: 0.12, camSize: 0.16 };
    case "gameOnly":
      return { ...layout, arrangement: "gameOnly" };
  }
}

/** The template a layout came from — adjusted afterwards, still that one. */
export function templateOf(layout: PortraitLayout): PortraitTemplate {
  const found = (Object.keys(ARRANGEMENT) as PortraitTemplate[]).find((key) => ARRANGEMENT[key] === layout.arrangement);
  return found ?? "camTop";
}

/** YouTube Shorts take up to three minutes. */
export const SHORTS_LIMIT_MS = 180_000;

export function overShortsLimit(durationMs: number): boolean {
  return durationMs > SHORTS_LIMIT_MS;
}

/**
 * What TikTok and YouTube Shorts lay over a 1080×1920 video, both at once:
 * the tabs and search on top, the caption, sound and channel line at the
 * bottom, and the like/comment/share column on the right from a little above
 * the middle down. A conservative common area — each app moves these by a few
 * pixels between versions and phones — not either app's published figures.
 */
const COVERED_1080 = { top: 220, bottom: 420, right: 160, rightFrom: 760 };

/** The covered areas for a frame of `out`, in its pixels. Preview only. */
export function safeZoneRects(out: { width: number; height: number }) {
  const sx = out.width / 1080;
  const sy = out.height / 1920;
  const { top, bottom, right, rightFrom } = COVERED_1080;
  const r = (x: number, y: number, width: number, height: number) => ({
    x: Math.round(x),
    y: Math.round(y),
    width: Math.round(width),
    height: Math.round(height),
  });
  return [
    r(0, 0, out.width, top * sy),
    r(0, out.height - bottom * sy, out.width, bottom * sy),
    r(out.width - right * sx, rightFrom * sy, right * sx, (1920 - rightFrom - bottom) * sy),
  ];
}
