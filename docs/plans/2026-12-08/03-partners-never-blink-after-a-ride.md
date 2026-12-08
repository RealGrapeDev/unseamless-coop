# 03 - A partner never blinks in and out after a ride: ride-end resync, a flip safety net, horses off the enemy floor

Date: 2026-12-08 (plan). Game: ELDEN RING 2.7.2.0. Paths relative to the repo root. Nothing built or run. Evidence
labels as in 01. Logs and clock as in 01.

Source: the phasing judge (report 2, medium confidence: the episodes and their trigger are certain, the mechanism is
not). Research comes first; the fix is chosen by it.

Owner: "The guest at times experienced the host phasing in and out of existence at times. The host also experienced
this with the guest as well."

## Goal

- A partner's character never flickers between two places on the other screen.
- If it still happens for a reason not yet known, it ends within about 2.5 s (one short re-sync) instead of 25 s, and the
  log names the moving field.

## What is true today

Two episodes, one each way (live)
- In each, the other player's copy flipped between two places about 33 m apart on almost every frame, and the game's
  chase snapped it back about every second apply. Each lasted about 25 s and ended at the next load.
- A, the guest sees the host flicker: it began when the host's Torrent ride ended at the Stormhill Shack grace (the host's
  0x12 "ride end"; the guest's horse copy of the host went to backread at about 08:13:14.8). The guest's partner_motion
  window ending 08:13:18.96 (guest local) has 194 origin shifts, 122 snaps, 48 chase applies a second. Ended at the host's
  travel load (08:13:39-46).
- B, the host sees the guest flicker: the guest's ride ended entering Stormveil (m10, where Torrent is not allowed). The
  host read the ride end at 08:15:37.39 and 37.72; its horse copy of the guest was still active, changed block to
  0xa000000 at 38.20 and went to backread at 38.22. Host windows: ending 08:15:38.05, 22 shifts, 36 snaps; ending
  08:15:43.06, 276 shifts in 291 frames, 138 snaps, 54 chase applies a second. Ended at the host's travel (load 08:16:03).
- Across every log on this PC only these three windows have 3 or more shifts; every other window has at most 2.

Common to both
- The copy was a remote rider whose ride had just ended on the viewing game. Its horse copy exists only because
  `horse_watch` summons it (vanilla has no remote Torrent).
- The rider copy's four block words disagree (A: block 0x3c292600 / override 0x3c0a0902 / origin-override 0x3c292600 /
  origin 0x3c2a2600; B: 0x3c292600 / 0xa000000 / 0x3c292600 / 0xa000000; the horse copy's words are the mirror image).
- In B the horse copy, frozen in backread, was re-based by exactly its chunk_position change D = (8, 0, 32), about 33 m;
  the rider copy read about 2xD from the players' real spot. Leading mechanism (b): the rider copy's frame (chunk_position,
  from its block words) flips between the m60 and m10 values after the ride end, each flip re-bases its position and the
  chase snaps it back. Lead (a), a ride link dragging the rider to the stashed horse, fits less well.
- Not the cause: the draw flag, alpha, player-set status, show_players, world_mirror, draw_watch, packet 0x60, the
  update-omission mode, culling, despawn, the network link.
- The same ride-end signals did NOT flip in the control cases (13:00, 13:15, 08:14:51, 08:15:25): an extra condition is
  unknown.
