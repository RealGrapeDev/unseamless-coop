# Fix plan, 2026-12-28 (build 27, played 2026-12-10) -> build 29

Build 27 (HEAD 6bf939b; plan `docs/plans/2026-12-09b/`, PORT 170-185; live switches 227-236; stamp `[defaults 2026-12-09r]`)
was played by the owner (host) and a friend (guest) on 2026-12-10 about 22:39-23:13 UTC: the Chapel, Melina and Torrent,
rides, the Roundtable, Margit, Gostoc's gate, Stormveil, Godrick, then a reconnect loop.

Logs: host `run/unseamless-coop/logs/unseamless_coop-1796942430-19060.log`, guest
`dist/session-logs/2026-12-10-23-13-08_Partner_<id>/logs/unseamless_coop-1796942330-24756.log`. The guest's clock runs about
7.8 s ahead (7.72-7.90 s over the evening). In the specs H = host clock, G = guest clock.

Build 29 is made FROM BUILD 27. Build 28 (branch `origin/build-28`, made by another tool, never run) is not a base: its
claims were checked again one by one, its fixes are not taken, its switch names are not used.

NEW for this plan: every vanilla event script (587 files), the talk scripts, the regulation and the map files can now be
read offline from the owner's own copy. That is why causes that looked random before are now single instructions. Nothing of
that data goes into the repo beyond ids, instruction indexes and numbers.

Status: specs 01-10 built and reviewed, 11, 12, 13, 14 (part A), 15 and 16 built, 11 and 13 corrected after their review, 17 merged from the render work
tree, all uncommitted in the working tree; nothing of 01-16 run in the game, 17 only without the co-op features.

## The one thing behind most of it

The game asks "the player", "my world", "am I leaving" in many places. In a co-op session of ours the answer differs by
place: we changed some of the places and not the others. Every report below is one such pair of answers that disagree.
The fixes make ONE answer per question and delete the older partial ones:

| question the game asks | one answer in build 29 | spec |
| --- | --- | --- |
| where is the player (entity 10000)? is the player dead, or at 1 HP? | any party member, for what a script does to the world (one layer: `party_view`) | 04, 05 |
| is this helper going home? | only when it really is | 02 |
| does this map's temporary state still hold? | while the map is loaded here, as in single player | 03 |
| is this visitor in the boss fight? | yes when it stands inside a started fight | 06 |
| whose world is this rest scene in? | the resting player's, from the start to the end | 07, 08 |
| is this player the owner, or a helper, at a boss fog? | each half of a fog lets the guest in, whatever its script's number | 12 |
| whose hit, gesture or spell is this? | whoever makes it | 15 |
| is this boss's story done in the player's own world? | yes when the boss is dead there | 16 |
| is this flag the story's, or this player's own? | the story's, unless this player bought, got or handed in something | 13 |
| is this body a visitor's (its team, its runes, its spirits)? | the owner's rules hold for it | 14 |

## What the session showed, item by item

### 1. The guest rested at the Torrent grace: no Melina, then stuck (high) -> specs 07, 08

The rest event on the guest was told "your world", but its cutscene step asked again, was told "not yours", and waited for a
host message that never comes. Two seconds later the host's world reset restarted the event halfway. It had switched on a
lock (flag 9001) that the grace menu, Melina and standing up all wait for, and only that event switches it off. Leaving the
session freed the guest after almost two minutes. Fix: the guest's own rest scene plays, skips and ends on its own game, and
a lock or a wait can no longer outlive its event. The "scene was skipped to keep you connected" message (five times) was
wrong each time: the scenes had finished.

### 2. Torrent stutters (high on the mechanism) -> spec 10

A rider on screen is only hung on the horse. The horse's copy jumped to its place one to three times a second: our faster
sync had cut the distance at which the game jumps from 1.33 m to 0.53 m. Once the whole pair also stood 150 m away, because
a copy made mid-world starts from the wrong origin. Both are corrected at the horse, where the movement is.

### 3. No jump-on (high) -> spec 09

