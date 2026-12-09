# 11 - A riding partner mounts, dismounts and moves smoothly on the other game

Date: 2026-12-09 (plan). Labels and clock as in 01.

Source: reports "the guest's mount and dismount show no jump on/off, and they sit before the horse appears (host's
view)" and "the guest's nameplate stutters while riding (host's view)". Merged: both are the remote rider and its horse
copy.

## Goal

A partner's mount and dismount play their jump animations with the horse visible, and a riding partner (and its
nameplate) moves as smoothly as on foot.

## What is true today

- LIVE: ride end resync "still linked 84 ms / 75 ms after the ride end (a dismount start; words disagree 5 frames)"
  at H 00:56:16.79, 01:16:06.30 and on the guest 01:16:14.34. STATIC: core `motion.rs` `ride_end_resync_due` =
  `(since_end >= settle || v.disagree)`, so `disagree` skips DISMOUNT_SETTLE (3 s) and spec 2026-12-08/03's F2 calls the
  game's ride end 75-84 ms in, cutting the jump-off (high).
- LIVE: H 00:55:29.72 one frame: rider pending 5 / horse in backread -> summoned, horse "not active", rider "active, draw
  true"; the horse active 120 ms later and already at 7 m/s. Other mounts 67-120 ms, once 569 ms. INFERRED
  (medium-low): the 0x12 kind 3 arrives while the horse copy is parked; our summon `0x14065ACB0` resolves the pending
  pair before the horse is active.
- LIVE: riding windows 00:55:35-00:56:15: rider snaps 70-183 per 5 s at 46-48 applies/s (0-2 on foot), max step
  1.2-1.5 m; other players' horses at the game's own pace (58-66 applies, no floor). Our nameplates are off; the tag is
  the game's. Driver inferred (medium).

## Decisions

