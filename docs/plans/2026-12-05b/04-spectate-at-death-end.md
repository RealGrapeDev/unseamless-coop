# 04 - A held death spectates the living player when the death animation ends, not 4 s later

Date: 2026-12-05. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: as in 01 (H = host, G = the guest's full log).

Sources: the P2 judge (two investigators, one judge; the judge re-read the logs, `boss_rules.rs`, and the
investigators' read-only dumps of the game's death code in the scratchpad).

Build together with 03: both edit `boss_rules::early_frame`. Build 03 first, then this; the release checks stay
ahead of the spectate step, as today.

## Goal

- When the game itself ends the death animation (its YOU DIED moment, which the mod holds back in a session), the
  dead player's camera cuts to the living player in the same frame or the next. No extra wait.
- The log measures 0 HP -> the game's death mark -> spectate, and the camera's type, so any pause still seen can be
  told apart: ours or the game's.
- Off means build 20's 4 s.

## What is true today

What happened in build 20 (live, guest clock)
- 04:38:26.705: 0 HP ("fight off (this player died)", G:8337); death debuffs at 27.193 (G:8340); from 27.26 the
  body's position is frozen.
- 04:38:30.539: the game's death mark and the mod's hold (G:8374), 3.83 s after 0 HP. Emevd flags 10012802 and
  10012811 at 30.573 (G:8376-8377). The host logged the same two flags and an update-type 4 -> 2 at the aligned
  moment (H:9030-9036): both games reacted to the guest's death mark, not to its 0 HP.
- 04:38:34.540: "spectating the partner (after the death animation)" (G:8404), exactly 4.001 s after the hold. The
  HUD had the host's gauges and items from its message in the same millisecond (G:8406-8408); objact_watch
  confirmed the override on the partner (G:8414).
- Across five held deaths: hold -> spectate always 4.00-4.02 s; 0 HP -> hold varies from 2.85 to 5.99 s. Ours is a
  timer; the game's part follows the animation.
- Not a message wait, not the game's fade (it is in the chain the mod skips), not `features/spectate.rs` (off).

The code (static)
- `SPECTATE_AFTER` = 4 s (`boss_rules.rs` line 98), checked in `early_frame` (line 982) against `Early.since`, which
  `gate_start` sets (around line 840).
- `gate_start` runs when the game calls the death sequence's first step `0x14059FB20`. The module notes (lines
  40-48) say why that moment is already the end of the death animation.
- `spectate_early` writes the camera override and `reset_camera(true)` in one frame; it writes only on a target
  change and retries every frame while no partner is found. The late hold's `spectate()` (line 610) has no timer.
- `spectating()` reads `Early.cam_target`, so the HUD, spectate_items and door_watch follow it.
- `spectate_hud` asks for the partner's data every 1 s from `player_alive() == Some(false)` (0 HP), so its data is
  fresh before any death mark (the earliest mark seen was 2.85 s after 0 HP).

The game (static, read-only)
- `0x1403F4740` is a pure bit test (ChrIns+0x58, then +0xC8, then the dword at +0x24, bit 0); no timer. The
  watcher's poll `0x1405AC380` calls it and then fires `0x140595510`.
- The bit is set only in `0x1403FCE20` (called by `0x1403EDA70`). `0x1403EDA70` is reached from the anim-event
  handler (`0x140428E70` -> `0x1403EDB60`), from the kill-volume code (`0x14042BB50`), and from the HP-0 handler
  `0x1403F8550` only under a per-character flag or a virtual check. So for an ordinary death the mark comes from an
  animation event: the animation's own end. For falls and kill volumes it comes at about 0 HP.
- The ChrCam switch at `0x1403B1549` enters camera type 7 when ChrIns+0x1C8 bit 2 is set (checked by
  `0x1403F3A50`): the fall-death camera request.

## Decisions

