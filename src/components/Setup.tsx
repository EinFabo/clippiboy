import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import { useShallow } from "zustand/react/shallow";
import { useEngine } from "@/store";
import { Card } from "@/components/ui/Card";
import { Button } from "@/components/ui/Button";
import { Segmented, Toggle } from "@/components/ui/Controls";
import { Mark } from "@/components/ui/Logo";
import { IconFriends } from "@/components/icons";
import { cn } from "@/lib/cn";
import { rectOf } from "@/lib/monitorMap";
import { api, inTauri } from "@/lib/ipc";
import { TargetCard } from "@/routes/Recording";
import { QuickSetup, addQuickSources } from "@/routes/AudioMixer";
import { QUICK_PICKS, setupPicks, skipAddsSources, type QuickPicks } from "@/lib/quickSetup";
import { Hotkeys } from "@/routes/settings/Hotkeys";
import { hotkeyLabel, shownHotkey } from "@/lib/hotkeyText";
import { Row, screenChoice, USAGE_HINT } from "@/routes/settings/shared";
import { cancelSignIn, showSignInCard, startSignIn, useFriends, useFriendsExtra } from "@/lib/friends";

const STEPS = ["welcome", "heard", "screen", "audio", "hotkeys", "ready", "signin"] as const;
type StepName = (typeof STEPS)[number];

/** Answers to "Where did you hear about ClippiBoy?" — the server knows the same keys. */
const HEARD = [
  { key: "tiktok", label: "TikTok" },
  { key: "youtube", label: "YouTube" },
  { key: "discord", label: "Discord" },
  { key: "friend", label: "A friend" },
  { key: "reddit", label: "Reddit" },
  { key: "other", label: "Other" },
] as const;

const COUNT_WORDS: Record<number, string> = { 4: "Four", 5: "Five", 6: "Six" };

/** The clip length a first run starts at, in seconds. */
const FIRST_CLIP = "30";

/** Clip lengths offered in the last step, in seconds. */
const LENGTHS = ["30", "60", "90", "120", "180"] as const;
type Length = (typeof LENGTHS)[number];
const LENGTH_LABELS: Record<Length, string> = {
  "30": "0:30",
  "60": "1:00",
  "90": "1:30",
  "120": "2:00",
  "180": "3:00",
};

/**
 * Die Einrichtung beim ersten Start: Bildschirm, Ton, Hotkeys, Puffer.
 *
 * Jeder Schritt benutzt dasselbe Bauteil wie seine Seite in der App und wirkt
 * sofort — wer mittendrin abbricht, behält, was er schon eingestellt hat. Nur
 * der letzte Schritt sammelt erst und schreibt beim „Finish“ in einem Rutsch.
 *
 * Liegt unter der Titelleiste (`top-10`, `z-[45]`), damit das Fenster ziehbar
 * und schließbar bleibt — dieselbe Lehre wie beim Player (Punkt 5).
 */
