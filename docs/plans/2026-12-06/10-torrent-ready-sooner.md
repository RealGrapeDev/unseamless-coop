# 10 - The partner's Torrent shows sooner: the block owner answers a wanted list at once

Date: 2026-12-06. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: as in 01. Clock: the guest reads about 13.18 s ahead (host mount 0x12 sent at H 27:26.672, read at G 27:39.933;
guest 0x16 sent at G 27:39.966, read at H 27:26.864; one way about 0.08 s).

Source: the Torrent-flash judge (two investigators, one judge; dumpbin read-only, output in the session scratchpad).
Its probe lines are in spec 03 (`horse_origin_probe`); this spec changes behaviour only.

Owner: "Torrent is invisible for a brief moment before coming visible to both the host and guest."

## Goal

- On the guest, the host's summoned horse is shown about 0.15-0.35 s after the summon instead of 1.6-2.4 s.
- A remote horse that stays inactive while its rider rides gets the handshake nudged again, never forced ready.
- Each player's own Torrent fading in is the game's own fade (also in solo) and stays (owner decision 1).

## What is true today

Two separate things (high confidence)
1. **The partner's horse on the other player's game (ours, the long part).** horse_watch runs the game's own summon
   for the remote rider; the copy then stays inactive (not drawn, the rider floating) until the character-sync
   handshake marks it ready. On the guest, its wanted-characters list (0x16) goes out at once (`join_speed::sync_now`);
   the host owns the block and answers (0x17) only on its own 3 s timer: CSSessionManager +0x1D4, checked by
   `0x140CB1300`, consumed by the 0x17 sender `0x1404E1BA0`. So the guest waits 0-3 s plus a round trip: measured
   1.64-2.44 s, outliers 7.1 s and about 20 s. On the host, the host readies the guest's horse locally: 68-117 ms (the
   first time took 6.1 s, unexplained).
2. **Each summoned Torrent's own fade-in (vanilla).** The summon `0x14065ACB0` writes 0 to ChrIns +0x238 (the opacity
   keyframe multiplier and its previous copy) at `0x14065AE27`. Ordinary NPCs read 1.00 there; every horse read 0.00
   when it first showed (the host's own, the guest's own, the remote copy). That is the game's own fade-in.

The fully traced guest case (live)
- G:36130 the guest reads 0x12 and summons at 39.947; G:36142 sends 0x16; H:35320 the host reads it at 26.864;
  H:35443 the host's next 0x17 goes out at 28.246, on its cadence (25.243, 28.246, 31.330); G:36287 the guest reads it
  at 41.516; G:36303 the horse is active at 41.592.
- The host's 0x17 cadence is about 3.05 s (H:4412-5110); after a host `sync_now` one goes out off the cadence (H:34748,
  about 70 ms after a summon). In the whole session the host sent no 0x16 and the guest no 0x17.
- 0x03 is not a second gate: guest activations at 20:57.06 and 25:38.03 fall in read windows that hold 0x17 and no
  0x03. So making +0x1D4 due is enough.

Static (judge)
- The update order at `0x1404DF951`..`0x1404DF973`: `0x1404E3120`, then the `0x1404E2FF0` loop, then `0x1404E1BA0`,
  then the `0x1404E1960` loop. The 3 s and 5 s getters (`0x140CB1300`, `0x140CB1380`) both also need the 67 ms tick.
  `0x140CB7EB0` zeroes the tick and every timer that reached its period, on a tick, then adds dt: a written 3.0 is
  used on the next tick frame.

