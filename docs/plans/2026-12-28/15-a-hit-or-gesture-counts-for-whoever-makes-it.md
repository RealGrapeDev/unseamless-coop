# 15 - Hidden walls, seals and gesture spots work for whoever hits or gestures; no fog wall in front of the guest

Date: 2026-12-28 (plan, two-player audit). Labels as in 01. Joins build 29.

Source: "the guest can do by hand everything the host can"; plan 2026-12-28 owner decision 6 (a guest who walks into Stormveil's
dark-room trap springs it for both).

## What is true today

- STATIC (`handwait.py`: every wait that joins "my world", 3[26] 0, with something this game's own player does): 158 scripts. 70 already
  answer "my world" on a guest (buttons, object use). Of the rest, 15 scripts, 86 instances, wait for a hit or an effect, hold nothing of
  the owner's and nothing personal:
  - hit: 90005525 (56 hidden walls in 25 maps), 16002520, 16002620 (2), 35002820 (the wall behind Mohg under Leyndell), 1035420701,
    1043373732 (the talking bush), 90005638 (7 seals), 90005639 (9 breakables with a treasure);
  - gesture or effect: 21012576 (statue in the Shadow Keep), 11003723 (Law of Regression), 1034432580, 1039482610 (Erudition), 14000720 (the
    grab to Volcano Manor), 90005410 (2), 20012821.
- STATIC: the guest's copy stands at that wait and fails on "my world". The host's copy asks for a hit by 20000, its own player; the
  record of the guest's copy says 10001 + its number (asset records are compared exactly, `0x140600040`).
- STATIC: if the guest's copy may pass, the game carries it over itself (0x31 to the same step), as at doors.
- STATIC: five scripts of the rise puzzles (1033422611, 1034432613, 1035412610, 1035472207, 1045332252; 9 instances) make the hidden
  beast invincible unless "my world" (1003[12] operand 0 over 2004[15] only). A hit without damage is not recorded (`0x1405FF520`).
- LIVE: 10003738 puts a fog wall (asset 10001710, beside region 10002710 of trap 10003734) on the guest's game only, at every load (G
  2026-12-10 22:41:51.717, 22:52:32). Index 4 is "skip if multiplay state is Host"; `gate_multiplay_state` leaves state 0 at "no" on a
  guest. It is the only script of all 587 that asks state 0. With 04 the guest could spring the trap, but cannot walk in.

## Why earlier fixes missed it

`INTERACTION_INSTRUCTIONS` lists buttons and object use. A hit is no button. The wall was seen in the logs, not by its meaning.

## Decisions

1. **The wait belongs to whoever does it.** On a guest, a 3[26] ("my world") that must hold together with a deed for the event's wait to
   pass answers "my world". A deed: 3[23] by 10000 / 20000 / 40000 on a thing, 5[1] by 20000, or 4[5] "has effect" on 10000 / 20000. "Together"
   is read from the script's own condition groups, wait by wait. Not in a script with an `owner_only` instruction or 2003[23].
2. **Hits on a character are not a deed** (the entity's thousands digit is 0, a thing's is 1): 31003705 and 31003715 count the hits on
   Patches for his quest. Spec 10 of the audit.
3. **Immediate world tests of such a script** (operand 1) answer "my world" when their range holds that wait, or nothing but flags
   (2003[66], 2003[69]; every game may set those, as at doors). Every other keeps the game's answer. Is the flag they keep from being set
   already as wanted, the deed is done: the game's answer. An end (1003[14]) before the wait counts only when the script waits for a hit
   and then sets flags and nothing else.
4. **The host's loss stays the host's.** 20012821 waits for the last boss's second grab of this player and then makes him untouchable and
   invincible for good; only a world reset ends that. On a guest: the game's answer. On the host: "another world" while another
   player stands in this world, or the other's fight could not be won.
5. 1003[12] operand 0 whose covered range holds only 2004[15] "on": "my world" on a guest.
6. Multiplay state 0 (Host) on a guest: yes for a script that only draws (`is_drawing`), else no, as today. Switch `guest_world_drawing`.

## Changes

