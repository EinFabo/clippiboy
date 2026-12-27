"use strict";

const REPO = "EinFabo/clippiboy";
const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;

/* ---------- Deterministic noise, so the same moment always looks the same ---------- */

function hash(n, seed) {
  let x = Math.imul((n | 0) ^ seed, 0x9e3779b1);
  x ^= x >>> 15; x = Math.imul(x, 0x85ebca6b);
  x ^= x >>> 13; x = Math.imul(x, 0xc2b2ae35);
  x ^= x >>> 16;
  return (x >>> 0) / 4294967296;
}
function smooth(i, scale, seed) {
  const p = i / scale, a = Math.floor(p), f = p - a, s = f * f * (3 - 2 * f);
  return hash(a, seed) * (1 - s) + hash(a + 1, seed) * s;
}

// One value 0..1 per column and track.
const tracks = {
  game(i) {
    const fight = smooth(i, 40, 11);
    return Math.min(1, 0.18 + 0.25 * smooth(i, 6, 12) + (fight > 0.6 ? (fight - 0.6) * 1.6 : 0) + 0.2 * hash(i, 13));
  },
  discord(i) {
    const talking = smooth(i, 18, 21) > 0.55;
    return talking ? 0.25 + 0.55 * smooth(i, 2.5, 22) * (0.6 + 0.4 * hash(i, 23)) : 0.03 * hash(i, 24);
  },
  mic(i) {
    const talking = smooth(i, 26, 31) > 0.68;
    return talking ? 0.2 + 0.5 * smooth(i, 2, 32) * (0.6 + 0.4 * hash(i, 33)) : 0.02 * hash(i, 34);
  },
};
const COLORS = { game: "#8b5cf6", discord: "#a78bfa", mic: "#ddd6fe" };

function fitCanvas(canvas) {
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  const w = canvas.clientWidth, h = canvas.clientHeight;
  if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
  }
  const ctx = canvas.getContext("2d");
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  return { ctx, w, h };
}

/** Rests at both ends. */
const ease = (k) => { k = Math.min(1, Math.max(0, k)); return k * k * (3 - 2 * k); };

/* ---------- The buffer strip ---------- */

