import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { ErrorBoundary } from "@/components/ErrorBoundary";
import { listen } from "@tauri-apps/api/event";
import { useEngine } from "./store";
import { inTauri } from "./lib/ipc";
import { useScrollingFlag } from "./lib/useScrollingFlag";
import { useFriends } from "./lib/friends";
// Pausiert einen Clip, sobald das Fenster in den Tray geht.
import "./lib/hidden";
import type { FocusClip } from "./lib/types";
import { TitleBar } from "./components/TitleBar";
import { NavBar, type Route } from "./components/NavBar";
import { Toasts } from "./components/Toasts";
import { ClipPicker, SharePicker, Transfers } from "./components/Share";
import { UpdateNotice } from "./components/UpdateNotice";
import { FfmpegNotice } from "./components/FfmpegNotice";
import { SpaceNotice } from "./components/SpaceNotice";
import { UsageNotice } from "./components/UsageNotice";
import { DiscordNotice } from "./components/DiscordNotice";
import { TextMenu } from "./components/TextMenu";
import { Setup } from "./components/Setup";
import { StartCover } from "./components/StartCover";
import { MenuProvider } from "./components/ui/Menu";
import { Dashboard } from "./routes/Dashboard";
import { Clips } from "./routes/Clips";
import { AudioMixer } from "./routes/AudioMixer";
import { Recording } from "./routes/Recording";
import { Friends } from "./routes/Friends";
import { Settings } from "./routes/settings";
import { OPEN_SETTINGS_EVENT } from "./lib/settingsLink";
import { OPEN_CLIP_EVENT } from "./lib/share";
import { whenViewerFree } from "./lib/viewerGuard";
import { selectsOwnText } from "./lib/dom";
import { SOLO_CLEAR_ATTEMPTS, soloToClear } from "./lib/audioRows";

