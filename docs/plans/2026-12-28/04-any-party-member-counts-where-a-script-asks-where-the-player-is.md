# 04 - Where a world script asks "where is the player", any party member counts (gates, boss starts, ambushes)

Date: 2026-12-28 (plan). Labels and clocks as in 01.

Source: owner 8 "The guest walking up to the gate after talking to Gostoc does not open the door. The host has to walk
up." and "if we allegedly properly fixed the boss not starting ... why is the gate not opening ... an oversight missing an
event or world script."

## Goal

One rule for every map: what a script does to the WORLD when the player walks somewhere happens when anyone in the party
walks there. What it does to the PLAYER stays with that player.

## What is true today

- STATIC, the gate: event 10003726 (m10_00). Instruction 0 is 1003[14], "end if not my world", so the guest's copy is dead
  from the start. The host's copy waits for "entity 10000 inside region 10000755" and flags 3260 on, 3261 off, 10002731 on,
  10009354 and 10009355 off, then sets 10009500 (2003[69]). Gostoc's talk script then sets 10009355 and event 10002500
  opens the gate in both worlds (10000500, assets 10001500/10001501).
- STATIC: 10000 is resolved (`0x1405EF480`) to this game's own main player. Neither game ever asks about the guest's body.
- LIVE: all flags were in place on the host 28 s earlier; the guest stood inside the region at H 23:04:13.45 with the host
  outside; nothing happened. H 23:04:16.964 the host arrives: 10009500, +16 ms 10009355, +22 ms the gate.
- STATIC, why it looks random: the game shares event waits itself. When an event's main wait passes locally, message 0x31
  (`0x140585050`, from the event update `0x140584050`) makes the other game's copy at the same step pass too
  (`0x140584FA0`). That works only for events that run on BOTH games. Events guarded by "my world" (1003[14], or 3[26]
  with the place test) or by "player type 0 only" are outside it: that is the class.
- STATIC + LIVE, a second hole we made: `no_coop_phantoms` answers "not type 1" also for the guest's OWN entity 10000.
  Enemy wake-ups and ambushes (90005200-90005261 and others; 337 event definitions, 5,687 started instances) ask "type 0
  or 17 or 1" in one OR group because the game WANTS a phantom to trigger them. With our answer a type-1 guest passes none
  and sends no 0x31. LIVE 2026-12-10: 21 of 21 paired wake-up flags came host first; 2026-12-09, while the guest's type
  read 0, ten came guest first. Checked for this plan: none of the 337 places a fog, plays a scene or warps; the phantom
  fogs (9005811-9005813) ask type 1 alone and stay suppressed.
- STATIC: the boss rule itself misses three bosses (31102810, 31152810, 31212810): a boss bar and "10000 inside" in the
  own world, but no 2004[1].
- LIVE: 10009500 reached the guest 20 s late (G 23:04:44.84): the game's flag sync carries only digits 2, 3 and 5, and ours
  waits WORLD_SETTLE (20 s) before it sends another map-block flag.

## Why earlier fixes missed it

Builds 25-27 answered the place question only in scripts recognised as boss starts: a rule for one use of the mechanism.
Nobody could read the scripts as a whole, so each fix began at the one event seen in a log. Build 28 took event 10003734,
a trap more than 100 m away (region 10002710), and hard-coded it; it would not have opened the gate.

## Decisions

1. **`party_place` (host; and the "all outside" half on both games).** After the game's own answer to a place test of
   entity 10000 in a party event:
   - "inside" answered no: yes if any living copy is inside;
   - "outside" answered yes: no if any living copy is inside (outside then means everybody is out).
   Both directions ship together: an invasion a guest starts (90005790) would else be ended at once by 90005793.
2. **Which events**, decided once per event id from its own instruction list (words overwritten by event parameters are
   ignored: 90005600 carries a default 10000 there):
   - PERSONAL, never: an effect names 10000 literally; a scene, camera, warp, item gift, message or tutorial (2002, 2008,
     2003[4] [14] [23] [24] [36] [43], 2007[1] [4] [14] [15], 2012[8]); a test of the player's own effect, HP, ride state,
     item or action button in the same group; a fog script (2009[6], 2009[8]).
   - PARTY on the host: guarded by 1003[14] (state 1), by 3[26] (own world) in the group of the place test, or asking the
     own type 0 alone.
   - PARTY-OUT on both games: no such guard, an outside test, and the event's sync bit (+0x3C bit 1) on.
   - else GAME: message 0x31 already shares it.
   Counts over the 587 files: party 334 instances / 112 scripts, party-out 17 / 14, boss 130 / 121 bar scripts.
