import { Fragment, useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, events, fileUrl, inTauri } from "@/lib/ipc";
import { clipName, fileName, formatDuration, formatSize } from "@/lib/format";
import { titleToSave } from "@/lib/draft";
import { formatTimeLeft, recordingSecondsLeft } from "@/lib/recordingLeft";
import type {
  AppConfig,
  AudioSource,
  Clip,
  ConsoleStyle,
  EngineStatus,
  FacecamConfig,
  FriendUser,
  MarkerTimeline,
} from "@/lib/types";
import { camBox, startCamPreview } from "@/lib/facecam";
import { Outbox } from "@/lib/outbox";
import { changedFields, sourceWrite } from "@/lib/sourceWrite";
import { cn } from "@/lib/cn";
import { mockClips, mockConfig, mockInbox, mockMarkerTimeline } from "@/lib/mock";
import { useGrants } from "@/lib/useGrants";
import { useMarkSeen } from "@/lib/useMarkSeen";
import { newClipsLine } from "@/lib/inbox";
import { queuedNote } from "@/lib/waiting";
import { FRAME, playerKey, sliderOwns, typesText } from "@/lib/viewer";
import {
  IconArrowUpRight,
  IconAudio,
  IconCamera,
  IconClips,
  IconCopy,
  IconFlag,
  IconFriends,
  IconHeart,
  IconPencil,
  IconPlay,
  IconRecord,
  IconScissors,
  IconSearch,
  IconSend,
  IconTrash,
} from "@/components/icons";
import { ConfirmDelete } from "@/components/ui/ConfirmDelete";
import { LiveDot } from "@/components/ui/LiveDot";
import {
  PlayButton,
  Scrubber,
  Volume,
  clock,
  jump,
  useVolume,
} from "@/components/ui/PlayerControls";
import { AudioPanel, useLevelBars } from "./Audio";
import { Offers } from "./Offers";
import { FriendsPanel, SendTo } from "./Friends";
import { shareApi } from "@/lib/share";
import { useScrub } from "@/lib/useScrub";
import { discordMb, discordTooLong } from "@/lib/discord";
import { useFriends } from "@/lib/friends";
import { shownName, useStreamer } from "@/lib/streamer";
import { postLabel, useWebhook, webhookApi } from "@/lib/webhook";
import { TREND_SECONDS, TrendChart, useTrend } from "./Trend";
import { TROUBLE_LINES, TroubleStrip, troubles, useAudioTrouble } from "./Trouble";
import { useConsoleNav } from "./useNav";
import { clipMarkerSeconds, type Range } from "@/lib/markers";
import { MarkersPanel } from "./Markers";

/** How many clips the strip shows. Beyond that the window in the app is the
 *  better place — this is meant to be read at a glance mid-game. */
const RECENT = 6;

/** How long the way out runs before Rust hides the window — has to match the
 *  `[data-leaving]` rules in console.css. */
const CLOSE_MS = 160;

/** What the dock shows before the core has said anything — in the browser
 *  (`npm run dev`) it stays this way, so the layout can be worked on. */
const RESTING: EngineStatus = {
  bufferActive: true,
  bufferedSeconds: 96,
  bufferBytes: 214_000_000,
  droppedFrames: 0,
  encoder: "nvenc",
  rateControl: "quality",
  fps: 60,
  game: "ARC Raiders",
  gameSeconds: 4320,
  freeBytes: 44_000_000_000,
  recording: false,
  recordingSeconds: 0,
  recordingBytes: 0,
  recordingDiskBytes: 0,
  recordingRoomNeeded: null,
  screenFallback: null,
  cam: null,
  vcam: null,
  streamer: false,
  trouble: [],
  lowSpace: null,
};

type Panel = "clips" | "audio" | "perf" | "friends" | "markers" | null;

/** What the core sends with `console-opened` (`console::Layout`). */
interface OpenedPayload {
  bottomInset: number;
  scale: number;
  glow: boolean;
  style: ConsoleStyle;
  /** The page's size once the window has its own, in unzoomed pixels; 0 unknown. */
  width: number;
  height: number;
}

/**
 * Resolves once the page is the given size (to within two pixels), and then
 * two frames on, so the first frame drawn at that size is on screen. Gives up
 * after half a second — better a clipped rim than a console that never opens.
 */
function untilSized(width: number, height: number): Promise<void> {
  const fits = () =>
    !(width > 0 && height > 0) ||
    (Math.abs(window.innerWidth - width) <= 2 && Math.abs(window.innerHeight - height) <= 2);
  if (fits()) return Promise.resolve();
  return new Promise((resolve) => {
    const done = () => {
      window.removeEventListener("resize", check);
      window.clearTimeout(timer);
      requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
    };
    const check = () => {
      if (fits()) done();
    };
    const timer = window.setTimeout(done, 500);
    window.addEventListener("resize", check);
  });
}

/**
 * Die Spielzeit, wie sie unter dem Spielnamen steht.
 *
 * Nicht `formatDuration`: das liefert `1:12:34` und liest sich damit wie die
 * Länge eines Clips. Gefragt ist hier die Größenordnung, nicht die Sekunde —
 * niemand will beim Spielen wissen, dass es 1:12:34 sind.
 */
