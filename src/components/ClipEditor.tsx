import { useState } from "react";
import { Button } from "@/components/ui/Button";
import { ConfirmDelete } from "@/components/ui/ConfirmDelete";
import { Segmented, Slider, Toggle } from "@/components/ui/Controls";
import { IconSpeaker } from "@/components/icons";
import { ClipMeta } from "@/components/ClipMeta";
import { inTauri } from "@/lib/ipc";
import { cn } from "@/lib/cn";
import { isTrimmed } from "@/lib/editRules";
import type { TrackState } from "@/lib/useClipMix";
import type { CamShape, Clip, ClipTrack, PortraitLayout } from "@/lib/types";
import type { FacecamDraft } from "@/lib/camGeometry";
import { PORTRAIT_TEMPLATES, applyTemplate, templateOf } from "@/lib/portraitTemplates";

/** The clip's camera as the editor offers it; `null` hides the section. */
export type EditorCam =
  | { baked: true }
  | {
      baked: false;
      draft: FacecamDraft;
      /** Differs from what is saved. */
      changed: boolean;
      /** Stands where the settings would put it. */
      atDefault: boolean;
      /** Untrimmed with its camera in: Free up space bakes it. */
      canBake: boolean;
      onChange: (patch: Partial<FacecamDraft>) => void;
      onReset: () => void;
      onBake: () => void;
      /** The stage shows the 9:16 export. */
      portrait: boolean;
      onPortrait: (on: boolean) => void;
      /** The 9:16 layout; a template sets it and stores it at once. */
      portraitLayout: PortraitLayout | null;
      onPortraitLayout: (layout: PortraitLayout) => void;
      /** The covered areas drawn over the 9:16 preview. */
      safeZones: boolean;
      onSafeZones: (on: boolean) => void;
    };

export interface Trim {
  /** Seconds, like the player's timeline. */
  start: number;
  end: number;
}

interface Props {
  clip: Clip;
  duration: number;
  tracks: ClipTrack[];
  mix: Record<number, TrackState>;
  /** Is anything on the tracks set to something other than neutral? */
  mixTouched: boolean;
  loadingTracks: boolean;
  /** The track list could not be read. */
  tracksFailed: boolean;
  onTrack: (index: number, patch: Partial<TrackState>) => void;
  onResetMix: () => void;
  trim: Trim;
  onTrim: (trim: Trim) => void;
  /** Sets start or end to wherever the player currently stands. */
  onMark: (which: "start" | "end") => void;
  /** Are the tracks available separately? Only then can anything be mixed. */
  separateTracks: boolean;
  /** Is anything set differently from what is in the file? */
  dirty: boolean;
  saving: boolean;
  /** 0 to 1 while writing. `null` while there is nothing to report. */
  progress: number | null;
  justSaved: boolean;
  onSave: () => void;
  /** Save asked whether to cut a recording for good; the button turns into that question. */
  askingTrim: boolean;
  onConfirmTrim: () => void;
  onCancelTrim: () => void;
  /** Undo the trim and pull the whole recording back. */
  onRestore: () => void;
  restoring: boolean;
  /** Throw the untouched recording away and keep the trimmed clip. */
  onDiscard: () => void;
  /** Switch to the audio mixer — that is where the separated tracks come from. */
  onOpenMixer: () => void;
  cam?: EditorCam | null;
}

/** Range of the track sliders. More than +12 dB only brings distortion. */
const MIN_DB = -30;
const MAX_DB = 12;

/**
 * The editing pane beside the player. It is always open: a clip you are looking
 * at is also the clip you want to name or trim — a toggle in between would only
 * be a click you have to find first.
 */
