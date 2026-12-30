# 11 - A map only the guest has loaded: its rewards are given, and its place in the owner table is given back

Date: 2026-12-28 (plan, built the same day). Labels and clocks as in 01 (H = host clock, G = guest clock; G is about 7.8 s ahead).

Source: the gap left open by 04 ("a map only the guest has loaded: host-only scripts run nowhere there"), and the
owner's rule that the guest fights "on the hosts world like its their own while the host chooses to do whatever they want".

This spec builds the part that is safe now. Running ALL host-only scripts of such a map on the guest is designed below
("The full design") and is NOT built: four of its steps are not proven. Decision 3 logs what they need.

## Goal

- A guest who kills a named enemy or a field boss while the host is elsewhere gets the reward, and so does the host.
- Playing apart, or a long evening in one session, never fills the game's table of map owners.
- Normal play shows which maps the guest had alone, and which host-only scripts ended there.

## What is true today

How often (LIVE, block of each player over time, builds 25-27, 4 log pairs, about 5,080 s together in a session)
- 4,981 s in the same map block, 61 s one open-world tile apart, 33 s in different maps, nearly all of it load time.
- Longest ever: 92 s, build 23, H 07:57:05-07:58:37 (host in m18, guest in m10_01). In build 27: 7 s (H 22:57:57).
- So these two players hardly ever split up, and no lost script is visible in the logs. Nothing prevents it: a guest's fast
  travel stays in the host's world (`dead_guest_stays` / "travels on its own"), the follow dialog can be declined, and
  walking apart in the open world is free. The one thing refused is a boss fog in a map the host is not in (`refuse_fog`).

What the game does (STATIC)
- "Is this my world" (1003[12-14] `0x14057F7B0`, 3[26] `0x14057F9B0`) reads one byte for the whole session, GameMan+0xBCA
  (`0x14067B290`), or lobby 3. It never looks at the map. Vanilla does not need more: its players cannot be apart.
- Map ownership is a separate thing and IS per block: the owner table (`MOM = [CSSessionManager+0x30]`), with a native
  handover. The host's load takes only an unowned block (`0x140C96130`); its unload gives the block to a member that has it
  loaded, or to nobody (`0x140C96370` -> `0x140C977A0` -> `0x140C978F0`); a guest's unload does the same (`0x140C97A40`).
  Scripts use it only through "may this game update this map" (3[32], 1003[203-205], `0x14057F5A0`).
- The host also keeps, per member, the list of blocks that member has loaded (`[MOM+0x38]`: list node +0x10 id, +0x20 set
  head, +0x28 size; set key +0x1C). The host therefore knows exactly which maps only the guest has.
- Enemies are NOT part of the gap. The owner answers each player's list of wanted characters (0x16 -> 0x17), sets the
  "you run it" bit for everybody (`0x1404D6090`) and takes it from the farther one (`0x1404D5EA0`). Alone, the guest keeps
  it. LIVE: build 23, guest alone in the Roundtable, G 08:23:06.998 asks for 7, G 08:23:07.213 the host in Stormveil
  answers for 7; the map's saved state (0x43, 1,019 B) came the same way at G 08:23:05.395.
- The original Seamless: its DLL is packed and our captures cover only its connection, so how it treats this is not known.

What is lost (STATIC, the 587 event files; LIVE for the moment of the question)
- 4,025 script instances in 409 maps ask the question. Most ask first and end at once on a guest.
- 315 places in 182 maps ask LAST: the script waits for a death on both games, sets its "dead" flag, then asks, and only
  "my world" awards the item lot (every one of those lots has its own item flag). If the host does not have the map, the
  flag is set and nobody gets the item.
  - 235 of them (90005300, 90005301, 90005792: named enemies) never award again: with the flag on they only remove the
    enemy. The item is gone for both players.
  - 80 (90005860 and its kin: field bosses) award once more when the host's game next starts that map with the flag on.
