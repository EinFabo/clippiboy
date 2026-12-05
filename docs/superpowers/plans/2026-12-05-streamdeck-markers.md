# Stream Deck "Mark Moment" Key Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A fifth Stream Deck key: tap sets a marker, holding saves the clip around the newest marker, the key shows count and time since the last.

**Architecture:** ClippiBoy's local control port (`src-tauri/src/control.rs`) gets two POST routes and two status fields, built on two pure functions in `markers.rs`. The plugin (`streamdeck/`) gets a new `SingletonAction` on the existing `ClippiBoyKey` base, drawing from the status it already polls.

**Tech Stack:** Rust (Tauri 2, serde_json), TypeScript (@elgato/streamdeck 2.1.2, node --test), Python/Pillow for key pictures.

**Spec:** `docs/superpowers/specs/2026-12-05-streamdeck-markers-design.md`

## Global Constraints

- Range around a marker: `markers::BEFORE_100NS` (15 s) before to `markers::AFTER_100NS` (5 s) after; never new constants.
- Hold threshold: 500 ms.
- Status fields: `markers` (number), `lastMarkerSeconds` (number or `null`), camelCase like the rest.
- Routes: `POST /v1/marker`, `POST /v1/marker/clip`; errors as 409 `{ ok: false, error }`.
- Plugin version `1.1.0.0` (manifest), `1.1.0` (package.json). Action UUID `com.einfabo.clippiboy.marker`, name "Mark Moment".
- All UI text, README and commits in English; no Co-Authored-By line.
- One Rust build at a time (memory is tight); never a Linux `cargo check` next to a Windows build.

## Review Focus

- Hold with the newest marker 1 s old: the clip must still include 5 s after it (the route waits ≈4 s), not a 1-s tail. → Task 1 test `newest_cut_waits_for_the_after_part`.
- Markers older than the buffer: neither counted on the key nor cut around. → Task 1 test `summary_skips_markers_before_the_buffer`.
- ClippiBoy 1.0.x (no `markers` field): the key says `update`, not empty. → Task 2 test `marker label says update on an old ClippiBoy`.
- A save already running when the hold fires: the route answers with the save's own error (debounce in `save_cut_and_notify`), the key alerts, nothing hangs. Covered by reusing `save_cut_and_notify`; check by hand.
- Releasing the key after a hold must not also set a marker. → Task 2 test on `pressKind` / hold flag.

---

### Task 1: App — marker routes and status fields

**Files:**
- Modify: `src-tauri/src/markers.rs` (two pure fns + tests in its `#[cfg(test)]` module)
- Modify: `src-tauri/src/state.rs` (a public accessor near `marker_timeline`, ~line 2293)
- Modify: `src-tauri/src/control.rs` (`handle` routes, `status` fields)
- Modify: `README.md` (Stream Deck table: fifth row "Mark Moment")

**Interfaces:**
- Produces (Rust, `markers.rs`):
  - `pub fn summary(markers: &[Marker], oldest_100ns: i64, now_100ns: i64) -> (usize, Option<u64>)` — count of markers at or after `oldest_100ns`, and whole seconds since the newest of them (`None` without one).
  - `pub struct NewestCut { pub from_100ns: i64, pub to_100ns: i64, pub wait_100ns: i64 }`
  - `pub fn newest_cut(markers: &[Marker], oldest_100ns: i64, newest_100ns: i64) -> Option<NewestCut>` — newest marker at or after `oldest_100ns`; `from = at - BEFORE`, `to = at + AFTER`; `wait = clamp(to - newest_100ns, 0, AFTER)`.
- Produces (HTTP): status `markers`, `lastMarkerSeconds`; `POST /v1/marker` → `{ ok: true, number }`; `POST /v1/marker/clip` → `{ ok: true, id, durationMs, game }` like `/v1/clip`; 409 `"No marker in the buffer"` when `newest_cut` is `None`, 409 with the reason from `mark_moment` / `save_cut_and_notify` otherwise.

- [ ] **Step 1: Write failing tests in `markers.rs`**
  - `summary_counts_and_ages_the_newest`: markers at 10 s and 40 s, oldest 0, now 52 s → `(2, Some(12))`.
  - `summary_skips_markers_before_the_buffer`: markers at 5 s and 40 s, oldest 20 s, now 50 s → `(1, Some(10))`; no markers → `(0, None)`.
  - `newest_cut_takes_the_newest_marker`: markers at 30 s and 100 s, newest 200 s → from 85 s, to 105 s, wait 0.
  - `newest_cut_waits_for_the_after_part`: marker at 100 s, newest 101 s → wait 4 s; marker at 100 s, newest 99 s (clock skew) → wait capped at 5 s.
  - `newest_cut_without_a_marker_in_the_buffer`: empty, or only markers before oldest → `None`.

- [ ] **Step 2: Run, expect FAIL** — `cargo test --manifest-path src-tauri/Cargo.toml markers::` (Windows build as in the release memory) → unresolved `summary`/`newest_cut`.

- [ ] **Step 3: Implement both fns in `markers.rs`.**

