# 06 - Melina's scene stalled on the guest, the link dropped, the trip home went black

Date: 2026-12-09 (plan). Labels and clock as in 01 (guest = H + 4.65 s).

Source: report "the guest had a black screen, lost the connection and had to Alt+F4 at the first Melina meeting".

## Goal

A guest whose scene does not start (or does not end) is brought out of it before the link drops; a trip home that
stalls never leaves a silent black screen.

## What is true today

- LIVE (the guest's uploaded first run, ended by Alt+F4 at G 04:49:04): the host rested at H 18.40 (event 950, scene
  60420005, 0x68 sent); the guest had rested 0.43 s earlier, its own 950 not loaded, so the 0x68 played the scene
  directly (edx 0). Its manager went 0x1 -> 0x491 -> 0x495 at G 23.96 and never reached 0x8f (normal 0.5-0.7 s; 4 earlier
  guest plays of this scene). The host's skip (H 25.43) and end do not act on a scene still in its start; our "host's
  scene ended" word arrived at G 30.83; no rule acts on a stalled start (R1-R4 cover the end wait 0x401).
- LIVE: while the scene plays the guest reads none of the host's per-frame messages; the host's full rate (57 pk/s,
  about 19.5 KB/s) emptied the receive pool (2048 x 152 B) and at G 35.66 the network library closed the host's
  connection ("empty receive pool ... cutscene playing (0x495)"). The same mechanism as builds 20 and 22. Our pool
  estimate read 34 % 0.6 s before it ran dry (about 3x low).
- LIVE: the trip home ran to Cleanup 18 -> 19 at protocol 0 (G 46.07) and never reached MsbLoad (normal 0.5-0.8 s after
  Cleanup); 18 s later Alt+F4. Run 33 (2026-12-02) has the identical signature. Our filter hid the game's "connection
  error, returning to your world".
- Not causes: 209 (reserved, sent nothing), the deferred reset, enemy_sync (0.2 KB/s).

## Decisions