- LIVE, the normal case: 90005300 in m60_41_38 asks at G 22:52:58.415 and ends; the host's copy awarded lot 40104 at
  H 22:52:50.567 (G 22:52:58.35), the guest's copy of it came at G 22:52:58.431. In every log of builds 23-27 such lots were
  awarded by the host's script only.

A defect of ours found on the way (STATIC + LIVE)
- `claim_own_blocks` gives the host every block in the owner table, also blocks it has just left or never had. The game's
  own release then never happens: the host only releases a block when it unloads it, and a guest's unload releases only what
  the guest owns. The entry stays until the session ends.
- LIVE, same place, two sessions: at Margit the table held 30 entries at H 22:53:57-22:57:17 (H 22:53:55-57: own 29, 27, 22,
  claimed back to 30), and 6 at H 23:00:09 after a fresh session. Highest seen: 40 (build 25), 39 (build 26).
- The table takes 128 (`0x140C96BB0` returns without writing at 0x80). After that a newly loaded map gets no owner on
  either game. INFERRED: no owner means no 0x17 and no authority, so its enemies and NPCs stay asleep for both players. About
  5 areas left host-first in one session are enough. Not seen yet: our sessions were short.

## Decisions

1. **`guest_script_rewards` (guest).** One test answers differently: the immediate world test 1003[14] "end if another
   world" (`log_my_world_now`, operand 1) answers "my world" on a guest in the host's world when ALL of these hold:
   - between the last unconditional end (1000[4]) or the start of the script and this test there is a wait on the main
     group: the question comes after the deed, not at a map start (this keeps a late guest from collecting rewards of bosses
     killed before it came: 90005860's test at 6 stays the host's, the one at 30 counts);
   - from the test to the next end or label there is nothing but waits (1001), "end if this parameter is that" (1000[6],
     1000[111]) and item lots (2003[4], 2003[36]). A skip or a jump there makes it the host's: it could land behind the lots;
   - every lot above 0 there has its own item flag (`flag_sync::lot_flag`), and that flag is not one the game's own list
     carries (`volatile_synced`; none of the 315 is).
   The guest's own script then gives the lot and ends as before. `items_both` already sends it (kind 22) and the host gets
   its copy, wherever it is.
2. **Once per character, whoever is first.** No knowledge of the host's maps is needed, so nothing can be stale: when both
   games have the map, both award, and each copy is refused by the lot's own flag. LIVE both orders: copy first, own script
   second (G 08:09:58.644 / 08:10:03.363 "skipped", lot 20330); own award first, copy second (H 07:56:29.303 / .436, lot
   10030). The one unseen order, a copy first and then the host's own script, is stopped by the game (R1).
   A guest that has the item from its own world: its script's award is skipped, as today, but the lot is named to the host all the
   same, unless another game named it in the last 30 s. Else the host would lose it.
3. The "dead" flag that the same script set just before the test goes to the host at once, not after its 20 s of settling: a host
   that walks in then finds the enemy dead.
4. **`owner_table_release` (host).** The claim gets the end the game would have given it. An entry is dead when its owner is
   this host, the block is not loaded here (`loaded_blocks_cached`), not in the host's own list and not in any member's
   list. A pass is made only when every guest has at least one block in its list (one that joins or loads has none, and what it
   had is not known). Dead for 10 s without a break: released with the game's own call at an unload with nobody left,
   `0x140C978F0(MOM, &0u64, &block)`: it erases the pair, clears the own set and tells the members (0x36 with owner 0). At
   most 8 a pass, one pass a second (each is one small reliable message per member, see 01).
   The claim itself stays as it is: the host stays the arbiter for a map only the guest has, which works today.
5. **`guest_alone_watch` (log only).** Host: each block that only a guest has, for how long. Guest: per block, how many
   host-only scripts ended at their world test, with their ids. Joined by block and time, these name what a real evening
   apart loses. 04's guest line ("the host does not have this block loaded") is written by the host's half instead: only
   the host knows it.

## Changes

- `crates/unseamless-core/src/reward_tail.rs` (new, pure): `tail(list, entries, index)`, `Tail::lots` / `flags` with the
  caller's parameters, `award_after_wait`, `each_given_once`.
