import { test } from "node:test";
import assert from "node:assert/strict";
import { whatsNew } from "./whatsNew.ts";

test("only the list lines of the notes are changes", () => {
  const notes =
    "- Updates say what's new\r\n* A recording shows its time left\n\nInstaller below under *Assets*.\n\n`x.streamDeckPlugin` is the plugin.";
  assert.deepEqual(whatsNew(notes), ["Updates say what's new", "A recording shows its time left"]);
});

test("notes from before the changelog show nothing", () => {
  assert.deepEqual(whatsNew("Installer below under *Assets*. Existing installations announce it themselves."), []);
  assert.deepEqual(whatsNew(null), []);
  assert.deepEqual(whatsNew(""), []);
});

test("an empty list line is no change", () => {
  assert.deepEqual(whatsNew("- \n-   Real one  "), ["Real one"]);
});
