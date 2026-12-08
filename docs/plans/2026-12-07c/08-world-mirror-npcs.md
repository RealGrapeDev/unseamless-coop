# 08 - The host's world reaches the guest: NPC spot flags and quest steps the game never sends (Gostoc)

Date: 2026-12-07 (plan; the session ran 2026-12-08 01:40-02:26 UTC). Game: ELDEN RING 2.7.2.0. All paths are relative
to the repo root. Nothing in this spec was built or run. Evidence labels as in 01.

Logs: H, G1, G2, G4 as in 01. Each PC's own clock.

Source: the gostoc judge (report 8, high confidence). It also carries the flag that very probably re-offers Melina's
Roundtable trip on a guest (10009655, spec 07).

Owner: "Gostoc NPC never appeared for the guest at Stormveil. The host was forced to do the talking."

## Goal

- Every NPC the host's game shows in its world is shown on the guest standing in that world, by the game's own setup
  events, because the guest's view of the host's world holds the host's values of the flags those events test.
- Nothing goes into the guest's own save: the mirror writes only the guest's per-world view.
- Any NPC still missing afterwards names its own setup event and flags in the log (a presence diff).
- The temporary-flag learner stops marking re-asserted manager flags as temporary.

## What is true today

Gostoc (live, static)
- His character (entity 10000700) and his talk script (ESD 302001000) existed on the guest, hidden. Stormveil's setup
  event 10003700 always hides him first and shows him only when one of 3265-3268 is on AND the map-block spot flag
  10009514 is on, both read in the host's world (decoded from its logged dump: world type 1 jumps to label 10; hide
  character, backread, asset; group 1 = "any on" 3265-3268 AND 10009514; pass shows him; fail waits on the same test and
  restarts; it also sets 10009350 off).
- draw_watch logs only ",0" for asset 10001700 in every generation on the guest (G1 01:42:06 x2, 02:00:55; G2
  02:03:39; G4 02:11:05 x2, 02:11:25, 02:13:07, 02:13:09, 02:16:02, 02:19:33, 02:20:48, 02:20:52), and ",0" then ",1"
  every time on the host. The world-type answer for 10003700: guest 1, host 0.
- 3265 was on (it came with the join packet; G4 logged "3265 off [NetSynced]" as a change at G 02:25:31).
- 10009514 never reached the guest's view:
  1. the join packet (0x10) carries no map-block flags;
  2. the game's own flag sync (0x1A) never delivers a map-block flag whose thousands digit is 9 (ids xxxx9xxx): during
     the sessions the host made 99 networked event sets of such ids (10009350 94 times, 10009514 3 times, 10009500,
     10009377, 20019253); none arrived on any guest run, while digits 0, 2 and 5 did (10000801, 10002765,
     10005119-23, 32010510). At H 02:12:43 the host's manager set 10002765, 3278, 10009514 and 10009350 in one frame;
     the guest logged only 10002765 and 3278;
  3. our flag_sync never sent it: the first set came at the host's load, before any session; at H 02:12:43 Gostoc's
     manager re-ran its "range off, then one on" in one frame, `note_on` counted that as a second "on" and marked
     10009514 temporary, writing it into transient-flags.txt for good (line 181). Quest flag 3269 got the same at H
     02:25:34 (line 217).
- talk_sync played the host's Gostoc lines on the guest's own copy of his talk script: heard, not seen.
- The gap is general: 46 own-world NPC managers write map-block flags (parsed from the host log); 146 of the 157 ids or
  ranges they write have thousands digit 9.
- The NPC quest blocks 3100-4999 (global groups 3 and 4) are world buffers on a guest filled only at the join; 2003[66]
  steps after it (such as 3269) never arrive.

## Decisions