Outliers (live; their cause is spec 03's)
- Guest case 2: the inactive horse's block moved from 0x3c2a2500 to 0x3c0a0902 by 2 s; replies to the earlier list did
  not ready it; the reply to the next 204 B list did, at 19.67.
- Guest case 3: active at 38.03 after a jump of horse and rider to (-157.9,-4.6,367.0), inactive again with pending 5
  at 40.06, until the trip reload.

## Decisions

From the judge's design, kept (owner decision 2: `quick_wanted_reply` on)
- **A**: when this game reads a wanted list (0x16), it makes its own 0x17 reply due at once by writing CSSessionManager
  +0x1D4 = 3.0 (never +0x1D8), at most every 0.25 s; a deferred read is kept, never dropped. No content hash, no
  `sync_now`: answering early only moves the game's own reply forward. Cost: about one extra 0x17 (150-300 B) per list.
- **B**: the receiver nudges a summoned horse's handshake (`sync_now`) when the horse's block changes and at 0.5 s and
  2.0 s while it stays inactive, for at most 10 s. Never re-summon, never force readiness locally (that desyncs
  authority).
- No wire change; each side helps on its own.

Added by this plan
- B has its own switch `horse_sync_nudge` (the judge put it under `remote_horse_summon`), so it can be rolled back
  without losing the summon itself.

## Changes

### `crates/unseamless-coop/src/net_trace.rs`

- `gate_read` (about line 235): after the original read, if `is_wanted_list(len, kind)` (len != 0 and the low byte of
  kind is 0x16), call `join_speed::wanted_list_read()` inside `catch_unwind`. Outside the `net_watch` gate, like
  `is_cutscene_start`. It only sets an `AtomicBool` `REPLY_DUE`; it reads no buffer bytes.

### `crates/unseamless-coop/src/join_speed.rs`

- `pub fn wanted_list_read()`: sets `REPLY_DUE`.
- In `tick` (game thread) a new step `reply_due()`: when `REPLY_DUE` is set, the lobby is Host or Client, the switch is
  on, and `REPLY_MIN_GAP` (0.25 s) has passed since the last forced reply: clear the flag and call
  `make_reply_due(g)`, which writes only CSSessionManager +0x1D4 = 3.0. If the gap has not passed, the flag stays set.
- A pure `reply_step(due: bool, since_last: Option<Duration>) -> (write: bool, keep_due: bool)`.

### `crates/unseamless-coop/src/horse_watch.rs`

- Each `after` entry (the summoned horse) also keeps its last block and whether it has been active.
- While the horse is inactive (+0x1C8 bit 0x10 clear), the rider is pending 5 or riding, and less than 10 s have
  passed since the summon, with `horse_sync_nudge` on: `join_speed::sync_now()` at once when the horse's block_id
  changes, and again at 0.5 s and 2.0 s if still inactive. A pure `nudge_due(...)`.
- One line per horse: `summoned horse active after {ms} ms ({k} nudges)`.
- Built after spec 03 (the same file; spec 03's `CHECK_AT` 0.1 / 0.25 s checks time this).

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `QuickWantedReply` (137) and `HorseSyncNudge` (138); `LIVE_NAMES`:
  - `("quick_wanted_reply", "this game answers the other game's wanted-characters list at once instead of on its 3 s timer, so characters it owns (the partner's summoned horse, enemies) are shown sooner there (join_speed.rs, net_trace.rs)")`
  - `("horse_sync_nudge", "a summoned remote horse still not shown has its character handshake asked again when its block changes and at 0.5 s and 2 s (horse_watch.rs)")`
- `LIVE_ON`: two `true`. Stamp `[defaults 2026-12-06i]`.

### `docs/PORT-2.7.2.0.md`

- Item 116: the reply timer and its consumers, the update order, the summon's opacity write (vanilla fade), and a
  correction of run 39's explanation (the owner's reply side was the remaining wait).

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `quick_wanted_reply` | 137 | on | behaviour | the block owner answers on its own 3 s timer (build 21) |
| `horse_sync_nudge` | 138 | on | behaviour | no extra handshake asks for a summoned horse |

Stamp: `[defaults 2026-12-06i]`.

## Log lines

- `join_speed: a wanted-characters list was read — reply made due now (reply {n} this session; {off cadence: {g} ms
  after that sender's previous list | on its sender's cadence}; held {h} ms by the gap)`: the first 10 a session, then
  every reply to a list read off its sender's 5 s cadence (less than 4.5 s after that sender's previous list), at most
  300 a session (changed after review: a flat 30 ran out about 150 s in on the routine lists), and
  `join_speed: {n} wanted lists answered early this session` in the 30 s diag (every reply)
- `horse_watch: summoned horse {h:#x} active after {ms} ms ({k} nudges; ChrIns {c:#x})`, `{h}` the handle saved at the
  summon
- `horse_watch: summoned horse {h:#x} still not active after {ms} ms ({the rider's mount ended | watch time over | the
  rider left this game}; {k} nudges[; ChrIns {c:#x}]); no more asks`
- `horse_watch: summoned horse {h:#x} nudged ({block change {a:#x} -> {b:#x} | at {t} s}; ChrIns {c:#x})` (at most 50 a
  session)

## Failure paths (what the player sees)

- The early reply does not ready the horse (another gate): the horse shows on the old cadence, as in build 21; spec
  03's lines show the timers.
- Extra 0x17 traffic: at most 4 a second by the gap; it also makes every map character a guest newly wants (enemies,
  NPCs in host-owned blocks) ready up to 3 s sooner, and runs the 3 s job's other consumers (`0x1404E0220`,
  `0x140A112C0`) a little more often; they already run at every `sync_now`.