(function buffer() {
  const canvas = document.getElementById("buffer");
  const place = document.getElementById("banner");
  const saved = document.getElementById("saved");
  const tryBtn = document.getElementById("try");
  if (!canvas) return;

  const SPAN = 120;        // seconds the strip shows
  const CLIP = 30;         // seconds a save takes
  const COL = 4;           // px per column
  const DRAWN = 0.8;       // seconds the light takes around a saved clip
  const TAIL = 32;         // pieces of the light's tail, each fainter than the one before it
  const STANDS = 4.6;      // seconds until the banner goes
  const lanes = [1.3, 1, 1, 1];
  const laneSum = lanes.reduce((a, b) => a + b, 0);

  let t = 0;               // seconds of buffer time
  let last = performance.now();
  let visible = true;
  let saves = [];          // { at, shownAt, until }

  // The banner itself is the app's (tools/site-banner). Without it — an old
  // browser — the strip still shows what was saved.
  const banner = import("./banner.js").then((app) => app.banner(place)).catch(() => null);

  function save() {
    const now = performance.now();
    // Like the banner, the mark moves on to the newest clip.
    for (const s of saves) s.until = Math.min(s.until, now);
    saves.push({ at: t, shownAt: now, until: now + STANDS * 1000 });
    saves = saves.slice(-3);
    banner.then((app) => app?.save({
      detail: `Carrot Planet · ${CLIP} s`, game: "Carrot Planet", seconds: CLIP, picture: "img/clip.webp",
    }));
    saved.textContent = "";
    setTimeout(() => { saved.textContent = "Clip saved"; }, 1100);
    if (reduced) { draw(); setTimeout(draw, STANDS * 1000 + 50); }
  }

  function draw() {
    const { ctx, w, h } = fitCanvas(canvas);
    const speed = w / SPAN;                 // px per second
    const colSec = COL / speed;             // seconds per column
    const now = performance.now();
    ctx.clearRect(0, 0, w, h);

    // lanes
    let y = 0;
    const rows = lanes.map((f) => { const r = { y, h: (h * f) / laneSum }; y += r.h; return r; });

    const first = Math.floor((t - SPAN) / colSec) - 1;
    const lastCol = Math.ceil(t / colSec);
    const xOf = (sec) => w - (t - sec) * speed;

    // picture: tiles, one every six columns
    const pic = rows[0];
    for (let c = Math.floor(first / 6) * 6; c <= lastCol; c += 6) {
      const x = xOf(c * colSec);
      const light = 16 + 30 * smooth(c, 60, 41) + (hash(c, 42) > 0.93 ? 22 : 0);
      const hue = 250 + 40 * smooth(c, 90, 43);
      ctx.fillStyle = `hsl(${hue} 40% ${light}%)`;
      roundRect(ctx, x + 1, pic.y + 12, COL * 6 - 3, pic.h - 20, 4);
    }

    // audio lanes
    ["game", "discord", "mic"].forEach((name, k) => {
      const r = rows[k + 1], mid = r.y + r.h / 2, amp = r.h * 0.4;
      ctx.fillStyle = COLORS[name];
      for (let c = first; c <= lastCol; c++) {
        const v = tracks[name](c);
        const bh = Math.max(1, v * amp * 2);
        ctx.fillRect(xOf(c * colSec), mid - bh / 2, COL - 1.5, bh);
      }
    });

    // lane rules
    ctx.fillStyle = "rgba(255,255,255,0.06)";
    rows.slice(1).forEach((r) => ctx.fillRect(0, r.y, w, 1));

    // saved clips, marked the way the banner is drawn: one light runs around
    // them, and its line winds back until the banner goes
    const FADES = reduced ? 0 : 500;
    saves = saves.filter((s) => now < s.until + FADES);
    for (const s of saves) {
      const age = reduced ? DRAWN : (now - s.shownAt) / 1000;
      const seen = now < s.until ? 1 : 1 - ease((now - s.until) / FADES);
      const box = { x: xOf(s.at - CLIP) + 1, y: 1.5, w: CLIP * speed - 4, h: h - 3 };
      ctx.fillStyle = `rgba(139,92,246,${0.18 * seen * ease((age - 0.35) / 0.6)})`;
      roundRect(ctx, box.x, box.y, box.w, box.h, 10);

      // from the moment the key was pressed, back to where the clip begins, and around
      const path = new Path2D();
      const { x, y } = box, x1 = x + box.w, y1 = y + box.h, r = 10;
      path.moveTo(x1, y + box.h / 2);
      path.arcTo(x1, y, x, y, r);
      path.arcTo(x, y, x, y1, r);
      path.arcTo(x, y1, x1, y1, r);
      path.arcTo(x1, y1, x1, y, r);
      path.closePath();
      const round = 2 * (box.w + box.h) - (8 - 2 * Math.PI) * r;
      const line = (from, to, width, color) => {
        if (to <= from) return;
        ctx.setLineDash([(to - from) * round, 2 * round]);
        ctx.lineDashOffset = -from * round;
        ctx.lineWidth = width;
        ctx.strokeStyle = color;
        ctx.stroke(path);
      };
      ctx.save();
      ctx.globalAlpha = seen;
      const head = ease(age / DRAWN);
      line(0, head, 1.5, "rgba(167,139,250,0.35)");
      if (age < DRAWN + 0.25 && !reduced) {
        // the light and its tail
        ctx.globalAlpha = seen * (1 - ease((age - DRAWN) / 0.25));
        for (let i = 0; i < TAIL; i++) {
          const from = head - 0.3 * (1 - i / TAIL), to = from + 0.3 / TAIL;
          const bright = ((i + 1) / TAIL) ** 2;
          if (to <= 0) continue;
          line(Math.max(0, from), to, 7, `rgba(139,92,246,${0.28 * bright})`);
          line(Math.max(0, from), to, 2, `rgba(221,210,255,${bright})`);
        }
        ctx.globalAlpha = seen;
      }
      if (age >= DRAWN || reduced) {
        const left = reduced ? 1 : 1 - Math.min(1, (age - DRAWN) / (STANDS - DRAWN));
        ctx.globalAlpha = seen * (reduced ? 1 : ease((age - DRAWN) / 0.3));
        line(0, left, 1.5, "rgba(167,139,250,0.75)");
      }
      ctx.restore();
    }

    // now
    const g = ctx.createLinearGradient(w - 60, 0, w, 0);
    g.addColorStop(0, "rgba(18,18,21,0)");
    g.addColorStop(1, "rgba(18,18,21,0.9)");
    ctx.fillStyle = g;
    ctx.fillRect(w - 60, 0, 60, h);
    ctx.fillStyle = "#ef4444";
    ctx.fillRect(w - 2, 0, 2, h);
  }

  function roundRect(ctx, x, y, w, h, r) {
    ctx.beginPath();
    ctx.moveTo(x + r, y);
    ctx.arcTo(x + w, y, x + w, y + h, r);
    ctx.arcTo(x + w, y + h, x, y + h, r);
    ctx.arcTo(x, y + h, x, y, r);
    ctx.arcTo(x, y, x + w, y, r);
    ctx.fill();
  }

  function frame(ts) {
    const dt = Math.min(0.1, (ts - last) / 1000);
    last = ts;
    if (visible && !document.hidden) {
      t += dt;
      draw();
    }
    requestAnimationFrame(frame);
  }

  t = 1000; // start somewhere in the middle of an evening
  if (reduced) {
    draw();
    addEventListener("resize", draw);
  } else {
    requestAnimationFrame((ts) => { last = ts; frame(ts); });
    new IntersectionObserver(([e]) => { visible = e.isIntersecting; }).observe(canvas);
    // The one thing the page does by itself: show a save once.
    setTimeout(() => { if (visible && !saves.length) save(); }, 2400);
  }

  tryBtn.addEventListener("click", save);
})();

