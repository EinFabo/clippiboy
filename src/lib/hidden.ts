import { listen } from "@tauri-apps/api/event";
import { inTauri } from "./ipc";

// The core sends "main-hidden" when the main window goes to the tray — through
// the ✕, Alt+F4 or the taskbar, all three run through `hide_to_tray`. A clip
// that plays on then sounds out of nowhere.

let hidden = false;
const subscribers = new Set<() => void>();

/**
 * Nobody is looking at the window: endless animations rest (`motion.css`).
 * WebView2 does not stop them for a window in the tray — the live dot alone
 * went on drawing at the monitor's full rate, all through the game.
 */
function rest(resting: boolean) {
  document.documentElement.toggleAttribute("data-resting", resting);
}

if (inTauri) {
  void listen("main-hidden", () => {
    hidden = true;
    rest(true);
    // The extra tracks follow the video's pause (`useClipMix`).
    for (const video of document.querySelectorAll("video")) video.pause();
    for (const cb of subscribers) cb();
  });
  // The window comes back from the tray with focus.
  window.addEventListener("focus", () => {
    hidden = false;
    rest(false);
  });
  window.addEventListener("blur", () => rest(true));
  // Started into the tray there is no "blur" to wait for.
  rest(!document.hasFocus());
}

/** Whether the main window sits in the tray right now. */
export function isHidden(): boolean {
  return hidden;
}

/** Called each time the main window goes into the tray. */
export function onHidden(cb: () => void): () => void {
  subscribers.add(cb);
  return () => subscribers.delete(cb);
}
