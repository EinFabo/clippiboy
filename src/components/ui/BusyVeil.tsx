import {
  forwardRef,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { freezeFrame, type FrozenCam } from "@/lib/dom";
import { cn } from "@/lib/cn";
import { LogoLoader } from "@/components/ui/LogoLoader";

/**
 * Where the app shows [LogoLoader] while something takes its time: over the
 * player's frozen picture during a save ([SaveVeil]), in the export dialog
 * ([BusyRing]) and over any surface that has to wait ([BusyCover]).
 *
 * All of them end the same way — the logo comes to rest first, then it leaves.
 */

/** Has to match the length of `cb-busy-out` in styles/motion.css. */
const LEAVE_MS = 240;

/** `run` works, `end` lets the logo come to rest, `leave` fades. */
type Phase = "off" | "run" | "end" | "wait" | "leave";

/** Zero is what a run starts at, not something it has reported. */
const counted = (progress: number | null) => (progress !== null && progress > 0 ? progress : null);

/* -------------------------------------------------------------------------
   The player
   ------------------------------------------------------------------------- */

export interface SaveVeilHandle {
  /**
   * Take the picture. Has to be called *before* the video lets go of the file —
   * an element whose `src` is already gone has nothing left to draw.
   */
  freeze: (video: HTMLVideoElement | null, cam?: FrozenCam | null) => void;
  /** Is the still over the picture? Then whatever plays below is not seen yet. */
  covers: () => boolean;
}

interface SaveVeilProps {
  /** Is a file being written right now? */
  writing: boolean;
  /** The run that just ended did not get through. */
  failed: boolean;
  /** Written, but the fresh picture is still loading. */
  holding: boolean;
  progress: number | null;
  /** One word for screen readers. The sentence belongs to the editor pane. */
  label: string;
  /** Has the picture below something to show? Asked until it says yes, briefly. */
  ready: () => boolean;
  /** The still begins to leave: from here on the picture below is seen. */
  onReveal: () => void;
}

/** A picture that never comes must not keep the still standing. */
const READY_MS = 1500;

export const SaveVeil = forwardRef<SaveVeilHandle, SaveVeilProps>(function SaveVeil(
  { writing, failed, holding, progress, label, ready, onReveal },
  ref,
) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const up = useRef(false);
  const [phase, setPhase] = useState<Phase>("off");
  /** A save right after another starts with a fresh logo and an empty rim. */
  const [run, setRun] = useState(0);
  const calls = useRef({ ready, onReveal });
  calls.current = { ready, onReveal };

  useImperativeHandle(ref, () => ({
    freeze(video, cam) {
      up.current = true;
      freezeFrame(video, [canvas.current], cam);
    },
    covers: () => up.current,
  }));

  // Before the paint: the video lets go of its file in the same moment, and a
  // frame without the still would be black.
  useLayoutEffect(() => {
    if (writing) {
      setRun((n) => n + 1);
      setPhase("run");
    } else setPhase((was) => (was === "run" ? "end" : was));
  }, [writing]);

  useEffect(() => {
    if (phase !== "wait" || holding) return;
    const since = performance.now();
    const look = () => {
      if (!calls.current.ready() && performance.now() - since < READY_MS) return;
      clearInterval(timer);
      up.current = false;
      calls.current.onReveal();
      setPhase("leave");
    };
    const timer = window.setInterval(look, 30);
    look();
    return () => clearInterval(timer);
  }, [phase, holding]);

  useEffect(() => {
    if (phase !== "leave") return;
    const timer = window.setTimeout(() => setPhase("off"), LEAVE_MS);
    return () => clearTimeout(timer);
  }, [phase]);

  return (
    <div
      className={cn(
        "pointer-events-none absolute inset-0 bg-black",
        phase === "off" && "hidden",
        phase === "leave" && "cb-busy-out",
      )}
    >
      {/* Never unmounted — `freeze` has to find it in the document before
          React has heard that anything is being saved. */}
      <canvas ref={canvas} className="absolute inset-0 h-full w-full object-contain" />
      {phase !== "off" && (
        <div key={run} className="absolute inset-0">
          <div className="cb-busy-shade absolute inset-0 bg-black/45" />
          <div role="status" className="absolute inset-0 grid place-items-center">
            <span className={phase === "leave" ? "cb-busy-logo-out" : "cb-busy-logo-in"}>
              <LogoLoader
                className="h-[132px] w-[132px]"
                progress={counted(progress)}
                state={phase === "run" ? "run" : failed ? "failed" : "done"}
                onEnd={() => setPhase((was) => (was === "end" ? "wait" : was))}
              />
            </span>
            <span className="sr-only">{label}</span>
          </div>
        </div>
      )}
    </div>
  );
});

