# 03 - Either player's body starts the host's boss: a guest that walks in first starts the real fight

Date: 2026-12-07 (plan; the session ran 2026-12-08 01:40-02:26 UTC). Game: ELDEN RING 2.7.2.0. All paths are relative
to the repo root. Nothing in this spec was built or run. Evidence labels as in 01.

Logs: H, G1, G4 as in 01. Each PC's own clock.

Source: the boss_fog judge's F2 (reports 11 and the guest-first half of 10, high confidence on the cause).

Owner:
- "The guest walked into a fogwall earlier in the run and the fight script never started until the host walked in as
  well."
- "The guest walking in first started the boss fight, but it did not attack the guest."

## Goal

- When a guest walks through a boss fog first, the host's game starts the real boss as soon as the guest's body is in
  the start region, as Seamless does: the boss wakes, its bar shows on both games, and it fights whoever is there.
- Nothing changes when the host goes first, and nothing changes outside boss starts (other region tests, NPC triggers,
  9005800's own region tests).
- The host keeps the boss's authority (its 9005800 still runs the room entry and the network authority when the host
  walks in).

## What is true today

Who runs the boss (live, static)
- The host's game owns and runs every boss: its 9005800 runs the room entry (2009[6]) and the network authority
  (2004[28]); the guest's forged 9005800 skips both at index 43; boss handles and boss_rules lines carry the host's
  blocks.

Report 11, the cave (m31_03; live H and G1)
- X12 31032805 on at the host at H 01:48:41.79 (from the guest; the guest's verdict 0 -> 1 at G 01:48:40.056). The host
  stood in the fog's button region at the fog front from H 01:48:38.37; no 31030801, no bar. The host pressed at
  H 01:48:46.155; 31030801 at H 01:48:47.54; "fight on" H 01:48:47.555; the guest's "fight on" at G 01:48:48.78 after
  31030801 arrived.
- The cave start 31032810 (dump, G1) waits for [3[26] own world AND 3[2] Inside(10000, 31032800)], then 2003[69]
  31030801, 2004[1] AI on, 2003[11] boss bar. It does not read X12. (static, logged dump)

Report 10, guest first (live H and G4)
- Godrick's start 10002810: the first encounter waits for [X12 10002805 AND Inside(10000, 10002800)], then the cutscene
  and 2003[69] 10000801; the repeat path (10000801 on) waits for the same pair, then 2004[1] AI on and 2003[11] bar. No
  3[26], so it also runs on the guest's game for the guest's own player.
- Godrick 3: the guest's verdict 0 -> 1 at G 02:21:03.631, X12 set by the guest's 9005800 at G 02:21:06.468, the
  guest's 10002810 completed at G 02:21:06.48. Host: X12 H 02:21:05.318, host's 10002810 completed H 02:21:05.353, "fight
  on" H 02:21:05.369, the host's door_watch in-region line at H 02:21:05.388 at (-19.6, 1.9, 3.1), the spot the guest
  pressed from. The host's own body at the fog front satisfied Inside(10000, 10002800): coincidence, not the guest's
  entry. Margit 2 shows the same (the guest pressed at G 02:05:09.73; the host's bar at H 02:05:11.48, before the host's
  own press at H 02:05:12.63).
- So every boss start tests "entity 10000 inside the start region", and entity 10000 is each game's OWN player: on the
  host only the host's body can start the real boss; the guest's walk only sets X12. The design note in solo_feel.rs
  ("X12 ... starts the boss") was wrong.

Static
- The exe has RTTI for EcTestRegionSide and EcTestRegionSide_AllPlayer: the game has its own "any/all players in a
  region" test.

## Decisions

From the judge, kept
1. A new hook on EcTestRegionSide's test, host only, byte-checked. When this game hosts a session with a live remote
   member, the asking event is a boss start, the condition is Inside, entity 10000, count 1, and the vanilla verdict
   is false: the verdict is true if any remote member's copy (alive, HP > 0, loaded, in this map) is inside the same
   region, judged by the game's own region test.
2. A boss start is recognised from its instruction list (2003[11] boss bar on plus 2004[1] AI on, and a 3[2] on entity
   10000), read once per event and cached like `door_watch::instruction_ids`.
3. The guest's start event stays unchanged; the bar reaches the guest through the host's xxxx0801 flag (as in the cave).

Owner decision 8 (README), answered by the owner 2026-12-07: **"Pull the host in"**. A guest entering first while the
host is elsewhere makes the host's start run its first-encounter branch, which on the host plays the intro with a warp
(2002[11]) into the arena, so both players end up in the fight and the boss fights both. Kept, with safety-only
deferrals (plan check concern 5, resolved):
4. **The start waits, it never refuses.** The hook writes "started" only while the host is ready: its world is loaded
   (no load running, its main player at entry status 4), no cutscene plays on the host (`cutscene_watch::playing()`
   false for 1 s), the host is alive (HP > 0) and not held (`boss_rules::held()` false, no death restart pending).
   While any of these fails, the verdict stays the game's own false, so the start script simply keeps waiting on its
   own condition, which the game re-asks every frame; the moment the host is ready and the guest's copy is still in
   the region, the next ask writes "started". Nothing is refused for good, nothing is queued, no timer can expire.
   Each wait is logged (one line per reason per event per load, and one line when the start finally runs, with the
   time waited).
5. The deferrals apply to every guest-started start (first encounter and repeat), not only to the intro: a boss started
   while the host loads, watches a cutscene, lies dead or is held would fight the guest alone in a world whose owner
   cannot act. A menu open on the host is not a deferral (the game's own intro handles it, as when a vanilla host
   enters with a menu open).
6. No alternative variant is kept: the owner chose; the switch's off is build 23 (only the host's body starts).

