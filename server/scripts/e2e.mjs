// Runs requests, acceptance, live presence, invisibility, blocking and group
// links against a local `wrangler dev` with three test accounts — no Discord needed. See
// README.md → Test for the whole run.
//
//   node scripts/e2e.mjs --seed > seed.sql
//   npx wrangler d1 execute clippiboy-friends --local --file seed.sql
//   node scripts/e2e.mjs
//
// It talks to http://127.0.0.1:8799, or to FRIENDS_SERVER if that is set. A
// server that is not this computer — the deployed worker above all — only with
// `--production`; remove the test accounts there afterwards.
//
// The seed makes up fresh tokens and friend codes and keeps them only in
// scripts/e2e-tokens.json (ignored by git). They used to be fixed strings in
// this file — and this file is public, so anybody could sign in as the test
// accounts for as long as they stood. Remove the accounts afterwards all the
// same.
import { createHash, randomBytes } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { e2eTarget } from "./target.mjs";

const TOKENS = new URL("./e2e-tokens.json", import.meta.url);

if (process.argv.includes("--seed")) {
  const hash = (token) => createHash("sha256").update(token).digest("base64url");
  const code = () => {
    const alphabet = "ABCDEFGHJKMNPQRSTUVWXYZ23456789";
    return Array.from(randomBytes(8), (byte) => alphabet[byte % alphabet.length]).join("");
  };
  const seed = {
    a: { token: randomBytes(32).toString("base64url"), id: "00000000-0000-4000-8000-00000000000a" },
    b: { token: randomBytes(32).toString("base64url"), id: "00000000-0000-4000-8000-00000000000b" },
    c: { token: randomBytes(32).toString("base64url"), id: "00000000-0000-4000-8000-00000000000c" },
  };
  writeFileSync(TOKENS, JSON.stringify(seed, null, 2));
  const now = Date.now();
  console.log(`INSERT INTO users (id, discord_id, username, display_name, avatar, friend_code, created_at) VALUES
  ('${seed.a.id}', 'test-a', 'testalpha', 'Test Alpha', NULL, '${code()}', ${now}),
  ('${seed.b.id}', 'test-b', 'testbravo', 'Test Bravo', NULL, '${code()}', ${now}),
  ('${seed.c.id}', 'test-c', 'testcharlie', 'Test Charlie', NULL, '${code()}', ${now});
INSERT INTO sessions (token_hash, user_id, created_at, last_used) VALUES
  ('${hash(seed.a.token)}', '${seed.a.id}', ${now}, ${now}),
  ('${hash(seed.b.token)}', '${seed.b.id}', ${now}, ${now}),
  ('${hash(seed.c.token)}', '${seed.c.id}', ${now}, ${now});`);
  process.exit(0);
}
const target = e2eTarget(process.env.FRIENDS_SERVER, process.argv.slice(2));
if ("error" in target) {
  console.error(target.error);
  process.exit(2);
}
const BASE = target.base;
console.log(`Against ${BASE}`);
const { a: A, b: B, c: C } = JSON.parse(readFileSync(TOKENS, "utf8"));

async function api(who, method, path, body) {
  const res = await fetch(BASE + path, {
    method,
    headers: { Authorization: `Bearer ${who.token}`, "Content-Type": "application/json" },
    body: body ? JSON.stringify(body) : undefined,
  });
  const data = await res.json().catch(() => null);
  return { status: res.status, data };
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let failures = 0;
function check(label, ok, extra) {
  console.log(`${ok ? "OK  " : "FAIL"} ${label}${ok ? "" : " " + JSON.stringify(extra)}`);
  if (!ok) failures++;
}

function socket(who, name) {
  const ws = new WebSocket(BASE.replace(/^http/, "ws") + "/ws", {
    headers: { Authorization: `Bearer ${who.token}` },
  });
  const inbox = [];
  ws.onmessage = (e) => inbox.push(e.data === "pong" ? "pong" : JSON.parse(e.data));
  ws.onerror = (e) => console.log(name, "error", e.message);
  return new Promise((resolve) => (ws.onopen = () => resolve({ ws, inbox })));
}
async function waitFor(inbox, pred, ms = 5000) {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    const hit = inbox.find(pred);
    if (hit) {
      inbox.splice(inbox.indexOf(hit), 1);
      return hit;
    }
    await sleep(100);
  }
  return null;
}

