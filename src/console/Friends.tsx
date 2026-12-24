import { useEffect, useState } from "react";
import { cn } from "@/lib/cn";
import { canReceive, friendsApi, presenceText, useFriends } from "@/lib/friends";
import { groupFriends } from "@/lib/friendsList";
import { friendPickRows } from "@/lib/sendPicker";
import { clipName } from "@/lib/format";
import { newClipsLine } from "@/lib/inbox";
import { fromThisPc } from "@/lib/waiting";
import { api, inTauri } from "@/lib/ipc";
import { OFFLINE_LINE, friendsReach } from "@/lib/friendsOffline";
import { useServerDown } from "@/lib/useServerDown";
import { shownName, useStreamer } from "@/lib/streamer";
import type { Clip, FriendPresence, FriendUser } from "@/lib/types";
import { IconClock, IconClips, IconClose, IconSend, IconSpeaker, IconSpeakerOff } from "@/components/icons";

/**
 * Die Freunde in der Konsole — c01 und c05 aus dem Freunde-Labor: oben offene
 * Anfragen zum Annehmen direkt im Spiel, darunter wer spielt, dann wer nur
 * online ist. Wer offline ist, steht eingeklappt darunter.
 *
 * Kein eigener Kanal: `friends-state` geht an jedes Fenster, und der Store in
 * `lib/friends.ts` hört hier genauso zu wie im Hauptfenster.
 */
export function FriendsPanel({
  latest,
  unseen,
  onSend,
  onError,
}: {
  /** The newest clip — what "Letzten Clip senden" sends. */
  latest: Clip | null;
  /** Clips from friends not opened yet. */
  unseen: number;
  onSend: (clip: Clip, friend: FriendUser) => void;
  /** A refused answer to a request, for the console's line. */
  onError: (text: string) => void;
}) {
  const { signedIn, lists, presence, lastSeen } = useFriends();
  const [showOffline, setShowOffline] = useState(false);
  const now = useNow();
  const { favorites, muted, setMuted } = useFriendsConfig();
  const down = useServerDown();
  const reach = friendsReach({ signedIn, down, friends: lists.friends.length });

  if (reach === "signedOut") {
    return <p className="text-sm text-ink-muted">Sign in with Discord under Friends in the main window.</p>;
  }

  // The main page's order: favorites first in each group, offline by last seen.
  const { playing, online, offline } = groupFriends(lists.friends, presence, lastSeen, favorites);

  return (
    <div className="grid gap-1">
      {unseen > 0 && (
        <p
          title="In the Inbox on the Friends page"
          className="mb-1 flex items-center gap-2 justify-self-start rounded-pill bg-accent/15 px-3 py-1.5 text-xs font-semibold text-accent-bright"
        >
          <IconClips className="h-3.5 w-3.5" />
          {newClipsLine(unseen)}
        </p>
      )}
      {reach === "offline" && <OfflineNote />}
      {/* Answering needs the server: no requests while it is gone. */}
      {reach !== "offline" &&
        lists.incoming.map((request) => <Request key={request.id} user={request} onError={onError} />)}
      {reach === "noFriends" && lists.incoming.length === 0 && (
        <p className="text-sm text-ink-muted">No friends yet. Add them under Friends in the main window.</p>
      )}
      {[...playing, ...online].map((friend) => (
        <Row
          key={friend.id}
          friend={friend}
          presence={presence[friend.id]}
          now={now}
          latest={latest}
          onSend={onSend}
          muted={muted.includes(friend.id)}
          onMute={(on) => setMuted(friend.id, on)}
        />
      ))}
      {offline.length > 0 && (
        <>
          <button
            onClick={() => setShowOffline((v) => !v)}
            className="mt-1 justify-self-start rounded-pill px-3 py-1.5 text-xs text-ink-muted transition-colors hover:bg-white/10 hover:text-ink"
          >
            {showOffline ? "Hide offline" : `${offline.length} offline`}
          </button>
          {showOffline &&
            offline.map((friend) => (
              <Row
                key={friend.id}
                friend={friend}
                presence={null}
                lastSeen={lastSeen[friend.id]}
                now={now}
                muted={muted.includes(friend.id)}
                onMute={(on) => setMuted(friend.id, on)}
              />
            ))}
        </>
      )}
    </div>
  );
}

