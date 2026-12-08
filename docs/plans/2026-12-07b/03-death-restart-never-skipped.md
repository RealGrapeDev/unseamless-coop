# 03 - A death restart's go-home always runs, whatever the HP; the Chapel jump moves both players on

Date: 2026-12-07. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: H run 1 (`run/unseamless-coop/logs/unseamless_coop-1796622491-1124.log`, lines about 6187-7000) and G1. Times
on the host clock (H); the guest reads about 13.5 s ahead (shared clock 1796622737243 = H 05:52:17.243 = G
05:52:30.768).

Source: the host-fall judge (high confidence; re-checked log, code and, read-only, the executable with peek.cjs), and
the Scion-win judge's fix B and owner decision 2 (the move on together after a win). The sweep's finding 4
(gate_start's label and cap) is folded in, since it edits the same function.

Owner: "I then tried to jump off the map to progress, and it kept me in the death falling screen until i pressed
return to desktop, bringing me to the stranded graveyard."

## Goal

- A death restart is never skipped by the mod, on the host or the guest, whatever the HP reads: a death ends as in the
  original game (or, for a guest in a session, in build 20's stay-in-session reload).
- The host's death restart in the Chapel after a Scion win (or any HP-floor death in a scripted-loss map) is the
  story's move: the host loads at the Stranded Graveyard in about 5 s, a living guest follows, a held dead guest is
  released there.
- A guest that jumps first after a Scion win moves on by itself (owner decision 6); the host is told and follows when
  it jumps.
- Nothing else changes: a living player's boss-clear go-home (0x598bdd) is still skipped; a death in the open world is
  as today.

## What is true today

What happened (live, H run 1)
- 05:52:17.24: `own hp -48` (49 -> 1; the diag line reads hp 1/396 at 05:52:32). The Chapel holds the world owner at
  1 HP (PORT item 111; death_debuffs already treats that floor as no death). The game still ran the host's real death:
  anim 4100/4101, flags 10010030 and 9910, GameMan +0xB60 = 18002020 (the Stranded Graveyard's grace).
- `boss_rules::gate_start` logged "the death sequence started while this player is alive (another player's death)"
  5 times, using its whole 5-line cap on one event: it reads HP > 0 as alive.
- 05:52:18 onward the host stood frozen at (-3.57, -15.50, -4.81) (presence probe).
- 05:52:19.96: respawn_target sent the host's place with alive=true (hard-coded).
- 05:52:22.578: `solo_rules: skipped a go-home (#1, caller rva 0x5a8cdd) — alive and in a co-op session`; 05:52:22.594
  +0xB5E 0 -> 1. Nothing retried it.
- 05:52:25.6 the guest's link dropped (spec 02's empty pool); 05:52:40 F10 (lobby None). Neither changed anything.
- 05:52:43.38: the owner's menu quit (save arg 0x0, map exit, a RequestWait call, no warp line) loaded the respawn the
  kick had set up, into block 0x12000000: the owner's "return to desktop ... stranded graveyard". 05:52:58: the real
  quit to the title.
- While stuck the host sent 0x0e events 4006/4200 about 120/s (the death watcher kept firing; correlation only).
- The guest (G1): its own event script set 10010030 and +0xB60 = 18002020 at the host's fall (G 05:52:30.79), it died
  at 0 HP (G 05:52:33.25) and boss_rules held it ("waits for the story's move").

Why (code + static)
- `solo_rules::gate_go_home` skips when `ARMED && in_session() && player_alive() == Some(true)` (and not a
  pseudo-multiplayer trip); `player_alive()` is `hp > 0`. A skip returns 1 (success).
- Static (peek, read-only): `0x1405A8CD8` is the call of the go-home wrapper `0x140596450` inside the host's death
  kick `0x1405A89A0` (return address `0x1405A8CDD`), right after its call of the return target `0x140595BF0` at
  `0x1405A8CD0`; `0x1405A93C8` calls the wrapper inside the phantom death go-home `0x1405A9330` (return `0x1405A93CD`);
  `0x140598BD8` calls it inside the boss-clear return handler `0x140598B70` (return `0x140598BDD`: the guest's skip
  that is right).
- The death kick runs once; a skip is permanent. In-session host deaths at HP 0 have passed this gate and warped live
  (warp lines with lobby 3 / protocol 6 on 12-05, 12-06, 12-07 00:11-00:34), so letting this call through is a path
  already run.
- `dead_guest_stays` keys on `player_alive() == Some(false)`: a guest's HP-floor death would take the session-leaving
  go-home.
- `gate_warp_core` passes `player_alive() == Some(true)` to `travel::on_warp_requested`: an HP-1 death warp would go
  out as a living host's "A" trip and take the guests along.

Ruled out (judge): the death hold (a world owner in a scripted-loss map is never held), death_debuffs loss_pending
(counting only), respawn_target / reload_at_host, follow_host and revive_players (guest side), a stale partner.

## Decisions

From the judges, kept
1. The root fix is in `gate_go_home`: a death restart is never skipped, by two signals (a charted caller, or this
   player's own death sequence seen since the last load).
2. `dead_guest_stays` uses the same signal.
3. A death warp is not a living trip, except the host's death restart in a scripted-loss map, which is sent as the
   story's move (the owner's 12-03 rule).
4. respawn_target sends alive=false while this player's own death restart is pending.
5. A watchdog line, and the death-mark bit as a probe; `remote_alive` and the guest hold's meaning are not changed.

Added by this plan
1. **`dead_guest_stays` keeps today's HP 0 test as well** (`death_restart || dead`), so a death the two signals miss
   still behaves as build 22.
2. **The guest's own Scion-win jump** (owner decision 6): a guest death in a scripted-loss map AFTER that map's boss
   was beaten (the boss flag 10010800 on) and with this game's own 10010030 / +0xB60 move set is not held; its death
   restart runs (stay-in-session reload at its new respawn point in the host's world) and it is sent as a guest move
   ("G|"), on which the host shows a message. The Scion's normal scripted loss (boss not beaten) is held as today.
   2026-12-08 (docs/plans/2026-12-08/01, PORT item 143): it moves on by itself; the death driver moves it if the
   game's chain stops (build 24's G1: kept in the load after a boss clear, its chain stopped on the stop byte).
3. **gate_start's own-death line counts events, not calls** (sweep finding 4): one line per death sequence (calls
   within 2 s are one), cap 5 events.

## Research before code (read-only, results go in PORT item 122)

- The two charted death sites: confirm on the exe that the bytes before `0x1405A8CDD` and `0x1405A93CD` read `E8`
  with a target of `0x140596450`, and that each lies inside `0x1405A89A0` / `0x1405A9330` (function bounds from the
  exception table); record them as `DEATH_SITE_*` constants for the install check.
- The death mark (ChrIns +0x58 -> +0xC8 -> +0x24 bit 0, the bit the death watcher poll `0x1403F4740` tests and
  revive_players reads as its fade bit): whether it is ever set on a living player (probe only).
- That the Chapel's 10010030 sequence on the guest sets +0xB60 before its death (the guest's log says yes; one more
  read of the flag's event to name the event id for the line).
- Output only in the session scratchpad.

## Changes

### `crates/unseamless-core/src/death_restart.rs` (new; `pub mod death_restart;` in lib.rs)

Pure decisions.

```rust
pub fn is_death_site(ret_rva: usize, sites_ok: bool) -> bool   // 0x5A8CDD or 0x5A93CD, and the install check passed
pub fn death_restart(ret_rva: usize, sites_ok: bool, own_death_seen: bool) -> bool
pub fn go_home_skip(armed: bool, in_session: bool, alive: bool, pseudo_trip: bool, death_restart: bool) -> bool
    // armed && in_session && alive && !pseudo_trip && !death_restart
pub fn warp_is_living_trip(alive: bool, death_warp: bool) -> bool   // alive && !death_warp
pub enum DeathMove { None, HostStory, GuestStory }
pub fn death_move(host: bool, scripted_loss_map: bool, boss_beaten: bool, own_story_set: bool) -> DeathMove
pub fn guest_held(scripted_loss_map: bool, boss_beaten: bool, own_story_set: bool, client: bool) -> bool
```

### `crates/unseamless-coop/src/solo_rules.rs`

- `install`: the two death sites checked (`code_reads` of the `E8` and its rel32 target, the function bounds from
  research); a mismatch sets `DEATH_SITES_OK = false` with one warn line (signal (a) off, (b) still works).
- `gate_go_home`:
  - reads the caller's rva first (today it is read only for the skip line);
  - `death_restart = death_restart(rva, DEATH_SITES_OK, boss_rules::own_death_restart())`, with `death_restart_runs`
    on (off: false, build 22);
  - `dead_guest_stays()` is called with `death_restart` (below);
  - the skip uses `go_home_skip(..)`;
  - when not skipped and `death_restart`: `DEATH_WARP` (an `AtomicBool`, the game thread) is set around the `ori`
    call and cleared after it; when this is the host and `death_move(..) == HostStory`, `follow_host::story_move_due()`
    is called before `ori` (owner rule 12-03; `death_move_follows`);
  - every decision is logged (the line below), with the death-mark bit and the reason; spec 02's reason text ("boss
    clear") is used for the 0x598bdd skip.
- `dead_guest_stays(death_restart: bool)`: the dead-player test becomes `death_restart || player_alive() ==
  Some(false)`; the rest unchanged.
- `gate_warp_core`: `travel::on_warp_requested(warp_is_living_trip(player_alive() == Some(true),
  DEATH_WARP.load(..)), caller)`.
- Append `DeathRestartRuns` (149), `DeathMoveFollows` (150) to `enum Live`; `LIVE_NAMES`:
  - `("death_restart_runs", "a death restart's go-home always runs, whatever the HP (the Chapel holds the world owner at 1 HP); a death warp is not a living trip; respawn_target says dead while it is pending (solo_rules.rs, boss_rules.rs, respawn_target.rs)")`
  - `("death_move_follows", "the host's death restart in a scripted-loss map is the story's move: a living guest follows, a held guest is released there; a guest's own jump after a Scion win moves it on and the host is told (follow_host.rs, boss_rules.rs)")`
  `LIVE_ON` two `true`; `LIVE_FILE_STAMP` -> `"[defaults 2026-12-07c]"`; `live_death_restart_runs()`,
  `live_death_move_follows()`.

### `crates/unseamless-coop/src/boss_rules.rs`

- `static OWN_DEATH_RESTART: AtomicU32` (the world-load number it was set in, 0 = none); `pub(crate) fn
  own_death_restart() -> bool` (set and the load number is still the current `world_load::seq()`).
- `gate_start`: a first step BEFORE `death_hold_on()` and the other early returns (so signal (b) works with the hold
  off): when this player is dead (HP <= 0), or HP > 0 and `!other_player_dead()` (the judge's rule: the call is this
  player's own death at an HP floor), set `OWN_DEATH_RESTART`. The line prints this game's own animation id and the
  death mark beside it (probe only; neither is required). The "another player's death" branch: when no other player is dead, the line says "this
  player's own death at an HP floor (HP n) — left to the game" instead; one line per sequence (calls within 2 s are
  one), 5 sequences a session.
- The held-guest rule (`death_move_follows`): before the hold starts, `guest_held(..)` with `scripted_loss_here()`,
  the boss flag 10010800 (via flag_sync's flag read), and this game's own +0xB60 = the map's post-loss grace
  (18002020 for the Chapel) set since the last load: false -> not held ("moves on by itself"), the game's death
  restart runs (spec's `gate_go_home` path), and `follow_host::story_move_due()` marks it a guest move.
- The death-mark probe in gate_start's lines.
- The watchdog (log only, with `death_restart_runs` on or off): this player's death sequence started, 10 s passed, no
  load, no hold active -> `death restart stuck` (once per death) with lobby, HP, the last go-home decision and caller.

### `crates/unseamless-coop/src/follow_host.rs`

- `pub fn story_move_due()`: remembers the current load number and the role ("H" on the host, "G" on a guest).
- `tick`: when a story move is due and a later load has finished with this player active, report `KIND_MOVED` with
  `role|spot` (the live place, `alive: true`, grace from +0xB60), once; the mark is dropped after 60 s without a load.
- `on_moved` (receiver): unchanged for "H" (a living guest warps there with `travel::warp_to_place`, a held guest's
  hold follows quietly, build 21). For "G" on the host: `coop_messages::show("{name} has moved on to {place}")` once
  per move (owner decision 6; the host follows by its own jump).

### `crates/unseamless-coop/src/respawn_target.rs`

- The spot sent while `boss_rules::own_death_restart()` is set has `alive: false` (today `alive: true` whenever a
  place is known), so a held dead guest waits for the host's new place and does build 21's quiet release there.

### `crates/unseamless-coop/src/travel.rs`

- No code change: `on_warp_requested(false, ..)` already sends nothing for a dead player's warp. Its doc gains one line
  (a death warp is never a living trip).

### `scripts/port/check-source.cjs`

- The two death-site return checks (`E8` -> `0x140596450` before `0x1405A8CDD` and `0x1405A93CD`).

### `docs/PORT-2.7.2.0.md`

- Item 122: the sites, the HP floor, the signals, the story move, the guest's own move, the watchdog.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `death_restart_runs` | 149 | on | behaviour | build 22's gate (HP > 0 skips); the decision, watchdog and death-mark lines are still written |
| `death_move_follows` | 150 | on | behaviour | the host's Chapel death warp is not sent (a living guest stays; a held guest waits as build 22), and a guest's Scion-win jump is held until the host moves |

Stamp: `[defaults 2026-12-07c]`.

## Log lines

- `solo_rules: a death restart's go-home runs (HP {hp}, caller rva {r:#x}, signal {site|own death}, death mark {b})`
- `solo_rules: skipped a go-home (#{n}, caller rva {r:#x}) — alive and in a co-op session ({reason}; death mark {b})` (today's line, with a reason)
- `solo_rules: a go-home runs (caller rva {r:#x}) — {dead|not in a session|pseudo-multiplayer trip|not armed}` (first 20)
- `boss_rules: this player's own death at an HP floor (HP {hp}, map {m:#x}, death mark {b}) — left to the game; its restart will run`
- `boss_rules: a guest's death after the boss here was beaten, with its own story move set (grace {g}) — not held: it moves on by itself`
- `follow_host: this player's death restart was the story's move: block {a:#x} -> {b:#x} ({x:.1}, {y:.1}, {z:.1}) — {the others follow | the host is told}`
- `log::warn!`: `boss_rules: death restart stuck — {s} s since this player's death began, no load and no hold (lobby {l}, HP {hp}, last go-home {decision} at caller rva {r:#x})`
- `log::warn!`: `solo_rules: the death sites read {bytes} at {rva:#x}, expected a call of the go-home wrapper — only the own-death signal is used`
- Caps: the decision lines 20 a session each kind; the own-death line 5 sequences; the watchdog once per death.

## Failure paths (what the player sees)

- Both signals miss a death restart at HP > 0 (a new site, the gate_start hook not reached): build 22's hang, but the
  watchdog line names lobby, HP and the caller, and spec 03's test row catches it.
- A false signal lets a living player's go-home through: (a) is two exact return addresses, (b) needs this player's
  own death flags within the same load; a living player's boss-clear go-home (0x598bdd) is neither, and a test pins
  it.
- The story move arrives but the guest cannot warp (loading, in a cutscene): follow_host's existing wait and retry.
- A guest that moves on by itself while the host has not jumped: the two are in different maps of the host's world (as
  after any separate travel); the host's message says where.

## Tests

`unseamless_core::death_restart::tests`
- `the_test_8_host_runs` (rva 0x5A8CDD, alive, in a session -> no skip).
- `the_phantom_death_site_runs` (0x5A93CD).
- `a_boss_clear_go_home_of_a_living_guest_is_still_skipped` (0x598BDD, alive, no own death).
- `the_own_death_signal_runs_without_a_charted_site` (any rva, own death seen).
- `a_dead_player_and_the_solo_case_run_as_today`.
- `sites_off_after_a_failed_check_leave_only_the_own_death_signal`.
- `a_death_warp_is_not_a_living_trip`.
- `death_move_table` (host/guest x scripted-loss map x boss beaten x own story set).
- `the_normal_scripted_loss_still_holds_the_guest`, `a_guest_jump_after_a_win_is_not_held`.

`boss_rules::tests`: `one_own_death_line_per_sequence` (5 calls within 2 s -> one line), `the_mark_clears_at_the_next_load`.

`solo_rules::live_default_tests`: 149-150 on, stamp `[defaults 2026-12-07c]`, the table's end pinned at 150 (moved
on by spec 04).

## One-run proof

SEAMLESS-TEST-9 (a fresh prologue world, after spec 02's boss rows or in a second session):
1. The Scion's normal scripted loss first (the guest dies, the host is held at 1 HP): unchanged (story cutscene, the
   guest back about 5 s after).
2. Host alone (guest at home or not joined): jump off the Chapel. Expected: `this player's own death at an HP floor
   (HP 1 ...)`, `a death restart's go-home runs (HP 1, caller rva 0x5a8cdd, ...)`, a warp line, a load into
   0x12000000 within about 5 s.
3. With a living guest: the same, then `this player's death restart was the story's move ... the others follow` on the
   host and the guest's warp to the Stranded Graveyard.
4. With a dead held guest: the guest's hold released there (build 21's quiet release).
5. One plain death each way in the open world: vanilla YOU DIED / the session's death flow; no new line but `a go-home
   runs ... dead`.
6. After any boss kill: the guest's `skipped a go-home (caller rva 0x598bdd) ... boss clear` still there (unless spec
   02 skipped the handler first).
7. If a Scion win happens: the guest jumps first: `not held: it moves on by itself` on the guest, the host's message,
   then the host's jump.

Disproven by: a `death restart stuck` line, or a warp of the host at HP 1 sent as "A" outside the Chapel.

## PORT item

- Item 122 (above).

## Not doing / still unknown

Not doing
- No change to `remote_alive` or the guest hold's meaning (investigator 2's item 3); the host's prompt load now ends
  the mutual wait.
- No change to death_debuffs (it keys on HP <= 0 and already treats the Chapel floor as no death).

Still unknown
- Which menu entry the owner chose at H 05:52:42-43, and the static path by which a quit while dying loads the pending
  respawn (consistent with the logs; does not change the fix).
- Whether the death mark is ever set on a living player (probe).
- Whether HP floors exist outside m10_01 (the fix does not depend on it).
- The race where another player is already dead when this player's HP-floor death starts: `other_player_dead()` is
  then true and signal (b) is not set; signal (a) (the charted sites) still lets the restart through. The gate_start
  line's animation id and death mark show whether a stricter own-death test is needed.
- Whether the guest's own 10010030 sequence also runs at the Scion's normal loss (if it does, the boss-beaten term
  keeps the normal loss held; the test row 1 checks it).

## Implementation notes

Built 2026-12-07 in a parallel copy (par23b), NOT run in game. PORT item 122. Where the code or the logs disagreed with
this spec, they won; each deviation below says why.

Research (read-only, peek.cjs; listings only in the session scratchpad)
- The three sites as charted: `E8` calls of `0x140596450` returning to `0x1405A8CDD` (inside `0x1405A89A0`..`0x1405A8D9A`,
  right after the call of `0x140595BF0`), `0x1405A93CD` (inside `0x1405A9330`..`0x1405A93F0`) and `0x140598BDD` (inside
  `0x140598B70`..`0x140598BEA`). Constants: `unseamless_core::death_restart::{DEATH_SITE_RVAS, DEATH_SITE_FN_RVAS,
  GO_HOME_WRAPPER_RVA, BOSS_CLEAR_RET_RVA}`; check-source.cjs's new "charted call sites" section reads them (all three
  `matches` on 2.7.2.0).
- The guest's Chapel sequence (G1): its own event 10010030 set the flag at G 05:52:30.786 and `+0xB60` 10012020 ->
  18002020 at 30.801; its HP reached 0 at 33.25. The respawn point is set before the death.
- The death mark on a living player: not answered statically (probe lines carry it).

Deviations
1. **Switch indexes and stamp.** This copy appends `death_restart_runs` (145) and `death_move_follows` (146) after
   `melina_share_guest_first` with `LIVE_FILE_STAMP = "[defaults 2026-12-07a]"`, as the parallel-copy rule asks; the
   merge assigns the README's 149/150 and letter `c`. The switch test pins them by adjacency
   (`death_restart_switches_sit_after_melina_share_guest_first`, which now holds the table-end and stamp pins).
2. **Signal (b) needs the HP floor.** The spec's rule "HP <= 0, or HP > 0 and no other player dead" would have marked
   test 8's GUEST: its game called the death sequence's first step 5 times at the host's fall (G 05:52:30.80) with the
   guest at full HP and the host's copy still alive at 1 HP (`other_player_dead()` false). A build 22 host log (12-07
   00:34:59) shows the same right after its own load, before the others' copies were active. A false mark on a living
   guest would let its HostDead or leave go-homes through (it would leave the session). `own_death_start(hp,
   other_dead)` is now HP <= 0, or HP <= `HP_FLOOR` (1, the Chapel's floor) with no other player dead.
3. **Signal (b) never covers the boss-clear handler's call** (`0x598BDD`): a living player's boss-clear go-home is
   skipped whatever the mark says (pinned by `a_boss_clear_go_home_of_a_living_guest_is_still_skipped`).
4. **Signal (b) expires.** It holds in the load it was set in AND within 30 s of the last own-death call
   (`OWN_DEATH_FRESH`; test 8's kick came 5.3 s after the sequence began). The spec cleared it only at the next load,
   but a world owner in a scripted-loss map is never held, and the normal scripted loss has no load: a stray mark would
   have made respawn_target send "dead" for the rest of the map.
5. **The host's story move needs its own story move set** (`+0xB60` became the map's post-loss grace in this load,
   `story_set`), not only the scripted-loss map: a death in the Chapel's revisit (Four Belfries) is a plain death.
   `SCRIPTED_LOSS_STORY` (boss_rules) holds the map, the boss flag 10010800 and the grace 18002020; "since the last
   load" is the respawn point read on the first frame of each load (`story_base`).
6. **The guest's own move reloads at its own grace.** The guest's death step sets home slot 0's flag (an unrecorded
   slot after an instant join) and `reload_at_host` points the reload at the host (still in the Chapel). For "its death
   restart runs (stay-in-session reload at its new respawn point)", respawn_target's `before_death_reload` writes the
   grace branch with this game's own `+0xB60` first when `boss_rules::own_story_move()` holds (whatever `reload_at_host`
   says). The late hold (`gate_step`, with `death_hold` off) never holds it either.
7. **The host's message.** `KIND_MOVED` carries no name, and build 22's `decode` refuses extra fields (a mixed-build host
   would log "unreadable move"), so the payload stays "G|place": the name is the one revive_players last read for that
   Steam id (`revive_players::name_of_player`, else "Your partner"), the place the grace's own name
   (`travel::grace_place`, a helper over `grace_name`, else "the next area"). It is shown only when the place is the
   scripted loss's story destination (block 0x12000000 with grace 18002020) and once per guest and load, so a guest's
   cutscene move elsewhere shows nothing. The log line names no player (`show_logged_as`). travel.rs gains that helper
   and the doc line.
8. **Install check.** Besides the `E8` and its rel32 target, the two functions' first 15 bytes are checked
   (`DEATH_KICK_PROLOGUE`, `PHANTOM_GO_HOME_PROLOGUE`, both `matches` in check-source).
9. **The watchdog** restarts its 10 s while the death is held or no player is active (a load in progress) and ends when
   HP is back above the floor; it names the last go-home decision kept by solo_rules (`last_go_home`).
10. **gate_start's "another player's death" line** also prints this player's HP and death mark, one line per sequence.
11. **The story move's report** gives up after 60 s without a load, 60 s after the load without a place, or out of a
    session (`story_step`).

Gates (this copy): see the run's report; `cargo test --offline --workspace`, both clippy runs, the release build,
check-source.cjs (exit 0, no failures), `git diff --stat -- Cargo.lock` empty.

### Review and finish (2026-12-07, same copy; still NOT run in game)

Part A (the implementer's open items): none can be done without a game run. The SEAMLESS-TEST-9 rows, the death mark on
a living player and whether a guest's own jump runs its own 10010030 sequence stay for the next run; the final switch
indexes (149/150) and stamp letter stay for the merge.

Part B (review findings; the same defect found by more than one lens is listed once)
1. **Fixed (critical): the install check turned signal (a) off on every real run.** `boss_rules::install` (called from
   `solo_rules::install`) hooks `0x1405A9330`'s entry as its "death step (guest)" before `check_death_sites` read that
   entry, so the entry check always failed; one shared flag then switched off the host's death kick site `0x5A8CDD` as
   well, and the warn line printed the call bytes, which were fine. Test 8's own logs show the order ("death step
   (guest) hooked" before "go-home hook installed"). With (a) off, row 4 (the guest dead and held, so
   `other_player_dead()` and signal (b) is never set at the host's HP floor) was test 8's hang again. Now
   `check_death_sites` runs right after the image base is known, before every `install_retn` and module install in
   `solo_rules::install`; each site has its own flag (`DEATH_SITES_OK: [AtomicBool; 2]`, `is_death_site(rva, [bool;
   2])`); the warn line names what failed (`site_check_failure`: "call" keeps the spec's line with "there" added; an
   entry failure says the call reads right and the function's entry does not). Static (read-only, xref over the exe,
   listings in the session scratchpad): `0x1405A89A0` is reached only from the host's death step `0x1405A8590` (a call
   and a callback it takes the address of), `0x1405A9330` only from the guest death path, so the two return addresses
   are death restarts only. Tests: `one_failed_site_leaves_the_other` (core), `the_death_sites_are_checked_before_any_hook`
   (solo_rules, by the source order in `install`).
2. **Fixed (important): a guest killed by its own event at the HOST's jump counted as the guest's own move.** G1: the
   host's fall made the guest's event set 10010030 and `+0xB60` = 18002020 at G 05:52:30.80 and kill the guest at
   33.25 (HP 0, 2.45 s later). All three facts of `guest_held` held, so the guest would not have been held (YOU DIED,
   its own reload, "G|", and the host's "moved on" message after the host moved first). Now the guest's own move also
   needs its story move first seen (`STORY_SEEN`, per load, every frame in a scripted-loss map, before `early_frame`)
   within `STORY_LEAD` (1 s) of its own death's start, either side (`story_came_with_own_death`): G1 is held as build 22
   and the host's "H|" releases it quietly. A story move seen just AFTER the hold began (its own jump with the respawn
   point set a frame after 0 HP) releases the hold into the death restart within that second (`guest_story_after_hold`
   in `early_frame`; "this guest's own story move ..."). Second layer: the host does not show "moved on" for a guest's
   move that arrives in the load of its own story move or the next (`follow_host::host_moved_first`). Tests:
   `the_host_fall_kill_of_a_guest_is_held` (core, the G1 order), `no_moved_on_message_after_the_hosts_own_story_move`
   (follow_host).
3. **Fixed (minor): the death-restart line was written only where build 22 would have skipped.** Alone (no lobby) row 2
   would have read "a go-home runs ... not in a session". Now every death restart at HP > 0 (the floor) writes `a death
   restart's go-home runs (HP, caller rva, signal, death mark)`, in a session or not; a dead player's restart and every
   other run keep `a go-home runs — {reason}` (row 5 still reads `... dead`).
4. **Fixed (minor): the HP floor marked any living player at 1 HP.** A guest (or a player outside a scripted-loss map)
   at exactly 1 HP while another player's death starts would have been marked for up to 30 s (its HostDead or leave
   go-home let through, its place sent as dead). `own_death_start(hp, other_dead, floor_here)` counts the floor only
   for the world owner (lobby Host or no session) in a `SCRIPTED_LOSS_BLOCKS` map; anywhere else only HP <= 0. Signal
   (a) covers the host's kick wherever else a floor might exist. Test `a_living_player_at_one_hp_elsewhere_is_not_marked`.

