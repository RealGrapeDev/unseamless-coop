# 04 - The other player moves smoothly: the game's chase gets a two-frame time base

Date: 2026-12-06. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: as in 01. Clock: from about 3,500 game messages matched between the two logs (send hook against receive hook),
the guest reads 13.19 s ahead.

Source: the net-feel judge (two investigators, one judge; the judge re-read the investigators' listings, made its own
peek.cjs reads and its own chase model, `sim.cjs`, in the session scratchpad).

Owner:
- "The movement visually was not very smooth. There were definitely moments where the guest seemed to be moving in
  30fps, or teleporting around. The nameplate also seemed to skip around a lot at times, either way it was not smooth
  visually."
- "The guest claimed they had to parry earlier than normal to get the timing off. They claimed the ping seemed more
  noticeable compared to playing on regular Seamless Coop. I noticed they when they got hit it was significantly
  more delayed than playing on Seamless Coop."

## Goal

- The other player's character (and our nameplate dot, drawn from the same position) moves smoothly on foot and on
  Torrent: no stop-then-double-step frames, and fewer false snaps to the target while riding (the floor's model ends
  them on foot, not at Torrent's 16 m/s: see Implementation notes, deviation 1; a riding fix is a later spec).
- The cost is about 12-17 ms more display lag of the other player, still about 80 ms below vanilla timing (owner
  decision 1).
- The next run measures the delay complaint (hits, parries, the boss's animation lead) on one shared clock, and says
  whether our own per-frame work causes any of the 30-36 ms frames.

## What is true today

Movement (settled, high confidence)
- How the game moves a remote player (static, 2.7.2.0): each frame the receiver drains its queue and applies only the
  newest sample, once (`0x1403D6940` calls `0x1403D62B0`; return site `0x1403D6A02`). The chase velocity is the error
  divided by 1.05 x the time since the last applied sample. That time is the manipulator's field +0x148: frame dt
  added up in `0x1403D5AA0`, set to 0 at `0x1403D6C7E` after an apply. It jumps straight to the target (+0x120) when
  that time is 0 or less, over 2 s, or the implied speed is over 20 m/s; a distance under 0.001 means no movement.
  The turn value +0x110 = turn delta / time. Constants read with peek: 0.067, 1.05, 20.0, 2.0, 0.001.
- Within the manipulator's functions +0x148 is read only in `0x1403D62B0` and written only in `0x1403D5AA0` and
  `0x1403D6C7E`. Between `0x1403D6A02` and `0x1403D6C7E` the manipulator is passed to no callee.
- The game was built for about 12 samples/s (the 0.067 s timer). Our `fast_sync` (live switch 25) sends the player
  sync 0x01 every frame (76 B, about 59/s each way). At 60/s each frame covers 95 % of the new step in that same
  frame, so arrival jitter shows 1:1: a frame with no sample is a stop; then about 0.95 of a step, then about a double
  step; on Torrent two steps in one frame-time exceed 20 m/s, so the game snaps to the target.
- Logs at 8 ms ticks: step CV median 0.71 for the guest seen on the host (127 windows), max step 4.5x the mean (about
  19 m/s in one frame, a catch-up, not real motion); the host seen on the guest 0.63. Riding: CV about 1.0-1.1, max
  step about 8x the mean. The one clean 33 ms-tick moving window: CV 0.47 (33 ms ticks pair the samples, acting as a
  2-frame time base).
- Model (judge's own): build 21 with 20 ms jitter: CV 0.59, 14.6 % short frames, 548 snaps per minute at 10 m/s.
  Time base floored at 2 frames: CV 0.19, 0.5 % short frames, 0-1 snaps, about 12-17 ms more lag. Vanilla timing: lag
  183 ms, CV 0.55.
- The nameplate is our own dot (`features/native_nameplates.rs`), drawn from the same physics position: it skips the
  same way.

The delay complaint (high confidence that our transport is not the cause)
- Game-link round trip from the minimum one-way delays: 76 ms (the side channel: 79 ms). One-way at 8 ms ticks:
  minimum 38 ms, median 59 ms (host to guest) and 74 ms (guest to host); at 33 ms ticks medians 96-101 ms. So
  `quick_net_tick` (switch 48) already takes 25-40 ms off each direction.
- Relay 0 in every window (793 host, 721 guest); queued 0 in 789 of 793 host windows and all guest windows; sends are
  unreliable (send type 0, no Nagle); our side channel is about 1 KB/s.
- Left, unmeasured: who decides the hit and the parry, the enemy's animation lead on the guest (enemy sync 0x04 stays
  at 12/s, gated by the game's 67 ms timer at `0x140CB1360` reading CSSessionManager +0x1CC), the pair's ping on
  Seamless evenings. The stutter above probably adds to the "more delayed" feel.

Secondary (live): link gaps of 100-270 ms at 8 ms ticks cluster around world resets and loads (17 of 18 on the host,
9 of 13 on the guest), while the players are seated: low impact.

## Decisions

From the judge's design, kept
- Floor the game's own time field +0x148 at the per-frame apply to 2 frames of this game's nominal frame time. No
  character position is written; the game zeroes the field itself right after.
- Fixed, not adaptive (an adaptive floor adds lag exactly when the link is bad).
- `fast_sync` and `quick_net_tick` stay on; the transport is not changed.
- Probes under the existing `net_watch` (21).

Changed by this plan
1. **The frame count is a second on/off switch, not a number.** The live switch file is `name = on|off` only
   (`solo_rules.rs`, about line 3112); a numeric value would change its format. `smooth_partner_more` (default off)
   makes the floor 3 frames instead of 2, enough for the owner's phase c. A wider range is a later change if the data
   asks for it.
2. **The clock ping uses two new progress kinds** (36 and 37). Progress words are resent 4 more times
   (`PROGRESS_RESENDS`); the receiver drops repeats by sequence, and the minimum-round-trip sample is the one used, so
   a late resend can only give a longer round trip, never a wrong offset.

## Research before code (read-only, results go in PORT item 110)

1. **Who applies the turn value +0x110.** The chase `0x1403D6720` does not read it; look in the update's other
   branches and the vtable +0xD8 path. If it stops at its target, the entry floor covers turning too. If it does not
   stop, floor only the position branch: a register-level, relocation-safe hook at `0x1403D659B` (its stolen bytes
   would include a jae) instead of the entry write. Stop and report before writing A if neither is safe.
2. **The jump-to-target counter's site** `0x1403D6A02`: the 14 bytes there are two rip-free movs; confirm that no
   jump lands inside `0x1403D6A03`..`0x1403D6A10` (whole-image scan). If one does, drop the counter (B1's other
   fields stay).
3. **The guest-only message 0x02** (8 B, 100-215/s since build 19, bursts to about 390/s): name its sender.
4. **Animation ids for B3:** where the SDK charts a character's current animation id and its elapsed time (the
   time-act module); if not charted, find them read-only.

## Changes

### `crates/unseamless-core/src/motion.rs` (new; `pub mod motion;`)

```rust
/// The time base the game's chase should use (pure): `t` unchanged when it is <= 0 or > 2 s (the game's own snap
/// rules), else max(t, frames x nominal), with nominal = the frame-dt EWMA clamped to [1/60, 1/30].
pub fn chase_time(t: f32, dt_ewma: f32, frames: u8) -> f32
pub fn dt_ewma(prev: f32, dt: f32) -> f32   // alpha 0.1; NaN/inf/<=0 dt ignored
```

`frames == 0` returns `t` (off).

A chase model for the tests, in our own words (`motion::model`): a sender at 60/s on 8 ms ticks with 0-20 ms
jitter, sender and receiver drops, holes of 67 and 200 ms, at 6, 10 and 16 m/s; a receiver that applies the newest
sample once per frame with velocity = error / (1.05 x time) and the 0 / 2 s / 20 m/s snap rules.

### `crates/unseamless-coop/src/partner_motion.rs`

- `CHASE_OFFSET = 0x1403D62B0 - base`, `CHASE_PROLOGUE` = the 15 bytes `48 8B C4 48 89 58 10 48 89 70 18 55 57 41
  56` (no relative operand). A byte-checked jmp-back hook (registers read, one field written).
- In the hook, act only when all hold:
  - `[rsp]` = `base + 0x3D6A02` (the per-frame apply; the second caller, `0x1403D6E1C` in `0x1403D6DC0`, is left
    alone);
  - the lobby is Host or Client with protocol 6;
  - the owner `[rcx+0xA8]` is a player ChrSet entry other than the main player, at load status 4 and active;
  - `smooth_partner` is on.
  Then `[rcx+0x148] = chase_time([rcx+0x148], ewma, if smooth_partner_more {3} else {2})`, written only when it
  changed.
- The frame-dt EWMA is updated once per frame in `tick()` from this game's frame time.
- Counters for B1 (game thread only): applies, time-at-apply buckets (1, 2, 3+ frames), floors written.
- B1's jump counter: if research 2 passes, `CHASE_DONE_OFFSET = 0x1403D6A02 - base` with its 14 bytes as
  `CHASE_DONE_PROLOGUE`, a log-only jmp-back hook that compares the manipulator's position with +0x120 and counts a
  jump to target. Under `net_watch`.
- The 5 s window line gains: applies/s, the time-at-apply histogram, floors used, the dt EWMA, the switch state and
  frames, jumps to target.
- `catch_unwind` around the hook body; a panic leaves the field as the game wrote it.

### `crates/unseamless-coop/src/net_watch.rs`

- B2, the side-channel clock: every 10 s in a session, `KIND_TIME_PING = 36` with t1 (this game's monotonic ms); the
  receiver answers `KIND_TIME_PONG = 37` with t1 and t2; the sender takes t3 and keeps the sample with the smallest
  round trip of the last 60 s. Line every 60 s: offset and round trip of that sample. `pub fn peer_clock_offset()`
  for B3.
- B4, frame attribution: our own game-thread module time per frame (the existing per-module timers summed); per 2 s
  window the count of frames where ours was over 4 ms and the maximum, added to the existing `frame(s) of 25 ms or
  more` line.
- B6 (secondary): around each world reset (5 s before to 5 s after), the network thread's longest tick gap and the
  game thread's queued-send count, one line per reset.
- Network-thread counters use `try_lock`; never a per-packet line.

### `crates/unseamless-coop/src/boss_rules.rs` and `partner_motion.rs` (B3, event stamps, under `net_watch`)

On the shared clock (this game's time plus `peer_clock_offset()` when known), at most 4 lines a second, 600 a
session:
- this game's player: each HP drop (amount) and the start of a guard or parry animation (id);
- the other player as read here: each HP drop and each animation id change;
- while a boss fight is on: each boss animation id change, with the animation's elapsed time at first sight.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `SmoothPartner` (125) and `SmoothPartnerMore` (126); `LIVE_NAMES`:
  - `("smooth_partner", "the other player's character follows its updates smoothly: the game's chase uses at least two frames as its time base (partner_motion.rs)")`
  - `("smooth_partner_more", "with smooth_partner on: three frames instead of two (a little more lag, smoother on a jittery link) (partner_motion.rs)")`
- `LIVE_ON`: `true`, `false`. Stamp `[defaults 2026-12-06c]`. `pub fn live_smooth_partner()`,
  `live_smooth_partner_more()`.

### `scripts/port/check-source.cjs`

- `CHASE_PROLOGUE` and `CHASE_DONE_PROLOGUE` are found by name (as today).

### `docs/PORT-2.7.2.0.md`

- Item 110: the chase rule (fields, constants, the two callers, the zeroing), the research answers (turn value, the
  0x1403D6A02 scan, 0x02's sender, the animation fields), the model's numbers.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `smooth_partner` | 125 | on | behaviour | the game's own time base, as in build 21 |
| `smooth_partner_more` | 126 | off | behaviour | 2 frames (on: 3 frames) |

Stamp: `[defaults 2026-12-06c]`. B1-B4 and B6 are under `net_watch` (21, on).

## Log lines

- `partner_motion: the chase hooked at {site:#x} (two-frame time base: {on|off})` / `log::warn!` `... the chase reads differently at {site:#x} — not hooked (movement as the game does it)`
- the 5 s window line gains `; applies {n}/s, at 1/2/3+ frames {a}/{b}/{c}, floors {f}, dt {ms:.1} ms, smooth {on|off} {2|3}, snaps {j}`
- `net: clock — the other game reads {offset:+} ms from this one (round trip {rtt} ms, best of {n})` (every 60 s)
- `net: event {t} ms (shared clock) — {own|partner|boss} {hp -N | anim A (elapsed E ms) | guard A}` (B3, capped)
- the slow-frame line gains `; ours over 4 ms in {k} frame(s), longest {ms} ms`
- `net: around world reset {why}: longest network tick gap {ms} ms, longest packet gap {ms} ms, queued sends {n}` (B6;
  the packet gap added by review fix 3)

## Failure paths (what the player sees)

- A prologue mismatch: no hook; movement as in build 21 (one warn line).
- The turn value does not stop at its target and the position-only hook cannot be made safe: A is not built; B
  ships alone (research step 1 decides before code).
- The floor adds lag the owner does not like: `smooth_partner` off live; or 2 frames instead of 3.
- A real snap (a respawn, a warp) is never delayed: times over 2 s and <= 0 are left alone, and speeds over 20 m/s
  still snap.

## Tests

`unseamless_core::motion::tests`
- `chase_time_leaves_zero_negative_and_over_two_seconds_alone`
- `chase_time_floors_to_two_frames_and_clamps_the_frame_time` (an EWMA of 1/144 floors to 2/60; of 1/20 to 2/30)
- `twelve_per_second_input_is_untouched` (t = 0.083 > 2 frames)
- `frames_zero_is_off`
- `dt_ewma_ignores_nan_and_spikes_slowly`
- `a_sixty_per_second_chase_is_smooth_with_the_floor`: on the model, at 6 / 10 / 16 m/s with 0-20 ms jitter, drops
  and the 67 / 200 ms holes: step CV <= 0.25, no short frames while moving, no snaps at 10 m/s, added mean lag <= 25
  ms over the unfloored chase.
- `the_unfloored_model_reproduces_build_21` (CV above 0.5 with 20 ms jitter), so the model is checked against the
  logs.

`solo_rules::live_default_tests`: both switches at 125 / 126 (on / off); stamp `[defaults 2026-12-06c]`.

## One-run proof

SEAMLESS-TEST-8, owner test (live switches only; owner decision 2):

| phase | switches | length |
| --- | --- | --- |
| a | `smooth_partner` off | 2 min |
| b | `smooth_partner` on (2 frames) | 2 min |
| c | `smooth_partner_more` on (3 frames) | 2 min |
| d | `fast_sync` and `quick_net_tick` off (vanilla timing), `smooth_partner` off | 2 min |

Each phase on foot and on Torrent, with one fight (a boss or a tough enemy) in b and d.

Pass:
- step CV <= 0.3 on foot in b (partner_motion window lines);
- riding: fewer snaps in b than in a, and fewer again in c (the model: about 700-800 a minute in a, 300-400 in b,
  180-250 in c at 16 m/s with jitter; none is not expected, deviation 1);
- B3's partner display delay (the other player's HP drop here minus its HP drop on its own game) lower in b than in d;
- the owner says the movement looks smooth.

Disproven by: phase b with CV still above 0.5 and `floors` > 0 (the floor is not the lever), or riding snaps in b not
below those in a with `floors` > 0 (then the horse's own update rate: read its omission mode next). Riding snaps in b
that are fewer than in a but not none are what the model predicts: the next step is the drain-loop time base
(deviation 1), not the omission mode.

## PORT item

- Item 110 (above).

## Not doing / still unknown

Not doing
- No transport change (no queueing, Nagle or relay problem exists).
- No faster enemy sync (owner decision 4: not until B3 shows the guest's copy of the enemy lags or skips ahead; a
  separate static study first).
- No adaptive floor.

Still unknown
- Who decides an enemy's hit on the guest and the guest's parry, and whether the guest's copy of the enemy starts
  its animation late or skipped ahead (B3).
- What Seamless does with sync rate, tick and smoothing (Themida-packed, never measured), and this pair's ping on
  Seamless evenings.
- Why the horse steps reach 1.3-1.5 m: false snaps only, or a reduced horse update rate on top (B1 while riding).
- Whether the guest's 30-36 ms frames are ours (B4). The slow OS memory checks (spec 13, item 2) are one candidate.
- Why the sender makes no Steam send for 100-270 ms around world resets (B6).

## Implementation notes

Built 2026-12-06 in the spec's own copy of the tree (NOT run in game; gates: workspace tests, both clippy runs, the
release build, `check-source.cjs` exit 0 with `CHASE_PROLOGUE` and `CHASE_DONE_PROLOGUE` "matches", Cargo.lock
unchanged). PORT item 110 (after 108; the plan's table; the merge keeps or renumbers it).

Research answers (details in the PORT item)
- 1 (turn value): the turn applier `0x1403D6150` stops at its target (it applies the remaining yaw and zeroes +0x110
  when the frame's step would pass it). The entry floor (A) was built; the position-only hook at `0x1403D659B` was not.
- 2 (`0x1403D6A02`): two rip-free movs; a whole-image scan finds no jump, call, rva or absolute value landing in
  `0x1403D6A03`..`0x1403D6A0F`. The snap counter (B1) was built.
- 3 (message 0x02): sent by `0x1404E0220`, a guest-side per-frame round-robin over the character sets (at most
  [+0x1430] characters a frame) that sends each character's 8-byte id through WorldChrMan's send helper `0x14050BB40`.
  Not player movement; not changed.
- 4 (animations): the SDK's `CSChrTimeActModule` (ring of 10 entries, `read_idx` = the last one played or updated: id
  and play time). Guard and parry ids are not charted (see deviation 4).

Deviations (the code's facts or the model's results won; the spec's intent kept)
1. **Riding is only partly fixed, by the model.** The model (`motion::model`, as the spec describes it) agrees with the
   judge on foot (10 m/s, 20 ms jitter: build 21 about 520 snaps a minute, two frames CV about 0.25, 0-2 snaps), but at
   Torrent speed a fixed floor cannot end the snaps: two samples read in one frame right after a frame with one carry
   the floor's own lag plus two steps over the floor's time (1.55 x the speed with two frames, 1.38 x with three), over
   20 m/s at 16 m/s. 16 m/s with jitter: build 21 700-800 snaps a minute, two frames 300-400, three frames 180-250;
   13 m/s: three frames end them. The tests say so instead of the spec's "no snaps" for riding:
   `a_sixty_per_second_chase_is_smooth_with_the_floor` runs 6 and 10 m/s with CV <= 0.3 (the live pass; the spec's
   test said 0.25, the model gives 0.18-0.27), short frames <= 2 %, no snap outside the holes at 6 m/s and at most one in
   fifty of the game's own at 10 m/s, added lag <= 25 ms; `riding_snaps_are_fewer_with_the_floor_and_end_at_thirteen_
   with_three_frames` pins the riding numbers. A fix for riding would add the samples drained in the apply's frame to
   the time base, which needs a hook inside the drain loop (relative jumps and calls in its bytes): not built, to be
   planned once B1's live snap counts while riding are in. For the test: expect fewer riding snaps in b than in a, not
   none, and fewer still in c.
2. **The floor is written only for a character updated every frame.** `0x1403D5AA0`'s third branch divides the frame
   time by the ChrIns' omission mode (+0xB4) before it adds it to +0x148, so a floor in whole frames would be too long
   there. The hook writes only when +0xB4 reads 0 (`partner_full_update`, on, keeps every remote player there; build
   21's logs show mode 0 in every window). The counters count every apply of another player.
3. **The clock (B2).** Wall-clock ms (the logs' time stamps), not monotonic: the offset is meant to align the two logs;
   the round trip is taken on the monotonic clock. Every game pings (with `net_watch` on) and every game answers
   (whatever its switches say); the ping carries a per-run nonce so a pong to another game's ping is ignored (three
   players), and the pong says whether the answering game hosts, so a guest knows which sample is the host's. The
   shared clock is the host's (the host: its own; a guest: its own plus the host's best offset; before one the line says
   "own clock"). Mixed builds: build 21 logs `unknown progress kind 36` once per ping, so while one player of the session's
   roster has left 3 pings unanswered (no ping or pong ever came from it: kept per player, review fix 5) a game pings
   only every 5 minutes, even when another player answers. The clock line names the other game's tag (and "the
   host").
4. **Event stamps (B3).** Guard and parry animation ids are not charted, so this player's and the other player's
   animation changes are logged while a boss fight is on (that includes every guard and parry) and, outside boss
   fights, within 10 s after an HP drop of either player (a fight with a field enemy; review fix 6); HP drops are
   logged always (in a session). Not every animation change: a walk's would use up the session's lines in minutes.
   The budget: 4 lines a second, 600 a session (one cap line), at most 200 animation lines per boss fight, so one long
   fight does not use up the session's lines, and 200 outside boss fights a session. A session = the lobby Host or
   Client at protocol 6 with another player in the roster; the budget starts again after one (review fix 7). The bosses come from `boss_rules::
   fight_boss_handles` (new, the fight's own bar slots) through the game's handle lookup. Written in partner_motion.rs
   (the spec named boss_rules.rs and partner_motion.rs; boss_rules.rs only gained the accessor).
5. **Frame attribution (B4).** Ours = session_actions' timed module ticks on the game thread
   (`net_watch::game_step_took` sums them; the co-op thread's steps are not in it, review fix 1), not our hooks' time. The line also says how many of the frames over 4 ms were slow frames: `; ours over 4 ms in {k} frame(s)
   ({j} of the slow ones), longest {ms} ms`.
6. **Around world resets (B6).** The game's own queued-send count is not charted; Steam's queued packets per player
   (GetP2PSessionState, once a second for 5 s) stand in for it. The network tick gap is the network thread's own tick
   (a log-only hook on its per-tick sleep entry `0x14263C900`, review fix 3); the line also gives the longest gap
   between game packets read or sent (the receive and send hooks): `net: around world reset {why}: longest network
   tick gap {ms} ms, longest packet gap {ms} ms, queued sends {n}`. Gaps are kept as the longest per second of the
   last 16 s (review fix 2). `net_watch::world_reset_seen` takes the reset's reason now (instant_join passes its
   `why`). At most 60 lines.
7. **Switch positions in this copy.** `smooth_partner` = 124 and `smooth_partner_more` = 125 here (right after
   `revive_players`, 126 entries, stamp `[defaults 2026-12-06b]`); the plan's 125/126 and `[defaults 2026-12-06c]` come
   with spec 03's switch in the merge. `smooth_partner_more`'s description says "starts OFF" (the defaults test).
8. The snap counter (CHASE_DONE) runs only with `net_watch` on; the 5 s window line is still written only while the
   other player moved more than 1 m (its chase counters start again either way).

Review fixes (2026-12-06, after two reviews of the build; NOT run in game; the reviewers' findings checked in the
code first)
1. **B4 counted the co-op thread.** `step_took` added every step to this frame's own time, also the co-op thread's
   Steam lobby steps (`coop.rs`: the side channel setup, the lobby exchange, the build read and check, the link status),
   which cost the game thread nothing; and the sum built up while `net_watch` was off. Now only
   `net_watch::game_step_took` (called by session_actions' `timed`, which runs only with `net_watch` on) adds to it;
   `step_took` is the slow-step line only; switching `net_watch` off clears the sum. Test
   `only_the_game_threads_module_ticks_count_as_ours`.
2. **B6 lost the hole it is for.** Gaps of 30 ms or more went into a ring of 64, but every world reset puts the network
   thread back on 33 ms ticks for the 10 s settle time (about 30 such gaps a second), so the ring kept only the last
   2 s and the line, written 5 s after the reset, missed a hole at the reset. Now every gap goes into the longest per
   second of the last 16 s (`GapBuckets`), read over the 10 s around the reset plus the gap still open. Test
   `the_gaps_around_a_reset_keep_the_hole_through_the_slow_ticks_after_it`.
3. **"Network tick gap" was a packet gap.** It could not tell a stalled network thread from a game thread with nothing
   to send. Research (static, read-only): `0x14263C900`, the per-tick sleep the tick `0x14263F180` calls (the sleep of
   `[mgr+0x6C]` ms, then the receive drain), is referenced only by the manager's vtable `0x14327C238` slot +0x80 (and its
   unwind entry); a whole-image scan finds no jump, call, rva or absolute value landing in its first 15 bytes, three
   rip-free movs (`NET_TICK_ENTRY_PROLOGUE`, check-source "matches"). A log-only jmp-back hook there notes the gap
   between two entries per manager (`rcx`; a second manager never shortens the first one's gaps), one clock read and a
   try_lock on the network thread. The line names both gaps. Test `each_network_manager_has_its_own_tick_gaps`. A
   prologue that differs: one warn line, the tick gap reads "?".
4. **The spec's riding pass line contradicted the model.** Goal, Pass and Disproven above now say: fewer riding snaps
   in b than in a, fewer again in c; disproven only if b is not below a.
5. **One answering player kept the pings at 10 s for a build 21 player.** `heard` was one flag for the session. Now the
   pinging game keeps the players it heard a ping or pong from and the pings each other player of the roster left
   unanswered (`motion::clock::silent_tries`); one silent player after 3 pings = every 5 minutes. The roster is read at
   most once a second, only when a ping could be due. Test `one_silent_player_quiets_the_pings_even_when_another_answers`.
6. **The other player's animations only in boss fights.** Now also outside boss fights, within 10 s after an HP drop
   of either player (`motion::anim_kind`, `COMBAT_WINDOW_MS`), under their own 200 a session (`FIELD_ANIMS_MAX`), so
   a tough field enemy's fight is measured and walking does not use up the session's lines. Test
   `animations_outside_boss_fights_are_logged_only_near_a_hit` and the budget test.
7. **The event budget was per process.** Now `Events` starts again when the session with another player ends (lobby
   not Host/Client at protocol 6, or no other player in the roster: a guest's F10 empties the host's roster), so the
   Margit fight after a rejoin is logged. Test `a_new_session_gets_a_new_event_budget`.
8. **The window line's chase fields mixed players.** Applies, the time-base buckets, floors and snaps now count only
   the other player the line follows (`REMOTES[0]`, the same pick as `partner_position`); the floor is still written
   for every other player. Test `the_window_line_counts_only_the_partner_it_follows`.
9. **The PORT item read "NaN."** Numbered 110, as the plan's table says.

Still open (need a live run or an owner decision)
- Riding: a fixed floor cannot end Torrent's false snaps (deviation 1). The fix that would (the samples drained in the
  apply's frame added to the time base) needs a hook inside the drain loop `0x1403D69A0`..`0x1403D69E7`, whose bytes
  hold relative jumps and calls, or a time stamp in the samples themselves: a new research step and plan, after
  SEAMLESS-TEST-8's riding snap counts (b against a and c).
- Guard and parry animation ids (the player's TAE ids) are not charted: B3 logs every animation change in fights and
  combat windows instead. Charting them needs a read of the player's animation data, worth it only if the next run's
  lines cannot be read without it.
- The game's own queued-send count is not charted (Steam's queue stands in; the tick gap now answers whether the
  network thread stalled).
- Whether the floor feels smooth, the riding numbers, the delay figures and every probe: only SEAMLESS-TEST-8 can say.

### Merge into the repo (2026-12-06)

Merged with specs 03-13 in spec order (static: built and unit-tested, NOT run in game). Final live switch indices:
`smooth_partner` 125 (on), `smooth_partner_more` 126 (off); stamp letter `c` (the file carries only the batch's last
stamp, `[defaults 2026-12-06m]`, 145 entries). PORT item 110. Switch test:
`the_smooth_partner_switches_sit_after_horse_origin_probe` (renamed from `..._after_revive_players`; adjacency to spec
03's `horse_origin_probe`; its end and stamp pins removed); the table's end (145 entries) and the stamp `[defaults
2026-12-06m]` are pinned only by spec 06's `melina_share_guest_first_sits_after_os_check_budget`. boss_rules.rs,
flag_sync.rs, session_actions.rs and net_watch.rs are shared with later specs; they merged without conflicts (net_watch:
spec 13's item 5 section follows `game_step_took`). Progress kinds 36/37 are this spec's alone (34 = spec 11, 35 = spec
06).


### Build 22 review fix (2026-12-06, static, NOT run in game)

- Found: B3's session was `SESSION_OK && ROSTER_OTHERS`, and `SESSION_OK` needs protocol 6, which a reload inside the
  session leaves for the whole load (death respawn, travel, cutscene transfer). So each load gave a new 600-line budget,
  a new field-anim allowance and a new cap line.
- Now `Events::session(ended, live)`: the session ends only when the lobby is no longer Host or Client (`IN_LOBBY`) or,
  in the world (protocol 6), the roster has no other player. A load inside it logs nothing, keeps the budget and the
  fight, and the HP and animation values are read again after it.
- Test `a_load_inside_the_session_keeps_the_event_budget`; `a_new_session_gets_a_new_event_budget` uses the new
  arguments. PORT item 110.
