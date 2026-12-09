# 07 - Riding: horse copies built mid-world, the whistle, the "two of me" flip

Date: 2026-12-09 (plan). Labels and clock as in 01.

Source: reports "the guest's whistle gives no reaction", "the guest and Torrent invisible and stuttering", "Torrent
animations bugging", "the guest saw two of the host", "grace resets needed several times".

## Goal

A riding partner is seen in the saddle where it really is, on both games, from the first ride; the whistle answers on
a guest that got it mid-world; a copy never flickers between two spots.

## What is true today

- None of build 26's riding switches caused these: 222 never acted (no resync line), 223 never replayed (the game links
  the rider 52-819 ms after kind 3, before the replay, about 45 times), 224 showed 0 snaps on good copies.
- LIVE, invisible/stutter (high): a horse copy built mid-world (host "copy mid-world" H 04:50:08; the guest's in-place
  instant join G 04:50:13) keeps chunk (0,0,0) and block words 0xffffffff while the own player has a real chunk. Active,
  it lands about 104-112 m up (host view: (12.1, 110.7, 107.7)) or about 358 m away (guest view); the ride link drags the
  rider there and our 0x04 chase fights it (snaps 269/269 at 150 m). The 2026-12-06/03 pattern. Each game's own reload
  cures it (host load #2 H 04:53:17; guest warps).
- LIVE, whistle (medium-low): `melina_share` gave the whistle mid-world at G 04:50:33.9 (lot plus flags 951/953/4680/
  4681); the guest's first own mount came only after its grace warp.
- LIVE, jump-on (medium): the game links the rider 52-119 ms after kind 3, so the jump-on shows about 90 ms.
- LIVE, "two of me" (medium-low on the mechanism): G 04:53:55 - 04:54:41 the guest's copy of the host alternated between
  two fixed spots (steps 3.38, 9.46, 9.66 m, spread 0.000, 122-144 snaps per 5 s), after a kind 4 the guest saw with no
  ride message. The host saw the same for the guest (H 04:52:56, 7.9 s). The flip watch needs jumps over 10 m: it fired
  once and reported "ended by itself" while the steps went on. The guest's warp ended it.

## Decisions

1. `horse_origin_fix`: before `horse_watch` summons a remote horse (0x14065ACB0) whose chunk or block words differ from
   the rider copy's (or the own player's when the rider's are unset too), set them through the game's own per-character
   origin setter or block-change step (R1). Check at 0.1, 0.25, 0.5 s that the horse is within 5 m of the rider; if not,
   end that copy's ride through the game's own ride end (the call F2 uses): the rider stays visible at its own place.
   The same check on any player copy built mid-world (instant join, rebuild_players). Never rebuild players mid-world.
2. Flip watch (log): trigger on an alternating pattern (steps >= 2 m, spread < 0.1 m, 6 in 500 ms); "ended" only after
   steps < 0.5 m for 1 s. Correction through the reserved 191 `copy_flip_rebuild` (PORT 145) only if R4 finds what holds
   the second spot; fallback: pause our forced 0x04 snaps on that copy for 1 s, logged.
3. Whistle: after `melina_share` gives it mid-world, also do what the game's own acceptance sets that a load would
   supply (R3). Until found, `coop_messages::show`: "Torrent will answer your whistle after your next rest or travel."
4. Jump-on: research only (the lever is the game's own link at node 5, not 223's replay); 223 stays on, inert.

## Research before code (PORT item 176)

1. R1: the step that writes a copy's chunk and block/override/origin words (+0x30..+0x3C, +0x80) at a load, and a
   callable per-character setter usable before the summon.
2. R2: whether the horse's frame alone suffices or the rider copy needs it too (both were chunk (0,0,0)).
3. R3: the whistle's use path (goods 130 -> horse call): what it tests (the horse handle at PlayerGameData +0x950, a
   flag, a GameDataMan field), and what Melina's acceptance does beyond the lot and flags.
