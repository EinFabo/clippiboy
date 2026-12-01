// What the Camera tab says when another app holds the camera, and what it offers.
import type { VcamStatus } from "./types.ts";

export interface CamTakenHelp {
  line: string;
  /** Before Retry: ClippiBoy Camera has to be installed, or switched on, to be picked. */
  setup: "install" | "turnOn" | null;
}

/**
 * `by` is the holder's file name ("Discord", "DiscordPTB"), or null when
 * Windows did not say. ClippiBoy Camera is the way out: picked in that app,
 * ClippiBoy keeps the real camera and both have the picture.
 */
export function camTakenHelp(by: string | null, vcam: VcamStatus | null, vcamOn: boolean): CamTakenHelp {
  const app = by && /^discord/i.test(by) ? "Discord" : by;
  const line = app
    ? `${app} is using your camera. In ${app}, pick ClippiBoy Camera — then both can use it.`
    : "Another app is using your camera. Pick ClippiBoy Camera there — then both can use it.";
  const setup = !vcam ? null : vcam.kind === "notInstalled" ? "install" : vcamOn ? null : "turnOn";
  return { line, setup };
}