/* ---------- The mixer ---------- */

(function mixer() {
  const rows = [...document.querySelectorAll(".mix-row[data-track]")];
  const sum = document.getElementById("sum");
  if (!rows.length || !sum) return;

  const N = 120;
  const OFFSET = 1400;

  const gainOf = (row) => {
    const muted = row.querySelector(".mute").getAttribute("aria-pressed") === "true";
    return muted ? 0 : Math.pow(10, Number(row.querySelector("input").value) / 20);
  };

  function bars(canvas, values, color) {
    const { ctx, w, h } = fitCanvas(canvas);
    ctx.clearRect(0, 0, w, h);
    const bw = w / values.length, mid = h / 2;
    values.forEach((v, i) => {
      const clipped = v > 1;
      const bh = Math.max(1, Math.min(1, v) * (h - 2));
      ctx.fillStyle = clipped ? "#ef4444" : color;
      ctx.fillRect(i * bw, mid - bh / 2, Math.max(1, bw - 1.2), bh);
    });
  }

  function render() {
    const total = new Array(N).fill(0);
    rows.forEach((row) => {
      const name = row.dataset.track;
      const g = gainOf(row);
      const vals = [];
      for (let i = 0; i < N; i++) {
        const v = tracks[name](OFFSET + i) * 0.5 * g;
        vals.push(v);
        total[i] += v;
      }
      bars(row.querySelector("canvas"), vals, COLORS[name]);
    });
    bars(sum, total, "#ffffff");
  }

  rows.forEach((row) => {
    const input = row.querySelector("input");
    const out = row.querySelector("output");
    const mute = row.querySelector(".mute");
    input.addEventListener("input", () => {
      const v = Number(input.value);
      out.textContent = (v > 0 ? "+" : "") + v + " dB";
      render();
    });
    mute.addEventListener("click", () => {
      mute.setAttribute("aria-pressed", mute.getAttribute("aria-pressed") === "true" ? "false" : "true");
      render();
    });
  });

  render();
  let rt = 0;
  addEventListener("resize", () => { cancelAnimationFrame(rt); rt = requestAnimationFrame(render); });
})();

/* ---------- The sliding mark in the nav, like the app's ---------- */

(function nav() {
  const nav = document.querySelector(".pillnav");
  if (!nav) return;
  const mark = nav.querySelector(".pillnav-mark");
  const links = [...nav.querySelectorAll('a[href^="#"]')];
  let current = null;

  function moveTo(a) {
    if (!a) { mark.style.opacity = "0"; return; }
    mark.style.width = a.offsetWidth + "px";
    mark.style.transform = `translateX(${a.offsetLeft}px)`;
    mark.style.opacity = "1";
  }
  function setCurrent(a) {
    current = a;
    links.forEach((l) => (l === a ? l.setAttribute("aria-current", "true") : l.removeAttribute("aria-current")));
    moveTo(a);
  }

  links.forEach((a) => {
    a.addEventListener("mouseenter", () => moveTo(a));
  });
  nav.addEventListener("mouseleave", () => moveTo(current));

  const sections = links.map((a) => document.querySelector(a.getAttribute("href")));
  const seen = new Map();
  const io = new IntersectionObserver((entries) => {
    entries.forEach((e) => seen.set(e.target, e.isIntersecting));
    const i = sections.findIndex((sec) => seen.get(sec));
    setCurrent(i >= 0 ? links[i] : null);
  }, { rootMargin: "-45% 0px -50% 0px" });
  sections.forEach((sec) => sec && io.observe(sec));
})();