Rejected: none (every finding was real).

Left open (needs a live run or the owner)
- Whether a guest's own jump after a Scion win runs its own 10010030 sequence at all, and in which order against its 0
  HP. If it never sets `+0xB60`, the guest stays held (build 22) until the host jumps and its "H|" releases it: owner
  decision 6 then needs another signal (asked of the next run: the guest's `held ... moved` lines and grace_watch's
  `b60` line).
- `STORY_LEAD` (1 s) rests on two samples (the host's own fall: HP, then flag and respawn point within 50 ms; G1's
  event kill 2.45 s after its story move).
- Everything in "Still unknown" above.

### Merge (2026-12-07, static, NOT run in game)

Merged after specs 01 and 02, before spec 04. Final indices `death_restart_runs` 149, `death_move_follows` 150 (as the
batch plan said); stamp letter `c` (the file carries `[defaults 2026-12-07d]`, 152 entries). The switch test is renamed
`death_restart_switches_sit_after_boss_clear_watch` (adjacency to spec 02's `boss_clear_watch`, index 149 pinned); the
table's end and the stamp are pinned by spec 04's `hook_timing_sits_after_death_move_follows`. The references above to
`death_restart_switches_sit_after_melina_share_guest_first` mean the renamed test. `check_death_sites` still runs in
`install` before every hook, spec 02's `boss_clear::install` included (`the_death_sites_are_checked_before_any_hook`
passes); check-source on the merged tree matches both death sites and `BOSS_CLEAR_RET_RVA`. PORT item 122 has a "Merged"
line.

