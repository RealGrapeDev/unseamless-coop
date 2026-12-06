# 06 - Small defects the build 20 session showed

Date: 2026-12-05. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: as in 01 (H = host, G = the guest's full log, F = the guest's live-forwarded copy on the host,
`run/unseamless-coop/logs/unseamless_coop-forwarded-1796531112-5996-peer-k84fd21a4.log`).

Source: the sweep of both logs (build 20, DLL 6476a3a52cad8aea on both games; no panics, no ERROR lines, no failed
hook or patch). Its points 2 and 7 belong to 01; its point 1 (walls) and 11 (privacy) need nothing. Each item says
whether it is log-only (no switch) or a behaviour change (its own switch).

## 1. The rune log goes blind in the first minutes (log only)

Live: about 1,990 "runes: +0 ... from a rune item" lines on the host at the start and 995 on the guest at the join.
After that no rune line on either game named its cause (a kill, the boss, while spectating); kill sharing showed only
through the separate count lines (+64 on both, H:19264 and G:18769).

Static: `boss_rules::gate_add_runes` adds to `RUNE_LOGS` on every call before it checks whether it will print, and
says nothing when the 2000-line budget is used up.

Change (`boss_rules.rs`, under the existing `net_watch` switch):
- an amount of 0 is not logged and does not count;
- only printed lines count;
- when the budget runs out, one line: `runes: the rune log reached its 2000 lines; later rune gains are not logged`.

Test: a pure `rune_log_step(amount, logged) -> (print, count)` helper: 0 -> (false, unchanged); 5 at 1999 -> (true,
2000) and the cap line; 5 at 2000 -> (false, 2000).

## 2. A talk line played twice on the listener (behaviour, switch `talk_once`)

