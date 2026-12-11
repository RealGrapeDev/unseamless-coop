# 08. A boss that never leaves the host gets the clear and replan (item 9)

## Facts

- Godrick (handle 0xa000000100000cd), H 23:07:44.65-23:10:44: every boss_watch target line named "this player" (177
  lines; the last read at 23:10:44.27 found him gone, entry status 0); the guest's copy was in the fight the whole time (copy #1, chr type 1, team
  2, status 4/4, made by a rebuild) and hit Godrick 46 times (combat lines "enemy 0xa000000100000cd by player ...
  (copy)"), and was hit by him 16 times.
- Margit, same build and the same copy state, switched targets about 40 times. So the cause is in Godrick's own AI
  target choice (it never re-picks, or the copy is not a candidate for it). A Godrick-only clue in his start events
  10002810/10002811: 2004[41](10000800, 0, 10001895, 100). Not settled.

## The change (mitigation and experiment)

- `unseamless_core::boss_target::share_nudge(&ShareFacts)`: on the host in a session with the switch on, in the fight,
  the boss alive, no cutscene for 1 s; the boss has named the living, free host for 20 s without a break; a living copy
  is in the fight and hit this boss at least 3 times in the last 20 s; the last nudge 20 s ago and fewer than 6 this
  fight. `share_act` runs it only when fix A / fix B (`retarget`) leave the boss alone, so the dead-host clear is
  unchanged. `CopyHits` keeps (boss, copy, time) of the copies' hits.
- combat_watch's hit record feeds `boss_watch::note_copy_hit` for a hit by another player's copy on a fight boss (kept
  only with the switch on; needs `combat_watch` on at start, which hooks the hit function).
- boss_watch's host frame calls the same byte-checked pair as fix A (2004[16] clear `0x1402CA4F0`, 2004[20] replan
  `0x1402CA830`). Nothing is written to the AI: it chooses again by its own rules.
- Lines (`boss_share`, 40 a fight): `boss_share: boss {h} held the host {s} s while copy #{i} hit it {n} times - cleared
  and replanned (#k)`, then at +5 s `boss_share: boss {h} nudge #k: +1 s target {..}; +5 s target {..}`.

## Only logging

- With the switch on, each 1 s target line ends with ` | dist host {d} m, copy #i {d} m, team {t}`: the boss's distance
  to the host and to each copy, and the boss's team type.

## Unknown

- Why Godrick never picks the copy, and whether a clear makes him pick it (the +1 s / +5 s reads answer it). If he
  re-picks the host at once every time, the copy is likely not a candidate in his search (team, distance or 2004[41]).

## Switch

247 `boss_target_share`, on. Off = build 27 (no nudge, no hit count, no extra line text).
