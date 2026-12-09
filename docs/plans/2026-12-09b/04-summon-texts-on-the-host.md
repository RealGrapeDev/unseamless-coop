# 04 - The host sees the game's summon texts when a guest summons an NPC

Date: 2026-12-09 (plan). Labels and clock as in 01.

Source: report "the host gets no 'Summoning cooperator' message when the guest summons an NPC" (build 26 spec 07,
switch 215 `npc_sign_anywhere`).

## Goal

The game's own "Summoning cooperator..." and "<NPC> summoned as a cooperator" show on the host as on the guest.

## What is true today

- LIVE: both summons worked (H 04:57:26.387 and 04:59:27.22, joined). On the host: H 04:57:26.3723 the guest's Lua event
  4058 arrives and "Summoning cooperator..." is hidden in the same tick; H 04:57:36.4165 "... summoned as a cooperator"
  hidden. The second summon the same, with 4058 arriving 35 ms after the request (the first, 15 ms before). No "let
  through" line on the host.
- CODE: `coop_messages::drop_it` hides co-op messages in a session unless the single `LET_THROUGH` window is open; only
  the guest's paths in `sign_watch` open it. A later call replaces the window, so one of two texts would be lost.
- UNKNOWN: the guest's own display (that run was not uploaded; L2 forwarding has no coop message lines).

## Decisions

1. `LET_THROUGH` becomes a list of at most 4 (until, why) windows; `let_next_through` adds; a hidden message spends the
   open window that ends soonest.
2. `net_trace::on_lua_event`, before its log gate: inbound, family 0x36, id 4058, role host, 177 and 215 on ->
   `let_next_through(1 s, "the game's summon text (a guest's touch)")`.
3. `sign_watch`, the host's summon-for-a-guest path -> `let_next_through(JOINED_TEXT_WINDOW, "the game's summoned text
   (a guest's summon)")`.
4. "<NPC> has died" on the host: owner decision 3 (default: shown, opened by the summoned NPC's death on either game).

## Research before code (PORT item 173)

Whether the row queue hook's registers (rcx, rdx, r8, the stack argument; r9 is the MenuString) carry the FMG row id.
If yes, windows are keyed by row id so no other text spends them. Stop rule: no row id -> the soonest-ending list.

## Changes

- `crates/unseamless-coop/src/coop_messages.rs`: the window list; row id keys if found.
- `crates/unseamless-coop/src/net_trace.rs`: the 4058 window.
- `crates/unseamless-coop/src/sign_watch.rs`: the host's joined window; the death text window (decision 4).
- `crates/unseamless-coop/src/forward.rs`: forward coop message "let through"/"hidden" lines to L2.

## Live switches

None new (inside 215's behaviour; gated by 177 and 215).

## Log lines

- `coop_messages: window opened {why} ({n} open)`; on spend: `let through ({why}) row {id|?}`.
- The guest's let-through/hidden lines in the host's forwarded log.

## Failure paths

- Another hidden text spends a window first (no row id): one stray co-op text shows; logged with its why.

## Tests

Two windows opened in either order let two messages through in time and a third is hidden; a window expires;
`a_summon_window_lets_one_message_through_in_time` updated.

## Proof from normal play

Each guest NPC summon: two "let through" lines on the host.

## Still unknown

- The guest's own display of these texts (forwarded lines answer it).

## Implementation notes

Built 2026-12-09, NOT run in game (PORT item 173). Inside 177 and 215 (no new switch, no stamp).

- Research (static): the row queue is always called from `0x1408122D0` with the menu manager, the priority, the force
  byte, the MenuString and a constant flag: no row id. Stop rule: the soonest-ending window list, `row ?` in the
  line; the priority is logged with each row message for the next build.
- `coop_messages.rs`: up to 4 windows (`open_window`, `spend_window`), `window opened {why} ({n} open)`.
- `sign_watch.rs`: `on_lua_event` (called by `net_trace::on_lua_event` before its log gate) opens the host's 1 s window
  on the guest's 4058; the host's summon for a guest opens the 30 s window; decision 4: both games watch the NPCs
  summoned from a sign (`Fellow`, 0.5 s, by entity id) and a death after being seen alive opens a 10 s window for
  "<NPC> has died".
- `forward.rs`: `own_network_target` no longer drops `coop_messages` (the old `coop` prefix caught it); the module
  ranks first.
- Tests: `two_windows_let_two_messages_through_in_either_order`, `a_summon_window_lets_one_message_through_in_time`
  (updated), `the_guests_touch_event_opens_the_hosts_window`, `a_summoned_npcs_death_is_seen_once`,
  `coop_message_lines_are_forwarded`.
