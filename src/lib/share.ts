import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import { inTauri } from "./ipc";
import { clipName } from "./format";
import { canReceive, useFriends } from "./friends";
import { toast } from "./toastBus";
import { useStreamer } from "./streamer";
import { queuedNote } from "./waiting";
import { mockFriends } from "./mock";
import { noteEnded, noun, toDismiss, type Ended } from "./transferRows";
import { appeared, dropQueue, enqueue, step, stopQueue, type Queued, type SendQueue } from "./sendQueue";
import type { Clip, FriendUser, Sent, Transfer, Waiting } from "./types";

/**
 * Clips going to and coming from friends. The core (`share.rs`) does the
 * moving; this mirrors its list and forwards what the user decides.
 */
export const shareApi = {
  /** Offers it now, or — the friend offline or busy — keeps it for later. */
  send: (clipId: string, friendId: string) => invoke<Sent>("share_send", { clipId, friendId }),
  /** Into the outbox, whatever the friend's state: how many were added. */
  queue: (clipIds: string[], friendId: string) => invoke<number>("share_queue", { clipIds, friendId }),
  /** The clips still waiting for a friend stay home. */
  unqueue: (friendId: string) => invoke<void>("share_unqueue", { friendId }),
  accept: (id: string) => invoke<void>("share_accept", { id }),
  decline: (id: string) => invoke<void>("share_decline", { id }),
  cancel: (id: string) => invoke<void>("share_cancel", { id }),
  /** Off the list once it is over. */
  dismiss: (id: string) => invoke<void>("share_dismiss", { id }),
  clear: () => invoke<void>("share_clear"),
};

interface ShareState {
  transfers: Transfer[];
  /** The clip whose "Send to a friend" picker is open. */
  picking: Clip | null;
  /** Opens the picker for a clip, or closes it. */
  pick: (clip: Clip | null) => void;
  /** The friend whose "Send a clip" picker is open — the same, the other way round. */
  choosingFor: FriendUser | null;
  chooseFor: (friend: FriendUser | null) => void;
}

export const useShare = create<ShareState>((set) => ({
  transfers: [],
  picking: null,
  pick: (clip) => set({ picking: clip }),
  choosingFor: null,
  chooseFor: (friend) => set({ choosingFor: friend }),
}));

if (inTauri) {
  void listen<Transfer[]>("share-state", (event) => useShare.setState({ transfers: event.payload }));
  void invoke<Transfer[]>("share_state").then((transfers) => useShare.setState({ transfers }));
}

/**
 * The outbox as the core holds it (`outbox.rs`): clips for friends who are
 * offline or busy, which leave this PC by themselves once those can take
 * them. Survives a restart, and the core works it off with every window
 * closed — this only mirrors it.
 */
export const useOutbox = create<{ waiting: Waiting[] }>(() => ({ waiting: [] }));

if (inTauri) {
  void listen<Waiting[]>("share-outbox", (event) => useOutbox.setState({ waiting: event.payload }));
  void invoke<Waiting[]>("share_outbox").then((waiting) => useOutbox.setState({ waiting }));
} else {
  // Browser mode: `?mock=friends` has an offer and clips waiting.
  const mocked = mockFriends(window.location.search);
  if (mocked) {
    useShare.setState({ transfers: mocked.transfers });
    useOutbox.setState({ waiting: mocked.waiting });
  }
}

export function isOver(transfer: Transfer): boolean {
  return ["done", "declined", "expired", "cancelled", "failed"].includes(transfer.stage);
}

/** "48 MB", "3.2 MB". */
export function megabytes(bytes: number): string {
  const mb = bytes / 1_048_576;
  return mb < 10 ? `${mb.toFixed(1)} MB` : `${Math.round(mb)} MB`;
}

/** When each finished transfer ended and how its friend stood then — what
 *  decides how long it stays in the row and on its card. */
export const useTransferMemory = create<{ ended: Record<string, Ended> }>(() => ({ ended: {} }));

/** Already asked to go, so a burst of updates asks once. */
const dismissing = new Set<string>();

/**
 * Keeps the core's list tidy for the main window: notes when transfers end,
 * takes the cancelled ones off at once and the ended ones once their friend
 * has moved on. Failures stay until they are dismissed. Returns the stop.
 */
