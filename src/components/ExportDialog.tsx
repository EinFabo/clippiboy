import { useEffect, useState } from "react";
import { createPortal } from "react-dom";

import { Button } from "@/components/ui/Button";
import { Segmented } from "@/components/ui/Controls";
import { BusyRing } from "@/components/ui/BusyVeil";
import { api, events, inTauri } from "@/lib/ipc";
import { planExport, roundMb } from "@/lib/exportPlan";
import { overShortsLimit } from "@/lib/portraitTemplates";
import { cn } from "@/lib/cn";
import { DISCORD_LIMITS, discordMb } from "@/lib/discord";
import { useEngine } from "@/store";
import type { Clip, DiscordLimit, FacecamEdit } from "@/lib/types";

const MB = 1024 * 1024;

/**
 * The limits worth having a button for. Discord's are the reason this feature
 * exists at all — each a little under the account's limit, as "Copy for
 * Discord" aims — and 100 MB is for everywhere else that still has one.
 */
const PRESETS: Array<{ mb: number; label: string; hint: string }> = [
  ...(Object.keys(DISCORD_LIMITS) as DiscordLimit[]).map((limit) => ({
    mb: discordMb(limit),
    label: `${discordMb(limit)} MB`,
    hint: limit === "free" ? "Discord" : `Discord ${DISCORD_LIMITS[limit].label}`,
  })),
  { mb: 100, label: "100 MB", hint: "Most other places" },
].sort((a, b) => a.mb - b.mb);

/**
 * Ask for a size, then write a copy that fits it.
 *
 * Everything else in ClippiBoy aims at a quality and lets the size follow. This
 * is the one place that runs the other way, because "will it go through" is a
 * different question from "how good is it" — and a clip refused at the door is
 * no use however good it looks.
 */
