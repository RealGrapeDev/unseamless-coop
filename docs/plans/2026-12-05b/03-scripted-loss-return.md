# 03 - After the Grafted Scion's scripted loss, the dead guest is back about 5 s after the host's cutscene

Date: 2026-12-05. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: as in 01 (H = host, G = the guest's full log). The guest's clock reads about 5.6-5.8 s ahead of the host's
(host-to-guest pairs give at most 5.87 s minus latency, guest-to-host pairs at least 5.59 s plus latency).

Sources: the P1 judge (two investigators, one judge; the judge re-read both logs and `boss_rules.rs`,
`follow_host.rs`, `respawn_target.rs`), plan 01 of 2026-12-05 (built as build 20).

## Goal

- After the Scion's scripted loss, a guest who died in that fight stands next to the host about 5 s after the
  host's cutscene ends (its own copy of the cutscene must end first, and its respawn load takes about 3.8 s; there
  is no revive in place). Build 20: 19.45 s.
- A real boss phase change still keeps a dead player spectating (the 15 s cushion stays for every other boss).
- A quiet release never fires in the gap between two chained cutscenes.
- Off means exactly build 20.

## What is true today

What happened in build 20 (live)
- Host: fight on at 04:37:59.82 (H:8814-8815), cutscene 10010000 (H:9084). From 04:38:52.100 the host's bar slot 0
  read "its boss is in another area" (the Scion found in block 0xa010000, the host in 0x12000000; H:9284). No bar
  counted after that.
- The scripted loss chains two cutscenes: 10010000, then 60430000 sent by event 18000020 (H:9479). The host's gap
  between them was about 40 ms (0x0 at 53.969, 0x491 at 54.009; H:9323/9483); `next_fight`'s `_ => prev` arm
  bridged it. The cutscene clause refreshed the fight mark until cutscene 2 ended at 04:39:48.880 (H:10016).
- `fight_on()` then held for `FIGHT_RECENT` (15 s): "fight off (no boss bar of this area for 15 s)" at
  04:40:03.842 (H:10331), 14.96 s after the cutscene end.
- Guest: died at 0 HP G 04:38:26.70, held and spectating (G:8337/8374/8404); its body carried to 0x12000000 at
  G 57.90 (G:8678); spots said fight true (G:8683); the map change was refused in the fight (G:8684). Its cutscene 2
  ended at G 04:39:55.17 (G:9638). Held lines from G 55.7: "cutscene playing no", "that player in a fight yes".
- The guest got fight false at G 04:40:10.124 (G:9779) and released in the same millisecond by the trip path
  (G:9780-9781); its load ended at G 04:40:13.917 (G:10253). The host logged "partner finished its load L2" at
  04:40:08.325 (H:10433).
- The host stood still from 04:38:51.42 to 04:39:57.4 (its presence position did not change).

So the 19.45 s were: 14.96 s of the 15 s tail, about 0.5-0.7 s waiting for the next once-a-second place message,
3.79 s of the guest's own respawn load.

The hidden second hazard (live)
- On the guest, cutscene 1 ended (0x0) at G 04:39:01.500 (G:8743) and cutscene 2 reached 0x1 at G 01.572
  (G:9037): about 70 ms with `playing()` false. Both release paths test only this frame's `!playing` (the trip path
  in `early_frame`, `quiet_move_release`). If the fight mark had dropped early, the map path would have had every
  other condition true at that moment and the guest would have reloaded inside the gap, losing cutscene 2.

The code (static)
- `boss_rules::next_fight` refreshes `FIGHT_ON` while a bar counts or a cutscene plays with a fresh mark; `fight_on()`
  is used only for what the host tells the others (its place, `respawn_target.rs` line 119; its `KIND_MOVED`,
  `follow_host.rs` line 303) and for the edge log. The host's own death hold uses `LAST_FIGHT` / `fight_recent`,
  which this spec does not change.
- The guest's trip release needs `!spot.fight` (`follow_host::arrived_with`); the map release needs
  `respawn_target::spot_in_block` (not in a fight) and `!in_fight`.
- `SCRIPTED_LOSS_BLOCKS = [0x0A01_0000]` already exists in `boss_rules.rs` (line 760).
- `log_fight_edge(bar, died, rule)` labels any drop to None as "this player died".

