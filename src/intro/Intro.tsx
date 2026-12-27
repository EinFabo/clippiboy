import { useEffect, useRef, useState, type CSSProperties } from "react";
import { api, inTauri } from "@/lib/ipc";
import { cn } from "@/lib/cn";
import { Mark } from "@/components/ui/Logo";

/**
 * The intro on the first start of a version: the rendered logo over the
 * desktop, then the main window.
 *
 * public/intro/ident.webm is cut from the ident's transparent render (frames
 * 16–180 at 1.5 times the speed, a still while the name stands, then 180 back
 * to 96 as a rewind: the name slips behind the logo, the logo turns back and
 * comes to the middle). 60 frames a second, so nothing is shown unevenly.
 *
 * When it ends and the app is ready, the main window's box forms around the
 * logo, and the logo flies to its place in the title bar, turning into the
 * flat one on the way. The main window comes up under that, unseen, and the
 * box opens from the middle outwards onto it; the logo goes last, onto its
 * twin in the title bar.
 *
 * When the app is still loading, the main window's box forms around the logo
 * while the logo shrinks to the size of the start cover's, and the intro fades
 * into the start cover's turning logo.
 */

/** The ident's frame, in which everything below is placed. */
const STAGE = { w: 1920, h: 1080 };
/** Where the cut video lies in that frame. */
const VIDEO = { x: 288, y: 168, w: 1376, h: 720 };
/** The logo standing in the middle, at the start and the end. */
const DISC = { x: 958, y: 538, d: 540 };
/** Share of the window the ident takes, against filling it. */
const SIZE = 0.5;
/** Behind logo and name as they stand (312–1609 × 364–713 in the frame),
    with room around them; the blur in intro.css softens its edge. */
const GLOW = { left: 152, top: 214, width: 1617, height: 650 };
/** The glow is there while the name is: it comes out from behind the logo
    here (frame 136) and slips back from the rewind on. */
const NAME_S = 3.1;
const REWIND_S = 5.3;
/** The start cover's logo (`BusyCover`): 132 px, its disc 250 of 256. */
const LOGO_DISC_PX = (132 * 250) / 256;
/** The title bar's logo (`TitleBar`): 18 px, its middle 25 px from the left
    (px-3 and pl-1) and in the middle of the 40 px bar. */
const BAR_LOGO = { x: 25, y: 20, size: 18 };
/** As in intro.css. */
const BOX_MS = 560;
/** The logo's flight to the title bar, after the box has begun to form. */
const FLY_DELAY_MS = 120;
const FLY_MS = 900;
/** The main window, shown under the box, gets this to draw itself. */
const SHOW_MS = 300;
const FADE_MS = 360;
const OPEN_MS = 700;
/** A video that has not started by then is not going to. */
const START_LIMIT_MS = 4000;

type Phase = "play" | "name" | "rewind" | "box" | "fade" | "fly" | "landed" | "open";

const wait = (ms: number) => new Promise<void>((done) => window.setTimeout(done, ms));

function useViewport() {
  const measure = () => ({ w: window.innerWidth, h: window.innerHeight });
  const [size, setSize] = useState(measure);
  useEffect(() => {
    const update = () => setSize(measure());
    window.addEventListener("resize", update);
    return () => window.removeEventListener("resize", update);
  }, []);
  return size;
}

