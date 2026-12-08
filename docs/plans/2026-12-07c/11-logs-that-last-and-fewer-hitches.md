# 11 - Logs that last the whole session, a smaller log, and fewer memory-query hitches

Date: 2026-12-07 (plan; the session ran 2026-12-08 01:40-02:26 UTC). Game: ELDEN RING 2.7.2.0. All paths are relative
to the repo root. Nothing in this spec was built or run. Evidence labels as in 01.

Logs: H, G1, G4 as in 01. Each PC's own clock.

Source: sweep B findings B2 (budgets ran out before the evidence was needed), B3 (log volume), B6 and sweep A F9 (the
OS memory queries are a real guest stutter; the slow-frame line's "ours" leaves hook time out), B10 (two kill flags
re-reported after every reset; a check only). Revised 2026-12-07 after the plan check (concerns 7 and 8). No owner report names these; they decide whether the next session's
logs can answer the open questions of specs 04, 05 and 07, and they remove a hitch the guest feels.

## Goal

- No log category the specs of this batch rely on runs out mid-session: budgets are per load, per fight or per talk,
  not one per session.
- The host's log shrinks by about 60 % with nothing of value lost (messages to itself, per-message lines of the
  movement message, unchanged stats and rosters, heartbeat lines).
- The mod's OS memory queries no longer add up to tens of milliseconds in one frame: budgeted asks stop once 2 ms is
  spent (the ask that crosses it still costs its own time); a single slow ask is removed only if R3 proves the
  load-long cache.

## What is true today

Budgets (live, sweep B2)

| budget | ran out at | what was lost |
| --- | --- | --- |
| talk questions (1500 a session, `solo_rules::TALK_LOG_MAX`) | H 02:00:53, G1 02:01:09 | Melina at the Margit grace, Gostoc, Godrick; the host's grace prompt after the wipe (spec 05); the kept lines name the talk script only by pointer |
| shared-clock event lines (600) | H 02:21:38, G4 02:21:31 | Godrick's last attempt (spec 04 takes this one: per-fight caps) |
| hook timing (900) | H 02:12:29 | the host's hook timing for Stormveil and Godrick |
| SpEffect log (1000) | H 01:56:32 | SpEffects from Margit on |
| message trace (40,000, `net_trace::DETAIL_MAX`) | 39,701 used on the host | would have stopped after one more load or trip |

Volume (live, sweep B3)
- The host wrote 11.6 MB in 46 min (79,610 lines); G1 7.4 MB in 22 min.
- 46 % of the host log is the 20-30 s message-trace windows; within that, 1.45 MB is messages the host sent to its own
  Steam id (one Steam P2P session throughout: probably no network traffic) and 1.19 MB is message 0x26 (3 per frame
  per member).
- Network stats every 2 s even when unchanged: 1.17 MB. The presence roster every 1 s: 1.16 MB. solo_rules 0.93 MB,
  event flag lines 0.51 MB, door_watch 0.49 MB (mostly event instruction dumps), the "SendP2PPacket #N" and "SYN
  SUPPRESSED" heartbeat lines every 2 s.

OS memory queries (live, sweep A F9 / B B6; static)
- door_watch's `readable_region` asks the OS (`VirtualQuery`) for an address outside its 1 s region cache
  (`REGION_TTL`). Single asks took 10-35 ms on these PCs: host H 01:53:41-42 two asks took 32.6 ms of a 49 ms frame;
  guest G 02:00:08 three asks took 43.4 ms of a 58 ms frame; about 0.4 s of asks in one 2 s window at each guest join
  (G 01:42:06, 02:11:05); totals 2.84 s in G1, 1.56 s in G4; in G4 41 of 92 windows had an ask over 1 ms. Plan
  2026-12-06/04's count budget does not help: the cost is per call.
- The 280-470 ms frames are not our hooks (1-2 us, at most 16.5 ms on the host; at most 0.3 ms on the guest); they
  cluster at deaths, go-homes and loads. The slow-frame line's "ours" figure leaves hook time out.

Kill flags (live, sweep B10)
- Kill flags 1041375002 and 1041385004 were each reported as "the other player's kill" 7 times, right after world
  resets: a harmless re-sync, or an enemy that should come back after a rest staying dead on one side.

## Decisions