export default function App() {
  const [route, setRoute] = useState<Route>("dashboard");
  /** A clip the console handed over, with the second it stood at: the gallery
   *  opens it there on arrival. */
  const [focusClip, setFocusClip] = useState<FocusClip | null>(null);
  const init = useEngine((s) => s.init);
  const scroller = useRef<HTMLElement>(null);
  useScrollingFlag(scroller);

  // Every page starts at the top, whatever the last one was scrolled to.
  useLayoutEffect(() => {
    scroller.current?.scrollTo(0, 0);
  }, [route]);

  useEffect(() => {
    void init();
  }, [init]);

  // Ctrl+A outside a text field never is the browser's select-all: it marked
  // the whole window blue and stayed that way. The gallery takes it for its
  // clips on its own page; everywhere else it simply does nothing.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "a" && !selectsOwnText(event.target)) {
        event.preventDefault();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // The Audio page has no Solo any more, and the core still honours it: a
  // source saved with it on would silence the others in every recording. Written
  // back as off, once per source.
  const sources = useEngine((s) => s.config.sources);
  const upsertSource = useEngine((s) => s.upsertSource);
  const attempts = useRef(new Map<string, number>());
  useEffect(() => {
    for (const source of soloToClear(sources, attempts.current)) {
      const id = source.id;
      attempts.current.set(id, (attempts.current.get(id) ?? 0) + 1);
      upsertSource({ ...source, solo: false }).then(
        // Through: never again, whatever the store shows afterwards.
        () => attempts.current.set(id, SOLO_CLEAR_ATTEMPTS),
        // Rejected: the count stays, so the next change retries up to the cap.
        () => {},
      );
    }
  }, [sources, upsertSource]);

  // `openSettings` from a link anywhere in the window. A page switch drops an
  // open clip viewer, so it is asked first (unapplied edits, a running save).
  useEffect(() => {
    const open = () => whenViewerFree(() => setRoute("settings"));
    window.addEventListener(OPEN_SETTINGS_EVENT, open);
    return () => window.removeEventListener(OPEN_SETTINGS_EVENT, open);
  }, []);

  // "Open ClippiBoy" after "Add <name> as friend" on the website: the core
  // brings the window up, the Friends page opens Add friend with the code in it.
  const addSeq = useFriends((s) => s.add?.seq ?? 0);
  useEffect(() => {
    if (addSeq > 0) whenViewerFree(() => setRoute("friends"));
  }, [addSeq]);

  // A clip to show in the gallery. On the gallery its own viewer is asked when
  // the hand-over arrives; from any other page the switch itself drops a viewer
  // open there (the Dashboard's), so that one is asked before the page goes.
  const routeNow = useRef(route);
  routeNow.current = route;
  const focusRef = useRef((clip: FocusClip) => {
    if (routeNow.current === "clips") setFocusClip(clip);
    else
      whenViewerFree(() => {
        setRoute("clips");
        setFocusClip(clip);
      });
  });

  // "Open" on a clip a friend sent, from the Friends page.
  useEffect(() => {
    const open = (event: Event) => {
      focusRef.current({ id: (event as CustomEvent<string>).detail, at: 0 });
    };
    window.addEventListener(OPEN_CLIP_EVENT, open);
    return () => window.removeEventListener(OPEN_CLIP_EVENT, open);
  }, []);

  // "Open in the app" from the console over the game: the core brings the
  // window up and says which clip was meant.
  useEffect(() => {
    if (!inTauri) return;
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    listen<FocusClip>("focus-clip", (event) => {
      focusRef.current(event.payload);
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  return (
    <MenuProvider>
      <div className="relative h-full overflow-hidden bg-base">
        {/* Violet gradient at the top — the signature of the reference design */}
        <div
          className="pointer-events-none absolute inset-x-0 top-0 h-[420px] opacity-90"
          style={{ background: "var(--hero-gradient)" }}
        />
        <TitleBar />
        <NavBar route={route} onNavigate={setRoute} />

        <main ref={scroller} className="relative h-full overflow-y-auto pt-24 pb-16">
          {/* Outside the keyed wrapper: it belongs to no page and should not
              replay its entrance on every tab switch. A card stands where the
              page's title would, as far below the pill, and the title follows
              a section gap under it: the page's header gives up the top
              padding that kept it off the pill. Without a card the wrapper is
              empty and hidden, and nothing moves. */}
          <div data-notices className="mx-auto w-full max-w-[1180px] px-8 pt-10 empty:hidden">
            <FfmpegNotice />
            <SpaceNotice />
            <UpdateNotice />
            <UsageNotice />
            <DiscordNotice onNavigate={setRoute} />
          </div>
          {/* Keyed on the route so the rise plays again on every change — the
              same trick the overlay uses to replay its card animation. The
              routes already unmount on a switch, so nothing is lost by it. */}
          <div
            key={route}
            className="cb-rise mx-auto w-full max-w-[1180px] px-8
              [[data-notices]:not(:empty)+&>*>header:first-child]:pt-6"
          >
            <ErrorBoundary key={route} onBack={() => setRoute("dashboard")}>
              {route === "dashboard" && <Dashboard onNavigate={setRoute} />}
              {route === "clips" && (
                <Clips
                  onNavigate={setRoute}
                  focus={focusClip}
                  onFocused={() => setFocusClip(null)}
                />
              )}
              {route === "audio" && <AudioMixer />}
              {route === "recording" && <Recording onNavigate={setRoute} />}
              {route === "friends" && <Friends />}
              {route === "settings" && <Settings />}
            </ErrorBoundary>
          </div>
        </main>
        <Toasts />
        <Transfers onFriendsPage={route === "friends"} />
        <SharePicker />
        <ClipPicker />
        <Setup />
        <StartCover />
        {/* Takes the WebView's own menu away and gives text fields one in the
            program's style. */}
        <TextMenu />
      </div>
    </MenuProvider>
  );
}
