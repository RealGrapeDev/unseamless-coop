# 07 - A guest's rest plays its own Melina meeting, start to end, on its own game

Date: 2026-12-28 (plan). Labels and clocks as in 01.

Source: owner 1 "The guest sitting at the torrent grace did not start the first melina encounter. However they got stuck
in the grace." (the "stuck" half is finished in spec 08).

## Goal

A guest who has not met Melina rests at one of her graces and gets the meeting, the talk and Torrent on its own game, in
the host's world too, wherever the host is and with any number of players.

## What is true today

- LIVE: G 22:47:35.64 the guest rests; the host answers "ready"; G 36.35 event 950's "is my world" is answered 1; G 36.37
  9001 on; G 36.405 951, 953, 9021 on; G 36.406 its scene instruction 2002[3] (60420005) with lobby Client. No play request
  follows. G 38.40 the followed world reset. G 41.59 the HOST rested itself; its 0x68 plays on the guest as a direct play
  (play request edx 0).
- STATIC: the scene handler `0x140573960` asks "whose world" a second time, by the lobby word (`[session+0x0C]`): 3 = play
  and send 0x68; 6 (guest) = store a wait for the host's 0x68, answer "done"; else = play here through `0x140573C60`. We
  answered the first question "yours" and left the second "not yours", so 950 waited for a message nobody sends.
- STATIC, new in this plan: 950's main wait is "conditions met OR 3 seconds" (instructions 28-32), then it ends if they were
  not met. So 950 is alive only for 3 s after a rest or a load. That is why the host's own 950 did not pass on the guest's
  0x31 (its window was over), and it leaves one hole: two players resting within 3 s could pass each other's 950.
- STATIC: skip (`0x140AABC90`) acts locally only when the game is neither host nor client; the finish waits for the host's
  end word (`0x140AA81E0` sets scene bit 0x10 for a guest, `0x140AA8420` waits for 0x40, `0x140AA7FE0` sets it).
- STATIC (587 scripts): exactly two events play a scene off a rest: 950 (eight graces, scenes 60420000-60420007) and 3041
  (15000020, own-world guard 1003[14], flags 11109657 / 3002). Six of 950's graces need the counter 955, which event 960
  (common event 0, instructions 157-164) counts; build 27 skips those on a client load.
- LIVE (older logs): a guest alone in a scene reads none of the host's per-frame messages; its 2048-chunk pool ran dry about
  5 s after the host's full rate came back (2026-12-09) and the link dropped. This scene lasts over 22 s.

## Why earlier fixes missed it

Build 26 left the switch reserved on a wrong reading (951 was already on). Build 27 assumed "the guest's 2002[3] plays as a
direct play", true only when 950 is NOT running there. Build 28 would have the host send a 0x68 without playing: the
guest alone in the scene with the host at full rate, a lost link instead of a stuck grace, refused with two guests.

## Decisions

PRINCIPLE: an event that is told "this is your world" gets a scene that is its own too: start, skip and end. No message
is involved, so no host state, distance, build or player count can hold it.

1. `OWN_SCENE_EVENTS = [950, 3041]`. On a Client these always get the own-world answer (3[26] and 1003[14]); no ready word,
   no timer. 950 then checks 9000, the distance and its counter itself.
2. At that same answer the event's sync bit (`event +0x3C` bit 1) is cleared on this guest, as the game's own 2000[2](0)
   does: it neither sends nor takes 0x31, so nobody's meeting can start or answer another's.