1. **Budgets per scope** (switch `log_budgets`; off = build 23's caps):
   - talk questions: per load 400 and per talk script id 60 a load, plus a 30 s window after any talk command 128 with
     its own 300 (Melina's and the grace talk's questions, spec 07's offer gate); the session total becomes a safety cap
     of 6000; the kept lines name the talk script's ESD id and block, not only its pointer;
   - hook timing: 150 lines per load;
   - SpEffect log: 200 lines per load;
   - message trace: a budget of 3000 lines per trace window, the session safety cap raised to 60,000.
2. **Volume cuts** (same switch):
   - the message trace skips messages to this game's own Steam id (one count line per window);
   - message 0x26 is counted per window (count, bytes, per member), not one line each;
   - network stats are written on change (a changed field) or every 30 s;
   - the presence roster on change or every 30 s;
   - the steady heartbeat lines ("SendP2PPacket #N", "SYN SUPPRESSED") are dropped (their counts join the stats line);
     the pings around a link end, a channel close, a refused session request or a leave are still written by spec
     01's `PING_RING` (plan check concern 7: spec 01's crash timing rests on those lines);
   - door_watch's instruction dumps stay as they are: build 23 already dumps each event once per id per session
     (`dump_key`); only the start-up scripts 0 and 50 are keyed per block, because they are a different script in every
     map block (34 + 18 of the host's 1,081 dump lines; the rest are one dump per id split into 16-instruction lines).
3. **Memory queries** (switch `os_query_budget`, renamed from the first draft's `region_cache`; off = build 23):
   - a per-frame time budget: once 2 ms of OS asks were spent in a frame, budgeted callers read None (they already
     retry on a later frame); decision callers (`readable_always`) are not budgeted. This is the safe half and is built
     in any case: it never treats memory as readable that the OS was not asked about within the existing 1 s TTL;
   - a probe line every 10 s naming the slowest ask: its caller (file:line), address, region base, size, type and state;
   - **the load-long region cache only if research proves it safe, else it is dropped** (plan check concern 8,
     resolved). A cached "readable" for a region the allocator decommits within a load turns into a read fault, and a
     "changed within a load" check can only see it when the OS is asked again, so no runtime check can make the cache
     safe; only proof can. Built only if R3 shows, statically, for each region kind it would cover, that the game never
     decommits or releases it between two of its own load starts (the allocator's release and decommit paths named, and
     none reachable for that arena outside a load), and R3's evidence is complete for every caller R1 names. Anything
     less (a release path not traced, an arena that can shrink, a region kind R1 cannot name) drops the cache from this
     build: the 1 s TTL stays, the reason goes in PORT item 136, and the budget alone ships. No weaker form (a sampled
     re-check, a shorter TTL) is built in its place.
4. The slow-frame line's "ours" adds the hooks' time (with its own label), so it is no longer read as all of ours.
5. Kill flags: research only (R5); no code.

## Research before code (read-only, results go in PORT item 136)

- R1: from build 23's per-site stats lines ("{file}:{line} {asks} asks {ms} ms"), the callers that spend the most, and
  for the slow asks whether the address lies in a large committed heap arena or a reserved/free range.
- R2: the talk-question line's ESD id and block for a talk script pointer (talk_sync already reads the key for its
  relay; reuse it, no new address).
- R3: whether the game's heap arenas (the regions R1 names) are ever decommitted or released within a load: the
  allocator's release and decommit paths (every call of the OS's decommit/release from the game's allocators, and
  which arenas reach them), statically. Live lines cannot prove it (they only see a change when asked again); they
  only illustrate. Stop rule: anything but a complete static proof for a region kind drops the load-long cache (decision
  3).
- R4: which lines the earlier plans' "One-run proof" sections and this batch's specs cite as evidence, in net_trace,
  net_watch, presence_probe AND session_probe (spec 01's crash timing rests on its probe-ping lines: pings #550, #720,
  #725, #1146), so no proof line is cut; any cited line that a volume cut would remove is kept or moved into a
  per-event block (as spec 01's `PING_RING`).
- R5: what 1041375002 and 1041385004 are (map, enemy, respawn rule), from the flag tables in the research folders;
  written in the PORT item only.

## Changes

### `crates/unseamless-coop/src/solo_rules.rs`

- `log_condition` / `log_talk_line`: the per-scope talk budgets (decision 1) and the script's ESD id and block in the
  line; the 128 window from `talk_sync::last_spawn_age()` (a new read-only pub fn in talk_sync; spec 07 owns the rest of
  that file).
- The SpEffect log's cap per load.
- Append `LogBudgets` (178), `OsQueryBudget` (179); `LIVE_NAMES`:
  - `("log_budgets", "log caps per load, per talk script and per trace window instead of one per session; no trace lines for messages to this game itself or per movement message; stats and roster only on change (solo_rules.rs, net_trace.rs, net_watch.rs, presence_probe.rs, session_probe.rs)")`
  - `("os_query_budget", "OS memory queries limited to 2 ms a frame for budgeted callers and the slowest query named every 10 s; game regions proven never released within a load kept for the load (only if built) (door_watch.rs)")`
  `LIVE_ON` two `true`; `LIVE_FILE_STAMP` -> `"[defaults 2026-12-07r]"`.

### `crates/unseamless-coop/src/net_trace.rs`

- The trace window's own budget; self-addressed messages counted; 0x26 counted per window; `DETAIL_MAX` 60,000.

### `crates/unseamless-coop/src/net_watch.rs`

- The stats line on change or every 30 s, with the heartbeat counts; the slow-frame line's hook time (decision 4).
- The hook-timing lines' per-load cap (`HOOK_LINES_MAX` / `HOOK_LONG_LINES_MAX`, 900 a session each today, live here).

### `crates/unseamless-coop/src/features/presence_probe.rs`

- The roster line on change or every 30 s.

### `crates/unseamless-coop/src/session_probe.rs`

- The steady heartbeat log lines ("SendP2PPacket #N", "SYN SUPPRESSED") removed; their counts go to net_watch's stats
  line. Spec 01's `PING_RING` and its per-event blocks are not touched (spec 01 owns them and the other functions of
  this file).

### `crates/unseamless-coop/src/door_watch.rs`

- `readable_with`: the per-frame time budget; the slowest-ask probe; the load-long cache only if R3 proved it (decision
  3).

### `docs/PORT-2.7.2.0.md`

- Item 136: R1-R5's answers, the budgets, the region rule.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `log_budgets` | 178 | on | behaviour (logs) | build 23's caps and volume |
| `os_query_budget` | 179 | on | behaviour | build 23's 1 s cache and count budget; the slowest-ask probe line is written anyway |

Stamp: `[defaults 2026-12-07r]` (both).

## Log lines

- `solo_rules: talk question cap for {esd}/{block} reached this load ({n})` / `... the 30 s Melina window's cap reached`
- `net_trace: window {n}: {k} messages to this game itself (not traced); 0x26 x{c} ({b} bytes) per member [..]`
- `door_watch: slowest OS query in the last 10 s: {ms} ms at {file}:{line} for {addr:#x} (region {base:#x} +{size:#x}
  {type} {state}); {n} asks skipped by the frame budget`
- `door_watch: load-long region cache {built for {kinds}|not built ({why})}` (once at install)
- `net_watch: slow frame {ms} ms: ours {a} ms, hooks {b} ms, OS queries {c} ms`

## Failure paths (what the player sees)

- None in play; a budget still runs out in an unusual session: its cap line says which scope.
- R3 not a complete proof: only the time budget is built. It stops further budgeted asks in a frame once 2 ms is spent,
  so a frame's budgeted asks cost at most 2 ms plus the one ask that crossed it (a single ask took 10-35 ms tonight:
  that one still costs its time); decision callers still ask (rarely). Only the load-long cache would remove the
  single slow ask.

## Tests

`solo_rules::tests`: `talk_budget_per_load_and_per_script`, `the_128_window_has_its_own_allowance`.
`net_trace::tests`: `self_messages_are_counted_not_traced`, `message_0x26_counted_per_window` (a Rust test name cannot
start with a digit), `window_budget`.
`door_watch::tests`: `frame_time_budget_reads_none_after_2_ms`, `decision_callers_are_never_budgeted`,
`without_the_proof_the_ttl_stays_1_s` (and, only if the cache is built, `a_proven_region_kept_until_the_next_load_start`).
`net_watch::tests`: `stats_only_on_change_or_30_s`.
`solo_rules::live_default_tests`: 178-179 on, stamp `[defaults 2026-12-07r]`, the table's end pinned at 179 (the last
switch of this batch).

