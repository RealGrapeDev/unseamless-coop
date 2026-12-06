# 01 - The guest's cutscene always ends: no reset inside a scene, a bounded end wait, no endless black

Date: 2026-12-05. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live** (a session log), **static** (read in the code
or, read-only, in the game executable) or **inferred**.
Logs: build 20 host `run/unseamless-coop/logs/unseamless_coop-1796531112-5996.log` (H), the guest's full log
`dist/session-logs/2026-12-06-04-48-30_Partner_<id>/logs/unseamless_coop-1796531741-7432.log` (G).
The guest's clock reads about 5.6-5.8 s ahead of the host's; times below are each PC's own clock.

Sources: the P6 judge (two investigators, one judge; the judge re-read the logs and, read-only with dumpbin, the
executable), the sweep's point 2 and point 7, and a read-only check of the hook sites for this spec with
`scripts/port/peek.cjs` (2026-12-05).

## Goal

- No world reset runs on either game while its cutscene plays, a load runs or a map exit runs. A reset that comes
  in then runs once the scene has been over for 1 s.
- A guest's cutscene end wait that holds only on the end-of-scene time and lighting change (which the host owns) is
  closed shortly after the host's scene ended, well before the guest's receive pool for the host can run out.
- Whatever holds an end wait, a game that has left the session, or whose trip home has started, never stays black:
  its scene is closed after a few seconds and the trip home finishes.
- The black-screen rescue also works out of a session.
- Every input of the end wait, the receive pool of the host's connection and the trip home's states are logged, so
  the next hang names its cause.

## What is true today

What happened in build 20 (live)
- Host: rested at Gatefront (H:20346), world reset "the host rested" at 33.85 (H:20356), Melina's scene played on
  the host (play with method 16, then 0x68 for event 950 / cutscene 60420005, H:20433-20438). The host's manager
  went 0x621 -> 0x1 -> 0x0 in 18 ms at its end (H:20616-20617).
