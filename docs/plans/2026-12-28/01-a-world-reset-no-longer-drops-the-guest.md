# 01 - A world reset no longer drops the guest (send budget)

Date: 2026-12-28 (plan). Labels: LIVE = in the logs, STATIC = read in the 2.7.2.0 exe or the game's own data, INFERRED =
follows from the two. What was read twice (investigation and plan) is listed in the README. H = host clock, G = guest
clock (about H + 7.8 s).

Source: found in the logs (five drops, four of them in a row after Godrick: the "reconnect loop"). Not in the owner's
nine points, but it ended the session.

## Goal

No burst of game messages, from any rest, join, load or reset, can make a game close its own link to a partner. World
resets stay, enemies respawn, nothing is skipped.

## What is true today

- LIVE: five drops, H 22:59:08, 23:11:18, 23:11:34, 23:12:11, 23:12:28. Each time the HOST closed the guest 168-310 ms
  after a world reset it ran, reason 0x8101000100000000; the guest saw 0x8000200500000000 (reset by the other side).
- STATIC: that reason is written at one place in the exe, `0x1423F7CC7` in `0x1423F7C60`: when the library's send
  answers "no" for a RELIABLE message, the game closes that player's connection.
- STATIC: the refusal is in `0x142641700`. A message costs `1 + len / 128` chunks; the chunks in flight on this
  connection (`[connection+0xF0]`) plus the new ones must be <= `[socket+0x58]` (compare at `0x14264178B`), else 0.
  A second refusal is an empty shared pool (`0x142642380`). The settings builder `0x140CAF360` writes chunk size 128
  (`0x140CAF3C0`), pool 4096 (`0x140CAF3C7`), 256 per connection (`0x140CAF3CE`).
- STATIC: only the network thread gives chunks back, once per tick; the tick sleeps 33 ms (`0x140CAD682`), or 8 ms once
  our `quick_net_tick` calls the session settled for 10 s.
- LIVE: a reset sends 0x24 x165, 0x1a x65, 0x31 x42 and a few big ones within a tick or two: about 330 chunks.
- LIVE: at 8 ms, 119 resets over all archived host logs, 0 drops. At 33 ms with a partner in this session, 18 resets, 5
  drops. The four other 0x81010001 closes on record (2026-12-08, "travel drops") were at 33 ms too.
- So the loop: every rejoin runs a world reset 2-3 s after the guest arrives, always inside the 10 s in which our own
  rule holds the tick at 33 ms.

## Why earlier fixes missed it

The host's close reason was logged but never traced to the code that writes it; the guest's side reads like a line
fault. Attention went to the RECEIVE pool and to the leave hooks, which this close does not pass. `quick_net_tick` hid
it in settled play. Build 28's `reset_drop_guard` turned the resets off after the first drop; not taken.

## Decisions

1. **The per-connection limit follows the shared pool.** New pure rule `send_budget::budget(partners)` =
   `clamp(3840 / max(partners, 1), 256, 1536)`. All connections together never pass 3840 of the 4096 chunks, so one
   stuck partner cannot starve another; 1536 stays under the receiver's 2048-chunk pool. Unknown roster: 768.
2. The value is written at the refusal test's entry, into `[socket+0x58]`, on both games. That field is read by that one
   test and sizes nothing. Raise at once; lower only when this connection has <= 64 chunks in flight.
3. **A reset always runs on the short tick.** From a world reset until 3 s after it, `wanted_period` answers 8 when the
   lobby is Host or Client, protocol 6 and two or more players, whatever the settle clock says. A second lever that
   needs no hook.
4. **A larger receive pool on both games, if R2 answers.** `0x1420436C0` is called once per connection with
   r9d = 0x800 chunks of 0x98 bytes. With the switch on: 0x1000. Spec 07 (a guest alone in its scene) gains the margin.

## Changes

- `crates/unseamless-core/src/send_budget.rs` (new, pure): `budget`, `next_limit(now, wanted, in_flight)`,
  `ours(chunk, pool, limit, last)`, `reset_window(since_reset)`.
- `crates/unseamless-coop/src/send_budget.rs` (new):
  - `place_jmp_back` at `0x142641700`, bytes `48 89 5C 24 08 48 89 6C 24 10 48 89 74 24 18` (15, no relative operand).
    rcx = connection, socket = `[rcx+0x18]`. Act only when `[socket+0x50] == 128`, `[socket+0x54] == 4096` and
    `[socket+0x58]` is 256 or our last value; else touch nothing, one line. Atomics only: this code runs on the game
    thread and on the network thread. Keep the highest `[connection+0xF0]` per 2 s window.
  - Log-only `place_jmp_back` at `0x1423F7CC0`, bytes `48 8B 4B 18 41 B1 01 49 B8 00 00 00 00 01 00 01 81` (17):
    reached only for a refused reliable message. Message type and flags from the frame, chunks in flight, the budget.
- `crates/unseamless-coop/src/net_watch.rs`: the reset window in `quick_net_tick` / `wanted_period`, set by
  `note_world_reset` (solo_rules::world_reset calls it already) and by `instant_join::rest`; the partner count for the
  budget kept in an atomic; the pool hook (`place_retn` at `0x1420436C0`, bytes `48 89 5C 24 08 48 89 6C 24 10 48 89 74
  24 18`, 4 register arguments, acting only when the return address is `0x142043265` and r9d == 0x800).
