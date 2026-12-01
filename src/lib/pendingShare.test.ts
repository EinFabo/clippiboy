import { test } from "node:test";
import assert from "node:assert/strict";
import { needsSignIn, PENDING_SHARE_MS, pendingShareStep, signInShareLabel } from "./pendingShare.ts";

const at = 1_000_000;
const pending = { kind: "link" as const, clipId: "c1", at };
const state = (signedIn: boolean, signingIn: boolean) => ({ signedIn, signingIn });

test("signed out, the items say to sign in", () => {
  assert.equal(signInShareLabel("link"), "Sign in to share as link");
  assert.equal(signInShareLabel("post"), "Sign in to post");
});

test("a share link needs a sign-in, a post to a connected channel does not", () => {
  assert.equal(needsSignIn("link", false), true);
  assert.equal(needsSignIn("link", true), false);
  // The webhook carries its own token: signed out, the channel still takes the post.
  assert.equal(needsSignIn("post", false), false);
  assert.equal(needsSignIn("post", true), false);
});

test("once signed in, the share goes on by itself", () => {
  assert.equal(pendingShareStep(pending, state(false, true), state(true, false), at + 5_000), "run");
});

test("while the browser is open it waits", () => {
  assert.equal(pendingShareStep(pending, state(false, false), state(false, true), at + 1_000), "wait");
  assert.equal(pendingShareStep(pending, state(false, true), state(false, true), at + 60_000), "wait");
});

test("a sign-in cancelled or failed shares nothing", () => {
  assert.equal(pendingShareStep(pending, state(false, true), state(false, false), at + 5_000), "drop");
});

test("a sign-in that comes much later shares nothing", () => {
  assert.equal(pendingShareStep(pending, state(false, true), state(true, false), at + PENDING_SHARE_MS + 1), "drop");
  assert.equal(pendingShareStep(pending, state(false, true), state(false, true), at + PENDING_SHARE_MS + 1), "drop");
});

test("nothing waiting, nothing to do", () => {
  assert.equal(pendingShareStep(null, state(false, true), state(true, false), at), "drop");
});
