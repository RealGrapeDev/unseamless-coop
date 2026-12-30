# 08 - A rest lock or a scene wait never outlives its event; a scene that started is never "skipped"

Date: 2026-12-28 (plan). Labels and clocks as in 01.

Source: owner 1 "... However they got stuck in the grace"; the sweep's "The scene was skipped to keep you connected" shown
five times in one evening.

## Goal

Nothing can leave a player sitting in a grace for good, whatever interrupted the scene behind it. No scene that plays is
cut or announced as skipped.

## What is true today

- STATIC (grace talk script 1000, group x23, states 17 and 20): the grace menu, Melina and standing up all wait for event
  flag 9001 to be off, with no other way out. 9001 = "a rest scene runs".
- STATIC (all 587 scripts): 9001 is set by five events and cleared by themselves at their end: 901 (on at instruction 8), 902
  (5), 950 (33, off at 105), 3041 (4, off at 8); 910 (42) leaves it to the load. Common event 50 clears it at a load.
- LIVE: G 22:47:36.37 950 set it, G 38.40 the followed world reset (`0x140589C30`) restarted 950, whose first instruction
  ended it because 951 was already on. Nobody was left to clear 9001. The guest pressed at G 22:48:50 (nothing asked), was
  stuck through Melina's dismissal at 49:11 and until F10 swapped the flag store at 49:32.48; 8 ms later the menu came. 1
  min 56 s.
- STATIC: the reset also never empties the event system's scene wait slot (+0xE0..+0xFC). While it names an event that no
  longer runs, a later 0x68 for ANOTHER event is popped and lost (`0x14058A6B4`), and that event, any boss intro, waits for
  ever. 64 events have a scene instruction.
- LIVE: R5 (229, PORT 175) closed five guest scenes (G 22:42:50, 22:42:57, 22:47:52, 22:54:12, 23:07:51), all in state 0x601
  or 0x621: the FINISH, after they had played. Its "started" test reads bit 0x2, which is off again at the end.

## Why earlier fixes missed it

Nobody had read the grace script, so 9001 was not known as the lock; build 28 lists "what held the guest" as unknown.
Build 27's 8 s safety was disarmed by any scene since the ready word, and the host's own scene arrived after 5.2 s. Our
line "the stored wait matches: the waiting event resumes" checked the slot, not whether the event still runs.

## Decisions

1. **No world reset inside a rest scene's event.** `reset_busy` is also true while the event that turned 9001 on still
   runs past that instruction (`door_watch::current_index`). The reset runs 1 s after, as after any scene.
2. **The lock has an owner.** When 9001 comes on, the running event is noted (`[[0x143D6EC60]+0x120]`, which the event
   update sets around each event): id, block, instance, load. If 9001 is on, no scene is busy, and its owner is gone, or
   was restarted before that instruction, for 1 s: 9001 is cleared once. Not for owner 910, which leaves it on by design,
   and not when no owner was seen.
3. **The wait has an owner.** When the slot names an event that `boss_intro::find_running` does not find for 2 frames, the
   game's own `0x140589040(event system)` empties it (bytes `40 53 48 83 EC 40 48 8B 91 F0 00 00 00`).
4. **R5 closes only a scene that never started**: "bit 0x2 was seen" is kept per scene (reset by SCENE_SEQ and a new play
   request); once seen, R5 is out. A finish wait (+0xBC 0x10 set, no end word) older than 10 s is released with
   `0x140AA7FE0`, with no message to the player: it is over.
5. With 1-3 in the way the 8 s safety of 209 goes (spec 07).

## Changes

- `crates/unseamless-core/src/rest_lock.rs` (new, pure): `defer_reset(owner, index, on_at)`, `clear_lock(view)`,
  `drop_wait(running, frames)`.
