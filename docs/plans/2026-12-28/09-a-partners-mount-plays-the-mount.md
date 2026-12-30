# 09 - A partner's mount plays the game's own jump-on; a riding partner is riding after a load

Date: 2026-12-28 (plan). Labels and clocks as in 01.

Source: owner 3 "The Torrent jump on and animations are still not working".

## Goal

On every game a partner whistles, jumps on, rides and jumps off as on its own screen, on the first mount too, and a game
that loads next to a riding partner sees it riding.

## What is true today

- STATIC: the ride receive `0x140478580` plays a mount (kind 3) only if BOTH copies are active: ride nodes 3/4, both placed
  from the message, event W_RideOn (referenced nowhere else in the exe). With the horse parked it only stores "pending pair
  5/6" (`0x1403F76A0`). When the horse then becomes active, its activation step calls `0x1404752F0` -> `0x140475990` once,
  which puts both straight into nodes 5/6, seated: the game's restore of "this player was already riding".
- LIVE: 7 of 7 mounts (5 on the host, 2 on the guest) went that way. Host: kind 3 at H 22:51:04.950, the horse active and the
  rider cut from the jump-on (2101104) to sitting (2100000) in one log frame at 05.052, the real kind 5 only at 05.835.
- STATIC: the horse stays parked because `0x1403F8800` waits for a "ready" bit that packet 0x17 sets (`0x1404E1960` ->
  `0x1404DB980`). That packet carries a handle and one authority byte per character, no state: a permission. The game sets
  the same bit itself for a character it generates (`0x1404BC610` -> `0x1404DF6A0([WorldChrMan+0x1E5E0], &handle, 1)`).
  LIVE: about 50 ms from 0x17 to an active horse; the wait for it was 100-600 ms.
- LIVE: after the host's load at H 22:50:46 the riding guest floated with no horse until it dismounted: `resend_mount` sends
  only while the rider's raw node is 3, which is the 0.9 s of the jump-on; the saddle is 5.
- Jump-offs with an active horse play today (nodes 7/8 for 180-860 ms).

## Why earlier fixes missed it

Build 26's `mount_after_horse` (223) kept the pending pair while it waited, and the game uses that pair in the very frame
the horse becomes active: the replay always came too late (0 replays in two builds). Items 41, 116 and the nudges tried to
make the permission arrive sooner; nobody read that it is only a permission.

## Decisions

1. In the tick that takes a kept kind 3 whose horse is parked, in this order:
   a. clear the pending pair, `0x1403F76A0(rider, horse, 0)`, before the horse can activate;
   b. run today's summon (it never reads the pair; trigger it by the kept message, not by "pending 5");
   c. set the horse's ready bit the game's way: `0x1404DF6A0([WorldChrMan+0x1E5E0], &handle, 0)`, a copy of the 8 bytes at
      horse +0x70, authority 0 (the horse is the partner's);
   d. when the horse is active (about 3 frames), run the kept kind 3 through `0x140478580`: the game does nodes 3/4, the
      placing and W_RideOn. The real kind 5 seats the rider.
   Kinds 5, 6 or 4 arriving meanwhile are kept in order and run after it.
2. Safety: horse not active after 1 s -> the pair goes back (`.., 1`), build 27's result; `sync_now` and the nudge stay as
   backup. A copy raw 3 for 3 s with no kind 4, 5 or 6: the game's own finish request `0x140475190(ride module, 1)`.
3. **A partner already riding.** `resend_mount` sends when the raw nodes are 3/4 or 5/6. For 5/6 it first sends the game's
   finish `0x140478EA0(rider node, horse node, 1)`, then kind 3 through the existing vtable +0x48 send. Receiver: a kind 5
   for a rider on foot up to 1 s before a kind 3 means "already riding": 1b and 1c, but the pair is LEFT, so the game seats
   them itself. No false jump-on.

## Changes

- `crates/unseamless-core/src/motion.rs` (`flip` module, pure): `mount_plan(nodes, horse, kept)`, `already_riding(kind5_age,
  node)`, `resend_due(rider, horse)`.
- `crates/unseamless-coop/src/horse_watch.rs`: `mount_waits`, `keep_ride_msg`, `replay`, `summon`'s trigger, `resend_mount`.
- `crates/unseamless-coop/src/solo_rules.rs`: the switch; 223's text "retired in build 29: mount_real_branch".
- check-source: `0x1404DF6A0` = `40 57 48 83 EC 40 48 C7 44 24 20 FE FF FF FF`, `0x140478EA0` = `40 55 56 57 48 83 EC 30`,
  `0x1403F76A0` = `4C 8B 51 18 33 C0 48 85 D2 74 06`, `0x140475190` = `84 D2 74 08 C6 81 9E 01 00 00 01 C3`. All called,
  none hooked.

## Live switch

`mount_real_branch`, 251, on; off: build 27 (the pair, seated at once). Stamp `[defaults 2026-12-28i]`.

## State, lifecycle, failure paths

- One wait per rider; dropped when the rider leaves the player set, the handle resolves to another object, or a load starts.
- Any of the four byte checks differs: switch off with one line, build 27.
- The partner dies, dismounts or leaves during the wait: its kind 6 runs after the kind 3, or the wait is dropped with the
  copy. Link lost: the copies go.
- Mixed builds: decision 1 needs only the game's own messages (a 27 partner's mount plays here). Decision 3's kind 5 is
  ignored by an older receiver, which behaves as today.

