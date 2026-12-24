import { useEffect, useId, useRef, useState, type FormEvent, type MouseEvent, type ReactNode, type RefObject } from "react";
import { cn } from "@/lib/cn";
import { useNow } from "@/lib/useNow";
import {
  canReceive,
  cancelSignIn,
  formatCode,
  friendsApi,
  inviteLink,
  presenceText,
  showSignInCard,
  startSignIn,
  useFriends,
  useFriendsExtra,
} from "@/lib/friends";
import { groupsApi, joinGroup, useGroups } from "@/lib/groups";
import { groupLine, inviteMessage, showsColdStart } from "@/lib/coldStart";
import {
  STATUS_LABEL,
  addAnswer,
  awayOrder,
  maskedCode,
  myStatus,
  newcomer,
  requestsSummary,
  seenWhileAway,
  shortLink,
  statusChoice,
  statusPatch,
  statusText,
  type AddOutcome,
  type MyStatus,
  type StatusChoice,
} from "@/lib/friendsPage";
import { openSettings } from "@/lib/settingsLink";
import { nameInLine, shownName, toggleRevealNames, useNamesHidden, useStreamer } from "@/lib/streamer";
import {
  megabytes,
  openClip,
  retryTransfers,
  shareApi,
  stopSending,
  useOutbox,
  useSendQueue,
  useShare,
  useTransferMemory,
} from "@/lib/share";
import { sender, unseenClips } from "@/lib/inbox";
import { markSeen } from "@/lib/useMarkSeen";
import { answerLeftText, FROM_THIS_PC, fromThisPc, waitingFor as waitingInOutbox, waitingLine } from "@/lib/waiting";
import { retrying, waitingFor } from "@/lib/sendQueue";
import { ago, foldedRows, friendStatus, groupFriends, pendingRows, type FriendStatus } from "@/lib/friendsList";
import { noun, rowTransfer, type Ended, type RowTransfer } from "@/lib/transferRows";
import { readOpen, writeOpen } from "@/lib/groupState";
import { useAnswerLeft } from "@/lib/offerClock";
import { clipName, formatDuration } from "@/lib/format";
import { fileUrl } from "@/lib/ipc";
import { toast } from "@/lib/toastBus";
import type { Clip, FriendMe, FriendPending, FriendPresence, FriendsConfig, FriendUser, Transfer } from "@/lib/types";
import { useEngine } from "@/store";
import { Button } from "@/components/ui/Button";
import { Card } from "@/components/ui/Card";
import { ReactionBar } from "@/components/Reactions";
import { ConfirmDelete } from "@/components/ui/ConfirmDelete";
import { Toggle } from "@/components/ui/Controls";
import { ProgressBar } from "@/components/ui/ProgressBar";
import { useMenu } from "@/components/ui/Menu";
import { Popover } from "@/components/ui/Popover";
import { useShallow } from "zustand/react/shallow";
import {
  IconCheck,
  IconClips,
  IconClock,
  IconClose,
  IconCopy,
  IconEye,
  IconFriends,
  IconGamepad,
  IconHash,
  IconHeart,
  IconLink,
  IconPlus,
  IconRetry,
  IconSend,
  IconSettings,
  IconSpeaker,
  IconSpeakerOff,
} from "@/components/icons";

/** Shows what the core answered — a refusal from the server reads as it is. */
function report(error: unknown) {
  toast("error", typeof error === "string" ? error : "Something went wrong.");
}

/** How long the hub may be away before the page says so — a start or a short
 *  drop only shows "Connecting…" in the chip. */
const AWAY_AFTER_MS = 4000;

export function Friends() {
  const signedIn = useFriends((s) => s.signedIn);
  return <div className="space-y-6 pb-12">{signedIn ? <SignedIn /> : <SignedOut />}</div>;
}

/** Title left, everything else on the right — built like Audio's. */
function Header({ children }: { children?: ReactNode }) {
  return (
    <header className="flex items-center gap-2.5 pt-10">
      <h1 className="display mr-auto text-4xl">Friends</h1>
      {children}
    </header>
  );
}

// --- Signed out ----------------------------------------------------------------

function SignedOut() {
  const signingIn = useFriends((s) => s.signingIn);
  const error = useFriendsExtra((s) => s.signInError);
  // The server turned the session away: said, not shown as a first visit.
  const signedOut = useFriendsExtra((s) => s.signedOut);
  // The red line below says why a sign-in failed — no toast as well.
  useEffect(showSignInCard, []);

  return (
    <>
      <Header />
      <div className="relative">
        <GhostList />
        <Card
          className="absolute top-14 left-1/2 flex w-[440px] max-w-full -translate-x-1/2 flex-col items-center gap-3.5
            px-8 pt-9 pb-8 text-center shadow-[0_24px_64px_rgba(0,0,0,0.55)]"
        >
          <span className="grid h-14 w-14 place-items-center rounded-pill bg-[#5865f2]/15 text-[#8891f7]">
            <DiscordGlyph className="h-7 w-7" />
          </span>
          {signingIn ? (
            <>
              <div className="space-y-1">
                <p className="text-lg font-semibold">Waiting for Discord…</p>
                <p className="text-[13px] text-ink-muted">Finish in your browser.</p>
              </div>
              <div className="flex gap-2">
                <Button variant="ghost" onClick={cancelSignIn}>
                  Cancel
                </Button>
                <Button onClick={startSignIn}>Open browser again</Button>
              </div>
            </>
          ) : (
            <>
              {signedOut ? (
                <p className="text-lg font-semibold">You were signed out</p>
              ) : (
                <div className="space-y-1">
                  <p className="text-lg font-semibold">See who is playing</p>
                  <p className="text-[13px] text-ink-muted">Send clips straight to friends</p>
                </div>
              )}
              <Button
                variant="primary"
                onClick={startSignIn}
                icon={error ? <IconRetry className="h-4 w-4" /> : <DiscordGlyph className="h-4 w-4" />}
              >
                {error ? "Try again" : signedOut ? "Sign in again" : "Sign in with Discord"}
              </Button>
              {error && <p className="text-[13px] text-live">{error}</p>}
              <p className="text-xs text-ink-faint">ClippiBoy only reads your Discord name and picture.</p>
            </>
          )}
        </Card>
      </div>
    </>
  );
}

/** What the list looks like once signed in, faint behind the sign-in card. */
const GHOST: { title: string; rows: { name: string; status: Status; line: string; game?: boolean }[] }[] = [
  {
    title: "In game",
    rows: [
      { name: "Alex", status: "playing", line: "Valorant · 1 h 15 min", game: true },
      { name: "Robin", status: "playing", line: "Counter-Strike 2 · 42 min", game: true },
    ],
  },
  {
    title: "Online",
    rows: [
      { name: "Sam", status: "online", line: "Online" },
      { name: "Kim", status: "busy", line: "Busy" },
    ],
  },
  {
    title: "Offline",
    rows: [
      { name: "Chris", status: "offline", line: "Last seen 12 min ago" },
      { name: "Jo", status: "offline", line: "Last seen yesterday" },
      { name: "Max", status: "offline", line: "Last seen 5 days ago" },
    ],
  },
];

function GhostList() {
  return (
    <div aria-hidden inert className="pointer-events-none mt-4 space-y-6 opacity-[0.22] blur-[0.6px] select-none">
      {GHOST.map((group) => (
        <section key={group.title}>
          <GroupTitle title={group.title} count={group.rows.length} />
          <Card className="divide-y divide-line">
            {group.rows.map((row) => (
              <div key={row.name} className={cn("flex items-center gap-4 px-5 py-3.5", row.status === "offline" && "opacity-60")}>
                <Avatar user={{ id: row.name, username: row.name, displayName: row.name, avatar: null }} status={row.status} />
                <div className="min-w-0 flex-1">
                  <p className="text-sm font-medium">{row.name}</p>
                  <p
                    className={cn(
                      "flex items-center gap-1.5 text-xs",
                      row.game ? "text-accent-bright" : row.status === "busy" ? "text-live" : "text-ink-muted",
                    )}
                  >
                    {row.game && <IconGamepad className="h-3.5 w-3.5" />}
                    {row.line}
                  </p>
                </div>
                {row.status !== "offline" && row.status !== "busy" && <IconSend className="h-4 w-4 text-ink-muted" />}
              </div>
            ))}
          </Card>
        </section>
      ))}
    </div>
  );
}