From the judge, kept
1. **The world mirror**: the host's world is the truth for a guest standing in it. Families mirrored, read as 1000-bit
   groups through the flag tree (grace_map's `node()` walker, 125 bytes per group):
   (a) the thousands-digit-9 group of each map block the guest has loaded (m10_00 -> 10009; m60_42_36 -> 1042369; DLC
   blocks the same way);
   (b) the NPC quest blocks 3100-4999 (global groups 3 and 4).
2. The guest asks after instant_join's blocks are ready, after every load in the host's world, after every followed
   world reset, and whenever its loaded block set changes; the host answers with each group's bits in hex, chunked like
   KIND_TEMP_IS.
3. The guest applies with `set_flag_quiet` (APPLYING: no after_set, no keep_for_own_world, no home write, no 0x1A), one
   bit at a time, differing bits only, only in flag mode 1 and only when that group's node reads as a per-world buffer.
   Never mirrored: ids this game's own event scripts set since the last load (local signals such as 10009350); ids this
   guest changed in the last 5 s (its talk flags on their way to the host); ItemLot loot and shop flags (flag_sync's
   tables); melina_share's keeps_own; guest_story_choice; ending requests.
4. The waiting setup event (10003700 waits on its test) then passes by itself: no event replay, no character write.
5. **The learner fix**: an off from the batch setter's return site followed by an on of the same id in the same frame
   (net unchanged) is not a second "on". Learned entries go to a fresh `transient-flags-2.txt`, seeded from
   `TRANSIENT_SEED`; the old file is set aside unread (it holds manager flags such as 10009514 and 3269; testers never
   edit files).
6. Not doing: answering "own world" to setup events (the own-world branch tests the same flag and runs own-world-only
   steps); patching the game's 0x1A filter (no catch-up at the join).
7. Scope (owner decision 14 default): the spot groups and the quest blocks only; the global groups 0, 1, 5 and 9 stay
   with the join packet; presence_diff shows whether more is needed.

Changed by this plan
1. **Host side reads, it does not hook the setter.** The judge proposed queuing changes from the host's flag-setter hook.
   This plan has the host re-read each mirrored group every 0.5 s while a guest asked for it and send the bits that
   changed. Reason: it keeps `flag_sync::after_set` (edited by spec 07) untouched, catches every writer (networked,
   plain and quiet sets alike), and a group read is 125 bytes through a walker that already runs in grace_map. The
   flag_sync load-burst and temporary rules do not apply (they protect a save; the mirror never touches one).

## Research before code (read-only, results go in PORT item 133)

1. Where a map block's flag groups (group 10009 in particular) live on a guest in flag mode 1: the +0x38 tree node type
   2, or the +0x158 per-world buffers; that the setter with 5th argument 0 on a world-type-1 game writes there and not
   into the own save; that mode 0 drops it at home.
2. The block-id-to-group rule for legacy 8-digit blocks (m10_00 -> 10009xxx), overworld m60 10-digit blocks and DLC
   blocks; where the mod already knows the guest's loaded blocks (instant_join "blocks ready", world_load).
3. flag_sync's progress match logs and ignores unknown kinds (it does: `flag_sync: unknown progress kind {other}`, one
   warn per message), so older builds tolerate the new kinds.
4. The bank-2004 instruction handler for the probe hook (the pattern of draw_watch's 2005/2006/2012 hooks); spec 04's
   static leads name it `0x140569740` (through the bank dispatch `0x140569040`); spec 04 only calls its helpers, so this
   spec owns the hook. 2004[5] is the character enable with args (entity, state).
5. flag_sync's TEMP / follow_reset: a quiet write never enters the seen-temp set (after_set is skipped for APPLYING);
   the mirror also re-sends after every followed reset.
6. The host's H 02:12:43 note_on path: pin the exact same-frame test (the batch setter's return site, then a networked or
   plain set of the same id within one frame).
7. Optional, notes only: why 0x1A never carries thousands-digit-9 block ids.
8. Progress kinds 54 `KIND_MIRROR_ASK`, 55 `KIND_MIRROR_IS`, 56 `KIND_PRESENCE`, checked against every KIND_ constant.

Stop rules
- The mirror (`world_mirror`) is not built if research 1 shows the quiet setter on a guest in mode 1 can reach the
  guest's own save for these groups, or a per-world node cannot be told apart from an own-save node by a read (the
  goal "nothing goes into the guest's own save" would rest on a guess), or research 2 gives no block-to-group rule
  for the loaded blocks. Its switch then keeps index 173 as a reserved entry (README); the learner fix (decision 5) and
  `presence_diff` still ship.
