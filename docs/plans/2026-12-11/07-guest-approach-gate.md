# 07. The guest's walk opens Gostoc's gate in the host's world (item 8)

## Facts

- The gate opens from event 10003734 in m10_00 (Stormveil, block 0xa000000), dumped by door_watch on both games (host
  22:41:32, guest 22:41:50). One condition group: flag 3263 off, 10009397 on (talked to Gostoc), 10009374 off, 4[0] on
  10000651, 3[2] "entity 10000 inside region 10002710, count 1", 4[3] "entity 10000 chr type 0, count == 1", 10009377
  off; then 2003[69] sets 10009374 and the event ends.
- Entity 10000 is each game's own player. The host's copy of the event tests only the host's body. The guest's copy can
  never pass: its 4[3] reads the guest's own type 1 (solo_rules line at G 22:41:51.39: vanilla 0).
- The guest talked to Gostoc at G 23:03:47.49; the host had 10009397 from flag_sync at H 23:03:39.76. No 10009374 was
  seen on either game afterwards.
- The host's region hook already asks the guest's copy for boss starts and is proven live (H 22:42:24.75, 23:00:03.51,
  23:07:24.75 "peer copy ... inside ... - started"), but 10003734 has no boss bar, so it is kept as "not a boss start".
- Everything else in the group is a flag, a character's alive state or the host's own type (0, passes wherever the host
  stands): none of it needs the host near the gate. The host's m10_00 must be loaded for the event to run at all.

## The change

- `unseamless_core::boss_start::shared_approach(id, ids)`: on the allowlist `SHARED_APPROACH` = [10003734], with a 3[2]
  and a 4[3] and not a boss start. `ask(...)`'s boss-start argument now means "boss start or shared approach".
- In the host's region hook, a test the host's own body failed of an allowlisted event kept as "not a boss start", whose
  list has that shape (read once per id), asks every living copy with the game's own containment helper. A copy inside,
  in the event's block (`approach_in_block`: the copy's character block by map; unreadable falls back to the region
  test itself), with the host loaded and no cutscene for 1 s (`approach_ready`), makes the verdict true. The game's own
  group then decides the rest and sets 10009374. No boss_intro call, no walker, no host-follows mark, no join/death/hold
  waits.
- Lines (own budget, each once per event per load): `boss_start: approach event 10003734 region 10002710: peer copy X
  inside - opened in the host's world (copy block .. by chr|position, event block ..)`; also "not opened
  (guest_approach_triggers off)", "inside but its block .. is not the event's block .. - not opened", "waits: the host
  is ..", "unreadable". With boss_start_any_player off at start the hook is not installed and one install line says the
  approach path is off too.

## Only logging

- Both games: flags 10009374 and 10009377 once a second while this game's player is in block 0xa000000, a line per
  change (`boss_start: approach flags in block 0xa000000 (host|guest): ...`).
- The guest: the first time in each load its own body is inside an allowlisted approach's region.

## Unknown

- Whether the guest's own world opens its gate: 10009374 is a digit-9 map flag the 0x1A packet does not carry, and this
  build neither forces the guest's 4[3] nor sets 10009374 on the guest. The guest's flag line answers it.
- Whether a copy's character block is set inside Stormveil (the line names the source used).

## Switch

246 `guest_approach_triggers`, on. Off = build 27 (only the host's body opens the gate). Needs `boss_start_any_player`
at start (the hook).