3. **Boss starts become the "boss" class of the same rule**: 2003[11] plus an inside test of 10000 (the 2004[1] condition
   goes; three bosses come in). They keep `host_ready`, the walker record and the pull-in. Distance starts (Margit's
   10002860) ask the copy's own place directly; the kind 72 word, its refusals, the latch and the map-block compare that
   broke build 26 are removed. A word from an older guest is ignored.
4. **When the host may be answered for**: a party script needs the host loaded and no guest join open; a dead or
   watching host does not block a gate. A boss start and a "type 0 only" script (7 of them, among them 10003734 whose
   follow-up scene moves every player) take the full `host_ready` waits.
5. **`guest_own_type`**: for entity 10000 on a guest, an event that asks both type 0 and type 1 gets the game's own answer.
   An event with an action button that asks type 0 and not type 1 (90005502, 90015502: 9 instances) gets "yes" for type 0.
   Everything else keeps `no_coop_phantoms`.
6. **`networked_flags_now`**: a networked set (return sites 0x56D262, 0x56D3FC) of a map-block flag whose digit the game's
   own sync does not carry is sent at the change, on and off, outside the settle window after a load or a reset. Plain
   sets (2003[66]) keep the 20 s path; NPC step groups stay with npc_steps. For the gate this is the second leg: when the
   host is too far for its own Gostoc to run his talk script, the guest's Gostoc sees 10009500 at once and sets 10009355,
   which story flag sync already shares both ways.

## Changes

- `crates/unseamless-core/src/party_place.rs` (new, pure): `classify(ins, params) -> Class`, `answer(test, copies) ->
  Option<bool>`, `may_answer(class, host_view)`. `boss_start::is_boss_start` folds in; `DistanceLatch`, `CopyPlace`,
  `PlaceSource` and the refusal enum go with their tests. fog_rules' parameter entries are reused.
- `crates/unseamless-coop/src/party_view.rs` (new): the ONE layer that answers a script's question about entity 10000 for
  the party (this spec: place; spec 05: dead and HP). It owns the hooks:
  - `0x140582390` region test (existing hook moves here from boss_start.rs), event in r8;
  - `0x14057B770` distance test (existing, solo_rules), bytes `40 53 48 83 EC 20 48 8B D9 E8 72 FF FF FF`;
  - NEW `0x140582070`, the immediate region test of 1003[200-202] (30 instances: 18002411, 1035502840, 10003711 ...), bytes
    `48 8B C4 55 41 56 41 57 48 8B EC 48 81 EC 80 00 00 00`. CORRECTION: it takes SIX arguments, not four: rcx event,
    rdx &entity, r8 &region, r9b side, then on the stack an f32 count (+0x28 at entry) and a byte "ratio" (+0x30). Use
    `forward_with_stack` with 2 slots and a RETN_ARITY row (6, 6); returns al.
  - Asking a copy: region by `0x1405F21E0(chr, &region)`; distance by `0x1403F0E20(chr, out)` against
    `0x1405EF9A0(out, &entity)`. (Checked: `0x1403F0E20` and the region helper's `0x1403F0F90` both read chr+0x58 through
    `0x1403C7000`.) Copies filtered by the existing `copy_alive`. Lists collected once a frame.
- `crates/unseamless-coop/src/boss_start.rs`: keeps `copy_list`, `in_region` (pub(crate), used by spec 06), `host_ready`
  and the walker record; the distance words, `KIND_DISTANCE_START` sender and `place_probe` go. Kind 72 stays reserved
  in `progress.rs` (read and dropped).
- `crates/unseamless-coop/src/solo_rules.rs`: decision 5 in `gate_chr_type`; switches; 195's text "retired in build 29:
  the host reads the guest's copy itself (party_place)".
- `crates/unseamless-coop/src/flag_sync.rs`: decision 6.

## Live switches

