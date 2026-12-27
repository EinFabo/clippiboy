/**
 * The banner lab: every banner and every way from one to the next, outside the
 * app. Only for looking at them — it is no entry point of the app's build and
 * nothing in the app knows of it.
 *
 *   npm run banner-lab
 *
 * Everything is played by the same `Show` as in the overlay window, once large
 * and once in its real size. The time is moved by hand, so that it can be
 * stopped, slowed down and filmed; "live" plays it the way the app does, with
 * nothing drawn by script once a banner stands.
 */
import "@/index.css";
import "@/overlay/overlay.css";
import { applyAccent } from "@/lib/accent";
import type { BannerEvent, OverlayBanner, OverlayCorner } from "@/lib/types";
import type { Outside } from "@/overlay/act";
import { Show } from "@/overlay/show";
import { CHAINS, type Act, type Chain } from "./chains";
import { MESSAGES, MORE, lengthen } from "./messages";

interface Options {
  corner: OverlayCorner;
  /** The standing time from the settings. */
  duration: number;
  /** A colour, or empty for the violet. */
  accent: string;
  picture: boolean;
  long: boolean;
  recBadge: boolean;
}

const options: Options = {
  corner: "bottomRight",
  duration: 3500,
  accent: "",
  picture: true,
  long: false,
  recBadge: true,
};

const ask = new URLSearchParams(location.search);

/** Stand-ins for a clip's picture and a friend's, unless the address names one. */
function painted(kind: "clip" | "face"): string {
  const canvas = document.createElement("canvas");
  const [w, h] = kind === "clip" ? [960, 540] : [160, 160];
  canvas.width = w;
  canvas.height = h;
  const g = canvas.getContext("2d")!;
  const sky = g.createLinearGradient(0, 0, w * 0.2, h);
  const stops = kind === "clip" ? ["#26406b", "#c98a6a", "#f1d9a8", "#4c6a4a"] : ["#5f7f9c", "#33475f", "#33475f", "#33475f"];
  stops.forEach((stop, i) => sky.addColorStop(i / 3, stop));
  g.fillStyle = sky;
  g.fillRect(0, 0, w, h);
  if (kind === "clip") {
    for (let i = 0; i < 9; i++) {
      g.fillStyle = `hsl(${120 + i * 9} 24% ${34 - 2 * i}%)`;
      g.beginPath();
      g.moveTo(i * 120 - 60, h);
      g.lineTo(i * 120 + 40, h * (0.45 + 0.07 * (i % 3)));
      g.lineTo(i * 120 + 170, h);
      g.fill();
    }
  } else {
    g.fillStyle = "#e3b08c";
    g.beginPath();
    g.arc(80, 66, 27, 0, 7);
    g.fill();
    g.fillStyle = "#e8e4dc";
    g.beginPath();
    g.ellipse(80, 160, 56, 50, 0, 0, 7);
    g.fill();
  }
  return canvas.toDataURL("image/png");
}

const PICTURES = { clip: ask.get("clip") ?? painted("clip"), face: ask.get("face") ?? painted("face") };
const scene = ask.get("scene");
if (scene) document.getElementById("scene")!.style.backgroundImage = `url("${scene}")`;

/** Everything a banner can be asked for by: its event, or one of the variants. */
function bannerOf(name: string): OverlayBanner {
  const [event, variant] = MORE[name] ?? [name as BannerEvent, {}];
  const message = { ...MESSAGES[event], ...variant };
  const banner: OverlayBanner = {
    event,
    detail: null,
    thumbPath: null,
    game: null,
    seconds: null,
    name: null,
    avatar: null,
    hotkey: null,
    count: null,
    emoji: null,
    offer: false,
    durationMs: options.duration,
    ...message,
    brisk: options.duration <= 2000,
    corner: options.corner,
  };
  if (banner.thumbPath && !options.picture) banner.thumbPath = null;
  if (banner.avatar) banner.avatar = PICTURES.face;
  return options.long ? lengthen(banner) : banner;
}

const events = Object.keys(MESSAGES);
const names = [...events, ...Object.keys(MORE)];

/** One banner by itself is a chain too. */
function chainOf(name: string): Chain {
  if (CHAINS[name]) return CHAINS[name];
  const { durationMs } = bannerOf(name);
  return { label: name, steps: [[0, name]], length: Math.min(9, durationMs / 1000 + 0.8) };
}

const sleep = (ms = 0) => new Promise((done) => setTimeout(done, ms));

class Player {
  chain: Chain = chainOf("clipSaved");
  private steps: [number, Act][] = [];
  private next = 0;
  private t = 0;
  private now = 0;
  private shows: Show[] = [];
  private live = false;

  /** From the beginning. `live` hands it over to the app's own clock. */
  async begin(live = false) {
    this.live = live;
    applyAccent({ mode: "solid", color: options.accent || null, color2: null, speed: "slow" });
    this.shows.forEach((show) => show.destroy());
    this.t = this.now = 0;
    this.next = 0;
    this.steps = this.expanded();
    const outside = (large: boolean): Outside => ({
      now: live ? () => performance.now() : () => this.now,
      byHand: !live,
      scale: () => (large ? 2.9 : 1) * window.devicePixelRatio,
      picture: (path) => (path ? PICTURES.clip : undefined),
    });
    this.shows = (["large", "real"] as const).map(
      (id) => {
        const host = document.createElement("div");
        host.className = "cb-stage";
        document.getElementById(id)!.replaceChildren(host);
        return new Show(host, outside(id === "large"));
      },
    );
    this.shows.forEach((show) => show.place(options.corner, options.recBadge));
  }