## Proof from normal play (no test sheet)

Any session of 45 minutes or more: no session-wide cap line before the end for talk questions, hook timing, SpEffects or
the trace; the host log under about 5 MB for 45 minutes; the slowest-query line's `asks skipped by the frame budget`
count above 0 at joins and loads, and the guest's own hitch lines (net_watch's frame lines) with OS-query time at most
2 ms plus one ask per frame (under 2 ms in total only if the load-long cache was built).

## Still unknown

- Why single OS queries take 10-35 ms on these PCs (R1 names the regions).
- Whether the heap arenas are stable within a load (R3; without a complete proof the cache is not built).
- The two kill flags' meaning (R5).

## Implementation notes

2026-12-07, built in re-output/par24/logs_and_hitches (on build 23, 16c8ac9), NOT run in game. Research R1-R5 and
the budgets are in PORT item 136. Where the code and this spec differed, the code's facts were followed:

- Switch indices 158 (`log_budgets`) and 159 (`os_query_budget`), stamp `[defaults 2026-12-07h]`, 160 entries: this
  copy's table ends at 157 (`rejoin_retry`); the spec's 178/179 and stamp `r` assume the whole batch. The merge
  renumbers. `rejoin_retry_ends_the_table` keeps only its own index; `os_query_budget_ends_the_table` pins the end
  and the stamp. The `log_budgets` description also names stamina_watch.rs (the SpEffect cap's file).
- R3 found no complete static proof (the game's release wrappers are reached through a function-pointer table whose
  callers cannot be listed; other modules can release memory too): the load-long cache is not built, the 1 s TTL
  stays, `a_proven_region_kept_until_the_next_load_start` does not exist, and the install line names the reason.
- The SpEffect log's per-load cap lives in stamina_watch.rs (its `EffectCounts`), not solo_rules.rs; only the
  `stamina_watch`-on path changed (the off path keeps its silent 600 cap). Each load starts the (effect, entity) pairs
  over (their entities are the load's), after writing the count line of every pair with applies not yet in a line.
  Its cap is 1000 a load, not 200 (review fix, below).
- The 128 window exists only while talk command 128's hook is installed (`melina_watch` not off at start).
  talk_sync.rs (spec 07's file) got one recording line at the top of `on_spawn` plus `last_spawn_age()`.
- `PING_RING` (spec 01) is not in this copy, so session_probe keeps a ping's own line for the first ping to a peer and
  whenever its result changes; only identical repeats are counted (R4). The SYN line is written once per process,
  then counted. The counts are appended to net_watch's per-peer line, which is now written on change or every 30 s.
- The "net: side channel to" line in coop.rs (spec 01's file) and net_trace's "net: messages" lines (per member and
  type every 2 s) are build 23's (review fix: the first build had thinned the latter).
- Decision 4 (the slow-frame note's labels) is under `log_budgets`; its text: "ours (module ticks and hooks) ...
  module ticks {a} ms, hooks {b} ms, OS queries {c} ms" (OS query time is split out of the hook time).
- "A frame" for the 2 ms budget runs from one start of the session-actions frame (`door_watch::frame_begin`, called
  first in its `on_frame`, before any module) to the next; only after 1 s with no frame start do 33 ms time slots stand
  in. The time budget is applied together with build 23's 0.5 s count budget, never instead of it. `Known::check`'s
  shim is a decision caller like `readable_always`: never budgeted.
- Hook timing's per-load cap is one counter per kind (the slot lines and the long-frame lines), 900 each a load (not
  150, review fix below), with a session safety cap of 6000 per kind on build 23's counters.
- Extra tests beyond the spec's list: `the_slowest_query_line_names_the_region`, `a_load_cap_starts_over_at_each_load`,
  `ours_adds_the_hooks_with_their_own_label`, `only_a_changed_probe_ping_gets_its_own_line`,
  `the_roster_is_written_on_change_or_every_30_s`, `a_new_load_starts_the_effect_pairs_over`. The talk tests sit in
  `solo_rules::script_watch_tests`.

Review fixes (2026-12-07, same copy, NOT run in game; every finding checked, none rejected):

- Talk lines and the condition log: build 23 counted every talk line in `CONDITION_LOG_MAX` (8000) as well, and both
  `log_condition` and `log_talk_line` stopped silently once it was full, so the 6000 talk safety cap would have filled
  the world-condition log in a long session (no IsMyWorld or map-owner lines after it, no cap line). With `log_budgets`
  talk lines are counted apart (`talk_apart`, numbered `condition #t{n}`) and a full condition log writes one cap line.
  Tests `talk_lines_do_not_fill_the_condition_log`.
- "net: messages": the first build wrote the per-member, per-type 2 s counts only on a change of their types or every
  30 s, dropping the skipped windows' counts; the spec did not ask for it and combat plan 2026-12-07/01 reads its per-2 s
  rates from them. Restored to build 23's 2 s lines.
- The frame budget's frame: slot mode started 100 ms after door_watch's tick, so a 280-470 ms frame got a fresh 2 ms
  every 33 ms, and the asks of the modules ticked before door_watch were charged to the frame before. Now the frame
  starts at the session-actions frame's start (one line in session_actions.rs) and slots only after a 1 s stall.
  `frame_time_budget_reads_none_after_2_ms` pins a 470 ms frame as one budget.
- SpEffects: a new load dropped pairs with applies not yet written (spec 05's "then none" line lost); now their count
  line ("{n} more applies in {s} s, then a new load ({q} s after the last)") is written first. The misplaced doc lines
  of `a_repeating_effect_that_stops_gets_its_last_count` are back on it.
- Per-load caps no smaller than build 23's session caps: hook timing 150 -> 900 a load per kind (+ 6000 a session per
  kind), SpEffects 200 -> 1000 a load (+ 10,000 a session). The spec's numbers would have run out within 3-5 minutes of
  one long load, before build 23's did.
- Probe ping counts per peer (`session_probe::Beat`): one global count went to the first peer's stats line due, and one
  last (peer, result) gave every ping its own line when two peers' pings took turns. Test
  `heartbeat_counts_are_kept_per_peer`.
- `talk_script_id` follows the TalkScript pointer only when it is an aligned user-space address inside memory the OS
  reported readable in the last second (`door_watch::readable_cached`; no OS question inside the talk code), else
  `block ?`; PORT item 136's R2 said "every read guarded", which was not so. Test
  `a_talk_script_pointer_is_followed_only_when_plausible`.
- The Proof's "OS-query time at most 2 ms plus one ask per frame" holds for the budgeted callers only: R1 found most of
  the OS time in the decision callers (`readable_always`) and `Known::check`, which this spec leaves unbudgeted, so a
  guest's slow-frame lines can still show 20-40 ms of OS queries. The next session should show the budgeted asks
  stopping at 2 ms (the skipped count) and, in the slowest-query line, which caller and region the remaining slow asks
  come from (PORT item 136, Next run).

Still open (a live run or an owner decision): the 10-35 ms single asks themselves (the decision callers' asks are not
budgeted; budgeting them is a behaviour change for the owner to decide after the next session's slowest-query lines);
the load-long cache (R3 stop rule); the enemy behind 1041375002 / 1041385004 (no flag table or map data in the research
folders names it).

**Merged into build 24 (2026-12-07):** `log_budgets` 178 and `os_query_budget` 179, stamp `[defaults 2026-12-07r]`;
`os_query_budget_ends_the_table` pins adjacency to `guest_npc_signs` and 179. `session_probe.rs` keeps spec 01's
`syn_sent` / `crashdump::call_end` steps under this spec's budget gating; `talk_sync.rs` keeps spec 07's removal of the
Melina news and adds `LAST_SPAWN` in `on_spawn`. The combat probes' message lines (net_trace) use combat_watch's own
budget outside the `net_watch` gate, so no trace window tie-in was needed. The table's end (184 entries) and the final
stamp `[defaults 2026-12-07u]` are pinned by the combat batch's `parry_claim_watch_sits_after_smooth_enemy`; gates run
on the merged tree (PORT item 136).

**Cross review of build 24 (2026-12-07):** three seams with this spec's rule, fixed (log only):
- net_trace's `detail_open()` (combat_message leaves a combat message to the trace when it says the trace logs it)
  still compared with build 23's 40,000 and ignored the window's 3000. It now uses `detail_max()` and, with
  `log_budgets`, the open window's own lines (`trace_takes`), so a combat message is never written twice past 40,000
  nor lost in a full window. Test `net_trace::tests::the_trace_takes_a_combat_message_only_under_the_same_limits_as_
  its_lines`.
- Spec 05's grace gate lines: per arm (80) under a session safety cap (2000), was 300 a session (spec 05's note).
- Spec 02's fog lines: per load (200) under a session safety cap (4000), each with one cap line, was a silent 400 a
  session (spec 02's note).