- New in build 24: remote horse copies also get the 60/s 0x04 sync and the enemy floor (`on_enemy_apply` skips only player
  copies; the host log shows the guest's horse at "0x04 every 17 ms"). Not shown to cause the flips, but new with them.
- PORT item 109 (build 21, the rider "spazzing" on Torrent) is the same family.

## Decisions

1. **Research picks F1 or F2**; F3 and F4 are built either way. All changes are local to the viewing game: no wire
   change, never a position write.
2. **F1 (lead b, preferred):** when a remote rider's ride ends on this game, its four block words are set to the block of
   its latest network sample through the game's own block-change step; the same when a remote player copy's words
   disagree with that sample for more than about 5 frames.
3. **F2 (lead a):** in the frame of the ride end, finish the ride on the rider copy through the game's own ride-end step
   and put the horse copy `horse_watch` summoned back into backread through the game's own path (only horses it summoned).
4. **F3, the safety net:** a flip detector for every remote player copy; at 6 counted frames in 0.5 s it runs the F1/F2
   correction once; if still flipping 2 s later it removes the copy through the game's own remote-player removal and
   lets `rebuild_players`' join wait bring it back (owner decision 1: allowed, default yes; one short blink of about
   1 s, message "<name> was re-synced"). Once per copy per 30 s, at most 3 a session.
   **Guards (plan check concern 6):** the rebuild (never the F1/F2 correction, which writes no pointer) waits while any of
   these holds, re-checked each frame, and is dropped with a line after 30 s of waiting (the flicker then ends at the next
   load, as build 24):
   - this game spectates that copy: `boss_rules::spectating()` names it, or spectate's camera target (`death_cam_target`,
     re-written to the copy every frame) points at it; also while this game's own death is held (`boss_rules::held()`)
     or in its own death restart (`own_death_restart()`);
   - a boss fight is on here (`boss_rules::fight_on()`) or that copy's fresh place message says it fights, or the copy is
     a current boss target (boss_watch's target handles);
   - a cutscene plays here or ended under 1 s ago (`cutscene_watch::idle_for`), or this game or that member is loading
     (`world_load` busy, the member's entry status not 4), or a world reset or join rebuild is running;
   - the copy is mounted or its ride ended under 2 s ago and its horse copy is not yet in backread or gone (the ride end
     itself is F1/F2's moment, not F3's);
   - a sign summon is in flight (sign_watch's host tick summon or a guest request within 20 s, an NPC join pending), an
     item pop-up or a talk with that copy is open, or a follow offer / travel wait is up;
   - the copy is the target of any of our own per-copy state that holds its address (the guard list in research 3).
   Pure `motion::rebuild_guard(..) -> Option<Guard>` decides; each wait names the first guard that holds.
5. **F4:** remote horse copies leave build 24's enemy floor (and, if research 4 says so, the owner's 60/s enemy_sync
   send of its own horse): back to the timing that never flipped in builds 18-23.

## Research before code (read-only, results go in PORT item 145)

1. Who writes chunk_position (+0x80) and the block words (+0x30..+0x3C) on an existing remote copy (the 0x01 / 0x04
   receive conversion, the character block-change step), and whether a chunk_position change re-bases the physics
   position.
   - Yes -> lead (b): build F1 with the step found. If the step cannot be called safely, write the words at the moment
     the game's reader reads them (a hook at the reader's entry, the pattern `partner_full_update` uses at
     CalcOmissionLevel).
   - The per-frame mover is the ride module following the partner lookup `0x1404F0A60` to the horse -> lead (a): build F2.
   - Neither -> no F1 or F2 (switch 190 reserved, as 07c's rule); F3 and F4 plus the probes ship; F3's rebuild still ends
     the flicker in about 2.5 s.
2. The ride-end branch of `0x140478580` (0x12 with block -1): what it does to the rider copy (ride node state, physics
   attach, block words) and to the horse copy, and whether it assumes the horse copy is already in backread.
   - Leaves the rider half-detached while the horse copy is active (as in B): F2 runs it again once the horse copy goes
     to backread, or puts the horse copy away first. Complete: drop F2.
3. A safe single remote PlayerIns removal without a world reload (the member-leave path), and whether `rebuild_players`'
   join wait rebuilds right after it in-world (today it rebuilds only a member with no character). It also lists every
   holder of that copy's address or handle that outlives a removal, and the guard of decision 4 for each:
   - the game's: the death camera / spectate target (`death_cam_target`), the lock-on and enemy targets (AI target
     handles), a cutscene's actor list, the ride link (the horse copy's rider and the rider's ride node), the party /
     sign-summon state, a talk's partner, the in-area warp fade list (packet 0x60), NetChrSync's entry;
   - ours (grep of every module that stores a remote PlayerIns address or handle across frames): boss_rules (spectate,
     held death), spectate_hud, partner_motion's `REMOTES`, show_players, horse_watch, world_mirror, enemy_sync /
     combat_watch, revive_players, rebuild_players, talk_sync, melina_mirror, sign_watch.
   - For each: whether it re-reads by handle each frame (safe) or keeps the address (needs its guard or a reset hook in
     the removal step). A holder with neither: its guard is added to decision 4's list.
   - None safe: F3's second step becomes F3b (below) instead of a removal; switch 191 keeps its name and drives F3b.
   - F3b, the fallback (no removal): ask the copy's owner for a fresh full state of its character (the game's own full
     update, as `partner_full_update` forces at CalcOmissionLevel on the owner's side, requested over the existing pose
     channel's resend flag) and clear this game's chase target for that copy so the next sample is taken whole; same
     guards and limits as the rebuild. Only if the full-state request has no safe trigger either is 191 reserved (the
     flicker then ends at the next load, fully logged).
4. Whether the owner's game sends its own horse's 0x04 at 60/s because of build 24's enemy_sync timer hook
   (`0x140CB1360`).
   - Yes: F4 also leaves the own horse out of that hook. No: F4 covers the receive-side floor only.
5. The controls against episode A in the logs already on disk (the rider's words at 13:00 and 13:15 are both stale): a
   distinguishing field.
   - None found: F1's rule applies at every ride end, not only to "bad" ones.

## Changes

### `crates/unseamless-coop/src/horse_watch.rs`

- Ride-end detection (it already reads these fields): a 0x12 end read (hooked after the handler `0x140478580` returns),
  the rider's ride node ([[chr+0x190]+0xE8]+0x10, state at +0x50) leaving state 3, or its horse copy going to backread
  or inactive. On it: F1 or F2 (by research), and the ride-end probe line. The "went inactive again" check also logs
  when the riding state reads `?`.

### `crates/unseamless-coop/src/partner_motion.rs`

- F3 for every remote player copy, not only `REMOTES[0]`: count a frame when the copy steps more than 10 m while this
  game's own player steps less than 10 m (a real origin shift moves both). Trigger and limits as decision 4.
- The window line is also written when shifts are 5 or more or snaps 20 or more, whatever the distance moved (it hid the
  end of both episodes).

### `crates/unseamless-coop/src/partner_motion.rs` (`on_enemy_apply`) and `enemy_sync.rs` (its timer hook, if research 4 says so)

- F4: skip owners in WorldChrMan's summon-buddy set, or any handle equal to a player's PlayerGameData +0x950 horse.

### `crates/unseamless-core/src/motion.rs`

```rust
pub fn flip_frame(copy_step_m: f32, own_step_m: f32) -> bool
pub struct FlipWatch { .. }   // 6 frames in 0.5 s, re-check at 2 s, 30 s per copy, 3 a session
pub fn flip_action(w: &FlipWatch, now: Duration) -> FlipAction   // None | Correct | Rebuild | GiveUp
pub fn words_disagree(words: [u32; 4], sample_block: u32, frames: u32) -> bool
pub struct GuardInputs { .. }   // spectated, own_held, fight_here, copy_fights, boss_target, cutscene_idle_ms, loading,
                                // mounted_or_recent_ride, summon_in_flight, talk_or_popup, offer_up, holders_unsafe
pub fn rebuild_guard(g: &GuardInputs) -> Option<Guard>   // the first guard that holds, or None (rebuild may run)
pub fn rebuild_gives_up(waited: Duration) -> bool        // 30 s
```

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `CopyFlipWatch` (189, probe), `RideEndResync` (190), `CopyFlipRebuild` (191), `HorseCopyVanillaSync` (192);
  `LIVE_ON` `true`; stamp `"[defaults 2026-12-08c]"`. A switch stopped by research keeps its index with the text
  `"reserved: not built in build 25 (see PORT item 145)"`.

### `scripts/port/check-source.cjs`, `docs/PORT-2.7.2.0.md`

- Every prologue research names; item 145; item 109 gets a pointer.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `copy_flip_watch` | 189 | on | probe | no flip lines (the window rule of build 24) |
| `ride_end_resync` | 190 | on | behaviour (research-gated) | no correction at a ride end (build 24) |
| `copy_flip_rebuild` | 191 | on | behaviour (research-gated) | a flip is corrected once at most, never rebuilt |
| `horse_copy_vanilla_sync` | 192 | on | behaviour | remote horse copies keep build 24's enemy floor |

Stamp `[defaults 2026-12-08c]`.

## Log lines

Budget 60 a session, all from normal play.
- `copy_flip start`, once per episode per copy, at the first counted frame: the copy's handle; its positions,
  chunk_position and four block words on two consecutive frames (settles lead b); this game's own step; the ride node
  state; the partner the ride node points to (`0x1404F0A60`) and that horse's backread, +0x1C8, block words and position
  (settles lead a); the last 0x12 kind and its age; the chase target, snap flag and last apply time; the horse copy's
  last 0x04 age.
- `copy_flip` progress every 2 s (frames, shifts, snaps) and an end line (duration, what ended it: a load, a correction,
  a rebuild, by itself).
- `horse_watch: ride end of {who}` with the rider's and the horse's four block words, chunk_position, active and backread
  state and the horse's 0x04 rate.
- One line per F1/F2/F3/F4 action and whether the flipping stopped within 1 s.
- `copy_flip: rebuild of {who} waits - {guard}` (once per guard change), `... rebuild dropped after 30 s ({guard})`.

## Failure paths (what the player sees)

- No correction found by research: a flicker ends after about 2.5 s with "<name> was re-synced" (F3, or F3b's fresh
  full state), or at the next load if research 3 and F3b both fail (as build 24, now fully logged).
- A build 24 peer: its own view of us stays as build 24 until it updates; our view of it is fixed.

## Tests

`unseamless_core::motion::tests`: `an_origin_shift_that_moves_both_is_not_a_flip`, `six_flips_in_half_a_second_trigger`,
`a_rebuild_only_after_a_failed_correction`, `rebuild_limits_per_copy_and_session`, `disagreeing_words_need_5_frames`,
`no_rebuild_while_spectating_held_fighting_in_a_cutscene_loading_riding_or_summoning`, `a_rebuild_waits_then_gives_up_at_30_s`.
`solo_rules::live_default_tests`: 189-192 on, stamp `[defaults 2026-12-08c]`, end pinned at 192.

## Proof from normal play (no test sheet)

Any ride that ends near a grace or at a no-Torrent area: the ride-end line, and either no flip line or a flip start line
followed within 1 s by a correction line that says it stopped. A flip that the testers notice now has its start and end
lines with the moving fields.

## Still unknown

- Which game code moves the copy each frame (research 1 and the start line).
- The extra condition that turns a ride end into a flip (research 5 and the ride-end lines).
- How long each episode really lasted (the meter hid parts); whether these were exactly what the testers saw.
- What Seamless does at a remote ride end.

## Implementation notes

Built in the `phasing` copy (2026-12-08, NOT run in game). Research answers: PORT item 145. Where the spec and the code
disagreed, the code's facts won:

- Switch indices: appended after `crit_every_enemy` (184), so they are 185-188 in this copy, not 189-192 (positional;
  the merge renumbers them). The stamp is `[defaults 2026-12-08a]` (the task's), not `08c`. The test pins by adjacency
  and pins the end and the stamp (`phasing_switches_sit_after_kick_reopen`).
- Research 1 gave lead (a): F2 is built (`ride_end_resync`), F1 is not; `words_disagree` is F2's early trigger and a
  probe value instead.
- Research 2: no write to the horse copy (it goes to backread by itself); F2 is the game's own end request
  `0x1404751B0` on the rider's ride module.
- Ride ends are read by a hook on the 0x12 handler's entry (kept, handled on the next frame), not after it returns:
  the handler's end is only reached through its own branches. Kinds 4 (the end) and 6 (the dismount start, 5 -> 7)
  open a ride end; 3 (mount start) and 5 (mount finished, 3 -> 5: in the saddle) count as a mount (review fix: the
  first build counted 5 as an end, which would have ended every partner's ride on this game a second after mounting;
  test `a_mount_then_its_finish_is_never_a_ride_end`). Pure `motion::flip::RideEnds` keeps the open end per rider.
- Ride-end triggers: the 0x12 read (4 or 6), and a rider node seen dismounting (raw 7) with no end open (the message
  not read here). Not a trigger: the horse copy going to backread or inactive by itself, because that also happens
  while the owner still rides (horse_watch's "went inactive again" case); unlinking then would end a live ride. A flip
  that follows such a case is still corrected by F3's first step (`correct_ride_link`, horse parked).
- F2's timing (deviation from decision 3's "in the frame of the ride end"): 1 s after an end, 3 s after a dismount
  start (its animation runs on the copy in a rider state first), or sooner once the rider's block word disagrees with
  its horse's 5 frames running; never while the rider node is in the saddle (raw 5) of an active horse copy. In the
  ride-end frame a normal dismount is still in a rider state, and a kind 4 with both copies active is finished by the
  game's own update on the next frame, so an immediate request would only duplicate or cut short the game's own end.
- Lines: the ride-end line is written once per ride end (when one opens), with the horse's 0x04 apply rate (over 2 s)
  and its last apply age; the ride-end and resync lines have their own 40 a session, so ordinary dismounts never use up
  the 60 flip lines. A flip's end line names its cause: by the correction (no flip frame after it, with the 1 s look's
  "stopped" in the same line, as the correction's look falls on the end's frame) or by itself; a load writes its own
  line. enemy_sync's 5 s line counts the other players' horse applies left off the floor and kept on it (F4's receive
  side).
- F4's receive side keeps build 24's floor for a horse whose records come every frame (a build 24 peer's fast sync):
  the floor is left off only when the previous apply was 50 ms or more ago (`motion::flip::remote_horse_floor_off`,
  test `a_horse_sent_every_frame_keeps_the_floor`).
- Research 3: no safe removal. F3b examined on the spec's own test ("a safe trigger"): the full-state request has
  none (our pose channel has no resend flag, and the owner already updates its character every frame and sends at full
  rate), and the chase-target clear has none (its offset is not charted; its effect is what the game's chase snap
  already did every second apply in both episodes). So `copy_flip_rebuild` is reserved ("reserved: not built in build
  25 (see PORT item 145)"); the holder survey and the join-wait answer are in item 145.
  The Rebuild decision is a log line only. Not built: `GuardInputs`, `rebuild_guard`, `rebuild_gives_up` and their
  tests (`no_rebuild_while_...`, `a_rebuild_waits_then_gives_up_at_30_s`), the guard lines, and the player-visible
  "was re-synced" message. `flip_action` takes the session count as an argument (`session_used`).
- Research 4 said yes: F4 has a send side too (a hook at the 0x04 sender's per-character test `0x1404E2EBA`, the own
  horse left out of forced passes while its last record is under 67 ms old; pure rule `own_horse_skip`, tested). The
  receive side matches by the other players' PlayerGameData +0x950 handles only (not the summon-buddy set).
- The step-0 hook wrappers are not in this base: the hooks use ilhook directly, as the other modules do.
- The chase target's offset is not charted: the flip lines give the last chase apply's age, time base and snaps, and
  the horse's last 0x04 apply age, instead of the target.

## Build 25 merge

- Build 25 merge (2026-12-08): final switches 189 `copy_flip_watch`, 190 `ride_end_resync`, 191 `copy_flip_rebuild`
  (reserved), 192 `horse_copy_vanilla_sync`, stamp `[defaults 2026-12-08c]`, PORT item 145. Combination fix: the
  ride-message hook (horse_watch) and the own-horse hook (enemy_sync) go through spec 07's `hook::place_jmp_back`
  (the source-scan test `patch::tests::no_module_hooks_or_reads_code_bytes_outside_hook_and_patch` refused ilhook
  named directly).
