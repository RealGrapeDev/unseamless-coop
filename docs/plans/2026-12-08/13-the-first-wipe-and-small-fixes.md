# 13 - The first wipe is never missed, the grace repair stops, and three small fight fixes

Date: 2026-12-08 (plan). Game: ELDEN RING 2.7.2.0. Paths relative to the repo root. Nothing built or run. Evidence
labels as in 01. Logs and clock as in 01.

Source: sweep A (specs 04, 05, 09 and "Other findings"), sweep B (B9). No owner report names these; each makes a fight or
a load worse than it should be.

## Goal

- Every boss wipe is seen as a wipe, the first one too.
- No useless writes after every load (the grace-list repair that never takes).
- The fight lines say what happened (no false "held", no false "died again", no repeated "scripted loss").

## What is true today

A. Margit fight 1's wipe was missed (live; static)
- At the guest's held death (G 08:19:30) the guest sent no place message. The host logged "copy stale, place message
  none: unknown, not a wipe", so no death reset was sent and the guest's "wipe owed" was never confirmed. Fight 2's wipe
  worked (H 08:26:14, G 08:26:20).
- Static: `respawn_target::tick` sends this player's place only while the spectate HUD asked recently or the other
  player is dead; a held death of this player while the other lives (then dies) sends nothing until one of those holds.
- The host's own death at 08:26:08 with the guest alive produced no hold line (sweep A: needs a check).

B. The grace-list repair never takes (live; B9)
- "Missing" then "repair did not take" after nearly every load: host 26 times, guest 34 and 32. The grace is in the
  printed list and its entry reads usable 1, level 2 or 4; only the byte the test reads as "list level" is 0, so the
  test can never pass. Each time it writes the game's touch-request value for nothing. (2026-12-07c/05 noted it as a
  probe.)

C. Small fight defects (live)
- `boss_retarget` fix B fired 5 times on the field boss (08:05:15-08:05:27) while that boss was inactive and both players
  had left.
- "target peer copy (dead)" 106 times: bosses keep a dead guest copy as their target (07c's design concern 1, the
  peer-copy arm).
- revive_players' "died again 85 ms after the revive" WARN (08:05:28) was false: the copy then moved 45 m, fully
  visible.
- The host logged "died in a scripted loss" 8 times in a row.

## Decisions

1. **A held own death sends its place at once** and every 2 s while held (alive false, the fight flag, the block), so the
   other game always knows; the host's wipe test then has a fresh "dead" place.
2. **`grace_list_repair` (87) ships off** in the new stamp (a build 24 behaviour replaced: the probe line "missing" stays,
   no write). The test's level byte is recorded in PORT as wrong.
3. **`boss_retarget` fix B only for an active boss with a player in its fight** (no new switch; 163 still gates it).
4. **The peer-copy arm of fix A:** a boss targeting a dead, held guest copy while the host lives gets the same game clear
   and replan as for a dead host (no new switch; 163), if the existing research answer (R1b of 07c/04: the AI's search
   keeps a 0 HP PlayerIns) holds; else log only.
5. **Log fixes:** "died again" only with HP 0 or a death animation; "died in a scripted loss" once per death.
6. **The host's own unheld death with the guest alive** gets one line naming why no hold (the gate_start exit), so the
   next case is settled.

## Research before code (read-only, results go in PORT item 155)

1. `respawn_target::tick`'s early returns: sending while this player is dead and held has no side effect on the
   receiver's respawn choice (`choose()` already ignores a dead place). If it does: send the place with a "held" mark
   the receiver's `choose()` skips.
2. The byte the repair test reads (07c/05's probe): name the real list-level field, or confirm none is needed. If the
   real field is found and the repair can be proven to take, a later build can bring it back.
3. 07c/04's R1b answer as recorded in PORT item 129 (does the AI keep a 0 HP PlayerIns as a target?). If unknown: decision
   4 is log only.

## Changes

- `crates/unseamless-coop/src/respawn_target.rs` `tick`: decision 1 (this player dead in a fight, or held by
  `boss_rules::held()`, counts as a reason to send). `boss_rules.rs`: only the one-line reason of decision 6 at
  `gate_start`'s existing exits (spec 01 owns the rest of `gate_start`; this is a log line in its exit branch, merged in
  spec order).
- `crates/unseamless-coop/src/solo_rules.rs`: append `HeldDeathPlace` (208); `LIVE_ON` `true`; `grace_list_repair` (87)
  default `false`; stamp `"[defaults 2026-12-08l]"`.
- `crates/unseamless-coop/src/boss_watch.rs`: decisions 3 and 4; `crates/unseamless-core/src/boss_target.rs`: decision
  3's pure rule (the test below).
- `crates/unseamless-coop/src/revive_players.rs`, `boss_rules.rs` (the scripted-loss line): decision 5.
- `docs/PORT-2.7.2.0.md`: item 155; item 130 (07c/05) notes the repair's wrong byte.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `held_death_place` | 208 | on | behaviour | a held death sends no place until the spectate HUD asks (build 24) |
| `grace_list_repair` (existing) | 87 | **off** (was on) | behaviour | on = build 24's write after every load that never takes |

Stamp `[defaults 2026-12-08l]` (the last stamp of this batch).

## Log lines

