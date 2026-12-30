# 12 - Every boss fog lets the guest go first and follow, whatever its script's number

Date: 2026-12-28 (plan, two-player audit). STATIC = scripts or exe read; LIVE = a play log. Joins build 29.

Source: owner "can we also go through all the one player scripts and the guest is only a visitor rules and make sure they
are setup for two players?"; standing rule "Guests should also be able to go through boss fog walls first ... The host
should be able to follow the guest".

## Goal

At every boss fog either player can walk in first and the other can follow.

## What is true today

- STATIC (`fogshape.py`, all 587 files plus the maps' late entry events): the owner's fog exists as 9005800 (116 instances,
  2 more in m60_52_52) and as EIGHT copies with their own numbers, 10 instances. All have the same steps: button, walk
  (2004[14] 10000 .. 60060), a world guard, the entry steps (2009[6] / 2004[28] / 2009[4]), the "started" flag X12.
- `guest_boss_fog_first` is tied to id 9005800 and fixed indexes. At the copies the guest gets no prompt.
- STATIC: the visitor's fog exists as 9005801 (120, 2 more in m60_52_52) and as FOUR copies, 6 instances: 12032840 (Lichdragon
  Fortissax), 22002830 (Putrescent Knight), 31002831 (Patches), 2051452841 (Count Ymir, 3 fogs). They ask "is 10000 type 1".
  `phantom_yes` answers for id 9005801 only; every other script gets `no_coop_phantoms`' "no" (`party_place::own_type_of`
  says Hidden for a script that asks type 1 alone, checked in build 29's working tree). So the guest is shut out for good.
- 2051452841 fails a second way: index 2 is 1003[14] with operand 0, "end if this IS my world". It has a button, so
  `own_world_event` answers "my world" and we end it ourselves. It is the only hand script with such an end.
- Patches' second fight (31002870) has no visitor's fog at all: once X12 is on, `fog_forced` goes back to the true answers
  and nobody else gets in.

| owner copies | shift against 9005800 | guard index | X12 |
| --- | --- | --- | --- |
| 30052870 (x2), 31192845 (x2) | 0 | 43 | 30052805, 30052855, 31192805, 31192855 |
| 31002830, 31002870 | +1 | 44 | 31002805, 31002855 |
| 31102815, 31212815 | -1 | 42 | 31102805, 31212805 (visitor's fog waits for 31102865, 31212865) |
| 16002846 (Rykard; a second wait at 42-44, "my world and within 40 m") | 0 | 46 | 16002805 |
| 12022869 (Mimic Tear; entry step 2009[4]) | 0, walk at 25 | 42 | 12022855 |

12032830 (Fortissax) and 2051452840 (Ymir) are not of this kind: the host gets in by talking or by a flag, no fog button first.

## Why earlier fixes missed it

The rules were pinned to the two common events the logs showed. Nobody could list the copies before the scripts were readable.

## Decisions

1. **Owner's fog by shape.** `fog_rules::owner_fog(list, params) -> Option<OwnerFog { button, guard, started }>`: the first
   3[24]; after it a 2004[14] whose words are 10000, .., 60060; after that the first of 2009[6] / 2004[28] / 2009[4] ("entry");
   guard = the last 1003[12..14] before the entry (it asks for "another world"); `started`, X12 = the first 2003[69] after it (literal, or through the parameter
   table as today). Any part missing: not an owner's fog.
2. World answers on a guest in such a script: every 3[26], and every 1003[12..14] BEFORE the guard: own world. The guard and
   everything after it: the game's answer. (For 9005800 this gives exactly today's 15, 22 and all 3[26].)
3. **How long.** Forced while X12 is off, and also after it as long as no visitor's fog offers the way: none seen for the same
   button asset, or its own "started" flag still off. That covers 31002870, 31102815, 31212815 and the Chapel's 9005800, which has no
   visitor's half either. A fog without a button (25002805's) keeps the game's answers once X12 is on.
4. **Visitor's fog by what it asks.** A script that asks 10000 for type 1 and for none of 0, 2, 15, 16, 17, 18 is the visitor's
   own half: on a guest type 1 reads yes. New `OwnType::Helper`, answered `compare_count(1.0, op, target)`, before
   `no_coop_phantoms`. Exactly 9005801, 12032840, 22002830, 31002831, 2051452841, 12032896, 13002846. (1037542220 is `Own`
   already.) The phantom walls 9005811-9005813, 12032842, 28002815, 31002832, 31002872, 90005453 and 1037543701 ask for
   invaders in the same script: unchanged. 12032896 and 13002846 set the visitor's "in the fight" flag (boss music).