## Decisions

From the judge (investigator 2's narrow host rule plus a guest debounce, both under one switch)
- **Host:** the fight mark drops at once when this living player stands outside the area of a scripted loss's boss:
  the bar slot's boss map (the handle's high dword) is in `SCRIPTED_LOSS_BLOCKS` and its area byte differs from this
  player's. No character lookup is needed, so a boss that reads Missing or Later counts the same.
- The stale slot keeps that test true every frame until the next load, so the cutscene clause cannot re-arm the mark.
  A later real Scion fight in the Chapel is in the same area, so the rule never fires there.
- **Guest:** a quiet release (both paths) waits until this game's cutscene has been off for 1 s (`RELEASE_QUIET`).
  Every quiet release, also one after a host's warp or move, comes at most 1 s later; none can fire between chained
  cutscenes.
- **On any fight-off edge** the host sends its place on the next tick (clears `respawn_target`'s `LAST_SENT`). Saves
  up to 1 s on every boss; one small message per edge (owner decision default: include).

Rejected (judge): investigator 1's general rule ("Elsewhere and the boss found" ends the fight for every boss). It
carries an unresearched risk (a phase change across an area with the old boss still existing, field bosses at area
seams) and would miss the Scion if the boss read Missing. An unknown scripted loss falls back to today's 15-20 s,
the safe direction.

## Changes

Source files use CRLF and are not rustfmt-clean: match the surrounding style.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `ScriptedLossEndsFight` (index 118) at the END of `enum Live`, after 02's switch.
- `LIVE_NAMES`: `("scripted_loss_ends_fight", "a living player's boss fight ends at once when it stands outside the area of a scripted loss's boss (the Grafted Scion's move); a held death's quiet release waits until this game's cutscene has been off 1 s (boss_rules.rs)")`.
- `LIVE_ON` true. `LIVE_FILE_STAMP` -> `"[defaults 2026-12-05g]"`. `pub fn live_scripted_loss_ends_fight()`.

### `crates/unseamless-coop/src/boss_rules.rs`

Host side
- Pure `fn left_lost_fight(handle: u64, own: Option<u32>) -> bool`: true when the selector (low dword) is not
  `0xFFFFFFFF`, `map = (handle >> 32) as u32` is in `SCRIPTED_LOSS_BLOCKS`, `own` is `Some`, and
  `own >> 24 != map >> 24`.
- `boss_bar_here()` returns `(counts: bool, left: Option<(u32, u32)>)` (the first slot that left a lost fight, with
  its map and this player's block). Its slot lines are unchanged.
- `next_fight(prev, now, alive, bar, playing, left: bool)`, in this order:
  - `Some(false)` -> `None`;
  - `Some(true)` if `left && !bar` -> `None`;
  - `Some(true)` if `bar || (playing && fight_fresh(prev, now))` -> `Some(now)`;
  - otherwise `prev`.
- `frame()` passes `left.is_some() && live_fight_needs_boss_here() && live_scripted_loss_ends_fight()`.
- `log_fight_edge` takes a reason: `Died`, `NoBar`, `LeftLoss { map, own }`. The new text names the map.
- On a fight-off edge (switch on), `respawn_target::send_soon()` (below).
- `LAST_FIGHT` and `fight_recent` are unchanged.

Guest side
- `const RELEASE_QUIET: Duration = Duration::from_secs(1);`
- `static NO_CUTSCENE_SINCE: Mutex<Option<Instant>>`, set at the top of `frame()`: `None` while
  `cutscene_watch::playing()`, else `get_or_insert(now)`.
- Pure `fn cutscene_over(playing: bool, quiet_for: Option<Duration>, wait: bool) -> bool`:
  `!playing && (!wait || quiet_for.is_some_and(|d| d >= RELEASE_QUIET))`, with `wait = live_scripted_loss_ends_fight()`.
- The trip release in `early_frame`: `trip == Arrived && cutscene_over(..)` instead of `!playing`.
- `quiet_move_release(moved_long_enough, place_known, in_fight, rule, busy)` gets
  `busy = !cutscene_over(..)` in place of `playing` (its `rule &&` stays).
- The held line adds `cutscene off {s:.1} s` (or `cutscene playing`).
- Once per hold, when a release would have fired but for the debounce: the debounce line (below).

Probes (written whether the switch is on or off, capped)
- (a) In `boss_bar_here`, when a slot is Elsewhere with lookup Found while `FIGHT_ON` is fresh and a cutscene plays,
  and its map is NOT in `SCRIPTED_LOSS_BLOCKS`: once per fight, the "not a scripted loss" line. It shows whether any
  real phase change ever crosses an area.
- (b) In `respawn_target::tick`, the sent place's block, position and fight when the block or fight changes (at most
  50 lines a game), so the host's place during cutscenes is confirmed rather than inferred.

### `crates/unseamless-coop/src/respawn_target.rs`

- `pub fn send_soon()`: clears `LAST_SENT`, so the next tick sends (it still sends only while another player is
  dead, as today).
- The probe line (b).

### `crates/unseamless-coop/src/follow_host.rs`

- No code change; comments only. With fight 0 the host's `KIND_MOVED` at its cutscene end (+ `SETTLE` 1.5 s) takes
  the ordinary branch: a trip that has already arrived. A living guest left in the Chapel is warped after its own
  cutscene through `FOLLOW_QUIET` ("if it happens to the host, it happens to the guest"). A trip started after the
  guest already released by the map path is harmless: a new hold calls `trip_done()`, and a non-held player never
  reads `trip_state`.

### `docs/PORT-2.7.2.0.md`

- Item 103: the chained scripted-loss cutscenes (10010000 then 60430000 from event 18000020; the 40/70 ms gap), the
  rule, the debounce.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `scripted_loss_ends_fight` | 118 | on | behaviour | build 20 exactly: the 15 s tail after the cutscene, releases on the first frame with no cutscene, no early place send. The probe lines are still written. |

Stamp: `[defaults 2026-12-05g]`.

## Log lines

- `boss_rules: fight off (this player left the scripted loss's map {map:#x} for {own:#x})` (in the existing fight
  on/off cap of 200).
- `boss_rules: a quiet release waits for this game's cutscene to stay off 1 s` (once per hold).
- The held line: `... cutscene {playing | off {s:.1} s}`.
- `boss_rules: a boss bar's boss is in an area this player left (map {map:#x}, this player {own:#x}) — not a scripted loss, the 15 s tail applies` (once per fight, at most 20 a game).
- `respawn_target: sent this player's place: block {b:#x} pos ({x:.1}, {y:.1}, {z:.1}) fight {bool}` (on a change of block or fight, at most 50).

## Failure paths (what the player sees)

- The Scion's slot is empty at the move (the Chapel's script hid the bar): today's 15 s path (nothing worse).
- The host's own block is unknown at that moment: `left_lost_fight` is false; today's 15 s path.
- A scripted loss not in the list: today's 15-20 s.
- A cutscene chain with a gap over 1 s: the release could fire in it and the guest would miss the second cutscene.
  Only a 40-70 ms gap has been seen.