/* ---------- Latest release ---------- */

// The page is published with the latest release already written into it, and
// release.json beside it (.github/scripts/bake-release.mjs, run after every
// release). Only where that file is missing — a local copy, a deploy that could
// not reach GitHub — does the browser ask the GitHub API itself: 60 requests an
// hour per address, which is why it is the fallback and not the way.

const isSetup = (a) => /-setup\.exe$/i.test(a.name);

/** The baked file. Same origin, no rate limit, and never older than the deploy. */
async function fromSite() {
  try {
    const res = await fetch("release.json", { cache: "no-cache" });
    if (!res.ok) return null;
    const data = await res.json();
    return data && data.setup ? data : null;
  } catch {
    return null;
  }
}

/** The same shape, asked of GitHub. */
async function fromApi() {
  const KEY = "clippiboy-release-v2";
  try {
    const kept = JSON.parse(sessionStorage.getItem(KEY));
    if (kept) return kept;
  } catch {}
  let list;
  try {
    const res = await fetch(`https://api.github.com/repos/${REPO}/releases?per_page=100`, {
      headers: { Accept: "application/vnd.github+json" },
    });
    if (!res.ok) return null;
    list = await res.json();
  } catch {
    return null; // the links already point at the release page
  }
  const apps = list.filter((r) => !r.draft && !r.prerelease && /^v\d/.test(r.tag_name));
  // A release still uploading has no installer yet — the one before it is the
  // one to offer, and nothing half-done goes into the cache.
  const latest = apps.find((r) => r.assets.some(isSetup));
  if (!latest) return null;
  const setup = latest.assets.find(isSetup);
  const plugin = latest.assets.find((a) => /\.streamDeckPlugin$/i.test(a.name));
  const data = {
    version: latest.tag_name.replace(/^v/, ""),
    publishedAt: latest.published_at,
    url: latest.html_url,
    setup: { url: setup.browser_download_url, size: setup.size },
    plugin: plugin ? { url: plugin.browser_download_url } : null,
  };
  try { sessionStorage.setItem(KEY, JSON.stringify(data)); } catch {}
  return data;
}

/** Wording has to match bake-release.mjs, which writes the same into the HTML. */
function show(data) {
  if (data.plugin) {
    document.querySelectorAll("[data-plugin]").forEach((a) => { a.href = data.plugin.url; });
  }
  const mb = (data.setup.size / 1048576).toFixed(1);
  document.querySelectorAll("[data-version]").forEach((el) => {
    el.textContent = `Version ${data.version}, ${mb} MB`;
  });
  const target = document.querySelector("[data-release]");
  if (target) {
    const date = data.publishedAt
      ? new Date(data.publishedAt).toLocaleDateString("en-GB", {
          day: "numeric", month: "long", year: "numeric", timeZone: "UTC",
        })
      : "";
    const link = document.createElement("a");
    link.href = data.url;
    link.textContent = "What's new";
    target.replaceChildren(
      `ClippiBoy ${data.version}${date ? `, released ${date}` : ""}. `,
      link,
    );
  }
}

// A campaign can link to the page instead of the file: clippiboy.com/?ref=tiktok1
// makes the download buttons count for tiktok1.
(function downloadSource() {
  const ref = (new URLSearchParams(location.search).get("ref") || "").toLowerCase();
  if (!/^[a-z0-9-]{1,32}$/.test(ref)) return;
  document.querySelectorAll("[data-download]").forEach((a) => {
    a.href = `https://clippiboy.com/get/${ref}`;
  });
})();

// Real downloads, counted by clippiboy.com/get/… itself. GitHub's counter is no
// use here: the updater fetches the same installer, so every update would count.
(async function downloads() {
  try {
    const res = await fetch("/stats.json", { cache: "no-cache" });
    if (!res.ok) return;
    const { downloads } = await res.json();
    if (!(downloads > 0)) return;
    document.querySelectorAll("[data-downloads]").forEach((el) => {
      el.textContent = ` · ${downloads.toLocaleString("en-US")} downloads`;
      el.hidden = false;
    });
  } catch {}
})();

(async function release() {
  const data = (await fromSite()) ?? (await fromApi());
  if (data) show(data);
})();
