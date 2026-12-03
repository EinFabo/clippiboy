import { test } from "node:test";
import assert from "node:assert/strict";
import {
  createRule,
  GROUP_CODE_LENGTH,
  GROUP_TTL_MS,
  groupAtSignIn,
  joinRule,
  MAX_ACTIVE_GROUPS,
  MAX_FRIENDS,
  MAX_GROUP_MEMBERS,
  normalizeGroupCode,
  UNFRIEND_REST_MS,
  type JoinFacts,
} from "./groups.ts";
import {
  clearGroupCookie,
  GROUP_COOKIE,
  GROUP_TICKET_TTL_MS,
  groupCookie,
  signGroupTicket,
  signInvite,
  verifyGroupTicket,
  verifyInvite,
} from "./invite.ts";

const now = 1_800_000_000_000;
const OWNER = "00000000-0000-4000-8000-000000000001";
const M1 = "00000000-0000-4000-8000-000000000002";
const M2 = "00000000-0000-4000-8000-000000000003";
const ME = "00000000-0000-4000-8000-000000000009";

function facts(over: Partial<JoinFacts> = {}): JoinFacts {
  return {
    me: ME,
    group: { owner: { id: OWNER, banned: false }, expiresAt: now + GROUP_TTL_MS },
    members: [
      { id: OWNER, banned: false },
      { id: M1, banned: false },
      { id: M2, banned: false },
    ],
    blocked: new Set(),
    restUntil: {},
    existing: {},
    friendCounts: {},
    now,
    ...over,
  };
}

test("a group code is twelve characters without look-alikes, read in any case", () => {
  assert.equal(GROUP_CODE_LENGTH, 12);
  assert.equal(normalizeGroupCode("k7qxm2pdabcd"), "K7QXM2PDABCD");
  assert.equal(normalizeGroupCode("K7QXM2PDABC"), null);
  assert.equal(normalizeGroupCode("K7QXM2PDABC0"), null);
  assert.equal(normalizeGroupCode("K7QXM2PDABCI"), null);
  assert.equal(normalizeGroupCode("<script>abcd"), null);
  assert.equal(normalizeGroupCode(""), null);
});

test("at most three group links at once", () => {
  assert.equal(MAX_ACTIVE_GROUPS, 3);
  assert.equal(createRule(0), null);
  assert.equal(createRule(2), null);
  const refused = createRule(3);
  assert.equal(refused?.status, 409);
  assert.match(refused?.message ?? "", /three/);
});

test("joining makes friends with every member, the owner included", () => {
  const outcome = joinRule(facts());
  assert.deepEqual(outcome, { kind: "join", befriend: [OWNER, M1, M2] });
});

test("a block either way leaves that pair out, the rest still join", () => {
  const outcome = joinRule(facts({ blocked: new Set([M1]) }));
  assert.deepEqual(outcome, { kind: "join", befriend: [OWNER, M2] });
});

test("a pair resting after a no or an unfriend is not made friends again by joining", () => {
  // M1 declined a request with me, or removed me, less than ten minutes ago.
  const rest = { [M1]: now + UNFRIEND_REST_MS };
  assert.deepEqual(joinRule(facts({ restUntil: rest })), { kind: "join", befriend: [OWNER, M2] });
  assert.deepEqual(joinRule(facts({ restUntil: rest, now: now + UNFRIEND_REST_MS - 1 })), {
    kind: "join",
    befriend: [OWNER, M2],
  });
  // Once the ten minutes are over, the link makes them friends again.
  assert.deepEqual(joinRule(facts({ restUntil: rest, now: now + UNFRIEND_REST_MS })), {
    kind: "join",
    befriend: [OWNER, M1, M2],
  });
});

test("friends already stay as they are; a waiting request between them turns into a friendship", () => {
  const outcome = joinRule(facts({ existing: { [OWNER]: "accepted", [M1]: "pending" } }));
  assert.deepEqual(outcome, { kind: "join", befriend: [M1, M2] });
});

test("a suspended member gains no friends", () => {
  const outcome = joinRule(
    facts({
      members: [
        { id: OWNER, banned: false },
        { id: M1, banned: true },
      ],
    }),
  );
  assert.deepEqual(outcome, { kind: "join", befriend: [OWNER] });
});