/* -------------------------------------------------------------------------
   Any surface that has to wait
   ------------------------------------------------------------------------- */

/**
 * Covers its parent while `busy`, and goes once the logo has come to rest.
 *
 * With a `delay` work that is over before anyone could wonder shows nothing at
 * all. `className` says what the cover is made of.
 */
export function BusyCover({
  busy,
  failed = false,
  delay = 0,
  label,
  size = "h-[132px] w-[132px]",
  className,
}: {
  busy: boolean;
  failed?: boolean;
  delay?: number;
  label: string;
  size?: string;
  className?: string;
}) {
  const [phase, setPhase] = useState<Phase>(() => (busy && delay === 0 ? "run" : "off"));
  const now = useRef(phase);
  now.current = phase;
  /** Work that begins while the last logo is still leaving gets its own. */
  const [run, setRun] = useState(0);
  /** How the run that is ending went; the next one starts by clearing `failed`. */
  const [ended, setEnded] = useState<"done" | "failed">("done");
  const result = useRef(failed);
  result.current = failed;

  useEffect(() => {
    if (!busy) {
      if (now.current !== "run") return;
      setEnded(result.current ? "failed" : "done");
      setPhase("end");
      return;
    }
    const timer = window.setTimeout(() => {
      if (now.current === "run") return;
      setRun((n) => n + 1);
      setPhase("run");
    }, delay);
    return () => clearTimeout(timer);
  }, [busy, delay]);

  useEffect(() => {
    if (phase !== "leave") return;
    const timer = window.setTimeout(() => setPhase("off"), LEAVE_MS);
    return () => clearTimeout(timer);
  }, [phase]);

  if (phase === "off") return null;
  return (
    <div
      role="status"
      className={cn(
        "grid place-items-center",
        // Only once what is below can be seen can it be clicked.
        phase === "leave" && "cb-busy-out pointer-events-none",
        className,
      )}
    >
      <span key={run} className={phase === "leave" ? "cb-busy-logo-out" : "cb-busy-logo-in"}>
        <LogoLoader
          className={size}
          state={phase === "run" ? "run" : ended}
          onEnd={() => setPhase((was) => (was === "end" ? "leave" : was))}
        />
      </span>
      <span className="sr-only">{label}</span>
    </div>
  );
}

/* -------------------------------------------------------------------------
   The export dialog
   ------------------------------------------------------------------------- */

export function BusyRing({
  progress,
  done,
  label,
  onEnd,
  className,
}: {
  progress: number | null;
  /** The work is through: the logo comes to rest, then `onEnd`. */
  done: boolean;
  label: string;
  onEnd: () => void;
  className?: string;
}) {
  const share = done ? 1 : counted(progress);
  return (
    <div className={cn("flex flex-col items-center gap-2", className)}>
      <span className="cb-busy-logo-in">
        <LogoLoader
          className="h-[92px] w-[92px]"
          progress={share}
          state={done ? "done" : "run"}
          onEnd={onEnd}
        />
      </span>
      <span className="text-xs text-ink-muted tabular-nums">
        {share === null ? label : `${Math.round(Math.min(1, share) * 100)} %`}
      </span>
    </div>
  );
}