3. On a client load (build 27's part B) the inits of 960 are kept besides 950's.
4. Start: `boss_intro::guest_step` (existing hook at `0x140573960`), for an own-scene event, makes the call of the handler's
   solo branch: `0x140573C60(rcx bank object, rdx &u32 out, xmm2 time (the handler's xmm1), r9 event, [+0x20] u32 index =
   [[event+0xD0]+4], [+0x28] args, [+0x30] u8 1) -> al`; args = `[event+0xD8]`, else `0x140CE3A30([event+0xC8],
   [[event+0xD0]+0x10])`. Bytes `48 8B C4 4C 89 48 20 48 89 50 10 55 56 57 41 54` and `48 8B 41 08 48 85 C0 74 11 48 8B 48
   78`. It registers the event's own wait for the scene's end, as in solo. Args unreadable: answer 1 with no scene; the
   event then finishes, 9001 goes off and Melina still comes.
5. Skip: the prompt shows for an own scene (`prompt_answer`, `only_follower_failed`); a press sets manager +0x14C |= 0x200,
   the solo branch of `0x140AABC90` (the write `fallback_done` already does). Nothing is sent.
6. End: each frame, when the current scene is an own scene and its +0xBC has 0x10 and not 0x40, call `0x140AA7FE0(scene)`
   (bytes `8B 81 BC 00 00 00 A8 10 74 0D`), whatever the lobby says: a link lost mid-scene cannot hold it. For the end-wait
   rules an own scene's finish counts as the host's end.
7. A 0x68 for an own-scene event is dropped when this guest's own scene with the same cutscene id plays or ended under 60
   s ago; otherwise unchanged, so a guest still watches the host's meeting.
8. **The link lives through it.** While ANY scene plays on a Client, kinds 0x01 and 0x04 (state messages, about 3,500 of
   the 4,200 a half minute; the next one replaces them) are read away each frame with the game's own poll `0x140CB1EE0(sm,
   kind, buf, len)` (bytes `48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18 57`), at most 64 a frame. The rest is about 25
   messages a second: over a minute of room in 2048 chunks. combat_watch ignores these reads. (239 of spec 01 doubles it.)

## Changes

- `crates/unseamless-core/src/own_scene.rs` (new, pure): the two events, `keeps_init(slot, event)`, `drop_second(own, id,
  since)`, `drains(role, playing)`. From `melina.rs` go `RestReady`, `held_rest_verdict` and the HELD_* times.
- `crates/unseamless-coop/src/solo_rules.rs`: decisions 1-3 in `log_my_world`, `log_my_world_now`, `story_init_skip`;
  sending kind 70, the 8 s safety and the messages "Melina cannot come now" / "Melina's meeting could not start" go. Kind
  70 is still answered (a build 27 guest).
- `crates/unseamless-coop/src/boss_intro.rs`: decisions 4, 5, 7.
- `crates/unseamless-coop/src/cutscene_watch.rs`: `OwnScene { cutscene, load, at }`, decision 6.
- `crates/unseamless-coop/src/net_watch.rs`: decision 8 (called by cutscene_watch's frame).

## Live switches

209 `guest_rest_story` keeps index and default; its text changes (decisions 1-7). New: `scene_net_drain`, 249, on; off: the
messages wait in the pool. Stamp `[defaults 2026-12-28g]`.

## Lifecycle

Rest -> the guest's own rest step resets its own events -> 950 passes and its scene plays in the same frame -> the host's
answer to the rest (a followed world reset) is deferred, the scene is busy -> 950 ends, 9001 off -> the grace script spawns
Melina with the offer -> the reset runs 1 s after the scene -> Torrent's acceptance reaches the host as today
(melina_share). The host sees nothing of the guest's meeting; its own waits for its own rest if it has not had it.

## Failure paths

- Link lost or session ended mid-scene: decision 6 ends it; the trip home waits for the scene as today.
- Quit to title in the scene: the game's own path; the record goes with the load.
- Guest dies: cannot in the scene (the game holds the player); its copy at the host is a resting character.
- Bytes differ: decision 4 off, and with it 1-3 for these two events (never the half state of build 27).
- Mixed builds: a 29 guest needs nothing from a 27 host. A 27 guest is as before.

## Log lines

- `own_scene: 950 scene {id} played here (answer {al}); sync bit off`.
- `own_scene: skip by this player` / `end released` / `0x68 for {id} dropped (own scene {playing|{s} s ago})`.
- `melina_story: common event 0 on a client load: 950 and {n} counters (960) started, {k} others skipped`.
- `net: own scene {s} s, drained 0x01 x{a} 0x04 x{b}, other kinds unread {list}` every 2 s.
- Expected order: `9001 on`, `played here`, states 0x8f..0xa3, `end released`, `9001 off`, `talk command 128 ... 20006`.

## Tests

`own_scene::tests`: `only_950_and_3041`, `950_and_the_960_counters_are_the_only_kept_inits`, `a_second_0x68_is_dropped_
only_for_the_same_scene`, `state_messages_drain_only_on_a_client_in_a_scene`; `melina::tests` updated (a pre-guard init is
never skipped); `boss_intro::tests::an_own_scene_never_stores_a_wait`.

## Research before code (PORT item 192)

- R1: 2003[66] reads the sync bit for its "networked" word (`0x14056D12E`). With it off, flags 951, 953, 9001, 9021 are set
  for this game only: wanted. Confirm that our own-save write ("own world: flag 951 on written") follows either form;
  else write 951 and 953 home explicitly.
- R2: which kinds besides 0x01 and 0x04 pile up over a guest rest with its reset (sum of "messages sent to" in the host log).
- R3: the pool's `0x140CB1EE0` read has no other effect (`0x142042C50`: unlink one message, free its chunks, return the
  length): settled statically; answers PORT 121's R5.
- Fallback if decision 4's call cannot run with lobby word 6: play through the direct path a no-event 0x68 uses
  (`0x140573BC0`, live-proven on guests) and set the event's end condition by letting 2002[3] answer 0 until that scene
  is over.

## Still unknown

- The path has never run with lobby word 6 (the functions are the game's own; the reader above was not contradicted).
- What the guest's copy suffers while its player sits in a scene and the host's world runs on: log its HP before and after.
- Which talk script sets 11109657 (3041); the design does not need it.

## Implementation notes

Built 2026-12-28 (PORT item 192). Nothing has run in the game.

- **R1.** Confirmed. The setter call and its return site are the same with the sync bit off; only "put it on the game's flag list"
  changes. 951 and 953 are written home as before. Found with it: 960 counts through another function (`0x1405D3530`) that no hook
  of ours sees, so a guest's count never reached its own save, and at home the grace then reads as found and is never counted. Once
  a second the own save's counter now follows upwards (guest in the host's world, own 951 off).
- **R2.** The spec's "about 25 messages a second" holds for a calm host (median 27), not for a host that sits at a grace: 0x26 (its
  player got an effect) up to 218 and 0x24 (a character did) up to 117 a second, 350 together: 2048 chunks in 6 s, 4096 in 12 s,
  the scene lasts over 22. They cannot be thrown away like 0x01 and 0x04: they are reliable, and one may be the only word of an
  effect that lasts. So the last of each (who, effect) is kept and handed back to the game's own read after the scene, with its
  time, which the game's handler already takes into account. What stays in the pool then: 27 (median), 61 (90th percentile), 79 (97th) a second.
  A host that dies meanwhile sends 0x0E and 0x31, up to 217 a second: not handled, 19 s with the larger pool.
- **R3.** Confirmed, plus the manager's statistics counters.
- **Decision 4** runs as written; no fallback needed. Its bytes, the argument resolver's and the finish function's are one gate
  (`own_scene_ready`): without all of them, or with `intro_by_walker` off in the switch file at start, no event is told "yours".
- **Decision 7** also takes a 0x68 of the same scene off the event system's queue: one the host sent just before this player's own
  scene began waits there (950 runs here, no wait stored) and would have played the same scene again after it.
- **Decision 8** drains only while the game has not asked for 0x01 itself for 250 ms, so nothing is taken from a game that still
  reads. It is its own file, `scene_drain.rs`, not part of `net_watch.rs`.
- **3002** ("seen", set by 3041) stays a guest's own, like 951: the host gets that scene at its own rest.
- **Two old faults in the path decision 5 uses** (build 25): the current scene's address was one step short, and the skip key asks
  with -1, which was compared with the scene's id. A guest walker's skip of a boss intro never reached the host. Both fixed.
- **Gone:** `RestReady`, the hold, the 8 s safety, both messages, kind 70's sender and kind 71's reader (a 71 meant for a build 27
  guest is ignored).

### Review (2026-12-28)

- **Decision 7 knew one order only.** When the host's 0x68 plays here already, the guest's own 950 queued the same scene again. The
  step asks first (`own_scene::own_start`): the same scene runs, whoever started it -> taken over as this player's own, the step
  waits for its end; seen under 60 s ago -> done; else played.