### Cross review (2026-12-07, static, NOT run in game)

- **Fixed (minor): a bare HP-floor mark sent the host's place as dead.** In the Scion's normal loss the host, held at 1
  HP, can be marked by the first step's calls for the GUEST's death before the guest's copy reads dead (test 8 showed
  that order on the guest's game for the host's fall). respawn_target then sent the host's place as dead for up to 30 s
  (deviation 4's expiry), follow_host dropped the host's cutscene move ("the traveller is down") and `spot_in_block`
  stayed false, so the held guest kept spectating instead of coming back about 5 s after (row 1). Now the place says
  dead only when `unseamless_core::death_restart::place_says_dead`: the switch on, the mark pending AND a death
  restart's go-home already ran in this load (`solo_rules::death_restart_ran_this_load`, set where the go-home decision
  runs a restart). The host's own jump is unchanged in effect (its story move is reported after the load, alive).
  follow_host's `traveller_down` doc says so. Test `a_bare_floor_mark_does_not_send_the_place_as_dead` (core).
- Left as is (log only, or not seen): the same stray mark can still write a `death restart stuck` line on the host in
  the normal loss (it prints the HP and `last go-home none`, which tells it apart), and would let a living host's
  go-home through within 30 s (build 22 and older host logs of normal losses show no go-home call there; row 1 checks
  for a `death restart's go-home runs` line). PORT item 122 ("Cross review").