- `crates/unseamless-core/src/owner_table.rs` (new, pure): `dead(owners, me, loaded_here, lists)`, `Held` and `due`, `only_guest`.
- `crates/unseamless-coop/src/guest_alone.rs` (new): the reward test, the release and the two watch lines.
- `crates/unseamless-coop/src/solo_rules.rs`: the reward test in `log_my_world_now`, only when nothing before it answered; the tick
  after `block_owners`; `host_owner_id` out of the claim; switches, stamp.
- `crates/unseamless-coop/src/flag_sync.rs`: `deed_flags_now`, `share_settled` (the end of the 20 s wait, now one function for both).
- `crates/unseamless-coop/src/items_both.rs`: `event_lot_skipped` and the 30 s memory of lots named by another game.
- `party_view.rs`, `temp_life.rs`: 04's guest line and its helper go.
- check-source: `0x140C978F0` = `40 55 56 57 48 8B EC 48 83 EC 50 48 C7 45 D0 FE FF FF FF` (called, not hooked), landmark
  `0x140C977A0` = `4C 8B DC 57 48 83 EC 30 49 C7 43 E8 FE FF FF FF`. No new hook, no RETN_ARITY row.

Text fixes of the leftovers below (no switch):
- `travel.rs` `second_load_check(caller)`: silent for `GRACE_TRIP_CALLER`; other callers keep the line.
- `solo_rules.rs` `repair_item_text`: the verdict is `banners::entry_lit` (+0x12), not +0x10.
- `boss_rules.rs` `OwnDeath::watchdog`: not due while the death's own chain moved in the last 6 s (`OwnDeathTrace`), and
  "every other player was down" is kept for the whole death once it was true.