// --- Signed in -----------------------------------------------------------------

/** The last `clippiboy://add` link already put into the field. */
let takenAddSeq = 0;
/** The last `clippiboy://group` link already offered. */
let takenGroupSeq = 0;

function SignedIn() {
  const lists = useFriends((s) => s.lists);
  const presence = useFriends((s) => s.presence);
  const lastSeen = useFriends((s) => s.lastSeen);
  const connected = useFriends((s) => s.connected);
  const me = useFriends((s) => s.me);
  const add = useFriends((s) => s.add);
  const groupInvite = useFriends((s) => s.group);
  const loaded = useFriends((s) => s.loaded);
  const drop = useFriendsExtra((s) => s.drop);
  const favorites = useEngine((s) => s.config.friends.favorites);
  const streamer = useStreamer((s) => s.active);
  const away = useAfter(!connected, AWAY_AFTER_MS);
  const now = useNow();

  const addButton = useRef<HTMLSpanElement>(null);
  const [adding, setAdding] = useState<{ query: string; key: number } | null>(null);

  // "Open ClippiBoy" after "Add <name> as friend" on the website: the code
  // waits in the open popover, sending stays the user's click.
  useEffect(() => {
    if (!add || add.seq <= takenAddSeq) return;
    takenAddSeq = add.seq;
    setAdding({ query: formatCode(add.code), key: add.seq });
  }, [add]);

  // "Open ClippiBoy" after "Join" on a group link's page: asked here, once.
  const [joining, setJoining] = useState<string | null>(null);
  useEffect(() => {
    if (!groupInvite || groupInvite.seq <= takenGroupSeq) return;
    takenGroupSeq = groupInvite.seq;
    setJoining(groupInvite.code);
  }, [groupInvite]);

  const transfers = useShare((s) => s.transfers);
  const ended = useTransferMemory((s) => s.ended);
  const library = useEngine((s) => s.clips);
  const inbox = unseenClips(library);
  const groups = groupFriends(lists.friends, presence, lastSeen, favorites);
  const pending = pendingRows(lists.incoming, lists.outgoing, transfers);

  // Unreachable: one greyed group with the last known state, nothing to send.
  const awayList = away ? awayOrder(lists.friends, lastSeen, drop) : [];
  const awaySeen: Record<string, number> = {};
  for (const friend of awayList) {
    const at = seenWhileAway(friend.id, lastSeen, drop);
    if (at !== undefined) awaySeen[friend.id] = at;
  }

  return (
    <>
      <Header>
        {streamer && (
          <span className="mr-1.5 rounded-pill bg-accent/20 px-2.5 py-[3px] text-xs font-medium text-accent-bright">
            Streamer mode
          </span>
        )}
        {streamer && <RevealNames className="-ml-1.5 mr-1.5" />}
        <StatusChip me={me} connected={connected} />
        <span ref={addButton}>
          <Button
            variant="primary"
            icon={<IconPlus className="h-4 w-4" />}
            aria-expanded={adding !== null}
            onClick={() => setAdding((open) => (open ? null : { query: "", key: Date.now() }))}
          >
            Add friend
          </Button>
        </span>
      </Header>

      {adding && (
        <AddFriendPopover
          key={adding.key}
          anchor={addButton}
          me={me}
          initialQuery={adding.query}
          onClose={() => setAdding(null)}
        />
      )}

      {away && (
        <Card className="flex items-center gap-4 px-5 py-4">
          <span className="h-[7px] w-[7px] shrink-0 rounded-pill bg-warn shadow-[0_0_0_3px_rgba(245,158,11,0.2)]" />
          <div className="min-w-0 flex-1">
            <p className="text-sm font-semibold">Can't reach the friends server</p>
            <p className="mt-0.5 text-[13px] text-ink-muted">Trying again by itself</p>
          </div>
          <RetryNow />
        </Card>
      )}

      {joining && <JoinGroupCard code={joining} onDone={() => setJoining(null)} />}

      {inbox.length > 0 && <Inbox clips={inbox} now={now} />}

      {pending.length > 0 && (
        <section>
          <GroupTitle title="Pending" count={pending.length} />
          <Card className="divide-y divide-line">
            {pending.map((row) =>
              row.kind === "offer" ? (
                <OfferRow key={`offer-${row.transfer.id}`} transfer={row.transfer} presence={presence} />
              ) : (
                <RequestRow key={`${row.kind}-${row.request.id}`} request={row.request} incoming={row.kind === "request"} now={now} />
              ),
            )}
          </Card>
        </section>
      )}

      {lists.friends.length === 0 ? (
        // Below the Inbox and the requests; until the lists came, nothing.
        showsColdStart({ signedIn: true, loaded, lists }) && <ColdStartCard me={me} streamer={streamer} />
      ) : away ? (
        <Group title="Friends" friends={awayList} presence={{}} lastSeen={awaySeen} now={now} transfers={transfers} ended={ended} />
      ) : (
        <>
          <Group title="In game" friends={groups.playing} {...{ presence, lastSeen, now, transfers, ended }} />
          <Group title="Online" friends={groups.online} {...{ presence, lastSeen, now, transfers, ended }} />
          <Group title="Offline" friends={groups.offline} collapsible {...{ presence, lastSeen, now, transfers, ended }} />
        </>
      )}
    </>
  );
}

/** Dials the friends server at once. Rests for a second after a press, so
 *  quick clicks do not queue up dials. */
function RetryNow() {
  const [resting, setResting] = useState(false);
  const timer = useRef(0);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const press = () => {
    setResting(true);
    void friendsApi.reconnect().catch(() => {});
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setResting(false), 1000);
  };
  return (
    <Button size="sm" disabled={resting} onClick={press}>
      Retry now
    </Button>
  );
}

/** Copies and says so on the button for a moment. */
function useCopy(): [string | null, (what: string, text: string) => void] {
  const [copied, setCopied] = useState<string | null>(null);
  const timer = useRef(0);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const copy = (what: string, text: string) => {
    void navigator.clipboard
      .writeText(text)
      .then(() => {
        setCopied(what);
        window.clearTimeout(timer.current);
        timer.current = window.setTimeout(() => setCopied(null), 1500);
      })
      .catch(() => toast("error", "Could not copy to the clipboard."));
  };
  return [copied, copy];
}

/**
 * No friends yet: in place of the list, one's invite link, a message for
 * Discord ready to paste, and the group link that brings a whole group in.
 */
function ColdStartCard({ me, streamer }: { me: FriendMe | null; streamer: boolean }) {
  const [copied, copy] = useCopy();
  const link = me ? inviteLink(me.friendCode) : null;
  const iconButton = "grid h-7 w-7 shrink-0 place-items-center rounded-pill text-ink transition-colors hover:bg-hover";
  return (
    <Card className="mx-auto mt-6 flex w-[480px] max-w-full flex-col gap-3 px-6 pt-7 pb-5">
      <div className="flex flex-col items-center gap-3 text-center">
        <span className="grid h-14 w-14 place-items-center rounded-pill bg-accent/15 text-accent-bright">
          <IconFriends className="h-7 w-7" />
        </span>
        <div className="space-y-1">
          <p className="text-lg font-semibold">No friends yet</p>
          <p className="text-[13px] text-ink-muted">Bring them in with a link</p>
        </div>
      </div>
      {link && me && (
        <>
          <div className="mt-2 flex h-10 items-center gap-2.5 rounded-inner bg-elevated pr-1.5 pl-3.5 text-[13px]">
            <IconLink className="h-4 w-4 shrink-0 text-ink-muted" />
            Invite link
            <span className="ml-auto truncate text-ink-muted">{streamer ? "Hidden" : shortLink(me.friendCode)}</span>
            <button
              aria-label="Copy invite link"
              title="Copy invite link"
              onClick={() => copy("link", link)}
              className={iconButton}
            >
              {copied === "link" ? <IconCheck className="h-[15px] w-[15px] text-ok" /> : <IconCopy className="h-[15px] w-[15px]" />}
            </button>
          </div>
          <div className="flex items-start gap-2.5 rounded-inner bg-elevated py-2.5 pr-1.5 pl-3.5">
            <p className="min-w-0 flex-1 text-[13px] leading-relaxed text-ink-muted">
              {streamer ? inviteMessage("clippiboy.com/i/••••••••") : inviteMessage(link)}
            </p>
            <button
              aria-label="Copy message for Discord"
              title="Copy message for Discord"
              onClick={() => copy("message", inviteMessage(link))}
              className={iconButton}
            >
              {copied === "message" ? <IconCheck className="h-[15px] w-[15px] text-ok" /> : <IconCopy className="h-[15px] w-[15px]" />}
            </button>
          </div>
          <div className="mx-1 mt-1 border-t border-white/8" />
          <GroupLinks streamer={streamer} />
        </>
      )}
    </Card>
  );
}

