# 09 - The revived partner slides instead of walking: research the game's own in-place revive, then use it (build 23's revive as the fallback), with probes either way

Date: 2026-12-07 (plan; the session ran 2026-12-08 01:40-02:26 UTC; revised 2026-12-07 from probe-only to
research-then-fix, owner decision 13). Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root. Nothing in
this spec was built or run. Evidence labels as in 01.

Logs: H, G1, G4 as in 01. Each PC's own clock.

Source: the scion_slide judge (report 1, medium confidence; its fix design and research list), sweep A finding F6
(revive_players logs no animation state), owner decision 13 (README), this revision's static leads.

Owner: "After the Scion loss and the cutscene was over, the host experienced hearing the guest die, and then they were
instantly alive behind them, but their animations were broken. They were sliding on the ground instead of walking
properly. Reloading at a grace fixed this."

This spec is research, then a fix, with a stop rule: if the research does not settle the safety of the game's own
revive on a remote copy, the fix is not built (its switch stays in the table, reserved), the probes ship as written,
and the reason goes in PORT item 134. The probes ship in every case.

## Goal

- A partner's copy revived in place (any in-session death respawn: a boss loss, a fall) walks normally on the other
  player's screen: it is revived by the game's own in-place revive, which resets the behaviour graph, the ragdoll and the
  death state that build 23's four writes leave behind.
- Where the game's revive cannot be used (a landmark differs at install, a step proves unsafe), build 23's revive runs
  as today, and the log says which path ran.
- The next revive of a partner's copy logs, from normal play, which leftover state the copy carried and whether the
  death handler ran again.

## What is true today

What happened (live, H and G1)
- The guest really died in the Scion fight at H 01:43:20. The host's copy of it (one PlayerIns) played death clips 17052
  (H 01:43:20.35) and 18002 (H 01:43:23.34); its death handler ran: the bit at [[chr+0x58]+0xC8]+0x24 (called "fade
  bit" in build 23, the death-done latch below) read 1 at H 01:43:23.93. The fade took its alpha to 0 (target 2,
  neither drawn nor updated), so the death clip froze near its start for about 29 s while the cutscene moved the host
  without a load.
- The guest's quiet respawn and reload (protocol 7) rebuilt its own player and its copy of the host (G1 01:43:48.58,
  EscapeDeathLoop, a new copy of the host at G 01:43:50.5). The guest's screen was fine.
- On the host, at H 01:43:52.17, `revive_copy` woke the SAME PlayerIns with four writes: the alphas, the fade-out slot
  stop, a clear of that bit, and a clear of death flag +0x1C5 bit 7. HP read 414.
- Within 1 s the bit read 1 again (the +1 s and +3 s lines: target 4, alphas 1, bit 1, death flag 0, moved 56.61 and
  62.71 m). The host then drew a copy in its death state and moved it 43-51 times a second with the guest's positions:
  the sliding. The same re-set happened in every revive of the night (host H 01:43:53 and 01:43:55; the guest's G4 at
  G 02:20:42 and 02:25:30/32).
- Host travel at H 01:44:29.70: its own load despawned the copy (H 01:44:30.10), rebuild_players had the game build a
  fresh PlayerIns: the "reloading at a grace fixed this".
- G4 (the same code the other way): the revive at G 02:20:41.10 ran with HP 0; at G 02:20:41.18 the time-act read 18060
  with elapsed 0 ms (the frozen death clip), then normal ids (10004050, 63000, 10000000). The G 02:25:29 revive also ran
  at HP 0, and the copy was back at target 2 one second later. Each revived copy of the host lived only about 7-8 s
  before a load replaced it, so it went unseen.
- No partner anim or HP lines in the window: `partner_motion::events_tick` logs them only in a fight or a combat window.

Static (exe, read-only; listings only in the scratchpad)
- `0x1403FCE20` (the death handler) sets the latch; `0x1403EDA70` and `0x1403EDB60` skip when it is set.
- The death check `0x1403F8550`: death flag set and latch clear -> `0x1403EDA70`; latch set -> it clears the death flag.
- The action-flag event handler `0x140428E70`: action 12 -> `0x1403EDA70`, action 47 -> `0x1403EDB60`.
- So the copy's death handler ran a second time right after the revive: in the Scion case HP was 414, so most likely
  the resumed death clip's action event; in G4 (HP 0) the death check is possible too.
