# 13 - Boss-story and quest flags are never held back as "shop" or "temporary"; what you hand to a merchant is yours

Date: 2026-12-28 (plan, two-player audit; built 2026-12-29). STATIC = scripts, regulation or exe read; LIVE = a play log (H = host
clock, G = guest clock, about 7.8 s ahead). Joins build 29.

Source: owner's standing rules "story progress ... counts for both", "nobody is given a thing twice"; owner decision
2026-12-28: "each player has to turn their bell bearing in. So the host hands it in for themselves, the guest hands it in for
themselves."

## Goal

What a talk or a boss changes in a quest reaches the other player and the guest's own world, every time it happens. What a
player hands to a merchant counts for that player, wherever it did it, and for nobody else.

## What is true today

- LIVE: Godrick's story flag 9101 "stays this player's own" on both games (H 23:10:53.493), while his defeat flag 10000800 was
  written to the guest's own world (G 23:11:01.368) and Margit's 9100 went through.
- STATIC, cause 1: `flag_sync` puts every stock AND release flag of the shop table into `per_player`: neither sent, nor written
  home, nor mirrored, and an incoming one is refused. 118 of the 340 release flags lie in the story group or a map block. 29 are
  the boss-story flags 9101-9190 and 9440. 24 of 88 NPC step blocks read such a flag; so do the great-rune counts and the way
  to the DLC (9112 and 9130).
- STATIC, why it stays broken: 10002800 sets 9101 in the same run as 10000800 and ends at its first step once 10000800 is on.
  In the guest's own world Godrick is dead and 9101 never comes.
- LIVE, cause 2: `note_on` counts the second "on" of any event or talk flag in a run as proof that it is temporary, for good, in a
  file per install: 10009549 (Gostoc) at H 23:03:47.024, 8 s after the guest's talk had set it; also NPC flag 3187. A
  learned flag is never sent again and blocks the NPC step it belongs to. 389 talk flags are switched on and off by the talks
  themselves.
- LIVE, a third harm: "has it" flags of things each game gives its OWN player are shared as story: 11 tutorial flags on
  2026-12-10 (69420 at G 22:43:00.05 ...), gesture flags 60835 and 60809 on three evenings. The guest gets the flag in its own
  save and not the thing; the script that gives it then ends at once, also at home.
- STATIC, a bearing handed in by a guest: the talk takes the item and turns 11109710.. on in the guest's view of the host's world,
  which is dropped at home. The bearing is gone and the shop there stays shut.

## Why earlier fixes missed it

The shop rule was right for what a player bought, and nobody had joined the shop table with the scripts. The learner was built
when "off" was not shared; since NPC steps, networked flags and temporary-flag life (03) handle each kind, it only does harm there.

## Decisions

1. **Shop table.** STOCK flags stay per player (none lies in 9000-9999 or in a map block). RELEASE flags with ids 9000-9999 or of
   10,000,000 and more are story: sent, taken, mirrored, written home. The others (groups 6, 60, 65, 67, 68) stay per player.
2. **An item handed to a merchant is each player's own**: the husks' bell bearings (11109710-777, 11109790-799) and the
   scrolls and prayer books (goods 8850-8866: Corhyn 11109874-884, Sellen 1044369244, -245, -250, Miriel 1037469300-316, Seluvis
   1034509450-455). Not sent, not taken, not mirrored. A guest's own hand-in goes into its own world at once. Its view of the
   host's world shows its own hand-ins, so they count for its shop window there too.
   These goods are never "quest hand-ins together" either (`handins.rs`): nobody's copy is taken and no talk is told to wait.
   The talks' own shop marks (11109780-785, 2045429330, -331) stay on the game that talks, and so do the menu rows a talk builds
   from what its player holds (Corhyn 11109860-870, -886, Sellen 1044369238-240, -243, and ten of the same kind; see Review).
3. **The learner** never counts a flag a talk set, NPC blocks 3100-4999, 9100-9199 and 9440, and such ids in an old file say
   nothing. A received step is no longer refused by the receiver's list. Melina's grace talk stays out for good, as it was.
4. **Gestures 60800-60899 and tutorials 69000-69999** are neither shared nor taken. (Giving the thing itself: build 30.)
   An NPC block's flags that are no steps are named instead: see Review.
5. **The number of an event that ended** (the engine turns flag N on when event N ends, `0x140584574`) is never sent for NPC
   blocks. The learner had hidden it: 1,319 such sets on the guest in one evening, all of them inside the 10 s after a reset.

