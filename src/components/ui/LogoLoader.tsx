import { useEffect, useRef } from "react";
import { Mark } from "@/components/ui/Logo";
import { isHidden } from "@/lib/hidden";
import { Count, HOLD_MS, REST, SWING_MS, swingAt, turnAt, type Pose } from "@/lib/logoMotion";
import { prefersReducedMotion } from "@/lib/motion";

/** `failed` goes back to the logo without filling the rim. */
export type LoaderState = "run" | "done" | "failed";

/**
 * ClippiBoy's logo at work — the one mark for everything that takes a moment.
 *
 * The C turns while the work runs and the rim of the logo counts as soon as
 * there is a number. When `state` leaves `run` the C swings into its place and
 * `onEnd` is called; the element itself stays until the caller takes it away.
 *
 * Drawn by hand rather than by keyframes: the way home starts from wherever the
 * C happens to be. Only attributes inside the SVG change, never the layout.
 */
export function LogoLoader({
  className,
  progress = null,
  state = "run",
  quiet = false,
  onEnd,
}: {
  className?: string;
  /** 0 to 1, or `null` while there is nothing to count. */
  progress?: number | null;
  state?: LoaderState;
  /** Work nobody waits for: it rests while another program has the focus. */
  quiet?: boolean;
  onEnd?: () => void;
}) {
  const turn = useRef<SVGGElement>(null);
  const c = useRef<SVGPathElement>(null);
  const play = useRef<SVGPathElement>(null);
  const count = useRef<SVGCircleElement>(null);
  const share = useRef<Count | null>(null);
  share.current ??= new Count();
  const pose = useRef<Pose>(REST);
  const began = useRef<number | null>(null);
  const ended = useRef(onEnd);
  ended.current = onEnd;

  useEffect(() => {
    share.current!.report(progress, performance.now());
  }, [progress]);

  useEffect(() => {
    const still = prefersReducedMotion();
    const start = performance.now();
    began.current ??= start;
    const from = pose.current;
    const home = state === "done" ? share.current!.home(start) : 0;

    const draw = (now: number) => {
      const next = still
        ? REST
        : state === "run"
          ? turnAt(now - began.current!)
          : swingAt(from, now - start);
      pose.current = next;
      turn.current?.setAttribute("transform", `rotate(${next.deg.toFixed(2)} 128 128)`);
      c.current?.setAttribute("stroke-dasharray", `${(next.length * 100).toFixed(2)} 300`);
      // Shortens towards its middle, from both ends.
      c.current?.setAttribute("stroke-dashoffset", (-50 * (1 - next.length)).toFixed(2));
      play.current?.setAttribute(
        "transform",
        `translate(122 128) scale(${next.play.toFixed(3)}) translate(-122 -128)`,
      );
      const shown = share.current!.at(now);
      if (count.current) {
        // A dash of nothing would still leave the dot of its round ends.
        count.current.style.visibility = shown ? "visible" : "hidden";
        count.current.setAttribute("stroke-dasharray", `${((shown ?? 0) * 100).toFixed(2)} 300`);
      }
    };

    let frame = 0;
    // WebView2 goes on drawing for a window in the tray, next to the game.
    const resting = () => isHidden() || (quiet && !document.hasFocus());
    const tick = (now: number) => {
      draw(now);
      frame = resting() ? 0 : requestAnimationFrame(tick);
    };
    const wake = () => {
      if (frame === 0) frame = requestAnimationFrame(tick);
    };
    window.addEventListener("focus", wake);
    tick(start);

    // By the clock and not by the last frame: a hidden window draws none, and
    // whoever waits for the end has to hear of it all the same.
    const timer =
      state === "run"
        ? undefined
        : window.setTimeout(
            () => ended.current?.(),
            Math.max(home, still ? 0 : SWING_MS) + (state === "done" ? HOLD_MS : 0),
          );
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener("focus", wake);
      clearTimeout(timer);
    };
  }, [state, quiet]);

  return <Mark className={className} parts={{ turn, c, play, count }} />;
}