- `crates/unseamless-core/src/cutscene.rs`: `StartView` gains `started_seen`; `finish_release(bits, age)`.
- `crates/unseamless-coop/src/rest_lock.rs` (new): the owner note, the clear, the slot; ticked with solo_rules' reset step.
- `crates/unseamless-coop/src/flag_sync.rs`: `gate_set_flag` reports 9001 coming on (one compare).
- `crates/unseamless-coop/src/solo_rules.rs`: `reset_busy`; the switch; 229's text.
- `crates/unseamless-coop/src/cutscene_watch.rs`: decision 4; the "event resumes" line checks `find_running`.

## Live switches

`rest_lock_guard`, 250, on (decisions 1-3); off: build 27. 229 `cutscene_start_stall` keeps index and default with
decision 4's rule. Stamp `[defaults 2026-12-28h]`.

## State, lifecycle, failure paths

- The owner is dropped at a load (event 50 clears the flag) and at the switch home (whose reset restarts the own events).
- Both games and solo in a session; outside a session nothing is watched.
- The current-event pointer unreadable: no owner, no clear (the game's behaviour), decision 1 still defers by the scene.
- Link lost while an event waits for the host's 0x68: today's end-wait rules; decision 3 cleans the slot once the event
  ends or restarts.
- Mixed builds: local to each game.

## Log lines

- `rest_lock: 9001 on by event {id} (instruction {n})` / `off by {id}`.
- `rest_lock: world reset deferred, event {id} runs its rest scene`.
- `rest_lock: 9001 on with no owner for 1 s - cleared (event {id} was restarted)`: should not appear with spec 07; if it
  does, the clean exit worked.
- `cutscene: scene wait of event {id} emptied (it no longer runs)`.
- `cutscene: finish wait {s} s released`.

## Tests

`rest_lock::tests`: `a_running_rest_event_defers_the_reset`, `an_orphaned_lock_clears_after_a_second`, `never_while_the_
owner_runs`, `910_keeps_its_lock`, `no_owner_no_clear`; `cutscene::tests`: `a_started_scene_is_never_a_start_stall` (states
0x601, 0x621, 0x401), `a_finish_wait_is_released_after_10_s`.

## Research before code (PORT item 193)

- R1: `[event system +0x120]` is set (`0x140584172`) and cleared (`0x1405843A6`) in the event update: read for this plan.
  Confirm that a 2003[66] runs inside that window (the instruction dispatcher `0x140569040` is called from it).
- R2: `0x140589040` takes the event system alone and only empties the slot.

## Still open (seen in the same sweep, not this spec)

- NPC steps that test 9000 ON in the host's world ("when the player rests": 10003701, 11003710, 11053730, 1036483700,
  1039403710, 1039513700) advance only with the host's own rest. The flag test `0x14057C4C0` is very hot: measure first,
  its own spec later.

## Implementation notes

Built 2026-12-28 (PORT item 193). Nothing has run in the game.

- **R1, R2.** Confirmed as written.
- **Decision 2.** The owner is the event's id and key, not its address: the reset builds a new object, sometimes at the same place.
  "Restarted before that instruction" is the position the new one is at. An event list or a position that cannot be read counts as
  "still there". The load and the end of the session forget the owner.
- **Decision 1** also holds for 910 while it runs; only the clear leaves it out.
- **Decision 3** goes one step further than "not found": an event that was restarted is found again, but waits for something else.
  Its wait byte (+0xE8, set by the scene handler with the wait, cleared when the wait passes) tells. Without this a stale wait could
  have swallowed the scene of the very boss it names.
- **Decision 4.** "Started" is read from the scene object (+0x130 bit 1) and kept per object; a queued scene follows another without
  the playing bit going off, so the play count alone was not enough. For a scene of the player's own the host's end is not asked.
- **Lines** as in the spec; the lock's clear is a warning, as it should not happen any more.

### Review (2026-12-28)

- **Decision 1 holds for the host's reset after a guest's join in place too.** It ran at once, whatever the host was in. It waits
  with a rest's reset now (`solo_rules::join_reset`) and the join stays open until it ran. The guest's own side needs nothing: its
  reset belongs to the switch into the other world, whose flags replace the lock.