export function Intro() {
  const video = useRef<HTMLVideoElement>(null);
  const [phase, setPhase] = useState<Phase>("play");
  const [glow, setGlow] = useState(true);
  /** How the logo leaves at the very end: into the app, or into the start cover. */
  const [into, setInto] = useState<"app" | "cover">("app");
  const view = useViewport();
  const fit = Math.min(view.w / STAGE.w, view.h / STAGE.h);

  useEffect(() => {
    if (!inTauri) return;
    void api
      .introStatus()
      .then((status) => setGlow(status.glow))
      .catch(() => {});
  }, []);

  // The whole run. StrictMode (the dev build) mounts twice and unmounts in
  // between: the first mount's listeners go with it, and whatever it set going
  // is ignored after, so the second one runs the intro alone.
  useEffect(() => {
    const el = video.current!;
    let live = true;
    let over = false;

    const handOver = async () => {
      const ready = inTauri ? await api.introStatus().then((s) => s.mainReady, () => true) : false;
      setInto(ready ? "app" : "cover");
      if (inTauri) await api.introFinish().catch(() => {});
      await wait(SHOW_MS);
      setPhase("fade");
      await wait(FADE_MS);
      if (inTauri) await api.introClose().catch(() => {});
    };

    // The main window came up without the intro — its page was too late, or
    // the tray wanted the window: nothing more may play over it.
    const tooLate = async () => {
      if (!inTauri) return false;
      const running = await api.introStatus().then((s) => s.running, () => true);
      if (!running) await api.introClose().catch(() => {});
      return !running;
    };

    const ended = async () => {
      if (over || !live) return;
      over = true;
      if (await tooLate()) return;
      const ready = inTauri
        ? await api.introStatus().then((s) => s.mainReady, () => true)
        : !new URLSearchParams(location.search).has("cover");
      if (!ready) {
        setPhase("box");
        await wait(BOX_MS);
        await handOver();
        return;
      }
      setPhase("fly");
      await wait(FLY_DELAY_MS + FLY_MS);
      setPhase("landed");
      if (inTauri) await api.introFinish().catch(() => {});
      await wait(SHOW_MS);
      setPhase("open");
      await wait(OPEN_MS);
      if (inTauri) await api.introClose().catch(() => {});
    };

    // A video that cannot play holds nobody up: straight to the main window.
    const fail = () => {
      if (over || !live) return;
      over = true;
      void tooLate().then((late) => {
        if (!late) void handOver();
      });
    };

    const onTime = () => {
      const t = el.currentTime;
      const now: Phase = t >= REWIND_S ? "rewind" : t >= NAME_S ? "name" : "play";
      setPhase((was) => (was === "play" || was === "name" ? now : was));
    };
    const onEnded = () => void ended();
    const onPlaying = () => {
      if (inTauri && live) void api.introPlaying().catch(() => {});
    };
    el.addEventListener("timeupdate", onTime);
    el.addEventListener("ended", onEnded);
    el.addEventListener("error", fail);
    el.addEventListener("playing", onPlaying);
    const limit = window.setTimeout(() => {
      if (el.currentTime === 0) fail();
    }, START_LIMIT_MS);
    // A page that comes up after the main window did plays nothing at all.
    void tooLate().then((late) => {
      if (late) {
        over = true;
        return;
      }
      if (live) el.play().catch(fail);
    });

    return () => {
      live = false;
      el.removeEventListener("timeupdate", onTime);
      el.removeEventListener("ended", onEnded);
      el.removeEventListener("error", fail);
      el.removeEventListener("playing", onPlaying);
      clearTimeout(limit);
    };
  }, []);

  const boxed = phase === "box" || phase === "fade";
  const filled = phase === "fly" || phase === "landed" || phase === "open";
  const barScale = (BAR_LOGO.size * 250) / 256 / DISC.d;
  // Until the end: half the window, in its middle. Loading: the start cover's
  // logo size. Ready: the title bar's logo, where it sits.
  const transform = filled
    ? `translate(${BAR_LOGO.x - view.w / 2}px, ${BAR_LOGO.y - view.h / 2}px) scale(${barScale}) translate(${-DISC.x}px, ${-DISC.y}px)`
    : `translate(0px, 0px) scale(${boxed ? LOGO_DISC_PX / DISC.d : SIZE * fit}) translate(${-DISC.x}px, ${-DISC.y}px)`;
  /** The flat logo over the disc, in the stage's pixels. */
  const flat = (DISC.d * 256) / 250;

  return (
    <div className="fixed inset-0 overflow-hidden">
      {/* Loading: the main window's box, forming around the logo. */}
      {boxed && (
        <div
          className={cn("cb-intro-box absolute inset-0 bg-base", phase === "fade" && "cb-intro-out")}
          style={{ "--from": `${(DISC.d * SIZE * fit) / 2}px` } as CSSProperties}
        />
      )}

      {/* Ready: the box fills the window, the logo lands on it, and it all
          opens from the middle. */}
      {filled && (
        <div
          className={cn("cb-intro-fill absolute inset-0", phase === "open" && "is-open")}
          style={{ "--far": `${Math.hypot(view.w, view.h) / 2 + 2}px` } as CSSProperties}
        >
          <div
            className="cb-intro-box absolute inset-0 bg-base"
            style={{ "--from": `${(DISC.d * SIZE * fit) / 2}px` } as CSSProperties}
          />
          {phase !== "fly" && (
            // As the title bar has it, so the swap below cannot be seen.
            <Mark
              className="absolute h-[18px] w-[18px]"
              style={{ left: BAR_LOGO.x - BAR_LOGO.size / 2, top: BAR_LOGO.y - BAR_LOGO.size / 2 }}
            />
          )}
        </div>
      )}

      {/* The logo's middle sits in the window's middle, whatever the scale. */}
      <div
        className={cn("cb-intro-stage absolute left-1/2 top-1/2", filled && "is-flying")}
        style={{
          width: STAGE.w,
          height: STAGE.h,
          transformOrigin: "0 0",
          transform,
          visibility: phase === "landed" || phase === "open" ? "hidden" : undefined,
        }}
      >
        {glow && (
          <div
            className={cn("cb-intro-glow absolute", phase === "name" && "is-on")}
            style={GLOW}
          />
        )}
        <div
          className="absolute"
          style={{ left: VIDEO.x, top: VIDEO.y, width: VIDEO.w, height: VIDEO.h }}
        >
          <video
            ref={video}
            src="/intro/ident.webm"
            muted
            playsInline
            preload="auto"
            className={cn(
              "h-full w-full",
              phase === "fade" && (into === "app" ? "cb-intro-logo-out" : "cb-intro-out"),
              filled && "cb-intro-out-slow",
            )}
            style={{ transformOrigin: `${DISC.x - VIDEO.x}px ${DISC.y - VIDEO.y}px` }}
          />
        </div>
        {/* The flat logo, taking over from the render on the way. */}
        {filled && (
          <Mark
            className="cb-intro-flat absolute"
            style={{ left: DISC.x - flat / 2, top: DISC.y - flat / 2, width: flat, height: flat }}
          />
        )}
      </div>
    </div>
  );
}