- `leave_watch.rs` press probe: the line ends with ` - the pouch was used` when the whistle bit or a pouch use follows
  (the interact button is also the pouch's button).

## Live switches

| name | index | default | off means |
| --- | --- | --- | --- |
| `guest_script_rewards` | 254 | on | build 27: only the host's copy of a script awards |
| `owner_table_release` | 255 | on | build 27: a claimed entry stays until the session ends |
| `guest_alone_watch` | 256 | on (log only) | no lines |

Stamp `[defaults 2026-12-28k]`. No new progress kind.

## State, lifecycle, failure paths

- 1: nothing stored in the game. An unreadable list, index or lot: the game's answer. Session over in the 0-5 s between the
  test and the award: the guest is home and its script runs there as in single player.
- 1: the guest already has the item: the award is skipped as today. The host is loading, dead or in a scene: the copy waits
  in `items_both`'s queue as today. Link lost before kind 22 left: the host misses its copy (as with any reward today).
- 4: runs only with lobby 3, not loading, all lists readable; any unreadable list: no release in that pass. A guest loading
  that block at the same moment finds it unowned and gets it from the host with its state (the game's normal first visit).
- 4: bytes differ: no release, one line, build 27.
- Mixed builds: 29 guest on a 27 host: both get the item (27 knows kind 22). 27 guest on a 29 host: as today. The release is
  the host's alone; 0x36 with owner 0 is a normal game message for any build.

## Log lines

- `guest_alone: event {id} in block {b}: reward test answered "my world" - lot [{l}], flag [{f}] sent at once` (40 a load).
- `solo_rules: owner table: {n} dead entries released ({blocks}), {k} left`; from 100 entries once: `owner table at {n} of 128`.
- Host `guest_alone: only the guest has {n} blocks ({first 6}) - since {s} s`, `.. no block is only the guest's any more - after {s}
  s`, on change of what has lasted 10 s, 60 a session.
- Guest `guest_alone: block {b}: {n} host-only scripts ended ({first 12 ids})`, when the block is
  left (or the session ends), 300 a game. A started event (id, slot, parameters) counts once, however often a rest
  starts it again.

## Tests

`reward_tail::tests`: `the_named_enemys_reward_counts` (90005300, test at 13), `the_field_boss_after_the_kill_counts_at_the_
start_it_does_not` (90005860, 30 and 6), `a_tail_with_a_flag_scene_or_message_is_the_hosts` (90005390, 90005861, 11002800),
`a_test_before_any_wait_is_the_hosts` (10003726), `lots_come_from_the_parameters`, `a_lot_without_a_flag_is_the_hosts`.
`owner_table::tests`: `a_block_nobody_has_is_released_after_10_s`, `a_block_the_guest_still_has_is_kept`, `a_block_loaded_
here_but_missing_in_the_list_is_kept`, `at_most_8_a_pass`, `another_owners_entry_is_never_touched`.
`a_map_is_the_guests_alone_when_the_host_has_none_of_it`; `guest_alone::tests` (three: the two lines, the walk through a member's
list); `items_both::tests::a_skipped_award_is_named_unless_it_came_from_the_other_game`; `travel::follow_wait_tests::a_map_trip_is_no_second_load`;
`boss_rules::tests::a_moving_death_chain_is_not_stuck`; the repair text test with +0x12.

## Research before code (PORT item 196; answers in the implementation notes)

- R1: that the item lot call `0x140564170` gives nothing when the lot's flag is on (strongly implied: 90005860 calls it at
  every map start with the boss dead).
- R2: run `award_after_wait` over the decode: 315 sites, 182 maps, 13 event ids; every difference explained.
- R3: whether a member's list entry goes when it leaves (`0x140C965F0`); if not, ignore lists of ids not in the roster.

## The full design (not built)

Rule: the game that alone has a block loaded runs that block's my-world scripts; the block's own scripts only.
- **Which tests**: 1003[12-14] and 3[26] for an event whose map (event +0x7C) is on the "guest alone" list, sent by the host
  (new kind 79; the host decides, from its own table). "May update this map" would follow the owner table by itself.
- **Start** (the host has not had the block for 10 s, is not loading): scripts that ended at their test must start again.
  The game's own pair is a block's event unload and load, `0x140588290` / `0x140587D60([0x143D6EC60], &block)`.
- **End** (the host begins to load the block): the guest runs the same pair with the answer back to "another world", after
  sending every flag it still holds; the host's scripts start from the flags, as at any map start. Order: flags, then the
  guest's stop, then the host's start. Never while a boss bar of that map is up on the guest: then the HOST's copies get
  "another world" until the fight ends, and take over after it.
- **Always the host's**: common.emevd (map -1, 492 instances: story, endings, Melina, Roundtable), time and weather, respawn
  points, NPC quest steps (90005702-90005704, 433 instances; npc_steps has one writer), NPC signs and invaders.

Why it is not provably safe:
1. Scenes: a guest's 2002 waits for the host's 0x68 (`0x140573A58`, lobby 6). 47 instances in 25 maps would hang for ever.
   07 solves this for one event only. Proof: 07's own scene seen live, then its rule for any map event.
2. The restart: the pair ran live three times (G 22:57:26, 22:59:16, 23:11:26), always OUT of a session. Restarting a
   map's scripts around awake enemies puts ambushers back to sleep and switches AI off again. Proof: a list of start-up
   character commands per script, and one live restart in a session.
3. Character state: what a script did to a character (hidden, AI off, invincible) lives in each game. Whether the block
   state 0x43 carries it when the host arrives was not shown. Proof: read `0x14050D640` and `0x1404DE4A0`.
4. A running boss fight: nothing shows that the bar, the AI switches and the defeat step survive the host's arrival, and the
   guest's own defeat step has never run without a host copy. Proof: 05 and 06 seen live first, then 196's `far_boss_on_guest`.
Next step once 07 is seen live and decision 5's lines show a real case: scripts that only set flags (1,076 instances in 255
maps; no character, no scene), guest-started only, with the end rule above.

## Leftovers of the log sweep

