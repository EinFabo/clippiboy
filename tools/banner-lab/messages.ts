import type { BannerEvent, OverlayBanner } from "@/lib/types";

/** Every banner there is, with the texts the core gives it (`overlay.rs` and
 *  whoever calls it). */
type Message = Partial<OverlayBanner> & { title: string };

const KEY = "Hold View+A";
const friend = (title: string, more: Partial<OverlayBanner> = {}): Message => ({
  title,
  name: "Luca",
  avatar: "face",
  durationMs: 7000,
  ...more,
});
const error = (title: string, detail: string): Message => ({ title, detail, durationMs: 6000 });

export const MESSAGES: Record<BannerEvent, Message> = {
  clipSaving: { title: "Saving clip…", durationMs: 60_000 },
  clipSaved: {
    title: "Clip saved",
    detail: "Counter-Strike 2 · 32 s",
    game: "Counter-Strike 2",
    seconds: 32,
    thumbPath: "clip",
  },
  clipFailed: error(
    "Clip failed",
    "Not enough space on D: — free up space or pick another folder in Settings → Storage.",
  ),
  clipFinishing: { title: "Finishing the clip…", detail: "ClippiBoy quits once it is saved", durationMs: 30_000 },
  upkeepFinishing: {
    title: "Finishing library upkeep…",
    detail: "ClippiBoy quits in a moment",
    durationMs: 30_000,
  },
  momentMarked: { title: "Moment marked", detail: `Marker 3 · ${KEY} to cut`, hotkey: KEY, durationMs: 2500 },
  markerFailed: error("No marker set", "The replay buffer is not running."),
  shotTaking: { title: "Taking screenshot…", durationMs: 60_000 },
  shotSaved: {
    title: "Screenshot saved",
    detail: "Carrot Planet · 2560×1440",
    game: "Carrot Planet",
    thumbPath: "clip",
  },
  shotFailed: error("Screenshot failed", "The screen could not be read."),
  recordingStarted: { title: "Recording", detail: "Carrot Planet", game: "Carrot Planet" },
  recordingSaving: { title: "Saving recording…", durationMs: 600_000 },
  recordingSaved: {
    title: "Recording saved",
    detail: "Carrot Planet · 1:02:03",
    game: "Carrot Planet",
    seconds: 3723,
    thumbPath: "clip",
  },
  recordingWontStart: error("Recording will not start", "No video encoder could be opened."),
  recordingFailed: error("Recording failed", "The file could not be finished: no space left on the device."),
  recordingBroke: error("Recording stopped", "The video encoder stopped — what was recorded so far is saved."),
  recordingCutShort: error("Recording stopped", "The clip drive is almost full — it was saved while it still fit"),
  bufferOn: {
    title: "Replay buffer running",
    detail: "Carrot Planet · last 30 s",
    game: "Carrot Planet",
    seconds: 30,
  },
  bufferOff: { title: "Replay buffer off", seconds: 30 },
  bufferWontStart: error("Buffer will not start", "No video encoder could be opened."),
  bufferRestarted: {
    title: "Buffer restarted",
    detail: "The video encoder stopped (device removed) — the buffer starts over",
    seconds: 30,
  },
  screenResized: {
    title: "Recording follows the new resolution",
    detail: "2560×1440 → 1920×1080 — the buffer starts over",
  },
  screenMoved: {
    title: "Recording follows the screen",
    detail: "The game moved to the other screen — the buffer starts over",
  },
  bufferStopped: error("Replay buffer stopped", "It went off by itself — start it again"),
  pictureFroze: error(
    "Recording froze",
    "The picture stands still — restart the buffer\nAudio source not recording: Microphone",
  ),
  audioMissing: error("Audio source not recording", "Microphone, Discord — see the mixer"),
  audioMismatch: error("Check the audio sources", "Game is set to a device nothing plays on"),
  captureBroke: error("Recording disrupted", "The screen could not be read for a while."),
  cameraStopped: error("Camera stopped", "Clips go on without it"),
  encoderFailing: error(
    "Video encoder keeps failing",
    "It stopped three times in a row — pick another one in Settings → Recording",
  ),
  driveFilling: error("Clip drive filling up", "18.2 GB left on D:"),
  driveFull: error("Clip drive almost full", "4.8 GB left on D:\n12.3 GB in Recently deleted"),
  settingsUnreadable: error("Settings could not be read", "ClippiBoy restored the last good copy."),
  consoleBlocked: {
    title: "The console cannot open here",
    detail: "The game runs in exclusive fullscreen. Borderless works.",
  },
  keepsRunning: { title: "ClippiBoy keeps running", detail: "Reopen it from the tray icon" },
  hotkeysBlocked: {
    title: "Mouse and hold hotkeys can't reach this game",
    detail: "It runs with elevated rights.",
  },
  friendOnline: friend("Luca is online", { durationMs: 3000 }),
  friendPlays: friend("Luca is playing", {
    detail: "Call of Duty: Modern Warfare III",
    game: "Call of Duty: Modern Warfare III",
    durationMs: 5000,
  }),
  friendRequest: friend("Luca sent you a friend request", { detail: `${KEY} to answer`, hotkey: KEY }),
  friendAccepted: friend("Luca accepted your friend request"),
  friendsNow: friend("You are friends with Luca and Mia now", { count: 2 }),
  clipOffered: friend("Luca wants to send you a clip", { detail: `48 MB · ${KEY} to answer`, hotkey: KEY }),
  clipArrived: friend("Clip from Luca", { detail: "In your clips", thumbPath: "clip" }),
  clipDelivered: friend("Luca has your clip"),
  clipDeclined: friend("Luca said no", { detail: "Counter-Strike 2" }),
  clipUnanswered: friend("Luca didn't answer", { detail: `${KEY} to retry`, hotkey: KEY }),
  clipUndelivered: friend("Luca didn't get your clip", {
    detail: `They went offline · ${KEY} to retry`,
    hotkey: KEY,
  }),
  clipExpired: friend("Luca didn't come online", { detail: "Your clip waited 7 days · it stayed home" }),
  clipReaction: friend("Luca reacted", { detail: "To your clip", emoji: "🔥", thumbPath: "clip" }),
  clipBundle: friend("3 clips from Luca", { detail: "In your clips", count: 3 }),
};