1. Dismount: `disagree` counts for a dismount start only after DISMOUNT_MIN (the copy's measured raw 7 -> 0, about 1 s)
   or when the flip watch shows real flipping.
2. Mount: a kind 3 with the horse parked summons the horse without consuming the pending pair, waits until it is active
   (nudge as today, cap 1 s), then replays the kept 0x12 kind 3 and any kind 5 meanwhile through `0x140478580`.
3. Riding smoothness: while this game's own horse carries its player, its 0x04 record goes in the forced every-frame
   passes, and the F4 receive side keeps the floor for every-frame horse records; in the chase jmp-back hook a rider
   copy in raw 5 on an active horse copy gets time base max(floor, error / 18 m/s), so it never snaps. No position is
   written. 3's two parts ship together.

## Research before code (PORT item 168)

1. r1: `0x14065ACB0`'s pending-pair branch: does a summon with no pending pair leave a riderless active horse? r2: which
   node state requests the jump-on with an active horse. r3: is replaying a kept message safe (lifetime, caller's
   expectations)? Fallback: keep the rider copy undrawn (the game's draw flag) until the horse is active (no "seated on
   air", still no jump). Stop rule: neither -> 223 reserved, probes ship.
2. Dismount fallback: if a real flip needs the early unlink, keep disagree only when the flip watch counts frames >=
   STEP_M.
3. r4: which position the game's name tag projects and the frame order chase -> ride link -> tag; r5: the sender's
   rider sample vs its horse's place; r6: whether a horse copy uses the same chase. Tag reads the model after the ride
   link -> the horse record (decision 3 first half) is the lever. Fallback: decision 3's time-base part alone.

## Changes

- `crates/unseamless-core/src/motion.rs` (pure): `ride_end_resync_due` with DISMOUNT_MIN; `rider_time_base(error,
  floor)`.
- `crates/unseamless-coop/src/partner_motion.rs`: the chase hook's rider time base; the horse floor on receive; probes.
- The ride message path (`0x140478580` handler hook, where 2026-12-08/03 lives): the parked-horse mount order.
- The 0x04 sender: the own horse in the every-frame passes.
- `crates/unseamless-coop/src/solo_rules.rs`: `DismountWaits` (222), `MountAfterHorse` (223), `RiderNoSnap` (224), stamp
  `[defaults 2026-12-09j]`.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `dismount_waits` | 222 | on | behaviour | build 25: disagree ends a dismount at once |
| `mount_after_horse` | 223 | on | behaviour | build 25: the pair resolved with the horse parked |
| `rider_no_snap` | 224 | on | behaviour | build 25: rider snaps; horses at the game's pace |

## Log lines

- Per remote rider 0x12: kind, ms since its previous kind, horse active bit, rider/horse node raw states at receipt and
  each change for 2 s, the rider's anim id per change.
- Per resync: dismount age, flip watch flipping or not.
- Per 5 s riding window: rider snaps; rider-to-horse distance mean/max; the horse copy's applies/s, step
  mean/spread/max, own snaps; chase error and time base at each rider snap.

## Failure paths

- Mount wait cap (1 s) runs out: the build 25 order, logged.

## Tests

`motion::tests`: `a_dismount_with_disagreeing_words_waits_for_its_animation`, `a_rider_on_an_active_horse_never_snaps`.

## Proof from normal play

Every mount and dismount: the node state sequence shows 1/2 -> 3/4 -> 5 with the horse active, no resync before
DISMOUNT_MIN; riding windows with rider snaps near 0.

## Still unknown

- The other ride ends ("dismount state, no message read", no resync); the tag's position (r4).

## Implementation notes

Built 2026-12-09, NOT run in game (PORT item 168). Switches 222 `dismount_waits`, 223 `mount_after_horse`, 224
`rider_no_snap`, all on, all built; stamp `[defaults 2026-12-09j]` (superseded by spec 12's `k` in the same build).

- Research (static, read-only). r1: the summon `0x14065ACB0` as horse_watch calls it (mount byte r9 = 0) places the
  horse, clears its backread and plays the horse's summon event 20000; it never touches the pending pair (only its mount
  byte path mounts or stores the pair). r2 (what resolves the pending pair once the horse is active): not found; the
  mount-wait lines answer it ("linked by the game ... before the replay"). r3: the 0x12 receive tests both copies active
  (`0x1403F2AE0`, +0x1C8 bit 4), reads only the message's own fields (+0x4, +0x10, +0x1C, +0x20, +0x34, the kind +0x38),
  keeps no pointer to it and returns 1, so a kept copy of its first 0x3C bytes can be run through it again. r4-r6 (the
  tag's position, the sender's rider sample, a horse copy's chase) were not researched; decision 3 ships both halves.
- Decision 1: core `motion::flip::DISMOUNT_MIN` (1 s); `RideEndView` gains `flipping` (partner_motion's flip watch) and
  `dismount_waits`; a dismount start's disagreeing words count only after DISMOUNT_MIN or while the copy flips (the
  fallback's rule folded in). The resync line now names the flip watch and the switch.
- Decision 2: the ride receive hook keeps a kind 3 or 5 read with either copy not active in a fixed atomic slot (4
  slots, no lock); horse_watch's frame turns a kind 3 into a wait (`MountWait`), waits for the summoned horse to be
  active (`mount_wait_step`, `MOUNT_WAIT_MAX` 1 s), runs the kept mount through the game's receive (`REPLAYING` keeps
  the hook from keeping its own replay), clears the then obsolete pending pair through the receive's own call
  (`0x1403F76A0`, `PENDING_PAIR_PROLOGUE`, a leaf), and runs a finish read during the wait at its own gap after the
  replay (`saddle_due`). Out of time: nothing changed (the game's own order). A kept mount counts as mounting for the
  summoned horse's nudge watch. Deviation: the pending pair is left as the game stored it during the wait (r1: the
  summon does not consume it), and the fallback (rider undrawn) is not built.
- Decision 3: partner_motion hooks inside the chase's apply at `0x1403D659B` (`RIDER_CHASE_PROLOGUE`, 14 bytes with a
  short jump ilhook relocates; check-source matches) where xmm2 holds the error's length; a rider in the saddle (raw 5)
  of an active horse copy, in the per-frame apply (return address at rsp+0x128), gets `motion::rider_time_base` (at
  least error / 18 m/s; a jump needing over 2 s is left to the game). horse_watch publishes the riders each frame
  (`set_riders`) and whether this player is linked to its horse (`own_horse_carries`); enemy_sync sends the own horse in
  every forced pass while it carries this player (`own_horse_paced`). The receive side's floor for every-frame horse
  records was already F4's rule. Deviation: the hook is a second one inside the apply, not the entry hook (the error is
  only known there).
- Lines: `horse_watch: ride message kind k from rider ... (N ms after kind p); horse active/not active, rider node a,
  horse node b, rider animation id` and `ride trace of rider ...` per change for 2 s (copy_flip_watch, 200 a session);
  `horse_watch: mount_after_horse: ...` (60 a session); `partner_motion: riding window 5.0 s: rider chase applies n (r
  time bases raised; rider_no_snap on), snaps s (last at error e m, time base t s), largest error, rider-to-horse
  distance mean/max; horse 0x04 applies r/s` (120 a session). Not logged: the horse copy's step mean/spread and own
  snaps (the enemy snap count has no per-character split).
- Tests: `motion::tests::a_dismount_with_disagreeing_words_waits_for_its_animation`, `a_rider_on_an_active_horse_never_snaps`,
  `a_parked_horse_mount_waits_for_the_horse`; `partner_motion::tests::the_rider_hook_sits_inside_the_apply`;
  `horse_watch::tests::a_kept_mount_holds_every_field_the_receive_reads`;
  `solo_rules::live_default_tests::riding_switches_sit_after_melina_anim_mirror`.