// Clean slate between runs.
await api(A, "DELETE", `/friends/${B.id}`);
await api(A, "DELETE", `/blocks/${B.id}`);
await api(B, "DELETE", `/blocks/${A.id}`);

check("no token → 401", (await fetch(BASE + "/me")).status === 401);
const me = await api(A, "GET", "/me");
check("GET /me", me.status === 200 && /^[A-Z2-9]{8}$/.test(me.data.friendCode), me);
check("self request refused", (await api(A, "POST", "/friends/request", { query: me.data.friendCode })).status === 400);
check("unknown refused", (await api(A, "POST", "/friends/request", { query: "nobody-here" })).status === 404);

const sa = await socket(A, "A");
const sb = await socket(B, "B");
sa.ws.send(JSON.stringify({ t: "hello", invisible: false, game: null, since: null }));
sb.ws.send(JSON.stringify({ t: "hello", invisible: false, game: "VALORANT", since: Date.now() - 60000 }));
check("A snapshot", !!(await waitFor(sa.inbox, (m) => m.t === "snapshot")));
check("B snapshot", !!(await waitFor(sb.inbox, (m) => m.t === "snapshot")));

const bravo = (await api(B, "GET", "/me")).data;
const req = await api(A, "POST", "/friends/request", { query: bravo.friendCode.toLowerCase() });
check("request by code", req.status === 200 && req.data.status === "sent", req);
check("B told about request", !!(await waitFor(sb.inbox, (m) => m.t === "friends")));
const listB = await api(B, "GET", "/friends");
check("B sees incoming", listB.data.incoming.length === 1 && listB.data.incoming[0].id === A.id, listB);
check("duplicate refused", (await api(A, "POST", "/friends/request", { query: "testbravo" })).status === 409);
check("A cannot accept own request", (await api(A, "POST", `/friends/${B.id}/accept`)).status === 404);

check("B accepts", (await api(B, "POST", `/friends/${A.id}/accept`)).status === 200);
const snapA = await waitFor(sa.inbox, (m) => m.t === "snapshot" && B.id in m.friends);
check("A snapshot shows B in VALORANT", snapA?.friends[B.id]?.game === "VALORANT", snapA);

sb.ws.send(JSON.stringify({ t: "presence", invisible: false, game: "Rocket League", since: Date.now() }));
const live = await waitFor(sa.inbox, (m) => m.t === "presence" && m.id === B.id);
check("A gets B's game change live", live?.presence?.game === "Rocket League", live);

sb.ws.send(JSON.stringify({ t: "presence", invisible: true, game: "Rocket League", since: Date.now() }));
const hidden = await waitFor(sa.inbox, (m) => m.t === "presence" && m.id === B.id);
check("invisible B looks offline", hidden && hidden.presence === null, hidden);
check("going invisible stamps last seen", typeof hidden?.lastSeen === "number", hidden);

sa.ws.send(JSON.stringify({ t: "relay", to: B.id, body: { kind: "shareCancel", id: "probe" } }));
const probe = await waitFor(sa.inbox, (m) => m.t === "relayFailed" && m.ref === "probe");
check("invisible B looks offline to a relay too", probe?.reason === "offline", probe);

sb.ws.send(JSON.stringify({ t: "relay", to: A.id, body: { kind: "shareCancel", id: "hi" } }));
const hi = await waitFor(sa.inbox, (m) => m.t === "relay" && m.body?.id === "hi");
check("invisible B can still write to A", hi?.from === B.id, hi);

sa.ws.send(JSON.stringify({ t: "relay", to: B.id, body: { kind: "shareCancel", id: "answer" } }));
const answer = await waitFor(sb.inbox, (m) => m.t === "relay" && m.body?.id === "answer");
check("a friend invisible B wrote to still reaches B", answer?.from === A.id, answer);

sb.ws.send(JSON.stringify({ t: "presence", invisible: false, game: null, since: null }));
const back = await waitFor(sa.inbox, (m) => m.t === "presence" && m.id === B.id);
check("B online without game", back?.presence && back.presence.game === null, back);