When the partner mounts, its horse still sleeps on the other game. The game then takes its "was already riding" path and sits
the rider down at once. It sleeps only because of a permission that this game can give itself. Fix: wake the horse first, then
run the game's real mount. Also: a partner who is riding while the other game loads is now seen riding.

### 4. The host dying first at the Grafted Scion lost the fight for both (high) -> spec 05

The loss hangs on one test of the HOST's body: dead, or exactly 1 HP. This time nothing held the host at 1 HP: 455 - 124 -
165 - 165 = 1. And a really dead host would have lost it too. Fix: the test says "not lost" while another player stands. The
same layer keeps three later bosses (Maliketh, Rykard, Radahn) from freezing when the host is down and the guest fights on.

### 5. The talisman pouch window stuck again (high) -> spec 02

At a kill the game locks EVERY button of a helper it is about to send home, and only a load opens them. We cancel the trip
home and kept the lock: the window could not be closed, graces and doors were dead too. It happens only when the guest counts
as a helper, which changes from load to load; that is why it came and went. Fix: no trip home, no lock.

### 6. The guest got a Rune Arc from Margit (high) -> spec 02

The original game's thank-you to a summoned helper. It is not given to a guest who stays; the guest gets the host's reward.

### 7. Graces behave like the Roundtable table (high) -> spec 03 (and 02)

The flag "this player is at the Roundtable" came to the guest when the HOST went there, and nothing ever ends such a flag on
a guest. Every grace then offered the table's prompt, with its narrow spot. Fix: a map's temporary flags end when that map
is left, for all maps (672 such flags in 190 scripts). Some of the dead presses were the button lock of 5.

### 8. The gate after Gostoc opens only for the host (high) -> spec 04

The owner was right: it is the boss-start fault again. That fix covered scripts recognised as boss starts, not the question
they ask. The gate's script looks for the host's body only. Fix: 334 such triggers in 112 scripts count any party member.
And our own "no phantoms" rule had stopped the guest from waking enemies and ambushes at all; that is undone.

### 9. Godrick ignored the guest (high) -> spec 06

Twenty bosses in the exe, Godrick among them and Margit not, delete a visitor from their target list unless it carries a mark
the game gives when a visitor walks in through its own fog script. Letting the guest in first skipped that step. Fix: do the
step, and keep the mark on the copies.

### 10. Found in the logs: after Godrick the guest was dropped at every rejoin (high) -> spec 01

A world reset sends about 330 small messages at once; the game's network library takes 256 per player and closes the
connection at the next one. After a rejoin our own rule also kept the network thread slow for 10 s, exactly when the reset
runs. Fix: a larger share of the pool that is there anyway, and a reset always runs on the fast tick. Resets stay.

## Corrections to the investigation

- Godrick's phase change (10002811) does not stop for a host lying dead inside the arena: it has its own branch. Radahn's
  DEFEAT (1252382800) does wait for a living host and had been missed. (05)
- The immediate region test `0x140582070` takes six arguments, two on the stack, not four. (04)
- Between loads only maps that were LEFT may be swept of temporary flags, not every unloaded map: scripts set flags of other
  maps on purpose. (03)
- After an in-place return the whole "leaving" word of the event proxy goes (bit 9 blocks the loss handler as bit 0 does);
  the two investigators who touched it had said "leave it" and "bits 0-1". (02)
- The dead grace presses at G 23:02:01-10 stood under the button lock as well as the Table flag. (02, 03)
- Event 950 lives only 3 s after a rest: that is why the two games' copies did not trigger each other, and why its sharing
  is switched off on the guest. (07)
- The lock 9001 is cleared only for an owner that ended early; event 910 leaves it on by design. (08)
- The second allocation of the receive pool is not checked by the game: the larger pool ships only if the allocator is
  understood. (01)
- Found by the builder of 02 and 03: bits 5-8 of the proxy's word are the seat at a grace, so a join in place clears 0x203
  only. The flag 11102790 can reach the guest before the host's new place does, so the maps the host enters are swept as well
  as the ones it leaves. (02, 03)
