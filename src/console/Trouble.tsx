import { useEffect, useState } from "react";
import { events, inTauri } from "@/lib/ipc";
import { sourceTrouble } from "@/lib/audioRows";
import { sameRecord } from "@/lib/same";
import type { AudioSource, EngineStatus } from "@/lib/types";

/**
 * The warning strip above the dock.
 *
 * The most common complaint about recording tools is not that something goes
 * wrong but that it goes wrong silently: pressed, nothing happens. Or the clip
 * is there and the microphone has not been in it for an hour. The main window
 * has long said all of that (`SourceTrouble`, the warning card on the
 * dashboard) — only nobody who is playing sees it.
 *
 * Needs no backend: `audio-errors` and `audio-warnings` go to **every** window,
 * and the wrong screen is already in the status as `screenFallback`.
 */

export interface Trouble {
  /**
   * Red instead of yellow: something is missing in the clip here, it is not
   * just unusual.
   */
  severe: boolean;
  text: string;
}

/**
 * How many lines the strip holds at most. Beyond that it becomes a wall, and
 * nobody reads a wall over a game. The number is in console.css too
 * (`--warn-lift`), because the note above the strip needs room.
 */
export const TROUBLE_LINES = 3;

/**
 * Listens to the core's two notice channels. A hook of its own and not part of
 * the console's big `useEffect`: the two belong together and nowhere else.
 */
export function useAudioTrouble() {
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [warnings, setWarnings] = useState<Record<string, string>>({});

  useEffect(() => {
    if (!inTauri) return;
    const offs = [
      events.onAudioErrors((next) =>
        // Keep the old object when nothing changed: the same warnings arrive
        // every second and a new object would re-render the whole console.
        setErrors((prev) => (sameRecord(prev, next) ? prev : next)),
      ),
      events.onAudioWarnings((next) => setWarnings((prev) => (sameRecord(prev, next) ? prev : next))),
    ];
    return () => {
      offs.forEach((off) => void off.then((fn) => fn()));
    };
  }, []);

  return { errors, warnings };
}

/**
 * What is going wrong right now, as a list — the worst first.
 *
 * A pure function, so that the order and the sentences are in one place and not
 * spread over the markup.
 */
export function troubles({
  status,
  sources,
  errors,
  warnings,
  droppedRecently,
}: {
  status: EngineStatus;
  sources: AudioSource[];
  errors: Record<string, string>;
  warnings: Record<string, string>;
  /**
   * Frames dropped in the last minute — from the history (`useTrend`). The
   * counter in the status is no use for that: it still says twelve when the
   * twelve were lost an hour ago.
   */
  droppedRecently: number;
}): Trouble[] {
  const out: Trouble[] = [];
  const { broken, odd } = sourceTrouble(sources, errors, warnings);

  // A source whose stream does not even start. The track is written all the
  // same and is then silent — which is noticed while watching, hours too late.
  for (const source of broken) {
    out.push({
      severe: true,
      text: `${source.label} is not recording — its track stays silent in the clip`,
    });
  }

  if (status.screenFallback) {
    out.push({
      severe: false,
      text: `The chosen screen is not connected — recording ${status.screenFallback} instead`,
    });
  }

  // Sources that run but do not record what their name promises. The sentence
  // comes from the core and follows on from the name — the main window puts it
  // together the same way (`SourceTrouble`).
  for (const source of odd) {
    out.push({ severe: false, text: `${source.label} ${warnings[source.id]}` });
  }

  if (droppedRecently > 0) {
    out.push({
      severe: false,
      text: `${droppedRecently} ${droppedRecently === 1 ? "frame" : "frames"} dropped in the last minute — the encoder cannot keep up`,
    });
  }

  return out;
}

/**
 * The strip itself. It stands right above the dock and goes where the dock goes
 * — see `.cb-warn` in console.css.
 */
export function TroubleStrip({ list }: { list: Trouble[] }) {
  if (list.length === 0) return null;
  // If not everything fits, the last line sums up the rest — so the strip never
  // gets taller than `TROUBLE_LINES`, however much goes wrong.
  const rest = list.length > TROUBLE_LINES ? list.length - (TROUBLE_LINES - 1) : 0;
  const shown = list.slice(0, rest > 0 ? TROUBLE_LINES - 1 : TROUBLE_LINES);
  return (
    // Read, not operated: a click on it should mean the same as a click beside
    // it — close the console. The same rule as for the help line under the
    // dock.
    <div
      className="cb-warn pointer-events-none"
      data-severe={list.some((t) => t.severe)}
      role="status"
    >
      {shown.map((trouble, i) => (
        // The index as the key: the animation sits on the strip and not on the
        // lines, so nothing depends on React recognising a line — and two
        // sources may have the same name.
        <p key={i} className="cb-warn-line">
          <span aria-hidden="true">{trouble.severe ? "●" : "▲"}</span> {trouble.text}
        </p>
      ))}
      {rest > 0 && (
        <p className="cb-warn-line cb-warn-rest">
          and {rest} more {rest === 1 ? "notice" : "notices"} — see the main window
        </p>
      )}
    </div>
  );
}
