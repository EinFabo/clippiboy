import { useEffect, useState } from "react";
import { useFriends } from "./friends";
import { DOWN_AFTER_MS, downNow } from "./friendsOffline";

/** Since when the signed-in connection has been gone, ms; null while it stands. */
let lostSince: number | null = null;

function track(view: { signedIn: boolean; connected: boolean }): void {
  const lost = view.signedIn && !view.connected;
  if (!lost) lostSince = null;
  else if (lostSince === null) lostSince = Date.now();
}
track(useFriends.getState());
useFriends.subscribe(track);

/** Signed in, and the friends server out of reach for longer than a reconnect. */
export function useServerDown(): boolean {
  const lost = useFriends((s) => s.signedIn && !s.connected);
  const [, redraw] = useState(0);
  const down = lost && downNow(lostSince, Date.now());
  useEffect(() => {
    if (!lost || down || lostSince === null) return;
    const timer = window.setTimeout(() => redraw((n) => n + 1), Math.max(0, lostSince + DOWN_AFTER_MS - Date.now()));
    return () => window.clearTimeout(timer);
  }, [lost, down]);
  return down;
}
