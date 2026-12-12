# Fix plan, 2026-12-11 (build 27, the fourth playthrough) -> build 28

Build 27 (commit 6bf939b on `port-2.7.2.0`) was played by the owner (host) and a friend (guest): the Chapel's Grafted
Scion, Limgrave, Melina and Torrent, the Roundtable, Margit, Gostoc's gate, Stormveil and Godrick. The owner reported ten
problems. Times below are the host log's clock.

Status (2026-12-12): specs 01-08 built on branch `build-28` (PORT 186-197, live switches 237-248, stamp
`[defaults 2026-12-11b]`); specs 01-03 revised after review. The core rules are unit tested; the DLL was only
compile-checked (windows-gnu `cargo check` and `clippy` clean; lib tests compile but do not link here). Nothing was run
in the game. Every item now has a fix or a mitigation; see each spec's "Unknown" section for what is still a guess.

## The ten reports, item by item

### 10. After Godrick the guest disconnects and reconnects forever (high) -> spec 01

Every member-disconnect after Godrick came 170-330 ms after a world reset on the host (a rest, or an instant-join
reset). Why a world reset drops the guest is not known. Spec 01 measures the link on every reset and, once a drop is
seen within 1 s of a reset, skips world resets while another player is in the session (mitigation, not a cause fix).

### 4. The host dying first at the Grafted Scion still sends both to the Stranded Graveyard (high) -> spec 02

Build 27 skipped the 2004[12] immortality bit (log line at 22:42:24.775), yet the host's HP still stopped at 1 at
22:42:35.8 and the scripted loss event 10010030 fired from hp == 1 at 22:42:36.6. A third floor that holds the host at
1 HP is still unknown. Spec 02 puts the host down at once when the event fires with the host still alive (any HP) and the floor bit off and
the guest alive, and (revised) vetoes effect 4290 on the players too, so the two candidate floors are off together.

### 5 and 6. The guest's item popup never closes; the guest gets a Rune Arc from Margit (high) -> spec 03

At 23:01:51.04 the guest's game was handed a copy of the host's reward (lot 10000) while its own boss-defeat scene was
still settling; the item-get queue went to "waiting" and never emptied, whatever the guest pressed, until the next load
at 23:02:12. At 23:01:56.01 the guest's own game awarded lot 5410 (mode 6) from eldenring+0x5f046e: the reward the game
gives a summoned helper, here a Rune Arc. Spec 03 vetoes that helper reward in a session (the guest gets the host's copy
instead) and holds a guest's reward copy for up to 180 s after a defeat (revised) until a load has ended 2 s ago. What gates the game's
handout of the helper reward is not known (the hold bit read 0).

### 1. The guest resting at the Torrent grace got stuck in the grace (medium) -> spec 04

The guest's rest asked the host, the host answered ready, event 950 ran on the guest (951 on, cutscene 60420005), and
the scene stalled in state 0x495 / 0x621 until the stall guard aborted it after 10.8 s ("The scene was skipped to keep
you connected"). Melina then came from the host's game (the mirror). Cause found (2026-12-11): the host never sends the 0x68 for a guest's own 950. Spec 04 has the guest ask for it
(241) and stops the start-stall guard closing a started scene (242).

### 7. Any grace after the Roundtable acts as the Roundtable (medium) -> spec 05

The Roundtable grace 11101950 still sits in the guest's grace list after its cutscene; the guard from build 26 (217)
never fired. Why the prompt sticks is not proven; resting there leaves the guest standing. Spec 05 (243) removes a Melina left
half-dismissed or carried through the in-place switch home, the best lead, and logs the Melina controllers at each
press answered 0.

### 8. The guest cannot open the gate after Gostoc (medium) -> spec 07

No door event was seen on the guest's game. Cause found: event 10003734 tests entity 10000 (the host) only. Spec 07 (246) counts the partner's copy.

### 2, 3, 9. Torrent stutter and mount, Godrick ignoring the guest (medium) -> specs 06 and 08

Torrent: the horse node read "-" 24 times; position updates ran at about 7 a second while riding; one 144 m jump.
Godrick: all 177 target checks picked the host. Mount (3): cause found, the pending pair left in place (244). Stutter
(2): separate paces, a guess (245). Godrick (9): cause unknown, a replan when stuck on the host (247).

## Specs

- 01-reset-bound-drop.md: reset_drop_guard (237), PORT 186.
- 02-chapel-floor-kill.md: chapel_floor_kill (238), PORT 187.
- 03-guest-boss-reward.md: helper_reward_veto (239) and boss_reward_after_load (240), PORT 188 and 189.
- 04-guest-rest-story-scene.md: rest_story_scene_ask (241) and start_stall_after_start (242), PORT 190 and 191.
- 05-melina-full-remove.md: melina_full_remove (243), PORT 192.
- 06-riding-partner.md: mount_plays_jump (244) and ride_pair_pace (245), PORT 193 and 194.
- 07-guest-approach-gate.md: guest_approach_triggers (246), PORT 195.
- 08-boss-target-share.md: boss_target_share (247), PORT 196.
- 02 revised: chapel_4290_veto (248), PORT 197.