- [ ] **Step 4: Wire it up**
  - `state.rs`: `pub fn marker_summary(&self) -> (usize, Option<u64>)` from `marker_timeline()` (`(0, None)` when it is `None`), and `pub fn newest_marker_cut(&self) -> Option<NewestCut>` from the same timeline.
  - `control.rs` `status`: `"markers"`, `"lastMarkerSeconds"` from `marker_summary`.
  - `control.rs` `/v1/marker`: call `state.mark_moment()` path through `crate::mark_moment_and_notify`-equivalent that returns the number — change `mark_moment_and_notify` to return `Result<usize, String>` (hotkey caller ignores it).
  - `/v1/marker/clip`: `newest_marker_cut()`; sleep `wait_100ns` (this runs on the control connection's thread, as a recording stop does); then `save_cut_and_notify(app, Cut::Range { from_100ns, to_100ns })` — it clamps to the buffer itself. Answer shaped like `/v1/clip`.

- [ ] **Step 5: Run all Rust tests, expect PASS** — full `cargo test` for src-tauri; count ≥ previous (1194) + 5.

- [ ] **Step 6: README** — row `| **Mark Moment** | how many markers stand and how long ago the last was; a tap sets one, holding saves the clip around the newest |`, and "Four keys" → "Five keys".

- [ ] **Step 7: Commit** — `git commit -m "Stream Deck: the control port sets markers and saves the clip around the newest one ..."`

### Task 2: Plugin — the Mark Moment key

**Files:**
- Create: `streamdeck/src/actions/marker.ts`
- Modify: `streamdeck/src/client.ts` (`Status` type), `streamdeck/src/labels.ts` + `labels.test.ts`, `streamdeck/src/plugin.ts`
- Modify: `streamdeck/com.einfabo.clippiboy.sdPlugin/manifest.json` (action, Version, Description)
- Modify: `scripts/make-streamdeck-icons.py` (`draw_marker`, entries `actions/marker/key` 72 and `actions/marker/icon`), `streamdeck/tools/list-icons/marker.svg` + `tools/list-icons.py` entry; regenerate PNGs
- Modify: `streamdeck/package.json` version, `streamdeck/README.md`, `streamdeck/marketplace/README.md` (release notes 1.1.0), `streamdeck/marketplace/description.txt`

**Interfaces:**
- Consumes: Task 1's HTTP routes and status fields.
- Produces: `Status.markers?: number`, `Status.lastMarkerSeconds?: number | null` (optional: missing on 1.0.x); `export function markerLabel(status: Status | null): string` in `labels.ts`; `export const HOLD_MS = 500` in `marker.ts`.

- [ ] **Step 1: Failing tests in `labels.test.ts`**
  - `marker label shows count and age`: bufferActive, markers 3, lastMarkerSeconds 42 → `"3 · 42s"`; 102 → `"3 · 1:42"` (reuse `durationLabel`).
  - `marker label is empty without markers`: markers 0 → `""`.
  - `marker label says update on an old ClippiBoy`: status without `markers` → `"update"`.
  - `marker label off and missing`: bufferActive false → `"off"`; `null` → `"—"`; saving → `"…"`.

- [ ] **Step 2: Run, expect FAIL** — `cd streamdeck && npm test`.

- [ ] **Step 3: Implement `markerLabel`**; order: null → `—`, no `markers` field → `update`, saving → `…`, buffer off → `off`, 0 → `""`, else `${n} · ${durationLabel(age)}`.

- [ ] **Step 4: `MarkMoment` action in `marker.ts`** (`@action({ UUID: "com.einfabo.clippiboy.marker" })`, extends `ClippiBoyKey`): `onKeyDown` starts a `HOLD_MS` timer per key id; timer fires → mark key as held, `setTitle("…")`, `press(key, "/v1/marker/clip")`; `onKeyUp` → if the timer is still pending, clear it and `press(key, "/v1/marker")`; if held, only clear the flag. `onWillDisappear` clears the timer. `draw` → `setTitle(markerLabel(status))`. Register in `plugin.ts`. Add a test `release after a hold sets no marker` by extracting the decision into `export function onRelease(held: boolean): "marker" | "nothing"` if needed for node:test.

- [ ] **Step 5: Manifest + pictures** — action entry like "Save Clip" (Keypad, `imgs/actions/marker/icon`, state image `imgs/actions/marker/key`, TitleAlignment bottom, tooltip "Tap to mark a moment, hold to save the clip around the last mark. The key shows how many marks there are."). Version `1.1.0.0`; Description mentions marking moments. Glyph: a flag in the family of the other keys, violet; list icon white on transparent. Run `python3 scripts/make-streamdeck-icons.py` and `cd streamdeck && python3 tools/list-icons.py`.

- [ ] **Step 6: Build + tests + pack** — `npm test` PASS, `npm run build` clean, `npm run pack` writes `dist/com.einfabo.clippiboy.streamDeckPlugin`.

- [ ] **Step 7: Docs** — release notes 1.1.0 in `marketplace/README.md`, `description.txt` mentions markers (250–1500 chars, check with `wc -m`), plugin README lists the key.

- [ ] **Step 8: Commit** — `git commit -m "Stream Deck plugin 1.1.0: a Mark Moment key ..."`
