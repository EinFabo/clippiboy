# Stream Deck: a "Mark Moment" key (plugin 1.1)

Short design, agreed with the owner on 2026-12-05.

## Intent

1.1 brings markers: "Mark moment" sets a marker in the buffer, and the console cuts around it later. The Stream
Deck plugin should take part: one key that sets a marker and shows how many there are and how long ago the last
one was, so the player sees from the deck that it took. Holding the key saves a clip around the last marker at
once, without opening the console.

## Goals / non-goals

- Goal: tap = marker; hold = clip around the newest marker; the key shows count and time since the last one.
- Goal: the clip saved from the deck is the same clip the console would save around that marker (same range,
  filing, game, sound, banner).
- Non-goal: picking an older marker from the deck, moving start/end, dials (Stream Deck +).
- Anti-goal: a key that looks dead or lies with ClippiBoy 1.0.x installed — it says "update" instead.

## Approaches

- **Chosen: two new routes on the control port plus marker fields in the status.** The plugin already polls
  `GET /v1/status` every second; the key draws from it and presses through the same client.
- Rejected: the plugin presses the hotkey `Ctrl+Shift+F`. No count, no time, no hold-to-save, and "Mark
  moment" is deliberately unbound after an update.
- Rejected: the full marker list over the port. The key can show two values; the list is data for nothing.

## App (ClippiBoy 1.1, `src-tauri/src/control.rs`)

- `GET /v1/status` gains `markers` (how many stand in the buffer, pruned as the console sees them) and
  `lastMarkerSeconds` (seconds since the newest, `null` without one).
- `POST /v1/marker` → the same as the hotkey (`mark_moment_and_notify`: small banner, no sound). Answers
  `{ ok, number }`, or 409 with the reason (buffer not running).
- `POST /v1/marker/clip` → saves the range around the newest marker: 15 s before to 5 s after
  (`markers::BEFORE_100NS`/`AFTER_100NS`), clamped to the buffer, through `save_cut_and_notify(Cut::Range)`.
  Answers like `/v1/clip`. No marker → 409 "No marker in the buffer". The marker stays afterwards; the console
  can still use it.
- If the newest marker is younger than 5 s, the after-part is not in the buffer yet: the route waits until it is
  (at most 5 s), then saves. The plugin treats a long answer as "still working", as for a recording stop.
- Pure function, tested: newest marker → range and how long to wait first.

## Plugin (`streamdeck/`, version 1.1.0.0)

- New action "Mark Moment" (`com.einfabo.clippiboy.marker`), keypad only, with a violet key picture and a white
  action-list icon like the other four.
- Title along the bottom: `3 · 42s` or `3 · 1:42` (count · since the last); empty while the buffer runs with no markers;
  `off` with the buffer off; `—` without ClippiBoy; `update` when the status has no `markers` field (1.0.x).
- Press: key down starts a 500 ms timer. Released before → marker (checkmark). Still down at 500 ms → the clip
  route fires at once (no need to let go), the title shows `…` until the answer, then checkmark or alert.
  Released after the hold → nothing more.
- Old ClippiBoy (route 404) → alert, the title already says `update`.
- Pure functions, tested: the title, and "short or long" from the press timing.

## Around it

- Root README, Stream Deck section: the fifth key in the table. Plugin README and `marketplace/` README: release
  notes for 1.1.0, description mentions markers (manifest `Description` and `description.txt`, 250–1500 chars).
- Submitting the update to Elgato is the owner's step, shortly before the 1.1 release (review takes 4–10
  working days); a 1.1 plugin on a 1.0.x app only shows `update` on the new key, the other four work as before.

## Left to the builder

The key picture's motif (a flag or a bookmark in the family of the existing pictures), wording of tooltips and
error messages, where the wait for the after-part lives (route or state), test names.
