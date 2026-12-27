import { useEffect, useRef } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, inTauri } from "@/lib/ipc";
import type { EngineStatus, OverlayBanner, OverlayPlace } from "@/lib/types";
import { Show } from "./show";

/**
 * The banner shown over the game.
 *
 * The window itself is shown, positioned and hidden again by Rust; this only
 * passes on what the core says to `show.ts`, which draws it — not through
 * React, which would render on every frame. It is click-through, so there are
 * deliberately no buttons in it.
 */
export function Overlay() {
  const host = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const show = new Show(host.current!);
    if (!inTauri) return () => show.destroy();

    // See Toasts.tsx: without the cancelled flag the StrictMode double-mount
    // leaves one listener too many behind.
    let cancelled = false;
    const unlisten: (() => void)[] = [];
    const on = <T,>(event: string, take: (payload: T) => void) => {
      void listen<T>(event, ({ payload }) => take(payload)).then((stop) => {
        if (cancelled) stop();
        else unlisten.push(stop);
      });
    };

    on<OverlayBanner>("overlay-banner", (banner) => show.show(banner));
    // The result of what is under way will not be shown: its switch is off.
    on("overlay-end", () => show.end());
    // The recording badge follows the engine status, which the core emits once
    // a second anyway — no channel of its own for a number that is already
    // travelling.
    on<EngineStatus>("engine-status", ({ recording, recordingSeconds }) =>
      show.recording(recording ? recordingSeconds : null),
    );
    on<number>("recording-progress", (share) => show.written(share));
    // Corner and switch for the badge. Comes with every change to the settings
    // and with every recording that starts, so it is there before the badge is.
    let told = false;
    on<OverlayPlace>("overlay-place", ({ corner, recBadge }) => {
      told = true;
      show.place(corner, recBadge);
    });
    // This page may be new in the middle of a recording (a window that had to
    // be built again), and then nobody says it.
    void api
      .getConfig()
      .then(({ overlay }) => {
        if (!cancelled && !told) show.place(overlay.corner, overlay.recBadge);
      })
      .catch(() => {});

    return () => {
      cancelled = true;
      unlisten.forEach((stop) => stop());
      show.destroy();
    };
  }, []);

  return <div ref={host} className="cb-stage" />;
}
