# 09 - A grace found by both players at once shows one banner

Date: 2026-12-09 (plan). Labels and clock as in 01.

Source: the build 26 check of spec 2026-12-09/08 (not reported by the owner): 216 `partner_touch_request` and 217
`grace_unloaded_unusable` worked; one cosmetic defect.

## Goal

When this player touches a grace at the same moment as the partner's report arrives, only the game's own banner shows,
with no "<partner> discovered" text.

## What is true today

- LIVE (216 worked): Gatefront and Castleward Tunnel touched by the guest -> the host's "host touch request set", our
  banner and text 2 s later; the host later sat at both with no game banner (build 25 replayed). The guest sat at
  Stormhill Shack (a host find). The First Step: both games touched it themselves ("skip(own touch)").
- LIVE (217): fired on the guest only, for graces outside the loaded blocks (G 04:44:46, 04:56:34); no harm; the
  Roundtable case not exercised.
- LIVE (defect, Stranded Graveyard, guest clock): 04:45:18.509 own press ("grace_gate: press -> env 56 ... answer 1");
  18.559 the host's report -> "guest touch request set"; 19.067 "not lit here ... -> banner" (0.5 s after the report);
  then the guest's own touch event; 20.01 the game's banner. Two LOST GRACE DISCOVERED in 1 s plus "<host> discovered".
- Cause: the own-touch skip (`banners::grace_banner`, `own_touch_within_3s`) sees only this game's sent touch event
  (game_banner TOUCHES own), which leaves about 1 s after the press; `GRACE_DECIDE_AFTER` is 0.5 s.

## Decisions

1. The grace press probe records (entity, time) of each press that asked env 56 = 1 at a grace.
2. A partner's report for that grace within 2 s of such a press waits up to 2.5 s for this game's own touch event or its
   row-11 banner, then skips as `OwnTouch`; neither by then -> decide as today.
3. Part of 216 (a decision-3 rule tweak of 2026-12-09/08): no new switch; 216 off = build 25 as before.

## Research before code (PORT item 178)

1. From the build 25/26 logs: the press-to-touch-event delay on 2-3 more own touches (expected about 1 s; the 2.5 s
   wait must cover it). No static work.

## Changes

- `crates/unseamless-core/src/banners.rs` (pure): `own_press_pending(press_age, report_age) -> bool`; `grace_banner`
  takes it.
- `crates/unseamless-coop/src/game_banner.rs`: keep the last presses (8, 5 s); hold the decision while pending.
- The press probe (solo_rules' grace_gate line): hand (entity, time) to game_banner.

## Live switches

None new (216 kept).

## Log lines

- `grace_banner: flag {f} from {peer}: own press {ms} ms before -> waiting for this game's touch (up to 2.5 s)`.
- `grace_banner: ... own touch {ms} ms after the press -> skip(own touch)` or `... no own touch in 2.5 s -> {decision}`.

## Failure paths

- A press that does not touch (already lit): the wait runs out and the normal decision follows, 2.5 s later than today.

## Tests

`banners::tests`: `a_press_just_before_the_report_waits_for_the_own_touch`,
`a_press_without_a_touch_decides_after_the_wait`,
`an_old_press_does_not_wait`.

## Proof from normal play

Any grace both players reach together: one game banner, no "discovered" text, the waiting line then "skip(own touch)".

## Still unknown

- Nothing new for 216/217; the Roundtable exit-trip seat (217) and The First Step seat stay unexercised.

## Implementation notes

Built 2026-12-09 (NOT run in game), PORT item 178. No new switch: part of 216 `partner_touch_request` (off = build 25's
decision 0.5 s after the report, and no press is handed over).

- Research (build 26 logs, the press line is written 0.5 s after the press): own press -> own touch event out 1.00 s
  (host Stranded Graveyard), 1.55 s (host 04:56), 0.93 s and 1.38 s (guest Gatefront and Stranded Graveyard), 1.64 s
  and 1.31 s (The First Step, both games). Range 0.9-1.7 s: the 2.5 s wait covers it.
- Deviation from decision 1: every interact press within 3 m of a grace is handed over at the press itself, whatever
  env 56 answers. At The First Step both games' own touches followed an env 56 answer 0 asked by another talk script
  (ESD 301006000), so an "answer 1" filter would have missed them; handing it over at the press (not 0.5 s later at
  the probe's line) also covers a report that arrives right after the press. A press that does not touch costs the
  2.5 s wait only when nothing else skips (a grace already lit here skips as "lit before" first).
- core banners.rs: `OWN_PRESS_BEFORE` 2 s, `OWN_PRESS_WAIT` 2.5 s, `own_press_pending(press_age, report_age)`,
  `GraceShow::Wait` (after the four skips, before banner/text); `grace_banner` takes the pending flag second.
- game_banner.rs: `PRESSES` (8, kept 5 s), `note_press`, `last_press`; `decide_grace` returns `Decided` (Done, Banner,
  Wait); a waiting report stays queued and is decided again every frame; the waiting line once, then the wait-end line
  and the usual decision line. leave_watch's press probe runs when 216 or 217 is on (its 0.5 s line still only with
  217) and hands each press to `game_banner::note_press`.
- Lines: `grace_banner: flag {f} from {peer}: own press {ms} ms before -> waiting for this game's touch (up to 2.5 s)`
  (negative ms: the press came after the report); `grace_banner: flag {f} own touch {ms} ms after the press ->
  skip(own touch)` or `grace_banner: flag {f} no own touch in 2.5 s -> {decision}` (the grace_banner cap, 50 a
  session).
- Tests: `banners::tests::a_press_just_before_the_report_waits_for_the_own_touch`,
  `a_press_without_a_touch_decides_after_the_wait`, `an_old_press_does_not_wait`.