- Guest: pulled in through the direct-play path (play request with edx=0, G 04:45:39.94, G:20104). States 0x1,
  0x491, 0x495, 0x8f, 0x8b, then **"solo_rules: world reset — following the host's world reset" at G 41.65
  (G:20121), 1.7 s into the scene**, then 0xa3, 0x2a3 (the host's skip followed), 0x621, 0x1 and **0x401 at G
  52.93 (G:20282), the last state change until Alt+F4**.
- From then on the guest's game read almost none of the host's game messages (only 0x39/0x52/0x53/0x5f/0x66, then
  0x1a/0x2e/0x5f/0x6f, then 0x6f; G:20306, 20322, 20334), while the host was back at full rate (about 650 messages
  per 2 s, H:20701) and 57-59 packets/s reached the guest.
- G 04:45:58.185: the host's packets reached the "admit a new peer" path (G:20335), the game's session check left
  with code 0x81040006 (joiner true, caller rva 0x23ff6f1, G:20337) and the member list dropped the host with
  reason 0x8000000800000000 (G:20341). The host saw a fresh transport connect, a member reset, the teardown and
  "lost connection" (H:20708-20732). Steam's P2P link was active with no error; the side channel stayed up.
- The guest's trip home started 37 s later; its map exit went 0 -> 5 -> 7 (G:20531-20532) and stayed at 7 until
  the Alt+F4 at 04:48:28. Frames kept coming at about 60 fps (no freeze). The mod logged nothing about the wait.
- Earlier guest end waits in the same run were normal: 0.63 s after a host-skipped boss cutscene (G:9574-9638),
  5.5 s after the Scion loss cutscene (G:8649-8743; the host's took 3.7 s). A blunt 3-5 s timeout on every end
  wait would have fired during a legitimate one.

The end wait (static, 2.7.2.0)
- The cutscene manager is `[[0x143D75AE8]+8]`; +0x14C bit 0 = playing. Its end step `0x140AAC220` calls the
  world-ready check `0x140622A10` on FieldArea (`[0x143D70268]`); while that returns false it sets bit 0x400 on
  +0x14C and returns (state 0x401). `0x140622A10` has exactly one caller, the call at `0x140AAC34A` (return
  address `0x140AAC34F`).
- `0x140622A10` returns false unless, in this order: there is a main player; FieldArea+0x118 is 0; the area chain
  passes (it runs only when the player has a hit object; it is `0x140622100`, single caller at `0x140622B8B`,
  return address `0x140622B90`; it checks, among others, WorldChrMan's ready byte +0x1E530, CSWorldGeomMan and the
  lighting); and the end-of-scene changes queued at FieldArea +0x180..+0x18C (clock and lighting) were issued on
  an earlier frame and report done. On success it clears the block (+0x180 word 0xFFFF, +0x184 float 0, +0x188
  dword 0, +0x18C byte 0) and returns true.
- The clock part: the clock set `0x140644750` does nothing on a session guest (`[0x143D81560]+0xC == 6`); the
  done check `0x1406442A0` can only say "not done" when a change is already in progress (WorldAreaTime +0x45) with
  the graphics byte `[[[0x143D82150]+0x10]+0x720]+0x30` at 0, or a valid target time is set at +0x28..+0x30. The
  guest's diagnostic read engine target -1:-1. So a refused set alone cannot hold the wait.
- The lighting part: both games logged the same 15 s lighting change at 0x621 (H:20604 and the guest's), and the
  host passed the end wait in about one frame. The blend is not the guest-only blocker.
- The world reset `0x1405F48C0` sets WorldChrMan's rebuild request (+0x1E524 = 1); the rebuild machine
  `0x14050F220` steps it 1 -> 2 -> 3 -> 0 over frames and polls CSWorldGeomMan: the same managers the area chain
  reads.

Which input stayed false on the guest is NOT known (no line reads them). Ranked (judge):
1. the area chain after the mid-scene world reset (rebuild state, ready byte, geometry);
2. a clock change put in progress by the host's time message (0x53) that never finished (the guest's clock sat at
   22:30 from 04:46:19 on);
3. FieldArea+0x118;
4. the lighting controller's queue.

The disconnect (static)
- The reason 0x8000000800000000 has exactly one producer in .text, at `0x142043190`, inside the receive deposit
  `0x142042DF0`. The deposit closes the connection with it when the connection has no pool or the fixed free-list
  chunk allocator `0x1420436A0` returns nothing, i.e. the pool for that connection is empty. Unread messages keep
  their chunks, so a game that stops reading one peer's messages runs that peer's pool dry. Here: about 4.5 s of
  the host's full-rate traffic (G 53.65 to 58.19). The pool's size is unknown.
- Then the session check `0x1423FF640` saw the host member at connection state 0 and left (0x81040006, caller
  `0x1423FF6F1`). PORT item 26 credited run 33's leave to a per-connection deadline; that needs a re-check
  against this reason (research below).

Why the black never ended (static + live)
- The map exit moves from state 7 to 8 only when `0x140A9E560` reports the cutscene manager idle: nothing queued
  at +0xB8 and +0x14C bit 0 clear. The scene stayed at 0x401, so the map exit stayed at 7.
- `cutscene_watch`'s fade rescue needs "in a session" and "no cutscene playing", so it could never fire.

The code today (static)
- `solo_rules::world_resets` (around line 2872): the Client branch runs "following the host's world reset" as soon
  as the host's reset counter changes; the Host branch runs "a guest rested" as soon as a guest's rest counter
  changes. Neither looks at the cutscene, a load or the map exit. `host_death_resets` publishes the host's death
  respawn as a reset for the guests.
- `gate_rest_wait` runs the host's own rest reset inside the game's rest step. That is never inside a scene and is
  not changed.
- `cutscene_watch::watch`: calm = `in_session_ingame() && player_active() && !playing`.
- `join_speed::exit_state` reads the map exit state (InGameStep +0x12A) from instant_join's hook and logs its
  changes; nothing else reads it. `join_speed::in_load()` (build 20) says whether this game is in a load.
- `net_trace`'s read hook sees every game message read, with its type and sender.

## Decisions

From the judge's design, kept
- F1: no world reset inside a scene, a load or a map exit, on both roles; the decision is a pure function in
  `unseamless-core`.
- F2: the end wait is bounded by rules R1-R4 below; only a "pending" hold (time/lighting) is closed early, and
  only on a guest in a session; an "area" hold waits 20 s.
- F3: the fade rescue works out of a session.
- F4: no change to `stay_connected` (the disconnect came from the guest's own transport, not from a leave that can
  be suppressed). A guest-side drain of the host's latest-wins messages during an over-long scene is research only.
- Every new log line is written whether the behaviour switch is on or off (under the probe switches), so "off" is
  a pure probe of today.

Changed or added by this plan
1. **The deferred reset waits for the scene to be over for 1 s (`RESET_QUIET`), not for the first idle frame.**
   The Scion's scripted loss chains two cutscenes with a 40 ms (host) / 70 ms (guest) gap; a reset in that gap is
   the case F1 exists to avoid.
2. **Several resets that come in during one scene run as one.** Each is counted in the log.
3. **The area chain is observed with an entry wrapper on `0x140622100`** instead of patching the call at
   `0x140622B8B`. The function has a single caller (judge, static), so this is the same information; a patched
   rel32 call would need a thunk within 2 GB of the game image, and the wrapper needs none. The wrapper checks its
   return address (`0x140622B90`) and records the result only for that caller.
4. **The host's end is known two ways:** the game's own end message 0x66 read from the host on this game (it was
   read in build 20 even while stuck), and a new side-channel progress word the host sends on its own scene's
   playing -> idle edge. A host end older than this game's scene start does not count.
5. **The release message is queued** by the hook and shown from `cutscene_watch::tick` (never from inside the
   game's cutscene step).
6. **The trip-home watch (sweep point 7) is part of this spec's probe.** It is the one line that would have said
   what the guest's game was doing for its last 150 s.

## Research before code (read-only, results go in PORT item 101)

- Read the fade-in steps after the end wait, `0x140AAC770` (IngameFadeInStartWait) and `0x140AAC6A0`
  (FinishWait), with dumpbin, read-only, output only in the scratchpad. If either waits on the same inputs as
  `0x140622A10` (player, area chain, FieldArea +0x118/+0x180 block), a release would only move the hang one step:
  then stop and report before writing F2's release.
- Confirm which register holds the connection at `0x142043183` and whether that connection is the same object as
  net_watch's receive hook sees (`0x142646810`, rcx = connection + 0x20). If it is not, the periodic pool read
  (probe 2b) is dropped and only the close hook ships.
- Re-read the guest leave reasons of run 33 and of PORT item 69 against 0x80000008 (whatever logs remain of
  them). If they match, item 26's "per-connection deadline" reading is corrected in item 101.

## Changes

Source files use CRLF and are not rustfmt-clean: match the surrounding style. A byte array for a hook site is named
`X_PROLOGUE` next to `X_OFFSET`, so `scripts/port/check-source.cjs` checks it.

### `crates/unseamless-core/src/cutscene.rs` (new; `pub mod cutscene;` in lib.rs)

Pure decisions, no game or OS dependencies.

```rust
pub enum ResetStep { Run, Wait, Drop }

/// A world reset seen at load `load_at`: run it when nothing is busy and the scene has been over for RESET_QUIET,
/// drop it when this game loaded since (the load already reset the world).
pub fn reset_due(busy: bool, idle_for: Duration, load_at: u32, load_now: u32) -> ResetStep

pub enum Role { Host, Client, Alone }
pub enum HoldClass { Pending, Area }
pub enum EndWait { Wait, Release(Rule) }
pub enum Rule { R1HostEnded, R1Timeout, R2NoSession, R3MapExit, R4Area }

pub fn end_wait_action(
    role: Role, in_session: bool, class: HoldClass, held_for: Duration,
    host_end_age: Option<Duration>, map_exit_state: u8, released_this_scene: bool,
) -> EndWait
```

`reset_due`: `load_now != load_at` -> `Drop`; `busy` -> `Wait`; `idle_for < RESET_QUIET (1 s)` -> `Wait`; else `Run`.

`end_wait_action`, in this order:
- `released_this_scene` -> `Wait` (at most one release per cutscene);
- `!in_session && held_for >= 2 s` -> `Release(R2NoSession)`, any class, any role;
- `map_exit_state >= 5 && held_for >= 3 s` -> `Release(R3MapExit)`, any class, any role;
- `role == Client && in_session && class == Pending && held_for >= 1 s` and (`host_end_age.is_some()` or
  `held_for >= 3 s`) -> `Release(R1HostEnded | R1Timeout)`;
- `in_session && held_for >= 20 s` -> `Release(R4Area)` (any role, any class: the last resort);
- else `Wait`.

The host is never released by R1. A scene whose end wait never returned false (no 0x400) never reaches this
function.

### `crates/unseamless-coop/src/solo_rules.rs`

Switches
- Append at the END of `enum Live`, after `NoMultiplayWalls` (index 111): `ResetAfterCutscene` (112),
  `EpilogBound` (113), `FadeRescueAlone` (114), `EpilogWatch` (115), `RecvPoolWatch` (116).
- Append to `LIVE_NAMES`:
  - `("reset_after_cutscene", "no world reset runs while this game's cutscene plays, a load runs or a map exit runs; it runs once the scene has been over 1 s, or is dropped if this game loaded meanwhile (solo_rules.rs)")`
  - `("epilog_bound", "a guest's cutscene end wait that waits only on the end-of-scene time/lighting is closed 1 s after the host's scene ended (at most 3 s); an area wait after 20 s; out of a session or in a trip home after 2-3 s (cutscene_watch.rs)")`
  - `("fade_rescue_alone", "the black-screen rescue (a fade black 10 s in normal play) also works out of a session (cutscene_watch.rs)")`
  - `("epilog_watch", "log only: the cutscene end wait's inputs, each end wait's length and how it ended, a trip home that does not finish (cutscene_watch.rs)")`
  - `("recv_pool_watch", "log only: the network library closing a connection for an empty receive pool, and the host connection's pool use while a cutscene plays (net_watch.rs)")`
- Five `const { AtomicBool::new(true) }` appended to `LIVE_ON`.
- `LIVE_FILE_STAMP` from `"[defaults 2026-12-05d]"` to `"[defaults 2026-12-05e]"`.
- `pub fn live_reset_after_cutscene()`, `live_epilog_bound()`, `live_fade_rescue_alone()`, `live_epilog_watch()`,
  `live_recv_pool_watch()` next to `live_no_multiplay_walls`.

World resets (F1)
- A `static PENDING_RESET: Mutex<Option<Pending>>` with `{ why, load_at, first_seen, count }`.
- `fn reset_busy() -> bool`: `cutscene_watch::scene_busy() || join_speed::in_load() || join_speed::map_exit_state()
  .is_some_and(|s| s != 0)`.
- `world_resets`, Client branch: when `changed` and the switch is on, the reset becomes pending (or the pending
  one's count goes up) instead of running; Host branch the same for "a guest rested". Each tick, a pending reset
  is passed to `reset_due(reset_busy(), cutscene_watch::idle_for(), load_at, world_load::seq())`: `Run` -> the
  existing `world_reset(base, why, followed)` and, on the host, the existing publish; `Drop` -> the drop line;
  `Wait` -> nothing (the deferred line was written once when it became pending). A pending reset is cleared when
  the lobby is no longer Host or Client (today's `_` arm).
- `host_death_resets`: the publish waits the same way while the host's own scene plays (belt and braces: the
  guest's follow is gated anyway).
- Switch off: today's code paths, unchanged.
- `gate_rest_wait` is NOT gated (the host's own rest reset runs inside the game's rest step, never in a scene).

### `crates/unseamless-coop/src/cutscene_watch.rs`

New helpers
- `pub fn scene_busy() -> bool`: +0x14C bit 0, or a queued scene at manager+0xB8 (non-zero). Unknown -> false.
- `pub fn idle_for() -> Duration`: how long `scene_busy()` has read false without a break (updated in `watch()`;
  0 while busy).
- Host side: on this game's own playing -> idle edge while the lobby is Host, send the new progress word
  `KIND_SCENE_END` (the next free progress kind, 29 unless taken; id = 0) to the guests. Under `epilog_bound`.
  `pub fn host_end_seen()`: the newest of (the last `KIND_SCENE_END` received from the host, the last 0x66 read
  from the host, recorded by net_trace below), as an `Instant`.

The end-wait hooks (F2)
- `EPILOG_READY_OFFSET = 0x140622A10`, `EPILOG_READY_PROLOGUE` = its first 8 bytes (`40 55 56 57 48 83 EC 40`, read
  2026-12-05 with peek.cjs). A wrapping hook (`hook_closure_retn`, as in boss_rules). The original runs first,
  always. Only when its return address is `base + 0xAAC34F` and it returned false does the wrapper act; anything
  else is passed through unchanged.
- `AREA_CHAIN_OFFSET = 0x140622100`, `AREA_CHAIN_PROLOGUE` = its first 7 bytes (`40 57 B8 D0 1E 00 00`, two whole
  instructions, no relative operand). A wrapping hook that calls the original and, when its return address is
  `base + 0x622B90`, stores the result and the frame (`AREA_RESULT: AtomicU8`, 0 = false, 1 = true, 2 = not run this
  frame). Pass-through otherwise.
- Both hooks are installed when either `epilog_bound` or `epilog_watch` is on at start (the switch is read each
  call, so turning `epilog_bound` off later only stops the releases). Byte-checked, panic-firewalled
  (`catch_unwind` around the wrapper's own logic; the original's result is returned on any panic).
- When the wrapper sees false:
  - the hold's first false starts `HOLD { since, scene_started, released }` (reset when the manager goes idle or a
    new scene starts);
  - class: `Pending` when a main player exists, FieldArea+0x118 (rcx = FieldArea) reads 0, and `AREA_RESULT` for
    this frame is true or "not run"; else `Area`;
  - `end_wait_action(role, in_session, class, held_for, host end age (only if after scene_started),
    join_speed::map_exit_state(), released)`, with `in_session` = the lobby reads Host or Client, and `role` from
    the same lobby (Host, Client, else Alone);
  - on `Release(rule)` and `live_epilog_bound()`: write the game's own success clears to FieldArea (+0x180 u16
    0xFFFF, +0x184 f32 0.0, +0x188 u32 0, +0x18C u8 0), set `released`, queue the message, log the release WARN,
    and return true. Otherwise return false.
- `tick()` shows a queued message with `coop_messages::show("The cutscene did not end on this game; it was
  closed.")`.

The fade rescue (F3)
- With `live_fade_rescue_alone()`: calm = `player_active() && !join_speed::in_load() && map exit state 0 (or
  unknown) && !scene_busy()`. The session requirement is dropped. Still once per 30 s, still 10 s of black first,
  and the black clock still restarts whenever calm drops (the Run 34 join-load case reads "in a load").
- Switch off: today's calm.

The end-wait probe (`epilog_watch`)
- While +0x14C has 0x400 for more than 0.5 s, then on every change of the read values: one line (at most 1 a
  second, 60 per scene, 600 per game), both roles. Field reads only, every pointer checked, no game call:
  - main player present (WorldChrMan +0x1E508 non-zero);
  - FieldArea +0x118, +0x180, +0x184, +0x188..+0x18C;
  - the area chain's last result from the wrapper;
  - WorldChrMan +0x1E524 (rebuild state), +0x1E528, +0x1E530 (ready byte);
  - WorldAreaTime +0x45, +0x28..+0x30, +0x114 (the SDK's singleton if charted, else the global that `0x1406442A0`
    reads, found read-only), and the graphics byte `[[[0x143D82150]+0x10]+0x720]+0x30`;
  - the lighting controller `[0x143D70410]`: +0x18, +0xF5, +0xF8, the queue words +0x0/+0x2/+0xC/+0xE.
- At the end of every end wait that held more than 0.5 s: how long, the class, and whether it passed by itself or
  was released (and by which rule).
- The trip-home watch (sweep point 7): out of a session, with the map exit state not 0 for more than 10 s, one line
  every 10 s (at most 30 per game): map exit state, cutscene state, `join_speed::in_load()`.

### `crates/unseamless-coop/src/join_speed.rs`

- `pub fn map_exit_state() -> Option<u8>`: the last value `exit_state` read (None before the first read). No new
  read.

### `crates/unseamless-coop/src/net_trace.rs`

- The read hook records the time of the last 0x66 read from the session's host (`LAST_HOST_END: Mutex<Option<
  Instant>>`), whatever `net_watch` says; a game without the hook installed has no 0x66 time and R1 falls back to
  its 3 s arm. Nothing else changes.

### `crates/unseamless-coop/src/net_watch.rs` (the pool probe, `recv_pool_watch`)

- `POOL_CLOSE_OFFSET = 0x142043183`, `POOL_CLOSE_PROLOGUE` = its first 7 bytes (one instruction that marks the
  connection closed, read 2026-12-05 with peek.cjs). A log-only jmp-back hook (registers untouched), at most 8
  lines a game: the connection, its peer tag, whether the pool pointer (`[conn+0x90]`) was null and whether the
  first chunk was null, the lobby, the cutscene state.
- If the research step confirms the connection object: every 2 s while this game's scene plays or an end wait
  holds, in a session, from inside the receive hook (the connection is live there; nothing is kept): the host
  connection's pool chunk size (+0x10), chunk count (+0x14) and a free-list walk at +0x20 capped at 4096 links.
  One WARN per scene at 50 % used.

### `crates/unseamless-coop/src/stay_connected.rs`

- No change (F4).

### `docs/PORT-2.7.2.0.md`

- Item 101: the end wait (`0x140AAC220`, `0x140622A10` and its single caller, the area chain `0x140622100`, the
  clear values), the world reset's rebuild request, the receive deposit's close reason and its single producer, the
  map exit's 7 -> 8 condition (`0x140A9E560`), the fade-in steps' gates (research), the run 33 / item 69 re-check.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `reset_after_cutscene` | 112 | on | behaviour | resets run the moment they are seen, as in build 20 |
| `epilog_bound` | 113 | on | behaviour | no end wait is ever closed by the mod; no `KIND_SCENE_END` is sent |
| `fade_rescue_alone` | 114 | on | behaviour | the fade rescue needs a session, as in build 20 |
| `epilog_watch` | 115 | on | probe | no end-wait, end-summary or trip-home lines |
| `recv_pool_watch` | 116 | on | probe | no pool hook lines, no pool reads |

Stamp: `[defaults 2026-12-05e]`.

## Log lines

New, all `log::info!` unless marked:
- `solo_rules: world reset deferred ({why}) — this game's cutscene / load / map exit is busy; it runs once that has been over 1 s` (once per pending reset)
- `solo_rules: world reset — {why} (deferred {s:.1} s; {n} reset(s) came in meanwhile)` (the existing reset line with the suffix)
- `solo_rules: deferred world reset dropped ({why}) — this game loaded meanwhile (load {a} -> {b})`
- `cutscene: end wait {s:.1} s — player {y|n}, area+0x118 {v}, end block {w:#x} {f} {d:#x} {b}, area chain {pass|fail|not run}, chr rebuild {r} ready {b}, time change {c} target {t} gfx {g}, light {q...} — class {pending|area}` (epilog_watch; capped as above)
- `cutscene: end wait over after {s:.1} s, class {pending|area} ({by itself | closed by rule R1 (host ended {a:.1} s ago) | R1 (3 s) | R2 (no session) | R3 (map exit {m}) | R4 (area, 20 s)})` (review 2026-12-05: the class added)
- `log::warn!`: `cutscene: closed this game's cutscene end ({rule}, class {c}, held {s:.1} s) — {the probe fields}`
- `cutscene: the host's scene ended (side channel)` (guest; at most 100 per game)
- `cutscene: trip home not finished after {s} s — map exit state {m}, cutscene {state}, in a load {y|n}` (epilog_watch)
- `net: the network library closed {peer} for an empty receive pool (pool {null|set}, first chunk {null|set}; lobby {l}, cutscene {state})` (recv_pool_watch; at most 8)
- `net: receive pool for {peer}: {used}/{count} chunks of {size} B in use while {a cutscene plays | an end wait holds}` (every 2 s in those states), and `log::warn!` once per scene at 50 %.
- `cutscene_watch: the end-wait hooks do not read as expected — cutscene ends are not bounded` (once, on a prologue mismatch).

## Failure paths (what the player sees)

- A prologue mismatch: no end-wait hooks; F2 and the probe's area-chain field are off (one line). F1 and F3 still
  work.
- The hold is `pending` (time/lighting): closed 1 s after the host's end (at most 3 s); the guest may see the old
  sky for a moment until the host's time arrives; one message line.
- The hold is `area` while in the session: the guest waits up to 20 s on black. The pool lasted 4.5 s in build 20,
  so the guest may lose the session first; then R2 closes the scene 2 s later, the game's trip home runs and the
  guest is back in its own world (no Alt+F4). The probe line names the input that held.
- A release that does not move the game on (a later fade-in step with its own gate): at most one release per
  scene, so the end wait or the trip home keeps logging; the research step above is meant to rule this out first.
- The host's end word never arrives (old host build, lost side channel): the 0x66 read or the 3 s arm.
- A reset deferred while the scene never goes idle: F2 makes it go idle; if a load comes instead, the reset is
  dropped.
- Enemies respawn on the guest one scene later than on the host (owner decision: accepted).

## Tests

`unseamless_core::cutscene::tests`
- `a_reset_waits_for_the_scene_and_then_a_quiet_second`: busy -> Wait; idle 0.07 s -> Wait (the chained-cutscene
  gap); idle 1 s -> Run.
- `a_reset_after_a_load_is_dropped`.
- `the_host_is_never_released_by_r1`.
- `a_pending_hold_releases_1_s_after_the_hosts_end_or_at_3_s`: 0.5 s with the host's end -> Wait; 1 s with it ->
  R1HostEnded; 2.9 s without -> Wait; 3 s without -> R1Timeout.
- `an_area_hold_waits_20_s`: 19.9 s -> Wait; 20 s -> R4Area.
- `out_of_a_session_releases_at_2_s` (any class, any role).
- `a_map_exit_releases_at_3_s`: map exit 5 at 2.9 s -> Wait (out of R1's reach: a host); 3 s -> R3MapExit.
- `at_most_one_release_per_scene`.

`solo_rules::live_default_tests`
- the five new switches sit at their names, in order after `no_multiplay_walls`, and are on.

## One-run proof

Before any game run: `node scripts/port/check-source.cjs "<eldenring.exe>"` exits 0 and lists
`EPILOG_READY_PROLOGUE`, `AREA_CHAIN_PROLOGUE` and `POOL_CLOSE_PROLOGUE` as `matches`.

Scene: Gatefront, the HOST sits first (Melina's first meeting), the host skips.

Guest log, in order:
1. `cutscene: play request ... edx=0` (pulled in, as today);
2. `solo_rules: world reset deferred (following the host's world reset)`;
3. the manager reaches `0x0` within about 1-2 s of the host's (aligned by the 0x68 send / play request pair);
4. `solo_rules: world reset — following the host's world reset (deferred ...)` about 1 s after the 0x0;
5. no `closed this game's cutscene end`, or one with `class pending` only;
6. no leave with code 0x81040006, no member-left line for the host, pool lines under half.

Host log: no "lost connection" toast for the guest; the `KIND_SCENE_END` send at its 0x0.

Disproven by: an `end wait` line on the guest with no reset inside the scene and class `area` (then the mid-scene
reset was not the cause, and the line names the input), or a pool close line while the end wait held less than 3 s
(the pool is smaller than thought: F4's drain becomes the next step).

Also in the same run: any other host cutscene with the guest present ends on the guest with no release line, and
the Scion loss's 5.5 s end wait (if repeated) is not closed early (it is an area/move wait, or it passes first).

## Not doing / still unknown

Not doing
- No change to `stay_connected` and no guest-side message drain (F4; only if the pool probe shows the margin is too
  small).
- No blunt timeout on every end wait (legitimate waits of 0.6-5.5 s were seen).
- No change to the host's own rest reset inside the rest step.

Still unknown (each has its line above)
1. Which input of `0x140622A10` stayed false on the guest.
2. Whether the mid-scene world reset is needed for the hang (the leading suspect, not proven).
3. The receive pool's size per connection, and so how long a stalled guest survives the host's traffic.
4. Whether run 33's and item 69's guest leaves carry the same empty-pool reason.
5. Whether the fade-in steps after the end wait have gates of their own (research step).
6. Why the game's own trip home started only 37 s after the session ended.

## Implementation notes

Implemented 2026-12-05 (built, NOT run in game). Gates: workspace tests, both clippy runs, the release build and
`scripts/port/check-source.cjs` (exit 0, failures empty, the three new prologues `matches`) pass; Cargo.lock
unchanged. Details and the research results: PORT item 101.

Research results
- The fade-in steps `0x140AAC770` and `0x140AAC6A0` read none of `0x140622A10`'s inputs and clear the state with
  the mask 0xFFFFFA04 (bit 0 included): F2's release was written.
- The deposit holds its connection in rdi; whether it is the object net_watch's receive hook sees was not
  confirmed (the deposit gets it from three thunks as an argument), so probe 2b was dropped.
- Item 69's guest leave and four other guest leaves (2026-12-01 rig, 2026-12-03 partner) carried
  0x8000000800000000. No guest log of run 33 remains; run 33 itself stays unconfirmed.

Deviations (the code's facts won)
1. Prologue lengths: each `*_PROLOGUE` covers every byte ilhook moves, not the first instruction:
   `EPILOG_READY_PROLOGUE` 17 bytes, `AREA_CHAIN_PROLOGUE` 15 bytes (its relocated stack-probe call included),
   `POOL_CLOSE_PROLOGUE` 23 bytes (the spec's 7).
2. `end_wait_action` takes `Session { In, Left, Never }` in place of `in_session: bool`: R2 only for a game that
   left a session (the scene began in one, or one was seen while the wait held). With a bool, every plain
   single-player end wait would have been cut at 2 s. Test `plain_single_player_keeps_the_games_own_end_wait`.
3. Class pending also needs a non-empty end block (`block_pending`: light id not 0xFFFF or clock flag set): an
   empty block passes that part of the check by itself. The area chain also asks the lighting done check
   `0x140647CF0`, so a lighting-only hold whose chain fails reads as class area (20 s); the probe line logs the
   lighting fields so such a case can be told apart. Test `only_the_time_and_lighting_part_makes_a_pending_hold`.
4. Probe 2b (the periodic pool read) dropped (research above). The close line reports the pool pointer null or
   the free list empty / not, with chunk size and count, instead of "the first chunk"; it names the connection's
   address, not a peer tag (the peer field is unknown; the MEMBER-LEFT line that follows names the player).
   `recv_pool_watch`'s switch text says so.
5. "The host's end" is any 0x66 read (in a session only the host sends 0x66; build 20 logs: the guest never
   did), plus the new side-channel word. Either counts for R1 only when it came after this game's scene started
   (test `a_host_end_before_this_scene_does_not_count`).
6. The side-channel kind is 33 (`KIND_SCENE_END`): 29 is taken (`KIND_GRACE_OFF`), 32 is `KIND_LOADING`.
7. The area chain's result is kept per end-wait call (set to "not run" before each call), not per frame.
8. The probe line also logs WorldChrMan +0x1E528 and WorldAreaTime +0x114; WorldAreaTime is `[0x143D70388]`
   (read-only).
9. Extra lines: `... would be closed by rule ... (switch epilog_bound off; it waits)`, `end wait over after X s
   (the scene went idle without the check passing)`, and on the host `this game's scene ended; the guests are told
   (side channel)`.
10. The lobby and cutscene state are cached once a frame (atomics) for the hooks that run off the game thread
   (the pool close line).
11. A host "a guest rested" reset dropped because the host loaded meanwhile is not re-published (as the spec
   says; a gap if the guests still need it).
12. The manager pointers are checked once per pointer (`Known`, key 0), not once per load.
13. The end-wait and pool hooks are installed at start when their switches are on; the live file is read after
   install, so a switch turned off in the file only stops the actions (the hooks stay, pass-through).
14. Host death publish (`host_death_resets`) also waits while the host is busy (`HOST_DEATH_PUBLISH_WAITS`), as
   the reset itself would.

Review fixes (2026-12-05, built, NOT run in game; each finding checked in the code first)
1. The release WARN read its probe fields after the clears, so its end block always showed `0xffff 0 0x0 0`: the
   fields are now read before the clears.
2. R1 released on the very call the host's end arrived (the test asserted a release with the end 0.1 s old), against
   the switch text and the failure paths. `end_wait_action` now needs the hold 1 s old AND the host's end at least
   `R1_AFTER` (1 s) old; the 3 s arm is unchanged ("at most 3 s"). Test
   `a_pending_hold_releases_1_s_after_the_hosts_end_or_at_3_s` extended.
3. The trip-home watch fired through loads and the title screen (the map exit state keeps the last InGameStep
   update's value): it now also needs `!join_speed::in_load()` (build 20's stuck exit at 7 was in the world step).
   Test `a_trip_home_is_watched_only_in_the_world_step_out_of_a_session`.
4. The 60-line probe budget was per hold, so a second hold in the same scene (after a release that did not move the
   game on) started again at 0: a new hold in the same scene now carries the count on (`probe_lines_carried`). Test
   `the_probe_budget_is_per_scene_not_per_hold`.
5. The end summaries now name the class of the last "no" (`summary_text`; the template above is aligned). Test
   `an_end_summary_names_the_class`.
6. A mismatch of the area chain's bytes alone (or its hook failing) left the check unhooked too. Now the check is
   wrapped alone: the probe and the summaries still run, the chain reads `unhooked`, and no end wait is closed
   (`would be closed by rule ... (the area chain is not hooked; it waits)`), because a pending hold cannot be told
   from a failing chain. A mismatch of the check itself still hooks neither.
7. PORT item 101 said "a jmp-back hook on the area chain"; it is a wrapping (retn) hook that records the result.
   Corrected.
8. The probe's pointer cache was cleared every load, so the first probe after a load could ask the OS up to six times
   inside the game's cutscene step: it is now keyed once per pointer (`PROBE_KEY` 0, like `MANAGER_KNOWN`).
9. (Reviewer: important.) R1 can close a guest's healthy pending hold: the host's end only has to come after this
   game's scene began, so when the host skipped, R1 fires 1 s into the guest's hold. Partly fixed: R1 releases no
   longer show the player message ("The cutscene did not end on this game; it was closed." stays for R2, R3, R4;
   `release_shows_message`, test `only_releases_beyond_r1_show_the_player_message`); the WARN and the summary stay.
   Left open, see below.
10. With `fade_rescue_alone` on, the in-session protocol-6 test (Run 34) was gone. The calm test is now
    `rescue_calm`: in a session (lobby Host or Client) protocol 6 is still required; out of one, this game's own
    state only. Test `the_rescue_keeps_the_session_protocol_test`.
11. A host's deferred "a guest rested" reset dropped because the host loaded was not published, so the resting
    guest's world copy kept its enemies dead (risk P10). The drop now still publishes on the host
    (`dropped_reset_publishes`; a guest's drop is unchanged). Test `a_hosts_dropped_reset_is_still_published`.

Rejected: none of the eleven findings.

Second review fixes (2026-12-05b, built, NOT run in game; each finding checked in the code first)
1. At most one release per cutscene was one per busy stretch: the scene count (`SCENE_SEQ`) went up only when
   `scene_busy` turned on, and a queued scene (the manager's request count at +0xB8) keeps it on between chained
   cutscenes (the Scion's loss). After the first cutscene's release, the second's end wait read "released" and R1, R2,
   R3 and the 20 s R4 were all skipped. The count now goes up each time +0x14C bit 0 turns on (`play_step`; an unknown
   read keeps the last answer), and the host's end counts from that cutscene's start (`play_started`). The busy
   signal (playing or queued) still drives the deferred world reset, `idle_for` and the fade rescue. Test
   `chained_cutscenes_each_get_their_own_end_wait_bound`.
2. A deferred world reset still ran after the switch `rest_resets` was turned off (only a new reset read the
   switch), and on the host it was still published to the guests. In a session the waiting reset now steps only with
   the switch on, else it is dropped (`pending_reset_step`; line `deferred world reset dropped (...) — switch
   rest_resets off`), as `host_death_resets` already did. No unit test (no pure decision changed).

Rejected: neither finding.

Still open after the review (needs a live run, then an owner decision)
- R1's bound (finding 9). Build 20's healthy end waits: 0.63 s (guest, host-skipped boss scene), 3.7 s (host, Scion
  loss) and 5.5 s (guest, Scion loss; the guest read the host's 0x66 between 04:38:55.7 and 57.7 as its wait began at
  56.04, and its map changed m10_01 -> m18_00 while it held). Their class was not logged. The receive pool lasted
  about 5.3 s after build 20's stuck 0x401, so R1 cannot simply wait past 5.5 s. The probe and summary lines of the
  next run (the Scion loss and Melina at Gatefront) give the class: if a healthy guest hold reads `pending`, R1
  needs a "still moving" test (the lighting / time fields changing) or a later bound, which is the owner's trade-off.
- Probe 2b (the periodic pool read), re-tried statically (read-only, output in the scratchpad only): two of the
  deposit's three callers, `0x14263F870` and `0x142640F00`, are callbacks put into a callback table on the stack by
  `0x14263FE60` and `0x142641A30`; the table also carries a context pointer, which those callbacks hand to the
  deposit as its connection. The third, `0x1426425D0`, is a virtual method (slot +0x20) that finds the deposit's
  connection in a list by a key at +0x78. The receive function `0x142646810` calls its stored callbacks with the
  context at `[rcx+0x38]`. So the deposit's connection is most likely that context, not the receive hook's
  `rcx - 0x20`; not proven (the table's copy into the receive object was not followed). Still dropped. Cheapest
  proof: one run logging `[rcx+0x38]` from the receive hook next to the close hook's connection.
- Unchanged from the implementation: the one-run proof, run 33's own leave reason, and which input held build 20's
  end wait all need a live session.