export function ClipEditor({
  clip,
  duration,
  tracks,
  mix,
  mixTouched,
  loadingTracks,
  tracksFailed,
  onTrack,
  onResetMix,
  trim,
  onTrim,
  onMark,
  separateTracks,
  dirty,
  saving,
  progress,
  justSaved,
  onSave,
  askingTrim,
  onConfirmTrim,
  onCancelTrim,
  onRestore,
  restoring,
  onDiscard,
  onOpenMixer,
  cam = null,
}: Props) {
  // Local, like `askingDelete` in the player: the confirmation replaces the
  // button that opened it and nobody else needs to know about it.
  const [discarding, setDiscarding] = useState(false);
  const trimmed = isTrimmed(trim.start, trim.end, duration);
  const length = Math.max(0, trim.end - trim.start);
  // A cut at the start has to be frame-accurate — when copying it slid to the
  // keyframe before it. So the video gets recomputed, and that takes time.
  const reencodes = trim.start > 0.25;
  const busy = saving || restoring;
  const anySolo = Object.values(mix).some((state) => state.solo);

  return (
    <aside
      className="flex w-[380px] shrink-0 flex-col rounded-card border border-line
        bg-surface/80 backdrop-blur-xl"
    >
      {/* Only the fields scroll — Save stays put at the bottom, otherwise the
          most important button would be the one you have to hunt for. */}
      <div className="flex min-h-0 flex-1 flex-col gap-6 overflow-y-auto p-5">
        <ClipMeta clip={clip} />

        <section className="space-y-3">
          <div className="flex items-center justify-between">
            <SectionHead>Audio tracks</SectionHead>
            <Reset show={mixTouched} onClick={onResetMix} />
          </div>

          {loadingTracks && (
            <p className="text-xs text-ink-muted">Reading tracks…</p>
          )}

          {tracks.map((track) => (
            <TrackRow
              key={track.index}
              label={track.label}
              state={mix[track.index] ?? { gainDb: 0, muted: false, solo: false }}
              anySolo={anySolo}
              onChange={(patch) => onTrack(track.index, patch)}
            />
          ))}

          {tracksFailed && (
            <p className="text-xs leading-relaxed text-warn">
              The audio tracks could not be read, so this clip cannot be saved
              right now. If ffmpeg is still downloading, open it again in a moment.
            </p>
          )}

          {!loadingTracks && !tracksFailed && tracks.length === 0 && (
            <p className="text-xs leading-relaxed text-ink-muted">
              This clip has no sound — only the trim applies.
            </p>
          )}

          {!loadingTracks && !tracksFailed && !separateTracks && tracks.length > 0 && (
            <div className="space-y-2 rounded-inner bg-elevated p-3">
              <p className="text-xs leading-relaxed text-ink-muted">
                This clip carries a single audio track — nothing in it can be
                turned down on its own any more. Whatever you want to control
                separately later needs a track of its own in the mixer; that
                applies to the next recordings.
              </p>
              <Button size="sm" onClick={onOpenMixer}>
                Set up in the mixer
              </Button>
            </div>
          )}

          {separateTracks && (
            <p className="text-xs leading-relaxed text-ink-faint">
              The preview can only get quieter — above 0 dB it lowers the other
              tracks instead. On save the level really is raised.
            </p>
          )}
        </section>

        {cam && <CameraSection cam={cam} busy={saving || restoring} />}

        <section className="space-y-3">
          <div className="flex items-center justify-between">
            <SectionHead>Trim</SectionHead>
            <Reset
              show={trimmed}
              onClick={() => onTrim({ start: 0, end: duration })}
            />
          </div>
          <div className="flex gap-2">
            <Button size="sm" className="flex-1" onClick={() => onMark("start")}>
              Start here
            </Button>
            <Button size="sm" className="flex-1" onClick={() => onMark("end")}>
              End here
            </Button>
          </div>
          <p className="font-mono text-xs text-ink-muted tabular-nums">
            {clock(trim.start)} – {clock(trim.end)} · {clock(length)}
          </p>
          {reencodes && (
            <p className="text-xs leading-relaxed text-ink-faint">
              A cut at the start has to be frame-accurate — the video gets
              recomputed for it. That takes longer than usual.
            </p>
          )}

          {clip.original && clip.originalAvailable && (
            <div className="space-y-2 rounded-inner bg-elevated p-3">
              <p className="text-xs leading-relaxed text-ink-muted">
                Trimmed from {clock(clip.original.durationMs / 1000)} — starting
                at {clock(clip.original.startMs / 1000)}. The whole recording sits
                beside it and comes back at the press of a button.
              </p>
              <div className="flex items-center gap-2">
                <Button
                  size="sm"
                  disabled={busy || !inTauri}
                  onClick={onRestore}
                >
                  {restoring ? "Restoring…" : "Undo trim"}
                </Button>
                {discarding ? (
                  <ConfirmDelete
                    question="Throw the recording away?"
                    confirmLabel="Throw away"
                    confirmTitle={
                      clip.facecam?.state === "ready"
                        ? "The trim stays, undo goes. The cam can no longer be moved in this clip."
                        : "The trim stays, undo goes"
                    }
                    onConfirm={() => {
                      setDiscarding(false);
                      onDiscard();
                    }}
                    onCancel={() => setDiscarding(false)}
                  />
                ) : (
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={busy || !inTauri}
                    onClick={() => setDiscarding(true)}
                  >
                    Free up space
                  </Button>
                )}
              </div>
            </div>
          )}

          {/* The record outlives the file — see `Clip.originalAvailable`. Saying
              so beats an "Undo trim" button that fails when pressed. */}
          {clip.original && !clip.originalAvailable && (
            <p className="rounded-inner bg-elevated p-3 text-xs leading-relaxed text-ink-muted">
              Trimmed from {clock(clip.original.durationMs / 1000)}.{" "}
              {clip.recording
                ? "A recording keeps no untouched copy, so the trim is final"
                : "The whole recording is no longer there, so the trim cannot be undone"}{" "}
              — the mix can still be changed at any time.
            </p>
          )}
        </section>
      </div>

      <section className="space-y-3 border-t border-line p-5">
        {askingTrim ? (
          // As tall as the button it stands in for, so nothing below jumps.
          <div className="flex h-10 items-center justify-center">
            <ConfirmDelete
              question="Trimming a recording cannot be undone."
              confirmLabel="Trim"
              confirmTitle="Cut it — what is cut away is gone for good"
              cancelLabel="Keep editing"
              cancelTitle="Back to the editor — Escape does the same"
              onConfirm={onConfirmTrim}
              onCancel={onCancelTrim}
            />
          </div>
        ) : (
          <Button
            variant="primary"
            className="w-full"
            disabled={busy || !dirty || !inTauri}
            onClick={onSave}
          >
            {saving ? "Saving…" : "Save"}
          </Button>
        )}
        {busy && progress !== null && <Progress value={progress} />}
        <p className="flex items-start gap-1.5 text-xs leading-relaxed text-ink-faint">
          {/* Mounts only while the message stands, so the stroke draws itself
              anew on every save — an edit in between takes it away again. */}
          {justSaved && !dirty && <DrawnCheck />}
          <span>
          {restoring
            ? "The whole recording is being written back."
            : saving
              ? cam && !cam.baked && cam.changed
                ? "Placing the camera…"
                : reencodes
                ? "The clip is being trimmed — the video is recomputed for it."
                : "The clip is being rewritten, the video stays untouched."
              : dirty && clip.facecam?.state === "failed"
                ? "The cam is not in the file yet — Save adds it."
                : dirty
                ? "Not saved yet — the file in the folder is still a different one."
                : justSaved
                  ? "Saved. That is how the clip sits in the folder now — ready to send."
                  : clip.original && clip.originalAvailable
                    ? "The trim sits in the file. The original is beside it, undoing works any time."
                    : "The file in the folder is exactly what stands here."}
          </span>
        </p>
      </section>
    </aside>
  );
}

