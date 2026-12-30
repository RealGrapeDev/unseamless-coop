# 10 - The ridden horse's copy is the only thing that moves, and it never jumps

Date: 2026-12-28 (plan). Labels and clocks as in 01.

Source: owner 2 "Torrent stutter bug is still happening."

## Goal

A riding partner glides at any speed on both games, at the right place, from the first ride.

## What is true today

- STATIC: a seated rider (raw node 5) is hung on the horse's saddle point; the game writes that place into the rider every
  frame (`0x140479280`, `0x140B43FC0` -> `0x1403F8660`). What the player sees moving is the HORSE copy.
- STATIC: the horse copy follows 0x04 records through the enemy chase `0x1403D4730`: error / time base (+0x104) over the
  copy's own limit (manipulator +0xA0) -> jump to the target (+0x100 = 1). The limit is NpcParam +0x90 = 16 m/s in all five
  Torrent rows. At the game's own pace (83 ms) that allows 1.33 m; with our every-frame records and the 2-frame floor only
  0.53 m. A gallop runs at 0.4-0.5 m of error, so one late record jumps.
- LIVE: 0 rider jumps in all 23 riding windows, but 8.5-8.7 enemy-chase jumps per 5 s with a ridden horse against 1.4-1.8
  without; single steps of 0.60-0.69 m where the mean is 0.17-0.18.
- STATIC + LIVE, wrong place: a 0x04 record is "place minus ChrIns +0x80" and the receiver adds its own copy's +0x80, which
  collects origin shifts from the moment the copy is made. A copy made mid-world misses the earlier ones: in ride 1 (H
  22:50:38-43) the pair stood 146-165 m from its real place, 216 jumps.
- INFERRED: that the counted jumps are the horse's (build 27 has no per-character split).

## Why earlier fixes missed it

Build 26's `rider_no_snap` stopped the rider's jumps: the rider is only hung on the horse. The horse's were counted among
all enemies. Build 26 also put the own horse back on every-frame records, which brought the 0.53 m limit back.
`horse_origin_fix` (232) set block words; the records use +0x80, which it does not change (LIVE: before and after equal),
and its check measured horse to rider, who hangs on the horse. Build 28 blamed two paces; a seated rider has none.

## Decisions

1. **`horse_no_jump`**, in `on_enemy_apply` (existing hook at `0x1403D4730`), for another player's horse whose rider is in
   raw nodes 3-8:
   - the "floor off after a late record" exit (192) does not apply;
   - error = |record xyz (rdx) + horse +0x80 - horse place|; time base = max(t, 3 frames, error / 22 m/s): the copy closes
     the gap at most at 22 m/s instead of jumping;
   - the copy's own limit +0xA0 is raised from 16 to 40 while this holds; error over 10 m or t over 2 s: 16 again, and the
     game jumps (a real teleport);
   - a record on a moving platform (+0x30 >= 0): the 3-frame floor only.
2. **The same for every enemy copy our floor touches**: when the 2-frame floor acts, the time base is also at least error /
   limit, up to the distance the game allows at its own pace (limit x 0.083 s). Our floor must not shrink the jump
   distance the game's data asks for. 3,882 of 7,045 NpcParam rows have the same 16.
3. **Rider at rest**: for a seated rider on an active horse the rider's own chase gets a time base of 1.9 s, so between the
   frames in which the game hangs it on the saddle it moves millimetres. Raw 3, 4, 7, 8 are left alone (`0x140475010`: the
   game ignores the chase there and keeps the animation's own motion). This replaces 224's error / 18 m/s rule.
4. **`horse_anchor`**: while both are seated and active, D = rider target (Network manipulator +0xE0, exact through its block
   id) - (rider place - horse place) - horse target (NetAI manipulator +0xC0). |D| > 3 m for 3 frames: D is added once to
   the horse copy's +0x80, the field the game's own origin shift changes. After 1 s in the saddle the average D is applied
   once more if over 0.1 m. No message; works against any peer and for any copy, whenever it was made. One correction, not
   a per-frame write: after it the game's own chase is right.
5. 232 and its far-horse ride end go: both rest on the wrong field.

## Changes

- `crates/unseamless-core/src/motion.rs` (pure): `horse_time_base(error, t, dt)`, `enemy_time_base(error, t, dt, limit)`,
  `anchor_step(history) -> Option<[f32; 3]>`; `remote_horse_floor_off` keeps only unridden horses.
- `crates/unseamless-coop/src/partner_motion.rs`: decisions 1-3 (hooks at `0x1403D4730` and `0x1403D659B`, both existing);
  jumps counted per ridden horse.
- `crates/unseamless-coop/src/horse_watch.rs`: decision 4 in the 5 s frame path; `origin_fix`, `far_check` go.
- `crates/unseamless-coop/src/solo_rules.rs`: switches; texts of 192, 224, 232 ("retired in build 29: horse_anchor").

## Live switches

| name | index | default | off means |
| --- | --- | --- | --- |
| `horse_no_jump` | 252 | on | build 27's floors and limit (decisions 1-2) |
| `horse_anchor` | 253 | on | a copy made mid-world keeps its origin |

224 `rider_no_snap` keeps index and default with decision 3's rule. Stamp `[defaults 2026-12-28j]`. Table end: 253 (254
entries).