| name | index | default | off means |
| --- | --- | --- | --- |
| `party_place` | 243 | on | only recognised boss starts answer for a copy (161's rule) |
| `guest_own_type` | 244 | on | build 27: the guest's own type 1 reads "no" everywhere |
| `networked_flags_now` | 245 | on | such flags wait 20 s |

161 `boss_start_any_player` keeps its meaning for the boss class. 195 is retired (gates nothing). Stamp
`[defaults 2026-12-28d]`.

## State, lifecycle, failure paths

- Class kept per event id for the session (ids 0 and 50 per load); an unreadable list reads GAME for that load. Nothing is
  stored in the game; the answer is written only into the condition's own verdict bit.
- Guest dies, leaves, link lost: its copy stops counting at the next test.
- Bytes differ: that hook is not placed, one warning, the game's answer. A copy that cannot be read: the game's answer.
- The one-time triggers cannot stick on: with the complement rule a partner who stays near only delays an "everyone left"
  step until it moves or dies.
- Mixed builds: decision 1 needs nothing from the guest (a 27 guest opens the gate on a 29 host). A 29 guest on a 27 host
  still wakes ambushes (decision 5) but opens no gate, and its walk-in on a distance boss waits for the host's body.

## Log lines

- `party_place: event {id} region|distance {r}: peer copy {n} inside, this player outside - answered yes` (once per event
  and load, 40 a load); `... everyone out only when {n} leaves`.
- `party_place: event {id} class {party|party-out|boss|personal|game}` (first ask).
- `solo_rules: own type kept for event {id} (asks types 0 and 1)`.
- `flag_sync: networked flag {id} {on|off} sent at once`.
- Guest: `party_place: host-only event {id} in block {b} ended here; the host does not have this block loaded` (once per
  block and load): the one gap left.

## Tests

`party_place::tests`: `gostocs_gate_is_a_party_event`, `a_default_word_a_parameter_overwrites_is_not_an_effect`,
`scenes_warps_items_and_own_effects_are_personal`, `a_copy_inside_opens_and_keeps_open`, `outside_means_everybody`,
`the_three_bosses_without_ai_on_are_boss_starts`, `evergaols_90005882_stay_the_games`, `a_dead_host_does_not_block_a_gate`,
`type_0_only_waits_for_a_ready_host`; `solo_rules::tests::own_type_kept_only_when_both_are_asked`;
`flag_sync::tests::a_networked_digit_9_flag_goes_at_once`.

## Research before code (PORT item 189)

- R1: dump the class list with the pure classifier over the decode (a test fixture of ids and instruction indexes only)
  and compare with the investigator's sets (`play14/area_triggers/s10.py`); every difference is explained or fixed.
- R2: 2004[49] (13 instances, 4 scripts) is not identified: name it; if it acts on the player, those four are personal.
- R3: the cost: party events asked per frame in Stormveil and Limgrave (copies are read once a frame).

## Still unknown

- A map only the guest has loaded: host-only scripts run nowhere there. Not this gate (the host was in Stormveil). The
  guest's line above shows whether it matters.
- 12 scripts that combine a place with the player's own effect or item, and 33 personal pop-ups, still run for the host
  only. Listed in the README under "Still open".

## Implementation notes

Built 2026-12-28, not run in game (PORT item 189, with the full list of R1).

- R1: `classify` agrees with the investigator's sets on every party-out instance and on all 334 party ones but two, which are boss
  starts now; what it adds is explained there. Final counts: boss 123 scripts, party 336 instances / 110 scripts, with a ready host 8 / 7, party-out 17 / 14.
- R2: 2004[49] is a character's patrol route; it never names the player. The four scripts are party events.
- R3: 23 counted instances in Stormveil, at most 17 in a window of open-world tiles.
- Decision 1: the copies are read at each ask, not once a frame: so few events ask that a kept list saves nothing, and it could
  outlive a copy.
- Decision 2: "own world in the group of the place test" includes a group that one is folded into (0[0]). Own-state tests count
  anywhere in the script, except in a group that also asks for type 2 (an invader).
- Decision 3: a script that starts with 2000[2] 0 is never a boss start (two field bosses' bars, each game's own).
- Decision 4: the waits hold back only "inside". "Not everybody is out" is answered whatever the host does: it starts nothing.
- Decision 5: "my world, or type 1" in one group counts as asking for both (three more scripts).
- Decision 6: a plain flag's off is still not sent. A batch's off waits two frames, in case it is the first half of a step.
- Added: a copy that stands in a dungeon or castle map this game has not loaded has no place here. Nothing says where the game
  puts such a copy beside the loaded maps, and a guest at the Roundtable must not open a gate in Stormveil. Open-world blocks and
  unknown ones are not judged, so this is not build 26's compare.
- The guest's gap line says "the host is in another map", which is what this game knows. (Gone with spec 11, whose two lines say more.)
- Tests `a_distance_is_the_games_own`, `a_copy_in_an_unloaded_dungeon_has_no_place_here`,
  `my_world_guards_the_group_the_place_flows_into`, `outside_waits_that_run_everywhere_are_party_out` and
  `the_own_type_is_hidden_unless_the_script_counts_both` came on top.

### Review (2026-12-28)

- **A start no longer dies with the walk through its region (decision 3).** The regions are the strips of spec 06, crossed in about a
  second, so "the start waits" only held while the guest stood still in one. A copy that spec 06's `Presence` has in the started
  fight counts as inside (`fight_mark::in_fight`), as does one that was inside while the start waited. Dead, out past the fog, or
  the fight starting over: no longer. It also covers the fog's flag reaching the host after the walk (1.2 s, live 2026-12-08).
- **Decision 4 is narrower: a boss start takes the full `host_ready` only while a scene is still to come** (a 2002 instruction behind
  the wait the script stands at). A later encounter moves nobody, so it starts under a dead, held host. A first encounter still
  waits for a living host; with a held one the boss stands until the guest dies or rests.