- The game's own in-place revive `0x1403FCC60` does every step build 23 skips: the "W_Init" behaviour event, the
  behaviour layer reset, the ChrCtrl ragdoll reset, the ChrCtrl flag restore, HP refill, the fall, action-flag and
  +0x1C4..+0x1CC bit resets; it writes no position. Its wrapper `0x1403EDA10` checks the data module (`0x140437B10`),
  sets +0x1C9 bit 7, defers (chr+0x20 = 1) when +0x1C8 bit 4 is set and the latch is clear, and otherwise calls
  `0x1403FCC60`. The game uses this wrapper for Torrent.
- Read for this revision: `0x140437B10` passes at once when the data module's HP (+0x138) is above 0; at HP 0 it goes on
  to `0x14043D2F0` and two further checks (`0x1404FA750`, `0x1404FA6A0`), so it is not only "HP > 0". And
  `0x1403FF100` (one of the revive's steps) calls `0x14055E660` on MapItemMan (`[0x143D6EAE0]`, the manager the item
  awards use) with kind 2 and the character's handle, then clears +0x1C6 bit 0: a map-item step keyed on the copy,
  which research 2 must name.
- Spec 2026-12-06/02 already named "a dead animation state kept" as a failure path and rejected remove-and-rebuild
  (owner decision 5 then: the horse problem).

## Decisions

From the judge, kept (owner decision 13)
1. **The fix** (`revive_full`): `revive_copy`'s four writes are replaced by the game's wrapper `0x1403EDA10(ChrIns*)` on
   the game thread, only for a copy in this game's WorldChrMan player set at entry status 2 or 4 that is not the main
   player and is a PlayerIns (resolved by handle in the same frame; no pointer kept).
2. **Its gate**: the player's "finished loading" word after the death mark (as now); the copy's synced HP > 0, read just
   before the call, waiting up to 10 s for it (this removes G4's revive at HP 0); no watching word within 2 s. After
   10 s still at HP 0: build 23's revive with one line.
3. **The re-death guard**: for 3 s after the call the latch is read every frame; set again while HP > 0 and the
   player's own game says alive (its place message): one line with that frame's animation id, play time, HP and death
   flag, and the wrapper is called once more; a second re-death: one warn and no more tries for this load (the viewer's
   next load still cures it, as today). No player message (log only, owner decision 13).
4. **The deferred branch**: when the wrapper only marks chr+0x20 = 1 (+0x1C8 bit 4 set, latch clear), it is logged and
   left to the game; the copy is re-read at +1 s.
5. **The fallback**: landmarks checked at install (the wrapper's bytes up to its first relative call; `0x1403FCC60`'s
   head up to its first call; the latch-clear and death-flag-clear sites inside it); any mismatch -> build 23's
   revive for the session with one line. No wire change: each game revives only its own copies, so a peer on build 23
   is unaffected.
6. Remove-and-rebuild stays rejected (owner decision 13).
7. "Fade bit" is renamed "death-done latch" in the code, the lines and PORT item 108.

Stop rule (research before code)
- If any step of the wrapper or of `0x1403FCC60` sends a packet, writes the main player, places any character, or
  creates, deletes or moves a map item this world owns (the MapItemMan step), or if the latch has another setter that
  the guard cannot see, `revive_full` is not built: its switch stays in the table with the text "reserved: not built in
  build 24 (see PORT item 134)", one install line says why, and build 23's revive plus the probes ship.

## Research before code (read-only, in this batch; results go in PORT item 134)

1. `0x140437B10`: exactly what it returns (HP > 0, or a revive-allowed check through `0x14043D2F0`, `0x1404FA750`,
   `0x1404FA6A0`), and what it reads on a remote copy.
2. What each step of `0x1403FCC60` does on a REMOTE PlayerIns: `0x1403FF100` (MapItemMan `0x14055E660` with kind 2 and
   the copy's handle: which map item, a send?); `0x1404FB630` on chr+0x178; `0x140400090` (the target decision?);
   `0x14043EB20` and `0x14043E6E0` on module +0x20; the HP refill `0x1404388A0` (does a remote copy's HP setter send
   anything?); ChrCtrl vtable +0x28 with 0.
3. The re-enable branch (`0x1403C8110`, `0x14049B8B0`, `0x1404C8210`, `0x1403C8C90`): whether a remote copy has
   [chr+0x10]+0xA bit 0 set (and so skips it).
4. Every write to ChrCtrlModifier +0x24 bit 0: is the death handler the latch's only setter?
5. `0x14041C2B0` queues W_Init on the behaviour module (+0x28) of a remote copy too; when a target-2 copy's pending
   behaviour event is processed (the first update after the alphas return).
6. Whether `0x1403FCE20` starts death sounds or effects itself (the "heard the guest die").
7. Re-read plan 2026-12-06/02's decisions and the 2026-12-05/01 death-flag notes, so this spec supersedes them where
   they differ (named in the PORT item).
8. The landmarks of decision 5, for check-source.

## Changes

### `crates/unseamless-coop/src/revive_players.rs`

Fix (switch `revive_full`; built only past the stop rule)
- `revive_copy` calls `full_revive(copy)` when the switch is on and the landmarks matched: the gate (decision 2), the
  wrapper call, the deferred-branch check, the re-death guard (decision 3); otherwise build 23's four writes
  (`partial_revive`). Every revive line names its path: `full`, `deferred` or `partial (why)`.

Probes (switch `revive_watch`)
- The faded-out line: adds the copy's time-act animation id and play time where it froze.
- The after-lines at +1 s and +3 s, and a new +10 s line (`AFTER` = [1, 3, 10]): adds the animation id and play time,
  ChrCtrl +0x128 and +0x12C (ragdoll), the death-done latch, the death flag, +0x1C9 bit 7, +0x1C8 bits 2/3/4/6, fall
  +0x1D, action flag +0x34, and the path used.
- A warn, the first time the latch is set again within 3 s of a revive, with that frame's animation id and play time,
  HP and death flag (read every frame for 3 s after a revive). This separates the death clip's action event (HP > 0,
  flag 0, a 17xxx/18xxx clip) from the death check (HP 0 or flag 1).
- One line when a revive waits for, or gives up on, the copy's synced HP (decision 2).
- A 10 s "revived" window: the copy's time-act animation id is read every frame (the read the after-lines already
  make) and every change is logged whatever the fight state (cap 40 per revive). This stays in revive_players, not in
  `partner_motion::events_tick` (spec 04 edits that function), so the two specs never touch the same function.