## Log lines

- `mount: horse active {n} ms after kind 3, nodes 0 -> 3 / 0 -> 4, rider animation {a}, kind 5 after {m} ms`. Good: n under
  100, `a` stays x1011xx until m is about 870.
- `mount: pair put back after 1 s (horse {state})`; `mount: already riding - seated by the game`; `mount sent again (raw
  {r}/{h})`.
- Each ride message also logs the horse copy's animation id (build 27 does not).

## Tests

`motion::flip::tests`: `the_pair_is_cleared_before_the_horse_wakes`, `the_kept_mount_runs_once_and_in_order`, `a_sleeping_
horse_gives_the_pair_back_after_a_second`, `a_kind_5_before_a_kind_3_is_already_riding`, `resend_in_the_saddle_too`,
`a_stuck_jump_on_is_finished`.

## Research before code (PORT item 194)

- R1: W_RideOn on a rider copy whose animation messages already play the jump-on: does it restart it? About 50 ms at most.
  If the live line shows a cut, skip the event when the copy's animation is already the jump-on (nodes and placing only).
- R2: whether the first mount after a join (587 ms) waited for the permission or for the model: the line's n answers it; the
  1 s put-back covers a model.

## Still unknown

- The owner's "and animations" may also mean the horse's movement animations; the new field in the ride lines settles it.

## Implementation notes

Built 2026-12-28 (PORT item 194). Nothing has run in the game.

- **R1.** Not answerable from the exe: what W_RideOn does to a jump-on that already plays is in the behaviour file. The game
  fires it for its own mounts under the same conditions, so it is fired here too. The "seated" line says when the animation's
  time went back; then the event is to be skipped, as written above.
- **R2.** As planned: the line's n answers it. The activation asks for the model besides the permission, so the 1 s covers it.
- **Decision 1.** As written. The ready bit is set every frame until the horse is active (setting it again changes nothing),
  not once. The later messages keep their own gap to the mount and run one a frame; a dismount only from the saddle, because
  the game drops it anywhere else.
- **Decision 2.** The pair does not go back when the ride's end or dismount was read during the wait. If the horse copy was
  made again meanwhile, the new one gets the pair.
- **Decision 3, corrected.** The game's receive skips a mount only for a rider who is still jumping on; for one in the saddle it
  plays the jump-on again. With re-sends at 0, 1.5 and 4 s that would have shown false jump-ons that never end. So the sender
  sends finish, mount, finish, and a receiver that shows the ride already turns the mount into a finish, which does nothing.
  A build 27 receiver is seated correctly after its load, but may twitch for a frame or two at the two later re-sends.
- **Log lines.** Two instead of one: "horse active" when the mount runs, "seated" when the rider sits.
- **Switch text** of 223: "retired in build 29: ... (mount_real_branch)".