- Found by the builder of 04: 2003[11] with an inside test also fits two field bosses' own bars (2049430830, 2052400202); their
  2000[2] 0 tells them apart. Three wake-ups say "my world, or type 1" instead of "type 0 or 1"; they count as asking both. (04)
- Found by the builder of 05: the shape "a step that stops for a dead player" also fits 900 and 910, so it asks for a boss's state
  too; the game's dead test turns true only seconds after 0 HP, so a covered death counts from 0 HP. (05)
- Found by the builder of 06: the region X8 of the fog scripts is a strip 1 to 7 m deep just inside the fog, not the arena (all
  128 gates read), so players are followed through it instead of being asked for once a second. And the "entered" flag did
  travel, through our own flag sync; it is each game's own now. (06)
- Found by the builder of 07 and 08: with the state messages read away the rest is 25 a second only for a calm host; one that sits at
  a grace sends 350 "effect given" messages a second (0x24, 0x26). They cannot be dropped, so the last of each is kept and handed
  back. A guest's grace counter for Melina never reached its own save. A restarted event is found again but no longer waits, so the
  stored wait asks that too. A guest walker could never skip a boss intro (the skip key asks for "the current scene", -1). (07, 08)
- Found by the builder of 09 and 10: the game plays a mount again for a rider who already sits on the horse, so a ride sent again
  from the saddle is finish, mount, finish, and a game that shows it already ignores it. The map's origin moves in steps of 8 m, so
  the horse's wrong origin is corrected exactly, once, and anything that is not such a step is left alone. (09, 10)
- Found by the builder of 01: the shared send pool is (player limit - 1) * 256 chunks, 1280 in our sessions, not 4096; the
  limit and both pools are now set together in the session's settings. The allocator is understood; 239 is built. (01)
- Found by the review of 04 to 08: 10002811 does stop for a host dead OUTSIDE the arena, and reads it inside now; a boss start
  outlived neither a wait nor a late fog flag once the guest had crossed the strip, and a held host blocked the later encounters
  for good; the host's scene first played Melina twice on the guest; the reset for a guest's join ignored the host's own scene.
  All four fixed. (04, 05, 07, 08)

- Found by the builder of 11: a guest that has an item from its own world skipped the script's award before anything was sent,
  so a host elsewhere would have lost it; the lot is named to the host now. The planned 30 s guard on the host is not needed: the
  game leaves out every row of a lot whose item flag is on. The maps start scripts through 100 to 250 too: 326 reward places in
  188 maps, not 315 in 182. (11)

- Found by the builder of 12: the Chapel's fog has no visitor's half either, so a guest left outside a running fight there had no way
  in. And a guest that went first at a copied fog never got the "entered" flag of 06. Both in 12. (06, 12)