## Changes

- `crates/unseamless-core/src/story_class.rs` (new, pure): `whose(id, stock, release)`, `hand_in(s)`, `own_thing`, `never_learned`,
  `npc_block`.
- `crates/unseamless-coop/src/flag_sync.rs`: `whose_in`, `listed`, `learnable`, `own_shop_flag`, `refuses_misfiled`, the learned list's
  `never` and `talk` sets, `RET_EVENT_ENDED`. `flag_sync/own_hand_ins.rs` (new): the write home and the view.
  `flag_sync/npc_steps.rs`: the refusal. `flag_sync/handins.rs`: `each_its_own`.
- check-source: `EVENT_ENDED_CALL` (`0x14058456E` = `41 B0 01 48 8B CF E8 97 EE 04 00`). No hook, no patch.

## Live switch

`story_flags_kept` (258), on, stamp `[defaults 2026-12-28m]`. Off: builds 23-28 (every shop flag per player, everything learned).

## Lifecycle, failure paths, mixed builds

- A flag that both games' scripts set is idempotent; the 90 s "own scripts" guard stays.
- An older partner still refuses these ids ("a per-player shop flag") and sends its gestures (refused here). Nothing gets worse.
- Tables not built yet: a shop flag is not sent; a hand-in is known by its id alone.
- `world_changes` off: a hand-in does not reach the own world either; the line says so.
- Solo: nothing runs outside a session.

## Log lines

`flag_sync: flag {id} on - told to the host's NPC step scripts` and `.. from {who} - given to this game's NPC step scripts`;
`flag_sync: flag {id} flips without end - held until it is quiet, ..`; `.. is quiet again - shared as it is, on | off`;
`flag_sync: story flag {id} (also a shop release) shared`; `flag_sync: {id} is a thing this player owns (gesture | tutorial) - not
shared`; `flag_sync: this player handed an item in (flag {id}) - not shared, kept in its own world too`; `flag_sync: this player's own
hand-ins shown in the host's world: [..]`; at start `flag_sync: transient list: {n} read, {k} ignored`, and the table's line counts the
story's and the hand-ins.

## Tests

`flag_flutter::tests` (2); `npc_steps::tests`: `a_walk_that_ends_where_it_began_sends_nothing`, `a_walk_that_moves_on_is_one_step_from_the_
first_to_the_last`, `a_group_left_empty_keeps_its_off_for_the_next_frame`, `a_lone_flag_goes_out_when_the_frame_changed_it`;
`story_class::tests` (8); `flag_sync::tests`: `a_restart_flag_is_only_a_guests_word_to_the_host`, `a_boss_story_flag_is_the_storys_and_a_stock_flag_the_players`, `a_talk_flag_is_never_learned`,
`a_map_flag_is_still_learned`, `the_old_list_loses_npc_and_boss_story_ids`, `an_ended_event_is_no_quest_step`;
`own_hand_ins::tests::only_a_players_own_hand_ins_are_shown_to_it`; `solo_rules::live_default_tests::story_flags_kept_sits_after_guest_hand_waits`.

## Not built here: the repair of flags already missed (built since, spec 16)

On 2026-12-29 the owner gave the word this section asks for; [16](16-the-missed-boss-story-flags-are-set.md) is the repair.

The plan set a missing story flag at an own-world load when the boss's defeat flag was on. The rule for it: never a flag whose
event that player's party did not do, proven from the save alone. That proof does not exist:

- in the scripts the two flags do belong together (each of the 29 is set right after its defeat flag, in the same run; 9130 with
  1252380800, 9131 with 1252520800), so a save touched by the game alone never needs the repair;
- but a defeat flag in a save of ours is not proof of a kill. An older build wrote another character's queued flags into a brand-new
  character (2026-12-04, `pending-world-flags.txt`), and nothing in the save tells such a flag from a real one;
- nor is the boss's reward flag (510010 ...) proof: common event 1100 gives the lot in whatever world 9101 reads on.

So a guest that beat a boss with builds 23-28 keeps that one gap at home: LIVE known for 9101 only (Godrick, 2026-12-10). From
build 29 on none is added. If the owner wants it closed, his word that this character's party beat that boss is the proof the
save lacks; the mod's own journal (`pending-home-flags.txt`) names the character but not older kills.

## Implementation notes