sb.ws.send(JSON.stringify({ t: "presence", invisible: false, game: null, since: null, status: `  back at  ${"x".repeat(80)}`, busy: true }));
const busy = await waitFor(sa.inbox, (m) => m.t === "presence" && m.id === B.id);
check("status text is cut to 60", busy?.presence?.status?.length === 60 && busy.presence.status.startsWith("back at x"), busy);
check("B is busy", busy?.presence?.busy === true, busy);

const offer = { kind: "share-offer", id: "o1", name: "Ace", size: 1234 };
sa.ws.send(JSON.stringify({ t: "relay", to: B.id, body: offer }));
const relayed = await waitFor(sb.inbox, (m) => m.t === "relay");
check("relay reaches the friend", relayed?.from === A.id && relayed.body.id === "o1", relayed);
sa.ws.send(JSON.stringify({ t: "relay", to: B.id, body: { id: "big", pad: "x".repeat(5000) } }));
const big = await waitFor(sa.inbox, (m) => m.t === "relayFailed");
check("relay refuses big bodies", big?.reason === "too big" && big.ref === "big", big);
sa.ws.send(JSON.stringify({ t: "relay", to: "00000000-0000-4000-8000-0000000000ff", body: { id: "x" } }));
const stranger = await waitFor(sa.inbox, (m) => m.t === "relayFailed");
check("relay refuses strangers", stranger?.reason === "not a friend", stranger);

sa.ws.send("ping");
check("ping → pong", !!(await waitFor(sa.inbox, (m) => m === "pong")));

sb.ws.close();
const gone = await waitFor(sa.inbox, (m) => m.t === "presence" && m.id === B.id);
check("B closing → offline", gone && gone.presence === null, gone);
check("last seen moves on", gone?.lastSeen >= hidden?.lastSeen, gone);
sa.ws.send(JSON.stringify({ t: "relay", to: B.id, body: { id: "o2" } }));
const offline = await waitFor(sa.inbox, (m) => m.t === "relayFailed");
check("relay to offline friend says so", offline?.reason === "offline" && offline.ref === "o2", offline);

const sa2 = await socket(A, "A2");
sa2.ws.send(JSON.stringify({ t: "hello", invisible: false, game: null, since: null }));
const snap2 = await waitFor(sa2.inbox, (m) => m.t === "snapshot");
check("snapshot carries last seen", snap2?.lastSeen?.[B.id] === gone?.lastSeen, snap2);
sa2.ws.close();

const sb2 = await socket(B, "B2");
sb2.ws.send(JSON.stringify({ t: "hello", invisible: false, game: null, since: null }));
await waitFor(sb2.inbox, (m) => m.t === "snapshot");
for (let i = 0; i < 15; i++) sb2.ws.send(JSON.stringify({ t: "presence", invisible: false, game: null, since: null, status: `s${i}` }));
let lastStatus = null;
for (const end = Date.now() + 35_000; Date.now() < end && lastStatus !== "s14"; ) {
  const m = await waitFor(sa.inbox, (x) => x.t === "presence" && x.id === B.id, 1000);
  if (m) lastStatus = m.presence?.status;
}
check("a burst of presence changes ends on the last one", lastStatus === "s14", lastStatus);
sb2.ws.close();

let closeCode = null;
sa.ws.onclose = (e) => (closeCode = e.code);
const more = [];
for (let i = 0; i < 4; i++) more.push(await socket(A, "A+" + i));
for (const end = Date.now() + 5000; Date.now() < end && closeCode === null; ) await sleep(100);
check("a fifth connection closes the oldest", closeCode === 4002, closeCode);
for (const m of more) m.ws.close();

check("B blocks A", (await api(B, "POST", `/blocks/${A.id}`)).status === 200);
const listA = await api(A, "GET", "/friends");
check("friendship gone after block", listA.data.friends.length === 0, listA);
const again = await api(A, "POST", "/friends/request", { query: "testbravo" });
check("blocked A sees 'not found'", again.status === 404, again);
const listB2 = await api(B, "GET", "/friends");
check("B's block list has A", listB2.data.blocked[0]?.id === A.id, listB2);
check("B unblocks", (await api(B, "DELETE", `/blocks/${A.id}`)).status === 200);