- A horse that never activates within 10 s: no more nudges; the rider shows as in build 21 (case 3 is spec 03's).

## Tests

- `net_trace::tests::a_wanted_list_read_is_recognised` (0x16 low byte, len 0 refused).
- `join_speed::tests::a_wanted_list_is_answered_at_once_but_not_more_than_every_quarter_second` (a deferred read is
  kept, not lost).
- `horse_watch::tests::a_summoned_horse_is_nudged_on_a_block_change_and_at_its_retries` (an active horse, an ended
  mount or 10 s stop it).
- `solo_rules::live_default_tests`: both switches at 137 / 138, on; stamp `[defaults 2026-12-06i]`.

## One-run proof

SEAMLESS-TEST-8:
1. The host whistles near the guest: on the guest, `summoned horse active after` 150-350 ms; on the host, an
   off-cadence 0x17 within a frame or a tick of each 0x16 it reads (seen as the `reply made due now` line marked off
   cadence, held 0 ms; the send itself is logged only inside a load's detail window).
2. The guest whistles: the host's view stays at 70-120 ms.
3. The owner sees only the short vanilla fade on both screens.

Disproven by: an early-reply line on the host followed by the guest's horse still taking over 1 s (then another gate
holds; spec 03's timer fields name it).

## PORT item

- Item 116 (above).

## Not doing / still unknown

Not doing
- No change to the vanilla fade of a summoned horse.
- No local readiness forcing, no re-summon.

Still unknown
- Host case 1 (6.1 s while the host owned every block and `sync_now` ran): possibly the host's menu or grace state, or
  the guest's repeated mount packets (spec 03's menu-state field).
- Why an inactive or just-activated remote horse moves to block 0x3c0a0902 with a large position jump (spec 03).
- How long the vanilla opacity fade lasts.
- Which thread runs the read hook (the design does not depend on it: an atomic flag).
- Whether the owner also meant their own horse on their own screen (if so, that part is vanilla).

## Implementation notes

Built 2026-12-06 in the spec's own working copy (the tree after specs 01-02; spec 03 was built at the same time in
another copy). Built, NOT run in game. Deviations from the text above (the code's facts win; the intent is kept):

- Switch indices and stamp: in this copy `quick_wanted_reply` and `horse_sync_nudge` are appended right after
  `revive_players` at 124 and 125 (126 entries), stamp `[defaults 2026-12-06b]`, as the batch's parallel build asks;
  the merge assigns the final indices (137 / 138 in the README's table) and the stamp (`[defaults 2026-12-06i]`).
  `revive_players`' test no longer pins the table's end and the stamp; the new test
  `the_torrent_switches_sit_after_revive_players` does (by adjacency to `revive_players`).
- horse_watch: the nudge state is a separate list (`State.nudges`, one `NudgeWatch` per summoned horse: rider, handle,
  summon time, last block, nudges, retries passed) instead of more fields on the `after` tuples, so spec 03's changes
  to `after` and `CHECK_AT` stay apart (the `after` entries also end at 5 s, the watch needs 10 s). A watch starts only
  when the summon itself went through (the `after` entry is pushed even when the game found no place).
- The pure decision is `nudge_due(elapsed, active, mounting, block_before, block_now, retries_done) -> NudgeStep`
  (Wait, Active, Ended, BlockChanged, Retry) with `retries_due(elapsed)`; a block change and a due retry in the same
  frame are one ask (every retry already due is used up by it). An unknown block (horse not found this frame) is no
  change. The watch also ends when the rider has left the player set (nothing of it is read again).
- "The rider is pending 5 or riding": pending = `[rider+0x18]+0x84` = 5 (as build 21 reads it); riding = the rider's
  ride node (`ride_node`, the read `resend_mount` uses on this game's own player) at state 3. Whether a remote rider's
  node reads 3 while riding is not verified; at worst a mount that already ended is watched until the 10 s cap (one
  more ask at most, at 2 s, and only while the horse is still inactive).
- Block: the SDK's `ChrIns::block_id` (+0x30), as `chr_state` reads it.
- Extra line: `horse_watch: summoned horse {h:#x} still not active after {ms} ms ({the rider's mount ended | watch time
  over}; {k} nudges); no more asks`, so a horse that never activates is visible (the disproof needs it). Result lines
  capped at 100 a session, nudge lines at 50 (`door_watch::take_line`).
- With `horse_sync_nudge` off the watch still runs and logs its result lines (log only); no ask is made.
- "The 30 s diag" does not exist as one place: join_speed logs `{n} wanted lists answered early this session` itself,
  every 30 s when the count changed.
- `reply_due` takes the flag with a swap and puts it back when the gap holds the read (a read set by the hook in
  between is never lost); out of a session or with the switch off a read is dropped, so a stale read never fires
  later. The step runs at the end of join_speed's `tick` (game thread).
- Static re-check (read-only, dumpbin, listings only in the session scratchpad): the getters `0x140CB1300` (+0x1D4
  against 3.0 at `0x1432A3C08` and +0x1CC against about 0.067 at `0x142B9F820`) and `0x140CB1380` (+0x1D8 against 5.0
  at `0x1432A3C24`), the tick `0x140CB7EB0`, the update order at `0x1404DF951`..`0x1404DF973` and the sender's call of
  the getter at `0x1404E1C8D` read as the judge wrote. Live re-check: H:35320 (0x16 read 00:27:26.864) and H:35443
  (0x17 sent 00:27:28.246).
- No new game call or hook, so no new `*_PROLOGUE`. PORT item 116 (the task named the number "NaN"; the README's 116
  is used).

### Review fixes (2026-12-06, built, NOT run in game)

Three review findings, each checked in the code and the build 21 logs first; all three were real and are fixed.

- **The early-reply line's cap ran out on routine lists (important).** Checked: the host log shows the guest's 0x16 read
  every 5 s for the whole session (H:3960 00:09:30.035, H:4569 :35.023, H:4782 :40.073, H:4992 :45.079, H:5196 :50.100,
  then the 2 s read summaries hold one 0x16 every 5 s on), so the flat 30-line cap ran out about 150 s in and no later
  whistle could be tied to its reply; the off-cadence 0x17 send is logged by net_trace only inside a load's detail
  window. Fix: `wanted_list_read(member)` (net_trace passes the per-member read's member pointer, a key only, never
  read) notes the time since that sender's previous list under a lock only the hook takes (`try_lock`; a missed time
  only labels one line routine) and keeps the shortest off-cadence gap (< `OFF_CADENCE` 4.5 s) in an atomic until the
  next reply takes it. The line is written for the first `REPLY_FIRST_LINES` 10 of a session and then for every reply
  to an off-cadence list, within `REPLY_LINES` 300 with one cap line; it carries the reply's number, the gap (or "on
  its sender's cadence") and how long `REPLY_MIN_GAP` held it. The count line still counts every reply. Per sender, so
  a second guest's lists do not make the first's look early (a table of at most 8 senders, the oldest replaced). Edge:
  a whistle whose list comes within 0.5 s of its sender's routine one is answered early all the same but logged as
  routine (count line only). Pure `read_gap`, `reply_logged`; tests `join_speed::tests::a_list_off_its_senders_cadence_
  is_told_apart_per_sender`, `join_speed::tests::every_off_cadence_reply_is_logged_after_the_first_ten`.
- **A watch whose rider left wrote no line (minor).** Checked: `watch_summoned` returned false with no line when the
  rider was gone from the player set. Fix: it writes `summoned horse {h:#x} still not active after {ms} ms (the rider
  left this game; {k} nudges); no more asks` from the saved handle and times, reading nothing of the gone rider or
  horse (the watch only continues while the horse is inactive, so "still not active" is what the last look saw).
  Counted under the result lines' cap (100).
- **The result and nudge lines named the horse by this frame's ChrIns (minor).** Checked: they printed the lookup's
  result, 0x0 when the horse was not found that frame. Fix: they name it by the FieldInsHandle saved at the summon (as
  horse_watch's `another player's horse` lines show the handle), with the ChrIns as an extra field; the result line
  is built by a pure `result_line(handle, ms, nudges, WatchEnd, horse)` (`WatchEnd`: Active, MountEnded, TimeOver,
  RiderLeft). Test `horse_watch::tests::every_watch_end_names_the_horse_by_its_handle`.
- Still open (needs SEAMLESS-TEST-8): the one-run proof itself, and whether a remote rider's ride node reads state 3
  while riding (the "mounting" half of the watch; bounded by the 10 s cap).

### Merge into the repo (2026-12-06)

Merged with specs 03-13 in spec order (static: built and unit-tested, NOT run in game). Final live switch indices:
`quick_wanted_reply` 138, `horse_sync_nudge` 139; stamp letter `i` (the file carries only the batch's last stamp,
`[defaults 2026-12-06m]`, 145 entries). PORT item 116. Switch test: `the_torrent_switches_sit_after_sign_watch` (renamed
from `..._after_revive_players`; adjacency to spec 09's `sign_watch`; its end and stamp pins removed); the table's end
(145 entries) and the stamp `[defaults 2026-12-06m]` are pinned only by spec 06's
`melina_share_guest_first_sits_after_os_check_budget`. horse_watch.rs is also changed by spec 03: the merge put `nudges` back
into `State` (after spec 03's fields), joined the two `mod tests` into one (spec 03's tests first, then
`a_summoned_horse_is_nudged_...`) and keeps spec 03's import line (it already has `AtomicU32`). The nudge watch is
started next to spec 03's `After` push, as built; nothing in this spec's code changed.

