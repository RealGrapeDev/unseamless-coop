# 07 - A guest summons an NPC sign without the host nearby, and no "host's world" text

Date: 2026-12-09 (plan). Labels and clock as in 01.

Source: report "the host had to be near for the guest to summon the NPC; remove the 'Summoned through the host's world'
prompt".

## Goal

A guest summons a gold NPC sign the same way the host does, wherever the host is; the game's own summon texts show, ours
do not.

## What is true today

- LIVE (one summon, it worked): the host's event 90005780 placed Rogier's sign (H 01:04:03.44); the guest got only
  `sign_mirror: added NPC 10000716`; the host answered "summoned" with the players 2-4 m apart; the guest showed
  "Summoning..." then "Summoned through the host's world".
- STATIC: only the host's event places the sign; the guest shows its sign (+0x69) only while the host reports it shown
  (+0x30, `npc_signs::fresh_and_shown` / `force_shown`); `npc_signs::host_answer` returns Busy when !shown; the text is
  `Summon::Summoned.message()` (core `npc_signs.rs` ~150) pushed in `sign_watch.rs` ~1472, and `MSG_SUMMONING` ~1370.
- INFERRED (medium): the sign event tests the HOST's player in region 10002722.

## Decisions

1. Text: `Summon::message()` returns `Option`, `None` for Summoned; `MSG_SUMMONING` dropped; on the guest the game's own
   4058 "Summoning cooperator..." and its "summoned as a cooperator" row pass our filter (2026-12-08/09's banner path).
   Failure texts without "host": "The party is full", "This summon is already answering", "The sign is gone", "Cannot
   summon right now".
2. Host answer: for a guest's request `host_answer` drops the shown term (keeps ready, sign, npc_found, party, asked).
3. The host sends progress `SIGN_AVAILABLE` (kind 73) per NPC sign (exists, not asked, room in the party); the guest
   sets +0x69 from it; its own touch search still needs the guest at the sign.
4. Placement: the sign event's region test passes when any session player is inside (boss_start's EcTestRegionSide
   pattern): the guest runs the game's region test for itself and reports `REGION_IN` (kind 74); the host answers yes
   for that sign event's region only.

## Research before code (PORT item 164)

1. R1: event 90005780's condition in common_func.emevd. Not a region test -> fallback: on a guest's request the host's
   game adds its own copy of the sign from the args sign_watch logs (2026-12-08/07 decision 4) and summons it.
2. R2: does the summon `0x1406F8DB0` read the host player's position or range? Yes -> keep "shown", computed from the
   guest's position on the host.
3. R3: where the NPC appears with the host far (join log line).
4. R4: the 4058 text and the cooperator row pass the filter with no other prompt.
Stop rule: R1 and its fallback both fail -> only decisions 1-2 ship (the host must still be in the region).

## Changes

- `crates/unseamless-core/src/npc_signs.rs` (pure): `message() -> Option<&str>`, the new texts, `host_answer` without
  shown for a guest, `available(...)`; tests updated.
- `crates/unseamless-coop/src/sign_watch.rs`: no `MSG_SUMMONING`; kind 73/74 send and receive; the region answer.
- `crates/unseamless-coop/src/game_banner.rs` (filter): let the two summon texts through on the guest.
- `crates/unseamless-coop/src/solo_rules.rs`: `NpcSignAnywhere` (215), stamp `[defaults 2026-12-09f]` (177
  `guest_npc_signs` stays the master switch).

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `npc_sign_anywhere` | 215 | on | behaviour | build 25: the guest's sign shows and answers only while the host's shows |

## Log lines

- `sign_summon: request NPC {id} from a guest -> {r} (host {d} m from the sign, guest {d} m)`.
- `sign_summon: NPC {id} joined {d} m from the guest, {d} m from the host`.
- `sign_watch: region {id} tested yes for a guest (event 90005780)`; `sign_watch: guest shows NPC {id} sign: host says
  available (host {d} m away)`; on the guest, the game's summon text logged as let through.

## Failure paths

- A refused request shows one of the four texts; the guest can try again.

## Tests

`npc_signs::tests`: `summoned_shows_no_text`, `a_guest_request_needs_no_shown`, `available_needs_room_and_no_ask`.

## Proof from normal play

The next NPC sign the guest uses with the host away: "region ... tested yes", "available", the request and "joined",
the game's own text and none of ours.

## Still unknown

- Where the NPC appears with the host far (R3).

## Implementation notes

- Built 2026-12-09 (build 26, NOT run in game). Switch 215 `npc_sign_anywhere`, stamp `[defaults 2026-12-09f]`, PORT
  item 164.
- R1: 90005780's area condition is 3[3] (10000 within 10 m of the area entity), not a region test; decision 4 is built
  on it: the guest sends its own 3[3] result as kind 74 and the host's `STORY_DISTANCE_TEST` hook sets the verdict for
  a fresh guest word (sign_watch `region_test`). The fallback (a host copy) was not needed.
- R2: the summon's NPC path reads no position: the shown term is dropped (`host_answer(.., need_shown = false, ..)`);
  the host sends kind 73 "available" (room, not asked) instead of "shown".
- R4: all co-op texts share one caller, so the game's 4058 and "summoned as a cooperator" texts pass through time
  windows (coop_messages `let_next_through`: 1 s after the touch, 30 s after "summoned", one message each).
- Deviations: the host-guest distance is logged instead of distances to the sign (its position is not charted);
  `MSG_NO_ANSWER` reads "The summon got no answer".
- Tests: npc_signs `summoned_shows_no_text`, `a_guest_request_needs_no_shown`, `available_needs_room_and_no_ask`,
  `a_guest_inside_the_sign_area_counts_on_the_host`; coop_messages `a_summon_window_lets_one_message_through_in_time`.
- Open: R3.
