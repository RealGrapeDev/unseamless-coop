# 01 - A guest's rest starts Melina's first meeting (Torrent) on its own game

Date: 2026-12-09 (plan). Game: ELDEN RING 2.7.2.0. Paths relative to the repo root. Nothing built or run. Evidence
labels: LIVE (a log line), STATIC (code or exe read), INFERRED. Clock: times are the host's (H, = the shared clock); the
guest's own log reads about 4.39 s ahead (checked on the 950 scene).

Source: report "the guest sat at the grace for Torrent, the scene never started, and the host had to sit".

## Goal

A guest who rests at one of Melina's eight first-meeting graces gets the meeting (scene, talk, Torrent offer) as if it
were its own world, exactly as the host does. A near host watches the scene; a far host gets nothing and keeps playing.

## What is true today

- STATIC: event 950 runs only in the host's world and only checks the host: its own 9000 (resting) and its player 10000
  within 2 m of one of its eight graces (`solo_rules.rs` `STORY_REST_WATCH` / `STORY_REST_GRACES`). On the guest's game
  950 fails its "is my world" test (the guest is a Client). The fix designed in 2026-12-05b spec 05 ("The fix's direction"
  B, `guest_rest_story`) was never built.
- LIVE: H 00:53:11.45 the guest's grace talk sets 4698 only, not 9000/9020. H 13.80 "world reset - a guest rested"; H
  14.07 the host's 950 verdict: 9000 0, every grace distance 0 -> ends. H 26.51 the host sits; H 31.49 950 passes, the
  scene plays and the host sends the 0x68; the guest plays at H 31.58 by direct play. H 00:54:27.98 Melina's offer (128
  with 20006) appears on the HOST.
- What the guest's "pan" was is not logged (low).

## Rule

The resting player is the walker (2026-12-08 spec 04 decisions 1-3 and 6): its game runs 950's own steps, saves 951/953
in its own save, plays and skips the scene; a near partner watches. Nothing is blocked because the rester is a guest.

## Decisions

1. Guest side: on sitting (its 9000 up, or the grace menu opened) within 2 m of one of 950's graces with its own 951 off,
   send progress `REST_STORY` (kind 70, id = grace index, who = distance) once per sit.
2. Host side: answer kind 71 `REST_STORY_ANSWER` ready or busy(why): alive, no load, no cutscene, no boss fight, its own
   951 off is NOT required (the guest's save decides), the counter rule of `STORY_REST_GRACES` groups. Busy -> the guest
   sees `coop_messages::show` "Melina cannot come now: <why>".
3. Ready -> on the guest, for event 950 only, the "is my world" test answers 1, and a held "rested at E" verdict answers
   950's rest/distance tests until the follow reset + 3 s (the guest's 9000 drops 2.6 s after sitting).
4. The guest's 2002 step waits like a follower (spec 04 Case B): a near host plays with no warp and sends the 0x68; a far
   host only sends the 0x68 through `0x140CA39A0`. The guest controls the skip.
5. Melina's offer (128 with 20006) runs on the guest; `flag_sync/melina_share.rs`'s guest-acceptance bundle shares the
   outcome (Torrent, the flags) as today.
6. Safety: no 0x68 within 8 s of the guest's 951 -> clear 9001/9021, ask for a world reset, one message "Melina's
   meeting could not start; rest again".

## Research before code (read-only; answers in PORT item 158)

1. r1: are 950's post-scene steps (short warp, camera, 10000 = this player) safe on a Client? Stop rule: any step that
   writes host-only state. Fallback: answer "another world" for the warp step only, keep the scene and talk.
2. r2: does the guest's 2002 wait (method 16) resume on a host 0x68 (PORT 105(a) says yes statically)? Fallback: the
   guest's direct play (edx=0, build 20) with the host still playing when near.
3. r3: why the guest's ESD 1000 set only 4698 and not 9000 (read its state at the sit). Fallback: answer that talk
   condition as solo for 950's eight graces only.