- `respawn_target: sent this player's place: ... alive false (held)` on the first send of a held death.
- `boss_rules: own death not held - {why} (guest alive {y|n}, fight {y|n})`.
- `boss_watch: fix B skipped - boss {h} inactive|no player in its fight`; `boss_watch: boss {h} targets the dead guest
  copy {peer} - cleared and replanned|logged only`.

## Failure paths (what the player sees)

- None new. A missed wipe can still happen if the place message is lost; the next one is 2 s later.

## Tests

`respawn_target::tests::a_held_death_sends_its_place`; `unseamless_core::boss_target::tests::fix_b_needs_an_active_boss_with_a_player`;
`solo_rules::live_default_tests`: 208 on, 87 off, stamp `[defaults 2026-12-08l]`, end pinned at 208.

## Proof from normal play (no test sheet)

The next wipe where the guest died first: the guest's "alive false (held)" place, the host's wipe and death reset lines,
no stale bar. Every load: "missing" without "repair did not take".

## Still unknown

- Why the host's own death at 08:26:08 was not held (decision 6's line answers it).

## Implementation notes

Built 2026-12-08 in the parallel copy `re-output/par25/first_wipe_and_small_fixes` (built, NOT run in game; PORT item
155 has the research answers).

- Research 1: settled, no "held" mark needed (dead places feed only the everyone-down grace fallback and
  `traveller_down`). Research 2: +0x10 is what the game's level function returns; membership is the lookup finding the
  item, usability +0x11; build 24's +0x12 climbed with each repair (the write was not idle). Research 3: PORT 129's R1b
  is not settled, so decision 4 is log only (`PEER_CLEAR_BUILT` false); build 24's live lines show the boss kept a 0 HP
  guest copy as its target for 2-3 s, then moved on by itself, and the other ~100 "dead" target lines were a revived copy
  at HP 522 with its death flag set (relabelled `alive, death flag set`).
- Deviation (decision 1, "every 2 s"): the held place goes every second (`SEND_EVERY`), because the host's wipe test only
  takes a place up to 2 s old (`wipe::PLACE_FRESH`); 2 s plus the link's delay would let it lapse. The dead place carries
  this player's own block (build 24 sent block 0, which the wipe test reads as no place) and pos/rot 0.
- Deviation (numbering): in this copy `held_death_place` is index 185 (after `crit_every_enemy`) and the stamp is
  `[defaults 2026-12-08a]`; the merge gives 208 and `[defaults 2026-12-08l]` (the test pins by adjacency to
  `crit_every_enemy`).
- Decision 2: with the switch off the test still runs (once per grace per load) and the "missing" line now also names
  whether the lookup finds the grace and its three bytes; no touch request.
- Decision 3: "active" = the boss's handle is in one of this game's boss bar slots now (the live case's bar was empty in
  the fight's 15 s tail while the reset boss stood at status 4, anim 2300, so entry status alone would not gate it);
  "a player in its fight" = this player alive with boss_rules' own fight on, or another player alive in it.
- Decision 6: the line is written at every own-death exit of `gate_start` (not only the host's), says "guest alive" on
  the host and "host alive" on a guest, and adds the first step's delay after 0 HP. The 08:26:08 case was a first step
  6.0 s after 0 HP (the guest dead by then): no hold was due.
- Decision 5: a death animation is the 18000-18999 group (the dead copies froze at 18002 / 18032 in the logs); a latch
  set again on a living copy writes one info line instead of the warning.

Review fixes (2026-12-08, same copy; built, NOT run in game; PORT item 155 "Review fixes"):

- Fixed: the held-death edge never fell back inside a session (only the first held or fight death of a session sent at
  once and wrote its line). Now a stage (0 none, 1 dead in a boss fight, 2 held) is stepped every tick; each rise sends
  at once and writes its line, so a held fight death writes "(dead in a boss fight)" at 0 HP and "(held)" when the hold
  begins (2.7-6 s later). Test `respawn_target::tests::every_held_death_of_a_session_rises`.
- Fixed: with 3+ players the hold and wipe tests read the newest place of any sender; a held player's dead place every
  second could hide a living third player and turn a death into a wipe. `fresh_place_alive` now folds every sender
  (any alive wins); two players read as before. The guest's stale-bar guard (`host_fighting`) and decision 4's
  `other_held` use `any_place` the same way. Test `respawn_target::tests::a_living_sender_outweighs_a_held_ones_dead_place`.
- Fixed: a held death released normally wrote a false "own death not held - the last hold's release still runs" line on
  the game's next first-step call. The hold marks its sequence. Test
  `boss_rules::tests::a_held_death_released_normally_is_not_named_unheld`.
- Fixed: decision 2's line with the repair off no longer says the grace "was missing" from the list (it printed "in this
  game's list: yes" next to it); it reads `read lit with its +0x10 byte at 0 (the old "missing" test ...)`.
- Left open (needs a live run): decision 4's clear and replan (R1b of PORT item 129 not settled; log only).

## Build 25 merge

- Build 25 merge (2026-12-08): final switch 208 `held_death_place` (one above the plan's first table), the table's last;
  `grace_list_repair` (87) off; stamp `[defaults 2026-12-08l]`, the batch's final stamp, PORT item 155.
  `held_death_place_ends_the_table` pins 208, 209 entries and the stamp. No combination failure.