From the judge
- Spectate at `gate_start`'s moment: a pure helper `spectate_due(held_for, at_end) = at_end || held_for >=
  SPECTATE_AFTER_OLD`, with `at_end` = the switch.
- The camera is NOT written inside `gate_start` (it runs inside the game's event poll); the write stays in the
  per-frame tick. That costs at most one frame.
- Not adopted (judge): investigator 2's bounded 1 s re-reset of camera type 7. If the fall request bit persists it
  only ping-pongs and gives up; build 20's 4 s timer has the same exposure, so a probe comes first.
- Falls and kill-volume deaths cut at once (owner decision default: as vanilla's banner does).

## Changes

Source files use CRLF and are not rustfmt-clean: match the surrounding style.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `SpectateAtDeathEnd` (index 119) at the END of `enum Live`, after 03's switch.
- `LIVE_NAMES`: `("spectate_at_death_end", "a held death spectates the living player as soon as the game ends the death animation (its first death step), not 4 s later (boss_rules.rs)")`.
- `LIVE_ON` true. `LIVE_FILE_STAMP` -> `"[defaults 2026-12-05h]"`. `pub fn live_spectate_at_death_end()`.

### `crates/unseamless-coop/src/boss_rules.rs`

- Rename `SPECTATE_AFTER` to `SPECTATE_AFTER_OLD` (4 s, used only with the switch off).
- `fn spectate_due(held_for: Duration, at_end: bool) -> bool { at_end || held_for >= SPECTATE_AFTER_OLD }`.
- `early_frame`: `if spectate_due(early.since.elapsed(), crate::solo_rules::live_spectate_at_death_end()) {
  spectate_early(early, partner); }`, still after every release check.
- `static DEAD_AT: Mutex<Option<Instant>>`: set in `frame()` on this player's alive -> dead edge (`player_alive()`
  becomes `Some(false)`), cleared on `Some(true)`.
- `gate_start`'s hold line adds `the game marked the death done {s:.2} s after 0 HP` (or `0 HP time unknown`).
- `spectate_early`'s line becomes `spectating the partner ({a:.2} s after 0 HP, {b} ms after the game's death mark,
  camera type {t})`.
- Camera probe (written whether the switch is on or off): for 2 s after spectating begins, once per hold, the first
  frame where ChrCam (`WorldChrMan+0x1ECF0`) +0x7C reads 7 while the override is set: the dead player's ChrIns+0x1C8
  bit 2, the override value, the time since the spectate start. If it never reads 7, one line saying so. At most 20
  lines a game.
- Module notes at lines 47-48 updated.

### `docs/TEST-1-FIX-PLAN.md`

- Line 163 ("spectating starts 4 s after the death"): updated to the new moment, with the switch name.

### `docs/PORT-2.7.2.0.md`

- Item 104: the death mark (`0x1403F4740`, `0x1403FCE20` / `0x1403EDA70` and its three callers), the watcher's
  poll, the ChrCam type 7 switch and its request bit.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `spectate_at_death_end` | 119 | on | behaviour | spectating starts 4 s after the game's death mark, as in build 20. The timing and camera lines are still written. |

Stamp: `[defaults 2026-12-05h]`.

## Log lines

- `boss_rules: died with another player alive — holding the death sequence (no YOU DIED){ in a boss fight} — the game marked the death done {s:.2} s after 0 HP`
- `boss_rules: spectating the partner ({a:.2} s after 0 HP, {b} ms after the game's death mark, camera type {t})`
- `boss_rules: the camera went to type 7 {ms} ms after spectating began (fall camera request {0|1}, override {ptr:#x})` or `boss_rules: the camera stayed out of type 7 for 2 s after spectating began` (once per hold, at most 20).

## Failure paths (what the player sees)

- No partner found at the mark: `spectate_early` retries every frame, as today.
- A fall death: the cut comes at once, at about 0 HP (the mark comes then). If the fall camera (type 7) takes over
  after our reset, the camera line shows it; build 20 had the same exposure 4 s later.
- A pause still seen after the fix: the game's own part (the body coming to rest -> the mark). The timing line
  measures it; going earlier needs new research on the death animation's end.

## Tests

`boss_rules::tests`
- `spectating_starts_at_the_games_death_mark`: `(0 s, true)` -> true; `(3.9 s, false)` -> false; `(4 s, false)` ->
  true.

`solo_rules::live_default_tests`: the switch at its name, after `scripted_loss_ends_fight`, on.

## One-run proof

Scene: one guest death and, if it happens, one host death in a boss fight with the other player alive.
- The dead player sees no YOU DIED; the camera cuts to the living player where YOU DIED would have shown, with no
  extra wait.
- The log: the hold line with `marked the death done X s after 0 HP`, then `spectating the partner (X s after 0 HP,
  a frame or two after the game's death mark, ...)`.
- The camera line for each death (type 7 or not).

Disproven by: the spectate line more than a few frames (100 ms) after the mark with the switch on.

## Not doing / still unknown

Not doing
- No new signal earlier than the game's mark (the ragdoll state or the animation's end): unresearched.
- No change to releases, the quiet move, the late hold, the camera guard, the rune rules or the HUD.

Still unknown
- When the owner sees the animation end: the body stopped moving about 0.5 s after 0 HP, but the game's mark came
  3.3 s later. If the owner still sees a wait, that is the game's part.
- Whether a fall death's camera request bit stays set and puts the camera back into type 7 after the reset.
- The names of the anim-event ids that mark the death (12 and 47 are inferred).
- Host deaths: none was held in this run; the same code applies.