- "fade bit" -> "death-done latch" in the names and lines.
- All inside `LINES_PER_PLAYER` / `LINES_MAX` (raised to 60 / 300 for the new lines).

### `crates/unseamless-core/src/revive.rs` (exists since build 22, spec 2026-12-06/02: `CopyRead`, `Signs`, `Seen`, `Step`, `should_revive`, `MAX_TRIES`, `RETRY_AFTER`; this spec adds, pure)

```rust
pub enum Path { Full, Partial(&'static str), Wait }
pub fn choose(switch: bool, landmarks_ok: bool, built: bool, hp_synced: Option<i32>, waited: Duration) -> Path
pub enum Guard { Quiet, CallAgain, GiveUp }
pub fn re_death(latch_set: bool, hp: i32, place_alive: bool, since_revive: Duration, retries: u32) -> Guard
```

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `ReviveWatch` (175), `ReviveFull` (176); `LIVE_NAMES`:
  - `("revive_watch", "probe: a revived partner copy's animation, ragdoll, death-done latch and death flags at +1, +3 and +10 s, a warning when its death handler runs again, and its animations for 10 s (revive_players.rs)")`
  - `("revive_full", "a partner's copy revived in place by the game's own in-place revive (behaviour, ragdoll and death state reset), once its synced HP is above 0, with a re-death guard; build 23's revive when a landmark differs (revive_players.rs)")` (or the reserved text if research stops it)
  `LIVE_ON` two `true`; `LIVE_FILE_STAMP` -> `"[defaults 2026-12-07p]"`.

### `scripts/port/check-source.cjs`

- The landmarks of decision 5 (if built).

### `docs/PORT-2.7.2.0.md`

- Item 134: the research answers, whether `revive_full` was built (and why not, if not); item 108 renamed (death-done
  latch) and the death check's clear of the death flag when the latch is set recorded.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `revive_watch` | 175 | on | probe | build 23's revive lines only |
| `revive_full` | 176 | on | behaviour (research-gated) | build 23's four-write revive; the probe lines are still written |

Stamp: `[defaults 2026-12-07p]` (both).

## Log lines

