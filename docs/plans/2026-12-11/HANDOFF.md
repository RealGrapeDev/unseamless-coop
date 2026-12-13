# Build 28 handoff (written 2026-12-13 for the next agent)

This note is for a session that never saw the build 28 work. It says what changed, why, what is confirmed and what is
a guess, what is still open, and what to look for in the next play test. Read AGENTS.md first: its rules still hold.

## Where things stand

- Branch `build-28`, 10 commits on top of build 27 (`6bf939b`, branch `port-2.7.2.0`). Not merged into
  `port-2.7.2.0` or `main`, not tagged, no release, no launcher feed change.
- Built and unit tested in a Linux container only. **Nothing has been run in the game.** The Windows DLL has not been
  built on the owner's PC yet.
- Checks that passed: `cargo test -p unseamless-core` on x86_64-unknown-linux-gnu (1,063 passed, 1 ignored), clippy
  on x86_64-pc-windows-gnu for unseamless-coop and unseamless-core with no warnings, and the unseamless-coop tests
  compile for windows-gnu. They do not link there, because the container has no mingw C++ runtime (imgui's
  `__cxa_guard_acquire`), so those tests have not run.
- A git bundle and patch of `6bf939b..build-28` are in the project's shared folder
  (`unseamless-coop-build-28/build-28.bundle` and `.patch`).

## Pitfalls in this repo

- **Never run `cargo fmt`.** The repo is not formatted to rustfmt's defaults: one run rewrote about 180 files and
  turned `solo_rules.rs` from CRLF to LF. Make small edits by hand.
- `crates/unseamless-coop/src/solo_rules.rs` is **CRLF** and must stay CRLF. Every other source file is LF. Check with
  `file` after editing.
- The toolchain is pinned at 1.98.1. Don't change it or run `rustup update`.
- Live switches: `LIVE_NAMES` / `LIVE_ON` in solo_rules.rs (249 entries, stamp `[defaults 2026-12-11b]`), read with
  `live_<name>()`. The newest switch's test pins the table's end and the stamp.
- Progress kinds go out with `crate::progress::report(kind, id, who)` and are dispatched in flag_sync.rs `apply`. Kind
  79 is the guest's rest story scene and kind 80 (new) is "a world reset was skipped". When you add a kind, also update
  the lists in the tests `the_pouch_progress_kind_is_free` (spectate_items.rs) and `the_animation_kind_and_guard`
  (melina_mirror.rs).
- Pure rules belong in `crates/unseamless-core` with tests, and game code in `crates/unseamless-coop`.

## The build 27 play test (2026-12-10) and what build 28 does

Logs: the guest's and the host's mod logs from that run. Every fix has a spec in this folder, and the PORT log
(`docs/PORT-2.7.2.0.md`, items 186-197) records it. Each switch is on by default; turning it off gives build 27's
behaviour.

| # | Problem | Spec | Switches | Status |
|---|---|---|---|---|
| 1 | Guest resting at the first Melina grace got stuck and had no scene | 04 | 241 `rest_story_scene_ask`, 242 `start_stall_after_start` | Cause found and fixed |
| 2/3 | Torrent stutter when riding together; the jump-on animation doesn't play | 06 | 244 `mount_plays_jump`, 245 `ride_pair_pace` | Guess, plus logging |
| 4 | Host dying at the Grafted Scion sends both players to the Stranded Graveyard | 02 | 238 `chapel_floor_kill`, 248 `chapel_4290_veto` | Lead acted on, not confirmed |
| 5 | Guest's item popup (talisman pouch) never closes | 03 | 240 `boss_reward_after_load` | Cause found and fixed |
| 6 | Guest gets a Rune Arc from Margit | 03 | 239 `helper_reward_veto` | Cause found and vetoed |
| 7 | Every grace acts as the Roundtable grace for the guest after the Roundtable scene | 05 | 243 `melina_full_remove` | Hypothesis, plus logging |
| 8 | The gate after Gostoc opens only when the host walks up | 07 | 246 `guest_approach_triggers` | Cause found, fixed in the host's world |
| 9 | Godrick ignores the guest | 08 | 247 `boss_target_share` | Workaround and experiment |
| 10 | After Godrick, the guest loops disconnecting and reconnecting | 01 | 237 `reset_drop_guard` | Cause unknown; mitigation |