- `crates/unseamless-core/src/hand_wait.rs` (new, pure): `read(list) -> Script { hand, beasts }`, `sets`.
- `crates/unseamless-coop/src/hand_waits.rs` (new): `condition` for 3[26], `now` for 1003[12..14].
- `crates/unseamless-coop/src/solo_rules.rs`: both called in the two world hooks after every older answer; one arm in `gate_multiplay_state`.
- check-source: landmarks `0x140584B90` = `FF 50 50 89 47 1C` and `0x140583E20` = `8B 81 C0 00 00 00 C3`, the latter as slot 10 of the
  script event's vtable. No hook, no patch.

## Live switch

`guest_hand_waits` (257), on, stamp `[defaults 2026-12-28l]`. Off: build 27 (only the host's own hit, gesture or spell counts).

## Lifecycle, failure paths, mixed builds

- A script is read once per event id; unreadable: the game's answers in this load. The landmarks differ: 3[26] keeps the game's
  answer, one warning.
- Host's map not loaded: the wall opens on the guest's game, the flag (networked, or flag_sync's) reaches the host.
- Both hit at once: the second 0x31 finds the copy past the step and is dropped.
- A guest on this build works with any host.

## Log lines

`hand_waits: hand wait: event {id} ({hit | effect}) - this guest's own counts`; `.. event {id}: its beast can be hit by this guest too`; `..
event {id} only draws and asks for the host - answered yes, nothing is drawn against this guest`; host `.. event {id}: another player stands -
this player's loss does not take the boss out of the fight`. Each once per id.

## Tests

`hand_wait::tests`: `the_deeds_are_found_with_their_world_tests` (15 scripts), `hits_on_a_character_and_personal_waits_are_not_one`,
`a_wait_with_an_owner_step_is_not_one` (boss starts by a hit among them), `my_world_must_hold_together_with_the_deed`,
`tests_after_the_wait_stay_true`, `a_deed_already_done_is_not_waited_for`, `a_loss_is_not_a_deed`, `the_beasts_can_be_hit`;
`hand_waits::tests::a_condition_is_named_by_its_own_instruction`; `solo_rules::live_default_tests::guest_hand_waits_ends_the_table`.

## Research before code

- R1: run the pure rule over the decode; the result must be these 15 scripts, no more.
- R2: 20012821 (the last DLC boss's grab: he turns invincible while the effect holds): both games then do it; read what ends it.
- R3: 14000720 only sets a flag; 14002080 (respawn point of the grabbed player) stays the host's: say so in the log.

## Open

Confidence: high for walls, seals, gestures and the fog wall; medium for the beasts and for the last boss's grab on the host.

## Implementation notes

Built 2026-12-28, not run in the game (PORT item 198).

- **R1: 14 of the 15, and one more.** The rule over the decode finds the planned scripts except 20012821 (R2) and adds 1040532680, a thing
  to hit whose script ends a guest first and only sets a flag. 90005752 fits too but answers "my world" already (it only draws).
- **R2 broke the plan for 20012821.** Nothing but a world reset ends what it does. With the guest's copy passing, one guest grabbed twice
  would have made the last boss invincible for both. The same happens today when the HOST is grabbed twice and the guest fights on, since
  a host's death no longer ends the fight. Hence decision 4. The rule asks for the shape (an effect on this player, then another character
  invincible with no way back), not for the id.
- **R3.** 14000720 sets 14009300 for a guest too; besides itself only three talks read it (Patches speaks of it). 14002080, the respawn point
  of the grabbed player, stays the host's.
- **Which condition is asked.** An event that waits already points at the instruction AFTER the wait (`0x140584116`: it loads the next
  one, then asks the conditions). So a condition is named by the index it stores of its own instruction (+0x1C); at its very first ask
  that is still 0 and the event stands on the instruction itself.
- A guest that comes after the host freed the talking bush (1043373732) must see it gone: decision 3's "already done".
- The planned line "passed here" is not written: no hook sees a wait pass. The flag's and the asset's own lines show it.
- State 0 is asked by 10003738 alone, in all 587 files. The beasts: exactly the five scripts, 9 instances.
