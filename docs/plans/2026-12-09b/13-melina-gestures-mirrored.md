# 13 - Melina's gestures on the other game (221 built)

Date: 2026-12-09 (plan). Labels and clock as in 01.

Source: open item since build 25 (her mirror stands still); build 26 shipped 221 `melina_anim_mirror` reserved with
animation probes (PORT 167).

## Goal

While Melina talks on one game, her mirror on the other game plays the same gestures at the same lines.

## What is true today

- LIVE b26 (sender, host): command 128's 5th argument sets her spawn animation (20006 at the first meeting, 20000
  later); then it changes at each line start: 10001300 sent 04:50:22.50 -> 30000 at 22.41, 20004 at 22.66; 10001100
  at 25.77 -> 30004 at 26.67, 20014 at 26.92; again at 30.70/30.95 and 34.73/35.00.
- LIVE b26 (mirror, guest): created 04:50:22.60; only "mirror animation now 20000", then "30000", for 20 s, while the
  relayed lines played on her own script ("speaker present yes").
- So the gesture comes with the line on the talker's game; our relayed line start does not carry it.
- STATIC (this plan, read-only): bank 2003's handler 0x14056CF80, case 18 (ForceAnimationPlayback): args entity (+0),
  animation id (+4), loop (+8), wait (+9), +0xA, +0xB, a float (+0xC); it resolves the entity and calls 0x1405E3360,
  which for one character calls 0x1405EEA60: entity -> ChrIns (0x1405EF480), then the event module request 0x14043B020
  (the module at [[chr + 0x190] + 0x58], the SDK's event module; an int id by pointer, the loop flag). 0x1405EEB00 is the
  same request from a ChrIns pointer. 0x14043B020 only stores the id in the module (+0x18 and its sub-object): the
  module's own step plays it on the next frame.

## Decisions

1. Kind 75 (unused): the sender sends each animation change of her character (id, talk id, line, ms since the line
   start) while she stands, at most 4 per second (b26 already detects the changes, 250 ms spacing).
2. The receiver plays the id on the mirror's character with 0x14043B020 (the module from its ChrIns, checked live and
   loaded), on the game thread in talk_sync's update hook of her script; ids more than 1 s late are dropped; HIDE puts
   30000 back. Only ids 20000-20099 and 30000-30099 (her talk set) are played.
3. 221 goes from reserved to built (on). Off = build 26 (idle mirror).

## Research before code (PORT item 182)

1. Byte-check 0x14043B020's prologue (its first bytes call 0x14043D2E0, a relative operand: call it, do not hook it);
   confirm its two arguments (the module, a pointer to the id) and that the event module pointer is set on a talk-spawned
   character (the mirror's ChrIns from the controller, as the TimeAct probe reads).
2. Whether a 2000x id leads into its 3000x by itself (the sender's lines show both 0.25 s apart: send both anyway).
3. That a request on a character in a talk does not break the talk (the sender's own 2003[18] path does the same).
Stop rule: 1 fails -> 221 reserved again, the probes stay.

## Changes

- `crates/unseamless-coop/src/melina_mirror.rs`: the send (kind 75) and the apply.
- `crates/unseamless-core/src/melina_mirror.rs` (pure): `anim_send_due`, `anim_apply(id, age) -> Option<i32>`, the wire
  form.
- `crates/unseamless-coop/src/progress.rs`: kind 75. `solo_rules.rs`: 221 reserved -> built.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `melina_anim_mirror` | 221 (reserved -> built) | on | behaviour | build 26: her mirror stands idle |

No stamp (reserved -> built, same default).

## Log lines

- `melina_mirror: animation {id} sent (talk {t} line {l}, {ms} ms into it)` (60 a session).
- `melina_mirror: played {id} on the mirror ({age} ms late) -> mirror animation now {id2}` or `dropped (late {ms} ms |
  not her set | no mirror)`.

## Failure paths

- The id does not play on the mirror (module busy): the probe's "mirror animation now" shows no change; logged.

## Tests

`melina_mirror::tests`: `changes_are_sent_at_most_four_a_second`, `late_ids_are_dropped`, `only_her_talk_set_plays`,
`hide_returns_to_idle`; `solo_rules::live_default_tests::melina_anim_mirror_is_built`.

## Proof from normal play

Any Melina talk with the partner near: "sent" lines on the talker, "played ... now {id}" on the mirror at each line.

## Still unknown

- Whether the gestures look the same on the mirror (the "now" lines show the id; the look needs the owner's eyes only if
  something is reported).

## Implementation notes

Built 2026-12-09 (build 27), NOT run in game. PORT item 182. Switch 221 `melina_anim_mirror` reserved -> built (same
index, name, default on; no stamp).

- R1 (static): `0x14043B020` takes (event module, &id); r8 is not read. It takes the module's owner (`[module+8]`),
  lowers the owner's request priority (+0xBC) to 5, stores the id at module +0x18 and through the owner's +0x18
  pointer, and returns (the module's step plays it next frame). Guard `EVENT_ANIM_PROLOGUE`: its first four whole
  instructions (16 bytes) before the relative call; called, never hooked; check-source `matches`. The request is made
  only with the controller in state 2..3, its character active, the event module non-null and owned by that
  character, and the character's +0x18 pointer non-null.
- R2: not answered statically; every change is sent (2000x and 3000x alike). R3: the sender's own 2003[18] path ends in
  the same request on its talking Melina.
- Sender: `sender_probes` (her grace talk's update, she stands) sends kind 75 on each change of her TimeAct animation
  (`anim_send_due`, 250 ms), after the first SHOW went, in a session, switch on. The message (`AnimMsg`): origin, SHOW
  sequence, running number, id, her talk's base and line (her ESD 3000 script's instance, read in its update) and the
  ms since that line began, the shared clock and whether it is the host's.
- Receiver: kind 75 for the mirror of its SHOW (created, no hide) is queued (8 at most); `gesture_step` plays one per
  update of the grace talk script that owns her controller (deviation: not her ESD 3000 script's update; the character
  is read from the controller checked in the same update). Late = the shared clocks when both are known, else the time
  since the same line began here minus the sender's ms, never less than the time it waited here. A played id is
  checked 100 ms later ("-> mirror animation now"). A hide after a played gesture requests 30000 first and dismisses on
  the next update. The host relays a guest's kind 75 once (origin, running number).
- Mixed builds: a build 26 game logs kind 75 as unknown (capped) and ignores it.
- Tests: `melina_mirror::tests::changes_are_sent_at_most_four_a_second`, `late_ids_are_dropped`,
  `only_her_talk_set_plays`, `hide_returns_to_idle`, `an_animation_message_round_trips` (core);
  `melina_mirror::tests::the_animation_kind_and_guard`, `an_animation_reaches_only_its_mirror` (coop);
  `solo_rules::live_default_tests::melina_anim_mirror_is_built` (was `melina_anim_mirror_sits_after_talk_on_mirror`).