## Research before code (read-only, results go in PORT item 128)

1. EcTestRegionSide's test (RTTI vtable slot 2): its object layout (entity, region, inside/outside, count, the verdict
   bit) and its prologue (no relative operand in the moved bytes); and that its address is none that build 23 already
   hooks (every `*_OFFSET` in the cdylib, door_watch's condition test `0x140577F90` and region function `0x140A67800`
   included), so it gets one owner.
2. EcTestRegionSide_AllPlayer's player walk: which list it walks, whether that list includes remote PlayerIns copies,
   and whether its check can be called for one region and one character. Otherwise the containment helper the plain
   test calls, its arguments, and that it can be applied to a copy's ChrIns.
3. Grep every logged dump that holds 2003[11] and a 3[2] on 10000, so the recogniser covers every boss-start shape
   (Margit's 10002860 included) and nothing else.
4. boss_rules on the host when a guest starts the fight with the host far away (`FIGHT_RECENT`, "this player in"):
   the fight-on edge must still fire on the host.
5. The asking event pointer at the hook (the same r8 / CSEmkEventIns +0x30 path gate_chr_type uses, or the condition
   object's owner).
6. The host-ready inputs (decision 4) and that each is a plain read on the game thread: world_load's "load running"
   state, the main player's entry status, `cutscene_watch::playing()`, `solo_rules::player_alive()`,
   `boss_rules::held()` and `boss_rules::own_death_restart()`. And that the game re-asks a waiting start's condition
   every frame (the event stays at its wait index; door_watch's per-event index read shows it), so a false verdict
   only delays.
Stop rule: if research 2 finds no game function that answers "is this character in this region" for a copy, the hook is
not built; the probe lines (below) still are, and the plan says so. Its switch then keeps index 161 as a reserved entry
(`"reserved: not built in build 24 (see PORT item 128)"`, `LIVE_ON` true, one install line), as the README's
research-gated switches do.

## Changes

### `crates/unseamless-coop/src/boss_start.rs` (new; `mod boss_start;` in `lib.rs`, its `install(base)` appended to `solo_rules::install`'s list like the other hook modules)

- `install`: the byte-checked hook on EcTestRegionSide's test (prologue from research 1); a mismatch leaves it off with
  one warn line.
- The hook: the original runs first. On a host in a session with the switch on, for a recognised boss start, Inside,
  entity 10000, count 1, vanilla false: walk this game's remote player copies (WorldChrMan player set, entry status 2
  or 4, not the main player, HP > 0), ask the game's own containment (research 2) for each; any inside -> check the
  host-ready inputs (decision 4): ready -> write the verdict true; not ready -> leave the vanilla false and log the wait
  (`WAITS: HashMap<(event, reason), Instant>`, cleared at each load). Any unreadable read -> the vanilla verdict (an
  unreadable host-ready input counts as "not ready").
- The recogniser cache `BOSS_STARTS: HashMap<u32, bool>` from `door_watch::instruction_ids` (the uncapped reader, as
  solo_feel uses).
- Lines below; one per event per load.

### `crates/unseamless-coop/src/door_watch.rs`

- None (read-only use of `instruction_ids`). The "host follows into a started boss fog" line is written by
  `boss_start.rs` from boss_rules' fight state when the host's own 9005800 prompt is answered with X12 on.

### `crates/unseamless-core/src/boss_start.rs` (new, pure)

```rust
pub fn is_boss_start(ids: &[(u32, u32)]) -> bool           // 2003[11] && 2004[1] && a 3[2]
pub fn any_player_starts(host: bool, in_session: bool, switch: bool, boss_start: bool,
                         inside_test: bool, entity: u32, count: u32, vanilla: bool,
                         copies_inside: &[bool]) -> Option<bool>   // Some(true) = a guest's body would start it
pub enum HostWait { Loading, Cutscene, Dead, Held }
pub fn host_ready(loaded: Option<bool>, cutscene_quiet_1s: Option<bool>, alive: Option<bool>,
                  held: Option<bool>) -> Result<(), HostWait>   // None (unreadable) = not ready
```
The hook writes true only for `any_player_starts == Some(true)` and `host_ready == Ok(())`.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `BossStartAnyPlayer` (161) to `enum Live`; `LIVE_NAMES`:
  `("boss_start_any_player", "on the host, a boss start's 'player inside the start region' also counts a living guest's body, so a guest that walks in first starts the real boss (a first encounter pulls the host in with the intro); it waits while the host is loading, in a cutscene, dead or held (boss_start.rs)")`;
  `LIVE_ON` `true`; `LIVE_FILE_STAMP` -> `"[defaults 2026-12-07j]"`.

### `crates/unseamless-coop/src/solo_feel.rs`

- The design note on `boss_fog_own_world` is corrected: X12 does not start a boss; this spec does (comment only).

### `scripts/port/check-source.cjs`

- The EcTestRegionSide test's prologue and the containment helper's prologue (research 1-2).

### `docs/PORT-2.7.2.0.md`

- Item 128: the region test's layout, the containment helper, the recogniser's covered events, the corrected note.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `boss_start_any_player` | 161 | on | behaviour | off in the switch file at start: the region test is not hooked (build 23's code path); turned off later: only the host's body starts the host's boss (build 23), the decision lines still name the guest inside |

Stamp: `[defaults 2026-12-07j]`.

## Log lines

- `boss_start: hooked the region test ({rva:#x}); containment by {AllPlayer check|helper {rva:#x}}` / warn `... not
  hooked ({why})`
- `boss_start: event {e} is a boss start (region {r})` (once per event per load)
- `boss_start: boss start by another player: event {e} region {r}, peer copy {tag} inside, this player inside no
  (vanilla 0) - started` / `... peer copy outside` (first 10 a load) / `... copy unreadable ({why}) - vanilla kept`
- `boss_start: host follows into a started boss fog (X12 on, fight on {yes|no})`
- `boss_start: boss start by another player waits: event {e} region {r}, peer copy {tag} inside - the host is {loading|in
  a cutscene|dead|held}` (once per reason per event per load) / `boss_start: ... started after waiting {s} s ({reasons
  seen})`
- Caps: 20 decision lines a load, 100 a session; the wait lines 20 a load, 100 a session (their own).

## Failure paths (what the player sees)

- Hook off (prologue differs, helper not found): build 23 (the host's body starts the boss); one warn.
- A boss start shape the recogniser does not know: build 23 for that boss; the decision lines never name it, so the
  next session's logs show which one.
- A guest standing in the start region by accident while the host is elsewhere starts the fight: the same as the host
  standing there in vanilla; the boss is the host's and fights both.
- The first-encounter intro warps the host (owner decision 8, "Pull the host in"): the host sees the intro and lands in
  the arena, as vanilla does for the world's owner.
- The host is loading, in a cutscene, dead or held when the guest walks in: the boss waits (the guest stands in a quiet
  arena, as a vanilla summon does until its host enters) and starts as soon as the host is ready; the host's log names
  each wait. If the guest walks back out before then, nothing starts (vanilla: the start needs a body inside).

## Tests

`unseamless_core::boss_start::tests`
- `recognises_the_cave_and_godrick_starts` (31032810, 10002810 dumps) and `not_9005800_nor_a_plain_region_event`.
- `any_player_starts_table` (host/guest x inside/outside x boss start/other x copy alive/dead x vanilla true/false).
- `unreadable_copy_keeps_vanilla`.
- `host_ready_table` (loading / cutscene / dead / held each give their wait; any unreadable input is not ready; all
  clear -> ready).
- `a_waiting_start_runs_once_the_host_is_ready` (a sequence of asks: copy inside, host in a cutscene -> false x N, then
  the cutscene ends 1 s ago -> true on the next ask; one wait line, one "started after waiting" line).

`solo_rules::live_default_tests`: 161 on, stamp `[defaults 2026-12-07j]`, end pinned at 161.

## Proof from normal play (no test sheet)

The next time the guest goes through a fog first (any boss), the host's log shows `boss start by another player ...
started`, the host's "fight on" within a second of the guest's walk (not at the host's own press), and the guest's
bar. The owner sees the boss fight the guest before the host arrives.
If the host was busy (a load, a cutscene, dead or held) the `waits` line comes first and the `started after waiting`
line follows within a second of the host becoming ready.
Disproven by: X12 on the host with the guest's copy in the region and no decision line, a "fight on" only at the
host's press, or a `waits` line with no start after the host's ready state is logged (its death mark cleared, its load
or cutscene over) while the copy is still inside.

## Still unknown

- Whether EcTestRegionSide_AllPlayer counts remote copies (research 2 decides the containment path).
- Whether other bosses' starts have other shapes (research 3 lists them; the decision lines show any missed).
- Why the boss did not attack the guest while the host lived (spec 04's research and probes).
- What the guest's own start event shows while the host's start waits (Godrick's 10002810 has no 3[26] and also runs on
  the guest: its phantom branch, spec 02, may play the intro on the guest before the host's). The guest's cutscene and
  flag lines and the host's wait lines show it; nothing here depends on it.

## Implementation notes

Built 2026-12-07 in the copy `re-output/par24/boss_start_any_player` (NOT run in game). Research answers: PORT item 128.
None of the research answers broke the design; the stop rule did not apply (research 2 found the game's own
"is this character in this region", `0x1405F21E0(ChrIns*, &region id)`, which reads nothing of the main player).

Where the code's facts differ from the text above (the code wins):
- Switch index and stamp: built as index 158 with stamp `[defaults 2026-12-07h]` (this copy's instruction: new switches
  at the end as if they were the only new ones); the merge assigns the batch's 161 and `j`. The end-pin test is
  `boss_start_any_player_ends_the_table` (adjacency to `rejoin_retry`, the table's end, the stamp); build 23's
  `rejoin_retry_ends_the_table` lost its end pins and became `rejoin_retry_sits_after_link_lifecycle`.
- "RTTI vtable slot 2": the test is slot 1 counted from 0 (slot 0 is the destructor). The install checks that slot and
  check-source.cjs gained a `VTABLE_SLOTS` check for it.
- "No relative operand in the moved bytes": the hook library moves 14 bytes, and the 14th ends a relative call of the
  evaluator `0x140582310`. The library relocates it (as for `STORY_DISTANCE_TEST_PROLOGUE` and the wander-ghost test);
  the guard holds the call's displacement, so the relocated call lands only there (unit test
  `the_moved_call_lands_on_the_evaluator`).
- The pure API: `any_player_starts` takes the condition as one `RegionTest` and the copies as `CopySeen { alive,
  inside: Option<bool> }` (so "copy dead" and "copy unreadable" are inputs); the hook uses the lower `ask` (which copy
  is inside, which was unreadable), because with the switch off the lines still name a copy inside (`any_player_starts`
  returns None with the switch off). The hook also requires mode 0 (the plain test) and no ratio (`+0x38`).
- `host_ready`'s inputs (review below): loaded, a guest's join open (`net_watch::guest_join_open`), the cutscene
  (`cutscene_watch::playing_known()`, the frame tick's last read, and `idle_for()` >= 1 s; `idle_for` also counts a
  queued scene, a little stricter), alive, held (`boss_rules::held_known()` or `own_death_restart()`). An unreadable
  input waits under its own reason.
- A copy counts as living by `copy_alive` (review below): player-set status 4 and update type 4, `chr_flags1c8` active,
  a session member, not dead, HP > 0; "in this map" is not a separate test (the region test decides).
- "The host follows into a started boss fog": no prompt answer is visible to this hook; the line is written when the
  host's own body is inside a 9005800 region after a guest-started start in the same load, split by the script's place
  (review below: before its prompt is its own "not through yet" line); "X12 on" is inferred (the guest walked through
  the fog, which sets X12, before its body reached the start region). door_watch.rs is untouched (read-only use of
  `current_index`).
- "started" means the region test now reads true: a start whose group also needs another condition (Godrick's first
  encounter: X12) runs when that one is on too. The line is said once per event and load; the verdict is written at
  every ask while the copy is inside and the host is ready.
- The "peer copy outside" line is once per event and load, for the first 10 events a load; it and "is a boss start"
  have their own notice budget (20 a load, 100 a session; review below); the "started after waiting" and "stopped
  waiting" lines count in the wait lines' budget.
- No tick: the per-load memory (waits, lines, copy links) rolls on `world_load::seq`; the recogniser's answers are kept
  for the session (review below).
- hook.rs `RETN_ARITY` row `boss_start: the region test` (forwards 4, the caller passes 3).

### Review 2026-12-07 (code review of the build above; unit tests and static reading only, NOT run in game)

Ten findings, each checked against the code and the 2.7.2.0 facts; all ten were real. PORT item 128's review bullet has
the details. Fixed:
1. A guest's join still running (important): the in-place join's world reset (`instant_join::on_rest`, a rest that
   re-creates every character) runs on the host up to 10 s after the joining copy appears; a copy landing in a start
   region could start a boss or a first encounter's intro the reset then cuts. New wait `HostWait::Joining` ("the host
   is finishing a guest's join") from `net_watch::guest_join_open()` (the host's join window, at most 15 s; unknown =
   wait). Test `host_ready_table`.
2. Unreadable host-ready inputs failed open (`playing()` and `held()` read unknown / a busy lock as "no"): now
   `cutscene_watch::playing_known()` and `boss_rules::held_known()`, None = not ready. Test `host_ready_table`.
3. Which copies count: `copy_alive` (status 4, update type 4, active, a session member, not dead, HP > 0): the dead
   guest's frozen faded copy (status 2 / update 2 at its death spot, death flag cleared, HP back above 0) and a copy
   whose session entry is gone (a leave or lost link) no longer start a boss; the modules are read only for an active
   copy. Test `only_a_living_member_in_the_world_counts`.
4. Hot path: the recogniser's kept answer is looked up first (an id known not to be a boss start returns before the
   session read and the player-set walk); answers are kept for the session (`Recognised`; start-up scripts 0 / 50 and
   unreadable lists for the load). Test `the_recogniser_keeps_ids_for_the_session`.
5. OS memory questions: the copies' links are checked within the OS check budget (`readable_now` with `LinkMemo`; a
   deferred check is asked again next frame and writes no line). Test `a_deferred_link_check_is_asked_again`. The OS
   time is already in net_watch's `OsAsk` timing slot and door_watch's top-askers line (no new slot).
6. The host-follows line fired when the host only stood at the fog: the fog script's place (`door_watch::current_index`)
   now splits "not through yet" (at or before the prompt wait, index 21) from "follows into" (past it); the first no
   longer uses up the second. Test `standing_at_the_fog_is_not_going_through`.
7. Budgets: "is a boss start" and "copies outside" have their own notice budget; the decision budget keeps room for
   started / not started / unreadable / follow.
8. A wait the copy walked out of is closed, with one "stopped waiting ... nothing started" line; a later entry reports
   only its own wait. Test `a_wait_the_copy_walked_out_of_is_closed`.
9. Switch off in the switch file at start: not hooked (`solo_rules::boss_start_any_player_off_at_start`, as
   door_watch's), one line; the table's "off means" is updated. Test
   `boss_start_any_player_off_at_start_reads_only_an_explicit_off`.

New lines: `boss_start: boss start by another player waits: ... - the host is finishing a guest's join`;
`boss_start: boss start by another player stopped waiting: event {e} region {r}, every living peer copy outside again
after {s} s - nothing started`; `boss_start: host follows into a started boss fog (past its prompt, script at {i}; X12
on, fight on {yes|no})` / `boss_start: host at a started boss fog, not through yet (its prompt not answered, script at
{i}; fight on {yes|no})` / `boss_start: host in a started boss fog's region (the script's place unreadable; X12 on, fight
on {yes|no})`; `boss_start: the region test not hooked (live switch boss_start_any_player is off in the switch file at
start) ...`; the notice budget's cap lines say "notice lines".

Left open (a live run answers them; no owner decision needed):
- That `[event+0xD0]` reads the fog script's waiting instruction (7 before the prompt, 39 after the walk) while the game
  asks its conditions: static reading; the follow lines print the index.
- Whether a living guest's copy ever sits at update type 2 inside the host's loaded area (it would then not start a
  boss: build 23 for that copy; the outside line's living count shows it).
- Mixed builds: unchanged (no message, kind or layout added).

**Merged into build 24 (2026-12-07):** `boss_start_any_player` 161, stamp `[defaults 2026-12-07j]`; its test pins
adjacency to `guest_fog_follow` and 161. The X12 comment in `solo_feel.rs` keeps this spec's corrected text next to spec
02's decision-4 paragraph. The table's end (184 entries) and the final stamp `[defaults 2026-12-07u]` are pinned by the
combat batch's `parry_claim_watch_sits_after_smooth_enemy`; gates run on the merged tree (PORT item 128).
