import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import { inTauri } from "./ipc";
import type { EngineStatus } from "./types";
import { hidesNames } from "./streamerText";

/**
 * Whether streamer mode is in effect right now (`streamer.rs`). The core says
 * so in `streamer-mode` the moment it changes and in every `engine-status`;
 * every window — the console too — mirrors it here to hide names, avatars,
 * friend codes and links while it is on. `revealed`: the main window shows
 * names and pictures for a moment after its eye (Friends page, send picker).
 */
export const useStreamer = create<{ active: boolean; revealed: boolean }>(() => ({ active: false, revealed: false }));

/** Whether friends' names and pictures are hidden right now. */
export function useNamesHidden(): boolean {
  return useStreamer(hidesNames);
}

/** The same, outside React — for toasts. */
export function namesHidden(): boolean {
  return hidesNames(useStreamer.getState());
}

let revealTimer: number | undefined;

/** Shows names and pictures for `ms`, or hides them again at once while they show. */
export function toggleRevealNames(ms = 5000) {
  window.clearTimeout(revealTimer);
  const revealed = !useStreamer.getState().revealed;
  useStreamer.setState({ revealed });
  if (revealed) revealTimer = window.setTimeout(() => useStreamer.setState({ revealed: false }), ms);
}

function take(active: boolean) {
  if (useStreamer.getState().active !== active) useStreamer.setState({ active });
}

if (inTauri) {
  void listen<boolean>("streamer-mode", (event) => take(event.payload));
  void listen<EngineStatus>("engine-status", (event) => take(!!event.payload.streamer));
  void invoke<EngineStatus>("engine_status")
    .then((status) => take(!!status.streamer))
    .catch(() => {});
}

export { HIDDEN_NAME, nameInLine, sentence, shownCode, shownName } from "./streamerText";
