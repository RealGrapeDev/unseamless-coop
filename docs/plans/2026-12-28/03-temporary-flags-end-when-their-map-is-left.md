# 03 - A guest's temporary map flags live and end with the map, as in single player

Date: 2026-12-28 (plan). Labels and clocks as in 01.

Source: owner 7 "The guest got the roundtable grace bug again ... prompted to sit at the lost table of grace ... had to be
in a precise location ... after we went to the roundtable for the first time."

## Goal

A guest's grace is always the grace it stands at. More generally: no state of a map the guest is not in (prompts, boss
fights, lifts, NPC spots) follows the guest around.

## What is true today

- STATIC (talk script 1000, common to all graces): the prompt is chosen by event flag 11102790. Off: action button rows
  6100/6101 (radius 1.5 m, height -2.25..+0.75 m). On: 6102/6103, "Rest at table of lost grace", radius 5.25 m but a height
  window of 0.05..0.65 m, and the script also asks for an angle under 45 degrees. That is the "precise location".
- STATIC: the flag means "this player is in the Roundtable". Event 11100790 (m11_10) sets it: end if not the own world, a
  networked set (2003[69]). No script of the 587 turns it off.
- STATIC: ending it is the GAME's job. Flags whose thousands digit is 2, 3 or 5 are temporary: zeroed for a block when it
  unloads (`0x1405FCC80` -> `0x1405D2F40`) and all of them at a load before the scripts start (`0x1406205B0` ->
  `0x1405D2E90`). Both do nothing while flag manager +0x7C is set. `0x1405D20C0` (mode switch) sets +0x7C for any mode
  but the own world; `0x1405D2AE0` clears it only in mode 0. So a guest NEVER ends a temporary flag. In the original a
  guest never leaves the host's map; ours travels, reloads and stands in other maps than the host.
- LIVE: G 22:58:06.34 the flag comes on by the game's own sync while the guest stands in Stormveil and the host is at the
  Table: 95 s before the guest's own visit. It survives five full loads. Presses fail at 0.1-0.7 m; the ones that work fit
  row 6102 (one at 4.57 m). G 23:07:06.10 a followed world reset finally has room in its limit of 56 and clears it; the
  next press works. The host never has the problem.
- Correction to the investigation: the failing presses at G 23:02:01-10 stood under spec 02's lock as well (the kill at
  23:01:51 took the helper branch), so they prove neither cause alone.

## Why earlier fixes missed it

Build 26 (217) assumed that the Table's own grace 11101950 was prompting; that script does not even run outside m11_10.
The probe logged the distance but not the button row, which was the answer. `reset_temp_flags` knew guests keep stale
flags but works only at a rest, for the 56 newest, and never for digit 3. Build 28 blamed Melina: the fault outlives five
loads that rebuild her.

## Decisions

RULE: on a guest a temporary flag of a map block is on only while that block is loaded here (as in single player), and
takes the host's value when it loads. Never lift +0x7C or call the game's clears while in the host's world: they zero the
own array, not the per-world buffers a guest reads.

1. **Incoming.** `temp_flags::received(id, on, loaded, host_block)`: an "on" for a temporary flag of a block NOT loaded
   here, when the host stands in that block's map, becomes off (`gate_set_flag` passes state 0 to the original, so no
   caller or list contract changes). A cross-map set (the host is elsewhere: 26 script lines do this), an unknown block
   or an unreadable block list: applied. The same rule in flag_sync's own apply of shared map flags.
2. **Leaving.** When a block leaves the loaded list, its on flags of digits 2, 3 and 5 are turned off here, quietly
   (no packet, no own-save write). Same for a block the HOST just left (its own game cleared it) that is not loaded here.
3. **Loading.** At this game's own load end, every on temporary flag of a block that is not loaded is turned off (what
   `0x1405D2E90` does for the host). Correction to the investigator's sweep: between loads only blocks that LEFT are
   swept, not every unloaded block, or decision 1's cross-map sets would be wiped at the next streaming step.
4. **Arriving.** For blocks that just loaded, world_mirror asks the host at once (not after its 2 s settle) for digits 2
   and 5 besides 9. The guest applies only flags that are ON there and that its own scripts have not set since the load.
   This brings the Table's prompt back at the Table, and running fights.
5. **Alone in such a map.** When a guest's own-world END test at instruction 0 is about to end an event whose whole rest is
   "set one temporary flag of my own map on, end", that flag is set for this game only. A shape, not an id; in the 587
   scripts only 11100790 has it. Decision 2 takes it away again.
6. **Home.** In `instant_leave::switch_home`, after "flag world mode" 0: call `0x1405D2AE0(flagman)` as the game's load
   does, then the game's own `0x1405D2F40(flagman, &block)` for each block that was loaded at the join and is not now.
   Without it the OWN world also stops ending flags until the next load.

## Changes