Stop rule for the whole spec: r1 and its fallback both fail -> switch 209 reserved, probes ship.

## Changes

- `crates/unseamless-coop/src/solo_rules.rs`: the 950 "is my world" answer and the held rest verdict on a ready guest
  (beside `STORY_REST_*`); switch `GuestRestStory` (209), stamp `[defaults 2026-12-09a]`.
- `crates/unseamless-coop/src/flag_sync/melina_share.rs`: send/receive kinds 70/71; the 8 s safety; the offer on the
  guest.
- `crates/unseamless-coop/src/boss_intro.rs` (or the cutscene bank-2002 hook): the guest's 2002[..] of 950 waits as a
  follower; the host's near/far play per spec 04 Case B.
- `crates/unseamless-core/src/melina.rs` (pure): `rest_story_answer(host: HostView) -> Answer` and
  `held_rest_verdict(now, sat_at, follow_reset_at) -> bool`.
- `crates/unseamless-core/src/protocol.rs`: kind constants 70, 71 (flag_sync's list).
- `scripts/port/check-source.cjs`: any new landmark.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `guest_rest_story` | 209 | on | behaviour | build 25: only the host's rest starts 950 |

## Log lines

- `melina_story: guest rest at grace {i} {d} m -> host {ready|busy (why)}` (both games).
- `melina_story: guest 950 verdicts at its restart: world {0|1} rest {0|1} dist {d}`.
- `melina_story: 2002 wait {ms} -> 0x68 {asked|got} after {ms}`; scene end on both; `offer 128 20006 on {host|guest}`.
- `melina_story: no scene 8 s after 951 - reset asked`.

## Failure paths

- Busy: the guest sees why and can rest again. No 0x68: one message, a reset, the guest rests again (no lost flags).

## Tests

`melina::tests`: `a_ready_host_lets_the_guest_run_950`, `a_busy_host_names_why`, `the_rest_verdict_holds_until_the_follow_reset`.
`solo_rules::live_default_tests`: 209 on, stamp a.

## Proof from normal play

The next guest rest at a first-meeting grace: "guest rest ... ready", the guest's 950 verdicts at 1, the scene on the
guest, "offer 128 20006 on guest", Torrent in the guest's save.

## Still unknown

- The "pan" the guest saw; the guest's missing 9000 (r3).

## Implementation notes

Built 2026-12-09 (build 26), NOT run in game. PORT item 158.

- Research stopped the design (stop rule applied). r1 passes (every step after 950's tests acts on this game's own
  player, flags and camera) and r2 holds (the guest's wait resumes on a 0x68 with event 950 key 950), but LIVE the
  guest's event 950 asked no test in the host's world after its load L2 (verdict lines only in L1, its own world joined
  in place; none at the followed resets of 00:49:00 and 00:53:20 around its Gatefront rest), while the host's asked at
  every reset. Decision 3 (answer its tests on a ready guest) has nothing to answer and no fallback restarts the event.
- Switch 209 `guest_rest_story` reserved: "reserved: not built in build 26 (see PORT item 158)", on, one install line;
  stamp `[defaults 2026-12-09a]`. Kinds 70 / 71 are not used; the core `melina.rs` answers are not built.
- Probes (solo_rules.rs, `melina_watch`): `melina_story: guest rest at grace {i} {d} m (951 {v}; event 950 in this
  game's event lists {yes|no|?}) ...` at a guest's rest at one of 950's graces, and `melina_story: guest 950 verdicts at
  its restart after the rest at grace {i}: {asked | none asked within 6 s of the reset ... | no world reset ...}`.
- Found for a later design: the flag test `EcTestEventFlagState` (`0x14057C4C0`, +0x28 state, +0x2C flag) is hookable.
- Tests: `guest_rest_story_ends_the_table`, `the_guest_rest_probe_names_the_grace_and_waits_for_the_reset`.