## State, lifecycle, failure paths

- All on this game's copies; nothing persists when the copy goes. +0xA0 is written back to 16 when the ride ends.
- An unreadable place or +0x80: that frame keeps the floor only. A failed or absurd D (over 2 km, not finite): not applied,
  one line.
- The partner warps or loads: error over 10 m, the game jumps as it must.
- Mixed builds: works against a 27 partner (its records, our apply).

## Log lines

- Every 5 s of a ride: `riding pair: horse jumps {j}, horse step mean {a} spread {b} max {c}, late records {l}, longest gap
  {g} ms`. Good: j 0, spread under 25 % of the mean, max under twice the mean.
- `horse_anchor: D {before} -> {after} m` once per ride. Good: nothing on ordinary rides.

## Tests

`motion::tests`: `a_gallop_with_one_or_two_late_records_never_jumps` (11-14 m/s), `a_real_teleport_still_jumps`, `our_floor_
never_shrinks_the_games_jump_distance`, `a_platform_record_gets_the_plain_floor`, `the_anchor_corrects_a_mid_world_copy_
once`, `an_ordinary_ride_is_not_corrected`; the table's end and stamp.

## Research before code (PORT item 195)

- R1: other readers of manipulator +0xA0 (only the apply was seen). If any: use the time base alone, max(error / 15.9).
- R2: which thread and order the 0x04 record's xyz (rdx) and horse +0x80 are read in, so decision 1's error is the one the
  game computes a few instructions later.
- R3 (decision 4): the Network manipulator's target +0xE0 is absolute after its block id is applied.

## Still unknown

- Whether anything is left once the jumps are gone. If the owner still sees stutter with j 0 and an even step, it is the
  horse's animation, not its place: spec 09's animation field shows it.

## Implementation notes

Built 2026-12-28 (PORT item 195). Nothing has run in the game.

- **R1, R2, R3.** All three confirmed. Only the apply reads +0xA0, so the limit is raised to 40 and put back at the first
  record that is not a ridden horse's.
- **Decision 1.** As written. While the switch is on, a ridden horse's record goes through this rule at every update mode.
- **Decision 2.** The jump distance is kept for every time base under 83 ms, not only when the floor itself acts, and also for
  copies at a slower update mode (2 and up), which get no floor: our every-frame records shorten their time in the same way.
- **Decision 3.** As written.
- **Decision 4, changed.** Every +0x80 value in 29 logs (2654 of them) is a multiple of 8 m in all three axes. So D is taken
  as that point exactly, and only a D within 1 m of one counts. That makes the second correction after 1 s needless; at a gallop
  its average would have carried the time between the two messages into the origin. It also keeps out other causes: a rider
  whose block is not known here keeps an old place, and the horse must not follow that. Three looks must agree within 0.5 m,
  each from a frame in which both copies got a message. It also works during the jump-on, so the first saddle is at the
  right place. A D off the grid is logged once and changes nothing.
- **Off the plan:** `horse_time_base` takes an `Option` for the error (none: a platform record) and returns the limit's state;
  `enemy_time_base` also takes the frames. The steps in the pair line are measured without the map's origin shifts.
- **Not in the 5 s path:** the anchor runs in horse_watch's frame.