- The 2004[5] probe hook is not built if research 4 finds the handler's prologue unsafe to move; `presence_diff` then
  diffs the asset enables draw_watch already logs, and says so once.

## Changes

### `crates/unseamless-core/src/world_mirror.rs` (new, pure)

```rust
pub fn spot_group(block: u32) -> Option<u32>             // research 2
pub const QUEST_GROUPS: [u32; 2] = [3, 4];
pub fn diff(host: &[u8; 125], here: &[u8; 125]) -> Vec<(u32, bool)>
pub enum Skip { OwnScript, Recent, Loot, NotPerWorld, Kept }
pub fn apply_ok(id: u32, own_script: bool, recent: bool, loot: bool, kept: bool, per_world: bool, mode: u32) -> Result<(), Skip>
pub fn encode(groups: &[(u32, [u8; 125])]) -> Vec<String>  // chunks like KIND_TEMP_IS
pub fn decode(chunks: &[String]) -> Option<Vec<(u32, [u8; 125])>>
pub fn reasserted(off_from_batch: bool, on_same_frame: bool) -> bool
```

### `crates/unseamless-coop/src/world_mirror.rs` (new; `mod world_mirror;` in `lib.rs`, its `tick()` appended to `features/session_actions.rs` `module_ticks`)

- Guest: the asks (decision 2), with a 3 s answer wait and up to 3 retries, then a line; the apply (decision 3); the
  first line after the join names every group's on/off set (the direct read of the missing flag).
- Host: answers, then re-reads the asked groups every 0.5 s and pushes the changed bits (at most every 0.5 s per
  guest); forgets a guest at session end or its leave.
- Presence diff (log only): the host sends, with each answer, its current generation's character and asset enables for
  the guest's blocks (from draw_watch); 10 s after a mirror the guest logs each one shown on the host and hidden here,
  with the deciding event and its flags (at most 20 a load).

### `crates/unseamless-coop/src/flag_sync.rs`

- `note_on`: the re-assert test (decision 5, research 6) before it counts a second on.
- The transient file: `transient-flags-2.txt` (seeded from `TRANSIENT_SEED`); the old `transient-flags.txt` is renamed
  aside once (`transient-flags.old.txt`) with one line naming its entry count.
- A pub `set_flag_quiet_view(id, on)` (the existing quiet setter, restricted to mode 1 and a per-world node) for the
  mirror; a new read-only `own_script_set_since_load(id)` (build 23's `LocalChanges.by_script` keeps each own-script change's
  time, but `own_scripts_lately` answers only within `LOCAL_HOLD` 90 s; this one compares it with the last load end) and
  the existing `changed_here_lately(id)` made `pub(crate)`.
- The progress dispatch gains the arms for kinds 54-56 (append-only table).

### `crates/unseamless-coop/src/draw_watch.rs`

- A byte-checked hook on the bank-2004 handler (research 4) logging 2004[5] (character enable) on both games, inside
  `DRAW_LOG_MAX`; the enables of the current generation kept for the presence diff.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `WorldMirror` (173), `PresenceDiff` (174); `LIVE_NAMES`:
  - `("world_mirror", "a guest's view of the host's world gets the host's NPC spot flags (each loaded block's x9xxx group) and the NPC quest blocks 3100-4999, which the game never sends, so NPC setup events show the host's NPCs; nothing goes into the guest's own save (world_mirror.rs, flag_sync.rs)")`
  - `("presence_diff", "probe: character enables logged on both games; 10 s after a mirror the guest names every character or asset the host shows and it hides, with the deciding event (world_mirror.rs, draw_watch.rs)")`
  `LIVE_ON` two `true`; `LIVE_FILE_STAMP` -> `"[defaults 2026-12-07o]"`.

### `scripts/port/check-source.cjs`

- The bank-2004 handler's prologue.

### `docs/PORT-2.7.2.0.md`