function sessionTime(seconds: number): string {
  if (seconds < 60) return "just started";
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes} min`;
  return `${Math.floor(minutes / 60)} h ${String(minutes % 60).padStart(2, "0")}`;
}

/**
 * Wie viele der Clips von heute sind.
 *
 * „Heute" heißt Kalendertag und nicht „in den letzten 24 Stunden": wer über
 * Mitternacht hinaus spielt, sieht die Zählung dabei umspringen. Das ist die
 * unangenehmere von zwei Antworten, aber die, die zu dem Wort passt — und die
 * andere hieße, die Sitzung zweimal zu erklären.
 */
function clipsToday(clips: Clip[]): number {
  const midnight = new Date();
  midnight.setHours(0, 0, 0, 0);
  const since = midnight.getTime();
  return clips.filter((clip) => clip.createdAt >= since).length;
}

/**
 * The console over the game.
 *
 * Rust shows, places and hides the window (`console.rs`); everything here is
 * content. Unlike the banner this window takes the focus, so it also owns
 * Escape: closing goes back through the core, because only the core can hand
 * the focus back to the game.
 */
export function Console() {
  const [status, setStatus] = useState<EngineStatus>(RESTING);
  /** Only for the bar's scale — the configured buffer length. */
  const [bufferLength, setBufferLength] = useState(120);
  /** Die eingestellte Bildrate — die gemessene allein sagt nichts. */
  const [targetFps, setTargetFps] = useState(60);
  /** How big the console is drawn and how much room the task bar wants. Both
   *  come from the core when the window is laid over the screen. */
  const [scale, setScale] = useState(1);
  const [bottomInset, setBottomInset] = useState(0);
  const [clips, setClips] = useState<Clip[]>(inTauri ? [] : mockClips.slice(0, RECENT));
  /** The buffer and its markers, for the Markers section — none without a
   *  buffer. Read on opening, on a new marker, and every second while the
   *  section is open (the bar moves on with the buffer). */
  const [timeline, setTimeline] = useState<MarkerTimeline | null>(
    inTauri ? null : mockMarkerTimeline(),
  );
  /** The Discord channel clips can be posted to, if one is connected. */
  const webhook = useWebhook();
  /** Die eingestellten Tonquellen — allein für den Warnstreifen. Der Kern
   *  meldet Fehler und Auffälligkeiten je Quellen-Id, und einen Namen dazu hat
   *  nur die Konfiguration. */
  const [sources, setSources] = useState<AudioSource[]>(inTauri ? [] : mockConfig.sources);
  /** The settings as the core last handed them here — read on opening, then
   *  each answer to a source write — with this console's writes still on
   *  their way on top. A row goes out with this copy's revision. */
  const configRef = useRef<AppConfig | null>(null);
  /** Changes made on a source's slider that wait out its brake, by id: shown
   *  over `configRef`, not yet sent. */
  const drafts = useRef(new Map<string, Partial<AudioSource>>());
  /** Source writes, one at a time, each on the answer to the one before. */
  const [outbox] = useState(
    () =>
      new Outbox<AppConfig>({
        shown: () => configRef.current,
        show: (config) => {
          configRef.current = config;
          setSources(config.sources.map((s) => ({ ...s, ...drafts.current.get(s.id) })));
        },
        read: () => api.getConfig(),
      }),
  );
  /** Clips von heute — die Zahl im Statusblock. */
  const [today, setToday] = useState(inTauri ? 0 : clipsToday(mockClips));
  /** Clips from friends not opened yet — the Inbox in the main window. */
  const [unseen, setUnseen] = useState(
    inTauri ? 0 : mockInbox(mockClips, window.location.search).filter((c) => c.unseen).length,
  );
  const [panel, setPanel] = useState<Panel>(null);
  /** Der Freunde-Knopf steht nur da, wenn es Freunde geben kann; die Zahl an
   *  ihm sind offene Anfragen, die man im Panel gleich annehmen kann.
   *  Clips from friends not opened yet count in it too. */
  const friendsSignedIn = useFriends((s) => s.signedIn);
  const friendRequests = useFriends((s) => s.lists.incoming.length);
  const friendsOnline = useFriends((s) => Object.keys(s.presence).length);
  const friendsHint = [
    ...(friendRequests > 0 ? [`${friendRequests} ${friendRequests === 1 ? "request" : "requests"}`] : []),
    ...(unseen > 0 ? [newClipsLine(unseen)] : []),
    `${friendsOnline} online`,
  ].join(" · ");
  /** Zählt jedes Öffnen. Das Fenster wird nur versteckt, die Seite bleibt
   *  geladen — ohne diesen Schlüssel liefe das Licht um das Dock (`cb-dock`)
   *  genau einmal pro Programmstart statt bei jedem Öffnen. */
  const [opened, setOpened] = useState(0);
  /** The panel that was just closed, kept on screen for as long as its way out
   *  runs. Without it a panel vanished between two frames. */
  const [leavingPanel, setLeavingPanel] = useState<Panel>(null);
  /** The console is on its way out: everything fades, and the core hides the
   *  window once that has played.
   *
   *  Startet in der App auf `true`, also „nicht auf dem Schirm". Das Fenster
   *  lebt zwischen den Öffnungen weiter, und was darin gezeichnet steht,
   *  während es versteckt ist, ist genau das, was beim nächsten `show()` für
   *  die ersten Bilder zu sehen ist — bevor `console-opened` überhaupt
   *  ankommt. Stand die Seite dabei fertig gezeichnet da, sah man das alte
   *  Dock kurz stehen und dann auffahren: das Zucken beim Öffnen. Im Browser
   *  (`npm run dev`) gibt es kein Fenster, das versteckt würde — dort steht
   *  die Konsole von Anfang an da. */
  const [closing, setClosing] = useState(inTauri);
  /** Der Clip im Player, als Id. Als Objekt wäre er nach jedem `loadClips()`
   *  veraltet — ein gerade geänderter Name oder Favorit stünde dann im Player
   *  noch alt da. */
  const [playingId, setPlayingId] = useState<string | null>(null);
  const [renaming, setRenaming] = useState<string | null>(null);
  const [confirming, setConfirming] = useState<string | null>(null);
  // Deleting takes the clip's share link down too — said in the question.
  // The clip the answer is about: a late one for another clip changes nothing.
  const [linkedClip, setLinkedClip] = useState<string | null>(null);
  /** Die Kachel, über der gerade die Freundeliste zum Senden liegt. */
  const [sendFor, setSendFor] = useState<string | null>(null);
  useEffect(() => {
    if (panel !== "clips") setSendFor(null);
  }, [panel]);
  const [busy, setBusy] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const noteTimer = useRef<number | null>(null);
  const panelTimer = useRef<number | null>(null);
  /** Guards the way out against a second Escape while it runs. */
  const closingRef = useRef(false);
  /** Counts openings, so a wait for the page's size that is overtaken — by a
   *  closing, or by the next opening — does not start a stale one. */
  const openTicket = useRef(0);
  /** Der ausstehende Aufruf am Ende des Wegs hinaus, zum Abbrechen. */
  const closeTimer = useRef<number | null>(null);
  /** Ob die Konsole in Bildschirmaufnahmen zu sehen ist — nur für den Satz
   *  unter dem Dock, der sonst etwas Falsches behauptet. */
  const [inCapture, setInCapture] = useState(false);
  /** What "Copy for Discord" aims at, from the setting "Discord upload limit". */
  const [discordTarget, setDiscordTarget] = useState(() => discordMb(undefined));
  /** Der violette Schein in den unteren Bildschirmecken. Kommt in der App
   *  ausschließlich aus `console-opened` — der Kern legt ihn dem Ereignis bei,
   *  mit dem die Konsole aufgeht, damit er im selben Bild steht wie alles
   *  andere. Im Browser (`npm run dev`) gibt es keinen Kern, dort ist er an,
   *  damit man ihn beim Bauen sieht. */
  const [glow, setGlow] = useState(!inTauri);
  /** Die Gestalt des Docks. Kommt denselben Weg wie `glow` und aus demselben
   *  Grund: das Fenster steht schon, wenn die Seite es erfährt, und ein Dock,
   *  das sich nach dem Aufgehen noch umbaut, hätte man gesehen. */
  const [style, setStyle] = useState<ConsoleStyle>("dock");

  /** Der Verlauf der letzten Minute (k07) und was der Kern gerade an Meldungen
   *  schickt (k02). Beide sammeln auch dann weiter, wenn die Konsole zu ist —
   *  das Fenster lebt ja, und die Ereignisse gehen an jedes. Genau darauf kommt
   *  es an: man macht die Konsole auf, *weil* eben etwas geruckelt hat, und
   *  findet den Einbruch dann noch vor. */
  const trend = useTrend(targetFps);
  const trendPush = trend.push;
  const trendRecord = trend.record;
  const trendCommit = trend.commit;
  /** The newest status that arrived while hidden; `begin()` shows it. */
  const latestStatus = useRef<EngineStatus | null>(null);
  const { errors: sourceErrors, warnings: sourceWarnings } = useAudioTrouble();
  /** Die Pegelbalken des Ton-Panels. Sie werden an React vorbei gezeichnet —
   *  warum, steht in `Audio.tsx`. */
  const levelBars = useLevelBars();

  /** Der laufende Clip, wie er zuletzt aus der Liste kam. Die Liste hält nur
   *  die letzten sechs: wird während des Zusehens einer gespeichert, fällt der
   *  sechste heraus — und ohne diesen Rückhalt fiele der Player mit ihm zu. */
  const kept = useRef<Clip | null>(null);
  const fresh = playingId ? (clips.find((c) => c.id === playingId) ?? null) : null;
  useEffect(() => {
    if (fresh) kept.current = fresh;
  }, [fresh]);
  const playing = playingId ? (fresh ?? kept.current) : null;
  // Played here counts as opened: a clip from a friend leaves the Inbox.
  useMarkSeen(playing);

  const say = useCallback((text: string) => {
    setNote(text);
    if (noteTimer.current) window.clearTimeout(noteTimer.current);
    noteTimer.current = window.setTimeout(() => setNote(null), 2600);
  }, []);

  /** Ob die Konsole gerade weg ist. Dann liest sie bei Änderungen nichts nach —
   *  jedes Öffnen lädt die Liste ohnehin neu (`begin`). */
  const hidden = useRef(inTauri);
  /** Die laufende Ladung, und ob währenddessen noch etwas geändert wurde.
   *  `clearGame` über viele Clips schickt ein `clips-changed` je Clip; daraus
   *  wird so eine Ladung plus höchstens eine danach, nicht eine je Clip. */
  const loading = useRef(false);
  const again = useRef(false);

  const loadClips = useCallback(async () => {
    if (!inTauri) return;
    if (loading.current) {
      again.current = true;
      return;
    }
    loading.current = true;
    try {
      do {
        again.current = false;
        // Die ganze Liste kommt ohnehin über die Brücke; die Zählung für den
        // Statusblock kostet deshalb nichts extra und braucht kein Backend.
        const all = await api.listClips();
        setClips(all.slice(0, RECENT));
        setToday(clipsToday(all));
        setUnseen(all.filter((clip) => clip.unseen === true).length);
      } while (again.current);
    } catch (err) {
      say(String(err));
    } finally {
      loading.current = false;
    }
  }, [say]);

  /** Nachlesen nach einer Änderung von außen — nur, solange man es sieht. */
  const refreshClips = useCallback(() => {
    if (!hidden.current) void loadClips();
  }, [loadClips]);

  const loadMarkers = useCallback(async () => {
    if (!inTauri) return;
    try {
      setTimeline(await api.markerTimeline());
    } catch {
      setTimeline(null);
    }
  }, []);

  /** Die Blende ist durch — jetzt darf der Kern das Fenster verstecken. Zwei
   *  Bilder Abstand, damit das letzte, leere Bild auch auf dem Schirm war:
   *  `animationend` sagt nur, dass es berechnet ist. Kommt zweimal (Ereignis
   *  und Notfall-Uhr), zählt das erste. */
  const finishClose = useCallback(() => {
    if (closeTimer.current === null) return;
    window.clearTimeout(closeTimer.current);
    closeTimer.current = null;
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        // Inzwischen weggetabbt: `console-closed` hat schon aufgeräumt, und ein
        // Aufruf jetzt zöge den Vordergrund von dort weg.
        if (closingRef.current) void api.closeConsole();
      }),
    );
  }, []);

  /** Out of the way first, hidden second. The window itself is hidden by the
   *  core, and that takes effect the same frame — so the whole console has to
   *  have left the screen before the call goes out.
   *
   *  Auf das Ende der Blende gewartet, nicht auf die Uhr. Eine Uhr über
   *  `CLOSE_MS` lief los, bevor die Blende überhaupt anfing (sie beginnt erst
   *  mit dem nächsten gezeichneten Bild), und ohne GPU kommen die Bilder nicht
   *  pünktlich — das Fenster verschwand bei gut zwei Dritteln der Blende. Die
   *  Uhr bleibt nur als Notnagel, falls `animationend` nie kommt (etwa bei
   *  reduzierter Bewegung). */
  const close = useCallback(() => {
    if (!inTauri || closingRef.current) return;
    closingRef.current = true;
    hidden.current = true;
    // An opening still waiting for the page's size (see `untilSized`) must not
    // start after this — its `begin()` would clear `closingRef` and bring the
    // console up after all.
    openTicket.current += 1;
    setClosing(true);
    closeTimer.current = window.setTimeout(finishClose, CLOSE_MS + 300);
  }, [finishClose]);

  useEffect(() => {
    if (!inTauri) return;
    void loadClips();
    void api.status().then(setStatus).catch(() => {});
    void api
      .getConfig()
      .then((config) => {
        setBufferLength(Math.max(1, config.buffer.seconds));
        setTargetFps(config.recording.fps);
        setScale(config.consoleScale);
        setInCapture(config.consoleInCapture);
        setDiscordTarget(discordMb(config.discordLimit));
        outbox.read(config);
      })
      .catch(() => {});
    const offs = [
      listen<EngineStatus>("engine-status", (e) => {
        if (hidden.current) {
          // Nobody sees it: park it instead of re-rendering the whole tree.
          latestStatus.current = e.payload;
          trendRecord(e.payload);
          return;
        }
        setStatus(e.payload);
        // Im selben Zuhörer, damit beide Änderungen in einem Rendern landen.
        trendPush(e.payload);
      }),
      listen<Clip>("clip-saved", () => refreshClips()),
      // A marker set with the console open shows at once.
      listen("markers-changed", () => {
        if (!hidden.current) void loadMarkers();
      }),
      // Gelöscht oder geändert, egal in welchem Fenster — auch die eigenen
      // Änderungen kommen hierüber zurück, sonst bliebe die Liste alt.
      events.onClipsChanged(() => refreshClips()),
      // Der Hotkey zum Schließen. Er geht über die Seite wie Escape, damit der
      // Weg hinaus gespielt wird, bevor der Kern das Fenster versteckt.
      listen("console-close-request", () => close()),
      // Gone from the screen — alt-tabbed away, or the game took the focus
      // back. It comes back as it opens, so everything standing goes now.
      listen("console-closed", () => {
        // Der Weg hinaus ist überholt, das Fenster ist schon weg. Bricht man
        // den ausstehenden Aufruf nicht ab, läuft er gleich noch los und zieht
        // über `restore_foreground()` den Vordergrund von dem weg, wohin
        // gerade getabbt wurde.
        if (closeTimer.current !== null) {
          window.clearTimeout(closeTimer.current);
          closeTimer.current = null;
        }
        closingRef.current = false;
        hidden.current = true;
        // Auf `true`, nie auf `false`. Auf `false` ließ es die
        // Eingangs-Animation auf einem Fenster wieder anlaufen, das gerade
        // verschwindet — mitten in der Ausgangs-Animation sprang das Dock
        // zurück, und das war das Zucken beim Raustabben.
        //
        // Stehenlassen war aber auch falsch: wer weggetabbt ist, hat nie
        // `closing` gesetzt, und die Seite blieb fertig gezeichnet hinter
        // einem versteckten Fenster liegen. Beim nächsten Öffnen stand genau
        // dieses alte Bild ein paar Frames lang da. Hier ist das Fenster schon
        // weg (der Kern versteckt es, bevor er das hier sendet), die Blende
        // sieht also niemand — sie hinterlässt nur eine leere Seite für das
        // nächste Mal.
        openTicket.current += 1;
        setClosing(true);
        setPanel(null);
        setLeavingPanel(null);
        setPlayingId(null);
        setRenaming(null);
        setConfirming(null);
      }),
      listen<OpenedPayload>("console-opened", (e) => {
        // On the very first opening the page is still the size the window was
        // created at, and only grows to the screen a few frames later. Started
        // any earlier, the way in is laid out against the small page and the
        // violet rim comes out cut off at its edge — that one time only. So
        // wait until the page is as large as the core says it will be. The page
        // is blank meanwhile (`closing` from the last closing), nobody sees the
        // wait. Every later opening finds the size already right and starts
        // at once.
        const ticket = ++openTicket.current;
        void untilSized(e.payload.width, e.payload.height).then(() => {
          if (ticket !== openTicket.current) return;
          begin(e.payload);
        });
      }),
      listen<OpenedPayload>("console-relayout", (e) => {
        // A settings or screen change while the console is up: take on the
        // new layout and nothing else. No `begin()` — the panel, the player
        // and the clip stay as they are. During the closing fade, or while
        // hidden, the next opening brings the layout anyway.
        if (closingRef.current || hidden.current) return;
        setScale(e.payload.scale || 1);
        setBottomInset(e.payload.bottomInset);
        setGlow(e.payload.glow);
        setStyle(e.payload.style);
        void api
          .getConfig()
          .then((config) => setInCapture(config.consoleInCapture))
          .catch(() => {});
      }),
    ];
    /** Everything an opening resets and takes on — once the page has its size. */
    function begin(payload: OpenedPayload) {
      closingRef.current = false;
      hidden.current = false;
      if (latestStatus.current) setStatus(latestStatus.current);
      latestStatus.current = null;
      trendCommit();
      setClosing(false);
      setOpened((n) => n + 1);
      setPanel(null);
      setLeavingPanel(null);
      setPlayingId(null);
      setRenaming(null);
      setConfirming(null);
      setScale(payload.scale || 1);
      setBottomInset(payload.bottomInset);
      // Der Schein kommt mit dem Ereignis, nicht aus dem `getConfig()`
      // darunter: der ist ein Aufruf über die Brücke und kommt erst ein paar
      // Bilder später zurück. Wurde er zwischendurch abgeschaltet, während
      // die Konsole zu war, sah man ihn genau so lange noch einmal
      // aufleuchten. Hier steht er im selben Rutsch wie `closing` — eine
      // Zeichnung, kein Nachziehen.
      setGlow(payload.glow);
      setStyle(payload.style);
      void loadClips();
      void loadMarkers();
      // The buffer length may have been changed in the app in the meantime;
      // this is the moment it takes hold.
      void api
        .getConfig()
        .then((config) => {
          setBufferLength(Math.max(1, config.buffer.seconds));
          setTargetFps(config.recording.fps);
          setInCapture(config.consoleInCapture);
          setDiscordTarget(discordMb(config.discordLimit));
          outbox.read(config);
        })
        .catch(() => {});
    }
    return () => {
      offs.forEach((off) => void off.then((fn) => fn()));
    };
  }, [loadClips, loadMarkers, refreshClips, trendPush, trendRecord, trendCommit, close, outbox]);

  /** Open something above the dock — a panel, or the player. The window is the
   *  screen and never changes size, so this is nothing but state. */
  const show = useCallback(
    (next: Panel, clipId: string | null = null) => {
      if (panelTimer.current) window.clearTimeout(panelTimer.current);
      // Von einem Panel direkt zum anderen: das alte bleibt stehen, solange
      // sein Weg hinaus läuft, und die beiden überlappen sich dabei. Vorher
      // wurde es in demselben Bild weggenommen, in dem das neue aufging — ein
      // harter Tausch, bei dem für einen Moment gar nichts dastand.
      //
      // Nicht beim Öffnen eines Clips aus der Clip-Liste heraus: da ist `next`
      // dasselbe Panel, und stehen bleibt ohnehin nichts, weil der Player an
      // die Stelle beider tritt.
      const crossing = panel !== null && next !== null && panel !== next;
      setLeavingPanel(crossing ? panel : null);
      if (crossing) {
        panelTimer.current = window.setTimeout(() => setLeavingPanel(null), CLOSE_MS);
      }
      setPanel(next);
      setPlayingId(clipId);
    },
    [panel],
  );

  const back = useCallback(() => {
    if (panelTimer.current) window.clearTimeout(panelTimer.current);
    // Held on screen until its way out has run; see `leavingPanel`.
    if (panel) {
      setLeavingPanel(panel);
      panelTimer.current = window.setTimeout(() => setLeavingPanel(null), CLOSE_MS);
    }
    setPanel(null);
    setPlayingId(null);
  }, [panel]);

  // The Markers section follows the buffer while it is open.
  useEffect(() => {
    if (panel !== "markers" || !inTauri) return;
    const timer = window.setInterval(() => {
      if (!hidden.current) void loadMarkers();
    }, 1000);
    return () => window.clearInterval(timer);
  }, [panel, loadMarkers]);
  const marked = (timeline?.markers.length ?? 0) > 0;
  // The last marker fell out of the buffer, or the buffer went off.
  useEffect(() => {
    if (panel === "markers" && !marked) back();
  }, [panel, marked, back]);

  // Escape backs out one step at a time, and closes the console at the end.
  // The controller's back button goes the same way (`useNav`).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      if (confirming) setConfirming(null);
      else if (renaming) setRenaming(null);
      else if (sendFor) setSendFor(null);
      else if (playing || panel) back();
      else close();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [playing, confirming, renaming, sendFor, panel, close, back]);

  // Steered with a controller while open — a ring over what can be pressed.
  useConsoleNav({
    live: () => !closingRef.current && !hidden.current,
    close,
    opened,
  });

  const run = async (what: string, job: () => Promise<unknown>) => {
    setBusy(what);
    try {
      await job();
    } catch (err) {
      say(String(err));
    } finally {
      setBusy(null);
    }
  };

  const rename = (clip: Clip, title: string | null) =>
    void run("rename", async () => {
      await api.updateClip(clip.id, { title, description: clip.description, game: clip.game });
      say("Renamed");
    });

  /** Direkt an einen Freund — Annehmen und Fortschritt laufen danach im
   *  Kern und in den Karten des Hauptfensters, hier reicht ein Satz. */
  const sendTo = (clip: Clip, friend: FriendUser) =>
    run(`send-${clip.id}`, async () => {
      setSendFor(null);
      const sent = await shareApi.send(clip.id, friend.id);
      const who = shownName(friend.displayName, useStreamer.getState().active);
      say(sent === "queued" ? queuedNote(who, 1) : `Asked ${who}`);
    });

  const saveClip = () =>
    run("clip", async () => {
      await api.saveClip();
      say("Clip saved");
    });
  const record = () =>
    run("rec", async () => {
      const running = await api.toggleRecording();
      say(running ? "Recording" : "Recording saved");
    });
  const shot = () =>
    run("shot", async () => {
      await api.takeScreenshot();
      say("Screenshot saved");
    });
  const saveRange = (range: Range) =>
    run("range", async () => {
      await api.saveMarkedRange(range.from, range.to);
      say("Clip saved");
    });

  /** Eine Tonquelle ändern: lauter, leiser, stumm.
   *
   *  Die Anzeige folgt sofort, der Kern mit einer kurzen Bremse. Der Grund
   *  steht in `state.rs`: `upsert_source` geht über `replace_config`, und das
   *  richtet die Tonquellen neu aus **und** schreibt die Konfiguration auf die
   *  Platte. Am Regler gezogen wären das zwanzig Plattenschreiber die Sekunde,
   *  über einem laufenden Spiel. Das Stummschalten ist ein einzelner Klick und
   *  geht ohne Bremse durch — dort soll nichts hinterherhinken.
   *
   *  Je Quelle eine eigene Bremse, nicht eine gemeinsame: sonst verschluckte
   *  ein Griff an der zweiten Quelle den noch ausstehenden Stand der ersten.
   *
   *  The core's answers are taken (`outbox`): one write at a time, so no late
   *  answer lands on a newer slider path, and what waits — a draft under the
   *  brake, a queued write — stays on top. That way the console also learns
   *  of a change made to a row in the main window, and sends only the fields
   *  changed here, with the revision of the copy it built them on: a click on
   *  mute no longer takes back the level the main window just set. */
  const sourceTimers = useRef(new Map<string, number>());
  const changeSource = useCallback(
    (next: AudioSource, now = false) => {
      if (!inTauri) {
        setSources((prev) => prev.map((s) => (s.id === next.id ? next : s)));
        return;
      }
      const row = configRef.current?.sources.find((s) => s.id === next.id);
      if (!row) return;
      const draft = drafts.current.get(next.id);
      drafts.current.set(next.id, { ...draft, ...changedFields({ ...row, ...draft }, next) });
      setSources((prev) => prev.map((s) => (s.id === next.id ? next : s)));
      const timers = sourceTimers.current;
      const running = timers.get(next.id);
      if (running) window.clearTimeout(running);
      const send = () => {
        timers.delete(next.id);
        const fields = drafts.current.get(next.id);
        drafts.current.delete(next.id);
        const shown = configRef.current?.sources.find((s) => s.id === next.id);
        if (!fields || !shown) return;
        void outbox.push(
          sourceWrite(
            { ...shown, ...fields },
            shown,
            (row, revision) => api.updateAudioSource(row, revision),
            (err) => {
              say(String(err));
              return true;
            },
          ),
        );
      };
      if (now) send();
      else timers.set(next.id, window.setTimeout(send, 150));
    },
    [say, outbox],
  );

  const buffered = status.bufferActive ? status.bufferedSeconds : 0;
  const share = Math.min(1, buffered / bufferLength);

  /** Die Sitzungszeile unter dem Spielnamen. Jedes Stück fällt für sich weg,
   *  wenn es nichts zu sagen hat: kein Spiel keine Spielzeit, kein Clip keine
   *  Zählung, kein lesbares Laufwerk kein freier Platz. */
  const recordingLeft = status.recording
    ? recordingSecondsLeft(
        status.freeBytes,
        status.recordingDiskBytes,
        status.recordingRoomNeeded ?? null,
        status.recordingSeconds,
      )
    : null;
  const session = [
    status.gameSeconds !== null ? sessionTime(status.gameSeconds) : null,
    today > 0 ? `${today} ${today === 1 ? "clip" : "clips"} today` : null,
    // While recording, how long it can still go says more than the free room.
    recordingLeft !== null
      ? formatTimeLeft(recordingLeft)
      : status.freeBytes !== null
        ? `${formatSize(status.freeBytes)} free`
        : null,
  ]
    .filter(Boolean)
    .join(" · ");

  /** Was gerade schiefläuft, für den Streifen über dem Dock. */
  const trouble = troubles({
    status,
    sources,
    errors: sourceErrors,
    warnings: sourceWarnings,
    droppedRecently: trend.dropped,
  });

  /** Die Zeile unter der Bildrate. Sie sagt nicht mehr nur, wie es *jetzt*
   *  steht, sondern wann es zuletzt nicht so stand — dafür ist der Verlauf da. */
  const fpsHint = () => {
    if (!status.bufferActive) return "Buffer off";
    if (trend.dipAgo === 0) return `of ${targetFps} · dropping right now`;
    if (trend.dipAgo !== null) return `of ${targetFps} · dipped ${trend.dipAgo} s ago`;
    // „gemessen" allein stand hier und las sich wie „so schnell läuft deine
    // Aufnahme". Gemeint ist etwas anderes: wie oft sich das Bild wirklich
    // geändert hat. Die Aufnahme läuft immer auf der eingestellten Rate — steht
    // das Bild still, wiederholt die Pipeline das letzte, und genau die fehlen.
    return status.fps >= targetFps - 1
      ? `of ${targetFps} · full rate`
      : `of ${targetFps} · picture stood still`;
  };

  /** Ein Panel, wie es über dem Dock steht.
   *
   *  Als Funktion und nicht als zwei Blöcke im Baum, weil beim Wechsel zwei
   *  davon gleichzeitig dastehen — das gehende und das kommende. Welches oben
   *  liegt, entscheidet dann die Reihenfolge im DOM, und die muss dieselbe
   *  sein, egal in welche Richtung gewechselt wird. Als feste Blöcke hätte
   *  der Weg von den Clips zur Leistung anders ausgesehen als der Rückweg,
   *  weil dort mal das eine und mal das andere weiter unten stand. */
  const sheetFor = (which: Exclude<Panel, null>, leaving: boolean) =>
    which === "clips" ? (
      <Sheet title="Recent clips" hint="Click to play · Esc to go back" leaving={leaving}>
        {clips.length === 0 ? (
          <p className="px-2 py-8 text-center text-sm text-ink-muted">
            Nothing recorded yet.
          </p>
        ) : (
          <div className="grid grid-cols-3 gap-3">
            {clips.map((clip) => (
              <article key={clip.id} className="relative">
                <button
                  onClick={() => void show("clips", clip.id)}
                  className="cb-tile group relative block aspect-video w-full overflow-hidden rounded-inner bg-gradient-to-br from-accent-deep/40 to-black"
                  data-nav-default={clip === clips[0] || undefined}
                  data-nav-id={`tile-${clip.id}`}
                  aria-label={`${clip.screenshot ? "Open" : "Play"}: ${clipName(clip)}`}
                >
                  {clip.thumbPath && (
                    <img
                      src={`${fileUrl(clip.thumbPath)}?v=${clip.sizeBytes}`}
                      alt=""
                      className="h-full w-full object-cover"
                    />
                  )}
                  {/* What the tile does, said only while the mouse is on it —
                      standing there permanently it would be six marks over
                      six pictures. */}
                  <span className="absolute inset-0 grid place-items-center bg-black/35 opacity-0 transition-opacity duration-150 group-hover:opacity-100 group-data-[nav-focus]:opacity-100">
                    <span className="grid h-10 w-10 place-items-center rounded-pill bg-white/15 backdrop-blur-sm">
                      {clip.screenshot ? (
                        <IconSearch className="h-5 w-5" />
                      ) : (
                        <IconPlay className="h-5 w-5" />
                      )}
                    </span>
                  </span>
                  <span className="absolute inset-x-2 bottom-2 flex items-center justify-between gap-2 text-[11px] font-semibold">
                    <span className="rounded-pill bg-black/60 px-2 py-0.5">
                      {clip.screenshot
                        ? `${clip.width} × ${clip.height}`
                        : formatDuration(clip.durationMs)}
                    </span>
                    <span className="rounded-pill bg-black/60 px-2 py-0.5">
                      {formatSize(clip.sizeBytes)}
                    </span>
                  </span>
                  {clip.recording && (
                    <span className="absolute left-2 top-2 rounded-pill bg-black/60 p-1 text-live">
                      <IconRecord className="h-3 w-3" />
                    </span>
                  )}
                </button>

                {renaming === clip.id ? (
                  <RenameInput
                    clip={clip}
                    id={`rename-${clip.id}`}
                    onDone={(title) => {
                      setRenaming(null);
                      if (title !== undefined) rename(clip, title);
                    }}
                    className="mt-2 w-full rounded-inner border border-line bg-base px-2 py-1 text-sm"
                  />
                ) : (
                  <p className="mt-2 truncate text-sm font-medium">{clipName(clip)}</p>
                )}

                <div className="mt-1 flex items-center gap-1">
                  {confirming === clip.id ? (
                    <ConfirmDelete
                      origin="left"
                      question={linkedClip === clip.id ? "Delete with its link?" : undefined}
                      onConfirm={() => {
                        setConfirming(null);
                        void run("delete", async () => {
                          await api.deleteClip(clip.id);
                          say("Deleted");
                        });
                      }}
                      onCancel={() => setConfirming(null)}
                    />
                  ) : (
                    <>
                      <Tool
                        label="Copy to clipboard"
                        onClick={() =>
                          run("copy", async () => {
                            await api.copyClipFile(clip.id);
                            say("Copied — Ctrl+V in Discord");
                          })
                        }
                      >
                        <IconCopy className="h-4 w-4" />
                      </Tool>
                      <Tool
                        label={
                          clip.screenshot
                            ? `Under ${discordTarget} MB and copy`
                            : discordTooLong(clip, discordTarget)
                              ? `Too long for ${discordTarget} MB`
                              : `Shrink to ${discordTarget} MB and copy`
                        }
                        disabled={discordTooLong(clip, discordTarget)}
                        busy={busy === `discord-${clip.id}`}
                        onClick={() =>
                          run(`discord-${clip.id}`, async () => {
                            await (clip.screenshot
                              ? api.exportShotForDiscord(clip.id, discordTarget)
                              : api.exportForDiscord(clip.id, discordTarget));
                            say(`${discordTarget} MB · copied`);
                          })
                        }
                      >
                        <span className="text-[11px] font-bold">{discordTarget}</span>
                      </Tool>
                      <Tool
                        label="Send to a friend"
                        navId={`send-${clip.id}`}
                        busy={busy === `send-${clip.id}`}
                        onClick={() => setSendFor(clip.id)}
                      >
                        <IconSend className="h-4 w-4" />
                      </Tool>
                      {webhook.connected && (
                        <Tool
                          label={postLabel(webhook, clip.id)}
                          busy={webhook.posting.includes(clip.id)}
                          onClick={() =>
                            run(`post-${clip.id}`, async () => {
                              await webhookApi.post(clip.id);
                              say(`Posting to ${webhook.guild ?? "Discord"}…`);
                            })
                          }
                        >
                          <IconArrowUpRight className="h-4 w-4" />
                        </Tool>
                      )}
                      <Tool
                        label={clip.favorite ? "Remove from favorites" : "Favorite"}
                        onClick={() =>
                          run("fav", async () => {
                            await api.setClipFavorite(clip.id, !clip.favorite);
                            // Wie im Hauptfenster: mit dem Herz wandert die Datei
                            // gleich in ihren Ordner. Nicht, solange sie hier
                            // läuft — das Verschieben risse die Wiedergabe ab.
                            // Spielt das Hauptfenster sie gerade, scheitert das
                            // leise, und dessen Player holt es beim Schließen nach.
                            if (playingId !== clip.id) await api.fileClip(clip.id);
                          })
                        }
                      >
                        <IconHeart
                          filled={clip.favorite}
                          className={cn("h-4 w-4", clip.favorite && "text-live")}
                        />
                      </Tool>
                      <Tool label="Rename" keys navId={`rename-${clip.id}`} onClick={() => setRenaming(clip.id)}>
                        <IconPencil className="h-4 w-4" />
                      </Tool>
                      <Tool
                        label="Delete"
                        navId={`delete-${clip.id}`}
                        onClick={() => {
                          setConfirming(clip.id);
                          setLinkedClip(null);
                          if (inTauri) {
                            void api
                              .linkExists(clip.id)
                              .then((has) => has && setLinkedClip(clip.id))
                              .catch(() => {});
                          }
                        }}
                        danger
                      >
                        <IconTrash className="h-4 w-4" />
                      </Tool>
                    </>
                  )}
                </div>
                {sendFor === clip.id && (
                  <SendTo clip={clip} onSend={sendTo} onClose={() => setSendFor(null)} />
                )}
              </article>
            ))}
          </div>
        )}
      </Sheet>
    ) : which === "friends" ? (
      <Sheet
        title="Friends"
        hint={friendsHint}
        leaving={leaving}
      >
        <FriendsPanel latest={clips[0] ?? null} unseen={unseen} onSend={sendTo} onError={say} />
      </Sheet>
    ) : which === "markers" ? (
      <Sheet title="Markers" hint="Pick one · drag the ends" leaving={leaving}>
        {timeline && (
          <MarkersPanel timeline={timeline} busy={busy === "range"} onSave={saveRange} />
        )}
      </Sheet>
    ) : which === "audio" ? (
      <Sheet
        title="Audio"
        hint="Applies from the next clip"
        leaving={leaving}
      >
        <AudioPanel sources={sources} bars={levelBars} onChange={changeSource} />
      </Sheet>
    ) : (
      <Sheet
        title="Performance"
        hint={`The last ${TREND_SECONDS} seconds`}
        leaving={leaving}
      >
        {/* Der Verlauf steht über den Zahlen, nicht darunter: er beantwortet
            die Frage, mit der man das Panel aufmacht — war da eben was? Die
            Kacheln sagen dann, was es war. */}
        {trend.samples.length > 1 ? (
          <figure className="cb-trend-box mb-3">
            <TrendChart samples={trend.samples} targetFps={targetFps} />
            <figcaption className="mt-1 flex justify-between text-[11px] text-ink-faint">
              <span>{TREND_SECONDS} s ago</span>
              <span>{targetFps} fps · red: dropped</span>
              <span>now</span>
            </figcaption>
          </figure>
        ) : (
          <p className="mb-3 text-xs text-ink-faint">
            The chart fills up — one reading per second.
          </p>
        )}
        <div className="grid grid-cols-4 gap-3">
          <Stat label="FPS" value={status.fps.toFixed(0)} hint={fpsHint()} />
          <Stat
            label="Dropped"
            // Der Zählerstand aus dem Status steht seit dem Start der Pipeline
            // da und wächst nur. Hier zählt, was gerade fehlt — der Rest steht
            // in der Zeile darunter.
            value={String(trend.dropped)}
            hint={
              trend.dropped > 0
                ? `in the last minute · ${status.droppedFrames} total`
                : status.droppedFrames > 0
                  ? `none lately · ${status.droppedFrames} total`
                  : "none"
            }
            bad={trend.dropped > 0}
          />
          <Stat
            label="Encoder"
            value={(status.encoder ?? "—").toUpperCase()}
            hint={status.rateControl === "quality" ? "constant quality" : "constant bitrate"}
          />
          <Stat
            label="Buffer"
            value={formatSize(status.bufferBytes)}
            hint={`${Math.round(buffered)} s in memory`}
          />
        </div>
      </Sheet>
    );

  /** Was über dem Dock steht. Beim Wechsel sind es zwei: das gehende Panel
   *  zuerst, das kommende danach. */
  const stack: { which: Exclude<Panel, null>; leaving: boolean }[] = [];
  if (leavingPanel && leavingPanel !== panel) {
    stack.push({ which: leavingPanel, leaving: true });
  }
  if (panel) stack.push({ which: panel, leaving: false });

  return (
    // Kein Schleier über dem Spiel: was nicht die Konsole ist, bleibt
    // unverändertes Spiel. Dock und Panels tragen ihre Lesbarkeit selbst, als
    // fast deckende dunkle Fläche — siehe `.cb-dock` und `.cb-glass`.
    //
    // A click on the empty room around the console closes what is open — a
    // panel first, then the console itself. `currentTarget` keeps it to the
    // empty part: a click that landed on the dock or a panel has already been
    // dealt with by the thing it hit.
    <div
      onPointerDown={(event) => {
        if (event.target !== event.currentTarget) return;
        if (playing || panel) back();
        else close();
      }}
      className="fixed inset-0 select-none overflow-hidden text-ink"
    >
      {/* Der Schein aus den unteren Ecken. Steht mit Absicht vor und außerhalb
          von `.cb-ui`: dahinter, weil er hinter allem Bedienbaren liegen soll,
          und außerhalb, weil `.cb-ui` die Größeneinstellung als `zoom` trägt —
          darin gerechnet wüchse der Verlauf bei Größe 1,6 aus dem Bild heraus,
          statt in den Ecken des Bildschirms zu sitzen, die er meint. */}
      {glow && <div className="cb-glow" data-leaving={closing} />}
      {/* The cam above the glow, which would tint it, and below everything
          that follows — the player, the dock and the panels cover it. No
          z-index on any of them: the order here is the stacking order. */}
      <CamTile opened={opened} closing={closing} inCapture={inCapture} />
      {/* Clips von Freunden, oben und außerhalb von `.cb-ui`: mit dem Dock hat
          die Frage nichts zu tun, und sie soll nicht mitzoomen. */}
      <Offers onError={say} />

      {/* Everything that is operated. The size setting zooms this and nothing
          else — see the head of console.css. `--inset` hangs off it too, so the
          dock keeps clear of the task bar. */}
      <div
        className="cb-ui"
        data-style={style}
        // Nur für den Ring: der steht mitten im Bild, und der Player nimmt
        // sich das ganze Fenster. Die beiden lägen übereinander, also tritt
        // der Ring zurück, solange ein Clip läuft. Die Leiste unten hat das
        // Problem nicht, der Player endet über ihr.
        data-playing={playing ? "true" : "false"}
        // Ebenfalls nur für den Ring: der steht in der Mitte, bis etwas
        // aufgeht, und rückt dann zur Seite, um dem Panel Platz zu machen.
        // `panel` und nicht `panel ?? leavingPanel`: beim Zumachen soll er
        // gleich zurückwandern, während das Panel noch abblendet — zuerst
        // Platz schaffen, dann hinlegen, und umgekehrt.
        data-panel={panel ? "open" : "closed"}
        // Wie viele Zeilen der Warnstreifen über dem Dock gerade belegt. Die
        // Notiz („Clip gespeichert") steht darüber und rückt um genau so viel
        // nach oben — siehe `--warn-lift` in console.css.
        data-warn={Math.min(trouble.length, TROUBLE_LINES)}
        data-leaving={closing}
        // Das Ende der eigenen Blende, nicht das eines Kindes — die blubbern
        // hier ebenfalls hoch.
        onAnimationEnd={(event) => {
          if (
            closing &&
            event.target === event.currentTarget &&
            event.animationName === "cb-fade-out"
          ) {
            finishClose();
          }
        }}
        style={
          {
            "--cb-scale": String(scale),
            "--inset": `${bottomInset}px`,
          } as React.CSSProperties
        }
      >
        {/* The player is the one thing that wants room, so it takes the whole
            window — everything else steps aside while it runs. */}
        {playing && (
          <ClipStage
            clip={playing}
            renaming={renaming === playing.id}
            onRenaming={(on) => setRenaming(on ? playing.id : null)}
            onRename={(title) => {
              setRenaming(null);
              if (title !== undefined) rename(playing, title);
            }}
            onClose={back}
            onOpenInApp={(at) => {
              const id = playing.id;
              if (inTauri) void api.showClipInApp(id, at).catch((err) => say(String(err)));
            }}
            onCopy={() =>
              run("copy", async () => {
                await api.copyClipFile(playing.id);
                say("Copied — Ctrl+V in Discord");
              })
            }
          />
        )}

        {/* Beim Wechsel stehen beide übereinander: das gehende zuerst, damit
            das kommende darüber liegt. Der Schlüssel ist das Panel selbst —
            ohne ihn nähme React denselben Kasten für beide und die
            Animation liefe gar nicht erst an. */}
        {!playing &&
          stack.map(({ which, leaving }) => (
            <Fragment key={which}>{sheetFor(which, leaving)}</Fragment>
          ))}

        {note && (
          // Über dem Dock, wo der Klick war — außer der Player steht da, denn
          // dann läge die Notiz genau auf der Schaltfläche, die sie
          // beantwortet. Dann oben.
          <div
            className={cn(
              "cb-note-slot pointer-events-none absolute left-1/2 -translate-x-1/2",
              playing
                ? "top-8"
                : "bottom-[calc(var(--inset,0px)+11rem+var(--warn-lift,0px))]",
            )}
          >
            <div className="cb-note rounded-pill bg-elevated/95 px-4 py-2 text-sm font-medium shadow-[0_12px_32px_rgba(0,0,0,.5)]">
              {note}
            </div>
          </div>
        )}

        {/* The dock. Everything else on screen is a step away from here.

            Zwei Kästen, nicht einer: die Auffahrt sitzt auf dem äußeren, die
            Abfahrt auf dem Dock selbst — warum, steht bei `.cb-rise` in
            console.css. Der Schlüssel gehört nach außen, damit beide
            Animationen bei jedem Öffnen von vorn anfangen. */}
        <div
          key={opened}
          data-leaving={closing}
          className="cb-rise absolute bottom-[calc(var(--inset,0px)+2rem)] left-1/2 -translate-x-1/2"
        >
          {/* Der Warnstreifen sitzt im selben Kasten wie das Dock und liegt
              über ihm (`bottom: 100%`). Damit geht er jeden Weg mit, den das
              Dock geht — auch den des Rings, der mitten im Bild steht und zur
              Seite rückt. Eine eigene Stelle im Fenster hätte für jeden der
              drei Stile eine eigene Regel gebraucht. */}
          <TroubleStrip list={trouble} />
          <div
            data-leaving={closing}
            data-nav-home
            className="cb-dock cb-glass flex items-stretch gap-1.5 rounded-[22px] p-2.5"
          >
            <div className="cb-status flex min-w-[200px] flex-col justify-center gap-1.5 px-3">
              <div className="cb-status-line flex items-center gap-2 text-[13px] font-semibold">
                {status.recording ? (
                  <>
                    <span className="h-2 w-2 shrink-0 rounded-pill bg-live" />
                    Recording {formatDuration(status.recordingSeconds * 1000)}
                  </>
                ) : status.bufferActive ? (
                  <>
                    <LiveDot />
                    {formatDuration(buffered * 1000)} buffered
                  </>
                ) : (
                  <>
                    <span className="h-2 w-2 shrink-0 rounded-pill bg-line-strong" />
                    Buffer off
                  </>
                )}
              </div>
              <div className="cb-bar h-1 overflow-hidden rounded-pill bg-black/35">
                <div
                  className="h-full rounded-pill bg-accent-bright transition-[width] duration-500"
                  style={{ width: `${share * 100}%` }}
                />
              </div>
              <span className="truncate text-xs text-ink-muted">
                {status.game ?? "No game detected"}
              </span>
              {/* Die Sitzung, direkt unter dem Spielnamen (k04). Sie steht nur
                  da, wenn es etwas zu sagen gibt — eine Zeile, die „—" oder
                  „0 Clips" behauptet, nähme dem Statusblock nur Ruhe. */}
              {session && (
                <span className="cb-session truncate text-[11px] text-ink-faint">
                  {session}
                </span>
              )}
            </div>

            <span className="cb-sep my-2 w-px bg-accent-bright/35" />

            <DockButton
              label="Clip"
              hint={status.bufferActive ? undefined : "The buffer is off"}
              disabled={!status.bufferActive || busy === "clip"}
              busy={busy === "clip"}
              onClick={saveClip}
            >
              <IconScissors className="h-6 w-6" />
            </DockButton>
            <DockButton
              label={
                status.recording ? formatDuration(status.recordingSeconds * 1000) : "Record"
              }
              busy={busy === "rec"}
              onClick={record}
            >
              <IconRecord className={cn("h-6 w-6", status.recording && "text-live")} />
            </DockButton>
            <DockButton label="Screenshot" busy={busy === "shot"} onClick={shot}>
              <IconCamera className="h-6 w-6" />
            </DockButton>

            <span className="cb-sep my-2 w-px bg-accent-bright/35" />

            <DockButton
              label="Clips"
              tab
              active={panel === "clips"}
              onClick={() => (panel === "clips" ? back() : void show("clips"))}
            >
              <IconClips className="h-6 w-6" />
            </DockButton>
            {marked && (
              <DockButton
                label="Markers"
                tab
                active={panel === "markers"}
                onClick={() => (panel === "markers" ? back() : void show("markers"))}
              >
                <span className="relative">
                  <IconFlag className="h-6 w-6" />
                  <span className="absolute -top-1 -right-2 grid h-4 min-w-4 place-items-center rounded-pill bg-accent px-1 text-[10px] font-bold text-white">
                    {timeline?.markers.length}
                  </span>
                </span>
              </DockButton>
            )}
            <DockButton
              label="Audio"
              tab
              active={panel === "audio"}
              onClick={() => (panel === "audio" ? back() : void show("audio"))}
            >
              <IconAudio className="h-6 w-6" />
            </DockButton>
            <DockButton
              label="Performance"
              tab
              active={panel === "perf"}
              onClick={() => (panel === "perf" ? back() : void show("perf"))}
            >
              <span className="text-[15px] font-bold tabular-nums">{status.fps.toFixed(0)}</span>
            </DockButton>
            {friendsSignedIn && (
              <DockButton
                label="Friends"
                tab
                active={panel === "friends"}
                onClick={() => (panel === "friends" ? back() : void show("friends"))}
              >
                <span className="relative">
                  <IconFriends className="h-6 w-6" />
                  {friendRequests + unseen > 0 && (
                    <span className="absolute -top-1 -right-2 grid h-4 min-w-4 place-items-center rounded-pill bg-accent px-1 text-[10px] font-bold text-white">
                      {friendRequests + unseen}
                    </span>
                  )}
                </span>
              </DockButton>
            )}
          </div>
        </div>

        <p
          data-leaving={closing}
          className="cb-dock-line pointer-events-none absolute bottom-[calc(var(--inset,0px)+0.5rem)] left-1/2 -translate-x-1/2 text-[11px] text-ink-faint"
        >
          Esc closes · the game keeps running ·{" "}
          {inCapture
            ? "visible in recordings and streams"
            : "the console stays out of every clip"}
        </p>
      </div>
    </div>
  );
}

/** A panel above the dock. Same frame for clips and for the numbers. */
function Sheet({
  title,
  hint,
  leaving,
  children,
}: {
  title: string;
  hint: string;
  leaving?: boolean;
  children: React.ReactNode;
}) {
  return (
    // Prozent, nicht `vw`: `.cb-ui` trägt `zoom`, und Chromium multipliziert
    // Viewport-Einheiten damit — bei Größe 1,6 waren aus 80vw 128 % der
    // Bildschirmbreite geworden, und die Clips standen neben dem Bild. Ein
    // Prozentsatz misst gegen das Elternteil und ist vom Zoom unberührt; die
    // Obergrenze in Pixeln darf mitwachsen, sie deckelt ja nur.
    // Derselbe Schnitt wie beim Dock: die Auffahrt auf dem äußeren Kasten, die
    // Abfahrt auf dem Panel selbst — siehe `.cb-rise` in console.css. Sonst
    // ersetzt die eine Animation die andere, und ein Panel, das mitten im
    // Aufgehen geschlossen wird, springt erst an sein Ende.
    <div
      data-leaving={leaving}
      className="cb-sheet-pos absolute bottom-[calc(var(--inset,0px)+10rem)] left-1/2 w-[80%] max-w-[1100px] -translate-x-1/2"
    >
      <section
        className="cb-sheet cb-glass cb-cap overflow-y-auto rounded-card p-5"
        data-leaving={leaving}
        data-nav-region
      >
        <header className="mb-3 flex items-baseline justify-between gap-4">
          <h2 className="text-[13px] font-bold uppercase tracking-[0.1em] text-ink-muted">
            {title}
          </h2>
          <span className="text-xs text-ink-faint">{hint}</span>
        </header>
        {children}
      </section>
    </div>
  );
}

/**
 * Der Clip selbst, hier abgespielt — wofür die Galerie da ist.
 *
 * Gebaut wie der Player der App, bis hin zur Leiste darunter: die kommt aus
 * `ui/PlayerControls` und ist dieselbe wie im Fenster, nur ohne Ausschnitt.
 * Die eingebauten `controls` des Browsers waren das einzige Stück Konsole, das
 * nicht nach ClippiBoy aussah.
 *
 * „In der App öffnen" ist der Weg hinaus für alles, was dieses kleine Fenster
 * nicht kann — Schneiden, die Tonspuren, der Export-Dialog —, und nimmt die
 * Stelle mit, an der hier gerade geschaut wurde.
 */
function ClipStage({
  clip,
  renaming,
  onRenaming,
  onRename,
  onClose,
  onOpenInApp,
  onCopy,
}: {
  clip: Clip;
  renaming: boolean;
  onRenaming: (on: boolean) => void;
  /** The title to save (`null` clears it), `undefined` when nothing changed. */
  onRename: (title: string | null | undefined) => void;
  onClose: () => void;
  /** Bekommt die Sekunde, an der der Clip gerade steht. */
  onOpenInApp: (at: number) => void;
  onCopy: () => void;
}) {
  const video = useRef<HTMLVideoElement>(null);
  const [playing, setPlaying] = useState(false);
  const [time, setTime] = useState(0);
  const [duration, setDuration] = useState(0);
  const volume = useVolume();
  // A file refused before its folder was granted is asked for again once the
  // grant is in (`useGrants`), under a fresh address — without reopening.
  const grants = useGrants();
  const failed = useRef(false);
  const [retry, setRetry] = useState(0);
  useEffect(() => {
    if (grants === 0 || !failed.current) return;
    failed.current = false;
    setRetry((n) => n + 1);
  }, [grants]);
  const source = fileUrl(clip.path);
  const src = source && retry > 0 ? `${source}?r=${retry}` : source;

  // Während des Abspielens wird die Stelle an React vorbei gezeichnet: die
  // Bildschleife schreibt Balken, Griff und Uhr direkt in den DOM. Ein
  // `setTime` pro Bild wären sechzig Renderings die Sekunde, und WebView2
  // rendert React und das Video auf demselben Faden — im Fenster der App hat
  // genau das Videobilder gekostet (siehe `ClipPlayer`).
  const fill = useRef<HTMLDivElement>(null);
  const knob = useRef<HTMLDivElement>(null);
  const clockLabel = useRef<HTMLSpanElement>(null);

  const paint = useCallback((seconds: number, total: number) => {
    const ratio = total > 0 ? Math.min(1, Math.max(0, seconds / total)) : 0;
    const percent = `${ratio * 100}%`;
    if (fill.current) fill.current.style.width = percent;
    if (knob.current) knob.current.style.left = percent;
    if (clockLabel.current) clockLabel.current.textContent = clock(seconds);
  }, []);

  const { scrub, held } = useScrub({ video, paint, settle: setTime });

  // `timeupdate` kommt nur etwa viermal die Sekunde — der Balken würde sichtbar
  // springen.
  useEffect(() => {
    if (!playing) return;
    let raf = 0;
    const tick = () => {
      const element = video.current;
      if (element && !held.current) paint(element.currentTime, element.duration);
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [playing, paint, held]);

  // Die Lautstärke gehört dem Element: hier läuft nur die eine Tonspur, anders
  // als im Fenster, wo `useClipMix` die getrennten Spuren mitzieht.
  useEffect(() => {
    const element = video.current;
    if (element) element.volume = volume.value;
  }, [volume.value]);

  const toggle = useCallback(() => {
    const element = video.current;
    if (!element) return;
    if (element.paused) void element.play();
    else element.pause();
  }, []);

  // The controller's left and right on the picture or the timeline
  // (`useNav`, `data-nav-adjust`): five seconds, like the arrow keys.
  const stage = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const root = stage.current;
    if (!root || clip.screenshot) return;
    const onAdjust = (event: Event) => {
      const element = video.current;
      const by = (event as CustomEvent<number>).detail;
      if (!element || (by !== 1 && by !== -1)) return;
      jump(element, element.currentTime + 5 * by);
    };
    root.addEventListener("nav-adjust", onAdjust);
    return () => root.removeEventListener("nav-adjust", onAdjust);
  }, [clip.screenshot]);

  // Dieselben Tasten wie im Fenster (`playerKey`); Home und End sind hier
  // Anfang und Ende der Datei, geschnitten wird über dem Spiel nicht. Escape
  // bleibt beim Elternteil, das backt sich Schritt für Schritt heraus.
  useEffect(() => {
    if (clip.screenshot) return;
    const onKey = (event: KeyboardEvent) => {
      // Eine Rückfrage oder ein Menü hat die Taste schon genommen.
      if (event.defaultPrevented) return;
      // Im Namensfeld bleiben Leertaste und Buchstaben, was sie sind. Ein
      // Schieberegler ist kein Text: nach dem Ziehen am Lautstärkeregler
      // behält er den Fokus, und nur die Pfeile bleiben bei ihm.
      const target = event.target as HTMLInputElement | null;
      if (typesText(target) || sliderOwns(target, event.key)) return;
      const element = video.current;
      const action = playerKey(event.key, event.shiftKey);
      if (!element || !action) return;
      event.preventDefault();
      if (action.kind === "toggle") toggle();
      else if (action.kind === "seek") jump(element, element.currentTime + action.by);
      else if (action.kind === "frame") jump(element, element.currentTime + action.by * FRAME);
      else if (action.kind === "seekTo") {
        jump(element, action.to === "start" ? 0 : Math.max(0, element.duration - FRAME));
      } else if (action.kind === "volume") volume.nudge(action.by);
      else volume.toggle();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [clip.screenshot, toggle]);

  const progress = duration > 0 ? (time / duration) * 100 : 0;

  return (
    <div
      onPointerDown={(event) => {
        // Der Player füllt das Fenster, also gehört der Raum um ihn herum ihm:
        // ein Klick neben das Bild heißt „zurück".
        if (event.target === event.currentTarget) onClose();
      }}
      // Nur so viel freihalten, wie das Dock wirklich braucht — es steht bei
      // `inset + 2rem` und ist gut fünf Zeilen hoch. Mit den 12rem von früher
      // wurde die Karte in einem Kasten zentriert, dessen untere Kante viel zu
      // hoch lag, und stand entsprechend zu weit oben.
      className="cb-stage absolute inset-x-0 top-0 bottom-[calc(var(--inset,0px)+8rem)] grid place-items-center p-6"
      // For the controller: three rows — the picture, the play bar, the name
      // and its buttons — gone round and between rather than by geometry.
      data-nav-region
      data-nav-rows
      ref={stage}
    >
      {/* Die Karte nimmt die ganze Höhe und teilt sie auf: das Bild bekommt,
          was Leiste und Namenszeile übrig lassen. Kein `vh` mehr — `.cb-ui`
          trägt `zoom`, und `vh` rechnet gegen das ungezoomte Fenster, sodass
          das Bild bei Größe 1,6 fast den Schirm füllte. */}
      {/* `min()` aus beidem: die Pixelgrenze wächst mit dem Zoom mit, der
          Prozentsatz hält die Karte trotzdem im Bild. */}
      <div className="cb-glass flex h-full w-full max-w-[min(1180px,92%)] flex-col overflow-hidden rounded-card">
        <div data-nav-row className="grid min-h-0 flex-1 place-items-center bg-black/70 p-2">
          {clip.screenshot ? (
            <img
              src={src}
              onError={() => (failed.current = true)}
              alt={clipName(clip)}
              className="h-full w-full rounded-inner object-contain"
            />
          ) : (
            <video
              ref={video}
              src={src}
              onError={() => (failed.current = true)}
              autoPlay
              onClick={toggle}
              // The ring lands here: A plays and pauses, left and right
              // jump five seconds (see `nav-adjust` above).
              data-nav
              data-nav-adjust="direct"
              data-nav-default
              onPlay={() => setPlaying(true)}
              // Beim Anhalten übernimmt React die Stelle wieder — sonst spränge
              // sie beim nächsten Rendern dorthin zurück, wo sie vor dem
              // Abspielen stand.
              onPause={(e) => {
                setPlaying(false);
                if (!held.current) setTime(e.currentTarget.currentTime);
              }}
              onTimeUpdate={(e) => {
                if (e.currentTarget.paused && !held.current) setTime(e.currentTarget.currentTime);
              }}
              onSeeked={(e) => {
                if (!held.current) setTime(e.currentTarget.currentTime);
              }}
              onLoadedMetadata={(e) => {
                setDuration(e.currentTarget.duration);
                e.currentTarget.volume = volume.value;
              }}
              onEnded={(e) => {
                setPlaying(false);
                setTime(e.currentTarget.currentTime);
              }}
              className="h-full w-full rounded-inner bg-black object-contain"
            />
          )}
        </div>

        {!clip.screenshot && (
          <div data-nav-row className="flex items-center gap-4 border-t border-line px-5 py-3">
            <PlayButton size="sm" playing={playing} onClick={toggle} />
            {/* A stop for the controller's ring: A takes it, left and right
                then jump five seconds. */}
            <div
              data-nav
              data-nav-adjust="engage"
              className="flex min-w-0 flex-1 items-center rounded-inner"
            >
              <Scrubber
                progress={progress}
                fillRef={fill}
                knobRef={knob}
                duration={duration}
                marks={clipMarkerSeconds(clip, duration)}
                onScrub={scrub}
              />
            </div>
            <span className="shrink-0 font-mono text-xs text-ink-muted tabular-nums">
              <span ref={clockLabel}>{clock(time)}</span> / {clock(duration)}
            </span>
            <Volume
              value={volume.value}
              onChange={volume.set}
              onToggleMute={volume.toggle}
            />
          </div>
        )}

        <div data-nav-row className="flex flex-wrap items-center gap-x-5 gap-y-3 px-5 py-4">
          <div className="min-w-0 flex-1">
            {renaming ? (
              <RenameInput
                clip={clip}
                selectAll
                onDone={onRename}
                className="w-full rounded-inner border border-line bg-base px-2 py-1 text-[15px] font-semibold"
              />
            ) : (
              <button
                onClick={() => onRenaming(true)}
                title="Rename"
                data-nav-keys
                className="group/name flex min-w-0 max-w-full items-center gap-1.5 text-left"
              >
                <span className="truncate text-[15px] font-semibold">{clipName(clip)}</span>
                {/* Der Stift steht nur unter der Maus: dass ein Name ein Feld
                    ist, muss man einmal sehen, nicht dauernd. */}
                <IconPencil className="h-3.5 w-3.5 shrink-0 text-ink-faint opacity-0 transition-opacity group-hover/name:opacity-100" />
              </button>
            )}
            <p className="mt-0.5 truncate text-xs text-ink-muted">
              {[
                clip.game,
                clip.screenshot
                  ? `${clip.width} × ${clip.height}`
                  : formatDuration(clip.durationMs),
                formatSize(clip.sizeBytes),
              ]
                .filter(Boolean)
                .join(" · ")}
            </p>
          </div>
          <div className="flex items-center gap-2">
            <button
              onClick={onCopy}
              // A picture has no play button to land on.
              data-nav-default={clip.screenshot || undefined}
              className="cb-btn inline-flex items-center gap-2 rounded-pill border border-line bg-elevated px-4 py-2 text-[13px] font-semibold hover:border-line-strong hover:bg-hover"
            >
              <IconCopy className="h-4 w-4" />
              Copy
            </button>
            <button
              onClick={() => onOpenInApp(video.current?.currentTime ?? 0)}
              className="cb-btn inline-flex items-center gap-2 rounded-pill bg-accent px-4 py-2 text-[13px] font-semibold text-white hover:bg-accent-bright"
            >
              <IconArrowUpRight className="h-4 w-4" />
              Open in the app
            </button>
            <button
              onClick={onClose}
              className="cb-btn rounded-pill border border-line bg-elevated px-4 py-2 text-[13px] font-semibold hover:border-line-strong hover:bg-hover"
            >
              Back
            </button>
          </div>
        </div>
      </div>
    </div>
  );
}

function DockButton({
  children,
  label,
  hint,
  onClick,
  active,
  tab,
  disabled,
  busy,
}: {
  children: React.ReactNode;
  label: string;
  hint?: string;
  onClick: () => void;
  active?: boolean;
  /** Opens a panel — one of those the controller's bumpers go round. */
  tab?: boolean;
  disabled?: boolean;
  busy?: boolean;
}) {
  return (
    <button
      onClick={onClick}
      data-nav-tab={tab || undefined}
      data-nav-id={tab ? `tab-${label}` : undefined}
      disabled={disabled || busy}
      title={hint ?? label}
      aria-pressed={active}
      className={cn(
        // `relative`: the lit button's underline is drawn on ::after.
        "cb-dock-btn relative flex w-[84px] flex-col items-center gap-1.5 rounded-inner px-2 pb-2 pt-3 text-[12px] font-semibold",
        (disabled || busy) && "cursor-default opacity-45",
      )}
    >
      {/* Wrapped so the hover rule has one element to grow — the icon itself is
          passed in and may be an svg or a number. */}
      <span className="grid h-6 place-items-center">{children}</span>
      {/* The label keeps its place while a job runs: swapping it for "…" made
          the whole dock jump a line every time something was clicked. */}
      <span className="cb-dock-label relative truncate">
        <span className={cn(busy && "invisible")}>{label}</span>
        {busy && <span className="absolute inset-0 grid place-items-center">…</span>}
      </span>
    </button>
  );
}

/**
 * A clip's name as a field, as in the app's gallery: it starts at the title
 * (the file name only as a placeholder, so Enter on an untitled clip saves
 * nothing), Enter or clicking away saves, Escape — the key or the
 * controller's back — drops it.
 */
function RenameInput({
  clip,
  id,
  selectAll,
  className,
  onDone,
}: {
  clip: Clip;
  id?: string;
  selectAll?: boolean;
  className: string;
  onDone: (title: string | null | undefined) => void;
}) {
  // Escape and Enter both end in the field going away, and its blur must not
  // then save (again).
  const done = useRef(false);
  useEffect(() => {
    // The controller's back arrives as an Escape on the window, not the field.
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") done.current = true;
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);
  const finish = (value: string) => {
    if (done.current) return;
    done.current = true;
    onDone(titleToSave(value, clip.title));
  };
  return (
    <input
      autoFocus
      id={id}
      defaultValue={clip.title ?? ""}
      placeholder={fileName(clip.path)}
      onFocus={selectAll ? (e) => e.currentTarget.select() : undefined}
      onKeyDown={(e) => {
        if (e.key === "Enter") finish(e.currentTarget.value);
      }}
      onBlur={(e) => finish(e.currentTarget.value)}
      className={className}
    />
  );
}

function Tool({
  children,
  label,
  onClick,
  danger,
  busy,
  disabled,
  keys,
  navId,
}: {
  children: React.ReactNode;
  label: string;
  onClick: () => void;
  danger?: boolean;
  busy?: boolean;
  /** Can't run for this clip; unlike `busy` it keeps its sign. */
  disabled?: boolean;
  /** Leads to typing — the controller's ring skips it without the focus. */
  keys?: boolean;
  /** For the controller's ring to come back to it once what it opened
   *  closes, even after it was drawn anew. */
  navId?: string;
}) {
  return (
    <button
      onClick={onClick}
      data-nav-keys={keys || undefined}
      data-nav-id={navId}
      title={label}
      aria-label={label}
      disabled={busy || disabled}
      className={cn(
        "cb-tool grid h-7 w-7 place-items-center rounded-inner border border-line bg-elevated text-ink-muted",
        // Entweder oder, nie beides: zwei Hover-Regeln auf derselben
        // Eigenschaft entscheidet sonst die Reihenfolge im Stylesheet.
        danger
          ? "hover:border-live hover:bg-live/15 hover:text-live"
          : "hover:border-accent hover:bg-accent/10 hover:text-accent-bright",
        (busy || disabled) && "cursor-default opacity-50",
      )}
    >
      {busy ? "…" : children}
    </button>
  );
}

function Stat({
  label,
  value,
  hint,
  bad,
}: {
  label: string;
  value: string;
  hint: string;
  bad?: boolean;
}) {
  return (
    <div className="cb-stat rounded-inner border border-line bg-black/25 p-3">
      <p className="text-[11px] font-bold uppercase tracking-[0.1em] text-ink-muted">{label}</p>
      <p className={cn("mt-1 text-2xl font-bold tabular-nums", bad && "text-live")}>{value}</p>
      <p className="text-xs text-ink-faint">{hint}</p>
    </div>
  );
}

/**
 * The cam where it will sit in a clip saved now, while the console is open:
 * pulled frame by frame, so it stops with the page. Hidden while the console
 * shows in recordings, with a hint instead. "Cam off" switches the camera off
 * on the spot.
 */
function CamTile({ opened, closing, inCapture }: { opened: number; closing: boolean; inCapture: boolean }) {
  const [cam, setCam] = useState<FacecamConfig | null>(null);
  const canvas = useRef<HTMLCanvasElement>(null);

  // The settings as they are at each opening.
  useEffect(() => {
    if (!inTauri || opened === 0) return;
    void api
      .getConfig()
      .then((config) => setCam(config.facecam))
      .catch(() => setCam(null));
  }, [opened]);

  const shown = !!cam && cam.enabled && cam.consolePreview && !closing;
  useEffect(() => {
    if (!shown || inCapture || !canvas.current) return;
    return startCamPreview(canvas.current, { onlyWhileVisible: false });
  }, [shown, inCapture]);

  if (!shown || !cam) return null;
  const box = camBox(cam.layout, window.innerWidth, window.innerHeight);
  const radius = cam.layout.shape === "circle" ? "9999px" : cam.layout.shape === "rounded" ? "12%" : "0";
  return (
    // The frame takes the cam's own shape: a rounded square drawn around a
    // circle or a square cam showed a box the clip does not have.
    <div
      className="cb-cam-tile"
      style={{ left: box.left, top: box.top, width: box.width, height: box.height, borderRadius: radius }}
    >
      {inCapture ? (
        <p className="cb-cam-hint" style={{ borderRadius: radius }}>The cam preview is hidden while the console shows in recordings.</p>
      ) : (
        <canvas
          ref={canvas}
          width={320}
          height={180}
          style={{
            width: "100%",
            height: "100%",
            objectFit: "cover",
            borderRadius: radius,
            transform: cam.layout.mirror ? "scaleX(-1)" : undefined,
          }}
        />
      )}
      <button
        type="button"
        className="cb-cam-off"
        onPointerDown={(event) => event.stopPropagation()}
        onClick={() => {
          setCam(null);
          void api.setFacecamEnabled(false).catch(() => {});
        }}
      >
        Cam off
      </button>
    </div>
  );
}
