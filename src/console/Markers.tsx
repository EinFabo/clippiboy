import { useEffect, useRef, useState } from "react";
import { cn } from "@/lib/cn";
import { formatDuration } from "@/lib/format";
import {
  agoText,
  clampRange,
  defaultRange,
  nudge,
  placeOn,
  SECOND,
  shownLabels,
  type Range,
} from "@/lib/markers";
import type { MarkerTimeline } from "@/lib/types";
import { IconScissors } from "@/components/icons";

/**
 * The buffer as a bar, with the markers set by "Mark moment" as ticks on it.
 * Picking one opens a range around it (15 s before to 5 s after); its two
 * ends are handles — dragged with the mouse, or with the controller: A takes
 * a handle, left and right move it a second (`useNav`, `data-nav-adjust`).
 * "Save clip" then saves exactly that, the core's way.
 */
export function MarkersPanel({
  timeline,
  busy,
  onSave,
}: {
  timeline: MarkerTimeline;
  busy: boolean;
  onSave: (range: Range) => void;
}) {
  const { oldest100ns: oldest, newest100ns: newest, now100ns: now, markers } = timeline;
  /** The picked marker, by its moment: the list is read anew every second. */
  const [picked, setPicked] = useState<number | null>(null);
  const [range, setRange] = useState<Range | null>(null);
  const bar = useRef<HTMLDivElement>(null);

  // A picked marker that fell out of the buffer takes its range with it.
  const pickedIndex = picked === null ? -1 : markers.findIndex((m) => m.at100ns === picked);
  useEffect(() => {
    if (picked !== null && pickedIndex < 0) {
      setPicked(null);
      setRange(null);
    }
  }, [picked, pickedIndex]);
  // The buffer moves on: the range stays where it was, inside what is left.
  const shown = range ? clampRange(range.from, range.to, oldest, newest) : null;

  const share = (at: number) => placeOn(at, oldest, newest);
  const percent = (at: number) => `${share(at) * 100}%`;
  const labels = shownLabels(
    markers.map((m) => share(m.at100ns)),
    pickedIndex >= 0 ? pickedIndex : null,
  );

  const pick = (at: number) => {
    setPicked(at);
    setRange(defaultRange(at, oldest, newest));
  };

  /** Drag one end. */
  const drag = (which: "from" | "to") => (event: React.PointerEvent<HTMLButtonElement>) => {
    event.preventDefault();
    event.stopPropagation();
    const box = bar.current?.getBoundingClientRect();
    if (!box || !shown) return;
    const handle = event.currentTarget;
    try {
      handle.setPointerCapture(event.pointerId);
    } catch {
      // A pointer already gone: the ends below still come.
    }
    const move = (moved: PointerEvent) => {
      const ratio = Math.min(1, Math.max(0, (moved.clientX - box.left) / box.width));
      const at = oldest + ratio * (newest - oldest);
      setRange((current) => {
        const base = current ?? shown;
        return nudge(base, which, (at - base[which]) / SECOND, oldest, newest);
      });
    };
    const ends = ["pointerup", "pointercancel", "lostpointercapture"] as const;
    const up = () => {
      window.removeEventListener("pointermove", move);
      for (const end of ends) window.removeEventListener(end, up);
      window.removeEventListener("blur", up);
    };
    window.addEventListener("pointermove", move);
    for (const end of ends) window.addEventListener(end, up);
    window.addEventListener("blur", up);
  };

  /** Left and right on a handle: the controller (`nav-adjust`) and the arrow keys. */
  const span = useRef({ oldest, newest });
  span.current = { oldest, newest };
  const step = (which: "from" | "to", by: number) =>
    setRange((current) =>
      current ? nudge(current, which, by, span.current.oldest, span.current.newest) : current,
    );
  const fromHandle = useRef<HTMLButtonElement>(null);
  const toHandle = useRef<HTMLButtonElement>(null);
  const hasRange = shown !== null;
  // Hooked on while the handles stand; `step` reads the span through its ref.
  useEffect(() => {
    const pairs: Array<[HTMLButtonElement | null, "from" | "to"]> = [
      [fromHandle.current, "from"],
      [toHandle.current, "to"],
    ];
    const offs = pairs.map(([element, which]) => {
      if (!element) return () => {};
      const onAdjust = (event: Event) => {
        const by = (event as CustomEvent<number>).detail;
        if (by === 1 || by === -1) step(which, by);
      };
      element.addEventListener("nav-adjust", onAdjust);
      return () => element.removeEventListener("nav-adjust", onAdjust);
    });
    return () => offs.forEach((off) => off());
  }, [hasRange]);

  const ago = (at: number) => agoText((now - at) / SECOND);
  const length = shown ? (shown.to - shown.from) / SECOND : 0;

  const handle = (which: "from" | "to") =>
    shown && (
      <button
        ref={which === "from" ? fromHandle : toHandle}
        aria-label={which === "from" ? "Start" : "End"}
        title={`${which === "from" ? "Start" : "End"} · ${ago(shown[which])}`}
        data-nav
        data-nav-adjust="engage"
        data-nav-id={`marker-${which}`}
        onPointerDown={drag(which)}
        onKeyDown={(event) => {
          if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
          event.preventDefault();
          step(which, event.key === "ArrowLeft" ? -1 : 1);
        }}
        className="group/handle absolute inset-y-0 z-10 w-6 -translate-x-1/2 cursor-ew-resize rounded-inner"
        style={{ left: percent(shown[which]) }}
      >
        <span
          className="absolute top-1/2 left-1/2 h-9 w-[4px] -translate-x-1/2 -translate-y-1/2
            rounded-pill bg-accent-bright shadow transition-[height] group-hover/handle:h-10"
        />
      </button>
    );

  return (
    <div>
      <div ref={bar} className="relative mx-3 h-12">
        <div className="absolute inset-x-0 top-1/2 h-2 -translate-y-1/2 rounded-pill bg-black/35" />
        {shown && (
          <div
            className="absolute top-1/2 h-2 -translate-y-1/2 rounded-pill bg-accent/70"
            style={{ left: percent(shown.from), width: `${(share(shown.to) - share(shown.from)) * 100}%` }}
          />
        )}
        {markers.map((marker, index) => {
          const isPicked = marker.at100ns === picked;
          return (
            <button
              key={marker.at100ns}
              onClick={() => pick(marker.at100ns)}
              aria-label={`Marker ${index + 1}, ${ago(marker.at100ns)}`}
              aria-pressed={isPicked}
              title={`Marker ${index + 1} · ${ago(marker.at100ns)}`}
              // The newest is where the ring lands: the one just set.
              data-nav-default={index === markers.length - 1 || undefined}
              data-nav-id={`marker-${marker.at100ns}`}
              className="group/mark absolute inset-y-0 w-7 -translate-x-1/2 rounded-inner"
              style={{ left: percent(marker.at100ns) }}
            >
              <span
                className={cn(
                  "absolute top-1/2 left-1/2 h-6 w-[3px] -translate-x-1/2 -translate-y-1/2 rounded-pill transition-[height,background-color]",
                  isPicked ? "h-8 bg-white" : "bg-white/75 group-hover/mark:h-8 group-hover/mark:bg-white",
                )}
              />
            </button>
          );
        })}
        {handle("from")}
        {handle("to")}
      </div>
      {/* The labels under the bar, apart from the buttons: a tick stays a
          narrow target, and a label too close to its neighbour stays off. */}
      <div className="relative mx-3 h-5 text-[11px] tabular-nums">
        {markers.map(
          (marker, index) =>
            labels[index] && (
              <span
                key={marker.at100ns}
                className={cn(
                  "absolute top-0 -translate-x-1/2 whitespace-nowrap",
                  marker.at100ns === picked ? "font-semibold text-ink" : "text-ink-muted",
                )}
                style={{ left: percent(marker.at100ns) }}
              >
                {ago(marker.at100ns)}
              </span>
            ),
        )}
      </div>
      <div className="mt-1 flex justify-between px-1 text-[11px] text-ink-faint">
        <span>{ago(oldest)}</span>
        <span>now</span>
      </div>

      <div className="mt-3 flex items-center justify-between gap-4">
        <span className="text-sm text-ink-muted tabular-nums">
          {shown
            ? `${formatDuration(length * 1000)} · from ${ago(shown.from)}`
            : `${markers.length} ${markers.length === 1 ? "marker" : "markers"}`}
        </span>
        <button
          onClick={() => shown && onSave(shown)}
          disabled={!shown || busy}
          className={cn(
            "cb-btn inline-flex items-center gap-2 rounded-pill bg-accent px-4 py-2 text-[13px] font-semibold text-white hover:bg-accent-bright",
            (!shown || busy) && "cursor-default opacity-45",
          )}
        >
          <IconScissors className="h-4 w-4" />
          Save clip
        </button>
      </div>
    </div>
  );
}