## Implementation notes

Built 2026-12-05 (build 21), NOT run in a game; reviewed and fixed (see "Review findings" below). PORT item 104. Switch `spectate_at_death_end` at
index 119, the end of `enum Live` (after 03's `scripted_loss_ends_fight`), its `LIVE_ON` entry appended at the end of
that array, `LIVE_FILE_STAMP` `[defaults 2026-12-05h]`, 120 entries. No new hook, no new game call (no new
`*_PROLOGUE`); new game reads only: ChrCam+0x7C (the camera reset already wrote it) and this player's ChrIns+0x1C8.
Files: `boss_rules.rs`, `solo_rules.rs`, `docs/TEST-1-FIX-PLAN.md`, `docs/PORT-2.7.2.0.md`, this folder's README
(status). The source before this spec: the scratchpad snapshot `impl/snap6-spectate_delay/`.

What was built, as specified
- `SPECTATE_AFTER` renamed `SPECTATE_AFTER_OLD` (4 s); `spectate_due(held_for, at_end)`; `early_frame` calls
  `spectate_early` when it is due, after every release check (03's quiet releases included), as before.
- `DEAD_AT` set in `frame()` on the alive -> dead edge and cleared on `Some(true)`; the hold line's `— the game marked
  the death done {s:.2} s after 0 HP` / `— 0 HP time unknown`; the spectate line `spectating the partner ({a:.2} s after
  0 HP, {b} ms after the game's death mark, camera type {t})`; the camera probe and its two lines (once per hold, at
  most 20 a game, then one cap line via `door_watch::take_line`), written with the switch on or off.
- The module notes (the "Spectating starts" sentence and a new 2026-12-05b block with the static facts) and
  `docs/TEST-1-FIX-PLAN.md`'s "spectating starts 4 s after the death" line.

Details and small deviations (the intent kept)
1. **`LIVE_ON`'s new entry goes at the END of the array.** Six switches start off, so an entry anywhere else shifts
   their defaults (`only_the_switches_that_say_they_start_off_are_off` caught a first placement at the top).
2. **More pure functions than the spec names, each unit-tested:** `dead_at_step` (the 0 HP stamp: set on the first
   dead frame, kept while dead and through a load where no player is active, cleared when alive), `mark_text`,
   `spectate_text`, `cam_probe_step` (with `enum CamProbe { Watch, Seen, Never }`).
3. **Unknown parts say so.** The spectate line reads `0 HP time unknown` without a stamp and `camera type unknown`
   when ChrCam is not readable.
4. **The camera type in the spectate line is read just before `reset_camera(true)`**, so it says which camera the
   game was in at the cut (7 = the death camera, which the reset leaves).
5. **`gate_start` reads `DEAD_AT` with `try_lock`** (it runs inside the game's event poll; a busy lock reads as
   unknown and never waits). `frame()` and the poll run on the game thread one after the other, so it is never busy in
   practice.
6. **The probe reads the override from `WorldChrManDbg`** (the value the game holds, not the module's last write), and
   counts a type 7 read at exactly 2 s as seen. Its ChrCam and ChrIns reads check their links through `CAM_KNOWN`
   (`door_watch::Known<3>`, once per load and pointer; review fix 2 below; a null WorldChrMan is refused before any
   question); the probe runs at most about 2 s per hold.
   Seen while building, left alone (not this spec's): the older `reset_camera` reads `[WorldChrMan]+0x1ECF0` without
   a null check on WorldChrMan (a null one would read address 0x1ECF0); it runs only while a death is held or just
   released, when WorldChrMan exists.
7. **A stamp can be missing for a fall or kill-volume death:** the mark comes at about 0 HP there, so the game's poll
   may call the first step before the next `frame()` sees 0 HP; the hold line then says `0 HP time unknown`.

Static facts re-checked for this build (read-only, `scripts/port/peek.cjs` and a call-site scan in the scratchpad):
`0x1403F4740` is the bit test described; `0x1403F3A50` reads ChrIns+0x1C8 bit 2 and is called at `0x1403B14DA` (on
the character passed to that camera code), with the type switch at `0x1403B1549` reading ChrCam+0x7C. The mark's
setters and callers (`0x1403FCE20`, `0x1403EDA70` and its three callers) are the judge's, not re-traced.

Review findings (three reviewers' lenses; checked against the code, 2026-12-05)
1. **Fixed: a release inside the probe's 2 s left the death without a camera line** (spec lens, real). Every release
   path of `early_frame` (the normal ones, the trip's quiet one, the map's quiet one) takes the `Early` and returns
   before `cam_probe`, and the probe's state lived only in that `Early`. With the switch on, spectating begins one frame
   after the mark, so a boss kill, a grace rest or an arrived trip in the next 2 s left no line. `release_early` now
   writes the probe's closing line when it has not written one: `the camera stayed out of type 7 for {ms} ms after
   spectating began (the hold was released first)`, or `no camera probe for this death (the hold was released before
   spectating began)` (switch off and released within 4 s, or no partner found), through the same `CAM_PROBE_LOGS`
   cap. The frame of the release itself is not probed (the last probed frame is the one before). Pure helper
   `cam_probe_release_text`; test `a_release_inside_the_probe_still_writes_the_camera_line`.
2. **Fixed: the camera reads asked the OS on the cut frame and again as the 1 s answers ran out** (safety and regress
   lenses, one fix; real). `cam_type` and `fall_cam_request` checked memory with `door_watch::readable`, whose answers
   last 1 s (`REGION_TTL`); nothing else keeps the ChrCam region fresh, so the cut frame could ask twice (6-17 ms each,
   by door_watch's note) and the probe again at about 1 s and 2 s. Now the three links (WorldChrMan's ChrCam field,
   ChrCam's type, this player's ChrIns+0x1C8) go through `static CAM_KNOWN: Mutex<door_watch::Known<3>>` keyed by
   `world_load::seq()` (taken with `try_lock`: busy = unknown), as `cutscene_watch` and `objact_watch` do: one OS
   question per link a load. The first questions are asked on this player's 0 HP frame in a session (`frame()` on
   `DEAD_AT`'s set edge, `cam_warm_due`), 2.85-5.99 s before an ordinary death's mark, so neither the cut nor the probe
   asks the OS. A fall or kill-volume death whose mark comes before the next `frame()` asks on the cut frame as before
   (once per load). Pure helper `cam_type_known` (the reads with injected peeks and OS question); test
   `the_camera_reads_ask_the_os_once_per_load` (125 frames in one load: 2 questions; a new load or a moved ChrCam asks
   again; a refused link reads `None`). The alternative (read ChrCam+0x7C with `reset_camera`'s guard only) was not
   taken: the probe runs on frames where `reset_camera` does not.
3. **Rejected in part: "the switch's off setting is not build 20"** (regress lens). The probe and the timing lines run
   whatever the switch says on purpose: this spec's switch table says off means build 20's 4 s and "the timing and
   camera lines are still written", so the off state keeps them as evidence. The cost part of that finding is real and
   is fix 2 (off and on now share one OS question per link a load, asked at 0 HP).

Left open (needs a live run, SEAMLESS-TEST-7): whether the cut lands one frame after the mark, whether the camera
goes back into type 7 after it (the probe's lines), host deaths, and the door_watch "memory checks" line around a held
death (it should not grow by more than about 3 per load).

Implementer's open static item, done in the review (read-only: a direct call/jump scan with `scripts/port/pe.cjs` and
dumpbin ranges, both in the scratchpad `review04/`; no listing kept in the repo)
- `0x1403FCE20` sets the mark (the dword bit) unconditionally. It has FOUR direct callers, not one: `0x1403EDA70`, its
  twin `0x1403EDB60` (both return at once when the mark is already set), `0x1403EE830` (tail-jumped from
  `0x1405EEC10`), and a site at `0x1403F536C` in a split function (chunks from `0x1403F5279`; not named).
- `0x1403EDA70` has FOUR callers: the judge's three (`0x1403F8550` at `0x1403F85D3`, the anim-event handler
  `0x140428E70` at `0x140428F7B`, the kill-volume code `0x14042BB50` at `0x14042BCAE`) and `0x1403E93C0` (no direct
  call or jump: reached through a table). The anim-event handler also tail-jumps to `0x1403EDB60` (`0x140428F41`).
- The watcher poll `0x1405AC380` calls the bit test `0x1403F4740` at `0x1405AC466` and `0x140595510` at `0x1405AC533`:
  confirmed.
- What changes: "the mark is the death animation's end" holds for the anim-event path but is not the only way the mark
  is set. The code does not depend on which path set it (it spectates at the hold); the hold line's `X s after 0 HP`
  shows it per death. The module notes and PORT item 104 now say so. Still unknown: which of the other setters run in
  an ordinary boss death (live: the timing lines; static: naming the split function and `0x1403E93C0`'s table).

Gates (final code, re-run after the review fixes: unseamless-coop lib 231 passed, the 542-test suite 1 ignored): `cargo
test --offline --workspace` ok; both clippy runs with `-D warnings` ok; `cargo build
--offline --release` ok; `check-source.cjs` exit 0, no failures; `git diff --stat -- Cargo.lock` empty.
