# 03 - The rider and horse in a wrong place after a join: probe only

Date: 2026-12-06. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: as in 01. Clock: the guest reads 13.0-13.4 s ahead.

Source: the remote-invisible judge's part (b) (medium confidence) and the probe lines the Torrent-flash judge asked
for (its cases 2 and 3 are this symptom). This spec adds log lines only; no behaviour changes. Spec 10 (Torrent
ready sooner) changes behaviour in the same file and relies on these lines.

Owner: "After the guest rejoined the host, they got on Torrent, and they went invisible with torrent. They appeared
to be spazzing out. When they got off torrent, the issue fixed. The issue was fixed for the host by the host
teleporting to the grace and reloading."

## Goal

- The next run names which field of a remote horse (or its rider) is wrong when the horse lands in a wrong place, so
  build 23 can fix it before the summon instead of after.
- The next run shows whether a first-join copy has the same problem (never tested: no mount happened before the
  first reloads in test 7).
- The Torrent-flash judge's open cases (a horse's block changing while inactive, a horse going inactive again
  mid-ride, the host's 6.1 s first activation) get their lines.

## What is true today

What happened (live)
- Host: the guest's copy 0x7ff4ac630800 was built at the rejoin (00:24:31.9, no host load) and kept until the host's
  L4. Mount at 00:25:53.85, rider at the summon (0.3,-1.3,-6.9); 0.5 / 2 / 5 s later the horse stood at
  (43.3,110.7,91.1), (43.3,110.7,91.1), (44.1,110.7,92.2) with the rider beside it. 00:26:10.94 gave the same picture.
- Host mounts that were right: copy from L3 (00:20:34, 00:21:54: horse at (-4.0,-0.2,19.5) next to its rider); copy
  from L4, after 00:27:22.
- Guest: the host's copy 0x7ff468339c50 was built at the instant join (G 00:24:45.2, "switching this world to the
  host's in place instead of loading"); host mount G 00:25:36: at 2.0 s the rider was at (-157.9,-4.6,367.0) with the
  horse in block 0x3c0a0902, while the guest stood at (-14.3,10.8,8.7). The host did not load between G 00:24:45 and
  G 00:25:36. After the guest's L8 (copy 0x7ff45d975dd0) the mounts at G 00:27:39 and 00:30:35 were right.
- The spazzing: partner_motion at 00:26:17 and 00:26:22 shows 46.7 m and 48.5 m in 5 s with steps up to 1.38 m and
  no net travel: the rider's own packets fighting the misplaced horse.
- Torrent-flash judge, guest case 2 (G 22:12.55): an inactive horse's block went from 0x3c2a2500 to 0x3c0a0902 (the
  parent big tile of the rider's block) within 2 s; guest case 3 (G 25:36) is the bad mount above: the horse went
  active at 38.03 after 1.70 s, horse and rider jumped from about (-2.4,9.5,6.5) to (-157.9,-4.6,367.0), and the
  rider read pending 5 again at 40.06 until the trip reload. Host case 1 (H 20:34.66): 6.1 s to the first activation
  while the host stood at a grace with a menu open; not explained.

The pattern (inferred, medium confidence)
- All three bad mounts were on copies the viewing game built while it was NOT loading (a join or rejoin seen from the
  host; the guest's instant join). All good mounts were on copies built at the viewing game's own load.
- The y error (about 111 m) equals the players' block-local y (grace_watch: (3.9,112.4,108.6) while the guest's own
  physics position was (-3.87,8.39,4.82)); x/z do not fit a plain "block-local used as physics" rule (off by about
  30 m and -17 m). Which field is wrong is not known.
