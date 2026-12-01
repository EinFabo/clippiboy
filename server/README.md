# ClippiBoy friends server

A Cloudflare Worker behind the Friends page: sign-in with Discord, friend lists
in D1, and one Durable Object per user (`Hub`) that holds the app's live
connection and passes presence — online, which game, since when — to friends.

Live at `https://api.clippiboy.com`; the old `clippiboy-friends.<account>.workers.dev`
stays on for builds from before the domain. The app talks to it from
`src-tauri/src/friends.rs`.

## Deploy

```sh
npm install
npm run deploy        # applies migrations/ to D1, then deploys
```

## Discord

Sign-in needs a Discord application (https://discord.com/developers/applications):

1. OAuth2 → Redirects, both of them: `https://api.clippiboy.com/auth/callback` and
   `https://clippiboy-friends.<account>.workers.dev/auth/callback`
2. The Client ID goes into `vars.DISCORD_CLIENT_ID` in `wrangler.jsonc`.
3. The Client Secret: `npx wrangler secret put DISCORD_CLIENT_SECRET`
4. `npm run types && npm run deploy`

Until then `/auth/start` answers 503 and the app shows the error.

## Deleted accounts

Deleting an account keeps, for seven days, a fingerprint of its Discord id
(HMAC-SHA256 under a secret pepper) with the times of its links that still
count against the week and a suspension if one stood (`departed`, migration
0010). Signing in again with that Discord account takes them over, so deleting
and coming back neither starts the weekly link limit over nor lifts a
suspension. The hourly cron deletes rows older than seven days.

The pepper is a secret of its own; set it once before deploying, and keep it —
a new one makes every row left so far unmatchable:

```sh
openssl rand -base64 32 | npx wrangler secret put DEPARTED_PEPPER
```

Without it accounts still sign in and delete as before, but nothing outlives a
deletion (the log says so). For `wrangler dev`, put a local value in
`.dev.vars` (ignored by git): `DEPARTED_PEPPER="local-dev-pepper-not-a-secret"`.

## How sign-in works

The app opens `/auth/start?challenge=…` with the hash of a verifier it keeps.
Discord returns the browser to `/auth/callback`, which hands the app a one-time
code through `clippiboy://auth?code=…`. Only the app holding the verifier can
trade that code for a session at `/auth/exchange`, and a cookie ties the
callback to the browser that started the login. The start writes nothing: the
state it hands Discord carries the challenge and the start time under an
HMAC (keyed with the Discord client secret), and the sign-in's row is written
only once Discord has confirmed it. A state signs in once; one Discord turned
down is dropped from the cookie and noted in the edge cache. Sessions are
stored as hashes and expire after 180 days without use; the hourly cron then
deletes them.

## Limits

D1's free plan writes 100,000 rows a day for everybody together, so no single
caller may come near that. Routes anyone may call count per address (an IPv6
address per /48): `ANON_LIMIT`, 10 a minute per route, plus a daily ceiling
for pings. Signed-in routes that change something count per account:
`USER_LIMIT`, 30 a minute, and on top of it

- `SHARE_LIMIT`, 6 a minute: an upload and its poster;
- `CONNECT_LIMIT`, 2 a minute: starting "Connect channel";
- `FRIEND_LIMIT`, 10 a minute: a friend request that writes (a refused one
  does not count, so mistyped names never run into it), unfriending or
  declining, blocking and unblocking, the "accept requests" switch, and
  making, taking back or joining a group link.

A request withdrawn or declined (by hand or with a block) rests the pair for
ten minutes: neither may ask the other again before (`request_cooldowns`,
migration 0016). A request sent, withdrawn or declined tells both apps to
fetch their lists again and nothing more; only a friendship begun or ended
also sends both a fresh presence snapshot, which asks every friend's hub.

An upload that fails stays behind as a deleted share marked `failed`. Five a
week are free; past that each counts against the week like a link, so
failing on purpose runs out after eight tries. A link takes one poster. An account has at most 20 requests waiting for an answer.

Opening the live connection (`GET /ws`) counts against `ANON_LIMIT` per
account, ten a minute, since every connection wakes the user's hub. A dial
that fails to sign in wakes none; only those count per address, ten a minute,
so a shared address (a carrier's NAT, an IPv6 /48) or everybody behind one
dialling back after a deploy keeps nobody signed in out. The app dials once
after a drop and backs off from a second to a minute.

The hub (one Durable Object per user) has budgets of its own, per user across
all connections (`hubrules.ts`): 20 messages at once and then two a second
before anything is read or written — past that the socket is closed with 4008;
presence to friends ten at once and then one per 30 s; five hellos and then one
a minute; relays 30 at once and then ten a minute, since each one wakes a
friend's hub and the free plan has 100,000 Durable Object requests a day. A
budget is written to storage only when a token is taken.

What one account can still write is about 62,000 rows a day: some 50,000 from
friend changes (a withdrawn request also writes its pair's rest) and 12,000
from channel starts, each at its full limit around the clock. That is more
than half the free writes — one account cannot take the rest down, two
together still could. Workers Paid lifts the ceiling altogether.

## Group links

`clippiboy.com/g/<code>` (`groups.ts`, migration 0018) brings a whole group
in at once: whoever joins becomes friends with everyone who joined before,
its owner included — joining the same link is everybody's consent — except
where either side blocked the other, someone is suspended, or either side
has 200 friends (`MAX_FRIENDS`). Each pair is told as for any new friendship
(lists and a fresh presence snapshot), and the app says "You and … are
friends now" for friends that came without a request.

A link lives seven days, takes 25 people (the owner is the first), and its
owner may have three at once and take one back (`GET`/`POST /groups`,
`DELETE /groups/<code>`). The code is twelve characters (about 59 bits) and
the page is counted per address like an invite (`ANON_LIMIT`, route
`group`), so codes are not guessed. The page names nobody, only how many
joined. Taking a link back or its time running out (the hourly cron)
deletes it with its members; the friendships stay.

Two ways in, as with invite links: "Join" on the page (`/g/<code>/join`,
only a click on our own page) leaves a signed `cb_group` cookie for the
whole domain, and a sign-in by an account made after that click joins
(`groupAtSignIn`); "Open ClippiBoy" hands the code to an app that is signed
in already, which asks and then calls `POST /groups/<code>/join`. The site
proxy passes both paths through.

## Test

`scripts/e2e.mjs` runs the whole flow with three seeded test accounts against a
local `wrangler dev` — see the comment at the top:

```sh
npx wrangler d1 migrations apply clippiboy-friends --local
node scripts/e2e.mjs --seed > seed.sql && npx wrangler d1 execute clippiboy-friends --local --file seed.sql
npx wrangler dev --port 8799 &
node scripts/e2e.mjs
```

A sign-in's start signs its state with the Discord client secret, so for
`wrangler dev` `.dev.vars` needs one too — any value will do locally:
`DISCORD_CLIENT_SECRET="local-dev-not-a-secret"`. Opening the live connection
is limited to ten a minute per account, and a run opens seven for the first
one: leave a minute between runs. Before the group links it rests a minute
itself, since the steps before spend the friend limit, and once more before
the last group step.

It goes to `http://127.0.0.1:8799`, or to `FRIENDS_SERVER`. Any server that is
not this computer, the deployed worker included, it refuses unless run with
`--production`.

## Relay

Besides presence, the socket carries `{t: "relay", to, body}`: the hub passes
`body` on to that friend's apps as `{t: "relay", from, body}` and keeps nothing.
It is the handshake for sending a clip (`src-tauri/src/share.rs`) — the clip
itself goes PC to PC over iroh, never through here. Only accepted friends, at
most 4 KB and 30 messages per 10 s per user (all connections together); otherwise, or when the
friend has no app online, the sender gets `{t: "relayFailed", to, ref, reason}`.

A user has at most four connections (a fifth closes the oldest with 4002),
and raw messages over 8 KB are dropped unread. Presence is published at most
ten at once and then one per 30 s, the last change always; hellos are
limited to five at once and then one per minute (the connection closes with
4003). Both budgets are kept in the hub's storage, so they hold across its sleep.

Presence also carries `status` (a line of the user's own, cut to 60 characters)
and `busy`; going offline stamps `lastSeen` in the user's hub, which snapshots
and presence messages pass on.