### 1. The guest's own rest story scene (spec 04)

**Confirmed.** For a guest's own event 950 (Melina's first scene), the host never sent the 0x68 the guest's scene
waited for. R5, the start-stall guard, then closed the scene at 10.8 s even though it had started.

**Change.** The guest asks the host with kind 79, and the host sends the 0x68 and the early 0x66 when core
`melina::scene_send` allows it (only one guest present). R5 no longer closes a scene whose started bit was seen,
except after a 60 s bound (`cutscene::STARTED_STALL_CAP`, added after review).

**Open.** Whether a 0x68 sent from flag_sync's tick reaches the guest the way the far-hold's does. With two or more
guests the host refuses, so they get build 27's behaviour.

### 2/3. Riding together (spec 06)

**Change.** 244 clears the horse/rider pair until the horse is active, then replays the jump-on (kind 3), and restores
the pair after 1 s or if the replay fails. 245 paces the rider and the horse together.

**Open.** Whether the stutter comes from the two separate paces at all. The `partner_motion: riding pair` line every
5 s while riding answers that (rider offset, gaps between applies, snaps).

### 4. Grafted Scion, the scripted loss (spec 02)

**Facts.** Builds 26 and 27 each turned off one of two "can't die" floors (26: effect 4290; 27: the immortality
2004[12]), and the host was held at 1 HP both times. Event 10010030 then fired by hp==1, and its scene sent both
players to the graveyard. The two floors were never off together.

**Change.**
- 248 vetoes effect 4290 from the event script, under the same conditions as the immortality skip. The veto covers
  only the player entities 10000 and 20000; build 25 logged 4290 on 20000 at the fight's start. A veto marks the load
  as vetoed.
- 238 kills on the floor: when 10010030's scene instruction runs with the host still alive at any HP, the floor off, a
  partner alive and the boss not beaten, HP 0 is written every frame for up to 2 s while the scene is held. After that
  the game's own scene runs (build 27's behaviour), never a soft lock.
- A released wipe waits at most 20 s for its load, then the game's scene runs. This was added after review because HP
  0 is not the game's death state.

**Open.** Whether 4290 is the second floor. Look for `scripted_loss:` lines: `effect 4290 vetoed for entity`,
`held alive at N HP`, `still alive`, `stayed alive ... the game's own scene runs`, `no load came in 20 s`.

### 5 and 6. Guest boss rewards (spec 03)

**Confirmed.**
- A copy of the host's reward reached the guest while its own boss-defeat scene was still settling, and the item-get
  queue stuck at "waiting" until the next load.
- The guest's own game handed out the summoned-helper reward (lot 5410, a Rune Arc).

**Change.**
- 239 vetoes the helper reward in a session.
- 240 holds the guest's reward copies (remembrances and gifts too) while a fight is on, and after a defeat until a load
  has ended 2 s ago, capped at 180 s. Held copies are checked again when released, so nothing is given twice.
- After review: a boss flag copy that is already set no longer counts as a new defeat, and a full hold (32) is logged.

**Open.** NPC items given directly (kind 13) are not held. Also unknown: whether the helper reward always comes from
the one caller found.

### 7. The Roundtable grace (spec 05)

**Evidence.** The guest's own Melina stood at the session's end, through instant_leave's in-place switch, and was only
dismissed 9 s later. Grace presses after that answered env 56 = 0.

**Hypothesis (low-medium confidence).** A half-dismissed Melina keeps a talker registered at the grace button.

**Change.**
- 243 removes the guest's own Melina with the controller's own Remove step if she is not idle 5 s after her dismiss.
- It also removes a mirror that was let go, and removes the guest's own Melina before the in-place switch. That
  covers one left at the session's end, one still being sent, or one dismissed less than 5 s before (review fixes).
- A new own talk (128) cancels the 5 s removal.

**Logging.** Each Remove is logged. A grace press that answers 0 lists the known Melina controllers
(`Melina controllers: ...`).

