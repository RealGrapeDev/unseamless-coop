# 16 - The boss-story flags a player's own world missed are set at its next load

Date: 2026-12-29 (built the same day). STATIC = scripts read; LIVE = a play log (H = host clock, G = guest clock, about 7.8 s ahead).
Joins build 29. The part spec 13 had left out.

Source: owner's standing rules "story progress ... counts for both", "nobody is given a thing twice"; owner, 2026-12-29, asked whether
a dead boss in such a save is this party's own kill: "Yes, all the testing is on new characters and we play together 100% of the
testing".

## Goal

A boss beaten together with builds 23-28 moves the story on in the guest's own world too, without a second reward.

## What is true today

- LIVE: Godrick's defeat flag 10000800 was written to the guest's own world (G 23:11:01.368) and so was his reward's flag 510010 (G
  23:11:01.386); his story flag 9101 was kept out as a "shop" flag. Spec 13 ends that for new kills.
- STATIC: 10002800 sets 9101 right after 10000800 and ends at its first step once 10000800 is on. So 9101 never comes there.
- STATIC: in a save only the game has touched, the two flags always agree (all pairs read, see Implementation notes).

## Decisions

1. **When.** In the character's OWN world, outside any session, 10 s after a finished load, once per load. A session that starts sooner
   puts it off until it is over or until the next load.
2. **What.** Story flag off and defeat flag on: the story flag is set, with the quiet setter that already writes lost co-op flags back
   (nothing queued to send, nothing reported). Never a flag turned off. 27 pairs, a fixed table.
3. **No second reward.** Common event 1100 gives a boss's lot when the story flag comes on, unless the lot's item flag is on.
   Item flag on: set, nothing is given. Off, and this character's record of taken items does not have it either: set, and the
   game gives the reward for the first time. Off, but in the record, or no record: left off, with a line.
4. **No world change by surprise.** 9116 (Maliketh) is not repaired at all. 9130 (Radahn) only where 310 is on, the star has fallen.
5. **Never a new character.** Nothing before flag 102 (left the Stranded Graveyard for Limgrave) and 20 minutes of play time.

## The table

| defeat -> story | defeat -> story | defeat -> story |
| --- | --- | --- |
| 10000800 -> 9101 | 15000800 -> 9120 | 22000800 -> 9148 |
| 11000800 -> 9104 | 16000800 -> 9122 | 25000800 -> 9155 |
| 11050800 -> 9107 | 19000800 -> 9123 | 28000800 -> 9156 |
| 12040800 -> 9108 | 1252380800 -> 9130 (needs 310) | 2044450800 -> 9160 |
| 12030850 -> 9111 | 1252520800 -> 9131 | 2050480800 -> 9162 |
| 12050800 -> 9112 | 12090800 -> 9133 | 2049480800 -> 9164 |
| 13000830 -> 9115 | 20000800 -> 9140 | 1039540800 -> 9182 |
| 14000800 -> 9118 | 20010800 -> 9143 | 1051570800 -> 9184 |
| 15000850 -> 9119 | 21010800 -> 9146 | 2048440800 -> 9190 |

The reward's flag is 510000 + 10 x (story - 9100); 9118's is 197.

## Changes

- `crates/unseamless-core/src/story_repair.rs` (new, pure): `PAIRS`, `judge`, `past_the_start`.
- `crates/unseamless-coop/src/flag_sync/story_repair.rs` (new): the once-per-load tick. `items_both.rs`: `taken_record`.
- No hook, no patch, no message, no new game address.

## Live switch

`story_flag_repair` (261), on, stamp `[defaults 2026-12-28o]`. Off: a missed flag stays off.

## Lifecycle, failure paths, mixed builds

- A flag that cannot be read: nothing is done with that pair. A flag that was not taken: one line, tried again at the next load.
- The game's own next save keeps the flag; a quit before it only means the same repair at the next load.
- Nothing is sent. The partner's build does not matter.
- Solo play with nothing missed: the two flags agree everywhere, nothing is set, no line.

## Log lines

`flag_sync: repair: boss {defeat} is down, story flag {story} was off - set` (or `NOT taken`; with `; its reward was never taken, the game
gives it now`); `flag_sync: repair: boss {defeat} is down, story flag {story} is off - left off: {why}`. Each flag once per run.

## Tests

`story_repair::tests` (7): `the_table_holds_each_boss_once`, `a_flag_that_changes_the_world_is_not_repaired`,
`a_missed_flag_is_set_and_nothing_is_given_again`, `a_world_with_nothing_missed_is_left_alone`, `a_reward_is_given_once_or_not_at_all`,
`the_falling_star_must_have_fallen`, `a_new_character_is_never_repaired`; `solo_rules::live_default_tests::story_flag_repair_ends_the_table`.

## Implementation notes

Built 2026-12-29, not run in the game (PORT item 201).

- **The pairs.** The audit counted 27: the 26 `pairs.py` finds and 1252380800 -> 9130. Read one by one: in every one the story flag is
  set in the same run right after the defeat flag, with no wait, test or jump between them, and no other script turns the defeat flag on. 9116 is dropped for what
  follows it (below). The audit had overlooked 1252520800 -> 9131 (1052520800 [7], [8]; spec 13 names it): the same shape, so it is in. 9440
  is no boss's.
- **9116 is dropped.** Common event 900 waits for it whenever it is off, also with 118 on, i.e. in a world whose capital has burned
  already. A late 9116 would play that scene, turn the graces 71100-71110 off and move the player there, perhaps a second time.
- **9130 waits for 310.** Common event 910 waits for it only while 310 is off, then moves the player to the field and plays the falling
  star. With 310 on it has passed that point. With 310 off the flag is left off and named in the log.
- **What else follows a late flag.** Runes: none, they come from the boss's own script (2003[12]), which has ended. Great runes and
  remembrances: only as lots of event 1100, see decision 3 (1100 starts, sees the item flag and ends). An achievement for 9130 (9300,
  slot 5; Steam gives it once). The rest are quest steps (3098, 3099, 3399, 3479, 3619, 3799, 3919, 4239, 4459 ..), doors and lifts,
  and things the player must still walk up to: a divine tower, the way to the DLC, a gesture. The shop wares the flag releases open.
- **The flags 61101 ..** the same script sets for the world's owner only are not touched.
- **The old accident** (2026-12-04: 26 flags of another character in a brand-new one) came from `pending-world-flags.txt`, whose lines
  had no name. Today that file is only renamed, never written into a save (`retire_old_queue`). Its successor `pending-home-flags.txt` goes
  by name, slot, class and play time. The ledger and the proof file are never written into a save.
- **Could a new character have a defeat flag on by itself?** No: each has one setter in all 587 scripts, the boss's last one. Decision 5
  is the second lock: 102 was not among the 26 flags of the accident, and the play time comes from the character itself.
- 102 is in the guest's own save when the pair left the Graveyard in the host's world (LIVE: 8 guest logs, the last of 2026-12-10).

## Open

Not run in the game. The friend's next load at home should say `boss 10000800 is down, story flag 9101 was off - set`. The ledger goes by the
character's name, so an earlier character of that name can make decision 3 leave a flag off; it can never cause a second gift.

## Confidence

High that nothing is given twice by the event scripts and that a clean save is unchanged. High for 9101. Medium-high that every quest
step then follows as in single player: scripts that wait see it at once, the others at the next rest or load.