- An older host build: no early drop; the guest's debounce still applies (1 s later than build 20).

## Tests

`boss_rules::tests`
- `left_lost_fight`: the Scion handle `0x0A01_0000_1010_0001` with own `0x1200_0000` -> true; own `0x0A01_0000`,
  own `None`, an empty selector, a map outside the list -> false.
- `next_fight`: left, playing, fresh -> `None`; not left, playing, fresh -> `Some(now)` (a phase change); dead ->
  `None`.
- `cutscene_over`: 70 ms -> false; 1 s -> true; `wait = false` -> today's `!playing`.
- A replay of this run's instants: bar counts at t0; cutscene from t0+33.4; left from t0+52.3; a 40 ms gap; cutscene
  2 until t0+109. Switch on: `fight_on` false from t0+52.3 and stays false. Switch off: true until t0+124.
- Keep `follow_host::tests::a_trip_inside_a_fight_arrives_once_the_fight_is_over` unchanged.

`solo_rules::live_default_tests`: the switch at its name, after `guest_objacts`, on.

## One-run proof

Scene: the Chapel of Anticipation, the guest dies first to the Scion, the host lives through the scripted loss.
- Host: `fight off (this player left the scripted loss's map 0xa010000 for 0x12000000)` during cutscene 1;
  `partner finished its load` about 5-6 s after the host's cutscene 0x0.
