import { useCallback, useRef, useState } from "react";
import type { EngineStatus } from "@/lib/types";

/**
 * The course of the last minute.
 *
 * A single drop is over before anyone looks: the "fps" tile says 60, and nobody
 * knows any more that it said 22 forty seconds ago. So the console keeps the
 * values itself.
 *
 * No backend needed: `engine-status` goes to **every** window once a second,
 * the hidden one too. The console therefore keeps collecting while it is closed
 * — and that is the gain. It is opened *because* something just stuttered, and
 * the drop is then still there to be found.
 */

/**
 * How far back the history goes. One entry is one second, because the status
 * comes once a second.
 */
export const TREND_SECONDS = 60;

export interface Sample {
  /** Die gemessene Bildrate dieser Sekunde. */
  fps: number;
  /**
   * Frames dropped **in this second** — not the counter.
   * `EngineStatus.droppedFrames` counts up from the pipeline's start.
   */
  dropped: number;
  /**
   * Did the buffer run at all? Without it the frame rate is 0, and that is no
   * drop but a pause — the curve breaks off there instead of falling to the
   * floor.
   */
  active: boolean;
}

export interface Trend {
  samples: Sample[];
  /** What was dropped in the last minute. */
  dropped: number;
  /** Seconds since the last drop, `null` if there was none. */
  dipAgo: number | null;
}

/**
 * Collects the history. `push` belongs in the `engine-status` listener, right
 * beside `setStatus` — both changes then lie in the same render.
 */
export function useTrend(
  targetFps: number,
): Trend & { push: (s: EngineStatus) => void; record: (s: EngineStatus) => void; commit: () => void } {
  const [samples, setSamples] = useState<Sample[]>([]);
  /**
   * The counter from the previous status, to work out the increase.
   *
   * It is carried on in the event itself and not in the updater of
   * `setSamples`: an updater has to be pure, StrictMode calls it twice, and the
   * second call would have counted the second a second time. The listener runs
   * once, so the increase is worked out here.
   */
  const seen = useRef<number | null>(null);

  /** Samples taken while the console is hidden: written to a ref only, so a
   *  hidden console does not re-render every second. `commit` moves them in. */
  const parked = useRef<Sample[]>([]);

  const sample = useCallback((status: EngineStatus): Sample => {
    const before = seen.current;
    seen.current = status.droppedFrames;
    // A restart of the pipeline resets the counter; the difference would then
    // be negative. Then the count simply starts over.
    const grew =
      before === null || status.droppedFrames < before
        ? 0
        : status.droppedFrames - before;
    return { fps: status.fps, dropped: grew, active: status.bufferActive };
  }, []);

  const push = useCallback(
    (status: EngineStatus) => {
      const next = sample(status);
      setSamples((prev) => prev.concat(next).slice(-TREND_SECONDS));
    },
    [sample],
  );

  const record = useCallback(
    (status: EngineStatus) => {
      parked.current = parked.current.concat(sample(status)).slice(-TREND_SECONDS);
    },
    [sample],
  );

  const commit = useCallback(() => {
    const taken = parked.current;
    parked.current = [];
    if (taken.length === 0) return;
    setSamples((prev) => prev.concat(taken).slice(-TREND_SECONDS));
  }, []);

  const dropped = samples.reduce((sum, s) => sum + s.dropped, 0);

  // A drop is a second in which the buffer ran and still clearly fewer frames
  // arrived than set. The threshold is generous: at 60 the measured rate varies
  // by a frame or two, and reporting each of those as a drop would mean
  // reporting all the time.
  const floor = targetFps * 0.8;
  let dipAgo: number | null = null;
  for (let i = samples.length - 1; i >= 0; i--) {
    const s = samples[i];
    if (s.active && s.fps < floor) {
      dipAgo = samples.length - 1 - i;
      break;
    }
  }

  return { samples, dropped, dipAgo, push, record, commit };
}

/**
 * The curve itself. No axes and no numbers — those are in the tiles below; this
 * is only about the shape.
 */
export function TrendChart({
  samples,
  targetFps,
}: {
  samples: Sample[];
  targetFps: number;
}) {
  // The coordinate system is made up and pulled to the panel's width with
  // `preserveAspectRatio`. The strokes stay equally thick all the same:
  // `vector-effect` exempts them from the stretching.
  const W = 300;
  const H = 40;
  /**
   * The rate that was set at the top, zero at the bottom. Not quite to the
   * edge: a line on the edge looks cut off.
   */
  const top = 6;
  const floor = 32;
  const step = W / (TREND_SECONDS - 1);
  /**
   * The newest second stands on the right. While there is not a full minute
   * yet, the curve comes in from the right instead of starting on the left and
   * claiming something that was not measured.
   */
  const xOf = (i: number) => W - (samples.length - 1 - i) * step;
  const yOf = (fps: number) =>
    floor - Math.min(1, Math.max(0, fps / Math.max(1, targetFps))) * (floor - top);

  // Every stretch in which the buffer ran without a break is a path of its own
  // — otherwise the curve would cross a pause as if something had been measured
  // there.
  const runs: string[] = [];
  let run: string[] = [];
  for (let i = 0; i < samples.length; i++) {
    const s = samples[i];
    if (!s.active) {
      if (run.length > 1) runs.push(run.join(" "));
      run = [];
      continue;
    }
    run.push(`${run.length === 0 ? "M" : "L"}${xOf(i).toFixed(1)} ${yOf(s.fps).toFixed(1)}`);
  }
  if (run.length > 1) runs.push(run.join(" "));

  return (
    <svg
      viewBox={`0 0 ${W} ${H}`}
      preserveAspectRatio="none"
      role="img"
      aria-label={`Frame rate over the last ${TREND_SECONDS} seconds`}
      className="cb-trend"
    >
      {/* Where the curve should lie: the rate that was set as a mark, so a
         drop is seen and not guessed. */}
      <line
        x1="0"
        y1={top}
        x2={W}
        y2={top}
        className="cb-trend-target"
        vectorEffect="non-scaling-stroke"
      />
      {runs.map((d) => (
        <path
          key={d}
          d={d}
          fill="none"
          className="cb-trend-line"
          vectorEffect="non-scaling-stroke"
        />
      ))}
      {/* Dropped frames as spikes from the floor. They lie under the curve
         because the two mostly appear together — and only where something is
         really missing. */}
      {samples.map((s, i) =>
        s.dropped > 0 ? (
          <line
            key={i}
            x1={xOf(i)}
            y1={H}
            x2={xOf(i)}
            y2={H - 4 - Math.min(1, s.dropped / 5) * 10}
            className="cb-trend-drop"
            vectorEffect="non-scaling-stroke"
          />
        ) : null,
      )}
    </svg>
  );
}