- `crates/unseamless-core/src/temp_flags.rs` (new, pure): `is_temp`, `block_of` (8 digits -> mAA_BB; 10XXZZ#### -> m60;
  20XXZZ#### -> m61; else None; shares `wipe::flag_in_block`'s arithmetic, which gains area 61), `received`, `left`,
  `arrived`, `presence_shape(ins)`.
- `crates/unseamless-coop/src/temp_life.rs` (new, game thread): the block lists (`solo_rules::loaded_blocks_cached`, made
  pub(crate), 250 ms), the sweeps, the presence set. Reads through world_mirror's group reader; writes with
  `set_flag_quiet_view` (digits 2, 5: per-world buffers) and `set_flag_quiet` (digit 3: own array).
- `crates/unseamless-coop/src/flag_sync.rs`: `gate_set_flag` (existing hook `0x1405D3410`) before the original, only for
  callers in `RET_NET_RECEIVED`; the shared-flag apply; `reset_temp_flags` stays for loaded blocks.
- `crates/unseamless-coop/src/world_mirror.rs`: `answers()` allows digits 2 and 5; arrival asks; the apply rule.
- `crates/unseamless-coop/src/solo_rules.rs`: decision 5 in `log_my_world_now`; 217's text corrected; the grace probe
  prints the row argument of env 56 and flag 11102790.
- `crates/unseamless-coop/src/instant_leave.rs`: decision 6. Bytes: `0x1405D2AE0` = `83 79 78 00 75 04 C6 41 7C 00 C3`;
  `0x1405D2F40` = `40 53 41 56 48 83 EC 48 80 79 7C 00 48 8B DA 4C`.

## Live switch

`temp_flags_follow_map`, 242, on; off: build 27 (flags stay until a followed reset). Stamp `[defaults 2026-12-28c]`.

## State, lifecycle, failure paths

- State: last loaded list, the host's block, reset at session end and at the switch home. Runs only in the world, not
  loading, not joining, list not empty.
- Flags of LOADED blocks are never touched: a death or a reload in the same map keeps today's behaviour.
- Link lost: the mode switch drops the guest's whole view; the own save is never written.
- Block list or bytes unreadable: that part stands down, one line, build 27 behaviour.
- Mixed builds: a build 27 host does not answer digits 2 and 5; the flags stay off and the guest's own scripts set theirs.
  No new message kind. A build 27 guest is as before.

## Log lines

- `temp_flags: {id} from the host refused, block {b} not loaded here` (20 a load).
- `temp_flags: left block {b}, cleared {n} [ids]` / `load end: cleared {n} of unloaded blocks`.
- `temp_flags: presence flag {id} set for this game (block {b})`.
- `grace_gate: press ... row {6101}, flag 11102790 {on|off}, lock {0|1}, answer {a}`.

## Tests

`temp_flags::tests`: `an_on_flag_of_an_unloaded_map_the_host_is_in_is_refused`, `a_cross_map_set_is_kept`,
`unknown_blocks_are_left_alone`, `only_blocks_that_left_are_swept_between_loads`, `a_load_clears_every_unloaded_block`,
`block_of_m10_m11_10_m60_m61_and_twelve_digit_ids`, `the_presence_shape_is_11100790s_and_not_10000762s`.

## Research before code (PORT item 188)

- R1: grep the decode for READS of a digit 2/3/5 flag of another map. Only the 26 sets were counted. A script that needs a
  flag of a map the guest left (the common grace script reads 40, e.g. 11002740) reads it off in single player too after
  a load; list any that would differ from the host in the same moment and let decision 4 ask for that block as well.
- R2: that a host in the Table sends 11102790 before the guest's arrival ask is answered (order only; the ask covers it).

## Still unknown

- One failed press at G 22:52:31 (0.4 m, flag not yet on, 1.3 s after a Melina dismissal, not retried).
- Disproof line: answer 0 with flag 11102790 off, lock 0, within 1.5 m.

## Implementation notes

Built 2026-12-28, not run in game (PORT item 188).

- R1: no script that runs on a guest needs a flag of a map it left: every common event that reads one ends at instruction 0 in
  another's world; the rest are neighbouring tiles or read it off in single player too. No extra block is asked for.
- R2: holds.
- Decision 1: the host's place reaches this game a moment after its flags (the flag is set while the host still loads). So a
  change of the host's place sweeps the maps it left AND the ones it entered, when not loaded here. Its place is the block in the boss
  start list (kind 65), else a place message under 60 s old, else the last one, else the lobby's place at the join.
  "In that map" counts the eight neighbouring tiles in the open world. The answers about a block this game claimed are never
  refused.
- Decision 4: a separate ask with the existing kind and `blocks` as its reason; it repeats the groups the host pushes, so an
  older host goes on pushing them. The host leaves out temporary groups with nothing on.
  A map that was loaded before a load and is loaded again after it (a death, a reload in place) is not asked for: its flags stay
  as they are, and a lost fight's flags that the host has not reset yet cannot come back.
- Decision 5: the flag is set on the next frame in which the map is loaded; a reset's answer from the host leaves it on.
- Decision 6: the maps loaded at the join are known for a join in place only; the maps seen since are ended too (digit 3 lives
  in the own array).
- `block_of_m10_m11_10_m60_m61_and_twelve_digit_ids` is `.._and_ten_digit_ids`: a flag id is 32 bits wide.
- `wipe::flag_in_block` now matches small tiles only (a larger tile's grid numbers name other places).
