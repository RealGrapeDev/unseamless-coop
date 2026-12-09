# 14 - Melina's mirror faces this game's player; her voice checked from the logs

Date: 2026-12-09 (plan). Labels and clock as in 01.

Source: report (build 25) "Melina's voice is not heard by the other player, and she faces the other player"; build 26's
talk fix (219) and mirror timing (220).

## Goal

On the watching game Melina stands where she stands on the resting player's game and faces this game's player; the logs
say whether her relayed lines are voiced, with no question to the testers.

## What is true today

- LIVE b26 (voice): the host's lines 10001300 / 10001100 / 10001105 (04:50:22.50-33.95) played on the guest's mirror
  ("speaker present yes"), later lines "seen_playing"; the b25 cause (a line on a script with no character, 18 s early)
  did not recur. Audible: not logged. The first meeting was lost to the hung scene start (spec 06). A guest's Melina
  heard on the host: not exercised.
- LIVE b26 (facing): sender "her yaw -127.9, toward this player 52.1 (+180.0 off)" and "165.9, -13.1 (+179.0 off)"
  while she faces the resting host: the game's yaw = bearing - 180 deg. The mirror was placed with the sender's yaw
  (166.9): "+178.9 off" toward the host's copy, -147.7 / +171.3 / +149.9 toward the guest.
- LIVE b26 (the game's own pick, this plan's check): "the game's own pick (6.21,6.61,5.69) yaw 45.5 deg was 1.68 m away;
  this player 0.35 m from her": the bearing from the pick to the sender's spot (where the guest stood) minus 180 is 49.4
  deg, within 4 deg of 45.5 (the guest's 0.35 m explains the rest). The convention holds a third time; the game's pick
  faces this player.
- Cause: receiver_place writes the sender's yaw (rules::place_here). She does not turn during talk (the sender's yaw
  constant for 50 s), so the placement alone decides.

## Decisions

1. Switch 235 `melina_face_here` (on): receiver_place keeps the sender's spot and sets yaw = wrap(bearing(her spot ->
   this game's player) - 180 deg). This player under 0.6 m from her spot: the game's own pick yaw instead. Off = the
   sender's yaw (build 26).
2. Voice, no behaviour change: one listener line 0.5 s after a relayed line starts, reading the talk instance's voice
   state (research 1), so the logs answer "voiced".

## Research before code (PORT item 183)

1. Which field of the talk instance shows the playing voice (the voice id the line set, or the lip-sync timer). Stop:
   none found -> the line logs the talk state only, and the voice stays a Still open item.
2. Answered: the yaw convention (three live samples). 3. Answered: the written yaw survives Create (165.9 read vs 166.9
   written).

## Changes

- `crates/unseamless-core/src/melina_mirror.rs` (pure): `face_here(spot, player, pick_yaw) -> f32`.
- `crates/unseamless-coop/src/melina_mirror.rs`: receiver_place uses it; the facing line gains both yaws.
- `crates/unseamless-coop/src/talk_sync.rs`: the listener line. `solo_rules.rs`: `MelinaFaceHere` (235), the end pin.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `melina_face_here` | 235 | on | behaviour | build 26: the mirror keeps the sender's yaw |

Stamp `[defaults 2026-12-09q]`.

## Log lines

- `melina_mirror: placed ... yaw {y} deg (facing this player; sender's {s} deg; game's pick {p} deg{; used: under
  0.6 m})`.
- `talk_sync: relayed line {t}/{l} 0.5 s in: voice {id|none} lip-sync {v} (talk state {s})` (40 a session).

## Failure paths

- This player moves after placement: she keeps the placed yaw (as vanilla while she stands); logged with each drift
  line.

## Tests

`melina_mirror::tests`: `she_faces_this_player`, `too_close_uses_the_games_pick`, `the_yaw_wraps`,
`switch_off_keeps_the_senders_yaw`;
`solo_rules::live_default_tests::melina_face_here_ends_the_table`.

## Proof from normal play

Any mirrored Melina: the facing line "+0 off" toward this player; each relayed line's listener line.

## Still unknown

- Whether a relayed line is audible (research 1's line answers it if the field exists).

## Implementation notes

Built 2026-12-09 (build 27), NOT run in game. PORT item 183. Switch 235 `melina_face_here` (on), stamp
`[defaults 2026-12-09q]`; the table has 236 entries; the end pin is `melina_face_here_ends_the_table` (the old pin
`crit_hit_no_release_ends_the_table` was renamed `crit_hit_no_release_sits_after_whistle_after_share`, and every doc
reference in solo_rules.rs now names the new pin).

- R1 (static): the talk start's next-line step `0x140E9D7D0` reads the line's TalkParam row and stores its voice id at
  the talk instance's +0x34 (-1 when none), and the start sets +0x2E; the instance's update `0x140E9D110` passes +0x34
  (with the row's flags) to `0x140E9DE70` and clears +0x2E. So the listener line reads the voice id (+0x34) and
  whether the voice start ran (+0x2E cleared). Medium confidence that `0x140E9DE70` is the voice start; the sound
  itself is not read (the voice stays a Still open item for audibility).
- `face_here(spot, player, pick_yaw)` (core): wrap(atan2(dx, dz) - 180 deg); this player under 0.6 m horizontally:
  the pick's yaw. `placed_yaw(face, sender_yaw, spot, player, pick_yaw)`: off or this player's place unknown -> the
  sender's yaw. `receiver_place` writes it with the spot (only when the spot came from the bridge or the drawn
  sender; the game's own pick is left alone). The placement line: `yaw {y} deg (facing this player; sender's {s} deg;
  game's pick {p} deg{; used: under 0.6 m})`. The drift line's mirror facing part adds `facing this player {x} off`
  (+0 off = facing it) and the sender's yaw (deviation: no separate 5 s mirror facing timer; the drift lines are the
  mirror's facing lines).
- talk_sync: the relayed start records (instance, load, time); that instance's first update 0.5 s later writes
  `talk_sync: relayed line {t}/{l} 0.5 s in: voice {id|none} lip-sync {started|pending} (talk state {active|not
  active}, {e} of {d} s, speaker {present|absent})` (40 a session, every relayed talk, log only). "lip-sync" names the
  voice start step (+0x2E), not a mouth value.
- Tests: `melina_mirror::tests::she_faces_this_player`, `too_close_uses_the_games_pick`, `the_yaw_wraps`,
  `switch_off_keeps_the_senders_yaw` (core); `talk_sync::talk_once_tests::the_voice_line_reads_as_specified`;
  `solo_rules::live_default_tests::melina_face_here_ends_the_table`.