- Guest: `respawn_target: another player's place: block 0x12000000 alive true fight false` during cutscene 1; no
  release in the gap between the cutscenes (the debounce line may appear there); a release about 1 s after its
  cutscene 2 reaches 0x0.
- Also: a living guest in the same fight is warped next to the host after its cutscene.

Prediction on build 20's timings: the guest's release about G 04:39:56.2, load done about host 04:39:54.2, about
5.3 s after the host's cutscene end and before the host first moved (04:39:57.4).

Disproven by: no fight-off line with the new reason (then the slot line says why), or a guest release inside the
cutscene gap.

## Not doing / still unknown

Not doing
- No general "the boss is elsewhere" rule (probe (a) gathers the evidence first).
- No revive in place (none exists).

Still unknown
- Whether any real boss phase change moves the players across an area while the phase-1 boss still exists (the
  Radagon to Elden Beast change is not checked).
- The longest gap between chained cutscenes (only this chain was seen).
- Whether the guest's body is always carried along by the synced cutscene (here yes, in test 3 no; the trip path
  covers both).
- Beating the Scion instead of losing was not seen.

## Implementation notes

Built 2026-12-05 (build 21), NOT run in a game. PORT item 103. Switch `scripted_loss_ends_fight` at index 118, the end
of `enum Live` (after 02's `guest_objacts`), `LIVE_FILE_STAMP` `[defaults 2026-12-05g]`, 119 entries. No new hook, no
new game call or game address (no new `*_PROLOGUE`). Files: `boss_rules.rs`, `respawn_target.rs`, `follow_host.rs`
(comment only), `solo_rules.rs`. The source before this spec: the scratchpad snapshot `impl/snap6-scion_return/`.

What was built, as specified
- `left_lost_fight(handle, own)`, `next_fight(.., left)` with the arm order of the spec, `FightOff { Died, NoBar,
  LeftLoss { map, own } }` for the edge line, `respawn_target::send_soon()` on every fight-off edge while the switch is
  on, `RELEASE_QUIET` 1 s, `NO_CUTSCENE_SINCE` set at the top of `frame()`, `cutscene_over(playing, quiet_for, wait)`
  for the trip release and as `busy` for `quiet_move_release` (its `rule &&` kept), the held line's `cutscene playing`
  / `cutscene off {s:.1} s`, the debounce line once per hold, probe (a) (once per fight, re-armed at each fight-on edge,
  at most 20 lines and a cap line) and probe (b) (at most 50 lines and a cap line). `LAST_FIGHT` / `fight_recent` are
  unchanged.

Deviations (the code's facts or a designed-out risk; the intent kept)
1. **The slot that left must be this fight's own boss (added).** The spec's rule keys on any slot whose map is in
   `SCRIPTED_LOSS_BLOCKS` while this player is in another area. The stale Scion slot stays until the next load (static,
   build 19 notes; build 20's host emptied it only at 04:41:04, H:13404), so a later fight with no load in between whose
   phase-change cutscene briefly shows no bar of this area would have had its mark dropped by the old slot. Now
   `FIGHT_BOSSES` keeps the handles of the slots that counted on the last frame any did, and `left_this_fight(handle,
   &bosses)` must also hold. In the Scion run the Scion's handle (0x0a01000010100001) counted from 04:37:59.82 to the
   host's block change at 04:38:52.1 (H:8814, H:9284), so the rule fires exactly as specified there.
2. **`boss_bar_here(playing)` returns a struct** `BarsHere { counts, counting: [u64; 3], left: Option<(handle, map,
   own)> }` instead of `(bool, Option<(u32, u32)>)`: the guard in 1 needs the handles. It takes this frame's `playing`
   for probe (a), which reads the fight mark as it stood before this frame's update.
3. **The left rule also needs `fight_needs_boss_here`** (as the spec's `frame()` line says): with that switch off the
   bar is the raw test and `left` is never passed.
4. **More pure functions than the spec names, each unit-tested:** `left_this_fight`, `off_reason`, `off_text`,
   `cutscene_off_since`, `cutscene_text`, `elsewhere_not_a_loss` (boss_rules), `sent_line_due` (respawn_target).
5. **The map path waits for the cutscene with this switch on, whatever `fight_needs_boss_here` says** (changed after
   review, see below). `quiet_move_release` keeps its `rule &&`, but `rule` is now `move_waits_for_cutscene(
   fight_needs_boss_here, scripted_loss_ends_fight)` = either switch on. With this switch off it is build 20's
   (`fight_needs_boss_here && playing`).
6. **Probe (b) keys on (block, fight)** of the place that is sent, so a dead game's "no place" message (block 0) is
   logged once too. A fight-off edge of a dead player also calls `send_soon` (any edge, as the spec says); the tick
   still sends only while another player asks or is dead.
7. **The held line's cutscene part reads `off`** with no time when the cutscene clock's lock could not be taken (never
   expected: only the game thread takes it).

Tests (all pass): `boss_rules::tests::a_scripted_loss_is_left_only_by_its_own_area`, `only_this_fights_own_boss_ends_it`,
`leaving_a_scripted_loss_ends_the_fight_but_a_phase_change_does_not`, `the_fight_off_line_names_its_reason`,
`a_quiet_release_waits_one_second_after_this_games_cutscene`, `the_cutscene_clock_starts_at_the_first_frame_without_one`,
`the_not_a_scripted_loss_probe_names_only_other_maps`, `the_scion_replay_ends_the_fight_when_the_host_leaves_the_chapel`
(10 ms frames: switch on, off from t0+52.3 s and stays off; switch off, on until t0+124 s),
`a_held_guest_never_releases_between_the_two_cutscenes` (a 70 ms gap: released 1 s after the second cutscene with the
switch on, in the gap with it off); `respawn_target::tests::a_sent_place_is_logged_when_its_block_or_fight_changes`,
`send_soon_makes_the_next_tick_due`; `solo_rules::live_default_tests::the_scripted_loss_switch_sits_at_its_own_name`.
The existing `a_fight_ends_15_s_after_its_cutscene_without_a_boss_here` passes `left = false` (unchanged meaning);
`follow_host::tests::a_trip_inside_a_fight_arrives_once_the_fight_is_over` is unchanged.

Gates on the final code: `cargo test --offline --workspace` ok; both clippy runs with `-D warnings` ok; `cargo build
--offline --release` ok; `node scripts/port/check-source.cjs` exit 0, `failures` empty; `git diff --stat --
Cargo.lock` empty. Line endings kept (CRLF; solo_rules.rs keeps its one lone CR).

For 04 (built next, also in `early_frame`): both quiet release checks stay ahead of the spectate step.

Review (2026-12-05b, one finding, fixed)
- **The map path's cutscene wait depended on `fight_needs_boss_here` (real, fixed).** The Changes section said
  `quiet_move_release` keeps its `rule &&` with `rule = fight_needs_boss_here`, while the Goal, the Decisions ("both
  paths"), the switch's description and PORT 103 say both quiet releases wait until this game's cutscene has been off
  1 s. As first built, with `scripted_loss_ends_fight` on and `fight_needs_boss_here` off the map path ignored the
  cutscene (it could fire while cutscene 1 played or in the 70 ms gap). Decision: the Goal wins ("A quiet release never
  fires in the gap between two chained cutscenes"). New pure `move_waits_for_cutscene(rule, wait) = rule || wait`,
  passed as `quiet_move_release`'s `rule` on both the release and the debounce-line test; `early_frame` reads the switch
  once (`wait`) for `cutscene_over` and this. Off still means build 20 exactly for this switch: with
  `scripted_loss_ends_fight` off, `cutscene_over` is `!playing` and the gate is `fight_needs_boss_here` alone. The wait
  can only delay a release (by the cutscene and 1 s); every normal release (`HOLD_MAX`, a defeat, a rest, the session)
  is checked first and is unchanged. Test `the_map_release_waits_for_the_cutscene_with_either_switch` (all four switch
  layouts: the 70 ms gap and a playing cutscene hold the map path with only the new switch on; both off releases while
  a cutscene plays, as build 20).
- Still needs the one-run proof above (the owner's next session); nothing here was run in a game.
