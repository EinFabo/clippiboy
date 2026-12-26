import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { useEngine } from "@/store";
import { api, inTauri } from "@/lib/ipc";
import { BusyCover } from "@/components/ui/BusyVeil";

/** A device list Windows never answers must not keep anyone out of the app. */
const LONGEST_MS = 5000;

/** Trying the intro with `CLIPPIBOY_INTRO=slow`: how long the cover stays
    after the window came up, as if the app were still loading. */
const SLOW_HOLD_MS = 2500;

/**
 * The logo while the window reads its settings, clips and devices — until then
 * the pages below show defaults that are not the user's.
 *
 * Below the title bar, so the window can be moved and closed meanwhile, and
 * below the toasts, which say what could not be read.
 *
 * The intro on the first start of a version (src/intro) asks whether it is
 * still up: if so, it ends on this logo, in the same place.
 */
export function StartCover() {
  const ready = useEngine((s) => s.ready);
  const [late, setLate] = useState(false);
  const [held, setHeld] = useState(false);
  useEffect(() => {
    const timer = window.setTimeout(() => setLate(true), LONGEST_MS);
    return () => clearTimeout(timer);
  }, []);

  useEffect(() => {
    if (inTauri && (ready || late)) void api.introMainReady().catch(() => {});
  }, [ready, late]);

  useEffect(() => {
    if (!inTauri) return;
    let gone = false;
    let off: (() => void) | undefined;
    void api
      .introStatus()
      .then((status) => {
        if (status.slow && !gone) setHeld(true);
      })
      .catch(() => {});
    void listen("intro-finished", () => {
      window.setTimeout(() => setHeld(false), SLOW_HOLD_MS);
    }).then((unlisten) => (gone ? unlisten() : (off = unlisten)));
    return () => {
      gone = true;
      off?.();
    };
  }, []);

  return (
    <BusyCover
      busy={held || (!ready && !late)}
      label="Starting"
      className="fixed inset-0 z-[60] bg-base"
    />
  );
}