// Requests switched off: a search by name finds nobody, the friend code still says no.
check("B switches requests off", (await api(B, "PATCH", "/me", { allowRequests: false })).status === 200);
const offByName = await api(A, "POST", "/friends/request", { query: "testbravo" });
check("requests-off looks like nobody by name", offByName.status === 404, offByName);
const offByCode = await api(A, "POST", "/friends/request", { query: bravo.friendCode });
check("requests-off still says no to the friend code", offByCode.status === 403, offByCode);
check("B switches requests back on", (await api(B, "PATCH", "/me", { allowRequests: true })).status === 200);

// A pending request from someone who then turned requests off is still answered by name.
check("B asks A", (await api(B, "POST", "/friends/request", { query: "testalpha" })).status === 200);
await api(B, "PATCH", "/me", { allowRequests: false });
const askBack = await api(A, "POST", "/friends/request", { query: "testbravo" });
check("asking back by name accepts although B takes no requests", askBack.status === 200 && askBack.data.status === "accepted", askBack);
const dup = await api(A, "POST", "/friends/request", { query: "testbravo" });
check("an existing friend with requests off still says already friends", dup.status === 409, dup);
await api(A, "DELETE", `/friends/${B.id}`);
await api(B, "PATCH", "/me", { allowRequests: true });

// Removing someone who was never a friend changes nothing, so it tells nobody.
const sa3 = await socket(A, "A3");
sa3.ws.send(JSON.stringify({ t: "hello", invisible: false, game: null, since: null }));
await waitFor(sa3.inbox, (m) => m.t === "snapshot");
const stray = await api(A, "DELETE", `/friends/${crypto.randomUUID()}`);
check("unfriending a stranger is fine", stray.status === 200, stray);
check("unfriending a stranger tells nobody", (await waitFor(sa3.inbox, (m) => m.t === "friends", 2000)) === null);
sa3.ws.close();