  /** The status comes once a second while a recording runs. */
  private expanded(): [number, Act][] {
    const steps: [number, Act][] = [];
    for (const [at, act] of this.chain.steps) {
      if (typeof act !== "object" || !("runs" in act)) {
        steps.push([at, act]);
        continue;
      }
      const stop = this.chain.steps.find(([, one]) => typeof one === "object" && "recording" in one)?.[0] ?? 1e3;
      for (let s = 0; at + s < Math.min(stop, this.chain.length); s++) steps.push([at + s, { recording: s }]);
    }
    return steps.sort(([a], [b]) => a - b);
  }

  private act(act: Act) {
    for (const show of this.shows) {
      if (typeof act === "string") show.show(bannerOf(act));
      else if ("end" in act) show.end();
      else if ("recording" in act) show.recording(act.recording);
      else if ("written" in act) show.written(act.written);
    }
  }

  /** The stage as it is after `t` seconds. */
  async seek(t: number) {
    if (this.live || t < this.t) await this.begin();
    while (this.next < this.steps.length && this.steps[this.next][0] <= t + 1e-6) {
      const [at, act] = this.steps[this.next++];
      this.now = at * 1000;
      this.act(act);
      this.shows.forEach((show) => show.draw());
      // The pictures are here already, but only after the script is through.
      await sleep(typeof act === "string" ? 30 : 0);
    }
    this.t = t;
    this.now = t * 1000;
    this.shows.forEach((show) => show.draw());
  }

  async playLive() {
    await this.begin(true);
    for (const [at, act] of this.steps) setTimeout(() => this.live && this.act(act), at * 1000);
  }
}

const player = new Player();

/** For the console, and for a script that films it. */
const lab = {
  names,
  chains: Object.keys(CHAINS),
  /** Every banner the core can send, without the variants. */
  events,
  options,
  async load(name: string | Chain, set: Partial<Options> = {}) {
    Object.assign(options, set);
    player.chain = typeof name === "string" ? chainOf(name) : name;
    await Promise.all(["450", "600", "700"].map((weight) => document.fonts.load(`${weight} 17px Inter`).catch(() => [])));
    await player.begin();
    return player.chain.length;
  },
  seek: (t: number) => player.seek(t),
  live: () => player.playLive(),
};
Object.assign(window, { lab });

function panel() {
  const root = document.getElementById("panel")!;
  let playing = 0;
  let speed = 1;
  const slider = document.createElement("input");
  slider.type = "range";
  slider.step = String(1 / 60);
  const clock = document.createElement("span");
  const steps = document.createElement("span");

  const to = async (t: number) => {
    slider.value = String(t);
    clock.textContent = ` ${t.toFixed(2)} s`;
    await player.seek(t);
  };
  const play = async (from = 0) => {
    const run = ++playing;
    let [last, t] = [performance.now(), from];
    while (run === playing) {
      await to(t);
      await new Promise(requestAnimationFrame);
      const now = performance.now();
      t += ((now - last) / 1000) * speed;
      last = now;
      if (t > player.chain.length) t = 0;
    }
  };
  /** The times of the chain, to be changed. */
  const edit = () => {
    steps.replaceChildren();
    player.chain.steps.forEach((step) => {
      const label = document.createElement("label");
      const input = document.createElement("input");
      input.type = "number";
      input.step = "0.05";
      input.value = String(step[0]);
      input.onchange = () => {
        step[0] = Number(input.value);
        void play();
      };
      label.append(typeof step[1] === "string" ? step[1] : JSON.stringify(step[1]), " ", input);
      steps.append(label);
    });
  };
  const load = async (name: string) => {
    playing++;
    await lab.load(name);
    slider.max = String(player.chain.length);
    edit();
    void play();
  };
  const button = (text: string, run: () => void, parent: Element = root) => {
    const made = document.createElement("button");
    made.textContent = text;
    made.onclick = run;
    parent.append(made);
    return made;
  };
  const row = () => root.appendChild(document.createElement("div"));
  let current = "clipSlow";
  const pick = (name: string) => () => void load((current = name));

  const chains = row();
  for (const [name, { label }] of Object.entries(CHAINS)) button(label, pick(name), chains);
  const singles = row();
  for (const name of names) button(name, pick(name), singles);
  row().append(steps);

  const set = row();
  const again = () => void load(current);
  const choice = <K extends keyof Options>(key: K, values: [string, Options[K]][]) => {
    const select = document.createElement("select");
    values.forEach(([text]) => select.add(new Option(text)));
    select.onchange = () => {
      options[key] = values[select.selectedIndex][1];
      again();
    };
    set.append(select);
  };
  choice("corner", (["bottomRight", "bottomLeft", "topRight", "topLeft"] as const).map((one) => [one, one]));
  choice("duration", [3500, 2000, 5000, 8000].map((ms) => [`${ms / 1000} s`, ms]));
  choice("accent", [["violet", ""], ["green", "#22c55e"], ["red", "#ef4444"], ["amber", "#f59e0b"], ["cyan", "#22d3ee"], ["white", "#e5e7eb"]]);
  choice("picture", [["picture", true], ["no picture", false]]);
  choice("long", [["normal names", false], ["long names", true]]);
  choice("recBadge", [["REC badge", true], ["no REC badge", false]]);

  const time = row();
  button("▶", () => void play(Number(slider.value)), time);
  button("❚❚", () => void playing++, time);
  for (const value of [1, 0.5, 0.25, 0.1]) button(`${value}×`, () => (speed = value), time);
  button("live", () => {
    playing++;
    void player.playLive();
  }, time);
  slider.oninput = () => {
    playing++;
    void to(Number(slider.value));
  };
  time.append(slider, clock);
  void load(current);
}

if (ask.has("film")) document.documentElement.classList.add("film");
else panel();