| line | cause | felt by the player | fix |
| --- | --- | --- | --- |
| G 22:58:29, 22:59:06 "warps by itself, a second load" | HIGH: both are the player's own trips on the map (return 0x596686, target 10002976, the grace it stood at). The first follows 4 dead grace presses (22:58:21-23); the second follows the host's trip offer, closed unanswered at 22:59:01.6 with a menu open | yes, the dead grace, not the warp | the grace: 03 (flag 11102790). The line: text fix |
| "repair did not take", 7 graces (71000-71002, 71007, 71008, 76101, 76102) | HIGH: it took. All read +0x12 = 2 or 3, the level the rest prompt asks; the verdict reads +0x10, which is always 0 | no | text fix |
| G 22:56:27 a death that "waited over 12 s" | HIGH: nothing waited. 6.0 s the dying itself (the same in every log), then the visiting player's chain 1.5 + 3.3 + 3.3 s: reload at 14.1 s. The limit fell from 20 s to 10 s the moment the host was alive again | barely: a visitor's YOU DIED lasts about 2.8 s longer than the host's (8.1 against 5.3 s) | text fix. The longer chain is the game's; left alone |
| G 22:52:31.12 one failed grace press | HIGH: not a grace press. Interact is also the pouch button; the player called Torrent: whistle animation 50191 and the mount reach the host at H 22:52:23.94 (G 31.7) | no | text fix |

## Still unknown

- What happens at 128 entries was read, never seen.
- 14 named-enemy instances and 2 others stay the host's: their lots are not in the regulation, or have no item flag.
- 8 scripts that award and then set a networked flag (90005390 and kin) stay the host's in this build.
- Whether a guest kill in a map the host lacks also pays the host its runes: not looked at here.

## Implementation notes

Built 2026-12-28, not run in game (PORT item 196).

- **R1: yes.** Both ways the lot is rolled (`0x140555FE0`, `0x140556A90`) read the row's item flag (`0x140556386`, `0x140556E39`) and
  leave the row out when it is on; the script call passes 0 for the byte that would skip that. So the 30 s guard on the host
  is not built: the game is the guard. A host that skipped the call would also not have named the lot to a third player.
- **R2: 315 places in 182 maps, exactly as planned**, with the maps' entry events 0 and 50. With their other entry events (100,
  150, 200, 250) it is 326 in 188 maps; new is 1248552800 at 44 (two lots). 77 of the lots are chains of rows; every later row has a flag
  of its own. One place, 30102490 at 3, never counts: its script ends a guest at 0. Two instances of 90005301 name no
  dead flag; their lot's flag still keeps it to one.
- **R3: yes.** A member's removal (`0x140CB71E0`) calls `0x140C965F0`, which hands its blocks on and frees its list. A list is made for
  every member when it comes, the host's own included (`0x140C95D20`). An in-place join hands every loaded block over again (instant_join
  step 3), so the list is right after it too.
- **The release is the game's own.** `0x140C978F0` lets owner 0 through (`0x140C975C0`), erases both entries, sends 0x36 and touches a
  block's tracker only if this host has the block loaded, which it has not.
- **Found while building: the host would have lost the item** when the guest has it from its own world: the guest's award is skipped
  before anything is sent, and the dead flag is set. The skipped lot is named now (decision 2).
- The guest's count is by started event, not by test: a rest starts every script again.
- Leftovers: the press line comes 1.5 s after the press, with what it read at 0.5 s: the live whistle began 1.1 s after the
  button. Up to eight presses wait at a time, so four dead presses in two seconds give four lines. "The pouch was used" is the
  whistle bit or this player's own pouch panel open.
- The death that "waited": "moving" is a step of the chain (4063, 4090, 4042, the death step, the go-home) in the last 6 s.
- With three or four players a guest's reward still goes to the host only (guests have no link to each other), as before.

### Review (2026-12-29)

- **The guest's count took all copies of a common event for one (fixed, log only).** They all have slot 65535 (543 of 543 lines on
  2026-12-10), so twelve named enemies (90005300) read as one script. The parameters an event was started with are part of its identity
  now; a rest starts it with the same ones. Test: `guest_alone::tests::a_map_left_is_said_with_its_scripts`.
