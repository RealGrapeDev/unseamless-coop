# 02 - The guest at a boss fog: the intro cutscene plays without a warp, and the guest can follow the host in

Date: 2026-12-07 (plan; the session ran 2026-12-08 01:40-02:26 UTC). Game: ELDEN RING 2.7.2.0. All paths are relative
to the repo root. Nothing in this spec was built or run. Evidence labels as in 01.

Logs: H, G1, G2, G4 as in 01. Times are each PC's own clock (the guest reads about 1.1-1.25 s ahead).

Source: the godrick_cutscene judge (report 9, high confidence) and the boss_fog judge's F1 (report 10a, high), which
both judges say must ship in the same build. Report 10's other halves are specs 03 (guest first) and 04 (the boss's
targets).

Owner:
- "The Godrick Cutscene instantly teleported the guest into the Boss fight, not allowing them to go through the fog
  wall, godrick did not interact with them and the guest had infinite stamina due to not being in combat."
- "The Guest was unable to walk through the Fog wall if the host went in first."

## Goal

- On the guest, a boss's intro script keeps the game's own world answers: the guest sees the host's intro cutscene
  where it stands (the vanilla phantom branch, no warp), only the host skips it, and the guest walks through the fog
  itself afterwards.
- A guest can always follow the host into a started boss fight: the game's own summon walk (common event 9005801)
  offers "Traverse" once the host is through, as it does for a vanilla co-op phantom.
- The guest-first path of build 23 (`guest_boss_fog_first`) keeps working while the host has not gone through.
- Nothing changes for doors, levers, lifts and the other hand interactions the guest already works.

## What is true today

Report 9, the teleport (live G4, static)
- solo_feel's `guest_interactions` rule (`is_interaction` / `interactive_event` / `own_world_event`) classes Godrick's
  intro script 10002810 as a hand interaction: it holds 2005[6] at index 16 (ObjAct 10001540 / 219001) and neither
  2009[6] nor 2004[28], so `OWNER_ONLY_INSTRUCTIONS` does not exclude it.
- Both of its world tests were therefore answered "own world" on the guest: index 38 (1003[12] skip 1 over 2009[8])
  and index 40 (1003[12] skip 2 over 2002[11] + 1000[3]). Live, G 02:17:30.2885: the note line and condition #1910
  "op 1 -> 0"; the guest's own 9005800 got 1 in the same frame (#1909).