Live: the same talk was started twice, 17 ms apart on the host (H:18601-18602, "playing the other player's talk
80000100 (line 0) here") and 100 ms apart on the guest (G:18251/18259, talk 80000200). That can double or cut a voice
line.

Not known: why. Two talk scripts may match the same reported (ESD, block), or the listener's state may not see the
instance active on the next frame.

Change (`talk_sync.rs`):
- the "playing the other player's talk" line gains the talk script's address and ESD id, so the cause shows;
- with `talk_once` on, a listener starts the same (base talk id, line) for the same (ESD, block) at most once in
  0.5 s, whichever script reports it; a skipped repeat is logged (at most 50 lines a game).

Test: a pure `listen_due(last: Option<(key, Instant)>, key, now) -> bool`: the same key within 0.5 s -> false; after
0.5 s -> true; another line -> true.

## 3. The forwarded guest log is mostly noise (behaviour of the log forward, switch `forward_priority`)

Live: F has 4,238 records (6-4243, no gaps; the first five, before the link, are lost). The guest held back 10,363
lines under the 8-a-second limit and dropped 1,399, so the host got about 26 % of the guest's session lines. Most of
what came: 1,597 net lines, 912 presence-probe, 499 session-probe; only 27 boss_rules lines. Records carry no time.
Nothing is lost overall: the guest's launcher uploaded its full log.

Change (`forward.rs`, with `forward_priority` on):
- presence-probe, session-probe and the periodic net lines (`net: messages ...`, `net: side channel ...`,
  `net: peer ...`) are not forwarded (they stay in the guest's own log);
- under the rate limit, lines from boss_rules, session_flow, cutscene, follow_host, respawn_target, guest_objacts,
  objact_watch, door_watch and wall_watch go first, and WARN/ERROR lines always;
- each forwarded line starts with the guest's UTC time (`hh:mm:ss.mmm`), inside the message text, so the side
  channel's record format does not change.
- Off: build 20's forwarding.

Test: a pure `forward_rank(level, target, text) -> Rank { Drop, Low, High }` with one case per rule.

## 4. The host's long frames when the guest connected (log only)

Live: a 1,136 ms frame and then a 520 ms frame (H:7061/7063, 04:36:51), exactly when the host read the partner's
build from the lobby and the side channel came up. Probably our own work on the game thread; not proven.

Change (under `net_watch`): around each of our link steps on the game thread (the lobby build read, the side channel
setup, the build warning, the roster update), time the step; any step over 50 ms logs
`net: {step} took {ms} ms on the game thread` (at most 50 lines a game). No behaviour change; a fix follows only
if a step is named.

## 5. Each followed reset leaves 96-126 temp map flags as they are (log only)

Live: every reset the guest copied from the host (10, G:12737 through G:20124) left 96-126 temporary map flags
untouched: `flag_sync::follow_reset` handles only the newest `TEMP_ASK_MAX` (56). Unknown whether any of them is
enemy or object state; if so, the guest's world drifts after each rest.

Change (`flag_sync.rs`, under the existing `reset_temp_flags` switch): the "left as they are" line names the left-over
ids (at most 150 ids a line, the first 5 resets of a session). No behaviour change: whether to clear or ask about
more of them is decided once the ids are read (a later spec).

## 6. Slow-frame notes count cutscene frames (log only)

Live: the "frames of 25 ms or more" note counts every frame of a 30 fps cutscene; that is most of the host's 102
notes. One 5,016 ms host frame (H:2707) came alone in the opening Chapel cutscene, before the guest joined, with no
mod line near it: probably the game; to watch.

Change (`net_watch.rs`): frames while this game's cutscene plays are counted apart (`... of them N during a
cutscene`), and the note is written only for the frames outside cutscenes.

## 7. Misleading log texts (log only)

| where | today | change |
| --- | --- | --- |
| `cutscene_watch::log_skip` | `cutscene: skip requested` at every map exit too (H:13172, H:21213, G:9800) | the line carries the caller rva; when the caller is the game's map exit path, it says `(the game's map exit, not a player)`; the implementer finds that caller read-only from the three lines |
| the warp line in solo_rules | `warp requested (caller rva 0xffff829d0df560d7 ...)` when the mod itself is the caller (G:9784) | a return address outside the game image prints `caller: this mod` |
| runes / grace_watch at quit | `runes: count 128 -> 0` and a grace line read while the game unloads at quit (H:21249-21250) | not logged while this game's player is not active or a quit/title load is under way |
| coop_messages | "Press F9 to join your partner's world." shown twice, 2 s apart (G:597, G:663) | shown once per waiting state (again only after the state changed) |
| net_trace | `messages sent to` this game's own tag even alone | this game's own slot is left out of the per-peer list |
| grace_watch | `nearest grace 71800` (G:10244) next to 8-10 digit ids elsewhere | check read-only which table the id comes from; if it is a row index, not an entity id, say so in the line (`grace row 71800`) |

Reviewed, no change:
- The host's message "{name} lost connection" (H:20732) while the game's member reset said the guest "returned to
  their world" (H:20711): the guest's game really did lose its connection to the host (01: an empty receive pool),
  so the message is right. The log shows the guest's tag because the log line of that message gets the tag by
  design (session_flow's `named_line`).
- The wall probe walks blocks only at a load end, so the Limgrave blocks were never walked; the mode stayed 0, so the
  fix does not depend on it.

## Live switches

Appended at the END of `enum Live`, after 05's switch. `LIVE_FILE_STAMP` -> `"[defaults 2026-12-05j]"`.

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `talk_once` | 121 | on | behaviour | a listener may start the same line again at once, as in build 20 (the new line text stays) |
| `forward_priority` | 122 | on | behaviour | build 20's forwarding: every line in order, no time, the same rate limit |

`LIVE_NAMES`:
- `("talk_once", "a listener starts the same talk line of the same NPC at most once in 0.5 s (talk_sync.rs)")`
- `("forward_priority", "the guest's forwarded log leaves out probe and periodic network lines, sends boss, session, cutscene and door lines first, and carries the guest's time (forward.rs)")`

Items 1, 4, 5, 6 and 7 are log only and add no switch (they sit under `net_watch` or `reset_temp_flags` as named).

## Tests

- The pure helpers named in items 1, 2 and 3.
- `solo_rules::live_default_tests`: both switches at their names, after `melina_watch`, on; the final table has 123
  entries and the stamp `[defaults 2026-12-05j]`.

## One-run proof

- 1: rune lines with causes (a kill, the boss) still appear late in the session; no `+0` lines.
- 2: no `playing the other player's talk` line twice for the same talk and line within 0.5 s; if a repeat was skipped,
  its line names the two scripts.
- 3: F has the guest's time on every line and mostly boss/session/cutscene/door lines.
- 4: the guest's connect either shows no long host frame, or a `took N ms on the game thread` line names the step.
- 5: the left-over ids are listed for the first resets.
- 7: no `skip requested` line without its caller; no negative caller rva.

## PORT item

- Item 106: the rune log budget, the talk repeat, the forward rules, the link-step timings, the left-over temp flags,
  the texts (one line each).

## Not doing / still unknown

- No change to which temp flags a followed reset clears (item 5 first names them).
- No fix for the host's long frames until a step is named.
- Whether the 5 s host frame in the opening cutscene is the game's.

## Implementation notes

Built 2026-12-06 (PORT item 106, switches `talk_once` index 121 and `forward_priority` index 122, stamp
`[defaults 2026-12-05j]`, 123 entries). Gates green (workspace tests, both clippy runs, release build, check-source exit 0
with empty failures, Cargo.lock unchanged). Snapshot before the edits: the scratchpad's `impl/snap6-sweep/`. Nothing
here was run in a game. Where the code's facts differ from the spec, the code won; each such point is marked
**deviation**.

1. Rune log (`boss_rules.rs`): `rune_log_step(amount, logged) -> (print, count)`; the add hook returns at once for 0,
   with `net_watch` off or out of a session (none of those count); the count moves by a compare-exchange, so only
   printed lines count; the 2000th line is followed by `runes: the rune log reached its 2000 lines; later rune gains are
   not logged`. A negative amount still logs. Test `the_rune_log_keeps_its_budget_for_real_gains`.
2. Talk repeat (`talk_sync.rs`): the start line now reads `talk_sync: playing the other player's talk {base} (line {l})
   here (talk script {addr}, ESD {esd} block {block})`. With `talk_once` on, `State.starts` keeps the last start per
   (ESD, block) and `listen_due` refuses the same (ESD, block, base, line) within 0.5 s, whichever script reports it.
   A skipped repeat marks the instance as started (so the talker's later lines still move it on) and logs once per
   start (not once per frame of the 0.5 s), at most 50 lines, naming both scripts. If the instance is still not
   active after 0.5 s, the start is made again (build 20 made it the next frame). Test
   `the_same_line_starts_at_most_once_in_half_a_second`. Changed by review fix 2 below for a second talk script of the
   same NPC (another instance).
3. Forward (`forward.rs`): `forward_rank(level, target, text)` with the rules of the spec. **Deviation (details):** the
   periodic per-peer line is `net: {peer tag} - in ...`, so `net: peer ...` is matched as the prefix `net: peer-`; the
   `net: side channel to ...` lines come from the coop module, which was never forwarded; the per-message trace lines
   `net: +N ms ...` are not periodic and stay (ranked low). "cutscene" covers `cutscene_watch` and the core crate's
   `cutscene` module. The rank is decided when the line is queued; each drain (about ten a second) sends the high lines
   first, then the rest in order, and the `Peer`'s 8-a-second limit takes them in that order. Added: a full queue
   (256) drops its oldest ordinary line before a high one (`evict_at`). The time is the guest's system clock in UTC at
   the moment the line was logged. Off: no rank, no time, the old queue order. Tests `each_forward_rule_ranks_its_line`,
   `a_full_queue_drops_its_oldest_ordinary_line`, `the_guests_time_reads_as_utc`.
4. Long frames at the connect. **Deviation:** the lobby build read, the side channel setup and the build check with its
   notice run on the co-op driver thread (`coop::run_session`, thread `unseamless-coop-lobby`), not on the game thread.
   They are timed there, together with the game lobby exchange and the link status update: `net: {step} took {ms} ms
   on the co-op thread`. On the game thread every module tick of `session_actions::module_ticks` is timed (this covers
   the roster and views in `session_flow`, the build notice in `build_info`, `flag_sync`, `coop_messages`,
   `rebuild_players`, `show_players`): `net: {module} took {ms} ms on the game thread`. Both write through
   `net_watch::step_took` (over 50 ms, under `net_watch`, one shared cap of 50 lines with its cap line). Cost: two clock
   reads per module tick. Test `only_a_step_over_50_ms_is_named`.
5. Left-over temp flags (`flag_sync.rs`, under `reset_temp_flags` as before): the first 5 followed resets of a session
   name the left-over ids (`left_over_text`, at most 150 ids, then `and N more`); later ones write build 20's count line;
   the count starts again at the session's end. Test `a_followed_reset_names_the_temp_flags_it_leaves`.
6. Slow-frame notes (`net_watch.rs`): a frame while this game's cutscene plays (`cutscene_watch::playing_cached`, the
   manager's bit as this frame's tick read it, no read of its own) is counted apart; the note is written only when there
   are slow frames outside cutscenes: `net: this game had N frame(s) of 25 ms or more outside cutscenes in the last 2.0
   s, the longest M ms[; K more during a cutscene]`; the longest is of the frames outside cutscenes. The single
   `frame took` line (250 ms or more) is unchanged. Test `slow_frames_of_a_cutscene_are_counted_apart`.
   **Deviation (wording, found in review):** the spec's `... of them N during a cutscene` reads as if the cutscene
   frames were part of the count; the note counts only the frames outside cutscenes, so the cutscene frames are named as
   `; K more during a cutscene`. Search the log for `more during a cutscene`.
7. Texts:
   - Skip (`cutscene_watch.rs`): static, read-only: the skip `0x140A9E5D0` has two direct callers, `0x1408BDB80`
     (returns to `0x1408BDCE7`) and InGameStep's update `0x140AFBEB0` (returns to `0x140AFCE38`), the map exit
     (build 20's three lines each came right after `map exit state 7 ... (now 8)`). The line carries the caller rva and
     for `0xAFCE38` says `the game's map exit, not a player`. Test `a_skip_from_the_map_exit_says_so`.
   - Warp (`solo_rules.rs`): `warp_caller_text`: inside the game image the rva, inside this mod's own image (found once
     with GetModuleHandleExW) `caller: this mod`, elsewhere (review fix 1 below) `caller: this mod (...)`. The rva
     handed to travel is unchanged. Test `the_warp_line_names_its_caller`.
   - Runes and grace_watch at a quit (`runes.rs`, `grace_watch.rs`): **deviation (wider):** no line while this game's
     player is out of the world (`out_of_world`: not active, its own load runs, or its map exit state is not 0, which
     covers a quit to the title). The last values are kept, so a real change made meanwhile is logged once afterwards
     with its before and after. Test `nothing_is_logged_while_the_player_is_out_of_the_world`.
   - The join prompt shown twice: **deviation (where):** the sentence comes from `features/auto_session.rs`, which said
     it once per load (`world_load::seq`): once before the first load's end and once after it. It is now said once per
     stay at home (the guest's view Home) and again only after the view left Home (`join_prompt_due`). A reload at home
     no longer repeats it. Test `the_join_prompt_is_said_once_per_stay_at_home`.
   - net_trace: this game's own Steam id (`steam::self_steam_id`) is left out of the per-peer summary (listed as before
     while it is not known yet). Test `this_games_own_slot_is_left_out_of_the_summary`.
   - grace_watch: the id is BonfireWarpParam's `eventflag_id` (the grace's event flag, 71800 there), neither a row
     index nor an entity id; the line says `nearest grace (flag 71800, 41 m) ...`.

### Review fixes (2026-12-06)

Four review findings (spec lens 3, regression lens 1; two of them the same talk defect), each checked in the code
first. Three real (two fixed in code, one fixed in these notes), none rejected. Built and gated; NOT run in a game.
Snapshot of the files before these fixes: the scratchpad's `review6/before/`.

1. **The mod's own warp did not read `caller: this mod` (real).** Static, read-only: the go-home wrapper `0x140596450`
   is `sub rsp, 0x28` then a call of the warp core `0x1405F8E70` at +4. ilhook moves the wrapper's first instructions
   into its trampoline and turns that call into a 6-byte `call [rip+x]`, so with the go-home hook installed the warp
   core's return address lies 10 bytes into the trampoline: in neither the game's nor this mod's image (build 20's
   G:9784: about `0x294ff0660d7`). The old text printed `caller 0x..., outside the game image` there. Fix:
   `gate_go_home` keeps its trampoline address (`GO_HOME_TRAMPOLINE`, set before each call of it, an address only
   compared); `warp_caller_text(ret, game, own, go_home)`: inside the game image the rva as before; inside this mod's
   image `caller: this mod`; within `TRAMPOLINE_SPAN` (0x40) of the trampoline `caller: this mod (the go-home wrapper's
   call, run from this mod's go-home hook)`; any other address outside the game image `caller: this mod ({addr},
   outside the game image)`, as the spec says. No new hook or call. Test `the_warp_line_names_its_caller` gains the
   G:9784 case (10 bytes into the trampoline), the same address with the trampoline not known yet, and one past the
   span.
2. **A second talk script of the same NPC still started the talk, 0.5 s late (real; the spec and regression findings
   are this one defect).** One `Listened` entry serves every script of a (ESD, block), and `State.starts` kept only a
   time, so a second script's instance (never active) passed `listen_due` once 0.5 s had gone by and started the line
   again while the first instance spoke. Fix: `LastStart` keeps the instance it was started on (`ti`, an address only
   compared) and `live_at`, the last time that instance's own update saw it playing the started talk (`note_live`,
   pure: same instance, active, the same base talk id; values of that update, no read of another instance). `listen_due
   (last, key, ti, now)`: on the started instance, build 21's rule (the same line not within 0.5 s of the start; then
   again if still not active); on another instance, the same talk (any line) is not started while the first instance
   plays it, that is within 0.5 s of the start or of its last update seen playing, with no time limit while it keeps
   playing; it may start once the first has stopped (or its script stopped updating) for 0.5 s. The skip line is
   unchanged (once per start, at most 50, both scripts). The 64-entry trim keeps entries seen playing in the last 2 s.
   Tests `the_same_line_starts_at_most_once_in_half_a_second` (now per instance) and
   `a_second_script_of_the_same_npc_does_not_start_the_talk_again` (the reviewers' two-script case: 17 ms, 600 ms and
   3 s on while the first plays, the next line, another talk and NPC, the start allowed 0.5 s after it stopped).
   Which case build 20's two repeats were (one instance or two scripts) is still for test 7: the skip line names both
   scripts.
3. **The slow-frame note's wording differs from the spec's (real, docs).** Recorded above as a deviation (item 6): the
   code's wording is kept because the count is of frames outside cutscenes only.

Left open (live): every item of this spec needs test 7 (the one-run proof above); in particular whether the warp line
reads the trampoline case on a dead guest's reload and whether any skip line appears with two different scripts.
