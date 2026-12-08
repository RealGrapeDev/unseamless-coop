# 02 - A boss clear keeps the session: no "helper goes home" steps, no starved copy, no lost link

Date: 2026-12-07. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: H run 1 (`run/unseamless-coop/logs/unseamless_coop-1796622491-1124.log`) and G1
(`dist/session-logs/2026-12-07-05-53-15_Partner_<id>/logs/`). Times on the host clock (H) unless marked G; the guest
reads about 13.5 s ahead (the boss flag 10010800 at H 05:51:40.10 / G 05:51:53.51; flag 1103 at H 05:51:45.13 / G
05:51:58.55). K = the kill, H 05:51:40.1.

Source: the Scion-win judge (two investigators, one judge who re-read both logs, the code and, read-only, the
executable with his own caller scan). The host's stuck fall afterwards is spec 03; this spec only refers to it.

Owner: "We beat the Grafted Scion just to see how the game would react. The guest got the items for beating the
grafted scion, but they could not press get the items off the screen, pressing the button had no action. The host
experienced the guest going invisible with the nameplate still above their head. Shortly after, it said the guest has
lost connection."

## Goal

- After ANY boss kill in a session (not keyed to the Scion), both players keep the session: the guest stays visible
  and moving on the host, both get every reward, the guest closes every pop-up, and the link stays up.
- No single message type that one game stops reading can ever close a link again.
- Testers switch nothing.

## What is true today

What happened (live)
- The guest is a white phantom (chr type 1), so its game ran the original game's phantom boss-clear chain: single
  0x0e (Lua event) broadcasts at K+0.5, K+7 and K+11 (the host read each, in its windows ending H 05:51:40.97, 48.98
  and 53.00); the phantom-only reward at K+5 (G 05:51:58.53: flag_sync's ghost_bypass #2, flag 710650 through
  AddInventoryEquip; the host got none); at K+15 the return handler: GameMan +0xB28 = 1 (it read 1 until the session
  ended), then its go-home, which solo_rules skipped (caller rva 0x598bdd), and a leave that stay_connected suppressed
  in the same frame.
