# 03 - A guest's walk-in on Margit: read the copy's block from a field the game keeps

Date: 2026-12-09 (plan). Labels and clock as in 01 (guest about H + 4.6 s here).

Source: report "the guest walked in on Margit, refused as elsewhere; the fight started only when the host walked in"
(build 26 spec 02, switch 195 `boss_start_distance`).

## Goal

The guest's walk-in starts the fight on the host, with the guest as the walker, as 2026-12-09/02 planned.

## What is true today

- LIVE: G 04:58:22.836 guest verdict 1 in block 0xa000000, sent; H 04:58:18.247 "copy in block 0xffffffff (event block
  0xa000000 ... its word ... block 0xa000000) - refused (the walker's copy is in another map block)". Again at H
  04:59:34.488. The host walked in at H 04:59:43.20.
- CODE: `boss_start.rs copy_place()` reads PlayerIns.current_block_id of the guest's copy; the game keeps it only for the
  main player (the host's own read is 0xa010000), so a copy reads 0xffffffff -> same_block Some(false) -> OtherBlock.
- LIVE: `horse_watch` reads ChrIns.block_id of the guest's copy and gets real values in the open world.
- CODE: the same wrong field in `boss_rules partner_copy_block` (why the 05:02:36 hold line says "copy chunk ?") and
  `sign_watch`'s copy read.
- LIVE: after a refusal the guest's latch stays spent for that load (G 04:59:08 "already sent this load").

## Decisions

1. One helper `copy_block(chr)`: ChrIns.block_id, else block_id_override, else block_origin; 0 and 0xffffffff are
   unreadable. Compare with the event block by map (`unseamless_core::nearby::same_chunk`), not raw equality.
2. Unreadable is not "another block": with the copy alive at load status 4, use the guest's own word block; log the
   source. Both missing -> the copy's position against the event's region (10000850).
3. The same helper in `boss_rules partner_copy_block` and `sign_watch`.
4. Guest: a host refusal re-arms that event's latch, so the next false -> true edge sends again in the same load.

## Research before code (PORT item 172)

1. ChrIns.block_id / block_id_override of a remote copy inside a legacy dungeon (m10): a one-load host probe line (the
   probe ships either way).
2. `same_chunk` accepts a large-tile id against an m60 event block; an m10 copy reads 0x0a000000.
Stop rule: if no field is ever set inside m10, decision 2 alone (the word block), which is the same trust the region
starts already give the guest.

## Changes

- `crates/unseamless-coop/src/boss_start.rs`: `copy_block`, the unreadable path, the source log.
- `crates/unseamless-coop/src/boss_rules.rs`, `sign_watch.rs`: use the helper.
- Guest side of `boss_start.rs`: re-arm on refusal.
- `crates/unseamless-core/src/` (pure, the distance-word module): `accept_distance_word` takes `Option<u32>` copy block.

## Live switches

None new. 195 stays on (the fix is in its own code; with the refusal, the outcome was build 25's).

## Log lines

- Host, on every kind 72 word and at fight start: `boss_start: copy place of {peer}: current_block_id {:#x} chr block
  {:#x} override {:#x} origin {:#x} status {s} alive {y/n} -> used {field|word} {:#x}`.
- Guest: `boss_start: refusal re-armed {event}`.

## Failure paths

- A word from a guest really elsewhere with an unreadable copy: accepted on the word; the guest's own test said within
  25 m of its own event, so the walker rule holds.

## Tests

`accept_distance_word` with an unreadable copy block and a word block equal to the event block -> Ok(true); a readable
other-map block -> refused; a large-tile id against the m60 block -> same map.

## Proof from normal play

The next guest walk-in on any distance-start boss: "copy place ... used chr|word", then the host's "started".

## Still unknown

- Whether the copy fields are set in m10 (the probe answers).

## Implementation notes

Built 2026-12-09, NOT run in game (PORT item 172). Switch 195 `boss_start_distance` kept (no new index, no stamp).

- Research: R1 is the probe line (ships); R2 by the code: `same_chunk` needs one scale, so a large-tile copy id never
  matched a small-tile event block. New core `nearby::same_place` (one chunk, or a larger tile of the area holding the
  smaller one or a neighbour). Stop rule not needed (the word fallback is built).
- core `boss_start.rs`: `copy_block_of`, `CopyPlace` (`at_event` chr -> word -> position, `needs_position`,
  `near_by_position`, slack 5 m), `PlaceSource`, `accept_distance_word(.., place: CopyPlace, ..)`, `DistanceLatch::rearm`.
- coop `boss_start.rs`: `CopyBlock` / `copy_block` (the one helper), `copy_place` with the fields, status and physics
  position, `with_entity` / `entity_position` (both blocks unreadable: the copy within the radius of the test's other
  entity), the probe line on every word and at the start or refusal (not on wait frames), the guest's re-arm.
- `boss_rules::partner_copy_block` and `sign_watch::others_text` use the helper (`same_place`; others_text measures
  physics positions, since `block_position` is a main-player field too).
- Deviation: "the event's region" in decision 2 is the distance test's other entity (Margit's 10000850), compared by
  physics position. Wire format unchanged.
- Tests: `an_unreadable_copy_block_falls_back_to_the_word`, `the_copy_block_fields_in_order`,
  `a_refusal_rearms_the_latch`, `a_stale_load_is_refused`, `a_large_tile_holds_its_small_tiles`.
