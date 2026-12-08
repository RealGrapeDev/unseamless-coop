# 14 - A smaller log, and probes for what build 24 never logged (crit co-op, the reward pop-up caller)

Date: 2026-12-08 (plan). Game: ELDEN RING 2.7.2.0. Paths relative to the repo root. Nothing built or run. Evidence
labels as in 01. Logs and clock as in 01.

Source: sweep A (spec 11 "size goal missed", "crit co-op: no effect seen", spec 06 nit), sweep B ("Log volume", B14).

## Goal

- The log shrinks by at least half (host about 291 KB/min in build 24) without losing any line a spec's proof needs.
- Crit co-op (PORT 142) writes one line per crit, so the next session shows whether it acts.

## What is true today

Log volume (live)

| what | host | guest G2 |
| --- | --- | --- |
| whole log | 10.8-11.05 MB in 38 min (291 KB/min; build 23 252) | 10.2 MB (319 KB/min; build 23 316) |
| per-message trace windows (`net: +N ms ...`) | 3.6 MB, 28k lines, 18 windows | 2.9 MB |
| `combat: msg` lines | 1.26 MB (5,198 "sent") | 1.24 MB |
| 2 s lines `log_budgets` did not cover (messages sent/read, side-channel state, `hooks over 2 s`) | about 1.4 MB | about 1.2 MB |
| talk questions | 657 KB | 714 KB |
| solo_rules SpEffect and condition lines (top repeat: SpEffect 9645 on one entity, 1472 lines) | 684 KB | 854 KB |
| event instruction dumps | about 610 KB | about 600 KB |
| flag lines (one guest temp flag alone 666 lines) | 359 KB | 475 KB |
| probes outside a session (objact L0, presence roster every 1 s) | about 460 KB | about 530 KB |

Other (live; static)
- Crit co-op: only the "enabled" line at boot; no "can be hit by everyone" or "kept its vanilla invincibility" line
  despite throws on the Scion, Groveside and Margit. `consider()` returns early unless the defender's throw-invincibility
  flag is up, and it never was.
- The guest's award caller address is printed as an offset outside the game's exe (sweep A, spec 06 nit).
- Our crash filter is displaced at every start (by eldenring.exe) and on the host at 08:21:59 (by crashhandler64.dll); it
  is re-asserted each time, but a crash while displaced would log nothing (B14).

## Decisions

1. **Caps** (under `log_budgets`, 178; no new switch): trace windows 1000 lines each, fewer triggers, tag 0x55 counted
   instead of traced; `combat: msg` 500 per fight; the 2 s lines on change or every 30 s; talk questions 100 a load;
   SpEffect / condition lines capped per (effect, entity) per load; event dumps once per event per session (start-up
   scripts 0 and 50 stay per block); flag lines capped per flag per load; out-of-session probes only in a session or every
   30 s. Every cap says once that it was reached.
2. **Nothing a proof needs is cut:** the builder lists every "Proof from normal play" line of this batch and of
   2026-12-07c/12-07 and checks each survives (R1).
3. **Crit co-op probe:** one line per crit (thrown, a player throwing, the get-up) naming the victim, which flag set it
   checked, its status and the flag's value, and why `consider()` returned.
4. **The award caller** is printed as `eldenring+rva` or `module+offset` with the module named.
5. **The crash filter:** each re-assert logs who displaced it and how long it was displaced; a shorter re-check interval
   while a session is on (research 2).

## Research before code (read-only, results go in PORT item 156)

1. R1: the proof-line list (decision 2): grep each spec's "Proof from normal play" for its lines and map each to its cap.
   A proof line under a cap is exempted.
2. R2: the crash-filter re-assert interval and its cost (one SetUnhandledExceptionFilter read per check). If a shorter
   interval costs more than 0.1 ms a frame: keep the interval, log only.
3. R3: crit co-op's victim read: which flag set the throw-invincibility check reads, and whether 2.7.2.0 moved it (the
   reason `consider()` never passes). The probe ships either way; a fix is a later spec.

## Changes

- `net_trace.rs`, `net_watch.rs`, `combat_watch.rs`, `solo_rules.rs` (`log_talk_line`, `log_condition`, the SpEffect
  log), `door_watch.rs` (the dump key), `flag_sync.rs` (flag lines), `features/presence_probe.rs`, the objact probe:
  decision 1's caps (each in its own logging function; no behaviour change).