/**
 * The same, short, where a clip is about to go and nobody is there to take
 * it: the send picker.
 */
export function ColdStartShort({ me, onAdd }: { me: FriendMe | null; onAdd: () => void }) {
  const [copied, copy] = useCopy();
  const groups = useGroups((s) => s.groups);
  useEffect(() => {
    void groupsApi.refresh().catch(() => {});
  }, []);
  if (!me) return null;
  const link = inviteLink(me.friendCode);
  const group = groups[0];
  const check = <IconCheck className="h-3.5 w-3.5 text-ok" />;
  return (
    <div className="rounded-inner bg-elevated px-4 py-3">
      <div className="flex items-center gap-3">
        <p className="flex-1 text-sm text-ink-muted">No friends yet.</p>
        <Button size="sm" variant="primary" icon={<IconPlus className="h-4 w-4" />} onClick={onAdd}>
          Add friend
        </Button>
      </div>
      <div className="mt-2.5 flex flex-wrap gap-2">
        <Button size="sm" icon={copied === "link" ? check : <IconLink className="h-3.5 w-3.5" />} onClick={() => copy("link", link)}>
          {copied === "link" ? "Copied" : "Copy invite link"}
        </Button>
        <Button
          size="sm"
          icon={copied === "message" ? check : <IconCopy className="h-3.5 w-3.5" />}
          title="A message with your invite link, ready for Discord"
          onClick={() => copy("message", inviteMessage(link))}
        >
          {copied === "message" ? "Copied" : "Copy for Discord"}
        </Button>
        <Button
          size="sm"
          icon={copied === "group" ? check : <IconFriends className="h-3.5 w-3.5" />}
          title="Everyone who joins becomes friends with everyone in it"
          onClick={() => {
            if (group) copy("group", group.url);
            else
              void groupsApi
                .create()
                .then(() => {
                  const made = useGroups.getState().groups[0];
                  if (made) copy("group", made.url);
                })
                .catch(report);
          }}
        >
          {copied === "group" ? "Copied" : group ? "Copy group link" : "Create group link"}
        </Button>
      </div>
    </div>
  );
}

/**
 * "Group invite link": one's own links (three at most, seven days each) with
 * how many joined, to copy or take back, and a new one.
 */