function Request({ user, onError }: { user: FriendUser; onError: (text: string) => void }) {
  const streamer = useStreamer((s) => s.active);
  const [busy, setBusy] = useState(false);
  const run = (action: Promise<void>) => {
    setBusy(true);
    action.catch((err) => onError(String(err))).finally(() => setBusy(false));
  };
  return (
    <div className="mb-1 flex items-center gap-3 rounded-[16px] bg-accent/15 px-3 py-2.5">
      <Face user={user} />
      <div className="min-w-0 flex-1">
        <p className="truncate text-[13px] font-semibold">{shownName(user.displayName, streamer)}</p>
        <p className="truncate text-xs text-ink-muted">wants to be your friend</p>
      </div>
      {/* Who it is stays hidden, so no blind answer here — the app window has the name. */}
      {streamer ? (
        <span className="shrink-0 text-xs text-ink-muted">Answer in the app</span>
      ) : (
        <>
          <button
            disabled={busy}
            onClick={() => run(friendsApi.remove(user.id))}
            className="rounded-pill bg-white/10 px-3 py-1.5 text-xs font-semibold transition-colors hover:bg-white/15"
          >
            Decline
          </button>
          <button
            disabled={busy}
            onClick={() => run(friendsApi.accept(user.id))}
            className="rounded-pill bg-white px-3 py-1.5 text-xs font-semibold text-black"
          >
            Accept
          </button>
        </>
      )}
    </div>
  );
}

/** Signed in, and the friends server out of reach — instead of "nobody online". */
function OfflineNote() {
  return (
    <p className="mb-1 flex items-center gap-2 justify-self-start rounded-pill bg-white/10 px-3 py-1.5 text-xs font-semibold">
      <span className="h-1.5 w-1.5 shrink-0 rounded-pill bg-warn" />
      {OFFLINE_LINE}
    </p>
  );
}