export function watchTransfers(hasClip: (id: string) => boolean): () => void {
  // The library comes in from the main window: importing its store here would
  // pull the whole engine (and every command it calls) into the console too.
  inLibrary = hasClip;
  const check = () => {
    runQueue();
    const { transfers } = useShare.getState();
    const { presence } = useFriends.getState();
    const before = useTransferMemory.getState().ended;
    const ended = noteEnded(transfers, before, presence, Date.now());
    if (ended !== before) useTransferMemory.setState({ ended });
    for (const id of toDismiss(transfers, ended, presence)) {
      if (dismissing.has(id)) continue;
      dismissing.add(id);
      shareApi
        .dismiss(id)
        .catch(() => {})
        .finally(() => dismissing.delete(id));
    }
  };
  check();
  const stopShare = useShare.subscribe(check);
  const stopQueue = useSendQueue.subscribe((next, prev) => {
    if (next.queue !== prev.queue) runQueue();
  });
  const stopFriends = useFriends.subscribe((next, prev) => {
    if (next.presence !== prev.presence) check();
  });
  return () => {
    stopShare();
    stopQueue();
    stopFriends();
  };
}

/** Clips waiting their turn, by friend — see `sendQueue`. Run by the main
 *  window (`watchTransfers`), where the pickers are. */
export const useSendQueue = create<{ queue: SendQueue }>(() => ({ queue: {} }));

/**
 * Sends clips to a friend one after another, each once the one before is
 * answered. A friend who cannot take them now gets them from the outbox.
 *
 * Who owns what: this chain, while the friend is reachable — the next goes
 * on their yes, a no ends it, as before. The core's outbox for anyone who is
 * not, since only it outlasts a restart and runs with the window closed.
 * The way is one-way: a send the core put into the outbox instead (they went
 * offline meanwhile) takes the rest of the chain with it (`handOver`).
 */
export function sendClips(friendId: string, clips: Clip[]): void {
  const { presence, connected } = useFriends.getState();
  if (!connected || !canReceive(presence[friendId])) {
    queueClips(friendId, clips.map((clip) => clip.id));
    return;
  }
  const items = clips.map((clip) => ({
    clipId: clip.id,
    name: clipName(clip),
    screenshot: clip.screenshot,
    recording: clip.recording,
  }));
  const { transfers } = useShare.getState();
  useSendQueue.setState((s) => ({ queue: enqueue(s.queue, friendId, items, transfers) }));
}

/** Into the outbox for a friend who is offline or busy, with a word on it —
 *  counting `already`, kept there by the core on its own. Whether it worked. */
export function queueClips(friendId: string, clipIds: string[], already = 0): Promise<boolean> {
  return shareApi
    .queue(clipIds, friendId)
    .then((added) => {
      toast("ok", queuedNote(friendName(friendId), added + already));
      return true;
    })
    .catch((err) => {
      toast("error", typeof err === "string" ? err : `Couldn't keep it for ${friendName(friendId)}.`);
      return false;
    });
}

/** Nothing more goes to this friend — the row's X: the chain stops, and what
 *  waits for them in the outbox stays home too. */
export function stopSending(friendId: string): void {
  useSendQueue.setState((s) => ({ queue: stopQueue(s.queue, friendId) }));
  void shareApi.unqueue(friendId).catch(() => {});
}

/**
 * The core kept a clip of the chain for later — the friend went offline or
 * busy meanwhile. The rest of the chain follows it into the outbox, which
 * owns this friend from here; a chain stopped meanwhile takes it back out.
 */
function handOver(friendId: string): void {
  const entry = useSendQueue.getState().queue[friendId];
  useSendQueue.setState((s) => ({ queue: dropQueue(s.queue, friendId) }));
  if (entry?.cancelSent) {
    void shareApi.unqueue(friendId).catch(() => {});
    return;
  }
  const rest = (entry?.items ?? []).map((item) => item.clipId);
  if (rest.length > 0) void queueClips(friendId, rest, 1);
  else toast("ok", queuedNote(friendName(friendId), 1));
}