- The host ran its own branch: two 0x0e at K, then at K+15 (H 05:51:55.14, the guest's same instant) a leave that
  stay_connected suppressed (caller rva 0x9f9f58). Static: the leave helper `0x1409F9F10` has two callers, the go-home
  routine `0x1405F8E70` and a jump from `0x1405F2740`, which the Lua thunk `0x140594120` reaches; the host has no
  go-home line, so its leave came from Lua (the original game's "boss cleared, end the session").
- Right after the guest's third 0x0e (H 05:51:51.2) the host stopped reading that member's per-character sync: 0x01
  went x120 per 2 s -> x9 (window ending 53.00) -> 0 in every window to the close; 0x18 -> 0. Every member-level type
  kept being read (0x02, 0x04, 0x0e, 0x16, 0x26, 0x34, our 0x55); packets in stayed near 60/s; the guest kept sending
  0x01 at x120 per 2 s.
- Each unread message keeps a receive buffer. From G 05:52:05.1 to 05:52:39.4 the guest sent about 1980 x 0x01 and
  83 x 0x18, about 2060: the pool's 2048 chunks of 152 B. At H 05:52:25.65 net_watch logged "the network library
  closed a connection ... for an empty receive pool (2048 chunks of 152 B; lobby Host)": the owner's "lost connection".
  (SWEEP.md's "a consequence of the stuck fall, about 250 msgs/s" is wrong: the reads stopped 26 s before the fall,
  and while stuck the host still read 0x02 and 0x0e.)
- The census kept the guest's copy at 4/4, mask 0x496, Remote until the despawn at H 05:52:25.87: not unloaded, not
  the death fade revive_players handles (no revive line for it). The host's own nameplates are off ("native
  nameplates disabled"), so the name shown was the game's.
- Rewards: host lot 10030 (flag 510030) from its event script at H 05:51:40.13, +3200 runes; guest its own event
  script's lot 10030 through ghost_bypass #1 (G 05:51:53.54), +3200 runes (G 05:51:56.72), plus 710650. items_both
  on each game: "this character already has it".
- The item screen: the guest stood still from G 05:51:56.7 to G 05:52:05.1 and walked again from G 05:52:05.5, within
  half a second of its third broadcast; no menu line was written in that window (objact_watch writes only while the
  finder is held). Earlier ghost-bypass pop-ups (Melina's lot 2000 on 12-03, 12-05, 12-06, 12-07) closed fine.
- No older session log has a boss clear ("defeated a great enemy" or the 0x598bdd skip): this was the first; every
  boss kill with a guest would do the same. It is the second link loss through one unread type (the first: build 20's
  cutscene end wait, plan 2026-12-05b/01).

Why (inferred from live + static, medium on the trigger)
- In a mod session both games still run the original "boss cleared: the phantoms go home, the host ends the session".
  The mod blocks only its last two steps (the guest's go-home, the leave on both). The middle steps still run: the
  phantom's departure broadcasts, the host hiding that copy and no longer reading its character sync, and the
  phantom-only state on the guest (PartyMemberInfo +0x1A1 set by the reward handler, static, investigator 2;
  GameMan +0xB28 = 1 and a full-recovery request from the return handler). In the original game the phantom's go-home
  load clears all of it; here nothing does.

## Decisions

From the judge's design, kept
- Research first (R1-R5); a research answer that breaks the design stops the spec and is reported.
- Fix A on both games, every boss. Rewards are never blocked: the reward handler runs (owner decision 5: the guest
  keeps the helper reward).
- The guard (fix C) is general: any member's per-character type, not 0x01 alone.
- The discard (C2) only if R5 clears it (owner decision 8); else the warning and the re-arm only, and the PORT item
  says so.
- stay_connected keeps suppressing the K+15 leaves; fix A does not depend on it alone. solo_rules' 0x598bdd skip stays
  as a fallback (it becomes unreachable once the return handler is gated).
- The move on together after a Scion win is spec 03 (its fixes 1-4 and owner decision 6).

Added by this plan
1. **The host drops departure events at the read, not at the handler**: `net_trace::gate_read` already wraps the
   per-member read `0x140CB7820`; a 0x0e message whose family and id are on R2's departure list, from a session
   member, in a session, is reported to its caller as "nothing read" (length 0) after the game's read consumed it, so
   the buffer is freed and no handler sees it. This also covers older guest builds. If R2 shows the handler does not
   read 0x0e through `0x140CB7820`, the drop moves to that handler's entry and the PORT item says so.
2. **Every go-home decision line belongs to spec 03** (which rewrites `gate_go_home`); this spec only adds the
   reason text "boss clear" to the stay_connected leave line and the return-handler line.

## Research before code (read-only, results go in PORT item 121)

- **R1.** The phantom boss-clear Lua chain: what starts it (and whether the host's two K+0 0x0e start it on the
  guest); its handlers: the reward `0x140598910`, the return `0x140598B70`, the departure sender `0x140592E90` ->
  `0x140595510`; their timers (K+0.5, +5, +7, +11, +15); each 0x0e it sends (family u32, event id u32); each field it
  sets (PIM +0x1A1, GameMan +0xB28, GameDataMan +0x8C, the respawn target); what the Lua side expects the return
  handler to return when it does nothing.
- **R2.** On the receiving game, the handler of each R1 id: which one hides a remote phantom's copy (ChrIns +0x1C5
  bit 3, the in-area fade list, alphas) and which stops its per-character reads (0x01/0x18). The type-1 reader of the
  per-member read is not among the charted callers: find it through the remote PlayerIns update, or name it from the
  probe's caller rvas (fix D).
- **R3.** The host's own boss-clear branch between K+0 and K+15 besides the Lua leave (`0x140594120` ->
  `0x1405F2740` -> `0x1409F9F10`): whether it also marks phantoms as leaving.
- **R4.** The item-get dialog: which menu it is, its confirm path, and whether anything from R1 (a "returning" input
  hold, PIM +0x1A1, B28) locks its input.
- **R5.** Whether calling `0x140CB7820` for one member and type, on the game thread, outside the handler's poll,
  consumes exactly one message, frees its chunk and has no side effect.
- Byte-check material for every new hook (prologues) and send site (return addresses preceded by `E8` to the expected
  target inside the expected function). Output only in the session scratchpad.

## Changes

### `crates/unseamless-core/src/boss_clear.rs` (new; `pub mod boss_clear;` in lib.rs)

Pure decisions.

```rust
pub enum Lobby { None, Host, Client }
pub enum Handler { Reward, Return, DepartureSend }
pub enum Gate { Run, Skip }
pub fn chain_gate(armed: bool, lobby: Lobby, remote_world: bool, h: Handler) -> Gate
pub fn departure_drop(armed: bool, in_session: bool, from_member: bool, family: u32, id: u32, ids: &[(u32, u32)]) -> bool

pub struct TypeWatch { pub last_read: Option<Instant>, pub warned: bool, pub rearmed: bool }
pub enum Guard { Nothing, Warn, Rearm, Discard }
pub fn unread_step(w: &TypeWatch, now: Instant, packets_in: bool, protocol: u32, this_loading: bool,
                   cutscene: bool, pool_use: Option<f32>, discard_ok: bool) -> Guard
```

- `chain_gate`: `Skip` for `Return` and `DepartureSend` only when armed, lobby Client and a remote world; `Reward`
  always `Run`; anything else `Run`.
- `departure_drop`: true only when armed, in a session, the sender is a session member and `(family, id)` is on R2's
  list.
- `unread_step`: `Nothing` unless packets arrive, protocol 6, this game not loading and no cutscene. Unread 3 s ->
  `Warn` (once per episode); with `warned` -> `Rearm` (once per episode); with `discard_ok` and pool use >= 25 % and
  unread 5 s -> `Discard`. A read resets the episode.

### `crates/unseamless-coop/src/boss_clear.rs` (new)

- `install(base)`: entry hooks on the return handler `0x140598B70` and the departure sender (R1 names the function or
  the send sites), byte-checked; the reward handler is not hooked for behaviour (log only with `boss_clear_watch`).
  With `boss_clear_stays` off: the hooks only log `would skip`.
- Guest, `chain_gate(..) == Skip`, `boss_clear_stays` on: the hook returns what R1 says the handler returns when it
  has nothing to do, without calling the original: no B28, no full recovery, no respawn-target change, no go-home, no
  leave. The departure sender is skipped the same way (only its chain's call sites, by return address).
- If R1/R4 show that PIM +0x1A1 (the reward's done-mark) gates a menu or the sync, it is put back after the reward
  handler returns (a post-call step on the reward handler; logged).
- Host: `pub fn drop_read(member: usize, kind: u32, buf: usize, len: u32) -> bool`, called by `net_trace::gate_read`
  for kind 0x0e: reads family and id from the handler's buffer (16 B), asks `departure_drop`; true -> the caller
  returns 0 and the line below is written.
- If R3 shows a host-side "phantom leaving" mark, it is gated the same way (a hook named in the PORT item).
- Probe (`boss_clear_watch`), for 30 s after any boss flag (the 10010800-style flags flag_sync already sees), every 1 s:
  - host: each remote copy's ChrIns +0x1C5 bit 3, the alphas +0x238/+0x240/+0x248, its in-area fade-list entry, and
    the last-read age of 0x01 and 0x18 from that member (from net_trace), with the reader's caller rva;
  - guest: PIM +0x1A1 / +0x1A2, GameMan +0xB28, GameDataMan +0x8C, the item-get dialog's state (R4) and whether a
    confirm press was seen (input.rs) and reached the dialog.
- Every read checked and budgeted; everything under `catch_unwind`.

### `crates/unseamless-coop/src/net_trace.rs`

- `gate_read`: per member and type, the time of the last read that returned a message and the caller rva of that read
  (`READ_AGE`, a small map keyed by Steam id and type; `pub fn read_age(steam_id, kind) -> Option<(Duration, usize)>`).
- kind 0x0e: the 0x0e line (in and out, `on_message` for sends too): family and id, the first 20 per id per session,
  then a per-window count per id. Written with `boss_clear_watch` or `net_watch` on.
- kind 0x0e and `boss_clear::drop_read(..)` true: return 0.
- With R5 clear: `pub fn discard_one(member, kind) -> bool` on the game thread (calls the original read with a scratch
  buffer of the type's size; logs every discard).

### `crates/unseamless-coop/src/net_watch.rs`

- The unread guard (`unread_guard`): on the game thread every 500 ms, per session member and per-character type
  (0x01, 0x18 and any type that member sent this session at >= 1/s), `unread_step` with `packets_in` from the per-peer
  link line's packets-in rate (> 10/s), the protocol, `join_speed::in_load()`, `cutscene_watch::playing()` and the pool
  use read for the cutscene line today. `Warn` -> the warn line; `Rearm` -> `show_players::rearm(chr)` for that
  member's copy (one per episode); `Discard` -> `net_trace::discard_one` until the type's backlog reads empty or 64
  per pass.
- `recv_pool_watch`: the pool-use line every 2 s while any member type is unread (today only during cutscenes).

### `crates/unseamless-coop/src/show_players.rs`

- `pub fn rearm(chr: usize)`: `forget(chr)` and the draw-flag step at once (the path build 22's revive uses; the
  in-area fade-list rule unchanged).

### `crates/unseamless-coop/src/stay_connected.rs`

- The suppressed-leave line gains the caller's rva and a reason: "boss clear (Lua)" when the caller is the Lua path
  of R1/R3, else "other".

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `BossClearStays` (146), `UnreadGuard` (147), `BossClearWatch` (148) to `enum Live`; `LIVE_NAMES`:
  - `("boss_clear_stays", "after a boss kill in a session the guest's helper-going-home steps do not run (its reward stays) and the host drops a member's departure events, so nobody is hidden or starved (boss_clear.rs)")`
  - `("unread_guard", "a member's per-character messages unread for 3 s while its packets arrive: a warning, one re-arm of its copy, and (if the research cleared it) the oldest unread ones read away before the receive pool runs dry (net_watch.rs)")`
  - `("boss_clear_watch", "log only: every 0x0e event in and out, and for 30 s after a boss flag the copies' draw state, read ages, the guest's helper-state fields and its item dialog (boss_clear.rs)")`
  `LIVE_ON` gains three `true`; `LIVE_FILE_STAMP` -> `"[defaults 2026-12-07b]"`; `pub fn live_boss_clear_stays()`,
  `live_unread_guard()`, `live_boss_clear_watch()`.

### `scripts/port/check-source.cjs`

- The new prologues and return-site checks (`BOSS_RETURN_PROLOGUE`, the departure sender's, the send sites).

### `docs/PORT-2.7.2.0.md`

- Item 121: R1-R5, the departure ids, the read stop's handler, the dialog, the discard verdict.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `boss_clear_stays` | 146 | on | behaviour | build 22: the chain runs, only the go-home and the leaves are blocked; `would skip` / `would drop` lines still written |
| `unread_guard` | 147 | on | behaviour | no re-arm, no discard; the warning line is still written |
| `boss_clear_watch` | 148 | on | probe | no boss-clear sampling; the 0x0e lines only with `net_watch` |

Stamp: `[defaults 2026-12-07b]`.

## Log lines

- `boss_clear: the guest's helper-going-home step skipped ({handler}, caller rva {r:#x}) — in a session` (or `would skip (boss_clear_stays off)`)
- `boss_clear: the reward handler ran (lot {lot}, flag {f}); PIM+0x1A1 {a} -> {b}{; put back}`
- `boss_clear: dropped a departure event from {name} (family {f:#x} id {id}) — in a session` (or `would drop`)
- `net_trace: 0x0e {in|out} {name}: family {f:#x} id {id}` (first 20 per id) / `net_trace: 0x0e per id over 2 s: {id} x{n}, ...`
- `boss_clear: {s} s after the boss flag — {name}'s copy: draw bit {d}, alphas {a} {b} {c}, fade entry {yes|no}, 0x01 read {age} ago (reader rva {r:#x}), 0x18 read {age} ago` (host)
- `boss_clear: {s} s after the boss flag — PIM+0x1A1 {a} +0x1A2 {b}, B28 {c}, GDM+0x8C {d}, item dialog {state}, confirm seen {yes|no} reached {yes|no}` (guest)
- `log::warn!`: `net_watch: {name}'s {type} messages unread for {s:.1} s while its packets arrive ({p}/s); pool {u:.0} % used; its copy: status {st} target {t} update {u} draw bit {d} fade entry {f}`
- `net_watch: re-armed {name}'s copy {chr:#x} (unread {type})` / `net_watch: read away {n} old {type} messages from {name} (pool {u:.0} % used)`
- `stay-connected: suppressed leave (site A) caller rva {r:#x} — boss clear (Lua)`
- Caps: 0x0e lines as above; the 1 s samples only inside the 30 s window, at most 3 windows a session; warn lines once
  per episode, 20 a session.

## Failure paths (what the player sees)

- R1 shows the return handler cannot be skipped safely (the Lua side waits for it): the spec stops there and is
  reported; the guard (fix C) still ships, so the link does not die; the guest may stay hidden on the host until the
  next load (the warn line names it).
- The host still hides the copy or stops reading (an id R2 missed): the 0x0e lines and the reader rvas name it; the
  guard re-arms once and the warning says so; the link survives if the discard is cleared, else it may still close
  after about 34 s (the warning comes 30 s before).
- The item pop-up still will not close: the guest's sample lines say whether the press reached the dialog and which
  field held; the next plan acts on it.

## Tests

`unseamless_core::boss_clear::tests`
- `only_a_session_guest_skips_the_return_and_the_departure` (lobby None, Host, Client x remote world x armed).
- `the_reward_always_runs`.
- `a_departure_is_dropped_only_from_a_member_in_a_session`, `other_0x0e_ids_pass`.
- `unread_watch_warns_at_3_s_then_rearms_once`, `no_guard_during_a_load_a_cutscene_or_with_no_packets`,
  `discard_only_when_cleared_and_the_pool_is_a_quarter_used`, `a_read_resets_the_episode`.

`net_trace::tests`: `a_dropped_departure_reads_as_nothing`, `read_ages_are_kept_per_member_and_type`.

`solo_rules::live_default_tests`: the three switches at 146-148, on; stamp `[defaults 2026-12-07b]`; the table's end
pinned at 148 (moved on by spec 03).

## One-run proof

SEAMLESS-TEST-9, any boss both players reach (Margit is fine; a Scion win is rare):
1. Both get the reward; the guest closes every pop-up.
2. The guest stays visible and moving on the host through K+20 s and after; the host's 1 s samples show 0x01 read ages
   under 0.1 s.
3. On the guest: `helper-going-home step skipped` at about K+15, and at about K+11 its departure's network copy held
   back ("its own game's copy ran"); on the host: no `dropped a departure` needed (one per departure only if the guest's
   send path differed or an older guest build were used).
4. No `empty receive pool` line, no warn line from the guard.
5. If it happens: a Scion win, then the jump (spec 03): both reach the Stranded Graveyard.

Disproven by: the host's 0x01 read age growing after a departure id with `boss_clear_stays` on (R2 missed the
trigger), or a guard warning during play with no boss.

## PORT item

- Item 121 (above).

## Not doing / still unknown

Not doing
- No change to flag_sync's ghost_bypass or items_both: the reward handler keeps its award.
- No change to revive_players' death-fade rule (the fade bit was not set here).
- No change to the host's Lua leave suppression (stay_connected already does it).

Still unknown
- Which event id (or a host-side timer) made the host hide the copy and stop reading its 0x01 and 0x18; the guest's
  third 0x0e fits the timing (R2, the 0x0e lines).
- Which function on the host gates the per-character read; the type-1 reader of `0x140CB7820` is not charted (R2).
- The hide itself: draw bit, fade list or alpha (the host samples).
- Why the guest's pop-up did not take the press: which pop-up (the event lot's or the helper reward's), whether PIM
  +0x1A1, B28 or a "returning" input hold blocks it, or whether it closed by itself at about K+11 (R4, the guest
  samples).
- Whether calling the per-member read outside the handler's poll is safe (R5).
- Whether the guest's own story restart (its 10010030 copy at HP > 0) would have moved it on by itself (spec 03).

## Implementation notes

Implemented 2026-12-07 in the parallel copy (built, NOT run in game; PORT item 121). Where the code's facts differed
from this spec, the spec's intent was kept and the difference is listed here.

1. **Departure list: one id.** R2 found the hide in `BlockClear_LeaveAction2`, the function event 0xFD3 runs on the
   receiving game. `DEPARTURE_IDS = [(0x36, 0xFD3)]`. 0xFDF (`BlockClear2_2`'s event) is watched in the 0x0e lines
   but not dropped: nothing on the host followed it live.
2. **The departure sender is gated at `BlockClear_LeaveAction1`'s entry (`0x140598E70`), not by return addresses
   inside `0x140592E90`.** The function is a thunk that tail-jumps to the sender, so the sender's return address is the
   Lua dispatcher's and does not name this chain. (Review, note 18: only its network copy is held back; its own game's
   copy runs.)
3. **The return handler's skip still does its own last write.** It clears bits 0-1 of the event context's +0x88
   (`and [ctx+0x88], ~3`, which every path of the function ends with) and returns 0. The dispatcher ignores the return
   value.
4. **The reward handler is not hooked.** Its first bytes hold a relative call, so a hook cannot move them. Its
   done-mark (PIM+0x1A1) is sampled every frame of the probe window, and its change is logged as "the reward handler
   ran". No reader of PIM+0x1A1 was found, so it is never put back. Without the hook the line has no `(lot {lot}, flag
   {f})`: the lot is in flag_sync's `item lot ... awarded by an event script` / ghost-bypass lines of the same second,
   and the boss flag in its `flag: ... [Boss]` line just before the window opens.
5. **`drop_read(peer, family, id)`, not `drop_read(member, kind, buf, len)`.** net_trace reads the 16-byte head itself
   (`lua_event_at`, kind 0x0e only, within the handler's buffer) and asks boss_clear with the sender's Steam id. A
   pure `answered_len` turns the answer into length 0.
6. **R5 is not cleared, so no discard is built.** `net_trace::discard_one` does not exist. net_watch passes
   `discard_ok = false` (the constant `DISCARD_CLEARED`). `Guard::Discard` stays in the core and is tested, but it is
   never returned live. The guard warns and re-arms only.
7. **Watched types.** (Review, note 23.) Only `GUARDED_KINDS = [0x01]`, once read steadily: 3 closed 2 s windows in a
   row at 20 a second or more with no gap of 1 s (`STEADY_WINDOWS`, `STEADY_GAP`). A read that closes an unsteady
   window ends the watch. The spec's 0x18 and "any type sent at >= 1/s" would have warned in normal play: 0x18, 0x02,
   0x0e, 0x24, 0x26, 0x31 and 0x46 come in bursts, and a sender can stop any of them, which this game cannot tell from a
   read stop. 0x18's read age is still in the host's samples.
8. **Pool use is an estimate.** No free-count reader of the pool was found. The estimate is the type's read rate
   before the stop, times the unread time, over 2048 chunks. The warning and the pool line say "estimated".
9. **The guard needs `net_watch` (default on).** "Packets arrive" uses net_watch's per-player window: a rate above 10
   a second in a window that began after the type's last read (review, note 24), and the last packet under 1 s old.
   Those counts are kept only with `net_watch` on. With it off the guard does nothing.
10. **The re-arm sets the draw flag only** (`show_players::rearm(steam_id)`, by Steam id). It forgets the copy and
    sets ChrIns+0x1C5 bit 3 when the copy is hidden and not mid in-area warp. The spawn invincibility of a new
    creation is left alone. It cannot undo the one hide R2 charted (`BlockClear_LeaveAction2`'s fade: alpha +0x240 to
    0, the draw bit left on); review, note 22.
11. **Log lines name players by peer tag, not by name.** The warning shows the member's packets-in rate (`({p}/s)`,
    review), the copy's set-entry status and update type, its draw bit and its fade entry. There is no "target"
    field: none was found to read.
12. **The stay_connected line** stays at its debug level. It gains the caller's rva, the leave helper's own caller
    (read at `[rsp+0x30]` when the caller is the helper's return) and the reason from `leave_reason`: "boss clear
    (Lua)" (a Lua caller within 30 s of a boss defeat), "Lua", "go-home" or "other".
13. **The probe window opens on `boss_rules::BOSS_DEFEATS` changing.** That counter is fed by the boss flags
    flag_sync already sees. Windows count per session: the count is reset when this game is out of a session. A change
    within `SAME_KILL` (5 s) of the open window's start is the same kill (review, note 19).
14. **Switch indices in this copy.** `boss_clear_stays` 145, `unread_guard` 146, `boss_clear_watch` 147, 148
    entries, stamp `[defaults 2026-12-07a]`. The merge maps them to 146-148 and stamp letter b. The new switch test
    `boss_clear_switches_sit_after_melina_share_guest_first` pins the table's end. The older melina test no longer
    pins it.
15. **check-source.cjs is unchanged.** It finds `*_PROLOGUE` / `*_OFFSET` pairs by name, and both new prologues
    match. The two hooks forward registers only, so they are not `ARITY_TARGETS`. Their rows are in hook.rs
    RETN_ARITY: 4 forwarded, 3 passed.
16. **The 0x0e send line** comes from the existing per-member send hook (`lua_event_at` on the sent data), not from
    `on_message`.

### Review of the implementation (2026-12-07, built, NOT run in game)

Nine review findings were checked against the code, the logs and (read-only) the executable. All nine were real. Seven
are fixed with unit tests. Two are partly answered and partly left open: the reward line's lot and flag (note 21) and
undoing a departure fade (note 22).

17. **The confirm press is read without the overlay** (finding: the pad snapshot is only filled by input.rs's XInput
    hook, which only the overlay installed; both PCs run `overlay = false`). On a guest's first probe window,
    `boss_clear::start_pad_capture` installs input.rs's existing XInput import-table capture once, on its own short
    thread, through the new `input::install_xinput_once`. The overlay's install goes through the same function, so the
    import slot is never swapped twice (a second swap would call itself). Without the overlay, nothing sets
    `BLOCKED`, so the capture never blanks the pad. Every frame of a guest's window ORs the pad buttons and reads
    the keyboard and mouse confirms (E, Enter, Space, left button) with `GetAsyncKeyState` while this game is in front.
    The sample line says `confirm seen {yes|no} (pad buttons {b:#06x} | pad unknown (no input hook), keys {yes|no})`.
    Test `a_confirm_is_seen_from_the_pad_or_a_key`. Still not charted (R4): whether the game itself reads the pad
    through XInput on that PC (Steam Input) and which keyboard keys confirm its item dialog.
18. **The guest's departure keeps its own game's copy** (finding, safety: skipping the whole thunk also removed the
    guest's local event at K+11, the one event that lines up with the guest walking again in build 22). The sender
    `0x140595510` (static) queues the event on its own game first (the context's +0x30), then sends it as 0x0e only
    when the context's byte +0x73 is set. On a session guest the hook clears that byte for this one call and puts it
    back afterwards. The guest's game runs its copy exactly as in build 22, and the other games get nothing. The send
    path is byte-checked at install with four landmarks: `BOSS_LEAVE_JUMP`, `BOSS_SEND_CALL`, `BOSS_SEND_CONTEXT` and
    `BOSS_SEND_NET_FLAG` (check-source matches all four). If they differ, the departure runs whole and the other games
    drop it at the read. Test `the_hooked_functions_are_the_chains_return_and_departure` (jump and call targets).
19. **One kill opens one window** (finding: BOSS_DEFEATS counts this game's own boss flag and then the partner's
    message for the same kill; live 58 ms and 228 ms apart). A change within `SAME_KILL` (5 s) of the open window's
    start keeps that window. Test `the_partners_count_of_the_same_kill_keeps_the_window`.
20. **Session scope of the read notes and the 0x0e lines** (findings: READS and EventLines lived for the game run).
    `net_trace::event_window` starts both over when this game enters or leaves a session. The guard also keeps when
    it first saw each member and ignores any read note older than that, so a leave and rejoin within one session
    starts clean. Past 256 ids, a new id has no lines of its own but is still counted each window. Tests
    `a_session_change_is_told_apart`, `an_older_sessions_read_is_not_watched`, `lua_event_lines_are_capped_per_id_then_counted`.
21. **Log lines** (finding): the warning now prints the member's packets-in rate (`({p:.0}/s)`; test
    `the_guard_warns_then_rearms_a_watched_type_once`). The reward line's `(lot, flag)` stays left out (note 4): there
    is no hook on the reward handler, and recording flag_sync's last award would mean changing flag_sync for a log
    line.
22. **The re-arm and the departure fade** (finding: the re-arm acted only on the draw bit, and the charted hide leaves
    the draw bit on). `show_players::rearm` now reports `Faded` when the draw bit is on and the tint alpha +0x240 is 0.
    It does not undo the fade: only `LeaveAction2`'s writes are charted. What `[ChrIns+0x58]+0xE8` bit 5, +0x1C7 bit 7
    and its +0x308 slot kind mean is not charted, so writing them back is not designed. Every build-23 game drops 0xFD3
    at the read, and a build-23 guest no longer sends it, so the hide needs an id R2 missed or a build-22 peer. The
    re-arm also keeps show_players' rules: nothing is done with `show_players` off (`ShowPlayersOff`) or before that
    player's "finished loading" word (`NotInWorld`). Test `a_rearm_keeps_show_players_rules_and_names_a_fade`.
    Open: undoing a departure fade needs a live sample of the fields (the host's probe lines print all of them).
23. **The guard watches only a steady per-frame sync** (finding, regression: watching by one burst window would warn
    and re-arm after every 0x02 cycle, death spam or 0x31 burst). See note 7. Re-arms are also capped at
    `REARMS_PER_MEMBER` (3) a member a session. Later episodes write `not re-armed again`. Tests
    `only_the_steady_per_frame_sync_is_watched`, `a_read_window_is_steady_only_without_a_hole`,
    `a_burst_then_silence_is_never_watched`, `a_trickle_ends_the_watch`, `re_arms_are_capped_per_member`.
24. **The member's own load rests the guard** (finding, regression: a member's load stops this game's 0x01 reads while
    a pre-load packet window still looks fresh). Packets count as arriving only when all of these hold:
    - the member's load word (net_watch's `PARTNER_LOADS`) is not running;
    - its last "finished loading" word (`show_players::last_loaded`) is over `LOAD_SETTLE` (10 s) old;
    - net_watch's window began after the type's last read (`IN_RATES` now keeps the window's start).

    This game's own load or cutscene also rests the guard until 10 s after it ends, so the first reads after a load
    are not counted as a stop. Test `a_loading_member_is_not_guarded`.

### Merge (2026-12-07, static, NOT run in game)

Merged after spec 01, before specs 03 and 04. Final indices `boss_clear_stays` 146, `unread_guard` 147,
`boss_clear_watch` 148; stamp letter `b` (the file carries `[defaults 2026-12-07d]`, 152 entries). The switch test is
renamed `boss_clear_switches_sit_after_rejoin_watch` (adjacency to spec 01's `rejoin_watch`, index 146 pinned); the
table's end and the stamp are pinned by spec 04's `hook_timing_sits_after_death_move_follows`. The references above to
`boss_clear_switches_sit_after_melina_share_guest_first` mean the renamed test. net_trace `gate_read`: spec 04's hook
timer is placed right after the original call, before this spec's read book and 0x0e drop. No message kind or id was
claimed twice (no new kinds in the batch). PORT item 121 has a "Merged" line.

Note (2026-12-08, docs/plans/2026-12-08/01, PORT item 143): keeping a phantom after a boss clear leaves the death
chain's stop byte set (BlockClear2's phantom branch writes it; in vanilla the trip home's reload rebuilds it), so the
guest's next death in that load stopped after its 4042 send (build 24, the Scion's forced death). Spec 01 clears the
byte at a guest's own death start and finishes any stalled death with its driver.