// Group links: whoever joins becomes friends with everyone in it, a block, a
// fresh no or a fresh removal left out.
if (C) {
  // The steps above spent most of A's and B's friend limit (ten a minute).
  console.log("… a minute's rest for the friend limit");
  await sleep(61_000);
  for (const [x, y] of [[A, C], [B, C]]) {
    await api(x, "DELETE", `/friends/${y.id}`);
    await api(x, "DELETE", `/blocks/${y.id}`);
    await api(y, "DELETE", `/blocks/${x.id}`);
  }
  await api(A, "DELETE", `/friends/${B.id}`);
  for (const old of (await api(A, "GET", "/groups")).data?.groups ?? []) await api(A, "DELETE", `/groups/${old.code}`);
  const made = await api(A, "POST", "/groups");
  const link = made.data?.groups?.[0];
  check("A makes a group link", made.status === 200 && /^[A-Z2-9]{12}$/.test(link?.code) && link.members === 1, made);
  check("the link lives seven days", Math.abs(link.expiresAt - link.createdAt - 7 * 86_400_000) < 1000, link);
  const page = await fetch(`${BASE}/g/${link.code}`);
  check("the group page opens", page.status === 200 && (await page.text()).includes("1 person is in"), page.status);
  check("a made-up group page is not found", (await fetch(`${BASE}/g/ABCDEFGHJKMN`)).status === 404);
  const sc = await socket(C, "C");
  sc.ws.send(JSON.stringify({ t: "hello", invisible: false, game: null, since: null }));
  await waitFor(sc.inbox, (m) => m.t === "snapshot");
  // C blocked B before: C and B stay apart, A takes both.
  check("C blocks B", (await api(C, "POST", `/blocks/${B.id}`)).status === 200);
  await waitFor(sc.inbox, (m) => m.t === "friends", 2000);
  // A removed B just now (above): the link does not bring B straight back.
  const bJoins = await api(B, "POST", `/groups/${link.code.toLowerCase()}/join`);
  check("B joins, but not as A's friend minutes after A removed B", bJoins.status === 200 && bJoins.data.friends === 0, bJoins);
  check("B joins no second time", (await api(B, "POST", `/groups/${link.code}/join`)).status === 409);
  check("the owner joins no second time", (await api(A, "POST", `/groups/${link.code}/join`)).status === 409);
  const cJoins = await api(C, "POST", `/groups/${link.code}/join`);
  check("C joins, friends with A but not with B", cJoins.status === 200 && cJoins.data.friends === 1, cJoins);
  check("C is told its lists changed", !!(await waitFor(sc.inbox, (m) => m.t === "friends")));
  check("with a fresh presence snapshot", !!(await waitFor(sc.inbox, (m) => m.t === "snapshot")));
  const friendsOfA = (await api(A, "GET", "/friends")).data.friends.map((f) => f.id).sort();
  check("A is friends with C only", JSON.stringify(friendsOfA) === JSON.stringify([C.id]), friendsOfA);
  const friendsOfC = (await api(C, "GET", "/friends")).data.friends.map((f) => f.id);
  check("C is not friends with B", JSON.stringify(friendsOfC) === JSON.stringify([A.id]), friendsOfC);
  const listed = (await api(A, "GET", "/groups")).data.groups[0];
  check("the owner sees three in", listed?.members === 3, listed);
  check("only the owner takes it back", (await api(B, "DELETE", `/groups/${link.code}`)).data?.groups?.length === 0);
  check("still there for the owner", (await api(A, "GET", "/groups")).data.groups.length === 1);
  check("a fourth link is refused", await (async () => {
    await api(A, "POST", "/groups");
    await api(A, "POST", "/groups");
    return (await api(A, "POST", "/groups")).status === 409;
  })());
  const after = await api(A, "DELETE", `/groups/${link.code}`);
  check("the owner takes it back", after.status === 200 && !after.data.groups.some((g) => g.code === link.code), after);
  check("a taken-back link is not found", (await fetch(`${BASE}/g/${link.code}`)).status === 404);
  const late = await api(B, "POST", `/groups/${link.code}/join`);
  check("nobody joins a taken-back link", late.status === 404, late);
  check("its friendships stay", (await api(A, "GET", "/friends")).data.friends.length === 1);
  for (const old of (await api(A, "GET", "/groups")).data.groups) await api(A, "DELETE", `/groups/${old.code}`);
  await api(C, "DELETE", `/blocks/${B.id}`);
  await api(A, "DELETE", `/friends/${C.id}`);
  await api(A, "DELETE", `/friends/${B.id}`);
  sc.ws.close();
  // A request just declined rests the pair: a link is no way around that no.
  console.log("… a minute's rest for the friend limit");
  await sleep(61_000);
  for (const old of (await api(A, "GET", "/groups")).data.groups) await api(A, "DELETE", `/groups/${old.code}`);
  await api(A, "DELETE", `/friends/${C.id}`);
  const asked = await api(C, "POST", "/friends/request", { query: "testalpha" });
  check("right after A removed C, C can still ask A directly", asked.status === 200 && asked.data.status === "sent", asked);
  await api(A, "DELETE", `/friends/${C.id}`);
  const fresh = (await api(A, "POST", "/groups")).data?.groups?.[0];
  const rested = await api(C, "POST", `/groups/${fresh?.code}/join`);
  check("C joins A's new link, but they stay apart after A's removal and no", rested.status === 200 && rested.data.friends === 0, rested);
  check("A is not friends with C", !(await api(A, "GET", "/friends")).data.friends.some((f) => f.id === C.id));
  await api(A, "DELETE", `/groups/${fresh?.code}`);
} else {
  console.log("SKIP group links: seed again for the third account");
}

check("exchange with junk refused", (await fetch(BASE + "/auth/exchange", { method: "POST", body: JSON.stringify({ code: "x", verifier: "y" }) })).status === 400);
const start = await fetch(BASE + "/auth/start?challenge=" + "a".repeat(43), { redirect: "manual" });
check(
  "auth/start sends the browser to Discord",
  start.status === 302 && start.headers.get("location")?.startsWith("https://discord.com/"),
  start.status === 503 ? "503: set DISCORD_CLIENT_SECRET in .dev.vars (see README → Test)" : start.status,
);
// The state is signed: one made up here, even in a matching cookie, goes nowhere near Discord.
const forged = "A".repeat(118);
const callback = await fetch(`${BASE}/auth/callback?code=x&state=${forged}`, { headers: { Cookie: `cb_login=${forged}` } });
check("a made-up state is refused", (await callback.text()).includes("Sign-in expired"), callback.status);

sa.ws.close();
console.log(failures === 0 ? "ALL PASSED" : `${failures} FAILED`);
process.exit(failures ? 1 : 0);