- Item 133: the per-world group facts, the digit-9 gap of 0x1A, the mirror, the learner fix; the open "late-joining
  guest catching up" item of the flag-sharing table (items 23, 54, 64-66, 92) updated.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `world_mirror` | 173 | on | behaviour | no mirror (build 23); the learner fix and the new transient file stay (they only stop a wrong entry) |
| `presence_diff` | 174 | on | probe | no 2004[5] lines and no diff |

Stamp: `[defaults 2026-12-07o]` (both). Progress kinds 54-56.

## Log lines

- Host: `world_mirror: sent groups [10009, ...] ({n} on) to {peer} - {join|load|reset|ask|change}`
- Guest: `world_mirror: group {g} node per-world - on [..] off [..]; skipped own-script {k}, recent {r}, loot {l},
  kept {c}, not-per-world {g}`
- `world_mirror: no answer from the host after 3 tries ({groups})` / `... group {g} node missing or not per-world -
  skipped`
- `draw_watch: L{x} g{n} 2004[5] event {e} slot {s} chr {c} -> {on|off}`
- `presence_diff: chr|asset {x} shown by event {e} on the host, hidden here ({e}'s flags: ..)` (20 a load)
- `flag_sync: flag {n} re-asserted (batch off + on in one frame) - not counted` (cap 50) / `flag_sync: the old transient
  file was set aside ({n} entries); learning again in transient-flags-2.txt`

## Failure paths (what the player sees)

- No answer: the guest keeps build 23's view (the NPC missing); the line says so.
- A group node not per-world (research 1 wrong for a block): skipped, logged; build 23 for that block.
- Leaving the session: the mirror stops; mode 0 drops the per-world buffers by itself.
- An older peer: build 23 logs unknown kinds 54-56 and ignores them.

## Tests

`unseamless_core::world_mirror::tests`: `spot_group_of_legacy_overworld_and_dlc_blocks`, `diff_only_changed_bits`,
`never_mirrored_table` (own script, recent, loot, kept, not per-world), `encode_decode_round_trip`,
`reasserted_is_not_a_second_on`.
`flag_sync::tests`: `the_old_transient_file_is_set_aside`, `note_on_skips_a_same_frame_reassert`.
`solo_rules::live_default_tests`: 173-174 on, stamp `[defaults 2026-12-07o]`, end pinned at 174.

## Proof from normal play (no test sheet)

- Any session in a legacy dungeon or a region with NPCs: the guest's first mirror line names group 10009 (or the
  block's) with its on bits; at Stormveil, `draw_watch: ... 2005[3] event 10003700 ... args 10001700,1` follows on the
  guest, and the owner reports the guest saw and talked to Gostoc.
- Melina's Roundtable offer at a Stormveil grace is no longer replayed on a guest whose host has 10009655 on (spec 07's
  invitation line shows 10009655 = 1 in the guest's view).
- presence_diff lines (if any) name every NPC still missing and its event.

## Still unknown

- Where the digit-9 groups live on a guest (research 1) and whether per-world block buffers survive a load.
- Which other NPC setup events read families outside the mirrored ones (presence_diff answers).
- Whether a guest-started Gostoc talk drives his gate event (10003737 is own-world on a guest); the host's gate lines
  after a guest talk answer it.
- Gostoc's second spot (10000706) hidden for the guest is inferred only (3269 never arrived).

## Implementation notes

Built 2026-12-07 in the par24 copy, NOT run in game (PORT item 133). Research answers 1-8 are in PORT item 133; no stop
rule applied (the mirror, the 2004 hook and presence_diff are all built). Where the code and this spec differ, the
code's facts won:

- Switch indices and stamp: in the copy `world_mirror` and `presence_diff` are the last two entries after
  `rejoin_retry` (indices 158 and 159, `LIVE_NAMES`/`LIVE_ON` 160) under `[defaults 2026-12-07h]`, not 173/174 and
  `o`; the merge assigns the final ones. Their test (`world_mirror_and_presence_diff_end_the_table`) pins them by
  adjacency and the table's end; `rejoin_retry_ends_the_table` keeps only its own index.
- "Recent": build 23's `changed_here_lately` answers within `LOCAL_HOLD` 90 s, not 5 s; a new
  `flag_sync::changed_here_within(id, RECENT)` (5 s) is used and `changed_here_lately` stays private.
