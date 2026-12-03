// Group links: clippiboy.com/g/<code> brings a whole Discord group in at
// once. Whoever joins becomes friends with everyone who joined the same link
// before them, its owner included — joining the same link is everybody's
// consent — except where either side blocked the other, the two turned a
// request down or ended their friendship in the last ten minutes, someone is
// suspended, or either side has reached the friend limit. A link lives seven
// days, takes 25 people, and its owner can revoke it; the members are kept
// only while it lives (migration 0018).
//
// Joining goes two ways: from the app (`POST /groups/<code>/join`, after the
// page's "Open ClippiBoy" and a click in the app), or by signing in with the
// link's cookie (`cb_group`, invite.ts) — the same flow as an invite link.
//
// Imports nothing, so it can be tested under plain Node (`npm test`).

const DAY_MS = 24 * 60 * 60 * 1000;

export const GROUP_TTL_MS = 7 * DAY_MS;
/** Group links one account may have at once. */
export const MAX_ACTIVE_GROUPS = 3;
/** People in one group, its owner included. */
export const MAX_GROUP_MEMBERS = 25;
/**
 * Friends one account may have through group links. Every presence change
 * goes to every friend's hub, a Durable Object request each; a link that made
 * friends without each pair's yes must not grow that without end.
 */
export const MAX_FRIENDS = 200;
/** How long two people who ended their friendship stay apart for group links (`unfriend_rests`). */
export const UNFRIEND_REST_MS = 10 * 60 * 1000;
/** As friend codes, no 0/O or 1/I/L; twelve of them, so nobody guesses one. */
const ALPHABET = "ABCDEFGHJKMNPQRSTUVWXYZ23456789";
export const GROUP_CODE_LENGTH = 12;
/** An account counts as made after the click if it is no older than this before it (clock steps). */
const ISSUE_SLACK_MS = 60 * 1000;

export function newGroupCode(): string {
  // 31 letters: a byte modulo 31 leans a little, which costs a few bits of
  // the 59 and nothing else — the code is no key.
  return Array.from(crypto.getRandomValues(new Uint8Array(GROUP_CODE_LENGTH)), (b) => ALPHABET[b % ALPHABET.length]).join("");
}

/** "k7qxm2pdabcd" → "K7QXM2PDABCD", or null if it cannot be a group code. */
export function normalizeGroupCode(text: string): string | null {
  const code = text.trim().toUpperCase();
  return code.length === GROUP_CODE_LENGTH && [...code].every((c) => ALPHABET.includes(c)) ? code : null;
}

export interface Refusal {
  status: number;
  message: string;
}

const GONE: Refusal = { status: 404, message: "This group link has expired or was taken back." };

/** A new link, or why not: `active` is how many of the user's own still live. */
export function createRule(active: number): Refusal | null {
  if (active >= MAX_ACTIVE_GROUPS) {
    return { status: 409, message: "You have three group links already — take one back first." };
  }
  return null;
}

export interface JoinFacts {
  me: string;
  /** The link, or null when no such link is there (revoked, swept). */
  group: { owner: { id: string; banned: boolean }; expiresAt: number } | null;
  /** Everyone in it so far, in the order they joined — the owner first. */
  members: { id: string; banned: boolean }[];
  /** Members with a block between them and `me`, either way. */
  blocked: ReadonlySet<string>;
  /**
   * Until when members rest with `me`, by id: after a request declined or
   * withdrawn (`request_cooldowns`) or a friendship ended (`unfriend_rests`,
   * `UNFRIEND_REST_MS`). A link is no way around a no or a removal.
   */
  restUntil: Readonly<Record<string, number>>;
  /** The pair's row between `me` and a member, if there is one. */
  existing: Readonly<Record<string, "pending" | "accepted">>;
  /** Accepted friends so far, by id — `me` and the members. */
  friendCounts: Readonly<Record<string, number>>;
  now: number;
}

export type JoinOutcome = { kind: "join"; befriend: string[] } | ({ kind: "refuse" } & Refusal);

/**
 * Who `me` becomes friends with by joining — new pairs and requests that turn
 * into friendships, in the order the members joined — or why `me` cannot
 * join at all. A join that befriends nobody (all blocked, all full) still
 * makes `me` a member: later members are still met.
 */
export function joinRule(f: JoinFacts): JoinOutcome {
  if (!f.group || f.group.expiresAt <= f.now || f.group.owner.banned) return { kind: "refuse", ...GONE };
  if (f.members.some((m) => m.id === f.me)) {
    return { kind: "refuse", status: 409, message: "You're in this group already." };
  }
  if (f.members.length >= MAX_GROUP_MEMBERS) return { kind: "refuse", status: 409, message: "This group is full." };
  const befriend: string[] = [];
  let mine = f.friendCounts[f.me] ?? 0;
  for (const member of f.members) {
    if (member.banned || f.blocked.has(member.id) || (f.restUntil[member.id] ?? 0) > f.now) continue;
    if (f.existing[member.id] === "accepted") continue;
    if (mine >= MAX_FRIENDS || (f.friendCounts[member.id] ?? 0) >= MAX_FRIENDS) continue;
    befriend.push(member.id);
    mine += 1;
  }
  return { kind: "join", befriend };
}

/**
 * The group a sign-in joins: only for a valid ticket, and only an account
 * made after the click — the cookie is for someone new to ClippiBoy. Those
 * who have the app join from it ("Open ClippiBoy" on the page), so another
 * account signing in in the same browser never joins in their place.
 */
export function groupAtSignIn(ticket: { code: string; issuedAt: number } | null, me: { createdAt: number }): string | null {
  if (!ticket) return null;
  return me.createdAt >= ticket.issuedAt - ISSUE_SLACK_MS ? ticket.code : null;
}