function Row({
  friend,
  presence,
  lastSeen,
  now,
  latest,
  onSend,
  muted,
  onMute,
}: {
  friend: FriendUser;
  presence: FriendPresence | null;
  lastSeen?: number;
  now: number;
  latest?: Clip | null;
  onSend?: (clip: Clip, friend: FriendUser) => void;
  muted: boolean;
  onMute: (muted: boolean) => void;
}) {
  const streamer = useStreamer((s) => s.active);
  /** The friend's menu, folded out in the row: the console has no pop-up menus. */
  const [menu, setMenu] = useState(false);
  const line = presenceText(presence, lastSeen, now, true).text;
  return (
    <div className={cn("flex items-center gap-3 rounded-[14px] px-2 py-2", !presence && "opacity-60")}>
      <Face user={friend} status={!presence ? "off" : presence.busy ? "busy" : presence.game ? "game" : "on"} />
      <div className="min-w-0 flex-1">
        <p className="flex min-w-0 items-center gap-1.5 text-[13px] font-semibold">
          <span className="truncate">{shownName(friend.displayName, streamer)}</span>
          {muted && (
            <span title="Muted" className="shrink-0 text-ink-muted">
              <IconSpeakerOff className="h-3 w-3" />
            </span>
          )}
        </p>
        <p className={cn("truncate text-xs", presence?.game ? "text-accent-bright" : "text-ink-muted")}>{line}</p>
      </div>
      {menu ? (
        <button
          title={muted ? undefined : "No banner when they come online or start a game"}
          onClick={() => {
            onMute(!muted);
            setMenu(false);
          }}
          className="flex shrink-0 items-center gap-1.5 rounded-pill bg-white/10 px-3 py-1.5 text-xs font-semibold transition-colors hover:bg-white/15"
        >
          {muted ? <IconSpeaker className="h-3.5 w-3.5" /> : <IconSpeakerOff className="h-3.5 w-3.5" />}
          {muted ? "Unmute" : "Mute"}
        </button>
      ) : latest && onSend && canReceive(presence) && !streamer && (
        <button
          title={`Send latest clip: ${clipName(latest)}`}
          onClick={() => onSend(latest, friend)}
          className="flex shrink-0 items-center gap-1.5 rounded-pill bg-white/10 px-3 py-1.5 text-xs font-semibold transition-colors hover:bg-white/15"
        >
          <IconSend className="h-3.5 w-3.5" />
          Latest clip
        </button>
      )}
      {/* Streamer mode: who it is stays hidden, so nothing done blind here. */}
      {!streamer && (
        <button
          aria-label={menu ? "Close" : `More for ${friend.displayName}`}
          aria-expanded={menu}
          onClick={() => setMenu((open) => !open)}
          className="grid h-7 w-7 shrink-0 place-items-center rounded-pill text-ink-muted transition-colors hover:bg-white/10 hover:text-ink"
        >
          {menu ? (
            <IconClose className="h-3 w-3" />
          ) : (
            <svg viewBox="0 0 24 24" className="h-3.5 w-3.5" fill="currentColor">
              <circle cx="5" cy="12" r="1.8" />
              <circle cx="12" cy="12" r="1.8" />
              <circle cx="19" cy="12" r="1.8" />
            </svg>
          )}
        </button>
      )}
    </div>
  );
}

/**
 * Über einer Clip-Kachel: an wen soll er gehen? Wer online und nicht
 * beschäftigt ist zuerst; darunter die anderen — for them it waits in the
 * outbox and leaves this PC once they are back.
 */
export function SendTo({ clip, onSend, onClose }: { clip: Clip; onSend: (clip: Clip, friend: FriendUser) => void; onClose: () => void }) {
  const { signedIn, lists, presence, lastSeen } = useFriends();
  const { favorites } = useFriendsConfig();
  const streamer = useStreamer((s) => s.active);
  const down = useServerDown();
  const reach = friendsReach({ signedIn, down, friends: lists.friends.length });
  // The app picker's order: favorites first, playing before online, the busy
  // ones after those, then the offline ones by when they were last seen.
  const rows = friendPickRows(lists.friends, presence, lastSeen, favorites);
  const reachable = rows.online.filter((row) => row.reachable).map((row) => row.friend);
  const later = [...rows.online.filter((row) => !row.reachable).map((row) => row.friend), ...rows.offline];
  return (
    <div data-nav-region data-nav-trap className="absolute inset-0 z-10 flex flex-col rounded-inner bg-black/85 p-2 backdrop-blur-md">
      <div className="flex items-center justify-between px-1 pb-1">
        <span className="text-xs font-semibold text-ink-muted">Send to</span>
        <button
          aria-label="Close"
          onClick={onClose}
          className="grid h-6 w-6 place-items-center rounded-pill text-ink-muted transition-colors hover:bg-white/10 hover:text-ink"
        >
          <IconClose className="h-3 w-3" />
        </button>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto">
        {reach === "signedOut" ? (
          <p className="px-1 text-xs text-ink-muted">Sign in under Friends in the main window first.</p>
        ) : streamer ? (
          <p className="px-1 text-xs text-ink-muted">Send from the app in streamer mode.</p>
        ) : reach === "noFriends" ? (
          <p className="px-1 text-xs text-ink-muted">No friends yet.</p>
        ) : (
          <>
          {reach === "offline" && (
            <p className="flex items-center gap-1.5 px-1 pb-1 text-xs font-semibold">
              <span className="h-1.5 w-1.5 shrink-0 rounded-pill bg-warn" />
              {OFFLINE_LINE}
            </p>
          )}
          {[...reachable, ...later].map((friend, index) => {
            const now = index < reachable.length;
            const name = shownName(friend.displayName, streamer);
            return (
              <button
                key={friend.id}
                data-nav-default={index === 0 || undefined}
                title={now ? undefined : fromThisPc(name)}
                onClick={() => onSend(clip, friend)}
                className="flex w-full items-center gap-2 rounded-[10px] px-1.5 py-1 text-left transition-colors hover:bg-white/10"
              >
                <span className={cn("contents", !now && "[&>*]:opacity-55")}>
                  <Face user={friend} size="sm" />
                  <span className="min-w-0 flex-1 truncate text-xs font-semibold">{name}</span>
                </span>
                {now ? (
                  <IconSend className="h-3.5 w-3.5 shrink-0 text-ink-muted" />
                ) : (
                  <span className="flex shrink-0 items-center gap-1 text-[11px] text-ink-muted">
                    <IconClock className="h-3 w-3" />
                    When online
                  </span>
                )}
              </button>
            );
          })}
          </>
        )}
      </div>
    </div>
  );
}