/**
 * The check that says it went through — drawn rather than switched on.
 *
 * Same trick the overlay uses for its outline: `pathLength="100"` makes the
 * dash arithmetic independent of how long the stroke actually is, so the line
 * runs itself from start to finish in a set time.
 */
function DrawnCheck() {
  return (
    <svg
      viewBox="0 0 24 24"
      aria-hidden
      className="mt-0.5 h-3.5 w-3.5 shrink-0 text-ok"
      fill="none"
      strokeWidth="2.4"
      stroke="currentColor"
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      <path className="cb-draw" pathLength={100} d="m5 12.5 4.5 4.5L19 7" />
    </svg>
  );
}

/** A bar instead of a button that only says "wait". */
function Progress({ value }: { value: number }) {
  return (
    <div className="h-1 overflow-hidden rounded-pill bg-white/10">
      <div
        className="h-full rounded-pill bg-accent transition-[width] duration-200"
        style={{ width: `${Math.round(Math.min(1, Math.max(0, value)) * 100)}%` }}
      />
    </div>
  );
}

function SectionHead({ children }: { children: React.ReactNode }) {
  return (
    <h3 className="text-xs font-medium tracking-wide text-ink-faint uppercase">
      {children}
    </h3>
  );
}

/** Only appears once there is something to take back. */
/** Where the clip's camera sits, how it looks, and how it lines up with the game.
 *  The player shows it again over the picture in fullscreen, where this pane is gone. */
