# 05 - A scripted loss, and a boss's next step, ask the whole party, not the host's body

Date: 2026-12-28 (plan). Labels and clocks as in 01.

Source: owner 4 "The host dying at grafted scion first still instantly sent both players to the stranded graveyard".

## Goal

The Chapel is lost when nobody in the fight stands. A host who falls first is a held, spectating death like at any boss;
the guest can still win. A boss fight a guest carries on alone never stops for want of a living host.

## What is true today

- STATIC: event 10010030 decides the loss, only in the own world. Its one wait (instruction 12) passes on (boss HP > 0 AND
  10000's HP == 1) OR (10000 dead). Then for BOTH arms: respawn point 18002020, save, loading text (13-15). Instruction 16
  is 1000[8] with bytes 00 01 03: END if compiled group 3 (dead) passed. Only the HP == 1 arm goes on to 4790, 9021 and the
  scene 2002[12].
- STATIC: when it passes on the host, message 0x31 (event, step, compiled groups) makes the guest's copy pass the same way,
  whatever its own tests say. One host test ends the fight on both games.
- LIVE: H 22:42:24.775 build 27 skipped the immortality (2004[12]); hits 124, 165, 165 took 455 HP to exactly 1; H 35.59 the
  respawn point was already 18002020; H 36.60 "fired by hp==1". The guest had 522 HP and was never hit.
- STATIC (params) + LIVE: nothing held the host at 1 HP. Attack 120, 150, 150 does 124, 165, 165 on this character. The
  same combo on the same starting class lands on 1 again.
- LIVE (build 24, 12-08 07:56:57.24): the dead arm: respawn point rewritten 64 ms after the death, no scene, a normal
  restart into the graveyard. So a host really dying would ALSO have lost the fight for both.
- STATIC: after a remote pass "10000" in the event's effects is the sender's copy (event +0x78 = 10001 + its number,
  `0x140584FA0`): on the guest 10010031's 2004[12] makes the HOST'S copy immortal (LIVE: G 22:42:32.63 "ran").

## Why earlier fixes missed it

All of them changed what happens around the decision, never the decision. Build 25 kept the floor; build 26 vetoed 4290,
which is no floor (state info 69; the no-death test `0x140437D30` never reads it); build 27 removed the real floor, but a
living host can have 1 HP. Builds 26 and 27 also held the scene "via the dead arm", which never reaches the scene. The
loop guard then marked the fix as spent for the session. Build 28 would kill the healthy host at 1 HP by writing HP.

## Decisions

1. **The two player tests of 10010030 answer "not lost" on the host while another player still stands in the fight.** The
   wait then never passes, so nothing after it runs and no 0x31 goes out. Nothing has to bring the event back: the wait is
   asked every frame and passes as soon as the rule lets go.
2. Pure gate `loss_gate(view)`: switch 214 on, lobby Host, map 0x0A010000, 10010800 off, flag 101 off, 10010030 off, and
   `standing` = another player counts for the hold (`wipe::counts_for_hold`: a fresh place message, else a living copy).
   `standing` goes false at once when the others are SEEN down (`others_seen_down` or `place_says_dead`), and after
   PARTNER_GONE (3 s) when they are only missing, so a copy being rebuilt never decides the loss.
3. A masked true death latches (`death_masked`): the mask stays for THAT death even once the boss is beaten, until this
   player is alive again, a load ran, or the party is down.
4. **The floor follows the gate.** 10010031's 2004[12](10000, 1) on the host sets `armed`; with the gate on it is
   skipped, else it runs. When the gate changes while armed, the setter's own bit (module +0x19A bit 7) is written once,
   on or off (`put_immortality_back` and its twin). The off instruction clears `armed`. On a GUEST this instruction is
   always skipped (its 10000 is the host's copy).
5. Outcomes:
   - host falls first: held, spectating, respawn point untouched;
   - host at 1 HP: keeps fighting;
   - the guest wins: the existing "boss was defeated" release; the host restarts at the Chapel's own point 10012020
     (set by 10010020) beside the guest; both leave by the ledge as in the original;
   - the last player falls: the gate goes off at once, the host's dead arm passes, both games get 18002020 (the guest by
     0x31), the normal wipe restart, then the game's arrival scene 60430000;
   - the guest falls first: its death is held as today, the host's floor is back, at 1 HP the game's own fall scene.
6. After a wipe `boss_intro` holds 18000020's 2002[3] (60430000) on the host until every following player has entry
   status 4 in 0x12000000, at most 15 s, so both see it.
7. **The reverse case, same layer, its own switch.** While THIS host's death is held, some boss steps refuse to run for a
   dead player although the guest fights on. For events that need 10000 alive in a wait, or END (1000[2]) on a group that
   tests 10000 dead or HP <= 0, AND that play a scene or hand out the boss defeat (2002 or 2003[12]), AND have no goto
   (1000[101]) on such a group: the dead test reads "alive" and the HP tests read full, until the release. A shape, not a
   list. Over the 587 files (checked for this plan) it selects:
   - 13002811 (Maliketh, instructions 3-5: ends, phase 2 never set);
   - 16002811 (Rykard, 10-12 waits for a living host, 16-18 ends);
   - 1252382800 (Radahn, 4-7: the DEFEAT waits for a living host; INFERRED: a restart before
     it throws the kill away). The investigation had missed this one.
   - 19002800 (Elden Beast's ending, 21-22): reached only after the defeat released the hold, so nothing changes there.
   CORRECTION: Godrick's 10002811 is NOT in the class. It ends only for a dead host OUTSIDE region 10002156 (instructions
   5-7, state 0); for one inside it jumps to its own branch (8-10, label 15). The goto rule leaves it alone. 10010030 has
   its own rule (its END is on the compiled group).

## Changes

- `crates/unseamless-core/src/party_loss.rs` (new, pure): `loss_gate`, `floor_step(armed, gate, was)`, the latch,
  `dead_step_shape(ins)`, `held_answer(test)`. From `wipe.rs` go `LossView`'s vetoed/restored/spent, `Hold`, `LossEnd`,
  `scripted_loss_held`, `scripted_loss_restore`, `LOSS_FLOOR_EFFECT`.
- `crates/unseamless-coop/src/party_view.rs` (spec 04's layer) gains three `Retn` hooks, event in r8, verdict bit 0 of
  condition +0x18, the original first, return at once unless the entity is 10000:
  - `0x140579300` EcTestChrDead (entity +0x2C, wanted state +0x29): `40 53 48 83 EC 20 48 8B D9 E8 B2 00 00 00`;
  - `0x140579970` EcTestChrHpVal (entity +0x28, compare +0x2C, value +0x30): `48 89 5C 24 08 57 48 83 EC 20 0F BE 51 2C`;
  - `0x1405797E0` EcTestChrHpRate (same shape): `48 89 5C 24 08 57 48 83 EC 20 0F BE 51 2C`.
  Conditions are also tested once at registration through the same functions (`0x140584B20`), so immediate END checks are
  reached too. Three RETN_ARITY rows, one HookTimer slot.
- `crates/unseamless-coop/src/boss_rules.rs`: the tick computes the gate and writes the floor on an edge;
  `floor_vetoed()` becomes `loss_gate_on()`; LOSS_VETO_OK / VETOED / RESTORED / SPENT and the R1 param line go.
- `crates/unseamless-coop/src/draw_watch.rs`: the 2004[12] matcher asks decision 4.
- `crates/unseamless-coop/src/boss_intro.rs`: `scripted_loss_step` and `loss_scene` go; decision 6's hold.
- `crates/unseamless-coop/src/solo_rules.rs`: 214's text, the 4290 lines out, switch 246.

## Live switches

214 `scripted_loss_host_dies` keeps index and default (off: the game's loss). New: `held_host_alive`, 246, on; off: such
steps wait for a living host, as today. Stamp `[defaults 2026-12-28e]`.

## State, lifecycle, failure paths

- Gate state is this game's, reset at a load and at the session's end.
- The dead test's hook, the HP hook or the immortality write not charted: the gate is never on AND the floor never
  skipped (the game's loss, whole).
- Link lost or the guest quits while the host is held: the 3 s / session-ended release turns the gate off: the dead arm,
  the graveyard, alone. Death hold off or HOLD_MAX while the partner fights: the latch holds, the host restarts in the
  Chapel.
- A partner who joins or leaves mid-fight: the floor follows the gate's edge.
- Host quits to the title: the leave (01 of 2026-12-09b) runs; nothing of ours is written in the save (the respawn point
  changes only on a real loss, unlike today).
- Mixed builds: all on the host. A 27 guest is safe with a 29 host. A 29 guest on a 27 host sees build 27.

## Log lines

- `scripted_loss: gate {on|off} (standing by {copy|place|none}, boss {f}, 101 {f})` on change.
- `scripted_loss: 10010030 {hp==1|dead} true, masked (host hp {n})` once per change.
- `scripted_loss: 10010030 passes by {hp==1|dead}, others {down|gone|none}`; `floor {on|off} with the gate`.
- `scripted_loss: 2004[12] on the host's copy skipped` (guest).
- `scripted_loss: host restart after the win at {point}, block {b}`.
- `held_host_alive: event {id} asked 10000 {dead|hp} -> alive`.
- `boss_intro: 18000020 2002[3] waits for {n} player(s)` / `runs after {ms}`.

## Tests

`party_loss::tests`: table over host at 1 HP, host dead, guest down first, both down, copy missing under and over 3 s, boss
beaten while masked, disconnect, flag 101 on, guest lobby; `the_floor_follows_the_gates_edges`;
`only_10010030_and_entity_10000`; `maliketh_rykard_and_radahn_have_the_dead_step_shape`; `godrick_the_chapel_and_invasions_
do_not` (10002811, 10010030, 900, 910, 915, 21000714, 1042322510).

## Research before code (PORT item 190)

- R1: `death_restart` accepts respawn point 10012020 in 0xA010000 with a partner staying in the map (never seen live).
  Fallback: `follow_host`'s existing "restart beside the partner" path for this one case.
- R2 (decision 7): what the 2002 step does on a dead, held host. A dead GUEST following the host's scene is live-proven
  (builds 22-24). If the host's hold or camera does not survive the scene: use boss_intro's host-far hold (the mod sends
  the 0x68, the host does not play it, the event waits for the guest's scene end). That path has never run live.
- R3: the order at a wipe where the guest falls last: the guest's restart must read 18002020 after the 0x31 (its own chain
  is seconds later; confirm from the build 24 logs).

## Still unknown

- Whether a dead host's copy shows 1 HP on the guest because of the bit set there (decision 4 removes the question).

## Implementation notes

Built 2026-12-28, not run in game (PORT item 190, with the evidence).

- R1: no fallback. A held host restarting beside the living guest in the same legacy map is live-proven (Godrick, host log
  1796694012, 02:25:19-25); the Chapel takes the same path, and 10012020 stays the point underneath.
- R2: no fallback. A held, dead HOST has played a phase scene live (same log, 02:23:23-27: 10002811's 2002[3], hold and
  spectating went on for two more minutes). 2002[11] on a dead host has not been seen.
- R3: the event sets both games' point within a frame and the wire (host log 1796716391, 07:56:57.29-.31); a go-home comes 5-8 s
  after a death. The host's place message carries the same point besides.
- Decision 3: the cover starts at 0 HP. The dead test follows the game's death mark, 2.7-6 s later; a win in between would have
  slipped through. It ends with the session too.
- Decision 4: the bit is written when it reads other than the gate wants, not on an edge of ours; never on a dead player, and
  never outside the Chapel, where the loss's own scene takes the host without a load and 18000020 switches it off.
- Decision 6: only after a death restart. A player "follows" unless its last place message says it lives in another map.
- Decision 7: the shape as written also takes 900 and 910; it now also asks for a test of somebody else's state. Over the 587
  files it selects exactly the four scripts named here. The seconds between 0 HP and the hold count too. A place test of such a
  step reads "not there" for the dead host: 13002811 also ends for the pit below the arena.
- Found on the way: 13002811 was a "boss start" in spec 04's classes; a place test that belongs to an "end if" is none now. Nothing
  else in the 587 files changes class.
- Found on the way: the Chapel visited again (flag 101 on) treated a host's death as the story's; it is held like any other. A
  held host waited 60 s for the others in the Chapel; it waits 3 s like everywhere.
- Found on the way: a boss beaten between 0 HP and the hold's start never released that hold. The defeats are counted from 0 HP
  now, for every boss and on both games.
- 214 off: the game's loss, whole, as before. The 4290 param line and its caller constant are gone.

### Review (2026-12-28)

- **Decision 7's correction was half right.** 10002811's jump covers a host dead inside region 10002156 only; instructions 5-7 end
  the event for one dead outside, and nothing brings it back. Each stop is judged on its own now: a script with an end for "dead and
  outside" and a jump for "dead and inside" the same region reads the held host inside. Its HP answers stay the game's, so it
  takes its own branch. `dead_step_shape` became `dead_step` (No, Living, Inside); over the 587 files Inside is 10002811 alone.