- `crates/unseamless-core/src/log_budget.rs` (new, pure): the cap table of decision 1 and the proof-line table of R1,
  with their tests (core has no such module in build 24).
- `features/crit_coop.rs`: decision 3. `item_popup.rs` / `items_both.rs`: decision 4. `crashdump.rs`: decision 5.
- `docs/PORT-2.7.2.0.md`: item 156; item 142 gets the probe and R3's answer.

## Live switches

None new (`log_budgets` 178 covers the caps).

## Log lines

- `log_budgets: {what} capped at {n} for this {window|fight|load|session}` once per cap.
- `crit_coop: crit on {victim} ({kind}): set {s}, status {st}, flag {v} - {acted|returned: why}` (capped 50 a session;
  review: 10 a stretch outside one, and `{s}` is `open field` or the real `chr_sets[N]`).
- `crashdump: our crash filter was displaced by {module} for {ms} ms - restored`.

## Failure paths (what the player sees)

- None. A cap reached early loses later lines of that kind only; the cap line says so.

## Tests

`unseamless_core::log_budget::tests` (new caps), `no_proof_line_is_capped` (a table of the proof lines from R1).

## Proof from normal play (no test sheet)

The next session's log size (target under 150 KB/min on the host) and the crit lines at the first throw.

## Still unknown

- Why crit co-op never acted (R3 and the probe).

## Implementation notes

Built 2026-12-08 in the parallel copy `re-output/par25/smaller_logs` (NOT run in game). PORT item 156 (and item 142's
build 25 bullet) holds R1-R3's answers and the change list.

- **R1:** the proof table is core `log_budget::PROOF_LINES` (74 lines from 12-08 01-14, 07c 01-11, 07 combat 01-05);
  `no_proof_line_is_capped` passes. Exempted by name: the combat types a proof reads (0x0F, 0x15, 0x1C, 0x12) and the
  hook-timing windows with a long frame. Per-key caps always write each key's first line (12-08/04's boss flag line).
  In-session world conditions are in no capped family (review fix below: a proof is often a key's Nth change).
- **R2:** the guard thread's check costs no game frame; 1 s in a session, 3 s outside.
- **R3:** 2.7.2.0 still sets and tests bit 3 of the action-flag module's word at +0x40 (the SDK's field); why it never
  reads up at our phase is left to the probe (as planned: "the probe ships either way").