/** For a toast: "your friend" in streamer mode — a toast outlasts a moment's
 *  look at the names. */
function friendName(friendId: string): string {
  if (useStreamer.getState().active) return "your friend";
  return useFriends.getState().lists.friends.find((f) => f.id === friendId)?.displayName ?? "your friend";
}

/** "2 more clips weren't sent to Luca." */
function leftUnsent(left: Queued[], friendId: string): string {
  const nouns = new Set(left.map(noun));
  const what = nouns.size === 1 ? [...nouns][0] : "clip";
  return left.length === 1
    ? `1 more ${what} wasn't sent to ${friendName(friendId)}.`
    : `${left.length} more ${what}s weren't sent to ${friendName(friendId)}.`;
}

/** Whether a clip is still in the library — set by `watchTransfers`; until
 *  then every clip counts as there. */
let inLibrary: (id: string) => boolean = () => true;

function runQueue(): void {
  const { queue } = useSendQueue.getState();
  const { transfers } = useShare.getState();
  const next = step(queue, transfers, inLibrary);
  if (next.queue !== queue) useSendQueue.setState({ queue: next.queue });
  for (const id of next.cancel) void shareApi.cancel(id).catch(() => {});
  if (next.skipped.length > 0)
    toast(
      "error",
      next.skipped.length === 1
        ? `${next.skipped[0].item.name} is no longer in your clips — skipped.`
        : `${next.skipped.length} clips are no longer in your clips — skipped.`,
    );
  for (const { friendId, left } of next.stopped) if (left.length > 0) toast("error", leftUnsent(left, friendId));
  for (const { friendId, item } of next.send) {
    const known = transfers.map((t) => t.id);
    shareApi
      .send(item.clipId, friendId)
      .then((sent) => {
        if (item.replaces) void shareApi.dismiss(item.replaces).catch(() => {});
        if (sent === "queued") handOver(friendId);
      })
      .catch((err) => {
        // Its transfer turned up and failed: the row says why, and the chain
        // ends with that (`step`). Otherwise it never started — say it here.
        if (appeared(useShare.getState().transfers, friendId, item.clipId, known)) return;
        const entry = useSendQueue.getState().queue[friendId];
        useSendQueue.setState((s) => ({ queue: dropQueue(s.queue, friendId) }));
        // Called off with the row's X meanwhile: nothing to report.
        if (entry?.cancelSent && entry.items.length === 0) return;
        const left = entry?.items ?? [];
        const why = typeof err === "string" ? err : `Couldn't send it to ${friendName(friendId)}.`;
        toast("error", left.length > 0 ? `${why} ${leftUnsent(left, friendId)}` : why);
      });
  }
}

/** Sends the clips of failed transfers again, through the same chain; each
 *  failure goes once its new transfer is on its way, and stays if that cannot
 *  start either. */
export function retryTransfers(failed: Transfer[]): void {
  const byFriend = new Map<string, Queued[]>();
  for (const t of failed) {
    if (t.direction !== "out" || !t.clipId) continue;
    const item = { clipId: t.clipId, name: t.name, screenshot: t.screenshot, recording: t.recording, replaces: t.id };
    byFriend.set(t.friendId, [...(byFriend.get(t.friendId) ?? []), item]);
  }
  const { transfers } = useShare.getState();
  const { presence, connected } = useFriends.getState();
  for (const [friendId, items] of byFriend) {
    // Offline or busy: into the outbox, and the failures are done with.
    if (!connected || !canReceive(presence[friendId])) {
      void queueClips(
        friendId,
        items.map((item) => item.clipId),
      ).then((kept) => {
        if (!kept) return;
        for (const item of items) if (item.replaces) void shareApi.dismiss(item.replaces).catch(() => {});
      });
      continue;
    }
    useSendQueue.setState((s) => ({ queue: enqueue(s.queue, friendId, items, transfers) }));
  }
}

/** What App listens for to open a clip in the gallery. */
export const OPEN_CLIP_EVENT = "clippiboy:open-clip";

/** Goes to Clips and opens the clip there. */
export function openClip(id: string): void {
  window.dispatchEvent(new CustomEvent(OPEN_CLIP_EVENT, { detail: id }));
}