export function CameraSection({ cam, busy }: { cam: EditorCam; busy: boolean }) {
  const [syncDraft, setSyncDraft] = useState<number | null>(null);
  const [baking, setBaking] = useState(false);
  if (cam.baked) {
    return (
      <section className="space-y-3">
        <SectionHead>Camera</SectionHead>
        <p className="text-xs text-ink-muted">The camera is fixed in this clip.</p>
      </section>
    );
  }
  const { draft, onChange } = cam;
  const layout = (patch: Partial<FacecamDraft["layout"]>) => onChange({ layout: { ...draft.layout, ...patch } });
  const hidden = !draft.layout.visible;
  const sync = syncDraft ?? draft.delayMs;
  return (
    <section className="space-y-3">
      <div className="flex items-center justify-between">
        <SectionHead>Camera</SectionHead>
        <Reset show={!cam.atDefault} onClick={cam.onReset} />
      </div>
      <CamRow label="Show">
        <Toggle checked={draft.layout.visible} disabled={busy} onChange={(visible) => layout({ visible })} />
      </CamRow>
      <CamRow label="Shape">
        <Segmented<CamShape>
          value={draft.layout.shape}
          disabled={busy || hidden}
          options={[
            { key: "rect", label: "Rectangle" },
            { key: "rounded", label: "Rounded" },
            { key: "circle", label: "Circle" },
          ]}
          onChange={(shape) => layout({ shape })}
        />
      </CamRow>
      <CamRow label="Mirror">
        <Toggle checked={draft.layout.mirror} disabled={busy || hidden} onChange={(mirror) => layout({ mirror })} />
      </CamRow>
      <CamRow label="9:16">
        <Toggle checked={cam.portrait} disabled={busy} onChange={cam.onPortrait} />
      </CamRow>
      {cam.portrait && cam.portraitLayout && (
        <PortraitTemplates layout={cam.portraitLayout} disabled={busy} onPick={cam.onPortraitLayout} />
      )}
      {cam.portrait && (
        <CamRow label="Safe zones">
          <Toggle checked={cam.safeZones} onChange={cam.onSafeZones} />
        </CamRow>
      )}
      <CamRow label="Sync">
        <div className={cn("flex w-44 items-center gap-2", (busy || hidden) && "pointer-events-none opacity-40")}>
          <Slider
            label="Sync"
            value={sync}
            min={-300}
            max={300}
            step={10}
            onChange={setSyncDraft}
            onRelease={() => setSyncDraft(null)}
            onCommit={(delayMs) => {
              setSyncDraft(null);
              onChange({ delayMs });
            }}
          />
          <span className="w-14 shrink-0 text-right font-mono text-xs text-ink-muted tabular-nums">
            {sync.toString().replace("-", "−")} ms
          </span>
        </div>
      </CamRow>
      {cam.canBake &&
        (baking ? (
          <ConfirmDelete
            question="Bake the camera into the clip?"
            confirmLabel="Bake"
            confirmTitle="The camera can no longer be moved in this clip."
            onConfirm={() => {
              setBaking(false);
              cam.onBake();
            }}
            onCancel={() => setBaking(false)}
          />
        ) : (
          <Button size="sm" variant="ghost" disabled={busy || cam.changed || !inTauri} onClick={() => setBaking(true)}>
            Free up space
          </Button>
        ))}
    </section>
  );
}