export function ExportDialog({
  clip,
  camDraft = null,
  onClose,
}: {
  clip: Clip;
  /** The editor's cam when it differs from the saved one: the 9:16 preview shows it. */
  camDraft?: FacecamEdit | null;
  onClose: () => void;
}) {
  const [targetMb, setTargetMb] = useState(() => discordMb(useEngine.getState().config.discordLimit));
  const [custom, setCustom] = useState("");
  // "choosing" while the core's save dialog is open, "writing" from the
  // moment the core reports the copy under way, "done" while the logo comes
  // to rest.
  const [stage, setStage] = useState<"idle" | "choosing" | "writing" | "done">("idle");
  const busy = stage !== "idle";
  const writing = stage === "writing" || stage === "done";
  const [progress, setProgress] = useState(0);
  const [orientation, setOrientation] = useState<"landscape" | "portrait">("landscape");
  const portrait = orientation === "portrait";
  // A 9:16 export starts from a 1080×1920 frame, whatever the clip's size.
  const frame = portrait ? { durationMs: clip.durationMs, width: 1080, height: 1920 } : clip;
  const plan = planExport(frame, Math.floor(targetMb * MB));

  // Escape closes — but not mid-run, where it would leave a half-written file
  // behind with nothing saying so.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return;
      if (event.key === "Escape" && !busy) onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [busy, onClose]);

  useEffect(() => {
    if (!inTauri) return;
    let cancelled = false;
    let off: (() => void) | undefined;
    void events
      .onClipProgress((update) => {
        if (cancelled || update.clipId !== clip.id) return;
        setProgress(update.progress);
        setStage((now) => (now === "choosing" ? "writing" : now));
      })
      .then((unlisten) => {
        if (cancelled) unlisten();
        else off = unlisten;
      });
    return () => {
      cancelled = true;
      off?.();
    };
  }, [clip.id]);

  async function run() {
    setStage("choosing");
    setProgress(0);
    try {
      // The core opens the save dialog itself and names the file there, from
      // the title or the file's name (`manual_export_name`); `null` means it
      // was cancelled, which leaves this open.
      const written = await api.exportClip(
        clip.id,
        Math.floor(targetMb * MB),
        orientation,
        portrait ? camDraft : null,
      );
      setStage(written === null ? "idle" : "done");
    } catch (failure) {
      // Said once, by the core: `export_clip` raises a notice for every
      // failure it answers with — a check before the save dialog, a name that
      // is taken, an encode that broke off minutes in. A line here as well
      // doubled it, and claimed the export never started when it had. A
      // rejection from the bridge itself (a command this window may not call)
      // is a build error the grant tests catch, not something to show.
      console.error("export failed", failure);
      setStage("idle");
    }
  }

  return createPortal(
    <div
      className="fixed inset-0 z-50 grid place-items-center bg-black/60 backdrop-blur-sm"
      onClick={(event) => {
        // Through the portal it would reach the player and close that too.
        event.stopPropagation();
        if (!busy) onClose();
      }}
    >
      <div
        className="w-[420px] rounded-card border border-line bg-surface p-6 shadow-2xl"
        onClick={(event) => event.stopPropagation()}
      >
        {/* The dim layer covers the title bar, so the heading takes over
            moving the window. */}
        <h2 data-tauri-drag-region className="text-[16px] font-medium">
          Export a copy
        </h2>
        <p className="mt-1 text-xs text-ink-muted">
          The clip itself stays as it is — this writes a second file, small
          enough to send.
        </p>

        {/* While the copy is written there is nothing left to choose: the logo
            stands where the choices were, and the dialog keeps its size. */}
        <div className="relative mt-5">
          <div className={cn("transition-opacity duration-200", writing && "opacity-0")} inert={writing}>
            <div>
              <Segmented<"landscape" | "portrait">
                value={orientation}
                disabled={busy}
                options={[
                  { key: "landscape", label: "Landscape" },
                  { key: "portrait", label: "Portrait 9:16" },
                ]}
                onChange={setOrientation}
              />
            </div>

            <div className="mt-3 space-y-2">
              {PRESETS.map((preset) => (
                <button
                  key={preset.mb}
                  disabled={busy}
                  onClick={() => {
                    setTargetMb(preset.mb);
                    setCustom("");
                  }}
                  className={cn(
                    "flex w-full items-center justify-between rounded-inner border px-4 py-3 text-left transition-colors",
                    targetMb === preset.mb && custom === ""
                      ? "border-white/25 bg-elevated"
                      : "border-line hover:bg-elevated/60",
                  )}
                >
                  <span className="text-sm">{preset.label}</span>
                  <span className="text-xs text-ink-faint">{preset.hint}</span>
                </button>
              ))}

              <div
                className={cn(
                  "flex items-center justify-between gap-3 rounded-inner border px-4 py-3",
                  custom !== "" ? "border-white/25 bg-elevated" : "border-line",
                )}
              >
                <label className="text-sm" htmlFor="export-size">
                  Own size
                </label>
                <div className="flex items-center gap-2">
                  <input
                    id="export-size"
                    type="number"
                    step="any"
                    min={1}
                    max={4096}
                    disabled={busy}
                    value={custom}
                    placeholder="—"
                    onChange={(event) => {
                      const text = event.target.value;
                      setCustom(text);
                      const value = Number(text);
                      if (Number.isFinite(value) && value >= 1) setTargetMb(value);
                    }}
                    className="w-20 rounded-pill border border-line bg-transparent px-3 py-1
                      text-right font-mono text-sm outline-none focus:border-white/30"
                  />
                  <span className="text-xs text-ink-faint">MB</span>
                </div>
              </div>
            </div>
          </div>
          {writing && (
            <BusyRing
              className="absolute inset-0 justify-center"
              progress={progress}
              done={stage === "done"}
              label="The copy is being written."
              onEnd={onClose}
            />
          )}
        </div>

        <p className="mt-4 font-mono text-xs text-ink-muted">
          {plan.width}×{plan.height} · ~{(plan.videoKbps / 1000).toFixed(1)} Mbit/s ·{" "}
          {plan.seconds} s
        </p>
        {plan.tooLong && (
          <p className="mt-1 text-xs text-warn">
            This clip is too long to fit in {roundMb(targetMb)} MB — the copy
            will be about {plan.expectedMb} MB. Trim it first, or pick a
            larger size.
          </p>
        )}
        {portrait && overShortsLimit(clip.durationMs) && (
          <p className="mt-1 text-xs text-warn">Longer than 3:00 — YouTube Shorts stop at 3 minutes</p>
        )}
        {!portrait && plan.height < clip.height && (
          <p className="mt-1 text-xs text-ink-faint">
            Scaled down from {clip.height}p — at this size a sharp smaller
            picture beats a blurred large one.
          </p>
        )}

        <div className="mt-6 flex justify-end gap-2">
          <Button variant="ghost" disabled={busy} onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            disabled={busy || !inTauri || targetMb < 1}
            onClick={() => void run()}
          >
            {writing ? "Exporting…" : "Export"}
          </Button>
        </div>
      </div>
    </div>,
    document.body,
  );
}
