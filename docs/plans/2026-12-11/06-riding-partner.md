# 06. The other player's Torrent: the jump-on plays, rider and horse share one pace (items 2 and 3)

## Problem

- Item 3: on the other game a partner's mount shows no jump-on; the rider pops straight into the saddle.
- Item 2: a riding partner stutters on the other game (the rider slides on its horse).

## Evidence

Item 3 (high confidence; all 7 mounts in both logs, host and guest):

- The 0x12 kind 3 (mount start) arrives while the horse copy is parked. The game's receive stores a pending pair "rider
  5 / horse 6" (straight into the saddle): host 22:50:37.91 ("rider pending 5 ..., horse pending 6").
- horse_watch's summon runs in the same frame; the horse is active 101-601 ms later. In that frame the game resolves
  the pending pair itself: rider node 0 -> 5, skipping 1/2 and 3/4, animation cut from the jump-on (...101104) to the
  saddle idle (...100000): host 22:50:38.4982, guest 22:51:02.6011.
- The `mount_after_horse` replay (spec 2026-12-09/11) never runs: every wait ends "linked by the game N ms after its
  mount, before the replay": host 22:50:38.50, 22:51:05.05, 22:51:59.74, 22:52:24.08, 22:52:31.77; guest 22:51:02.60,
  22:52:38.53. That spec left the pending pair in place during the wait on purpose (its deviation), so the wait saw
  `linked` and dropped.
- The kind 5 (mount finish) came 868-1280 ms after the kind 3, every time with the horse already active (not kept).

Item 2 (medium-low confidence):

- The rider copy and the horse copy are smoothed by two systems: the rider by the player chase (slack 1.05, its floor,
  raised to error / 18 m/s by `rider_no_snap`), the horse by the enemy chase fed by 0x04 records (slack 1.1, a 2-frame
  floor, no floor after a 50 ms gap).
- Rider-to-horse distance swings: riding windows mean 1.23-1.36 m, max 1.77 m (guest 22:53:08.60). The rider's step
  spread doubles while riding; enemy snaps rise to 8-17 per 5 s during rides (no split per character). Rider snaps are
  already 0 (build 27).

## What is built

- Item 3 (`horse_watch::mount_waits`, core `motion::flip`): while a kept mount waits, its horse is parked, the rider's
  pending value is 5 and horse_watch's summon for that pending mount has run, the game's own pending-pair call
  (`0x1403F76A0`, the call the receive makes for a parked kind 4) clears the pair (`flip::parked_mount_clear`). The
  summon needs the pair stored, so the clear always comes after it (in the frame the kept message is taken: the summon
  runs first in the same frame). Should a parked finish store the pair again, it is cleared again. When the horse is
  active nothing links the rider, so the wait's replay runs the kept kind 3 through the game's receive (nodes 1/2, the
  jump-on) and the real kind 5 finishes the mount. The wait running out (1 s) with the pair cleared puts it back
  (`MountStep::Restore`: build 27's order, the game links it when the horse is active); a replay whose receive fails
  with the pair cleared puts it back at once. `mount_wait_step` takes `pair_cleared`.
- Item 2 (`partner_motion`): while a rider is in the saddle of an active horse copy (`horse_watch::riders_for_motion`),
  its horse copy's record apply gets a 3-frame floor (`motion::RIDE_PAIR_FRAMES`) at any gap (never the floor-off path),
  and the rider's chase the same 3 frames times 1.1 / 1.05, so both close the same share of their error each frame,
  still at least error / 18 m/s (`motion::ride_pair_time`); an error that would need over 2 s (a real jump) is left to
  the game's snap.

## What is only logging

- `horse_watch: mount_plays_jump:` lines (own budget, 60 a session): pair cleared (rider/horse pending after), put back
  (wait ran out, replay failed), horse active with the pair cleared and replayed (nodes and the rider's animation), a
  rider gone with the pair cleared. The "linked by the game" line says whether the pair was cleared.
- `partner_motion: riding pair` every 5 s while riding (120 a session): the rider's offset on the horse split into
  fore-aft (along the horse's heading from its own steps), sideways and vertical, mean and spread each; the horse's own
  step mean and spread; frames with only the rider sample, only the horse record, both or neither applied; the gaps
  between the ridden horse's applies (under 25, 50, 100 ms, longer); the ridden horse's own snaps (counted apart from
  the enemy snaps); floors the pair pace raised.
- `partner_motion: riding pair: rider error` (40 a session): any rider error over 10 m, with its time base, both copies'
  block words and chunks, ms since the rider was first seen in the saddle and since the last block change of either.

## Still unknown

- Whether the replayed kind 3 on an active horse plays the whole jump-on before the real kind 5 arrives (it came
  287-1100 ms after the horse went active here), and whether the copy's synced animation and the node's own fight.
- Whether clearing the pair can delay the horse going active (static research found nothing that reads the pair for
  that; the summon never touches it). The restore at 1 s is the fallback.
- Whether the stutter comes from the two paces at all (medium-low): the pair line answers it. The horse pace needs the
  enemy chase hook (`smooth_enemy` not off at start).

## Switches

244 `mount_plays_jump` (needs 223 `mount_after_horse`, which makes the wait), 245 `ride_pair_pace`, both on. Off =
build 27.