/** The bundle has several looks. */
export const MORE: Record<string, [BannerEvent, Partial<OverlayBanner>]> = {
  bundleMany: ["clipBundle", { title: "5 clips from your friends", detail: "From Luca, Mia and Noah", name: null, avatar: null, count: 5 }],
  bundleOffer: [
    "clipBundle",
    {
      title: "4 clips from your friends",
      detail: `From Luca, Mia and Noah · 2 wait for you · ${KEY} to answer`,
      hotkey: KEY,
      name: null,
      avatar: null,
      count: 4,
      offer: true,
    },
  ],
  bundleReactions: [
    "clipBundle",
    { title: "4 reactions to your clips", detail: "🔥 😂 ❤️ 👏", emoji: "🔥", name: null, avatar: null, count: 4 },
  ],
  hiddenFriend: ["clipOffered", { title: "A friend wants to send you a clip", name: null, avatar: null }],
  hiddenArrived: ["clipArrived", { title: "Clip from a friend", name: null, avatar: null }],
};

const LONG_GAME = "Call of Duty: Modern Warfare III – Vault Edition";
const LONG_NAME = "xXShadowHunterFromTheNorthXx";

/** With a game and a friend whose names are far too long. */
export function lengthen(banner: OverlayBanner): OverlayBanner {
  const swap = (text: string | null) => {
    let made = text;
    if (made && banner.game) made = made.replace(banner.game, LONG_GAME);
    if (made && banner.name) made = made.replace(banner.name, LONG_NAME);
    return made;
  };
  return {
    ...banner,
    title: swap(banner.title)!,
    detail: swap(banner.detail),
    game: banner.game && LONG_GAME,
    name: banner.name && LONG_NAME,
  };
}