- `revive_players: {who}'s copy faded out ... - frozen at anim {a} t {s} s`
- `revive_players: {who} loaded after its death - reviving its copy by the game's revive (path {full|deferred|partial
  ({why})}, HP {hp})`
- `revive_players: {who}'s copy waits for its synced HP (0 for {s} s)` / `... HP still 0 after 10 s - build 23's revive`
- `revive_players: {who}'s copy +{1|3|10} s after the revive: target {t} alphas {..} latch {l} death flag {d} anim {a}
  t {s} ragdoll {r128}/{r12c} 1C9.7 {b} 1C8 {bits} fall {f} action {x} path {full|deferred|partial}`
- `log::warn!`: `revive_players: {who}'s copy died again {ms} ms after the revive (latch set; anim {a} t {s} s, HP {hp},
  death flag {d}) - {revived again|no more tries this load}`
- `revive_players: {who}'s copy, revived {s} s ago: anim {a}` (10 s window)
- `revive_players: the game's revive is off for this session ({landmark} differs)` / `revive_full: reserved, not built
  ({why})` (once at install)

## Failure paths (what the player sees)

- Research stops the fix, or a landmark differs: build 23's revive runs; a sliding copy is still cured by the viewer's
  next load.
- The copy dies again twice within 3 s: it may slide until the viewer's next load (as build 23); the warn line names it.
- The copy's synced HP stays 0 for 10 s: build 23's revive (as tonight).

## Tests

`unseamless_core::revive::tests`: `full_only_when_built_switched_and_landmarks_match`, `waits_for_hp_then_falls_back`,
`re_death_calls_again_once_then_gives_up`, `no_guard_after_3_s`.
`revive_players::tests`: `after_lines_at_1_3_10`, `re_death_warn_once_within_3_s`, `hp_wait_lines`,
`revived_window_logs_each_change_for_10_s`.
`solo_rules::live_default_tests`: 175-176 on, stamp `[defaults 2026-12-07p]`, end pinned at 176.

## Proof from normal play (no test sheet)

Any death of one player in a session followed by its respawn in place (a boss loss with the other alive, a fall, a
scripted loss) writes the revive lines on the other game: `path full`, the +1/+3/+10 s lines with the latch at 0, the
ragdoll reset and walking animations in the revived window, and no re-death warn; the owner reports the partner walked
normally after respawning. With `partial`, the lines name why and the same probes show what the copy kept.
Disproven by: `path full` followed by a re-death warn or a death clip in the revived window while the guest walks.

## Still unknown

- Which leftover state made the pose slide (the behaviour graph without W_Init, an active ragdoll, or the re-run death
  handler); the game's revive resets all three, and the lines name what was set before it.
- Whether the guest's own pose and its view were normal after its reload (expected; not logged).

## Implementation notes

Built 2026-12-07 (NOT run in game). Research first, read-only (dumpbin listings in the session scratchpad only); the
answers are PORT item 134.