test("the friend limit holds on both sides", () => {
  // The joiner has room for one more.
  assert.deepEqual(joinRule(facts({ friendCounts: { [ME]: MAX_FRIENDS - 1 } })), { kind: "join", befriend: [OWNER] });
  // A member who is full is left out; the others still come.
  assert.deepEqual(joinRule(facts({ friendCounts: { [M1]: MAX_FRIENDS } })), { kind: "join", befriend: [OWNER, M2] });
  // A request turning into a friendship counts too.
  assert.deepEqual(
    joinRule(facts({ friendCounts: { [ME]: MAX_FRIENDS - 1 }, existing: { [M1]: "pending" } })),
    { kind: "join", befriend: [OWNER] },
  );
  // Full already: still a member, no new friends.
  assert.deepEqual(joinRule(facts({ friendCounts: { [ME]: MAX_FRIENDS } })), { kind: "join", befriend: [] });
});

test("an expired, revoked or suspended owner's link is gone", () => {
  assert.equal(joinRule(facts({ group: null })).kind, "refuse");
  const expired = joinRule(facts({ group: { owner: { id: OWNER, banned: false }, expiresAt: now } }));
  assert.equal(expired.kind === "refuse" && expired.status, 404);
  const banned = joinRule(facts({ group: { owner: { id: OWNER, banned: true }, expiresAt: now + 1 } }));
  assert.equal(banned.kind === "refuse" && banned.status, 404);
});

test("a full group takes nobody more", () => {
  const members = Array.from({ length: MAX_GROUP_MEMBERS }, (_, i) => ({
    id: `00000000-0000-4000-8000-${String(100 + i).padStart(12, "0")}`,
    banned: false,
  }));
  const outcome = joinRule(facts({ members }));
  assert.equal(outcome.kind === "refuse" && outcome.status, 409);
  assert.equal(MAX_GROUP_MEMBERS, 25);
  // One under: in.
  assert.equal(joinRule(facts({ members: members.slice(1) })).kind, "join");
});

test("someone already in, the owner too, joins no second time", () => {
  const again = joinRule(facts({ members: [{ id: OWNER, banned: false }, { id: ME, banned: false }] }));
  assert.equal(again.kind === "refuse" && again.status, 409);
  const owner = joinRule(facts({ me: OWNER }));
  assert.equal(owner.kind === "refuse" && owner.status, 409);
});

test("a ticket names its group and the click's time, and nothing else passes", async () => {
  const ticket = await signGroupTicket("s", "K7QXM2PDABCD", now);
  const read = await verifyGroupTicket("s", ticket, now);
  assert.equal(read?.code, "K7QXM2PDABCD");
  assert.ok(read && read.issuedAt <= now && read.issuedAt > now - 1000);
  assert.equal(await verifyGroupTicket("s", ticket, now + GROUP_TICKET_TTL_MS + 1000), null);
  assert.equal(await verifyGroupTicket("other", ticket, now), null);
  const [, expires, mac] = ticket.split(".");
  assert.equal(await verifyGroupTicket("s", `ABCDEFGHJKMN.${expires}.${mac}`, now), null);
  assert.equal(await verifyGroupTicket("s", "x.y.z", now), null);
});

test("an invite token is no group ticket, and the other way round", async () => {
  const invite = await signInvite("s", OWNER, now);
  assert.equal(await verifyGroupTicket("s", invite, now), null);
  const ticket = await signGroupTicket("s", "K7QXM2PDABCD", now);
  assert.equal(await verifyInvite("s", ticket, now), null);
});

test("the group cookie is a cookie of its own for the whole domain", () => {
  const set = groupCookie("t");
  assert.ok(set.startsWith(`${GROUP_COOKIE}=t;`));
  assert.notEqual(GROUP_COOKIE, "cb_invite");
  for (const part of ["Domain=.clippiboy.com", "Path=/", "HttpOnly", "Secure", "SameSite=Lax"]) assert.ok(set.includes(part), part);
  assert.ok(clearGroupCookie().includes("Max-Age=0"));
});

test("at sign-in only an account made after the click joins", () => {
  const ticket = { code: "K7QXM2PDABCD", issuedAt: now };
  assert.equal(groupAtSignIn(ticket, { createdAt: now + 60_000 }), "K7QXM2PDABCD");
  assert.equal(groupAtSignIn(ticket, { createdAt: now - 30_000 }), "K7QXM2PDABCD");
  // From before — another account in the same browser, or signing in again.
  assert.equal(groupAtSignIn(ticket, { createdAt: now - 5 * 60_000 }), null);
  assert.equal(groupAtSignIn(null, { createdAt: now }), null);
});