function Face({
  user,
  status,
  size = "md",
}: {
  user: FriendUser;
  status?: "on" | "game" | "busy" | "off";
  size?: "sm" | "md";
}) {
  const [broken, setBroken] = useState(false);
  // Streamer mode: neither picture nor initial, only the circle.
  const streamer = useStreamer((s) => s.active);
  const box = size === "sm" ? "h-6 w-6" : "h-9 w-9";
  return (
    <span className={cn("relative shrink-0", box)}>
      {streamer ? (
        <span className={cn("block rounded-pill bg-white/10", box)} />
      ) : user.avatar && !broken ? (
        <img
          src={user.avatar}
          alt=""
          draggable={false}
          onError={() => setBroken(true)}
          className={cn("rounded-pill object-cover", box)}
        />
      ) : (
        <span className={cn("grid place-items-center rounded-pill bg-white/10 font-bold text-ink-muted", box, size === "sm" ? "text-[10px]" : "text-sm")}>
          {user.displayName.slice(0, 1).toUpperCase()}
        </span>
      )}
      {status && (
        <span
          className={cn(
            "absolute -right-0.5 -bottom-0.5 h-3 w-3 rounded-pill border-2 border-[#07070a]",
            status === "on" && "bg-ok",
            status === "game" && "bg-accent",
            status === "busy" && "bg-live",
            status === "off" && "bg-ink-faint",
          )}
        />
      )}
    </span>
  );
}

/**
 * The friends marked as favorites, for the order, and the muted ones. The
 * settings are read when the panel opens — the console gets no word of
 * changes made meanwhile, and a favorite is set in the main window anyway.
 * Muting from here goes through the core, which tells the main window.
 */
function useFriendsConfig(): { favorites: string[]; muted: string[]; setMuted: (id: string, on: boolean) => void } {
  const [favorites, setFavorites] = useState<string[]>([]);
  const [muted, setMutedList] = useState<string[]>([]);
  useEffect(() => {
    if (!inTauri) return;
    let live = true;
    api
      .getConfig()
      .then((config) => {
        if (!live) return;
        setFavorites(config.friends.favorites);
        setMutedList(config.friends.muted ?? []);
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, []);
  const setMuted = (id: string, on: boolean) => {
    // Shown at once; the core's answer is the list as saved.
    setMutedList((list) => (on ? [...list.filter((x) => x !== id), id] : list.filter((x) => x !== id)));
    if (!inTauri) return;
    void friendsApi
      .mute(id, on)
      .then((config) => setMutedList(config.friends.muted))
      .catch(() => {});
  };
  return { favorites, muted, setMuted };
}

/** Die Uhr für „42 min" — eine halbe Minute genügt. */
function useNow(): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(timer);
  }, []);
  return now;
}
