import { useEffect, useRef } from "react";
import { listen } from "@tauri-apps/api/event";
import { inTauri } from "@/lib/ipc";
import { Slider } from "@/components/ui/Controls";
import { cn } from "@/lib/cn";
import { levelPct } from "@/lib/meter";
import type { AudioSource, LevelMap } from "@/lib/types";

/**
 * The console's audio panel.
 *
 * The one thing that otherwise means leaving the game: Discord is too loud in
 * the clip, the microphone should be off for the next round. In the mixer both
 * are two windows and an Alt+Tab away, and after the Alt+Tab the round is over.
 *
 * Only the sources that are switched on are shown. One that is off does not
 * record at all — that belongs in the mixer, not over the game.
 */

/**
 * The bars on the screen right now, by source id.
 *
 * The levels come twenty times a second. If every packet went through
 * `useState`, the whole console would rebuild twenty times a second — over a
 * game, on the same thread WebView2 draws on. So the bars are written straight
 * into the DOM, past React. The same way as the playback bar in `ClipStage`,
 * and for the same reason.
 */
export type LevelBars = React.RefObject<Map<string, HTMLElement>>;

/**
 * Listens to the levels and writes them into the bars.
 *
 * Belongs to the console itself and not to the panel: the listener should not
 * be removed and added again every time a panel opens. With no panel open the
 * list is empty and a packet costs a loop over nothing.
 */
export function useLevelBars(): LevelBars {
  const bars = useRef(new Map<string, HTMLElement>());
  useEffect(() => {
    if (!inTauri) return;
    const off = listen<LevelMap>("audio-levels:console", (e) => {
      for (const [id, bar] of bars.current) {
        // Muted means muted — the core goes on measuring what comes in, but
        // none of it ends up in the clip. A twitching bar on a muted source
        // would claim the opposite.
        const level = bar.dataset.muted === "true" ? 0 : (e.payload[id] ?? 0);
        // The mixer's dB scale: linear, speech would sit at 5 %.
        bar.style.width = `${levelPct(level)}%`;
      }
    }, { target: "console" });
    return () => {
      void off.then((fn) => fn());
    };
  }, []);
  return bars;
}

export function AudioPanel({
  sources,
  bars,
  onChange,
}: {
  sources: AudioSource[];
  bars: LevelBars;
  /** `now` means: straight to the core, without the slider's brake. */
  onChange: (source: AudioSource, now?: boolean) => void;
}) {
  const shown = sources.filter((s) => s.enabled);
  if (shown.length === 0) {
    return (
      <p className="px-2 py-8 text-center text-sm text-ink-muted">
        No audio source is on — the clip would be silent.
      </p>
    );
  }
  return (
    <div className="grid gap-2.5">
      {shown.map((source) => (
        <Row key={source.id} source={source} bars={bars} onChange={onChange} />
      ))}
    </div>
  );
}

function Row({
  source,
  bars,
  onChange,
}: {
  source: AudioSource;
  bars: LevelBars;
  onChange: (source: AudioSource, now?: boolean) => void;
}) {
  const bar = useRef<HTMLDivElement>(null);

  // Register and unregister with the row. When the panel closes, the bar leaves
  // the list and the level stream writes into nothing instead of into a dead
  // node.
  useEffect(() => {
    const element = bar.current;
    if (!element) return;
    const registry = bars.current;
    registry.set(source.id, element);
    return () => {
      registry.delete(source.id);
    };
  }, [bars, source.id]);

  return (
    <div className="flex items-center gap-3">
      <span className="w-36 shrink-0 truncate text-[13px] font-semibold">
        {source.label}
      </span>

      {/* While muted the bar stays at zero — so the track itself turns red.
         Otherwise a muted source would look just like one that has nothing
         to say right now. */}
      <div
        className={cn(
          "cb-level h-1.5 min-w-0 flex-1 overflow-hidden rounded-pill",
          source.muted ? "bg-live/25" : "bg-black/35",
        )}
      >
        <div
          ref={bar}
          // The level stream reads this before it writes the width — so the
          // state is always where it is needed, without the listener having to
          // know the sources.
          data-muted={source.muted}
          className="cb-level-fill h-full rounded-pill"
          style={{ width: "0%" }}
        />
      </div>

      <div className="w-40 shrink-0">
        <Slider
          label={`Volume ${source.label}`}
          value={source.gainDb}
          min={-30}
          max={12}
          step={0.5}
          onChange={(gainDb) => onChange({ ...source, gainDb })}
        />
      </div>
      <span className="w-14 shrink-0 text-right font-mono text-xs text-ink-muted tabular-nums">
        {source.gainDb > 0 ? "+" : ""}
        {source.gainDb.toFixed(1)} dB
      </span>

      <button
        onClick={() => onChange({ ...source, muted: !source.muted }, true)}
        aria-pressed={source.muted}
        title={source.muted ? "Record again" : "Mute — stays out of the clip"}
        // `cb-btn` and not `cb-tool`: the small tools become circles in the
        // ring style, and a pill with a label would turn into an ellipse.
        className={cn(
          "cb-btn h-7 w-10 shrink-0 rounded-pill border text-[11px] font-bold",
          source.muted
            ? "border-live/60 bg-live/15 text-live"
            : "border-line bg-elevated text-ink-muted hover:border-accent hover:text-accent-bright",
        )}
      >
        {source.muted ? "OFF" : "ON"}
      </button>
    </div>
  );
}