- Found by the builder of 15: 20012821 (the last boss's second grab) is no deed but a loss; it makes the boss untouchable until the
  world starts over. It stays each player's own, and on the host it no longer ends the other player's fight. One more hidden thing
  counts a guest's hit (1040532680): 15 scripts, 14 of the audit's. (15)

- Found by the builder of 13: 25 of the 89 "story" release flags are scrolls and prayer books handed to a merchant, the same thing as a
  bell bearing, so they are each player's own too. The learner also hid a flag the engine sets when an NPC script ends; that one is
  told apart by its call now. The repair of flags already missed waited for the owner's word on who beat the boss; it is spec 16. (13)
- Found by the builder of 14: the helper's team comes from one function with two callers, so it is answered there; nothing is
  written into the parameters and nothing has to be put back. (14)
- Found by the builder of 16: a late 9116 (Maliketh) would burn the capital, a second time where it has burned, so it is not repaired;
  9130 (Radahn) only where the star has fallen. The audit had overlooked the Fire Giant's 9131. (16)

## What was read twice

For this plan the following was read again, independently of the investigators: every hook, call and landmark byte in the
specs (peek.cjs); the scripts 950, 960, 3041, 901, 902, 910, 50, 9005800, 9005801, 10010020, 10010030, 10010031, 10012810,
18000020, 10003726, 10002500, 10003731, 10003734, 10002811, 13002811, 16002811, 1252382800, 19002800, 11100790, 90005250,
90005502, 90005600, 90005790, 90005793, and a sweep of every dead / HP test on the player and of every type 0 / 1 test; the
exe's event update, 0x31 send and receive, scene handler, dead / HP / region / distance tests, chunk test and close, button
lock, flag clears and mode switch, target deletion and 4260 giver, boss list, horse chase, ride receive and ready bit; the
live lines of the gate, the Chapel, the two banners and lot 5410, flag 11102790, the grace presses, the 950 sequence on both
games, the five drops, R5's five closes and Godrick's 179 reads. The rest (param rows, damage arithmetic, message counts per
reset, tick statistics, position checks, the 334 / 17 / 130 counts) is the investigators' and is marked by its research item
where a fix leans on it.

## What gets built

| spec | key | what | switches | PORT |
| --- | --- | --- | --- | --- |
| [01](01-a-world-reset-no-longer-drops-the-guest.md) | `send_budget` | send limit per partner, fast tick at resets, receive pool | 237-239 | 186 |
| [02](02-the-going-home-lock-and-the-helper-reward.md) | `leave_lock` | the button lock, the proxy after an in-place return, the helper's lot | 240-241 | 187 |
| [03](03-temporary-flags-end-when-their-map-is-left.md) | `temp_flags` | temporary map flags follow the map | 242 | 188 |
| [04](04-any-party-member-counts-where-a-script-asks-where-the-player-is.md) | `party_place` | place tests, boss starts, own type, flags at once | 243-245 | 189 |
| [05](05-the-loss-asks-the-whole-party.md) | `party_loss` | the Chapel's loss; steps that need a living host | 214 kept, 246 | 190 |
| [06](06-the-guest-is-marked-as-in-the-boss-fight.md) | `fight_mark` | the "entered" step and effect 4260 | 247-248 | 191 |
| [07](07-a-guests-rest-plays-its-own-scene.md) | `own_scene` | the rest scene is the guest's own; the link lives | 209 kept, 249 | 192 |
| [08](08-no-orphaned-rest-lock-or-scene-wait.md) | `rest_lock` | owners for the lock and the wait; R5 corrected | 250, 229 kept | 193 |
| [09](09-a-partners-mount-plays-the-mount.md) | `ride_mount` | the real mount; a partner already riding | 251 | 194 |
| [10](10-the-ridden-horse-moves-without-jumps.md) | `horse_motion` | no jumps, the right origin | 252-253 | 195 |
| [11](11-a-map-only-the-guest-has-loaded.md) | `guest_alone` | a deed's reward where only the guest has the map, the owner table, four log texts | 254-256 | 196 |
| [12](12-every-boss-fog-lets-both-players-in.md) | `solo_feel`, `fog_rules` | both halves of every boss fog, found by what they do | none (`guest_boss_fog_first`, `guest_fog_follow` kept) | 197 |
| [13](13-quest-and-boss-flags-are-not-held-back.md) | `story_class`, `flag_flutter`, `flag_sync` | boss-story and quest flags shared and kept at home; the learner; hand-ins to merchants each player's own | 258 | 199 |
| [14](14-the-guests-body-follows-the-hosts-rules.md) | `guest_body` | the guest's team, random waits, twig, lost runes, spirits (part A) | 259-260 (`guest_rune_drop`, `spirit_ashes` got more) | 200 |
| [15](15-a-hit-or-gesture-counts-for-whoever-makes-it.md) | `hand_waits` | hidden walls, seals, gestures, spells, the rise beasts, one fog wall | 257 | 198 |
| [16](16-the-missed-boss-story-flags-are-set.md) | `story_repair` | boss-story flags the own world missed in builds 23-28 | 261 | 201 |
| [17](17-render-fixes-in-the-co-op-dll.md) | `render-tune` (crate), `mem_ask` | dark flicker, far shadows, short stops, ray-tracing updates, the timing log, the cheap memory question; no profiling session in the DLL | none | 202 |

New progress kinds: none. Build 27 uses up to 78 (65-78 all taken); the next free one is 79. Kind 72 (distance start) is no
longer sent (04), kind 70 no longer sent but still answered (07); neither number is reused.

## Build order

One after another in the repo, in the order of the numbers. Each must build and pass before the next. Why this order, and
what they share:

| file (`crates/unseamless-coop/src/` unless noted) | specs |
| --- | --- |
| `solo_rules.rs` (switches, `gate_chr_type`, `log_my_world*`, `world_reset`, `reset_busy`, the owner table) | all |
| `net_watch.rs` | 01, 07 |
| `instant_leave.rs`, `instant_join.rs` | 01 (reset window), 02, 03 |
| `flag_sync.rs` (`gate_set_flag`, `gate_award_lot`) | 02, 03, 04, 08, 11, 13 (the shop table, the learner, `own_hand_ins.rs`) |
| `guest_body.rs` (new), core `guest_body.rs`, `story_class.rs` (new) | 14, 13 |
| `boss_clear.rs`, `leave_watch.rs` | 02 (the second also 11) |
| `world_mirror.rs` | 03 |
| `party_view.rs` (new), `boss_start.rs` | 04, 05, 06 (11: the first loses a line) |
| `guest_alone.rs` (new), `items_both.rs`, `travel.rs` | 11 |
| `solo_feel.rs` (the fogs), `fight_mark.rs` (which fogs are gates), core `fog_rules.rs`, `party_place.rs` | 12 (15: `filled_script`; 14: a spirit patch, `runes_only_event`) |
| `hand_waits.rs` (new), core `hand_wait.rs` (new) | 15 |
| `flag_sync/story_repair.rs` (new), core `story_repair.rs` (new) | 16 |
| `door_watch.rs` (`span_now`, `ask_os`), `world_mirror.rs` (`in_heap`), `app.rs`, `build.rs`, `mem_ask.rs` (new) | 17 |
| `boss_rules.rs`, `draw_watch.rs`, core `wipe.rs` | 05 (the first also 11) |
| `boss_intro.rs` | 04 (walker), 05, 07, 08 (`find_running`) |
| `cutscene_watch.rs`, core `cutscene.rs` | 07, 08 |
| `solo_feel.rs`, `boss_watch.rs` | 06 |
| `horse_watch.rs`, `partner_motion.rs`, core `motion.rs` | 09, 10 |
| `hook.rs` (RETN_ARITY), `scripts/port/check-source.cjs` | 01-07, 09 |

Hard dependencies: 05 needs 04's `party_view`; 06 needs 04's `in_region` and gate_chr_type rule; 08 assumes 07 removed the
8 s safety; 10 builds on 09's node reads. 01, 02 and 03 stand alone and make every later test session survive.

## Live switches of this batch

Append at the end of Live / LIVE_NAMES / LIVE_ON; build 27 ends at 236 (237 entries), build 29 at 261 (262 entries). Build 28
used 237-248 for other things; it was never run, so the numbers are free, but none of its names is used.

| index | name | spec | default | stamp |
| --- | --- | --- | --- | --- |
| 237 | `send_budget` | 01 | on | `[defaults 2026-12-28a]` |
| 238 | `reset_fast_tick` | 01 | on | `[defaults 2026-12-28a]` |
| 239 | `recv_pool_large` (reserved if 01 R2 is not answered) | 01 | on | `[defaults 2026-12-28a]` |
| 240 | `kept_guest_prompts` | 02 | on | `[defaults 2026-12-28b]` |
| 241 | `role_reward_veto` | 02 | on | `[defaults 2026-12-28b]` |
| 242 | `temp_flags_follow_map` | 03 | on | `[defaults 2026-12-28c]` |
| 243 | `party_place` | 04 | on | `[defaults 2026-12-28d]` |
| 244 | `guest_own_type` | 04 | on | `[defaults 2026-12-28d]` |
| 245 | `networked_flags_now` | 04 | on | `[defaults 2026-12-28d]` |
| 246 | `held_host_alive` | 05 | on | `[defaults 2026-12-28e]` |
| 247 | `fight_entered_step` | 06 | on | `[defaults 2026-12-28f]` |
| 248 | `fight_copy_mark` | 06 | on | `[defaults 2026-12-28f]` |
| 249 | `scene_net_drain` | 07 | on | `[defaults 2026-12-28g]` |
| 250 | `rest_lock_guard` | 08 | on | `[defaults 2026-12-28h]` |
| 251 | `mount_real_branch` | 09 | on | `[defaults 2026-12-28i]` |
| 252 | `horse_no_jump` | 10 | on | `[defaults 2026-12-28j]` |
| 253 | `horse_anchor` | 10 | on | `[defaults 2026-12-28j]` |
| 254 | `guest_script_rewards` | 11 | on | `[defaults 2026-12-28k]` |
| 255 | `owner_table_release` | 11 | on | `[defaults 2026-12-28k]` |
| 256 | `guest_alone_watch` (log only) | 11 | on | `[defaults 2026-12-28k]` |
| 257 | `guest_hand_waits` | 15 | on | `[defaults 2026-12-28l]` |
| 258 | `story_flags_kept` | 13 | on | `[defaults 2026-12-28m]` |
| 259 | `guest_random_waits` | 14 | on | `[defaults 2026-12-28n]` |
| 260 | `guest_team_as_host` | 14 | on | `[defaults 2026-12-28n]` |
| 261 | `story_flag_repair` | 16 | on | `[defaults 2026-12-28o]` |

Kept with a new rule (same index, name, default; text updated): 6 `no_coop_phantoms`, `guest_boss_fog_first`,
`guest_fog_follow` (12), `guest_world_drawing` (15), `guest_rune_drop` and `spirit_ashes` (14), 161 `boss_start_any_player`, 209
`guest_rest_story`, 214 `scripted_loss_host_dies`, 224 `rider_no_snap`, 229 `cutscene_start_stall`.
Retired (index and name stay, "retired in build 29: ...", gate nothing): 195 `boss_start_distance` (04), 223
`mount_after_horse` (09), 232 `horse_origin_fix` (10). Still reserved: 168 and 169 (answered by 240), 191, 196.
If a research stop rule keeps a part out, its switch ships "reserved: not built in build 29 (see PORT item N)".

## Code that goes

The 2002[12] hold, the veto / restore / spent latches and the 4290 lines (05); the distance words, refusals and block compare
of boss starts (04); the ready word, its verdict hold and the 8 s safety of the rest story (07); the network-byte juggling of
LeaveAction1 (02); the mount replay's wait order (09); the origin fix and the far-horse ride end (10); the pinned shapes of
9005800 and 9005801 (12).

## Owner decisions (defaults the specs use)

Nothing needs an answer before the build.

| choice | default |
| --- | --- |
| 1. The guest no longer gets the helper's Rune Arc after a boss, only what the host got (02). This turns round the written "kept, no item is blocked" of 2026-12-07b; it follows your report. | yes |
| 2. The Chapel, host down first, then the guest falls too: YOU DIED, then the Stranded Graveyard with its arrival scene. The short falling scene is left out for a host who is really dead (05). | yes |
| 3. The Chapel, host down first, then the guest wins: the host comes back in the Chapel beside the guest and both leave by the ledge (05). | yes |
| 4. A guest's own Melina meeting is seen by the guest only; the host keeps its own for its own rest. Torrent is shared as today (07). | yes |
| 5. A guest wakes enemies and ambushes by walking in, as in the original (04). Fights start more often on the guest. | yes |
| 6. A guest who walks into Stormveil's dark-room trap springs it for both, once the host is free (04). | yes |
| 7. Bell bearings: "each player has to turn their bell bearing in" (your decision, 2026-12-28). Scrolls and prayer books given to a sorcerer or priest work the same way (13). | yes |

## What normal play will show (no test sheet)

- Any rest or rejoin: a peak line, sometimes over 256, and nobody dropped (01).
- Any boss kill: "button lock released", the popup closed on the first press (02).
- A host trip to the Roundtable: "11102790 from the host refused" on the guest; graces answer with row 6101 (03).
- Gostoc's gate, or any gate: "peer copy inside ... answered yes" (04).
- The Chapel with the host down first: "masked", held, then a win at 10012020 or a wipe to 18002020 on both (05).
- Godrick: "entered flag 10002806 set", "copy #1 marked yes", targets that change after hits (06).
- A guest's first rest at Gatefront: 9001 on, scene played here, end released, 9001 off, Melina's offer (07); no "cleared" line
  (08).
- Any partner's mount and ride: nodes 0 -> 3, horse jumps 0 (09, 10).
- Any named enemy or field boss: "reward test answered my world" on the guest, one item each; a ride through several areas: "dead
  entries released" on the host; the two apart: which maps only the guest had, and the host-only scripts that ended there (11).
- Rykard, the Mimic Tear, Patches, Fortissax, the Putrescent Knight, Ymir: "is an owner's fog", "asks for a co-op helper - yes" on the
  guest (12). A hidden wall the guest hits: "hand wait: event 90005525 (hit)" (15).
- Any boss from 9101 on: "story flag 9104 (also a shop release) shared" and "own world: flag 9104 on written" on the guest; a bearing the
  guest hands in: "this player handed an item in .. kept in its own world too" (13).
- The friend's first load at home: "repair: boss 10000800 is down, story flag 9101 was off - set" (16).
- A guest's join: "a helper's body takes team 1"; the Carian Study Hall: its enemies fight the guest too (14).
- Any start: `render-tune: started` in the co-op log and a `render_tune-*.log` beside it; `mem_ask: 1000 memory questions ..` (17).

## Mixed builds

No message changes. A build 27 partner keeps playing; both builds warn as today. What a 29 HOST fixes for a 27 guest: drops,
the gate, boss starts, the Chapel, Godrick's targeting. What a 29 GUEST fixes for itself on a 27 host: popup, graces, Rune
Arc, Melina, mounts and rides it sees.

## Still open (not in this build, with the line that will settle it)

- A map only the guest has loaded: scripts of "my world" run nowhere there. Their rewards for a kill are given now; the rest is
  designed in 11 and not built. 11's two lines say what an evening apart loses.
- 12 scripts that join a place with the player's own effect or item, 33 personal pop-ups, and NPC steps that ask "the player
  rests" (six quest scripts): only the host's own body or rest counts (04, 08).
- Of the boss-story flags builds 23-28 kept from the guest's own world, 9116 stays off there, and 9130 where the star has not fallen
  (16).
- The guest's type still turns to 0 at its own first death (14, part B: build 30).
- The guest's free sprint in fights, seen in the sweep: not investigated. (The rest of that sweep is explained in 11: the "second
  load", the grace-list repair, the death that "waited", the failed grace press. Each was the log's
  wording; the dead graces behind the first are 03's.)
- Not exercised in this session: 210 (spirits from the record), 226 (swap highlight), 227 (title leave), 228 (two requests).

## Confidence, honestly

Causes: high for all ten (script or exe read and the logs fit; one alternative each tried and refuted). Fixes: high for 01,
02, 03, 04's gate and 06 (they restore a step or value the game itself uses); medium-high for 05, 09, 10; medium for 07 (the
game's own functions, but this path has never run with a guest's lobby word) and for 05's second rule. Each has a fallback in
its research section. Not one line of this has run in the game.

## Gates for the whole batch

`cargo test --workspace`, `cargo clippy --release -- -D warnings`, the release build, `node scripts/port/check-source.cjs
"<eldenring.exe>"` exiting 0 with every new prologue and landmark `matches` and `arity ok` for each new returning hook; no
Cargo.lock change but the new workspace members of 17. Research first (read-only, listings only in the session scratchpad), answers in PORT 186-202 and in each
spec's "Implementation notes". Then a review per spec, a fixer, a second review; commit and publish are the owner's.
Leave the untracked `140a65a00.txt` in the repo root (a stray listing) out of every commit.
