import { useEffect, useState } from "react";

/**
 * The time, renewed every `intervalMs` while `active` — for lines like
 * "42 min" or "Last seen 5 min ago", where half a minute is fine enough.
 */
export function useNow(intervalMs = 30_000, active = true): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    const timer = window.setInterval(() => setNow(Date.now()), intervalMs);
    return () => window.clearInterval(timer);
  }, [intervalMs, active]);
  return now;
}