Built 2026-12-29, not run in the game (PORT item 199). Against the plan: books count as hand-ins, not as story (decision 2); a guest sees
its own hand-ins in the host's world; the ended-event flag (decision 5) was not in the plan; the repair is spec 16's.

- **R1.** 118: 29 of the story group, 89 of map blocks. Of the 89, 36 are the husks' (one of them the talk's own mark 11109781), 25 are
  books, 2 are the shop marks 2045429330 and -331, and 26 are story. 21 flags are stock and release at once (groups 67, 68): per player.
- **R2** (build 27 logs of 2026-12-10, both games; "calm" = more than 10 s after a burst of a load or reset). The host's scripts turned
  NPC flags on 28 times in calm moments; 18 of these are 4320, 4160 and 3626, the "range off, one on" of one frame that is still
  recognised as no change. The guest's scripts: none. New on the wire that evening: 9101 from both games, a few NPC steps, and the
  second "on" of the talk flags 1042369319, 1042379202, 1042379208, 10009549 and 10002703. Changed twice inside 5 s by a talk: 1042379208
  (shared as on and off) and 9000 / 9020 (Melina's talk, never shared).
- **R3.** 60800-60899 holds gesture flags only (talk command 131 and event 2003[71]). 69000-69999: tutorials, two item lots and 17
  shop stock flags: all of them the player's own.
- Rewards at home: common event 1100 gives a boss's lot when 9101 and its kin are on, and ends when the lot's flag is on. LIVE: 510010
  was written home with the kill (G 23:11:01.386), so nothing is given twice.

### Review (2026-12-29)

- **"Run me again" flags were shared (fixed).** 51 step scripts clear the flag before their own number at their start and wait for it at
  their end; the game keeps that place free in every block of twenty from 3100 to 4599, and 4718 for 4719 (`story_class::restart_flag`).
  LIVE: H 2026-12-07 4318 on 2,302 times (event 4842 sets it, 4319 clears it), H 2026-12-02 147 times. Not simply "never shared": in the
  scripts nearly every setter runs on the host only, but 15000716, 16003704, 20010761, 2049390701, 2049390705 and 4842 run on a guest
  too, and only the host's step scripts listen. So: the host's never goes out; a guest's "on" goes to the host, is set there whatever its scripts did a moment
  ago, and never comes back. A guest's own flag stays on until a load or a rest, so it asks once, not in a loop.
- **The grace talk's flags (fixed).** 4820-4822 and 4825-4827 are the time a player let pass (from, to): each game's own, not mirrored either
  (`own_thing`). 4828-4830 are NOT that: the talk sets them when its player sits at one of three graces, and the step scripts 4399, 4419 and
  4439 read them, on the host only. Kept to each game, a guest's rest there would do nothing. They travel like the restart flags, on and off.
- **A script that starts again (fixed).** It walks through earlier steps in one frame (H 2026-12-10 23:11:34.699: 3191 off, 3187 on, 3187 off,
  3191 on). A frame is judged once now, at its end (`npc_steps::net_frame`): where the group stood before the first change, where it stands
  after the last. Same place: nothing goes out and nothing stays held. Another place: one step from the first to the last. Lone story flags
  too (4893 off and on, 4899 on and off in one run of 4419). They leave at the frame's end, not in the middle of it.
- **A settle whenever many scripts start in one frame: not built.** With the frame judged once, a burst has nothing false in it: at H
  22:47:45.235 it changed three flags, all three back to what they were. A settle there would hold back what is true for 10 s, in the
  very moment a scene has moved a quest on.
- **Net under it.** A lone story flag that changes more than 6 times in 10 s is held until it is quiet for 5 s, then its state goes out once
  (`flag_flutter`). Over every kept log only 4318 would have met it.
- **Menu rows (fixed, wider than found).** Every flag a talk sets behind "the player has the item", clears when it opens its menu, and that only
  the same NPC's talk reads: 24 ids besides 11109865 and -866, not only Corhyn's and Sellen's. For the quest items that are handed in
  together a shared row also went round the wait of `handins.rs`.
- Left: a guest's word can reach the host before the map flags that go with it (they settle for 20 s). The step script then looks too early
  and again at the next rest, as before.

## Confidence

High for 1 and 3 to 5 (scripts read, both log lines explained). High for the hand-in at home. Medium-high for the guest's view of its
own hand-ins: the write is the world mirror's, but this group was never written in play.