- So the guest ran the owner's branch: 2009[8] (it sent 0x0e family 0x36 id 4111 to the host, the line the host itself
  writes) and 2002[11] PlayCutsceneToPlayerAndWarp (cutscene 10000020, warp region 10002810). The vanilla phantom
  branch is index 43, 2002[3]: the same scene, no warp. The host's 0x68 came 15 ms later and resumed the stored wait
  (cutscene_watch matches by event id and the event's own key at event+0x38, not by the instruction).
- Positions (presence probe, mapped by the shared grace seat): before the scene the guest stood still about 1.5 m in
  front of the host's fog-prompt spot; after it, about 0.75 m from where the host's fog walk ended; no fog-walk
  animation 60060 on the guest in that attempt.
- The vanilla-correct comparison: Margit's 10002860 on the guest (G1 01:57:50) ran 2002[3] with no warp.

Report 10a, no way in after the host (live, static)
- The cooperator fog, common event 9005801, needs the defeat flag off, X12 on, 4[3] IfCharacterType(10000, type 1) at
  indices 4 and 9, and the action button; its walk is 2004[14] anim 60060 at 8, then inside-region + 3 s, 2003[66] at
  16. `no_coop_phantoms` (`solo_rules::gate_chr_type`) answers every co-op chr-type test (types 1/17/19) with the
  count-0 verdict in a session: live, vanilla 1 -> 0 at G1 01:43:45 and G2 02:03:39. 9005801 can never open on the
  guest.
- The guest's own chr type also reads 0 after each in-session death reload (1 -> 0 at G1 01:43:49 and G4 02:19:23).
- The guest's own 9005800 is pushed down the owner path at gotos 15/22 (`boss_fog_own_world`) as soon as the host's X12
  (10002805 at Godrick) arrives: it reaches index 43 with the true answer, runs the other-world tail and sets X12 while
  the guest is still outside, then ends (G4 02:17:30.262; again in attempt 2 at G 02:20:06.958, "is my world (now) ->
  1" and its own 2003[69] X12 set in the same millisecond, then 40 s in the region with no prompt).
- The mirror case works today: the host got its own prompt with X12 already on (cave H 01:48:46.155, Godrick 3
  H 02:21:06.14).

Stamina (inferred, handled by spec 04's probes)
- "Infinite stamina" is the game's free sprint outside battle (the exe's option PlayerNoStaminaConsume_onNonBattle):
  the guest's game did not count itself in battle. Probably general to fights on a guest, not caused by the warp.

## Decisions

From the judges, kept
1. A script that hands anything to the world's owner keeps every vanilla answer on the guest. `OWNER_ONLY_INSTRUCTIONS`
   grows to: 2009[4] ActivateMultiplayerdependantBuffs, 2009[6] IssueBossRoomEntryNotification (exists), 2009[8]
   SendInvadingPhantomsHome, 2009[11] SendAllPhantomsHome, 2009[12] SendAllPhantomsHomeAndUpdateServerPvpStats;
   2003[11] (boss bar), 2003[12] (defeat banner), 2003[16] (TriggerMultiplayerEvent); 2002[11] and 2002[12]
   (cutscenes with a warp); the existing 2004[28]. Not the whole bank 2009 (plan check concern 4, resolved): 2009[0]
   RegisterLadder and 2009[3] RegisterBonfire (names checked in `emedf_names.txt`) belong to hand interactions, ladders
   and graces, which must keep their guest answers; the list names the five owner-only ids, so an unknown future
   2009 index is not owner-only either (it keeps build 23's class and the class line names it).
2. Test level, for scripts that stay interactions but hold a plain cutscene (a lever with a scene): an immediate world
   test (1003[12] skip n / 1003[13] goto L / 1003[14] end) whose covered range holds any bank-2002 instruction keeps
   the true answer. Covered range: i+1..i+n, i+1..L, i+1..end. Unreadable index or args -> the true answer.
3. On a guest, 9005801's chr-type tests on entity 10000 for type 1 are answered "yes, a co-op phantom", whatever
   no_coop_phantoms and the real type say, only for 9005801 with its pinned shape.
4. `boss_fog_own_world` forces its answers only while that fog's X12 reads off. Once the host is through, the guest's
   9005800 takes the vanilla phantom path and 9005801 offers the walk.

Added by this plan
1. Two switches (one per behaviour), so either can be rolled back alone by a patch.
2. Research step 1 (the offline classifier run over every logged dump) is a stop rule: a door, lever or lift that
   loses its guest answer stops the classifier change and is reported.

## Research before code (read-only, results go in PORT item 127)

1. Run the new classifier, offline, over every `door_watch: event N instructions` dump in the build 20-23 logs (host,
   forwarded and uploaded guest logs). List every event whose class changes; check each against "a guest does by hand
   everything the host can". No door, lever or lift may lose its guest answer.
2. Confirm the 2002 / 2009 / 2003 ids and names in `re-output/scratchpad-2026-12-05/survey/emedf_names.txt` (checked
   for this revision: bank 2009 has exactly [0] RegisterLadder, [3] RegisterBonfire, [4], [6], [8], [11], [12] as named
   in decision 1). List every logged dump that holds 2009[0] or 2009[3] and confirm each keeps its class.
3. Confirm door_watch can read each instruction's args (skip count, goto label) and the current index for
   1003[12]/[13]/[14] (`current_index`, `draw_watch::instruction_args`).
4. 9005801's 4[3] tests (indices 4 and 9) reach `gate_chr_type` (EcTestChrType) with entity 10000, type 1, op 0, 1.0.
5. The argument-filled 9005800 and 9005801: which parameter is X12, how `boss_fog_own_world` reads it for the asking
   event, and that 9005801 offers nothing before the host's X12 (no double prompt with the guest-first 9005800).
   Log both parameter blocks once per fog per load (probe below).
6. cutscene_watch resumes a guest's 2002[3] wait by the host's 0x68 (same event id and key): confirm with Margit's
   G1 01:57:50 lines.

## Changes

### `crates/unseamless-coop/src/solo_feel.rs`

- `OWNER_ONLY_INSTRUCTIONS` becomes a predicate `owner_only(i)`: 2009[4], 2009[6], 2009[8], 2009[11], 2009[12],
  2003[11], 2003[12], 2003[16], 2002[11], 2002[12], 2004[28] (an explicit list; 2009[0] and 2009[3] are not in it).
  `is_interaction` uses it. One line per id when the class changes from build 23's rule.
- New `pub fn keeps_true_answer(id: u32, event: usize, index: u32) -> bool` (decision 2), cached per (id, index); the
  covered-range scan uses `door_watch::instruction_ids` and the 1003 args.
- `boss_fog_own_world`: also false while `live_guest_fog_follow()` and this fog's X12 reads on (the flag from the
  event's parameter block, research 5); the reason is logged once per fog per load.
- The pure parts (`owner_only`, the covered-range scan from (ids, args), the 9005801 shape pin) move to
  `unseamless_core::fog_rules` (new, `pub mod fog_rules;`), so they are tested on the host.

### `crates/unseamless-coop/src/solo_rules.rs`

- `log_my_world_now` (the immediate test's forcing): forces "own world" only when `own_world_event(..)` is true AND
  NOT `solo_feel::keeps_true_answer(id, event, index)` (switch `intro_keeps_world`).
- `gate_chr_type`: on a guest in a session, when the asking event (r8, CSEmkEventIns +0x30) is 9005801 with its pinned
  instruction shape (the 19 ids as dumped: 4[3] at 4 and 9, 2004[14] at 8, 2003[66] at 16), entity 10000, type 1,
  op 0, target 1.0: the verdict is written true (count 1) before no_coop_phantoms is consulted (switch
  `guest_fog_follow`). A shape mismatch: one warn line, no change. no_coop_phantoms stays for every other script.
- Append `IntroKeepsWorld` (159), `GuestFogFollow` (160) to `enum Live`; `LIVE_NAMES`:
  - `("intro_keeps_world", "a guest's boss intro and any script that hands the world's owner a boss, a bar, a banner, a multiplayer event or a cutscene with a warp keeps the game's own world answers; a world test that skips a cutscene keeps its true answer (solo_feel.rs, solo_rules.rs)")`
  - `("guest_fog_follow", "on a guest, the cooperator fog 9005801 sees this player as a co-op phantom, so the guest can follow the host through a boss fog; the guest-first path is used only while the host is not through (solo_rules.rs, solo_feel.rs)")`
  `LIVE_ON` two `true`; `LIVE_FILE_STAMP` -> `"[defaults 2026-12-07i]"`.

### `crates/unseamless-core/src/fog_rules.rs` (new)

```rust
pub fn owner_only(i: (u32, u32)) -> bool
pub fn is_interaction(ids: &[(u32, u32)]) -> bool
pub enum WorldTest { Skip(u32), Goto(u32), End }
pub fn covers_cutscene(ids: &[(u32, u32)], labels: &[(usize, u32)], at: usize, test: WorldTest) -> bool
pub fn coop_fog_shape(ids: &[(u32, u32)]) -> bool          // the 9005801 pin
pub fn phantom_yes(guest: bool, in_session: bool, event_id: u32, shape_ok: bool, entity: u32, chr_type: u32) -> bool
pub fn fog_forced(guest: bool, switch_first: bool, shape_ok: bool, x12_on: Option<bool>, follow_on: bool) -> bool
    // forced only while x12 is Some(false); None (unread) keeps build 23's answer
```

### `scripts/port/check-source.cjs`

- No new hook (gate_chr_type and the immediate-test hook exist); the 9005801 shape pin is checked by the unit test on
  the logged dump.

### `docs/PORT-2.7.2.0.md`

- Item 127: the extended owner-only list, the test-level rule, the classifier run's result table, 9005801's shape and
  X12 parameter, the corrected design note (X12 does not start a boss; spec 03).

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `intro_keeps_world` | 159 | on | behaviour | build 23's classifier (10002810 is an interaction; the guest runs the owner's cutscene-and-warp branch) |
| `guest_fog_follow` | 160 | on | behaviour | 9005801 stays closed on the guest and the guest's 9005800 is forced while X12 is on (build 23) |

Stamp: `[defaults 2026-12-07i]` (both).

## Log lines

- `solo_feel: event {id} keeps the game's world answers on the guest (holds {list of owner-only ids})` (once per id)
- `solo_feel: event {id} index {i}: world test kept true (its branch plays a cutscene)` (once per (id, index))
- `solo_feel: guest fog follow: 9005801 (fog entity {e}) asks "is 10000 a co-op phantom" - yes on the guest (vanilla
  {v}, own chr type {t})` (once per fog per load)
- `solo_feel: boss fog {e}: X12 {flag} is on - the guest's 9005800 keeps the game's answers (the host is through)`
  (once per fog per load)
- `solo_feel: 9005800 params [{..}] / 9005801 params [{..}] for fog {e}` (once per fog per load; research 5)
- `log::warn!`: `solo_feel: 9005801 does not have its pinned shape ({ids}) - left as build 23` (once per load)
- The existing bank-2002 cutscene line names 2002[3] or 2002[11] on the guest.

## Failure paths (what the player sees)

- The classifier misses a new boss intro shape: build 23's behaviour for that intro (a warp); the class line names it.
- 9005801 has another shape somewhere: no prompt for the guest there (build 23); the warn names it.
- X12 cannot be read: build 23's forced path (fog_forced keeps build 23's answer on None); the guest-first walk still
  works, the follow does not.
- The host skips the intro: the guest's 2002[3] wait is resumed by the host's 0x68 as Margit's was. If the resume misses,
  the guest's own scene ends normally (only the host skips; the guest cannot).

## Tests

`unseamless_core::fog_rules::tests`
- `godrick_intro_is_not_an_interaction` (the 10002810 dump: 2005[6] with 2009[8], 2002[11], 2003[11]).
- `godrick_defeat_script_keeps_world` (10002800: 2003[16]).
- `doors_and_levers_keep_their_class` (90005500, 10002501, 18000050, 10012560 from the logged dumps).
- `ladders_and_graces_are_not_owner_only` (2009[0] and 2009[3] are not owner-only; a synthetic ladder script with
  2005[6] and 2009[0] stays an interaction; 2009[4]/[6]/[8]/[11]/[12] each are).
- `a_lever_with_a_plain_scene_keeps_the_true_answer_only_at_that_test` (synthetic: lever + 1003[12] skip 1 over 2002[3]).
- `covered_range_forms` (skip, goto, end; unreadable -> true answer).
- `coop_fog_shape_pins_9005801`; `phantom_yes_table` (guest/host x 9005801/other x type 0/1 x shape ok/not).
- `fog_forced_table` (X12 off -> forced; on -> not; unread -> build 23).

`solo_rules::live_default_tests`: 159-160 on, stamp `[defaults 2026-12-07i]`, end pinned at 160 (moved on later).

## Proof from normal play (no test sheet)

The next boss either player reaches first proves it from the logs:
- Host first: the guest's log shows `X12 ... is on - the guest's 9005800 keeps the game's answers`, then `guest fog
  follow: 9005801 ... yes`, a fog-walk anim 60060 on the guest, the guest's own "fight on". The owner sees the guest walk
  in after the host.
- A boss with an intro (any first encounter): the guest's bank-2002 line names 2002[3], no warp line on the guest, the
  guest's position stays at the fog until it walks; the host's skip ends both scenes.
- A door or lever the guest opens by hand still logs its own-world answer (build 23's line).
Disproven by: a 2002[11] line on the guest, or a guest standing at a fog with X12 on and no 9005801 verdict line.

## Still unknown

- Why the guest's chr type reads 0 after an in-session death reload, and what the host sees for the guest then (spec
  04's copy line). F1 does not depend on it.
- How many other scripts the build-23 rule classed as interactions wrongly (research 1 lists them).
- Whether area 10002800 always covers the approach to Godrick's fog (inferred from attempt 1; the guest-first path is
  spec 03's).
- Whether the guest's battle state follows the host's fight (spec 04).

## Implementation notes

Built 2026-12-07 in the spec's own copy (re-output/par24/boss_intro_fog_follow), NOT run in game. Research results:
PORT item 127. Deviations (the code's facts, the spec's intent):

- Switch indices and stamp: built as 158 `intro_keeps_world` and 159 `guest_fog_follow` with `[defaults 2026-12-07h]`
  (the copy's tree ends at 157); the merge renumbers them to this plan's 159 / 160 and stamp `i`. The table-end test is
  `guest_fog_follow_ends_the_table` (pinned by adjacency and to the table's end, not to a number).
- Research 1 found one script outside the doors, levers and lifts that changes class: 916 (an action-button trip with a
  dialog, a respawn point in m20_01 and a cutscene with a warp). The stop rule names doors, levers and lifts only, so the
  classifier change ships; the case is reported (PORT item 127): a guest's bank-2002 instruction only waits for the
  host's scene, so the guest could not have made that trip alone in build 23 either (inferred, static). The lift
  medallions 930 also change class but answer through the GUEST_ITEM_EVENTS list first, unchanged.
- `keeps_true_answer(id, event)` reads the running index itself (`door_watch::current_index`) instead of taking it as an
  argument, and applies only to scripts that get "own world" by their class (decision 2 says "scripts that stay
  interactions"): the listed events (OWN_WORLD_EVENTS, MORE_OWN_WORLD_EVENTS, GUEST_ITEM_EVENTS, 930 among them) keep
  build 23's answers, and a script with no bank-2002 instruction is never touched (an unreadable index keeps the true
  answer only in a script that plays a scene, so no door can lose its answer to an unreadable read).
- 9005801 has 18 instructions in every logged dump, not 19; `COOP_FOG_SHAPE` pins all 18 (4[3] at 4 and 9, 2004[14] at
  8, 2003[66] at 16 as the spec says).
- X12 sits at argument byte 4 of 9005800's 2003[69] (index 48) and of 9005801's 3[0] (index 3), and is read through the
  event's parameter table (its source byte is not assumed to be 12). A fog is named in the lines by its event's map block
  and slot plus its X12 flag (9005801's parameter layout beyond X12 is not pinned, so no "fog entity" is read).
- `phantom_yes` also takes the comparison and target (op 0, 1.0), which the spec's text requires but its signature
  left out. `fog_rules` also holds `is_interaction_build23`, `owner_only_held`, `world_test`, `labels`, `keeps_true`,
  `ParamEntry`, `param_word` and `param_words`; the extra test is `a_parameter_word_comes_from_its_entry`.
- The design comment on `boss_fog_own_world` that says X12 starts the boss is left for spec 03 (README: 03 corrects it);
  this spec's paragraph is added below it, and PORT item 127 carries the corrected note.

Review (2026-12-07, static, NOT run in game; PORT item 127 "Review fixes" and "Open: 916"):

- Fixed: the X12 cache and the follow line's key were the event's address alone; a block streaming out and another in
  with no loading screen can reuse it for another fog in the same load. Keyed by (address, event id, map block, slot)
  now (`FogKey`; test `a_reused_event_address_is_another_fog`).
- Fixed: the fog lines have their own budget (`FOG_LOG_MAX` 400, apart from solo_feel's shared 2000); the parameter line
  is written once per event id and X12 flag a session; the follow line only when that fog's X12 reads on (9005801 asks
  every frame whatever X12 says), so it marks a real offer, as "Proof from normal play" reads it.
- Fixed: the class line names the rule in force (with `intro_keeps_world` off: "build 23's rule in use ... its class is
  unchanged"); the kept-true line says "this test only, not own world".
- Fixed: an end test (1003[14]) whose range runs a command (bank 2000 and up) before its first cutscene keeps build 23's
  "own world" (`fog_rules::end_runs_commands_first`; test `an_end_test_with_effects_before_its_scene_keeps_the_own_world_answer`),
  with one line per such test: its true answer would end the guest's whole interaction. Skips and gotos as decision 2.
  No logged script has that shape.
- Rejected: none of the findings was unreal. The own-world first-answer line itself stays (per id, true for the script's
  other tests); only the kept-true line's wording changed.
- Open (owner decision): 916, the m20_01 trip. Build 24 gives the guest no prompt there (vanilla); build 23's class would
  give a prompt that sets the guest's flags and a respawn point in m20_01 and then waits for a scene that never comes.
  Neither lets the guest make the trip; a guest-side trip needs its own spec. Put to the plan as a stop-rule case rather
  than shipped silently.

**Merged into build 24 (2026-12-07):** `intro_keeps_world` 159 and `guest_fog_follow` 160, stamp `[defaults
2026-12-07i]`; `guest_fog_follow_ends_the_table` pins adjacency to `session_drop_watch` and 160. The table's end (184
entries) and the final stamp `[defaults 2026-12-07u]` are pinned by the combat batch's
`parry_claim_watch_sits_after_smooth_enemy`; gates run on the merged tree (PORT item 127).

**Cross review of build 24 (2026-12-07):** the fog lines (parameters, X12 on, the guest-fog-follow verdict, the
9005801 shape and read warnings) stopped silently at `FOG_LOG_MAX` 400 a session, against the `take_line` convention
(a missing line must never read as a missing event) and spec 11's per-load rule. Now `fog_take()`: 200 a load
(`door_watch::take_load_line`, one cap line per load) under a session safety cap of 4000 (`take_line`, one cap line).
Test `solo_feel::tests::fog_lines_are_budgeted_per_load_with_a_cap_line`.
