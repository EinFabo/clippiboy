/**
 * The app's own banner for the website: the page's demo plays exactly what the
 * overlay window draws, not a copy of it.
 *
 *   npm run site-banner
 *
 * writes `site/banner.js` and `site/banner.css`. Both are committed — the page
 * is published as it lies in `site/`, without a build. Run it again after a
 * change to `src/overlay`.
 */
import "@/overlay/overlay.css";
import "@/styles/tokens.css";
import type { BannerEvent, OverlayBanner } from "@/lib/types";
import { Show } from "@/overlay/show";

/** As wide as the overlay window; a narrower place gets it smaller. */
const WIDTH = 416;
/** Long enough to see the C turn before it swings home. */
const SAVING_MS = 1100;
const STANDS_MS = 3500;

export interface Saved {
  detail: string;
  game: string;
  seconds: number;
  /** Address of the still. */
  picture: string;
}

/** The banner in `place`, a box the page has put where it belongs. */
export function banner(place: HTMLElement) {
  const stage = document.createElement("div");
  stage.className = "cb-stage";
  place.append(stage);

  const factor = () => Math.min(1, place.clientWidth / WIDTH);
  const fit = () => {
    stage.style.transform = `scale(${factor()})`;
  };
  fit();
  addEventListener("resize", fit);

  const show = new Show(stage, {
    now: () => performance.now(),
    byHand: false,
    scale: () => factor() * (window.devicePixelRatio || 1),
    picture: (path) => path ?? undefined,
  });

  const send = (event: BannerEvent, title: string, more: Partial<OverlayBanner>) =>
    show.show({
      event,
      title,
      detail: null,
      thumbPath: null,
      game: null,
      seconds: null,
      name: null,
      avatar: null,
      hotkey: null,
      count: null,
      emoji: null,
      offer: false,
      durationMs: STANDS_MS,
      brisk: false,
      corner: "topRight",
      ...more,
    });

  let timer = 0;
  return {
    /** Saving, then saved — as after the hotkey. */
    save({ detail, game, seconds, picture }: Saved) {
      clearTimeout(timer);
      send("clipSaving", "Saving clip…", { durationMs: 60_000 });
      timer = window.setTimeout(
        () => send("clipSaved", "Clip saved", { detail, game, seconds, thumbPath: picture }),
        SAVING_MS,
      );
    },
  };
}