export function Setup() {
  const {
    ready,
    config,
    targets,
    setupOpen,
    setSetupOpen,
    patchConfig,
    refreshTargets,
    refreshSources,
    bufferActive,
    toggleBuffer,
  } = useEngine(
    useShallow((s) => ({
      ready: s.ready,
      config: s.config,
      targets: s.targets,
      setupOpen: s.setupOpen,
      setSetupOpen: s.setSetupOpen,
      patchConfig: s.patchConfig,
      refreshTargets: s.refreshTargets,
      refreshSources: s.refreshSources,
      bufferActive: s.bufferActive,
      toggleBuffer: s.toggleBuffer,
    })),
  );
  const open = ready && (setupOpen || !config.setupDone);
  const [step, setStep] = useState(0);
  /** Seconds as text — a preset, or a length tuned in the settings. */
  const [length, setLength] = useState<string>("120");
  const [autoStart, setAutoStart] = useState(true);
  const [withWindows, setWithWindows] = useState(false);
  const [busy, setBusy] = useState(false);
  /**
   * The audio step's switches; its "Next" adds what they say. On, as on
   * first start, only over an empty list — see `setupPicks`.
   */
  const [picks, setPicks] = useState<QuickPicks>(QUICK_PICKS);
  /** The audio step was answered — with "Next" or with "Later". */
  const [audioDecided, setAudioDecided] = useState(false);
  /** The clip length as it was on opening, to tell "left alone" from "changed". */
  const [keptLength, setKeptLength] = useState("");
  /** Starts off: a switch already on is no consent. */
  const [usageStats, setUsageStats] = useState(false);
  /** The answer to "Where did you hear…", sent only with a yes at the end. */
  const [heardKey, setHeardKey] = useState<string | null>(null);
  /**
   * Only on the very first setup, and only when the download link did not
   * already say where someone came from.
   */
  const [askHeard, setAskHeard] = useState(false);
  /**
   * The last step, "Sign in with Discord" — only for someone not signed in
   * when the setup opened. Optional: an invite link from a friend counts only
   * at sign-in, so the step says so, and Skip ends the setup all the same.
   */
  const [askSignIn, setAskSignIn] = useState(false);
  const steps: readonly StepName[] = STEPS.filter(
    (s) => (s !== "heard" || askHeard) && (s !== "signin" || askSignIn),
  );

  // Fresh lists each time it opens: a screen or headset plugged in since start.
  // The choices of the last step start from what is configured now.
  useEffect(() => {
    if (!open) return;
    setStep(0);
    void refreshTargets();
    void refreshSources();
    // What a save really writes — a 3:00 buffer with 1:30 clips is a 1:30 clip.
    const clip = config.buffer.clipSeconds === 0
      ? config.buffer.seconds
      : Math.min(config.buffer.clipSeconds, config.buffer.seconds);
    const current = String(clip);
    // A length tuned in the settings stays as it is until a preset is picked.
    // A first run starts at half a minute: a whole two-minute buffer per clip
    // came out at 480p in "Copy for Discord" and took ~280 MB on disk.
    setLength(config.setupDone ? current : FIRST_CLIP);
    setKeptLength(current);
    setAutoStart(config.setupDone ? config.buffer.autoStart : true);
    // On for a first run, where the switch is in plain sight on the last step —
    // after a restart nothing was buffering until ClippiBoy was opened again.
    setWithWindows(config.setupDone ? config.autoStartWithWindows : true);
    setUsageStats(config.usageStats && config.usageStatsAsked);
    setHeardKey(null);
    setAskHeard(false);
    setAskSignIn(!useFriends.getState().signedIn);
    // Read as the setup opens: run again from About over sources set up, a
    // "Next" must not add the defaults beside them.
    setPicks(setupPicks(config.sources));
    setAudioDecided(false);
    if (!config.setupDone && inTauri) {
      void api
        .usageSource()
        .then((source) => {
          if (source !== null) return;
          setAskHeard(true);
          // Already past the welcome by now: the question slots in behind, and
          // the step on screen keeps its place instead of jumping back.
          setStep((current) => (current >= 1 ? current + 1 : current));
        })
        .catch(() => {});
    }
    // Only on opening — not every time the config changes underneath.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  if (!open) return null;

  const name = steps[step];
  const last = step === steps.length - 1;

  const heard = (key: string) => {
    setHeardKey(key);
    setStep(step + 1);
  };

  // Functional: the "heard" step can slot in while an add is still running.
  const next = async () => {
    if (name === "audio") {
      setBusy(true);
      try {
        await addQuickSources(picks);
      } finally {
        setBusy(false);
      }
      setAudioDecided(true);
    }
    setStep((current) => current + 1);
  };

  /**
   * Skipped on first start, the setup still leaves a ClippiBoy that records:
   * what its steps start with, taken unseen — the audio step's sources unless
   * that step was answered already, and the buffer starting by itself. Run
   * again from the settings, it only closes.
   */
  const skip = async () => {
    setSetupOpen(false);
    if (config.setupDone) return;
    setBusy(true);
    try {
      if (skipAddsSources(audioDecided, useEngine.getState().config.sources)) {
        await addQuickSources(picks);
      }
      // The usage switch was on the last step, unseen — so the notice still asks.
      // Start with Windows was there too, so it stays as it is; the first clip
      // length is only a default, so it applies.
      const buffer = useEngine.getState().config.buffer;
      await patchConfig({
        setupDone: true,
        buffer: { ...buffer, autoStart, clipSeconds: buffer.clipSeconds === 0 ? Number(FIRST_CLIP) : buffer.clipSeconds },
      });
    } finally {
      setBusy(false);
    }
  };

  const finish = async () => {
    setBusy(true);
    // Kept open past `setupDone` for the sign-in step behind.
    if (askSignIn) setSetupOpen(true);
    try {
      // Left alone, buffer and clip length stay exactly as they were — run
      // again from the settings, the setup must not undo a tuned buffer. A new
      // length is the clip's; the buffer only grows if it is shorter.
      const seconds = Number(length);
      const buffer =
        length === keptLength
          ? { ...config.buffer, autoStart }
          : {
              ...config.buffer,
              autoStart,
              seconds: Math.max(config.buffer.seconds, seconds),
              clipSeconds: seconds >= config.buffer.seconds ? 0 : seconds,
            };
      await patchConfig({
        setupDone: true,
        buffer,
        autoStartWithWindows: withWindows,
        usageStats,
        usageStatsAsked: true,
      });
      // Kept only now that someone said yes — the core counted nothing before.
      if (usageStats && heardKey !== null && inTauri) {
        void api.usageSetHeard(heardKey).catch(() => {});
      }
      if (!useEngine.getState().bufferActive) await toggleBuffer();
      // Done with the settings; the sign-in step still follows, if there is one.
      if (askSignIn) setStep((current) => current + 1);
      else setSetupOpen(false);
    } finally {
      setBusy(false);
    }
  };

  const monitors = targets.filter((t) => t.kind === "monitor");
  const rec = config.recording;
  const picked =
    rec.targetKind === "monitor"
      ? screenChoice(monitors, {
          monitor: rec.targetId,
          stableId: rec.targetStableId,
          follow: false,
        }).value
      : null;
  const shownSave = shownHotkey(config, "saveClip");
  const saveKey = hotkeyLabel(shownSave.value, shownSave.family) || null;

  return createPortal(
    <div data-fullview className="fixed inset-x-0 bottom-0 top-10 z-[45] overflow-y-auto bg-base">
      <div
        className="pointer-events-none absolute inset-x-0 top-0 h-[420px] opacity-90"
        style={{ background: "var(--hero-gradient)" }}
      />
      <div className="relative mx-auto flex min-h-full w-full max-w-[720px] flex-col px-8 py-8">
        <header data-tauri-drag-region className="flex items-center justify-between gap-4">
          <div className="flex items-center gap-1.5" aria-label={`Step ${step + 1} of ${steps.length}`}>
            {steps.map((s, i) => (
              <span
                key={s}
                className={cn(
                  "h-1.5 rounded-pill transition-all duration-200",
                  i === step ? "w-6 bg-white" : i < step ? "w-1.5 bg-white/60" : "w-1.5 bg-white/20",
                )}
              />
            ))}
          </div>
          {!last && name !== "ready" && (
            <Button size="sm" variant="ghost" disabled={busy} onClick={() => void skip()}>
              Skip setup
            </Button>
          )}
        </header>

        <div key={name} className="cb-rise mt-10 flex-1">
          {name === "welcome" && (
            <div className="flex flex-col items-center pt-8 text-center">
              <Mark className="h-24 w-24" />
              <h1 className="mt-6 text-[28px] font-semibold tracking-tight">Welcome to ClippiBoy</h1>
              <p className="mt-3 max-w-[460px] text-sm text-ink-muted">
                ClippiBoy keeps the last minutes of your game, so you can save the best moment
                after it happened. {COUNT_WORDS[steps.length - 1]} quick steps and you are set.
              </p>
            </div>
          )}

          {name === "heard" && (
            <Step title="Where did you hear about ClippiBoy?" hint="Helps us see what works. Optional.">
              <div className="grid grid-cols-3 gap-3">
                {HEARD.map(({ key, label }) => (
                  <button
                    key={key}
                    type="button"
                    onClick={() => heard(key)}
                    className="rounded-card border border-line bg-surface px-4 py-4 text-sm font-medium transition-colors hover:border-accent/60 hover:bg-elevated"
                  >
                    {label}
                  </button>
                ))}
              </div>
              <button
                type="button"
                onClick={() => setStep(step + 1)}
                className="mt-4 text-xs text-ink-faint underline-offset-2 hover:text-ink hover:underline"
              >
                Skip
              </button>
            </Step>
          )}

          {name === "screen" && (
            <Step title="Which screen do you play on?" hint="This is the screen ClippiBoy records.">
              <div className="grid grid-cols-2 gap-3">
                {monitors.map((t) => (
                  <TargetCard
                    key={t.id}
                    target={t}
                    picked={picked === t.id}
                    onPick={() =>
                      void patchConfig({
                        recording: {
                          ...rec,
                          targetKind: t.kind,
                          targetId: t.id,
                          targetStableId: t.stableId,
                          targetRect: rectOf(t),
                        },
                      })
                    }
                  />
                ))}
              </div>
              {monitors.length === 0 && (
                <p className="text-xs text-ink-faint">
                  No monitor found — ClippiBoy then takes the primary screen.
                </p>
              )}
            </Step>
          )}

          {name === "audio" && (
            <Step title="What should your clips sound like?" hint="Without an audio source your clips are silent.">
              <QuickSetup
                picks={picks}
                onPicks={setPicks}
                adding={busy}
                onPick={() => {
                  setAudioDecided(true);
                  setStep((current) => current + 1);
                }}
                pickLabel="Later, on the Audio page"
              />
              {config.sources.length > 0 && (
                <Card className="mt-4 divide-y divide-line">
                  {config.sources.map((source) => (
                    <div key={source.id} className="flex items-center justify-between gap-4 px-5 py-3">
                      <p className="truncate text-sm">{source.label}</p>
                      <span className="shrink-0 text-xs text-ink-faint">
                        {source.enabled ? "Recorded" : "Off"}
                      </span>
                    </div>
                  ))}
                </Card>
              )}
              {config.sources.length > 0 && (
                <p className="mt-3 text-xs text-ink-faint">
                  You can add, mute or separate sources any time on the Audio page.
                </p>
              )}
            </Step>
          )}

          {name === "hotkeys" && (
            <Step title="Your hotkeys" hint="It works everywhere, also in-game. Change it now or later.">
              <Hotkeys only="saveClip" />
              <p className="mt-3 text-xs text-ink-faint">More hotkeys in Settings</p>
            </Step>
          )}

          {name === "signin" && (
            <Step
              title="Sign in with Discord"
              hint="Optional. See who is playing and send clips to friends — an invite link from a friend counts once you sign in."
            >
              <SignInStep />
            </Step>
          )}

          {name === "ready" && (
            <Step title="Almost done" hint="How long a clip reaches back, and how ClippiBoy starts.">
              <BufferExplainer
                clip={Number(length)}
                buffer={
                  length === keptLength
                    ? config.buffer.seconds
                    : Math.max(config.buffer.seconds, Number(length))
                }
              />
              <Card className="mt-4 divide-y divide-line">
                <Row
                  label="Clip length"
                  hint={
                    isPreset(length)
                      ? "Saving a clip keeps this much of what just happened"
                      : `Now ${clock(Number(length))}, set in the settings. Saving a clip keeps this much of what just happened`
                  }
                >
                  <Segmented<Length>
                    value={isPreset(length) ? length : null}
                    options={LENGTHS.map((key) => ({ key, label: LENGTH_LABELS[key] }))}
                    onChange={setLength}
                  />
                </Row>
                <Row label="Start the buffer automatically">
                  <Toggle checked={autoStart} onChange={setAutoStart} />
                </Row>
                <Row label="Start with Windows" hint="Starts hidden in the tray">
                  <Toggle checked={withWindows} onChange={setWithWindows} />
                </Row>
                <Row label="Send anonymous usage stats" hint={USAGE_HINT}>
                  <Toggle checked={usageStats} onChange={setUsageStats} />
                </Row>
              </Card>
              <p className="mt-5 rounded-inner border border-line bg-elevated px-4 py-3 text-sm">
                {saveKey ? (
                  <>
                    Press <span className="font-semibold">{saveKey}</span> in-game to save a clip. A
                    banner confirms it.
                  </>
                ) : (
                  <>Save a clip from the tray or the dashboard — there is no hotkey for it yet.</>
                )}
              </p>
            </Step>
          )}
        </div>

        <footer className="mt-10 flex items-center justify-between">
          <Button
            variant="ghost"
            className={cn((step === 0 || name === "signin") && "invisible")}
            disabled={busy}
            onClick={() => setStep(step - 1)}
          >
            Back
          </Button>
          {name === "signin" ? (
            <SignInFooter onClose={() => setSetupOpen(false)} />
          ) : name === "ready" ? (
            <Button variant="primary" disabled={busy} onClick={() => void finish()}>
              {busy ? "Starting…" : bufferActive ? "Finish" : "Finish and start buffer"}
            </Button>
          ) : (
            <Button variant="primary" disabled={busy} onClick={() => void next()}>
              {step === 0 ? "Set up" : "Next"}
            </Button>
          )}
        </footer>
      </div>
    </div>,
    document.body,
  );
}

/** The last step's body: how the sign-in goes. Optional — Skip ends the setup as well. */
function SignInStep() {
  const signedIn = useFriends((s) => s.signedIn);
  const signingIn = useFriends((s) => s.signingIn);
  const me = useFriends((s) => s.me);
  const error = useFriendsExtra((s) => s.signInError);
  // The line below says why a sign-in failed — no toast as well.
  useEffect(showSignInCard, []);
  return (
    <Card className="flex flex-col items-center gap-3 px-8 py-8 text-center">
      <span className="grid h-14 w-14 place-items-center rounded-pill bg-[#5865f2]/15 text-[#8891f7]">
        <IconFriends className="h-7 w-7" />
      </span>
      {signedIn ? (
        <p className="text-sm font-semibold">Signed in{me ? ` as ${me.displayName}` : ""}</p>
      ) : signingIn ? (
        <>
          <p className="text-sm font-semibold">Waiting for Discord…</p>
          <div className="flex gap-2">
            <Button size="sm" variant="ghost" onClick={cancelSignIn}>
              Cancel
            </Button>
            <Button size="sm" onClick={startSignIn}>
              Open browser again
            </Button>
          </div>
        </>
      ) : (
        <>
          <Button variant="primary" onClick={startSignIn}>
            {error ? "Try again" : "Sign in with Discord"}
          </Button>
          {error && <p className="text-[13px] text-live">{error}</p>}
          <p className="text-xs text-ink-faint">ClippiBoy only reads your Discord name and picture.</p>
        </>
      )}
    </Card>
  );
}

/** The last step's button: Skip until signed in, then Done. */
function SignInFooter({ onClose }: { onClose: () => void }) {
  const signedIn = useFriends((s) => s.signedIn);
  return signedIn ? (
    <Button variant="primary" onClick={onClose}>
      Done
    </Button>
  ) : (
    <Button variant="ghost" onClick={onClose}>
      Skip
    </Button>
  );
}

function isPreset(length: string): length is Length {
  return (LENGTHS as readonly string[]).includes(length);
}

/** "1:30", "3:00". */
function clock(seconds: number): string {
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, "0")}`;
}

/**
 * What the buffer is, in one sentence and one bar: the last minutes always
 * ready, and the clip the latest part of them.
 */
function BufferExplainer({ clip, buffer }: { clip: number; buffer: number }) {
  const share = Math.min(1, clip / buffer);
  return (
    <Card className="p-5">
      <h3 className="text-sm font-semibold">How the buffer works</h3>
      <p className="mt-1 text-xs text-ink-muted">
        While the buffer runs, ClippiBoy keeps the last {clock(buffer)} of your screen and sound
        in memory — nothing is written to disk. Press save and the last {clock(clip)} of it become
        a clip, so the moment you just saw is never lost. Older footage simply rolls off.
      </p>
      <div className="mt-4">
        <div className="mb-1.5 flex justify-between text-xs text-ink-faint tabular-nums">
          <span>{clock(buffer)} ago</span>
          <span>now</span>
        </div>
        <div className="flex h-7 overflow-hidden rounded-inner border border-line bg-elevated">
          <div className="h-full" style={{ width: `${(1 - share) * 100}%` }} />
          <div
            className="grid h-full place-items-center bg-accent/30 text-xs font-medium text-ink transition-[width] duration-300"
            style={{ width: `${share * 100}%` }}
          >
            your clip · {clock(clip)}
          </div>
        </div>
        <p className="mt-2 text-xs text-ink-faint">
          The buffer length itself can be changed later on the Video page.
        </p>
      </div>
    </Card>
  );
}

function Step({
  title,
  hint,
  children,
}: {
  title: string;
  hint: string;
  children: React.ReactNode;
}) {
  return (
    <section>
      <h2 className="text-[22px] font-semibold tracking-tight">{title}</h2>
      <p className="mt-1 mb-6 text-sm text-ink-muted">{hint}</p>
      {children}
    </section>
  );
}
