# 10 - A mirrored Melina appears on time and moves like the real one

Date: 2026-12-09 (plan). Labels and clock as in 01 (guest = host + 4.38 s).

Source: reports "the host could not see the guest's Melina for a while ... she was not facing them" (encounter 4,
Stormveil, talk 10010500) and "second encounter: she never changed animation or held out her hand on the guest's game"
(inferred: encounter 2, the host rested at 0x3c292600, talk 10003000, 00:56:32). Talk audio is spec 09.

## Goal

The watcher sees Melina within a second of coming into her talk range, and she gestures as on the rester's game.

## What is true today

- LIVE (host): "not created in 2 s" x8 (distances 26.4 x4, 17.7, 5.9, 1.8, 1.7 m, state 0, asked 1); the correct script
  (...dd880) was tried at 01:08:07.7 with the host 26.4 m away, tried again only after a heartbeat cleared the list at
  :25.7; created 01:08:27.75 with the host 1.5 m away. Two "controller busy 4" lines from wrong graces left asked=1.
- LIVE: facing: placed at yaw 66.1 (the guest's live yaw), drift 0.00 m / -0.0 deg at :35/:40/:45; the report does not
  match the log (low).
- LIVE (guest, encounter 2): mirror created 0.14 s after the host's, drift 0 deg, lines 0-4 on the mirror's script; no
  gesture. STATIC: melina_mirror carries no animation (only the HIDE's 129).

## Decisions

1. Rearm: while this player is farther from her spot than the script's talk range (+0x84, default 17 m), do not unarm or
   move on; re-arm on coming into range. In range, about 10 frames per candidate (8 graces under 2 s). On unarm, clear
   the wrong controller's spawn request. Order candidates by the grace nearest her spot when research 1 finds it.
2. Animation: the sender reports each change of her animation id with the heartbeat or in progress `MELINA_ANIM` (kind
   75, keyed by sender and seq, a few per second at most). The receiver plays it on the mirror's character through the
   game's event-animation request (byte-checked, game thread, character from controller +0xA8, no pointer kept, only
   while the controller is Active). If her idle ESD overrides it: replay the triggering ESD command on the mirror's
   controller with the sender's args, as 128/129 are.
3. Facing: probes first (log lines), no change.

## Research before code (PORT item 167)

1. The talk-range gate's owner position field (to order candidates). Fallback: decision 1 without ordering.
2. A safe cancel of a spawn request in controller state 0 (the game's 129 or the asked byte). Fallback: never arm more
   than one candidate's controller per SHOW; log any stray Melina.
3. What plays her gestures: an ESD command in ESD 3000 (id, handler) or a plain animation change. Command -> hook and
   replay it; animation only -> decision 2's request; refused on a talk NPC -> force the same talk ESD state.
Stop rule: no gesture path works -> 221 reserved, the sender's animation lines ship.

## Changes

- `crates/unseamless-coop/src/melina_mirror.rs`: `unarm_to_pending`, `arm_update` (range wait, frame budget, request
  clear), the animation send/apply, `drift_check` (facing angles).
- `crates/unseamless-core/src/melina_mirror.rs` (pure): `may_try(dist, range) -> bool`, `try_budget_frames`, `anim_due`.
- `crates/unseamless-coop/src/solo_rules.rs`: `MelinaRearmInRange` (220), `MelinaAnimMirror` (221), stamp
  `[defaults 2026-12-09i]`.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `melina_rearm_in_range` | 220 | on | behaviour | build 25: 2 s per candidate at any distance |
| `melina_anim_mirror` | 221 | on | behaviour | the mirror stays idle (build 25) |

## Log lines

- `melina_mirror: waiting: this player {d} m > talk range {r} m`; unarm: the wrong controller's asked byte after the
  clear.
- Sender: `melina_mirror: her animation now {id}` and ESD commands of 1000/3000 in her window (capped). Receiver:
  `melina_mirror: mirror animation now {id}`.
- Drift line on both games: the angle between her forward and the direction to the sender's player and to this player.

## Failure paths

- Animation refused: she stays idle (build 25), logged.

## Tests

`melina_mirror::tests`: `out_of_range_keeps_the_try`, `ten_frames_per_candidate`, `animation_changes_are_rate_limited`.

## Proof from normal play

The next mirrored Melina: "waiting ... > talk range" lines, then created within 1 s of entering range; the two animation
sequences match by the shared clock.

## Still unknown

- The facing report (the angle lines answer it).

## Implementation notes

Built 2026-12-09, NOT run in game (PORT item 167). Switches 220 `melina_rearm_in_range` (built) and 221
`melina_anim_mirror` (reserved by the stop rule), stamp `[defaults 2026-12-09i]`; the end pin is
`melina_anim_mirror_ends_the_table`.

- Research 1 not researched: its fallback is built (no candidate ordering). Research 2: the controller's own request
  byte (+0xB0), cleared in state 0 as builds 24-25 did; the unarm line reads it back after the clear. Research 3: her
  gestures come from her talk ESD (game data, not the exe); no path was found, so the stop rule: 221 reserved (one
  install line, gates nothing), kind 75 unused, and the probes ship: `her animation now {id}` on the sender and
  `mirror animation now {id}` on the receiver (TimeAct current entry, one line per change, 250 ms apart at most).
- Decision 1: a pending SHOW arms a script only with this player within the script's talk range (+0x84, else 17 m) of
  her spot (bridged here; unknown = in range); an armed script waits out of range (its 2 s counts in range); in range a
  controller still in state None after 10 frames is unarmed and the next script tried. Deviation: "10 frames per
  candidate" applies to a controller that never took the request; one that took it (Create and later) keeps build 25's
  2 s, so a slow creation is not cut short.
- Decision 3 probes: `facing here (sender)` every 5 s while she stands; `facing here (mirror)` with each drift line
  (yaw and bearing logged raw: the game's yaw convention is not charted).
- Pure parts in `unseamless-core/src/melina_mirror.rs`: `talk_range`, `may_try`, `try_budget_frames`, `try_check`,
  `anim_due`, `facing`. Tests: `out_of_range_keeps_the_try`, `ten_frames_per_candidate`,
  `animation_changes_are_rate_limited`, `facing_names_the_bearing_and_the_difference`; solo_rules
  `melina_anim_mirror_ends_the_table`.