- `own_script_set_since_load` compares the last change by this game's own EVENT scripts (review fix below) with a
  load mark set when the player stops being active (a load) and at every world reset (`world_reset_now`: an instant
  join's and a rest's), not only a load's end, so the setup burst of the scripts' own signals (10009350) counts as this
  game's own. This touches `track_load` and `world_reset_now` (one `mark_load()` call each; no other spec edits them).
- `transient-flags-2.txt` is seeded from `TRANSIENT_SEED` in memory (as build 23); learned entries are written. Review
  fix below: build 23's file is no longer renamed aside unread.
- Melina's grace conversation ids (`GRACE_TALK_IDS`, in the transient seed with `melina_share` on) are treated as
  kept too (`melina_share::mirror_keeps`), next to `keeps_own`'s acceptance Talk flags; group 0 (the main story) is
  never mirrored whatever is asked (`apply_ok`).
- The host answers only spot groups (thousands digit 9, 5+ digits) and the quest groups 3 and 4 of an ask, so an ask
  can never read other families of the host's flags.
- `scripts/port/check-source.cjs` needed no edit: it checks every `*_PROLOGUE` against its `*_OFFSET`, so
  `DRAW_2004_PROLOGUE` is listed and checked by that rule; `hook.rs` `RETN_ARITY` has the 2004 handler's row
  (register arguments only, as the 2005/2006/2012 rows).
- The host's answer ends with a marker chunk (`done.{seq}.{groups}.{name}`, kind 55) so a guest knows its ask was
  answered even when a group could not be read on the host; halves are joined per host send number.
- Asset enables (2005[3]) are kept for the diff by the existing bank 2005 hook whenever `presence_diff` is on, outside
  draw_watch's line cap; character enables only when the 2004 hook is installed (else one line says the diff is
  assets only).
- The guest's loaded blocks come from `instant_join::blocks_now` (behind instant_join's install check); without it the
  ask names the quest groups only (one line).

Review fixes (2026-12-07, second pass in the copy; static and unit tests only, NOT run in game):

- flag_sync ownership: `after_set` and `tick` are byte-identical to build 23 again (07 owns `after_set`, 06 owns
  `tick`). The learner's batch-off record and the new own-event-script record are made in `gate_set_flag` right after
  `temp_note`, from the values it already reads (`before`'s id and old value, the set's value, the return site, the
  tag kind): new `learn_note` (in a session, a real change only, as after_set). "The same frame" is npc_steps' frame
  count (`npc_steps::frame()`, bumped by its own tick, which flag_sync's tick already calls first), so `LEARN_FRAME`
  is gone. flag_sync functions this spec changes: `note_on`, the transient file (`carried`, `carry_old`,
  `with_learned`), `gate_set_flag` (one call), `track_load` and `world_reset_now` (one `mark_load()` each), new
  `learn_note` / `batch_off` / `own_event_set` / `note_event_change` / `set_flag_quiet_view` / `own_script_set_since_load`
  / `changed_here_within` / `in_world_for` / `flag_manager` / `loot_or_shop` / `mirror_kept`, the `LocalChanges.by_event`
  field and the dispatch arms; npc_steps gains `frame()` and `drop_off()`.
- Decision 3, own script vs recent: `own_script_set_since_load` reads a new `LocalChanges.by_event` (event-script
  tag kind 2, not the network receive), not `by_script` (which also holds talk and ObjAct changes). A guest's own talk
  flag is held by the 5 s "recent" rule only, so the host's later quest step (3266 off, 3267 on) still reaches the
  guest's view. Test `only_event_scripts_count_as_own_script`.
- Decision 5, the re-assert is not shared either: `note_on` returns "not shared" for a re-assert (net unchanged), so
  after_set (unchanged) sends no step, no KIND_STORY / KIND_WORLD and starts no settle for it; the batch off npc_steps
  holds for that id is dropped (`npc_steps::drop_off`), so no lone KIND_STORY_OFF goes out two frames later. Build 23
  shared the first re-assert's on the same way the old learner did; this applies whatever `world_mirror` says (the
  learner fix is unswitched by design, decision table).