function GroupLinks({ streamer }: { streamer: boolean }) {
  const { groups, max, busy } = useGroups(useShallow((s) => ({ groups: s.groups, max: s.max, busy: s.busy })));
  const [copied, copy] = useCopy();
  const now = useNow();
  useEffect(() => {
    void groupsApi.refresh().catch(() => {});
  }, []);
  const row = "flex h-10 items-center gap-2.5 px-1.5 text-[13px] text-ink/80";
  const iconButton = "grid h-7 w-7 shrink-0 place-items-center rounded-pill text-ink transition-colors hover:bg-hover";
  const create = () =>
    void groupsApi
      .create()
      .then(() => {
        const made = useGroups.getState().groups[0];
        if (made) copy(made.code, made.url);
      })
      .catch(report);
  return (
    <>
      <div className={row}>
        <IconFriends className="h-4 w-4 shrink-0 text-ink-muted" />
        <span title="Everyone who joins becomes friends with everyone in it">Group invite link</span>
        {groups.length < max && (
          <Button
            size="xs"
            className="ml-auto"
            disabled={busy}
            icon={<IconPlus className="h-3.5 w-3.5" />}
            title="A new link, open for 7 days, for up to 25 people"
            onClick={create}
          >
            {groups.length === 0 ? "Create" : "New"}
          </Button>
        )}
      </div>
      {groups.map((group) => (
        <div key={group.code} className={cn(row, "pl-8")}>
          <span className="min-w-0 truncate text-ink-muted">{streamer ? "Hidden" : group.url.replace(/^https:\/\//, "")}</span>
          <span className="ml-auto shrink-0 text-xs text-ink-faint">{groupLine(group, now)}</span>
          <button
            aria-label="Copy group link"
            title="Copy group link"
            onClick={() => copy(group.code, group.url)}
            className={iconButton}
          >
            {copied === group.code ? <IconCheck className="h-[15px] w-[15px] text-ok" /> : <IconCopy className="h-[15px] w-[15px]" />}
          </button>
          <button
            aria-label="Take back group link"
            title="Take back — nobody joins any more; friends stay friends"
            disabled={busy}
            onClick={() => void groupsApi.revoke(group.code).catch(report)}
            className={cn(iconButton, "text-ink-muted hover:text-live")}
          >
            <IconClose className="h-[15px] w-[15px]" />
          </button>
        </div>
      ))}
    </>
  );
}

/** A group link handed over by "Open ClippiBoy": joining is a click here, never the link alone. */
function JoinGroupCard({ code, onDone }: { code: string; onDone: () => void }) {
  const [busy, setBusy] = useState(false);
  const join = () => {
    setBusy(true);
    joinGroup(code)
      .then((count) => {
        toast("ok", count === 0 ? "You joined the group." : `You joined the group — ${count} new ${count === 1 ? "friend" : "friends"}.`);
        onDone();
      })
      .catch((err) => {
        report(err);
        setBusy(false);
      });
  };
  return (
    <Card className="flex items-center gap-4 px-5 py-4">
      <span className="grid h-9 w-9 shrink-0 place-items-center rounded-pill bg-accent/15 text-accent-bright">
        <IconFriends className="h-[18px] w-[18px]" />
      </span>
      <div className="min-w-0 flex-1">
        <p className="text-sm font-semibold">Join this group?</p>
        <p className="mt-0.5 text-[13px] text-ink-muted">You become friends with everyone in it</p>
      </div>
      <Button size="sm" variant="ghost" disabled={busy} onClick={onDone}>
        Not now
      </Button>
      <Button size="sm" variant="primary" disabled={busy} onClick={join}>
        Join
      </Button>
    </Card>
  );
}

// --- Status --------------------------------------------------------------------

const CHOICES: StatusChoice[] = ["online", "busy", "invisible"];

/** The dot in the chip and the menu: the same colours as on the friends. */
function StatusDot({ status }: { status: MyStatus }) {
  return (
    <span
      className={cn(
        "h-[7px] w-[7px] shrink-0 rounded-pill",
        status === "online" && "bg-ok",
        status === "busy" && "bg-live",
        status === "invisible" && "shadow-[inset_0_0_0_1.5px_var(--color-ink-muted)]",
        status === "connecting" && "bg-warn shadow-[0_0_0_3px_rgba(245,158,11,0.2)]",
      )}
    />
  );
}

function StatusChip({ me, connected }: { me: FriendMe | null; connected: boolean }) {
  const { config, patchConfig } = useEngine(useShallow((s) => ({ config: s.config.friends, patchConfig: s.patchConfig })));
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLSpanElement>(null);
  const status = myStatus(config, connected);

  return (
    <>
      <span ref={anchor}>
        <button
          aria-haspopup="dialog"
          aria-expanded={open}
          aria-label={`Your status: ${STATUS_LABEL[status]}`}
          onClick={() => setOpen((v) => !v)}
          className="flex h-10 items-center gap-2 rounded-pill border border-line bg-surface pr-3 pl-[5px] text-[13px]
            font-medium transition-colors hover:bg-elevated"
        >
          {me ? <Avatar user={me} size="sm" own /> : <span className="h-[22px] w-[22px] rounded-pill bg-elevated" />}
          <StatusDot status={status} />
          {STATUS_LABEL[status]}
          <svg viewBox="0 0 12 12" aria-hidden className="ml-0.5 h-2.5 w-2.5 text-ink-muted" fill="currentColor">
            <path d="M2.5 4.5h7L6 8.5Z" />
          </svg>
        </button>
      </span>
      {open && (
        <Popover anchor={anchor} label="Your status" onClose={() => setOpen(false)} anchorEdge="right">
          <StatusMenu
            current={statusChoice(config)}
            status={config.status}
            onPick={(choice, text) => {
              setOpen(false);
              // The text goes in the same patch: two patches from one snapshot
              // would let the second undo the first.
              void patchConfig({ friends: { ...useEngine.getState().config.friends, ...statusPatch(choice, text) } });
            }}
            onStatus={(text) => void patchConfig({ friends: { ...useEngine.getState().config.friends, status: text } })}
            onSettings={() => {
              setOpen(false);
              openSettings("friends");
            }}
          />
        </Popover>
      )}
    </>
  );
}

/** The status menu's column, and the Requests card that folds out beside it. */
const MENU_COLUMN = 268;
const MENU_CARD = 292;
/** `p-1.5` around, and the gap between the two. */
const MENU_PAD = 6;
const MENU_ITEM = "flex h-9 w-full items-center gap-2.5 rounded-[10px] px-3 text-left text-[13px] font-medium transition-colors";
const MENU_DIVIDER = "mx-2 my-1.5 border-t border-white/8";

function StatusMenu({
  current,
  status,
  onPick,
  onStatus,
  onSettings,
}: {
  current: StatusChoice;
  status: string;
  /** With the status text as it stands, saved together. */
  onPick: (choice: StatusChoice, text: string) => void;
  onStatus: (text: string) => void;
  onSettings: () => void;
}) {
  const [text, setText] = useState(status);
  // Saved on Enter, on leaving the field, and when the menu closes.
  const latest = useRef({ text, status, onStatus });
  latest.current = { text, status, onStatus };
  // A pick saves the text along with it; closing must not save it again.
  const picked = useRef(false);
  const save = () => {
    const { text, status, onStatus } = latest.current;
    if (picked.current) return;
    if (statusText(text) !== status) onStatus(statusText(text));
  };
  useEffect(() => save, []);

  const { friends, patchConfig } = useEngine(useShallow((s) => ({ friends: s.config.friends, patchConfig: s.patchConfig })));
  const me = useFriends((s) => s.me);
  // From the latest settings: a switch flipped right after another must not undo it.
  const patch = (change: Partial<FriendsConfig>) =>
    void patchConfig({ friends: { ...useEngine.getState().config.friends, ...change } });
  const allow = me?.allowRequests ?? true;
  const friendOnLinks = friends.friendOnLinks ?? true;

  // Always opens folded; Requests folds the card out to the left.
  const [requests, setRequests] = useState(false);
  const cardId = useId();
  const requestsRow = useRef<HTMLButtonElement>(null);
  const card = useRef<HTMLDivElement>(null);
  const focusCard = useRef(false);
  useEffect(() => {
    if (!requests || !focusCard.current) return;
    focusCard.current = false;
    card.current?.querySelector<HTMLElement>("button:not([disabled])")?.focus({ preventScroll: true });
  }, [requests]);

  return (
    <div
      style={{ width: requests ? MENU_COLUMN + MENU_CARD + 3 * MENU_PAD : MENU_COLUMN + 2 * MENU_PAD }}
      className="flex overflow-hidden p-1.5 transition-[width] duration-[280ms] ease-[var(--ease-out-soft)] motion-reduce:transition-none"
    >
      <div className="shrink-0" style={{ width: MENU_COLUMN }}>
        {CHOICES.map((choice) => (
          <button
            key={choice}
            aria-pressed={current === choice}
            data-autofocus={current === choice || undefined}
            onClick={() => {
              picked.current = true;
              onPick(choice, text);
            }}
            className={cn(MENU_ITEM, current === choice ? "bg-white/8" : "hover:bg-hover")}
          >
            <StatusDot status={choice} />
            <span className="flex-1">{STATUS_LABEL[choice]}</span>
            {current === choice && <IconCheck className="h-4 w-4 text-ink-muted" />}
          </button>
        ))}
        <div className={MENU_DIVIDER} />
        <input
          value={text}
          maxLength={60}
          onChange={(e) => setText(e.target.value)}
          onBlur={save}
          onKeyDown={(e) => {
            if (e.key === "Enter") (e.target as HTMLInputElement).blur();
          }}
          placeholder="What are you up to?"
          aria-label="Your status text"
          className="h-[34px] w-full rounded-pill border border-line bg-surface px-3 text-[13px] outline-none
            transition-colors placeholder:text-ink-faint focus:border-line-strong"
        />
        <div className={MENU_DIVIDER} />
        <MenuSwitch
          icon={<IconGamepad className="h-4 w-4 text-ink-muted" />}
          label="Show what I'm playing"
          checked={friends.shareGame}
          onChange={(shareGame) => patch({ shareGame })}
        />
        <button
          ref={requestsRow}
          aria-expanded={requests}
          aria-controls={cardId}
          onClick={() => setRequests((v) => !v)}
          // Right goes into the card, left folds it away again.
          onKeyDown={(e) => {
            if (e.key === "ArrowRight") {
              e.preventDefault();
              focusCard.current = true;
              if (requests) card.current?.querySelector<HTMLElement>("button:not([disabled])")?.focus();
              else setRequests(true);
            } else if (e.key === "ArrowLeft" && requests) {
              e.preventDefault();
              setRequests(false);
            }
          }}
          className={cn(MENU_ITEM, requests ? "bg-white/8" : "hover:bg-hover")}
        >
          <IconFriends className="h-4 w-4 text-ink-muted" />
          <span className="flex-1">Requests</span>
          <span className="text-ink-muted">{requestsSummary(allow, friends.nameOnLinks, friendOnLinks)}</span>
          <svg
            viewBox="0 0 12 12"
            aria-hidden
            className={cn(
              "size-2.5 text-ink-muted transition-transform duration-[280ms] ease-[var(--ease-out-soft)] motion-reduce:transition-none",
              requests && "rotate-180",
            )}
            fill="none"
            stroke="currentColor"
            strokeWidth="1.6"
            strokeLinecap="round"
            strokeLinejoin="round"
          >
            <path d="M4.5 2.5 8 6l-3.5 3.5" />
          </svg>
        </button>
        <div className={MENU_DIVIDER} />
        <button onClick={onSettings} className={cn(MENU_ITEM, "hover:bg-hover")}>
          <IconSettings className="h-4 w-4 text-ink-muted" />
          Friends settings
        </button>
      </div>
      {/* Folded, it is out of reach — inert, not only out of sight. */}
      <div
        ref={card}
        id={cardId}
        role="group"
        aria-label="Requests"
        inert={!requests}
        onKeyDown={(e) => {
          if (e.key !== "ArrowLeft") return;
          e.preventDefault();
          setRequests(false);
          requestsRow.current?.focus();
        }}
        style={{ width: MENU_CARD, marginLeft: MENU_PAD }}
        className={cn(
          "shrink-0 self-stretch rounded-[12px] bg-white/4 p-1",
          "transition-[opacity,transform] duration-[280ms] ease-[var(--ease-out-soft)] motion-reduce:transition-none",
          requests ? "translate-x-0 opacity-100 delay-[60ms]" : "-translate-x-3 opacity-0",
        )}
      >
        <p className="px-3 pt-1.5 pb-0.5 text-[11px] font-medium tracking-wide text-ink-faint uppercase">Requests</p>
        <MenuSwitch
          label="Accept friend requests"
          checked={allow}
          disabled={!me}
          onChange={(on) => void friendsApi.setAllowRequests(on).catch(report)}
        />
        <MenuSwitch label="My name on share links" checked={friends.nameOnLinks} onChange={(nameOnLinks) => patch({ nameOnLinks })} />
        <MenuSwitch
          label="Requests from my share links"
          checked={friendOnLinks}
          disabled={!friends.nameOnLinks}
          onChange={(friendOnLinks) => patch({ friendOnLinks })}
        />
      </div>
    </div>
  );
}

/** A switch row sized for a menu: the label left, the app's own Toggle right. */
function MenuSwitch({
  icon,
  label,
  checked,
  disabled,
  onChange,
}: {
  icon?: ReactNode;
  label: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (on: boolean) => void;
}) {
  return (
    <div
      className={cn(
        "flex min-h-10 items-center gap-2.5 rounded-[10px] px-3 text-[13px] font-medium",
        disabled && "text-ink-muted",
      )}
    >
      {icon}
      <span className="flex-1">{label}</span>
      <Toggle checked={checked} disabled={disabled} onChange={onChange} label={label} />
    </div>
  );
}

// --- Add friend ----------------------------------------------------------------

function AddFriendPopover({
  anchor,
  me,
  initialQuery,
  onClose,
}: {
  anchor: RefObject<HTMLElement | null>;
  me: FriendMe | null;
  initialQuery: string;
  onClose: () => void;
}) {
  return (
    <Popover anchor={anchor} label="Add friend" onClose={onClose} className="w-[440px] max-w-[calc(100vw-16px)]">
      <AddFriendForm me={me} initialQuery={initialQuery} className="p-3" />
    </Popover>
  );
}

/**
 * The field for a Discord username or friend code, its answer, and one's own
 * invite link and code — in the Add friend popover, and in the send picker
 * when there is nobody to send to yet.
 */
/** The eye that shows friends' names and pictures for a few seconds while
 *  streamer mode hides them — again, and they hide at once. */
export function RevealNames({ className }: { className?: string }) {
  const revealed = useStreamer((s) => s.revealed);
  return (
    <button
      aria-label="Show names for 5 seconds"
      title="Show names for 5 seconds"
      aria-pressed={revealed}
      onClick={() => toggleRevealNames(5000)}
      className={cn(
        "grid h-7 w-7 shrink-0 place-items-center rounded-pill transition-colors hover:bg-hover hover:text-ink",
        revealed ? "text-ink" : "text-ink-muted",
        className,
      )}
    >
      <IconEye className="h-[15px] w-[15px]" />
    </button>
  );
}

export function AddFriendForm({
  me,
  initialQuery = "",
  className,
}: {
  me: FriendMe | null;
  initialQuery?: string;
  className?: string;
}) {
  const [query, setQuery] = useState(initialQuery);
  const [busy, setBusy] = useState(false);
  /** The outcome and who was already there, so the newcomer can be named. */
  const [result, setResult] = useState<{ outcome: AddOutcome; before: Set<string> } | null>(null);
  const lists = useFriends((s) => s.lists);
  const streamer = useStreamer((s) => s.active);
  const hidden = useNamesHidden();
  const [revealed, setRevealed] = useState(false);
  const [copied, copy] = useCopy();
  const input = useRef<HTMLInputElement>(null);

  useEffect(() => {
    input.current?.focus();
    input.current?.select();
  }, []);

  // The eye shows the code for a few seconds, then streamer mode hides it again.
  useEffect(() => {
    if (!revealed) return;
    const timer = window.setTimeout(() => setRevealed(false), 5000);
    return () => window.clearTimeout(timer);
  }, [revealed]);

  const submit = (event: FormEvent) => {
    event.preventDefault();
    const text = query.trim();
    if (!text || busy) return;
    const { friends, outgoing } = useFriends.getState().lists;
    const before = new Set([...friends, ...outgoing].map((u) => u.id));
    setBusy(true);
    setResult(null);
    friendsApi
      .request(text)
      .then((status) => {
        setQuery("");
        setResult({ outcome: { ok: true, status }, before });
      })
      .catch((err) => setResult({ outcome: { ok: false, error: String(err) }, before }))
      .finally(() => setBusy(false));
  };

  const answer =
    result &&
    addAnswer(
      result.outcome,
      result.outcome.ok && !hidden
        ? (newcomer(result.before, result.outcome.status === "accepted" ? lists.friends : lists.outgoing)?.displayName ?? null)
        : null,
    );

  const row = "flex h-10 items-center gap-2.5 px-1.5 text-[13px] text-ink/80";
  const iconButton =
    "grid h-7 w-7 shrink-0 place-items-center rounded-pill text-ink transition-colors hover:bg-hover";

  return (
    <div className={className}>
      <form onSubmit={submit} className="flex gap-2">
        <input
          ref={input}
          value={query}
          onChange={(e) => {
            setQuery(e.target.value);
            setResult(null);
          }}
          placeholder="Discord username or friend code"
          aria-label="Discord username or friend code"
          className="h-10 min-w-0 flex-1 rounded-pill border border-line bg-surface px-4 text-sm outline-none
            transition-colors placeholder:text-ink-faint focus:border-line-strong"
        />
        <Button type="submit" variant="primary" disabled={!query.trim() || busy}>
          Add
        </Button>
      </form>
      {answer && (
        <div
          role="status"
          className={cn(
            "mx-2 mt-2.5 flex items-center gap-1.5 text-xs",
            answer.tone === "ok" ? "text-ok" : answer.tone === "info" ? "text-ink-muted" : "text-live",
          )}
        >
          {answer.tone === "bad" ? <IconClose className="h-3.5 w-3.5 shrink-0" /> : <IconCheck className="h-3.5 w-3.5 shrink-0" />}
          <span className="min-w-0 flex-1">{answer.text}</span>
          {/* Not on ClippiBoy yet: the link brings them, and then the request. */}
          {answer.invite && me && (
            <Button
              size="sm"
              className="-my-1 shrink-0"
              icon={copied === "invite" ? <IconCheck className="h-3.5 w-3.5 text-ok" /> : <IconLink className="h-3.5 w-3.5" />}
              onClick={() => copy("invite", inviteLink(me.friendCode))}
            >
              {copied === "invite" ? "Copied" : "Copy invite link"}
            </Button>
          )}
        </div>
      )}
      {me && (
        <>
          <div className="mx-1 my-2.5 border-t border-white/8" />
          <div className={row}>
            <IconLink className="h-4 w-4 shrink-0 text-ink-muted" />
            Invite link
            <span className="ml-auto truncate text-ink-muted">{streamer ? "Hidden" : shortLink(me.friendCode)}</span>
            <button
              aria-label="Copy invite link"
              title="Copy invite link"
              onClick={() => copy("link", inviteLink(me.friendCode))}
              className={iconButton}
            >
              {copied === "link" ? <IconCheck className="h-[15px] w-[15px] text-ok" /> : <IconCopy className="h-[15px] w-[15px]" />}
            </button>
          </div>
          <GroupLinks streamer={streamer} />
          <div className={row}>
            <IconHash className="h-4 w-4 shrink-0 text-ink-muted" />
            Your code
            <span className="ml-auto font-mono text-ink tracking-[0.04em]">
              {streamer && !revealed ? maskedCode(me.friendCode) : formatCode(me.friendCode)}
            </span>
            {streamer && (
              <button
                aria-label="Show the code for a moment"
                title="Show the code for a moment"
                aria-pressed={revealed}
                onClick={() => setRevealed((v) => !v)}
                className={cn(iconButton, !revealed && "text-ink-muted")}
              >
                <IconEye className="h-[15px] w-[15px]" />
              </button>
            )}
            <button
              aria-label="Copy your friend code"
              title="Copy your friend code"
              onClick={() => copy("code", formatCode(me.friendCode))}
              className={iconButton}
            >
              {copied === "code" ? <IconCheck className="h-[15px] w-[15px] text-ok" /> : <IconCopy className="h-[15px] w-[15px]" />}
            </button>
          </div>
          {!me.allowRequests && (
            <>
              <div className="mx-1 my-2.5 border-t border-white/8" />
              <div className={cn(row, "text-ink-muted")}>
                <span className="flex-1">You don't accept requests right now</span>
                <Button size="sm" onClick={() => void friendsApi.setAllowRequests(true).catch(report)}>
                  Turn on
                </Button>
              </div>
            </>
          )}
        </>
      )}
    </div>
  );
}

/** A group's small title with its count, like the day groups in Clips. */
function GroupTitle({ title, count, children }: { title: string; count: number; children?: ReactNode }) {
  return (
    <div className="mb-2.5 flex items-center gap-2.5">
      <h2 className="flex items-baseline gap-2.5 text-[15px] font-semibold text-ink/80">
        {title}
        <span className="text-[13px] font-normal text-ink-faint tabular-nums">{count}</span>
      </h2>
      {children}
    </div>
  );
}

/** Round chevron like a settings group's, for the Offline group. */
function Chevron({ open, label, onClick }: { open: boolean; label: string; onClick: () => void }) {
  return (
    <button
      type="button"
      aria-expanded={open}
      aria-label={label}
      title={open ? "Hide offline" : "Show offline"}
      onClick={onClick}
      className="ml-auto grid size-6 shrink-0 place-items-center rounded-pill border border-line bg-elevated
        text-ink-muted transition-colors hover:bg-hover hover:text-ink"
    >
      <svg
        viewBox="0 0 12 12"
        aria-hidden
        className={cn(
          "size-2.5 transition-transform duration-200 ease-[var(--ease-out-soft)] motion-reduce:transition-none",
          open && "rotate-180",
        )}
        fill="none"
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinecap="round"
        strokeLinejoin="round"
      >
        <path d="M2.5 4.5 6 8l3.5-3.5" />
      </svg>
    </button>
  );
}

const ROW = "flex min-h-[62px] items-center gap-3.5 px-5 py-2.5";
/** Round icon button in a row. */
const ICON_BUTTON =
  "grid h-[30px] w-[30px] shrink-0 place-items-center rounded-pill transition-colors hover:bg-hover hover:text-ink";

function RequestRow({ request, incoming, now }: { request: FriendPending; incoming: boolean; now: number }) {
  const hidden = useNamesHidden();
  const [busy, setBusy] = useState(false);
  const [blocking, setBlocking] = useState(false);
  const run = (action: Promise<void>) => {
    setBusy(true);
    action.catch(report).finally(() => setBusy(false));
  };
  return (
    <div className={ROW}>
      <span className={cn("contents", !incoming && "[&>*]:opacity-55")}>
        <Avatar user={request} />
        <div className="min-w-0 flex-1">
          <p className="truncate text-sm font-medium">{shownName(request.displayName, hidden)}</p>
          <p className="mt-0.5 truncate text-xs text-ink-muted">
            {incoming ? "Friend request" : "Request sent"} · {ago(request.since, now)}
          </p>
        </div>
      </span>
      {incoming && blocking ? (
        <ConfirmBlock
          name={shownName(request.displayName, hidden)}
          onConfirm={() => {
            setBlocking(false);
            run(friendsApi.block(request.id));
          }}
          onCancel={() => setBlocking(false)}
        />
      ) : incoming ? (
        <div className="flex gap-2">
          {/* No blind block: the eye in the header shows who it is. */}
          {!hidden && (
            <Button size="sm" variant="ghost" disabled={busy} onClick={() => setBlocking(true)}>
              Block
            </Button>
          )}
          <Button size="sm" variant="ghost" disabled={busy} onClick={() => run(friendsApi.remove(request.id))}>
            Decline
          </Button>
          <Button size="sm" variant="primary" disabled={busy} onClick={() => run(friendsApi.accept(request.id))}>
            Accept
          </Button>
        </div>
      ) : (
        <Button
          size="sm"
          variant="ghost"
          disabled={busy}
          className="opacity-70 hover:opacity-100"
          onClick={() => run(friendsApi.remove(request.id))}
        >
          Withdraw
        </Button>
      )}
    </div>
  );
}

/** Asks once, in the row, before someone is blocked — like Remove friend. */
function ConfirmBlock({ name, onConfirm, onCancel }: { name: string; onConfirm: () => void; onCancel: () => void }) {
  return (
    <ConfirmDelete
      question={`Block ${name}?`}
      origin="right"
      confirmLabel="Block"
      confirmTitle="Block — no more requests or clips from them"
      cancelLabel="Don't block"
      cancelTitle="Don't block — Escape does the same"
      onConfirm={onConfirm}
      onCancel={onCancel}
    />
  );
}

/** A clip someone wants to send: who, what, and the answer. */
function OfferRow({ transfer: t, presence }: { transfer: Transfer; presence: Record<string, FriendPresence> }) {
  const friend = useFriends((s) => s.lists.friends.find((f) => f.id === t.friendId));
  const [busy, setBusy] = useState(false);
  const run = (action: Promise<void>) => {
    setBusy(true);
    action.catch(report).finally(() => setBusy(false));
  };
  const user = friend ?? { id: t.friendId, username: t.friendName, displayName: t.friendName, avatar: null };
  const hidden = useNamesHidden();
  const what = noun(t);
  return (
    <div className={ROW}>
      <Avatar user={user} status={friendStatus(presence[t.friendId])} />
      <div className="min-w-0 flex-1">
        <p className="truncate text-sm font-medium">{shownName(user.displayName, hidden)}</p>
        <p className="mt-0.5 truncate text-xs text-ink-muted">
          Wants to send you a {what} · {t.name} · {megabytes(t.size)}
        </p>
      </div>
      {/* The offer carries no picture — a still in the clip's colours of the
          gallery stands in for one. */}
      <span
        aria-hidden
        className="grid h-9 w-16 shrink-0 place-items-center rounded-lg bg-[linear-gradient(135deg,#34183a_0%,#160b1c_50%,#000_100%)]
          text-[10px] font-semibold text-white/70"
      >
        {!t.screenshot && t.durationMs > 0 ? formatDuration(t.durationMs) : null}
      </span>
      <AnswerLeft id={t.id} />
      <div className="flex gap-2">
        <Button size="sm" variant="ghost" disabled={busy} onClick={() => run(shareApi.decline(t.id))}>
          Decline
        </Button>
        <Button size="sm" variant="primary" disabled={busy} onClick={() => run(shareApi.accept(t.id))}>
          Accept
        </Button>
      </div>
    </div>
  );
}

/** The seconds an offer has left before it is missed — red for the last ten. */
export function AnswerLeft({ id, className }: { id: string; className?: string }) {
  const left = useAnswerLeft(id);
  return (
    <span className={cn("shrink-0 text-xs tabular-nums", left <= 10 ? "text-live" : "text-ink-muted", className)}>
      {answerLeftText(left)}
    </span>
  );
}

/** Clips friends sent that were not opened yet — on top while there are any. */
function Inbox({ clips, now }: { clips: Clip[]; now: number }) {
  return (
    <section>
      <GroupTitle title="Inbox" count={clips.length}>
        <Button
          size="xs"
          variant="ghost"
          className="ml-auto"
          onClick={() => void markSeen(clips.map((clip) => clip.id)).catch(report)}
        >
          Mark all as seen
        </Button>
      </GroupTitle>
      <Card className="divide-y divide-line">
        {clips.map((clip) => (
          <InboxRow key={clip.id} clip={clip} now={now} />
        ))}
      </Card>
    </section>
  );
}

/** One new clip: its picture, who sent it, the game, when — and Open. */
function InboxRow({ clip, now }: { clip: Clip; now: number }) {
  const hidden = useNamesHidden();
  const from = hidden ? null : sender(clip);
  return (
    <div className={ROW}>
      <span className="relative block h-9 w-16 shrink-0 overflow-hidden rounded-lg bg-[linear-gradient(135deg,#34183a_0%,#160b1c_50%,#000_100%)]">
        {clip.thumbPath && (
          <img
            src={`${fileUrl(clip.thumbPath)}?v=${clip.sizeBytes}`}
            alt=""
            draggable={false}
            loading="lazy"
            className="h-full w-full object-cover"
          />
        )}
      </span>
      <div className="min-w-0 flex-1">
        <p className="truncate text-sm font-medium">{clipName(clip)}</p>
        <p className="mt-0.5 truncate text-xs text-ink-muted">
          {from ? `From ${from}` : "From a friend"}
          {clip.game && ` · ${clip.game}`} · {ago(clip.createdAt, now)}
        </p>
      </div>
      <ReactionBar clip={clip} />
      <Button size="sm" variant="ghost" onClick={() => openClip(clip.id)}>
        Open
      </Button>
    </div>
  );
}

function Group({
  title,
  friends,
  presence,
  lastSeen,
  now,
  transfers,
  ended,
  collapsible = false,
}: {
  title: string;
  friends: FriendUser[];
  presence: Record<string, FriendPresence>;
  lastSeen: Record<string, number>;
  now: number;
  transfers: Transfer[];
  ended: Record<string, Ended>;
  /** Folds away like the console's "N offline"; the choice is remembered. */
  collapsible?: boolean;
}) {
  const storageKey = `friends.${title.toLowerCase()}`;
  const [open, setOpen] = useState(() => !collapsible || readOpen(storageKey, true));
  // Clips picked together go one by one; the ones still waiting count in the row.
  const queue = useSendQueue((s) => s.queue);
  const outbox = useOutbox((s) => s.waiting);
  if (friends.length === 0) return null;
  const toggle = () => {
    setOpen(!open);
    writeOpen(storageKey, !open);
  };
  const rows = friends.map((friend) => ({
    friend,
    transfer: rowTransfer(friend.id, transfers, ended, waitingFor(queue, friend.id)),
  }));
  // Folded, a row with a clip on its way or a failure stays: the cards leave
  // those to this page, and a folded group hid them altogether. So does one
  // with clips waiting for them in the outbox.
  const shown = open
    ? rows
    : [
        ...foldedRows(rows, false),
        ...rows.filter((row) => row.transfer === null && waitingInOutbox(outbox, row.friend.id).length > 0),
      ].sort((a, b) => rows.indexOf(a) - rows.indexOf(b));
  return (
    <section>
      <GroupTitle title={title} count={friends.length}>
        {collapsible && <Chevron open={open} label={title} onClick={toggle} />}
      </GroupTitle>
      {shown.length > 0 && (
        <Card className="divide-y divide-line">
          {shown.map(({ friend, transfer }) => (
            <FriendRow
              key={friend.id}
              friend={friend}
              presence={presence[friend.id] ?? null}
              lastSeen={lastSeen[friend.id]}
              now={now}
              transfer={transfer}
            />
          ))}
        </Card>
      )}
    </section>
  );
}

function FriendRow({
  friend,
  presence,
  lastSeen,
  now,
  transfer,
}: {
  friend: FriendUser;
  presence: FriendPresence | null;
  lastSeen: number | undefined;
  now: number;
  transfer: RowTransfer | null;
}) {
  const menu = useMenu();
  const { config, patchConfig } = useEngine(useShallow((s) => ({ config: s.config.friends, patchConfig: s.patchConfig })));
  const favorite = config.favorites.includes(friend.id);
  const muted = (config.muted ?? []).includes(friend.id);
  const status: Status = friendStatus(presence);
  const shown = presenceText(presence, lastSeen, now, true);
  const hidden = useNamesHidden();
  const name = shownName(friend.displayName, hidden);
  /** Remove and Block each ask once, in the row, like Delete on a clip. */
  const [confirm, setConfirm] = useState<"remove" | "block" | null>(null);

  const toggleFavorite = () =>
    void patchConfig({
      friends: {
        ...config,
        favorites: favorite ? config.favorites.filter((id) => id !== friend.id) : [...config.favorites, friend.id],
      },
    });

  /** Their coming online and games stay quiet; their clips still come. */
  const toggleMuted = () => {
    const list = (config.muted ?? []).filter((id) => id !== friend.id);
    void patchConfig({ friends: { ...config, muted: muted ? list : [...list, friend.id] } });
  };

  const chooseFor = useShare((s) => s.chooseFor);
  const reachable = canReceive(presence);

  // Clips waiting in the outbox until they can take them.
  const waiting = useOutbox((s) => waitingInOutbox(s.waiting, friend.id).length);

  const openMenu = (event: MouseEvent) =>
    menu.open(event, [
      {
        kind: "item" as const,
        label: reachable ? "Send a clip…" : "Send when online…",
        icon: <IconSend className="h-4 w-4" />,
        onSelect: () => chooseFor(friend),
      },
      { kind: "separator" as const },
      {
        kind: "item",
        label: favorite ? "Remove from favorites" : "Add to favorites",
        icon: <IconHeart filled={favorite} className="h-4 w-4" />,
        onSelect: toggleFavorite,
      },
      {
        kind: "item",
        label: muted ? "Unmute" : "Mute",
        icon: muted ? <IconSpeaker className="h-4 w-4" /> : <IconSpeakerOff className="h-4 w-4" />,
        title: muted ? undefined : "No banner when they come online or start a game",
        onSelect: toggleMuted,
      },
      {
        kind: "item",
        label: "Copy Discord name",
        icon: <IconCopy className="h-4 w-4" />,
        onSelect: () =>
          void navigator.clipboard
            .writeText(friend.username)
            .then(() => toast("ok", "Discord name copied"))
            .catch(() => toast("error", "Could not copy to the clipboard.")),
      },
      // No blind remove or block: the eye in the header shows who it is.
      ...(hidden
        ? []
        : [
            { kind: "separator" as const },
            {
              kind: "item" as const,
              label: "Remove friend",
              icon: <IconClose className="h-4 w-4" />,
              onSelect: () => setConfirm("remove"),
            },
            {
              kind: "item" as const,
              label: "Block",
              danger: true,
              onSelect: () => setConfirm("block"),
            },
          ]),
    ]);

  const running = transfer?.kind === "sending" || transfer?.kind === "receiving";
  const failed = transfer?.kind === "error";
  // What waits in the outbox says so in place of an ended send's line.
  const showWaiting = waiting > 0 && (transfer === null || transfer.kind === "done");
  const sendButton = !running && !failed && (
    <button
      aria-label={`Send a clip to ${name}`}
      title={reachable ? "Send a clip" : "Send when online"}
      onClick={() => chooseFor(friend)}
      className={cn(ICON_BUTTON, "bg-elevated text-ink", !reachable && "opacity-55")}
    >
      <IconSend className="h-[15px] w-[15px]" />
    </button>
  );
  const unqueueButton = showWaiting && (
    <button
      aria-label="Cancel waiting clips"
      title="Cancel waiting clips"
      onClick={() => void shareApi.unqueue(friend.id).catch(report)}
      className={cn(ICON_BUTTON, "bg-elevated text-ink-muted")}
    >
      <IconClose className="h-3.5 w-3.5" />
    </button>
  );
  // Also while a clip is on its way: favorite, remove and block stay in reach
  // without knowing about the right click.
  const moreButton = (
    <button
      aria-label={`More for ${name}`}
      onClick={openMenu}
      className={cn(ICON_BUTTON, "text-ink-muted", status === "offline" && "opacity-55")}
    >
      <svg viewBox="0 0 24 24" className="h-4 w-4" fill="currentColor">
        <circle cx="5" cy="12" r="1.8" />
        <circle cx="12" cy="12" r="1.8" />
        <circle cx="19" cy="12" r="1.8" />
      </svg>
    </button>
  );

  return (
    <div onContextMenu={openMenu} className={ROW}>
      <span className={cn("contents", status === "offline" && "[&>*]:opacity-55")}>
        <Avatar user={friend} status={status} />
        <div className="min-w-0 flex-1">
          <p className="flex min-w-0 items-center gap-1.5 text-sm font-medium">
            <span className="truncate">{name}</span>
            {favorite && <IconHeart filled className="h-3.5 w-3.5 shrink-0 text-accent-bright" />}
            {muted && (
              <span title="Muted" className="shrink-0 text-ink-muted">
                <IconSpeakerOff className="h-3.5 w-3.5" />
              </span>
            )}
            {presence?.status && (
              <span className="truncate text-xs font-normal text-ink-muted">— {presence.status}</span>
            )}
          </p>
          {showWaiting ? (
            <p
              title={fromThisPc(nameInLine(friend.displayName, hidden))}
              className="mt-0.5 flex min-w-0 items-center gap-1.5 text-xs text-accent-bright"
            >
              <IconClock className="h-3.5 w-3.5 shrink-0" />
              <span className="truncate">{waitingLine(waiting)}</span>
              <span className="shrink-0 text-ink-muted">· {FROM_THIS_PC}</span>
            </p>
          ) : transfer ? (
            <TransferLine transfer={transfer} now={now} />
          ) : shown.game ? (
            <p className="mt-0.5 flex min-w-0 items-center gap-1.5 text-xs text-accent-bright">
              <IconGamepad className="h-3.5 w-3.5 shrink-0" />
              <span className="truncate">{shown.game}</span>
              {shown.time && <span className="shrink-0 text-ink-muted">· {shown.time}</span>}
              {shown.busy && <span className="shrink-0 text-live">· Busy</span>}
            </p>
          ) : (
            // The status stands beside the name here, so the line says "Online".
            <p className={cn("mt-0.5 truncate text-xs", status === "busy" ? "text-live" : "text-ink-muted")}>
              {status === "online" ? "Online" : shown.text}
            </p>
          )}
        </div>
      </span>
      {confirm === "remove" ? (
        <ConfirmDelete
          question={`Remove ${name}?`}
          origin="right"
          confirmLabel="Remove friend"
          confirmTitle="Remove — you would have to add each other again"
          cancelLabel="Keep"
          cancelTitle="Keep — Escape does the same"
          onConfirm={() => {
            setConfirm(null);
            void friendsApi.remove(friend.id).catch(report);
          }}
          onCancel={() => setConfirm(null)}
        />
      ) : confirm === "block" ? (
        <ConfirmBlock
          name={name}
          onConfirm={() => {
            setConfirm(null);
            void friendsApi.block(friend.id).catch(report);
          }}
          onCancel={() => setConfirm(null)}
        />
      ) : (
        <>
          {transfer && !showWaiting && (
            <TransferActions transfer={transfer} friendId={friend.id} reachable={reachable} />
          )}
          {unqueueButton}
          {sendButton}
          {moreButton}
        </>
      )}
    </div>
  );
}

/** The line under the name while a clip goes to or comes from that friend. */
function TransferLine({ transfer: t, now }: { transfer: RowTransfer; now: number }) {
  const line = "mt-0.5 flex min-w-0 items-center gap-1.5 text-xs";
  if (t.kind === "sending" || t.kind === "receiving")
    return (
      <p className={cn(line, "text-accent-bright")}>
        {t.kind === "sending" ? <IconSend className="h-3.5 w-3.5 shrink-0" /> : <IconClips className="h-3.5 w-3.5 shrink-0" />}
        <span className="truncate">{t.text}</span>
      </p>
    );
  if (t.kind === "error")
    return (
      <p className={cn(line, "text-live")}>
        <span className="truncate">{t.text}</span>
      </p>
    );
  return (
    <p className={cn(line, t.tone === "ok" ? "text-ok" : "text-ink-muted")}>
      {t.tone === "ok" && <IconCheck className="h-3.5 w-3.5 shrink-0" />}
      <span className="truncate">
        {t.text} · {ago(t.at, now)}
      </span>
    </p>
  );
}

/** On the right of the row: the bar and its X, Retry and its X, or Open. */
function TransferActions({
  transfer: t,
  friendId,
  reachable,
}: {
  transfer: RowTransfer;
  friendId: string;
  reachable: boolean;
}) {
  const hidden = useNamesHidden();
  const waiting = useSendQueue((s) => waitingFor(s.queue, friendId).length);
  const inOutbox = useOutbox((s) => waitingInOutbox(s.waiting, friendId).length);
  // Every failure already queued to go again — Retry is done.
  const queued = useSendQueue((s) => t.kind === "error" && t.retry.every((x) => retrying(s.queue, x.id)));
  const closeButton = (label: string, onClick: () => void) => (
    <button aria-label={label} title={label} onClick={onClick} className={cn(ICON_BUTTON, "bg-elevated text-ink-muted")}>
      <IconClose className="h-3.5 w-3.5" />
    </button>
  );
  if (t.kind === "sending" || t.kind === "receiving")
    return (
      <>
        {t.share !== null && (
          <span className="flex w-[200px] shrink-0 items-center gap-2.5 font-mono text-xs text-ink-muted tabular-nums">
            <ProgressBar share={t.share} className="flex-1" />
            {Math.floor(t.share * 100)} %
          </span>
        )}
        {closeButton(t.ids.length + waiting + inOutbox > 1 ? "Cancel all" : "Cancel", () => {
          // The clips still waiting their turn stay home too, in the outbox as well.
          stopSending(friendId);
          for (const id of t.ids) void shareApi.cancel(id);
        })}
      </>
    );
  if (t.kind === "error")
    return (
      <>
        {t.retry.length > 0 && (
          <Button
            size="sm"
            icon={<IconRetry className="h-3.5 w-3.5" />}
            disabled={queued}
            title={reachable ? undefined : fromThisPc(t.retry[0] && !hidden ? t.retry[0].friendName : "they")}
            onClick={() => retryTransfers(t.retry)}
          >
            Retry
          </Button>
        )}
        {closeButton("Dismiss", () => {
          for (const id of t.ids) void shareApi.dismiss(id);
        })}
      </>
    );
  return t.open ? (
    <Button size="sm" variant="ghost" onClick={() => openClip(t.open!)}>
      Open
    </Button>
  ) : null;
}

// --- Bits ----------------------------------------------------------------------

type Status = FriendStatus | "invisible";

/** A friend's picture, or their initial. While streamer mode hides names,
 *  neither — only the circle, as in the console; one's own (`own`) stays. */
export function Avatar({
  user,
  status,
  size = "md",
  own = false,
}: {
  user: FriendUser;
  status?: Status;
  size?: "sm" | "md" | "lg";
  own?: boolean;
}) {
  const [broken, setBroken] = useState(false);
  const hidden = useNamesHidden() && !own;
  const box = size === "lg" ? "h-14 w-14" : size === "sm" ? "h-[22px] w-[22px] text-[11px]" : "h-10 w-10";
  return (
    <span className={cn("relative shrink-0", box)}>
      {hidden ? (
        <span className={cn("block rounded-pill bg-elevated", box)} />
      ) : user.avatar && !broken ? (
        <img
          src={user.avatar}
          alt=""
          draggable={false}
          onError={() => setBroken(true)}
          className={cn("rounded-pill object-cover", box)}
        />
      ) : (
        <span className={cn("grid place-items-center rounded-pill bg-elevated font-semibold text-ink-muted", box)}>
          {user.displayName.slice(0, 1).toUpperCase()}
        </span>
      )}
      {status && (
        <span
          className={cn(
            "absolute -right-0.5 -bottom-0.5 rounded-pill border-[3px] border-surface",
            size === "lg" ? "h-4.5 w-4.5" : "h-3.5 w-3.5",
            status === "playing" && "bg-accent",
            status === "online" && "bg-ok",
            status === "busy" && "bg-live",
            status === "offline" && "bg-ink-faint",
            status === "invisible" && "bg-surface ring-2 ring-inset ring-ink-faint",
          )}
        />
      )}
    </span>
  );
}

/** True once `active` has held for `ms` without a break. */
function useAfter(active: boolean, ms: number): boolean {
  const [late, setLate] = useState(false);
  useEffect(() => {
    setLate(false);
    if (!active) return;
    const timer = window.setTimeout(() => setLate(true), ms);
    return () => window.clearTimeout(timer);
  }, [active, ms]);
  return active && late;
}

function DiscordGlyph({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 24 24" className={className} fill="currentColor" aria-hidden>
      <path d="M19.3 5.3A17 17 0 0 0 15 4l-.5 1a15.7 15.7 0 0 0-5 0L9 4a17 17 0 0 0-4.3 1.3C2 9.3 1.3 13.2 1.6 17a17 17 0 0 0 5.3 2.7l1.1-1.8c-.6-.2-1.2-.5-1.8-.9l.4-.3a12.2 12.2 0 0 0 10.6 0l.4.3c-.6.4-1.2.7-1.8.9l1.1 1.8a17 17 0 0 0 5.3-2.7c.4-4.4-.7-8.3-2.9-11.7ZM8.7 14.7c-1 0-1.9-1-1.9-2.1s.8-2.1 1.9-2.1 1.9 1 1.9 2.1-.8 2.1-1.9 2.1Zm6.6 0c-1 0-1.9-1-1.9-2.1s.8-2.1 1.9-2.1 1.9 1 1.9 2.1-.8 2.1-1.9 2.1Z" />
    </svg>
  );
}