- Investigator 1's "copy kept across the other game's load" is ruled out by the guest-side case.
- If the pattern holds, every join shows it until both games have reloaded once (`instant_join` and
  `rebuild_players`' mid-world rebuild make such copies).

## Decisions

1. Log only, under a new probe switch `horse_origin_probe`.
2. All horse_watch probe lines live here (the Torrent-flash judge's included), so spec 10 adds behaviour only.
3. No fix in this build. Build 23's candidate (judge): before the summon `0x14065ACB0`, set the horse's block/origin
   fields from the rider (if they share a block) or through the game's own per-character origin setter found
   statically, then require the horse within 5 m of the rider at 0.5 s (retry once), switch `horse_origin_fix`.
   Never rebuild players mid-world as a cure (that makes these copies).
4. Testers' workaround for build 22 (owner decision 3, on the test sheet): after a join or rejoin, rest once or travel
   to a grace before riding near each other.

## Research before code (read-only, results go in PORT item 109)

- What the character creator's horse branch (`0x140B09413`) writes to block_id (+0x30), block_id_override (+0x34),
  block_origin_override (+0x38), block_origin (+0x3C) and the chunk position, and which load step writes these fields
  for characters that already exist (so the next plan knows the right source).
- Confirm the four field offsets against the pinned SDK's ChrIns layout (the SDK names come first).

## Changes

### `crates/unseamless-coop/src/horse_watch.rs`

All under `live_horse_origin_probe()`; reads only, every pointer checked; capped.
- `CHECK_AT` becomes `[0.1, 0.25, 0.5, 2.0, 5.0]` (today `[0.5, 2.0, 5.0]`; the extra early checks time spec 10's
  faster activation; the existing check lines keep their text).
- First sight of each remote horse (per address, per load): a `created` line:
  - the creation context: `world_load::seq()`, whether this game was loading or its main player inactive at that
    moment, and the copy's origin (built at this game's load / at an instant join / mid-world: from
    `instant_join` and `rebuild_players` state at the copy's first sight);
  - for the horse, its rider, this game's own player and own horse (the known-good reference): +0x30, +0x34, +0x38,
    +0x3C, the SDK's chunk position, the physics position, +0x20, the bytes +0x1C4/+0x1C5/+0x1C8/+0x1C9;
  - which ChrSet holds the horse, with its entry status and target.
- The same reads in a `fields` line just before the summon, just after it, and at each `CHECK_AT`, plus:
  - `far` when the horse is more than 30 m from the rider's position at the summon;
  - the session manager's +0x1D4 and +0x1D8 timers (the 3 s and 5 s character-sync timers);
  - while the horse is inactive (+0x1C8 bit 0x10 clear): this game's main player's menu / talk / grace state (the
    inputs the objact_watch finder already reads) for host case 1.
- Once per session, for the first `far` horse and the first good one: a 0x00..0x100 hex dump of both horse headers
  (to find any other word that differs).
- Any block change of a remote horse: old block, new block, position, active or not (at most 50 a session).
- A remote horse that was active and goes inactive again while its rider is pending 5 or riding: one line per
  occurrence with block, position and the rider's pending state.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `HorseOriginProbe` (index 124); `LIVE_NAMES`:
  `("horse_origin_probe", "log only: each remote horse's block and origin fields, its rider's and this game's own at creation, around the summon and at 0.1-5 s, block changes, a horse inactive again, the sync timers (horse_watch.rs)")`;
  `LIVE_ON` one `true`; stamp `[defaults 2026-12-06b]`; `pub fn live_horse_origin_probe()`.

### `docs/PORT-2.7.2.0.md`

- Item 109: the bad-mount pattern, the field offsets, the creator's horse branch findings (research).

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `horse_origin_probe` | 124 | on | probe | none of the lines below; `CHECK_AT` back to 0.5 / 2 / 5 s |

Stamp: `[defaults 2026-12-06b]`.

## Log lines

- `horse_watch: remote horse {h:#x} created (L{seq}, this game {loading|in the world}, copy {at this game's load | at an instant join | mid-world}) — horse {fields}; rider {fields}; own player {fields}; own horse {fields|none}; set {set} entry {status}/{target}` with `{fields}` = `block {b:#x} override {o:#x} origin-override {oo} origin {orig} chunk {c} at {pos} +0x20 {w:#x} bytes {1c4:#x} {1c5:#x} {1c8:#x} {1c9:#x}`
- `horse_watch: remote horse {h:#x} {before summon | after summon | at {t} s}: horse {fields}; rider {fields}; {far {d:.0} m | near}; timers {t3:.2} {t5:.2}{; inactive, this player {menu|talk|grace|free}}`
- `horse_watch: remote horse {h:#x} header dump ({far|good}): {hex}` (once per session each)
- `horse_watch: remote horse {h:#x} moved block {a:#x} -> {b:#x} at {pos} ({active|inactive})` (at most 50)
- `horse_watch: remote horse {h:#x} went inactive again while its rider rides (block {b:#x}, at {pos}, rider pending {p})`
- Caps: 300 lines a session in all (cap line through `door_watch::take_line`).

## Failure paths (what the player sees)

- Nothing changes in play. A pointer that cannot be read leaves its field as `?`.
- The bad mount still happens; the workaround on the test sheet applies.

## Tests

- `horse_watch::tests::far_is_over_30_m_from_the_summon` (pure distance helper).
- `horse_watch::tests::check_times_are_in_order_and_cover_the_old_ones`.
- `horse_watch::tests::copy_origin_names_the_join_kind` (pure: loading flag and join state -> the text).
- `solo_rules::live_default_tests`: `horse_origin_probe` at 124, on; stamp `[defaults 2026-12-06b]`.

## One-run proof

SEAMLESS-TEST-8:
1. Right after the FIRST join, with no reloads, each player mounts next to the other (both directions). The
   hypothesis predicts `far` in both directions; the created lines show the copies were built mid-world or at the
   instant join.
2. One player rests (reloads) and mounts again: `near`, and the created line shows the copy built at this game's
   load.
3. The two dumps (first far, first good) and the field lines of 1 and 2 side by side name the differing field.

Disproven by: a `far` mount on a copy built at the viewing game's own load (then the creation context is not the
cause), or a first-join mount that is `near` in both directions.

## PORT item

- Item 109 (above).

## Not doing / still unknown

Not doing
- No fix (`horse_origin_fix` waits for the probe and the research).
- No rebuild of any copy.

Still unknown
- Which field is wrong; why a copy built during a load is right; why x/z do not fit a block-local frame.
- Whether other characters built mid-world (spirit ashes, NPC summons) have the same problem.
- What set the rider's pending 5 again mid-ride (case 3) and what held host case 1 for 6.1 s.

## Implementation notes

2026-12-06, built, NOT run in game (nothing here has been run in the game). Research results in PORT item 109.

- Research (static, read-only, dumpbin; listings only in the session scratchpad): the creator's horse branch creates
  the horse through `0x140508030` -> `0x14050D8C0` at the origin (0, 0, 0, 1) in WorldChrMan +0x10F90 (the SDK's
  `summon_buddy_chr_set`, checked by a test) and puts it in backread. The ChrIns base constructor `0x1403E6E30` sets
  +0x30..+0x3C to -1; neither the EnemyIns nor the PlayerIns constructor writes them; `0x1403F7340` writes the request's
  position to +0x80 / +0x90; the summon writes none of them (it places the physics body only). The step that fills the
  block words in for a character that already exists was NOT found (the creation's vtable +0x610 call runs into the
  protected part of the code); the probe's created lines are meant to show it. The four offsets match the SDK names
  (test `the_sdk_field_offsets_are_the_planned_ones`).
- Deviations from the text above (the code's facts or the spec's intent):
  - PORT item number: the batch README and this spec say 109; it was written as 109 (the task text gave no usable
    number).
  - `this player {menu|talk|grace|free}`: the finder's inputs (objact_watch: `[CSMenuMan]+0x1C` and the state word) do
    not tell talk from grace, so the text is `menu (gate ..)`, `busy (state word ..: talk, grace or another action)`,
    `free`, or `? (objact_watch off or not read yet)`. New accessor `objact_watch::latest_gate_and_idle` (the value its
    tick read last).
  - `set {set} entry {status}/{target}` is written `set {name} #{index} entry {status}/{target} flags {flags}` (the
    entry's +8, +9, +0xA; the SDK calls +9 the update type, item 108 calls it the target); `set ? (entry .. in no set)`
    when the entry pointer lies in none of WorldChrMan's sets.
  - The copy origin: decided at a horse's first sight by the pure `copy_origin`: an instant join in progress
    (`instant_join::busy`) or ended within 5 s first (it does not load), then this game loading (its main player not
    active) or a load finished within 5 s (`world_load::seq` seen changing in this module), then a rebuild by
    rebuild_players within 5 s (new `rebuild_players::since_rebuild`; text `mid-world (rebuild_players)`), else
    `mid-world`. The 5 s window is a judgement (a copy is built a few frames after its trigger).
  - "Per address, per load": a horse seen again in a later load gets its created line again with the origin of its
    first sight and `, first seen in L{n}`. (Review fix 1: a horse not found for its rider in a frame is forgotten at
    once, not after two loads.)
  - `CHECK_AT` with the probe off is build 21's (`CHECK_AT_PLAIN`); the check lines print 0.25 as `0.25` (`secs_text`),
    the old checks keep `0.5`, `2.0`, `5.0`. The checks are a `Vec<After>` now (rider, handle, time, checks done, the
    rider's place at the summon) instead of a tuple: spec 10's per-entry fields go there.
  - `far` before and after the summon is measured from the rider's physics position read just before the summon (the
    same place every later check uses). "Good" for the dump = active and within 30 m at a check.
  - The horse's block for block changes is +0x30 (`block_id`), not the override.
  - "Riding" for the inactive-again line is the rider's ride node state 3 (`[[rider+0x190]+0xE8]+0x10`, +0x50; as the
    mount resend reads it), read only at the moment the horse goes inactive, each pointer checked; pending 5 counts
    without it.
  - Pointer checks: a per-module map of pointers already checked under one load key (at most 256 remembered) instead
    of door_watch::Known (one slot per link does not fit several riders). (Review fix 5: bounded and keyed by load
    start and end.)
    The characters' own fields (+0x10..+0x1C9, the 0x100-byte dump) are read directly: the game's lookup or set
    returned the character this frame, as the module's existing reads assume.
  - `+0x20` is read as the SDK's u32 `backread_state`.

### Review fixes (2026-12-06, built, NOT run in game)

Nine findings from the spec, safety and regression reviews (several the same defect seen twice). Each was checked in
the code first.

1. Fixed (spec, important): a horse was known only by its address and forgotten only after two loads without it, so a
   copy destroyed and rebuilt at the same address within one load (a partner's F10 and rejoin) kept the old copy's
   origin and block, with no created line and a bogus `moved block` line. Now `forget_unseen` keeps a horse only if
   the lookup found it for the same rider this frame (a rider gone from the player set has no horse found), and
   `same_copy` makes a horse address seen for another rider a new copy. Build 21's host log never logged a remote
   horse "not found" while its rider was present, so a passing miss does not drop a live copy. With the switch off
   nothing is kept. Test `a_rebuilt_copy_at_the_same_address_is_seen_anew`.
2. Fixed (spec, minor): world_load::seq goes up at a load's end, so a copy built during the load was tagged with the
   previous load and logged again one frame later. Now `load_tag` names the load in progress (`seq + 1`) while this
   game's main player is inactive. world_load::tick runs before horse_watch each frame and bumps seq on every
   inactive-to-active change, so that is the number the load gets. One created line per copy and load. Test
   `a_copy_built_during_a_load_is_tagged_with_that_load`.
3. and 9. Fixed (spec and regress, minor; the same defect): the check list was picked again each frame from the live
   switch while `done` indexed the list in use at the summon. Now every summon walks `CHECK_AT` (0.1 / 0.25 / 0.5 / 2
   / 5 s); with the probe off only 0.5 / 2 / 5 s write a line (`check_writes`; the 0.1 / 0.25 s steps do nothing, not
   even the lookup). Probe off from the start: build 21's lines exactly. Flipped mid-way: no skipped check, no late
   check labelled 0.25 s. Test `a_switch_flipped_mid_checks_keeps_build_21s_checks`.
4. and 7. Fixed (spec and safety, minor): at the 0.1-5 s checks the rider address saved at the summon was read without
   checking that it still exists, and the per-load cache did not cover the load itself. Now the stored rider is read
   only while it is still in this frame's player set (`others`), else 0 (`rider none`), both by build 21's check
   line (`chr_state`) and by the fields line. The checks are kept per key (`check_key`: load tag and loading), which
   starts over when a load starts and again when it ends.
5. Fixed (spec, minor): objact_watch's LATEST was never cleared when its switch went off, so horse_watch would show an
   old gate as current. objact_watch::tick now clears it while the switch is off (horse_watch runs before
   objact_watch in the frame, so the value is at most one frame old while on). The accessor's doc says so.
6. and 8. Fixed (safety important, regress minor; the same defect): the probe could ask the OS (VirtualQuery, 6 to
   17 ms each in this game) up to 8 times in one frame: the first frame after every load and at a mid-world join. Build
   21's horse_watch asked none. Now an active character's physics position is read directly (its modules are wired,
   the module's existing `chr_state` reads them the same way); the pointers behind an inactive character's position
   (a horse in backread) and behind the ride node go through `Checked`. That means the last second's OS answers first
   (`door_watch::readable_cached`, no OS call), then at most `ASKS_PER_LOAD` = 2 OS questions per key, else `?` and one
   note line per key (cap 20). Worst case: two questions at a load's start, two at its end, two in the world per load.
   `riding` runs only for an active rider. Test `memory_checks_ask_the_os_at_most_twice_per_load_key`. Rejected part:
   "fields() is computed before probe_line() checks the cap". Every caller checks `cap_open` first, and `probe_line`
   only refuses once the cap is reached, so at most one set of reads is wasted, once a session.

Left open (needs a live run): whether two OS questions per load key are enough to give the backread horse's position
in the created and before-summon lines. A `?` there with the note line means the budget or the region cache needs
another look. The timing of everything above is estimated, not measured. The `timed("horse_watch")` wrapper shows it
in the next run's logs.

### Merge into the repo (2026-12-06)

Merged with specs 03-13 in spec order (static: built and unit-tested, NOT run in game). Final live switch indices:
`horse_origin_probe` index 124; stamp letter `b` (the file carries only the batch's last stamp, `[defaults
2026-12-06m]`, 145 entries). PORT item 109. Switch test: `horse_origin_probe_sits_after_revive_players` (adjacency to
`revive_players`, index 124; its end and stamp pins removed); the table's end (145 entries) and the stamp `[defaults
2026-12-06m]` are pinned only by spec 06's `melina_share_guest_first_sits_after_os_check_budget`. horse_watch.rs is also
changed by spec 10. The plain three-way merge put spec 10's `nudges` field after the end of this spec's inserted code
and gave the file two `mod tests`. Fixed by hand: `nudges` is the last field of `State` (after `checked`), `header
dump`'s function closes before `NudgeWatch`, and the two test modules are one (this spec's tests first). The
`horse_sync_nudge` doc bullet sits in the module's switch list, before this spec's paragraph. Nothing in this spec's
code changed.


### Cross review of the merged build (2026-12-06)

Static: built and unit-tested, NOT run in game. The cross review of the merged build 22 reported the same three
interactions with spec 13's `os_check_budget` eight times (merge, interaction and safety lenses). All three are real:
with the switch on, `door_watch::readable` answers "no" for a question the shared budget refused (another probe asked
the OS within 0.5 s), and these callers kept that "no" or wrote a one-shot line with it. Spec 13's own review had fixed
the same pattern in its callers; these were built apart and not converted at the merge.

- horse_origin_probe's `State::can_read` passed plain `readable` to `Checked`: a budget refusal was kept as `No` for the
  load key, used up one of the key's two questions, and the lines read `?` with no "OS memory checks used" note, so it
  looked like unreadable memory. Fix: the asker is `door_watch::readable_always` (outside the budget), as spec 13 did for
  the other probes with their own budget (wall_watch's walk, objact_watch's node walk); `ASKS_PER_LOAD` (2 a load key,
  so at most 4 a load) stays the bound. `Checked` and its test are unchanged; that `readable_always` ignores the budget
  is pinned by door_watch's existing tests (`an_ask_over_budget_is_unknown_not_false`). Details:
  13-session-side-fixes.md, "Cross review of the merged build".