**Open.** If presses still answer 0 with no Melina controller listed, the cause is elsewhere. The next lead is the
Roundtable grace 11101950 left in the guest's grace list.

### 8. The gate after Gostoc (spec 07)

**Change.** 246 lets the guest's body trigger the allowlisted approach in the host's world (needs
`boss_start_any_player`).

**Open.** Flag 10009374 is never set on the guest, so the gate may still look closed in the guest's own world. The
line `boss_start: approach flags in block 0xa000000 (guest): ...` answers this.

### 9. Godrick's target (spec 08)

**Facts.** Margit switched targets about 40 times in the same build; Godrick never picked the guest's copy.

**Change.** 247 nudges Godrick to clear his target when the copy hits him and he keeps the host (at most every 20 s,
6 times a fight). The 1 s target line also gets the distances and team.

**Open.** Why Godrick never picks the copy (team, distance, or 2004[41]).

### 10. The reconnect loop after Godrick (spec 01)

**Facts.** Every host world reset with the guest present was followed 170-330 ms later by the guest dropping. This
was tied to the resets by timing only.

**Change.** A drop within 1 s of a reset arms 237 for that partner (any partner if the partner is unknown). From then
on the host skips world resets while that partner is present, for the rest of the run. Covered paths: its rest, a
guest's rest, the instant-join reset, deferred resets, and the host's death publish (added after review). The host
sends kind 80, and both players see once: "Enemies no longer come back when you rest while you play together, to keep
everyone connected." A guest never skips its own reset.

**Logging.** At a reset-bound drop, the line lists the progress words queued since the reset, the link state and the
role. Every drop line names the last reset and its gap.

**Open.** The real cause. **Design risk:** on a rejoin the guest resets its own world a few ms before the host's
reset. If the guest's reset is the trigger, the loop goes on. The guest's drop line (its last reset and gap) tells the
two apart.

## The review (2026-12-12)

Four independent reviewers read every fix and found no high-severity bugs. Commit `739cf13` fixed what they raised;
each spec has a "Second review" section. These were left as low and unchanged:
- The 30-line cap on skip lines also caps the kind 80 reports.
- The skip message is shown once a run per game.
- Grace presses after the guest's switch home are not logged.
- The 4290 put-back after a partner dies first is not confirmed.

## Next play test: what to do and look for

1. Guest rests at the first Melina grace: does the scene play? Look for `this guest's own 950 2002[...]` and the host's
   verdict line.
2. Ride together: is there stutter, and does the jump-on show? Look for `horse_watch: mount_plays_jump:` and
   `partner_motion: riding pair`.
3. Host dies first at the Grafted Scion with the guest alive: does the guest fight on? Look for `scripted_loss:`.
4. Kill Margit: do the reward copies show and close, and is there no Rune Arc? Look for `flag_sync: ... held` and the
   release line.
5. After the Roundtable scene: does the guest rest normally at other graces? Look for `melina_mirror: ... removed` and
   `Melina controllers:`.
6. Guest walks up to the gate after Gostoc alone: look for `boss_start: approach flags ...`.
7. Godrick: does he ever turn to the guest? Look at the target lines with `| dist host`.
8. After Godrick, rest: look for `reset_drop:` lines, `reset-bound`, and the guest's own drop line with its last reset.

## Commits on build-28

| Commit | What |
|---|---|
| ca585b3 | First guard against the reconnect loop, the Chapel floor kill, guest boss rewards (237-240) |
| 5ca4459 | Live switches 241-248 |
| d2294c7 | Items 1, 2/3, 8, 9 (specs 04, 06, 07, 08) |
| 0a51a5f | Boss reward hold revised (item 5) |
| 800907d | Reset-drop guard revised: host-only, per partner, kind 80, probe (item 10) |
| a240284 | Chapel floor kill revised, 4290 veto (item 4) |
| 54a52c2 | Melina removed in full (item 7, switch 243) |
| 8b6c3bb | PORT items 190-197, plan README |
| 739cf13 | Fixes from the independent review |
| (this note) | This handoff |
