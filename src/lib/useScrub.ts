import { useCallback, useRef, type RefObject } from "react";
import { createSeeker } from "./seeker";
import { seekTarget } from "./viewer";

/** Where a hand on the timeline is: pressed, moving, or let go. */
export type ScrubPhase = "press" | "move" | "end";

/**
 * The timeline under the hand, for both players. A press goes there at once; a
 * drag stops playback for as long as it lasts, draws the bar at the pointer and
 * takes the picture along; letting go plays on if it played.
 *
 * `held` is true meanwhile: what the element reports then is where it was, and
 * writing that into the bar would pull it away from the pointer.
 */
export function useScrub({
  video,
  followers,
  paint,
  settle,
}: {
  video: RefObject<HTMLVideoElement | null>;
  /** The elements that show the picture in the video's place. */
  followers?: () => Array<HTMLVideoElement | null>;
  /** Draws bar, knob and clock past React. */
  paint: (seconds: number, total: number) => void;
  /** The place React keeps, once the hand is off. */
  settle: (seconds: number) => void;
}) {
  const held = useRef(false);
  const resume = useRef(false);
  const latest = useRef({ followers, paint, settle });
  latest.current = { followers, paint, settle };
  const seeker = useRef<ReturnType<typeof createSeeker> | null>(null);

  const scrub = useCallback(
    (ratio: number, phase: ScrubPhase) => {
      const element = video.current;
      const at = element ? seekTarget(ratio * element.duration, element.duration) : null;
      if (!element || at === null || !Number.isFinite(at)) {
        held.current = false;
        return;
      }
      seeker.current ??= createSeeker(
        () => video.current,
        () => latest.current.followers?.() ?? [],
        (run) => requestAnimationFrame(run),
        () => performance.now(),
      );
      if (phase === "move" && !held.current) {
        held.current = true;
        resume.current = !element.paused;
        element.pause();
      }
      latest.current.paint(at, element.duration);
      if (phase === "move") {
        seeker.current.to(at);
        return;
      }
      seeker.current.land(at);
      if (phase === "press") {
        latest.current.settle(at);
        return;
      }
      const dragged = held.current;
      held.current = false;
      latest.current.settle(at);
      // At the very end there is nothing to play on: it would start over.
      if (dragged && resume.current && at < element.duration - 0.05) {
        void element.play().catch(() => undefined);
      }
      resume.current = false;
    },
    [video],
  );
  return { scrub, held };
}