1. R5 start stall (guest, in a session): playing bit set, 0x8f/0xa3 not reached, for 1.5 s after the host's scene ended
   (side-channel word or 0x66), or 4 s since the play request with no end seen -> end the scene the way the map exit
   does (skip 0x140A9E5D0 on the exit's path), or the manager's own abort if the skip is gated; one
   `coop_messages::show` line ("The scene was skipped to keep you connected.").
2. Trip-home watch (any lobby): after Cleanup (step 19) with no MsbLoad in 5 s, a probe line each second (at most 30);
   after 10 s, if research found a release, run it; else show (once): "Your game could not finish returning to your
   world. Close it (Alt+F4) and start again - nothing is lost." The message ships regardless.
3. Pool defence (research-gated): the guest reports "my scene is still busy" over the side channel 1 s after the host's
   end; the host pauses our own sends to that member (enemy_sync forced 0x04, world_mirror, flag bursts) until it ends.
   Read the real free-list count instead of the estimate.
4. Log only: at a guest's 0x68 read for 950, its menu gate, sit/rest state and time change in progress.

## Research before code (PORT item 175)

1. What the manager's start step polls between 0x495 and 0x8f (bits 0x10/0x4): the remo load, the world-ready check
   0x140622A10, a menu or rest gate, a time change in progress. Fallback: decision 1's close.
2. Whether the skip acts on a guest's scene in a session from a non-player caller and on a scene still in its start.
   Fallback: the manager's end/abort on the map exit's path (rva 0xafce38).
3. What the reload run (0x1409fc150) waits on after Cleanup: remo release, fade, the session leave state (lobby 0 /
   protocol 6 vs 0). Fallback: decision 2's message.
4. The receive pool's real free count (2026-12-05b/01 probe 2b).
Stop rules: 1-2 find no safe end -> 229 reserved, probes ship. 3 finds no release -> the message only. 4 not found ->
decision 3's pause keys on the busy word alone (231); the busy word itself not possible -> 231 reserved.

## Changes

- `crates/unseamless-coop/src/cutscene_watch.rs`: R5; the 0x68 950 read line; the busy word.
- `crates/unseamless-core/src/cutscene.rs` (pure): `start_stalled(view) -> Option<Close>`.
- `crates/unseamless-coop/src/join_speed.rs`: the trip-home watch and its fallback text.
- `crates/unseamless-coop/src/net_watch.rs`: the real pool count; `enemy_sync.rs`, `world_mirror.rs`, `flag_sync.rs`:
  honour the pause.
- `solo_rules.rs`: switches 229-231.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `cutscene_start_stall` | 229 | on | behaviour | build 26: a stalled start waits for the game |
| `trip_home_watch` | 230 | on | behaviour | build 26: a stalled trip home is silent |
| `scene_busy_pause` | 231 | on | behaviour | build 26: the host sends at full rate to a guest in a scene |

Stamp `[defaults 2026-12-09n]`.

## Log lines

- `cutscene: start stall {s} s in state {bits} (host end {seen s ago | none}) -> closed by R5 ({skip|abort}) | still
  waiting`.
- `cutscene: 0x68 read for 950 - sit {0|1} rest age {ms}, menu gate {x}, time change {0|1}, grace menu {open|closed}`.
- `join_speed: trip home after Cleanup {s} s, no MsbLoad - run machine +0x174 {x} +0x178 {x} +0x188 {x} +0x1A1 {x}
  +0x1A2 {x}; cutscene {bits} remo {slot}; fade {plates}; map exit {n}; lobby {l} protocol {p}`.
- `net_watch: receive pool {free}/{count} chunks free` every 2 s while a scene plays or holds.
- `cutscene: guest scene busy {s} s after the host's end -> host pauses our sends to {peer}`.

## Failure paths

- R5 closes a scene that was about to start: the guest misses a scene it would have seen; logged with the state.
- The pause stalls the host's sync to that guest: capped at 10 s, logged.

## Tests

`start_stalled`: a normal start (0.6 s) never closes; 1.5 s after the host's end closes; 4 s with no end closes; the
host never runs it. Trip-home watch: MsbLoad at 0.8 s -> nothing; 10 s -> one message.

## Proof from normal play

Any guest scene from the host's world: the 950 read line; a stall shows R5 instead of a dropped link. Every trip home:
MsbLoad within the watch, or the probe lines and the message.

## Still unknown

- Why the start stalled (the 0.43 s overlap with the guest's own rest is the only logged difference).
- What the trip home waits on after Cleanup (research 3 or the probe lines).

## Implementation notes

Built 2026-12-09 (build 27), NOT run in game; PORT item 175; switches 229 `cutscene_start_stall`, 230 `trip_home_watch`,
231 `scene_busy_pause` (all on), stamp `[defaults 2026-12-09n]`.

- Research 1: the scene is a `CS::CSRemoIns` (vtable 0x142B57058) at `[[[man+0xB0]]+0x10]`; its steps Init, Play_Init,
  Play_WaitSoundRes (polls its sound resource), Play_Wait (polls the movie player's ready answer, then sets +0x130 bit 1
  = the manager's 0x2), Finish, Finish_Wait. No world-ready, menu or rest gate in the start. Each start step tests the
  scene's +0xBC bit 0x2 first and ends the scene (the game's own abort; Play_Wait sets it when the resource is gone).
- Research 2: the skip needs the manager's 0x2 (started), so it does nothing at 0x495. R5 uses the abort flag.
- Research 3: no release found statically -> the message plus probe lines (run machine noted by its hook).
- Research 4: no free count (the free list is a linked list; the connection is known only in the close hook) -> the
  pause keys on the busy word alone; no pool count line.
- R5: cutscene_watch `start_stall_frame` / `abort_start` (pointers checked readable, vtable checked, one atomic OR of
  0x2 into +0xBC; at most 3 writes a scene), core `cutscene::start_stalled`; message "The scene was skipped to keep you
  connected." once a scene.
- Trip home: join_speed `trip_home_frame` (core `trip_home_step`; not counted after a title exit or a destroyed
  MoveMapStep), probe lines from 5 s, the message at 10 s.
- Busy word: progress kind 77 `KIND_SCENE_BUSY` (guest, once a second, 1 s after the host's end, at most 30); the host
  stops forcing the enemy 0x04 while a word is under 2 s old, at most 10 s a stretch.
- Deviation: world_mirror and flag_sync are not paused (they use our Steam side channel, not the game's receive pool).
  The 950 read line has no sit / rest age / time change reader.
- Tests: core `a_stalled_start_is_closed_after_the_hosts_end_or_four_seconds`,
  `the_trip_home_watch_probes_after_five_seconds_and_tells_once_at_ten`,
  `the_busy_word_goes_a_second_after_the_hosts_end_and_the_pause_is_capped`; coop
  `a_busy_word_within_two_seconds_carries_the_stretch_on`, `a_return_to_title_or_a_destroyed_step_is_not_a_stalled_trip_home`,
  `scene_busy_pause_ends_the_table`.