- **Stop rule applied: `revive_full` is reserved, not built.** Research 1 broke the design: the wrapper's check
  `0x140437B10` returns true only for a character it calls dead (HP 0 or below, and neither `0x1404FA750` nor
  `0x1404FA6A0` true on `0x14043D2F0`'s result); with HP above 0 it returns false and the wrapper `0x1403EDA10` writes
  nothing. Decision 2's gate (synced HP above 0 before the call) therefore leaves every copy as it is (the Scion copy,
  HP 414) and only an HP-0 copy (G4's, the case the gate excludes) would be revived. Research 2 also met the stop
  rule's map-item clause: `0x1403FF100` makes MapItemMan (kind 2, the copy's handle) remove every map item it keeps
  under that handle (with possible event flag sets through `0x1405D3410`). Not worked around (calling `0x1403FCC60`
  directly would still run that deletion). Switch text `"reserved: not built in build 24 (see PORT item 134)"`, on,
  gates nothing; one install line names why (after the landmarks matched); build 23's four-write revive runs; with
  `revive_watch` on, the revive line, the after lines and the re-death warning say `path partial (the game's revive is
  not built: PORT item 134)` (the "still faded" warnings name no path; with `revive_watch` off the lines are build
  23's). Plan check concern 5 (retry vs. guard) is moot: no guard exists.
- **Probes shipped as written**, with these deviations (code facts):
  - Core: `Path`, `choose`, `Guard` and `re_death` are the stopped fix's decisions and were not added (they would
    decide nothing). The probe's pure decisions are `after_secs`, `Watch`, `watch_due`, `re_death_seen` and
    `revived_anim` (with `RE_DEATH_WINDOW` 3 s, `REVIVED_WINDOW` 10 s, `REVIVED_LINES` 40). The spec's core tests for
    the fix (`full_only_when_built_switched_and_landmarks_match`, `waits_for_hp_then_falls_back`,
    `re_death_calls_again_once_then_gives_up`, `no_guard_after_3_s`) are replaced by `after_lines_at_1_3_10`,
    `re_death_warn_once_within_3_s` and `revived_window_logs_each_change_for_10_s`, which sit in
    `unseamless_core::revive::tests` (the pure functions live there) rather than `revive_players::tests`.
  - The HP wait lines (`waits for its synced HP` / `HP still 0 after 10 s`) belong to decision 2's gate, which is not
    built: no wait happens, so they are not written (`hp_wait_lines` not added); the revive line and every after line
    still print the copy's HP, which answers G4's "revive at HP 0" case.
  - The re-death warning ends `no guard in this build (path partial ...); the viewer's next load cures it` instead of
    `revived again | no more tries this load`. It fires once per try, the first time the latch reads set after it read
    clear (or after the revive cleared it): a latch never cleared (switch `revive_players` off) is not a re-death.
  - Added to the after lines (research 3, not settled statically): the set entry's byte `[chr+0x10]+0xA` as `entry 0A`.
  - The frame watch looks the copy up in the player set every frame (address and Steam id; no pointer kept), only
    while a try is under 10 s old, never while this game loads; the after line at +10 s is written by the once-a-second
    pass like +1 s and +3 s.
  - `CopyRead.fade_bit` renamed `latch`; `REVIVE_FADE_BIT_*` renamed `REVIVE_LATCH_CLEAR_*` (check-source finds every
    `*_PROLOGUE` by pattern, unchanged bytes); boss_clear's own "fade bit" (+0x1C7, another bit) is left alone.
  - Switch indices: this copy appended `revive_watch` 158 and `revive_full` 159 with stamp `[defaults 2026-12-07h]`
    (the task's rule for a parallel build); the merge assigns 175 / 176 and `[defaults 2026-12-07p]`. The end-of-table
    pin moved from `rejoin_retry_ends_the_table` to `revive_full_ends_the_table`.
- No check-source landmark added (nothing new is called or hooked). No wire change.

Review fixes (2026-12-07, built, NOT run in game; PORT item 134's "Review fixes"):

- **Line budgets (fixed).** "All inside `LINES_PER_PLAYER` / `LINES_MAX`" did not hold up: the revived window's
  animation lines (up to 40 a try, another 40 on the 3 s retry) shared the revive's per-player session budget (60) and
  the run-wide 300, so one or two busy revives could silence the revive, after and "still faded / giving up" lines of a
  later death. Now the probe's lines (the +10 s after line, picked by core `after_is_probe`; the re-death warning; the
  revived window) come from their own budget, `PROBE_LINES_PER_PLAYER` 126 (three full windows) and `PROBE_LINES_MAX`
  400, both cleared when the session ends; the revive's own lines keep 60 / 300. A player's used-up share writes one
  cap line instead of stopping silently. Test `busy_revived_windows_leave_the_revive_lines_alone`.
- **Install line (fixed).** The `revive_full is reserved ... build 23's revive runs` line is written after the four
  landmarks matched, not before (a differing landmark turns revive_players off).
- **Record (fixed).** The path is named only with `revive_watch` on, and not by the "still faded" warnings (above and
  PORT 134); item 108's Lines bullet no longer gives 40 / 200 alone.
- Research 1 was re-read from its listing: above HP 0 the check returns false; the stop stands.
- Left open: build 23's run-wide `LINES` counter is never reset (the shared cap line says "this session"; spec 11
  owns budget wording); research 2-5's static questions (they matter only to a new fix design, which needs an owner
  decision); the fix itself (stopped by the research, see above).

**Merged into build 24 (2026-12-07):** `revive_watch` 175 and `revive_full` 176 (reserved), stamp `[defaults
2026-12-07p]`; `revive_full_ends_the_table` pins adjacency to `presence_diff` and 176. The table's end (184 entries) and
the final stamp `[defaults 2026-12-07u]` are pinned by the combat batch's `parry_claim_watch_sits_after_smooth_enemy`;
gates run on the merged tree (PORT item 134).