4. R4: in the post-kind-4 flip, which spot our chase snaps to and what writes the other (the copy's chunk change at the
   horse's despawn, as in 2026-12-08/03).
Stop rules: R1 no setter -> decision 1's far-horse ride end alone (232 still on). R3 nothing found -> the message only
(233 gates the message). R4 nothing found -> 191 stays reserved, the snap pause only as a logged test.

## Changes

- `crates/unseamless-coop/src/horse_watch.rs`: the origin fix, the distance checks, the far-horse ride end, the mount
  link timing line.
- `crates/unseamless-coop/src/instant_join.rs`, `rebuild_players.rs`: the origin check on copies built mid-world.
- `crates/unseamless-coop/src/partner_motion.rs`: the alternating flip watch; the snap pause.
- `crates/unseamless-coop/src/flag_sync/` (melina_share), `solo_rules.rs`: the whistle step or message; switches 232-233.
- `crates/unseamless-core/src/` (pure, motion): `alternating_flip(steps) -> Option<Flip>`; `horse_far(d, t) -> bool`.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `horse_origin_fix` | 232 | on | behaviour | build 26: a mid-world horse copy keeps chunk (0,0,0) |
| `whistle_after_share` | 233 | on | behaviour | build 26: the whistle given mid-world, nothing more |
| `copy_flip_rebuild` | 191 (reserved -> built only if R4) | on | behaviour | the flip left to the next load |

Stamp `[defaults 2026-12-09o]` (232-233).

## Log lines

- `horse_origin_fix: horse <h> chunk/words before -> after (rider's, own player's), set via <setter>; at 0.1/0.25/0.5 s
  horse-rider distance d m; ride ended (far horse) yes/no`.
- `copy flip (alternating) of <copy>: spots A / B d m apart, chunk and words per change, chase snapped to A|B, last 0x04
  record, last 0x12 kind and age; still going` every 5 s; `ended (steps < 0.5 m for 1 s)`.
- `melina_share: whistle used: outcome <summoned|refused>, horse handle +0x950, flags 4680/4681, ride patch state, this
  game loaded since the whistle was given yes/no`.
- `horse_watch: mount link: kind 3 -> node 5 in N ms, jump-on frames shown K`. All capped per session.

## Failure paths

- The setter moves the wrong frame: the 0.5 s check fails and the ride ends; the rider stays visible; logged.
- The alternating trigger fires on real back-and-forth movement: log only unless 191 is built.

## Tests

`alternating_flip`: A-B-A-B at 9.66 m with spread 0 fires; a run fires nothing; "ended" needs 1 s of small steps.
`horse_far`: 5 m at 0.5 s ends the ride; settled within 0.25 s does not.

## Proof from normal play

The first ride after any instant join: "horse_origin_fix" with distances under 5 m, riding windows with snaps near 0;
any whistle use: the outcome line; any flip: the alternating line with both spots.

## Still unknown

- The whistle's missing piece (R3), the second spot's writer (R4), the jump-on lever.

## Implementation notes

Built 2026-12-09 (NOT run in game), PORT item 176. Switches 232 `horse_origin_fix`, 233 `whistle_after_share` (on,
stamp `[defaults 2026-12-09o]`, then `p` with spec 08); 191 stays reserved ("reserved: not built in build 27 (see PORT
item 176)").

- R1 answered: the setter is the ride link's own pair, `0x1403F67E0(chr, 0x1403EFC40(other))` (+0x2C0 is the ground
  hit id); horse_watch runs it on the horse with the rider's ground (or this game's player's) before the summon.
- R2: the horse alone (the rider's ground comes with its samples).
- R3: the whistle is the PlayerIns update's special-effect edge (PlayerIns +0x69C bit 5) plus the lookup of +0x950;
  the missing piece was not found -> stop rule: 233 gates the message; a whistle-use line with the outcome.
- R4: not found -> 191 reserved; the alternating flip line carries the snap pause as a logged test only.
- Deviation: instant_join.rs / rebuild_players.rs unchanged (the origin fix keys on the horse's block word, whatever
  built the copy); no new mount link line (the 2026-12-09/11 mount-wait line already gives the link time).
- Core: `motion::flip::{alternating_flip, AltWatch, horse_far, origin_from}`.

