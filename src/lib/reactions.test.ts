import { test } from "node:test";
import assert from "node:assert/strict";
import { REACTIONS, canReact, nextReaction, reactionsBadge, reactionsTitle } from "./reactions.ts";
import type { Reaction } from "./types.ts";

test("the five reactions, in their order", () => {
  assert.deepEqual([...REACTIONS], ["👍", "😂", "🔥", "😮", "💀"]);
});

test("only a clip that came from a friend with its offer takes a reaction", () => {
  assert.equal(canReact({ received: { friendId: "luca", offer: "o1", reaction: null } }), true);
  assert.equal(canReact({ received: null }), false);
  // Received before 1.1: no offer kept, nothing to name for the sender.
  assert.equal(canReact({}), false);
});

test("picking the chosen one again takes it back, another one changes it", () => {
  assert.equal(nextReaction(null, "😂"), "😂");
  assert.equal(nextReaction("😂", "🔥"), "🔥");
  assert.equal(nextReaction("😂", "😂"), null);
});

test("the sender's tile shows the emoji, the hover says who", () => {
  const reactions: Reaction[] = [
    { friendId: "luca", name: "Luca", emoji: "🔥", at: 2 },
    { friendId: "marvin", name: "Marvin", emoji: "😂", at: 1 },
  ];
  assert.equal(reactionsBadge(reactions), "😂🔥");
  assert.equal(reactionsTitle(reactions), "Marvin reacted 😂 · Luca reacted 🔥");
  assert.equal(reactionsBadge([]), "");
  // Streamer mode hides the names.
  assert.equal(reactionsTitle(reactions, true), "2 reactions");
  assert.equal(reactionsTitle(reactions.slice(0, 1), true), "1 reaction");
});
