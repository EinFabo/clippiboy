import { test } from "node:test";
import assert from "node:assert/strict";
import { downloadCeiling, DOWNLOADS, DOWNLOADS_PER_DAY, rewriteLocation, SITE_CSP, toApi, validRelease, withSecurityHeaders } from "../site-proxy/rules.ts";

const setup = `${DOWNLOADS}v1.0.0/ClippiBoy_1.0.0_x64-setup.exe`;

test("a release of ours passes, with its version and setup", () => {
  assert.deepEqual(validRelease({ version: "1.0.0", setup: { url: setup, size: 1 } }), { version: "1.0.0", url: setup });
});

test("a setup from anywhere else is not fetched", () => {
  for (const url of [
    "https://evil.example/ClippiBoy.exe",
    "https://github.com/someone/clippiboy/releases/download/v1.0.0/x.exe",
    "http://github.com/EinFabo/clippiboy/releases/download/v1.0.0/x.exe",
    "https://github.com.evil.example/EinFabo/clippiboy/releases/download/v1.0.0/x.exe",
    "https://user@github.com/EinFabo/clippiboy/releases/download/v1.0.0/x.exe",
    `${DOWNLOADS}../../../../other/repo/x.exe`,
    "not a url",
  ]) {
    assert.equal(validRelease({ version: "1.0.0", setup: { url } }), null, url);
  }
  assert.equal(validRelease({ version: "1.0.0" }), null);
  assert.equal(validRelease({ version: "1.0.0", setup: { url: 5 } }), null);
  assert.equal(validRelease(null), null);
});

test("the version goes into a file name only as plain numbers", () => {
  for (const version of ['1.0.0"; x="', "1.0", "1.0.0-beta", "v1.0.0", "1.0.0\r\nX: y", ""]) {
    assert.equal(validRelease({ version, setup: { url: setup } }), null, version);
  }
  assert.equal(validRelease({ version: 100, setup: { url: setup } }), null);
});

test("GitHub's redirects come back to clippiboy.com", () => {
  assert.equal(rewriteLocation("https://einfabo.github.io/clippiboy/img/"), "https://clippiboy.com/img/");
  assert.equal(rewriteLocation("https://einfabo.github.io/clippiboy"), "https://clippiboy.com/");
  assert.equal(rewriteLocation("/clippiboy/img/"), "/img/");
  assert.equal(rewriteLocation("/clippiboy"), "/");
  assert.equal(rewriteLocation("/clippiboy?x=1"), "/?x=1");
});

test("a rewritten redirect never leaves the site", () => {
  assert.equal(rewriteLocation("/clippiboy//evil.example"), "/evil.example");
  assert.equal(rewriteLocation("/clippiboy/\\evil.example"), "/evil.example");
  assert.equal(rewriteLocation("/clippiboy///evil.example/x"), "/evil.example/x");
  assert.equal(rewriteLocation("https://einfabo.github.io/clippiboy//evil.example"), "https://clippiboy.com/evil.example");
  // Not under the site: left alone.
  assert.equal(rewriteLocation("/clippiboyfoo"), "/clippiboyfoo");
  assert.equal(rewriteLocation("https://github.com/EinFabo"), "https://github.com/EinFabo");
});

test("pages get a policy, nosniff and a referrer policy", () => {
  const headers = withSecurityHeaders(new Headers({ "Content-Type": "text/html" }));
  assert.equal(headers.get("Content-Security-Policy"), SITE_CSP);
  assert.equal(headers.get("X-Content-Type-Options"), "nosniff");
  assert.equal(headers.get("Referrer-Policy"), "strict-origin-when-cross-origin");
  assert.match(SITE_CSP, /frame-ancestors 'none'/);
  assert.match(SITE_CSP, /script-src 'self'(;|$)/);
  assert.doesNotMatch(SITE_CSP, /unsafe-inline|unsafe-eval/);
  // What main.js asks for.
  assert.match(SITE_CSP, /connect-src 'self' https:\/\/api\.github\.com/);
});

test("downloads are counted up to a ceiling a day, set by the var or the default", () => {
  assert.equal(downloadCeiling("500"), 500);
  for (const junk of [undefined, "", "0", "-3", "1.5", "lots"]) assert.equal(downloadCeiling(junk), DOWNLOADS_PER_DAY, String(junk));
  assert.equal(DOWNLOADS_PER_DAY, 2000);
});

test("share pages, invite links and group links go to the API, nothing else", () => {
  for (const path of ["/c/abc123", "/c/abc123/add", "/i/K7QXM2PD", "/i/K7QX-M2PD/add", "/g/K7QXM2PDABCD", "/g/k7qxm2pdabcd/join"]) {
    assert.equal(toApi(path), true, path);
  }
  for (const path of ["/", "/privacy.html", "/g/", "/g/K7QXM2PDABCD/add", "/g/K7QXM2PDABCDE", "/g/K7QX/join", "/i/abc", "/groups", "/c/ABC"]) {
    assert.equal(toApi(path), false, path);
  }
});
