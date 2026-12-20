// Seeking while the timeline is dragged: pure, so it can be tested.

/** What the seeker needs of a media element. */
export interface Seekable {
  currentTime: number;
  seeking: boolean;
}

/** A seek that takes longer than this no longer holds up the next one. */
const STUCK_MS = 400;

/**
 * Takes the video along with a dragging hand. Each place asked for replaces the
 * one still waiting, and the next seek starts only when the last picture is
 * there: assigned at every mouse move, seeks pile up and none is ever shown
 * until the hand rests. `followers` are the elements that seek after it.
 */
export function createSeeker(
  element: () => Seekable | null,
  followers: () => Array<Seekable | null>,
  schedule: (run: () => void) => void,
  now: () => number,
) {
  let wanted: number | null = null;
  let waiting = false;
  let since = 0;
  const busy = () =>
    now() - since < STUCK_MS && [element(), ...followers()].some((media) => media?.seeking);
  const pump = () => {
    waiting = false;
    if (wanted === null) return;
    if (busy()) {
      waiting = true;
      schedule(pump);
      return;
    }
    go(wanted);
  };
  const go = (seconds: number) => {
    wanted = null;
    const media = element();
    if (!media) return;
    since = now();
    media.currentTime = seconds;
  };
  return {
    /** On the way: as soon as the last one is through. */
    to(seconds: number) {
      wanted = seconds;
      if (!waiting) pump();
    },
    /** Let go: exactly here, now. */
    land: go,
  };
}
