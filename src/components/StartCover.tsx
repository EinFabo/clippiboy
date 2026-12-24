import { useEffect, useState } from "react";
import { useEngine } from "@/store";
import { BusyCover } from "@/components/ui/BusyVeil";

/** A device list Windows never answers must not keep anyone out of the app. */
const LONGEST_MS = 5000;

/**
 * The logo while the window reads its settings, clips and devices — until then
 * the pages below show defaults that are not the user's.
 *
 * Below the title bar, so the window can be moved and closed meanwhile, and
 * below the toasts, which say what could not be read.
 */
export function StartCover() {
  const ready = useEngine((s) => s.ready);
  const [late, setLate] = useState(false);
  useEffect(() => {
    const timer = window.setTimeout(() => setLate(true), LONGEST_MS);
    return () => clearTimeout(timer);
  }, []);
  return <BusyCover busy={!ready && !late} label="Starting" className="fixed inset-0 z-[60] bg-base" />;
}
