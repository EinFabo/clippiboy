import { test } from "node:test";
import assert from "node:assert/strict";
import { DOWN_AFTER_MS, OFFLINE_LINE, OFFLINE_REASON, downNow, friendsReach, offlineLink } from "./friendsOffline.ts";
import type { LinkReason } from "./linkReason.ts";

test("signed in without the server is offline, not a list of absent friends", () => {
  assert.equal(friendsReach({ signedIn: false, down: true, friends: 3 }), "signedOut");
  assert.equal(friendsReach({ signedIn: true, down: true, friends: 3 }), "offline");
  // Offline beats "No friends yet": its invite link needs the server too.
  assert.equal(friendsReach({ signedIn: true, down: true, friends: 0 }), "offline");
  assert.equal(friendsReach({ signedIn: true, down: false, friends: 0 }), "noFriends");
  assert.equal(friendsReach({ signedIn: true, down: false, friends: 2 }), "list");
  assert.equal(OFFLINE_LINE, "Offline — can't reach the friends server");
});

test("down counts from the loss, after a reconnect's moment", () => {
  assert.equal(downNow(null, 10_000), false);
  assert.equal(downNow(1_000, 1_000 + DOWN_AFTER_MS - 1), false);
  assert.equal(downNow(1_000, 1_000 + DOWN_AFTER_MS), true);
});

test("a link that needs the server is off while it is gone, and says why", () => {
  const ready: LinkReason = { live: null, reason: null, enabled: true };
  assert.deepEqual(offlineLink(ready, false), ready);
  assert.deepEqual(offlineLink(ready, true), { live: null, reason: OFFLINE_REASON, enabled: false });
  // A live link is copied from here, nothing goes up: it stays.
  const live: LinkReason = {
    live: { clipId: "c1", url: "https://clippiboy.com/c/x", expiresAt: 9, createdAt: 1 } as unknown as LinkReason["live"],
    reason: null,
    enabled: true,
  };
  assert.deepEqual(offlineLink(live, true), live);
});