- Decision 5, the old file: build 23's `transient-flags.txt` (219 ids on the owner's PC, 66 on the second) is read
  once, when `transient-flags-2.txt` does not exist yet, and its entries are copied into it except the NPC quest
  blocks 3000-4999 and the map spot groups (thousands digit 9 of an 8-/10-digit id), the families where re-asserts
  taught it wrongly (10009514, 3269) and which the mirror now carries; the rest (door, arrival and fight state learned
  in runs 32-33) stays learned. The old file stays in place (a rollback to build 23 finds it). Line `flag_sync: the old
  transient file was read once: {k} entries carried into transient-flags-2.txt, {d} left out (..)`. Test
  `the_old_transient_file_is_carried_without_the_npc_groups` (replaces `the_old_transient_file_is_set_aside`).
- Memory checks (world_mirror.rs): no OS ask per frame. The guest's "ready" test reads the flag manager's mode and
  layout as grace_map reads it every frame (pointer check only). The work checks memory through a module `readable`:
  an OS answer is kept per (mode switches, load, generation) key (8192 at most), else the last second's regions,
  else the budgeted `door_watch::readable_now`; over the budget the work waits (`BUSY`): the guest's whole groups queue
  (`pending`, 8 applied a frame, 128 kept), the host's answer is owed to a later frame (`owed`, one per guest), a push
  compares the unread group on a later push, and a per-world tree walk over the budget is not kept.
- presence_diff's keep path (draw_watch.rs): only in a session (`world_mirror::in_session`; offline and after the line
  cap the hooks only call the original again, as build 23); its memory checks keep the pages the OS called readable
  for 10 s per (load, generation) (`keep_readable`), a miss asks within the budget; an event's flag tests are read only
  on a guest, only for an enable that hides something (what the diff names), through the same check, and an
  over-budget read keeps nothing (the next enable tries again). Test `a_check_covers_its_pages`.
- The end marker now carries the count and closes the ask only when that many groups of that host send came whole;
  else one line `world_mirror: answer to ask {seq}: {n} of {m} group(s) did not come whole - asking again` and the ask
  stays open (the 3 s / 3 tries schedule asks again). The join's first-answer lines last until its own complete end
  marker (not "the last group came", which another guest's answer could end). Test `a_lost_half_keeps_the_ask_open`.
- Mixed builds and broadcast: the host sends answers and pushes only while every other player of the session (the
  roster) has asked at least once this session (an older build never asks); one line when it holds an answer for that
  reason. A guest whose host never answered `SILENT_ASKS` (2) asks in a row asks again only at the join and after loads
  (one line). A `Blocks` ask is answered with the groups that guest did not ask for before (the others are pushed when
  they change). Tests `answers_wait_for_every_player_to_have_asked`, `a_silent_host_is_asked_only_at_loads`,
  `a_blocks_ask_is_answered_with_the_new_groups_only`.
- Rejected: "the mirror never checks flag_sync's transient set". This spec's own design (Changed by this plan, 1) says
  the temporary rules do not apply to the mirror: they protect a save, and the mirror writes only the guest's view of
  the host's world. The transient set is exactly where the wrongly learned manager flags live (10009514 on the owner's
  PC), so making it a skip would re-hide Gostoc wherever a manager flag was learned; and a value the guest's own event
  scripts set since the load is already skipped (OwnScript), which covers its own fight and load state such as
  10009614.
- Left open (live run): whether answers and pushes fit the progress channel's resend slots in a long overworld ride
  (the Blocks answers are now only the new groups), and the not_done items above.

**Merged into build 24 (2026-12-07):** `world_mirror` 173 and `presence_diff` 174, stamp `[defaults 2026-12-07o]`;
`world_mirror_and_presence_diff_end_the_table` pins adjacency to `roundtable_trip` and 174. Kinds 54-56 unchanged. The
table's end (184 entries) and the final stamp `[defaults 2026-12-07u]` are pinned by the combat batch's
`parry_claim_watch_sits_after_smooth_enemy`; gates run on the merged tree (PORT item 133).
