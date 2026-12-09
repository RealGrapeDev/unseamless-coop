# 02 - A guest walking up to Margit starts the fight (distance starts by any player)

Date: 2026-12-09 (plan). Labels and clock as in 01.

Source: report "Margit's first encounter never starts when the guest walks in; only the host's body triggers it".

## Goal

Any player who walks within an event's start distance of a boss starts it, as the walker of spec 2026-12-08/04: it
controls and skips the scene; a near partner watches.

## What is true today

- STATIC: event 10002860 starts from 3[3](entity 10000850 = Margit's NPC, entity 10000, 25.0 m) OR'd with 3[23] and
  3[0] on 10000850; then 1003[12] splits host 2002[11] (plays, sends 0x68) and guest 2002[3] (waits). On the host 10000
  is only the host's body. Build 25 left switch 195 `boss_start_distance` reserved (2026-12-08/04 decision 5): no game
  lookup of the other entity was proven.
- LIVE: region starts (3[2]) by guest copies work (10012810 00:43:54, 18002860 00:47:43, 31032810 01:00:01). The distance
  probe logged once at 01:02:10.44 (both players still in m60_41_38) and never again; it logs no copy distance and runs
  on the host only. Both in m10_00 from 01:03:31; nothing about 10002860 until 01:06:09.11 (host 2002[11], 0x68; the
  guest's wait released at 01:06:09.20).
- The guest's walk-in within 25 m comes from the owner's report only (rosters every 30 s).

## Decisions

1. A (preferred): on a guest, the `STORY_DISTANCE_TEST` retn hook in `solo_rules.rs` (`log_story_distance`) reads the
   game's own verdict (this+0x18 bit 0) for a recognised boss start whose 3[3] has 10000 as one entity. On a
   false->true edge it sends progress `DISTANCE_START` (kind 72, id = event, who = entity/radius/load), once per event
   per load. The host accepts when the event is recognised, the sender is a living member whose copy stands in the same
   block, and the host's 10000850 is loaded and alive; it then forces its own 3[3] verdict true on that event's next
   test (boss_start's 3[2] callback pattern, the same host_ready waits and budgets). The guest becomes the walker.
2. B (fallback): the host finds 10000850's ChrIns by entity id in WorldChrMan and compares with each living guest copy
   in the same frame and block (`unseamless_core::nearby`, its non-finite guard). Not a character -> vanilla, logged.
3. C (always): every false->true edge logged with the copy distance and the guest's verdict; a refused start tells the
   guest why through `coop_messages::show`.

## Research before code (PORT item 159)

1. Does the guest's copy of 10002860 reach 3[3] before 1003[12] (instruction 20 vs 28 says yes) and turn true near
   Margit? Prove it with the guest probe in normal play; if no -> B.
2. For B: the ChrIns entity-id field and the block-local frame of boss and guest copies agree. Stop rule: not found or
   frames differ -> vanilla and a log line (no worse than build 25).
3. The meaning of 3[23] and 3[0] (check-source/peek): does a guest hitting Margit already start it?

## Changes

- `crates/unseamless-coop/src/solo_rules.rs`: guest verdict read and edge latch in `log_story_distance`; host forced
  verdict; switch 195 built (`LIVE_NAMES` text no longer "reserved"; `LIVE_ON` stays true; no new index or stamp).
- `crates/unseamless-coop/src/boss_start.rs`: `distance_probe` logs per edge, with copy distance, on both games; accept
  or refuse kind 72.
- `crates/unseamless-core/src/boss_start.rs` (pure): `distance_start_table` rows, `edge_latch`, `accept_distance_word`.

## Live switches

None new: 195 `boss_start_distance` goes from reserved to built (on). 196 `far_boss_on_guest` stays reserved.

## Log lines

- Guest: `boss_start: guest distance test event {E} entity {X} r {R} verdict {V} ({edge|load})`.
- Host: `boss_start: distance word from {peer} for {E}: {accepted|refused (why)}`;
  `boss_start: distance start by {peer}: event {E} copy {D} m from entity {X} (r {R}) - {started|refused (why)}`.

## Failure paths

- Refused: the guest sees why; the host's own walk-in still starts it (build 25).

## Tests

`boss_start::tests`: `a_distance_row_is_recognised`, `one_word_per_edge_per_load`, `a_stale_load_is_refused`.

## Proof from normal play

The next distance-start boss (Margit or another 3[3] start): the guest's edge line, the host's "accepted" and "started",
the scene on the guest with its skip.

## Still unknown

- 3[23]/3[0]'s meaning (research 3); whether every 3[3] start names 10000 as the first or second entity.

## Implementation notes

Built 2026-12-09 (build 26), NOT run in game. PORT item 159. Decision A built; B not built (A is preferred; B only if
normal play shows the guest's verdict never turns true); C built.

- Guest: solo_rules' distance test hook (now installed unless `melina_watch` and `boss_start_distance` are both off at
  start) calls `boss_start::distance_test`; a recognised distance start (`is_distance_start`: bar, AI on, 3[3]) sends
  kind 72 once per event per load on its false->true edge and records the guest's own walk for boss_intro.
- Host: the word is kept 30 s; at the host's own next test of that event it is accepted by `accept_distance_word` (no
  load since, a recognised start, the copy a living member in the event's block, `host_ready`), the verdict written
  true, the guest recorded as the walker; refusals and expired words go back as kind 72 `refused` and are shown to the
  guest with `coop_messages::show`. Deviation: "the host's 10000850 loaded and alive" is the event's own block being
  run by the host plus the start's own defeat-flag test (no entity lookup proven); the host line names blocks, not a
  copy distance.
- A distance start is also kept as a boss start for boss_intro (Margit's 3[2] is asked only after its intro).
- Research 3: 3[23] fits `EcTestChrAiState` by its arguments (INFERRED); open.
- Tests: `a_distance_row_is_recognised`, `one_word_per_edge_per_load`, `a_stale_load_is_refused`; the intro switch test
  now pins 195 built and 196 reserved.
