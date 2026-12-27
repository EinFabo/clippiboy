import { test } from "node:test";
import assert from "node:assert/strict";
import { answerLine, cut, oneByOne, pair, pieces, shorten, wrap } from "./words.ts";

/** Every letter 10 px wide. */
const width = (text: string) => [...text].length * 10;

test("a long game is shortened, never what is said about it", () => {
  const game = "Call of Duty: Modern Warfare III";
  const line = shorten(`${game} · 5:00`, game, 250, width);
  assert.ok(line.endsWith("… · 5:00") && line.startsWith("Call of Duty"), line);
  assert.ok(width(line) <= 250);
  assert.equal(shorten("Hades · 32 s", "Hades", 250, width), "Hades · 32 s");
  // A length alone has nothing to shorten.
  assert.equal(shorten("1:02:03 · adding the camera", null, 100, width), "1:02:03…");
});

test("a long name leaves room for the message", () => {
  const line = shorten("xXShadowHunterXx sent you a friend request", "xXShadowHunterXx", 360, width);
  assert.equal(line, "xXShadowH… sent you a friend request");
});

test("cutting never tears an emoji apart", () => {
  assert.equal(cut("👩‍🚀👩‍🚀👩‍🚀👩‍🚀", 90, width), "👩‍🚀👩‍🚀…");
});

test("text breaks between words and ends in an ellipsis", () => {
  assert.deepEqual(wrap("one two three", 2, 100, width), ["one two", "three"]);
  assert.deepEqual(wrap("one two three four five six", 2, 100, width), ["one two", "three fou…"]);
  assert.deepEqual(wrap("D:\\Clips\\Somewhere", 2, 100, width), ["D:\\Clips\\S", "omewhere"]);
  assert.deepEqual(wrap("", 2, 100, width), []);
});

test("nothing dangles before the ellipsis", () => {
  assert.equal(cut("aaaa – bbbb", 80, width), "aaaa…");
});

test("no word is left alone in the second line", () => {
  assert.deepEqual(pair("aaaa bbbb cccc dddd eeee", 200, width), ["aaaa bbbb cccc", "dddd eeee"]);
  assert.deepEqual(pair("aaaa bbbb cccc dddd eeee ffff", 200, width), ["aaaa bbbb cccc dddd", "eeee ffff"]);
  assert.deepEqual(pair("aaaa bbbb", 200, width), ["aaaa bbbb"]);
});

test("how to answer goes last", () => {
  const line = "From xXShadowHunterXx · 2 reactions · Alt+C to answer";
  assert.equal(answerLine(line, "Alt+C", 400, width), "2 reactions · Alt+C to answer");
  assert.equal(
    answerLine("It arrived damaged on their side · Alt+C to retry", "Alt+C", 300, width),
    "It arrived d… · Alt+C to retry",
  );
  assert.equal(answerLine("From Luca", null, 50, width), "From…");
});

test("the hotkey stands out", () => {
  assert.deepEqual(pieces("48 MB · Alt+C to answer", "Alt+C"), [
    { text: "48 MB · ", strong: false },
    { text: "Alt+C", strong: true },
    { text: " to answer", strong: false },
  ]);
  assert.deepEqual(pieces("48 MB", null), [{ text: "48 MB", strong: false }]);
});

test("only short lines in letters that stand alone come out one by one", () => {
  assert.ok(oneByOne("Counter-Strike 2 · 32 s"));
  assert.ok(oneByOne("Ведьмак 3 · 32 s"));
  assert.ok(!oneByOne("Call of Duty: Modern Warfare III · 5:00"));
  assert.ok(!oneByOne("مرحبا"));
  assert.ok(!oneByOne("🔥 · 32 s"));
});