/** One click to a ready 9:16 layout; the preview adjusts it from there. */
function PortraitTemplates({
  layout,
  disabled,
  onPick,
}: {
  layout: PortraitLayout;
  disabled: boolean;
  onPick: (layout: PortraitLayout) => void;
}) {
  const current = templateOf(layout);
  return (
    <div className={cn("space-y-1.5", disabled && "pointer-events-none opacity-40")}>
      {PORTRAIT_TEMPLATES.map((template) => (
        <button
          key={template.key}
          title={template.title}
          onClick={() => onPick(applyTemplate(template.key, layout))}
          className={cn(
            "flex w-full items-center rounded-inner border px-3 py-2 text-left text-[13px] transition-colors",
            current === template.key ? "border-white/25 bg-elevated" : "border-line text-ink-muted hover:bg-elevated/60",
          )}
        >
          {template.label}
        </button>
      ))}
    </div>
  );
}

function CamRow({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-3">
      <span className="text-sm">{label}</span>
      {children}
    </div>
  );
}

function Reset({ show, onClick }: { show: boolean; onClick: () => void }) {
  if (!show) return null;
  return (
    <button
      onClick={onClick}
      className="text-xs text-ink-faint transition-colors hover:text-ink"
    >
      Reset
    </button>
  );
}

/** One track: mute it, hear it alone, set its level. */
function TrackRow({
  label,
  state,
  anySolo,
  onChange,
}: {
  label: string;
  state: TrackState;
  anySolo: boolean;
  onChange: (patch: Partial<TrackState>) => void;
}) {
  // Solo beats mute — with solo set anywhere, the others are silent no matter
  // what their own switch says.
  const silent = anySolo ? !state.solo : state.muted;

  return (
    <div
      className={cn(
        "rounded-inner bg-elevated p-3 transition-opacity",
        silent && "opacity-55",
      )}
    >
      <div className="flex items-center gap-2">
        <button
          aria-label={state.muted ? `Unmute ${label}` : `Mute ${label}`}
          aria-pressed={state.muted}
          onClick={() => onChange({ muted: !state.muted })}
          className={cn(
            "grid h-8 w-8 shrink-0 place-items-center rounded-pill transition-colors",
            state.muted
              ? "bg-live/20 text-live"
              : "bg-white/10 text-ink-muted hover:text-ink",
          )}
        >
          {state.muted ? (
            <svg viewBox="0 0 24 24" className="h-[18px] w-[18px]" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round">
              <path d="M4 9.5h3.5L12 5.5v13L7.5 14.5H4v-5Z" />
              <path d="M16 10l4 4M20 10l-4 4" strokeLinecap="round" />
            </svg>
          ) : (
            <IconSpeaker className="h-[18px] w-[18px]" />
          )}
        </button>

        <span className="min-w-0 flex-1 truncate text-sm">{label}</span>

        <button
          aria-pressed={state.solo}
          onClick={() => onChange({ solo: !state.solo })}
          className={cn(
            "shrink-0 rounded-pill px-2.5 py-1 text-xs font-medium transition-colors",
            state.solo
              ? "bg-accent text-white"
              : "bg-white/10 text-ink-faint hover:text-ink",
          )}
        >
          Solo
        </button>
      </div>

      <div className="mt-3 flex items-center gap-3">
        <Slider
          label={`Volume ${label}`}
          value={state.gainDb}
          min={MIN_DB}
          max={MAX_DB}
          step={0.5}
          onChange={(gainDb) => onChange({ gainDb })}
        />
        <span className="w-14 shrink-0 text-right font-mono text-xs text-ink-muted tabular-nums">
          {state.gainDb > 0 ? "+" : ""}
          {state.gainDb.toFixed(1)} dB
        </span>
      </div>
    </div>
  );
}

function clock(seconds: number): string {
  if (!Number.isFinite(seconds)) return "0:00";
  const total = Math.max(0, Math.floor(seconds));
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
}