- **Deviations (the code's facts and decision 1's intent, "at least half"):**
  1. Combat: the 500 a fight counts only the message types no proof reads (0x46, 0x47, 0x57, 0x30); the proof types keep
     build 24's budget. Outside a boss fight the same types get 100 a load (P3's scopes include every load end, so 500
     a scope alone left about 320 KB of 0x46/0x47 field-combat lines on the host).
  2. Trace windows: also 100 lines per message type per window (counted in the window's summary), besides 1000 a
     window and tag 0x55 counted; "fewer triggers" = no window for another game's finished load and for the session
     becoming None / OnLeaveSession (trips, this game's loads and session joins keep theirs).
  3. "The 2 s lines on change": `net: messages` sums its counts and writes on a type new to that member this session or
     every 30 s; the side channel's line on a change of its state number; `hooks over 2 s` with only slot time every
     30 s (a long-frame window always: its stall probe is a proof of 07c/11).
  4. SpEffect: per (effect, entity) 2 lines a load, plus 4 entities per effect a load (build 24's 9645/9629 lines were
     one line per entity of a group). World conditions: 2 lines per key a load, plus 50 a load outside a session (the
     guest's own solo world wrote about 330 KB of `[Some(None)]` condition lines). Flags: 2 per flag a load. Talk: 100 a
     load and 100 a talk window (build 24 400 / 300).
  5. door_watch is unchanged: its dumps were already once per event id per session (start-up scripts per block); the
     597 lines were 473 different events. join_speed's TexStabilizeWait lines are not capped (17 KB, a load's own lines).
     The census (presence_probe) is written on a change of its players' part or every 30 s; the objact finder lines
     outside a session every 30 s.
  6. The crash filter keeps its once-per-episode line (a displacer that re-takes the slot every check would otherwise
     write every second), and an episode re-taken more than once writes its end with the re-assert count and duration.
     The duration is an upper bound (since the last check that found the slot ours); the line says so.
  7. The award caller: the absolute return address is read at the hook's entry; outside every module (a hook's
     trampoline) the line adds the first exe return address of the next 16 stack slots.
- **Expected size (simulation of these rules on build 24's lines, not a run):** host about 149 KB/min (from 291), guest
  G2 about 177 KB/min (from 319). The next session's log is the proof.
- Gates (this copy): `cargo test --offline --workspace`, both clippy gates, `cargo build --offline --release`,
  `check-source.cjs` (exit 0, no failures; no hook added), Cargo.lock identical to the base.
- **Review fixes (after the build, same copy; NOT run in game).** Part A: the implementer's not-done items need a live
  session (the probes' answers, the real size) or were deliberate (door_watch already one line per event; join_speed's
  few lines are join proof); nothing left to build. Part B, each finding checked against the code and build 24's logs:
  1. World conditions (important, fixed): the per-key cap applied in a session too, so a proof that is a key's 3rd or
     later change in a load (build 24 G2 L16: 9005800's own-world verdict changed 7 times at the fog) was cut, and the
     test only proved first lines survive. Now no condition budget applies in a session (build 24's 8000 session cap
     only; a busy lock no longer drops an in-session line either); outside a session the 2 per key and 50 a load stay.
     Build 24's in-session condition lines under the old cap would have saved about 4 KB a session (simulation), so the
     cut was not worth a proof. `no_proof_line_is_capped` now also asserts that no in-session condition proof line is in
     a capped family; the solo_rules test walks the 7 changes.
  2. and 6. SpEffect load-end count lines (fixed): they were admitted against the new load and always dropped. Now
     admitted against the load that ended (`EffectCaps::admit_pending`: once per pair whose first line was written,
     past its 2 lines too, since that line carries the counted applies). Test
     `a_pairs_count_line_at_a_load_end_is_written`.
  3. and 10. Combat messages no proof reads after a fight (fixed): their scope also ends when the fight ends, so the
     field gets its own 100 a load. Test `the_field_after_a_fight_gets_its_own_budget`.
  4. and 7. Crit probe budget and set (fixed): the budget scope moves on entering or leaving a session (50 a session, 10
     a stretch outside one), so solo crits or an earlier session never use up a session's lines; the set is the real
     `WorldChrMan::chr_sets[i]` index or the open field. Test `solo_crits_never_use_up_the_sessions_probe_lines`.
  5. Award caller scan (fixed): a stack slot counts only if it points into the exe at least 0x1000 past its base, the 7
     bytes before it are readable (door_watch's budgeted check) and end in a call instruction (E8, FF 15, FF /2 with a
     register, [reg], disp8, disp32, with or without SIB); the line says `(stack scan: the first exe return address)`.
     Test `only_an_address_after_a_call_is_a_return_address`.
  8. Per-key scopes on a host that stays in one load (fixed for the `flag:` and temp-flag lines; the conditions by
     fix 1): their scope is `world_load::log_scope` = the load number and a roster epoch that combat_caps bumps on every
     roster change it reads (once a second in the world). Test `the_log_scope_moves_on_a_load_or_a_roster_change`.
  9. `net: messages` after a rejoin in place (fixed): a member and direction with no message for a whole 2 s window
     writes what it had summed (`; then none for a window (forgotten until it sends again)`) and is dropped, so a rejoin
     writes its first line at once with the new link's counts. Test `a_quiet_member_is_forgotten_and_a_rejoin_writes_at_once`.
  Rejected: none. Left open (a live run): whether the logs really shrink to the estimate (unchanged within a few KB),
  and what the crit, award and crash-filter probes show.
- Gates after the review fixes (this copy): `cargo test --offline --workspace` (core 793 + 1 ignored, coop 716; other suites 23, 31 + 1 ignored, 3, 3), both
  clippy gates, `cargo build --offline --release`, `check-source.cjs` (exit 0, no failures; no hook added), Cargo.lock
  identical to the base.

## Build 25 merge

- Build 25 merge (2026-12-08): no switch, PORT item 156 (its addition to item 142 kept in place, before item 143).
  `world_load.rs` holds both this spec's `log_scope()` and spec 10's `active()`. No combination failure.