5. **Never "my world" to an end that wants the opposite.** 1003[14] with operand 0 keeps the game's answer in every script.
6. **The visitor's mark at the copies too** (spec 06's step, missed there): a guest that goes in first at 22002830, 31002831, 12032840 or
   2051452841 skips the "entered" flag as it did at Godrick. The gate is read from any visitor's fog, not from the pinned 9005801.

## Changes

- `crates/unseamless-core/src/fog_rules.rs`: `owner_fog` / `OwnerFog::own_world_at`, `fog_forced` with the visitor's offer, `filled` (a script
  with its caller's parameters filled in, as the game runs it). The pinned shapes, `phantom_yes` and the fixed places of X12 are gone.
- `crates/unseamless-core/src/party_place.rs`: `OwnType::Helper`.
- `crates/unseamless-core/src/fight_mark.rs`: `gate(list)` reads any visitor's fog.
- `crates/unseamless-coop/src/solo_feel.rs`: `boss_fog_own_world` asks the shape (once per event id), `started_fog` X12 and the offer,
  `guest_fog_follow` and `coop_fog_asked` ask for `Helper`; `filled_script`.
- `crates/unseamless-coop/src/solo_rules.rs`: the callers; `ends_event` for decision 5; three switch texts.

No new hook, no byte patch. Existing hooks: `0x14057F9B0`, `0x14057F7B0`, `0x14057A420`.

## Live switches

None new: `guest_boss_fog_first` (owner's half), `guest_fog_follow` (visitor's half) keep index, name, default; texts updated.

## Lifecycle, failure paths, mixed builds

- Shape read once per id and load; unreadable: the game's answers, one line. Nothing stored in the game.
- The guest inside alone at a copy: boss start by `party_place` (31102810, 31212810 are in its boss class already).
- Fortissax: 12032840 plays a message and a warp into the arena (index 18-24) on the guest: its own script, unchanged.
- A 29 guest on a 27 host gets in at all of them; the host's side needs nothing.

## Log lines

- `guest fog: event {id} is an owner's fog (button {b}, guard {g}, X12 at {n}) - a guest may go first` (once per id).
- `guest fog: {id} asks for a co-op helper - yes on the guest` (once per id).
- `boss fog {block}: X12 {f} is on - the guest's {id} keeps the game's answers (the visitor's fog offers the way in)`, or `.. keeps its
  prompt (no visitor's fog offers)` (once per flag and load); `guest fog follow: {id} ..` at a real offer.

## Tests

`fog_rules::tests`: `the_owner_fogs_are_found_and_nothing_else`, `the_common_fog_answers_as_before`, `the_guard_and_the_entry_keep_the_
true_answer`, `a_started_fog_without_a_visitors_half_stays_open`, `a_callers_parameters_are_filled_in`; `party_place::tests::type_1_alone_is_
the_visitors_half`, `helpers_and_invaders_together_stay_hidden`; `fight_mark::tests::the_gate_is_read_from_the_visitors_script`.

## Research before code

- R1: `fogshape.py` once more against the builder's own reader (fixture = its output).
- R2: 2051452841's other way in, "inside 2051452699": that its flag 2051452806 set early on a guest starts nothing else.

## Open

Not seen in play. A fight at one of these fogs shows the lines above. Confidence: high.

## Implementation notes

Built 2026-12-28, not run in the game (PORT item 197; no switch of its own, stamp `[defaults 2026-12-28l]` with spec 15).

- **R1: yes.** The mod's own rules over all 587 decoded files (every definition, started or not) find 9005800 and exactly the eight
  copies, with the guards and X12 places of the table; visitor's halves: exactly the seven ids of decision 4. No script asks for a
  type that its caller fills in. 9005801's gate reads the same in its 128 starts (with the maps' later entry events) as before.
- **R2: yes.** 2051452806 is read by no script, so set early it starts nothing.
- **Who has no visitor's half** (all fogs paired by their button): the Chapel's 9005800 and 31002870. The Chapel's was not in the
  audit; decision 3 covers it.
- **The order at a load.** Every map starts the owner's half and the visitor's half in one step, and the owner's waits a frame before
  its first world test, so the visitor's half has asked by then. What was seen once is kept for the session (script numbers, the
  same in every load), so a load counted between the two changes nothing.
- 12032896 and 13002846 only set the visitor's "in the fight" flag, which the boss music (9005822) waits for on a visitor. They have
  no place test: a guest elsewhere in that map hears the music too, as a summoned helper does. Like the fogs' "entered" flags (06)
  each game sets its own; they are not shared.
- A guest whose copy already waits past the walk when X12 comes on stays there, as before (nothing follows but the buffs and a flag that is on).
- **Still open.** Patches' second fight has no visitor's half to set 31002856, so a guest fights there without the boss music.