- `crates/unseamless-coop/src/hook.rs`: the RETN_ARITY row of the pool hook (4, 4).
- `crates/unseamless-coop/src/session_probe.rs`: MEMBER-LEFT gains the last reset's age and the budget.
- `crates/unseamless-coop/src/solo_rules.rs`: the three switches. `scripts/port/check-source.cjs`: the entries above and
  the immediates at `0x140CAF3BD`.

## Live switches

| name | index | default | off means |
| --- | --- | --- | --- |
| `send_budget` | 237 | on | 256 is written back on the next send (the game's limit) |
| `reset_fast_tick` | 238 | on | build 27's settle rule alone |
| `recv_pool_large` | 239 | on | the game's 2048 chunks (read when a connection is made) |

Stamp `[defaults 2026-12-28a]`.

## State, lifecycle, failure paths

- The limit lives in the session's socket and goes with it; nothing to restore. A new session starts at 256 and the
  first send raises it.
- Bytes or fields differ: that part is off with one warning; decision 3 still works.
- Session ends, quit, load: no state of ours beyond atomics that the next session overwrites.
- Mixed builds: nothing on the wire changes. A build 29 host protects a build 27 guest at once; a build 27 host is not
  protected (its own sends are the ones refused).

## Log lines

- `send_budget: limit 256 -> {B} chunks a partner ({n} partner(s))` (on change).
- `send_budget: peak {n} of {B} chunks in flight in the 2 s around a world reset` (once per reset, 60 a session).
- `send_budget: a reliable 0x{type} was REFUSED ({n} of {B} chunks): the game closes this partner` (must never appear).
- `net: network thread 8 ms for a world reset`.
- `net: receive pool set up with {n} chunks`.

## Tests

`send_budget::tests`: `all_partners_together_stay_under_the_pool` (1-15), `never_under_the_games_own_limit`,
`a_330_chunk_burst_passes_for_1_to_5_partners_and_fails_at_256`, `lowered_only_when_nearly_empty`,
`foreign_values_are_left_alone`; `net_watch::tests::a_reset_runs_on_the_short_tick`, `the_window_ends_after_3_s`;
the live-default test for 237-239.

## Research before code (PORT item 186)

- R1: confirm with peek.cjs the four constants above and that no branch lands inside the 17 bytes at `0x1423F7CC0`
  (none found in the full listing for this plan).
- R2: which allocator reaches `0x1420431D0` and whether it can grant 0x98000 + 0x10000 bytes a connection. NOTE: the
  second allocation's result is not tested by `0x1420436C0`, so "it answered 0, ask again with 0x800" covers only the
  first. Fallback design: if the allocator is a fixed heap, or cannot be read, 239 ships reserved; 01 and 07 do not
  depend on it.
- R3: `next_limit` runs on two threads: the write is one aligned u32; keep it a plain store.

## Still unknown

- The exact chunk count at a refusal was never logged (330 is summed from the send window). The peak line settles it: a
  peak above 256 with nobody dropped proves the cause.
- Areas denser than Stormveil: margin 4.5 times the largest burst seen with 1-2 partners, 2.3 times with 5.

## Implementation notes

Built 2026-12-28 (PORT item 186), not run in game. The cause stands; two facts of the plan did not, and the design
changed with them.

- **The shared pool is not 4096.** `0x140CB4F00`, called by the create and the join right after the builder, writes the
  pool over: (player limit - 1) * 256. For our 6-player sessions that is 1280 chunks for 5 slots; the vanilla limit times
  the slots uses all of it. Decision 1's 3840 and decision 2's `[socket+0x54] == 4096` test would have left the fix
  switched off in every session. The receive pool's 2048 is written there too (`0x140CB504F`).
- **The receive pool is made for every slot at once**, when the session is set up, not when a partner arrives.
- **R2:** the allocator is the game's fixed 15 MiB NETWORK heap, and its interface answers "free bytes" and "largest free
  block" under its own lock. So "will it fit" is asked before anything is allocated; the unchecked second allocation of a
  pool cannot be reached short of memory. 239 ships built, not reserved.

What was built instead of decisions 1, 2 and 4: one register-preserving hook at `0x140CB5084`, where the game has just
written the session's settings and nothing has read them. It sets limit, shared pool and receive pool together.

| slots | heap has room | no room |
| --- | --- | --- |
| 5 (6 players) | limit 1228, pool 6140, receive 4096 | limit 640, pool 1280, receive 2048 |
| 3 | limit 1536, pool 4608, receive 4096 | limit 384, pool 768, receive 2048 |

- With room, limit * slots <= pool: a stuck partner cannot take another one's share. Without room, one partner can hold
  at most half of the pool (2 slots or fewer: the game's 256 stays; `reset_fast_tick` covers those).
- 237 and 239 are read when a session is made (off for a running session changes nothing until the next one). The rules
  `next_limit` and `ours` became `plan` and `Settings::send_known` / `recv_known`; the test
  `lowered_only_when_nearly_empty` has no subject any more, `the_pools_grow_only_with_room_in_the_heap` takes its place.
- No `Retn` hook, so no RETN_ARITY row.
- Decision 3 as written, and the 8 ms are written before the reset's own messages, not on the next frame. It needs
  `quick_net_tick` on (off means the game's 33 ms everywhere).
- The peak counts the message being sent too, as the library's own test does, in the 2 s after a reset.

