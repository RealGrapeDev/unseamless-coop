# 04 - Side fixes from the test 8 sweep: frame-stall timing, quieter and clearer logs, names masked, no dirty publish

Date: 2026-12-07. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: H run 1, H run 2, G1-G4 (as in the README). Guest times in the guest's clock (about 13.4-13.5 s ahead).

Source: the log sweep of every test 8 log (read-only; nothing run). The sweep's sections A-E are specs 01-03; its
section B (the pool loss as a consequence of the fall) is wrong and replaced by spec 02. This spec takes the items
worth doing now; the rest are listed under "Checked, no change".

## Goal

- The next session tells whether the guest's 400-450 ms frames are ours (a build 22 hook) or the friend's PC.
- The logs the owner forwards and uploads are shorter where they were noise, honest about their clock, and carry no
  character names.
- A published build is always a committed one.

## What is true today

1. **Guest frame stalls (medium; live).** 8 frames of 400-450 ms in about 2.6 min of session on G1 (G 05:50:00, :07,
   05:51:01, :08, :57, 05:52:05, :11, :16), some before the boss kill. net_watch says "ours over 4 ms in 0 frames":
   it times the module ticks, not the hooks. The hot hooks: the world condition 'character type 1' about 8,500
   calls/s on the guest, 'multiplay state' about 2,500/s (host) and 1,900/s (guest), grace usable about 400/s
   (`solo_rules::log_condition`); net_trace's per-member read and send at message rate. Build 21 had 4 stalls of about
   285 ms in 35 min; build 20 had 2 of about 410 ms. OS memory asks on the guest cost about 11.6 ms each (host about
   1.7 ms); 51 of 64 were deferred, so build 22's budget (door_watch) works.
2. **horse_watch logs with no cap (low; live + code).** `horse_watch.rs` writes "another player's horse — horse found:
   ..." on every change of its text, which includes the +1C4 byte (it flickers 0x84/0x94): 45 lines on the guest and
   21 on the host in minutes.
3. **The forwarded guest log (low; live).** 587 lines held back and 392 dropped at the join burst (the key lines
   arrived); forwarded lines keep the guest's clock with no note of the offset; "(repeated N times)" lines carry the
   time of the summary, not of the first repeat; npc_plain_look's probe lines (21, every look -1) use the join's
   8 lines/s budget.
4. **Character names in uploads and forwarded copies (low; live).** The scrub counters are 0 and no Steam ID, IP,
   Windows user name or password appears; but the players' character names (both PCs' new characters) appear in the
   uploads and the forwarded copies.
5. **Build 22 was published from a "-dirty" tree (low; live).** `build_id 1a00456-dirty-9e2911a4`, release 22; commit
   f5bfbff came after the publish.

Checked, no change (static or live)
- The "failed" lines (4 per host log, 6 per guest log) are features switched off on purpose (two `[debug.probes]`
  patches on the guest, `reentry_reads_arrivals`, `quick_old_map_release`); no hook failed to install; no panics.
- "attempt 1/2" against `join_attempts = 6`: two counters. The rejoin driver's `JOIN_ATTEMPTS_PER_REQUEST` is 2 per
  request; `[debug.probes] join_attempts` belongs to the older `SessionJoinDriver` (static, session_probe.rs).
- The 27 s host load was a return to the title for a new character; the 121 ms stall at quit is normal; every launcher
  exit was 0; uploads were 37-172 KB; the guest writes about 265 KB/min (acceptable for test builds).
- presence_probe and the old session-probe lines (about 340 per run) stay: both judges of specs 02 and 03 used the
  census and the frozen position from them.
- Build 22's new lines: smooth_partner works (0-7 snaps, steps up to about 2.6 m in the guest's fps dips);
  revive_players and death_debuffs' lines are explained by specs 02-03; melina_share and talk_sync only showed their
  hook-ready lines (not reached in play).

## Decisions

1. **Timing is a probe** (`hook_timing`), one build, then decided.
2. **Character names are masked in what leaves the PC** (owner decision 9): uploads and forwarded copies; the local
   log keeps them for the owner's own reading.
3. **publish.ps1 refuses a dirty tree** unless `-AllowDirty` (owner decision 10). This is a script the owner runs; it
   changes no game file.

## Research before code

None (no game function is newly hooked; the timing wraps hooks that exist).

## Changes

### Item 1: hook timing (`hook_timing`)

`crates/unseamless-coop/src/solo_rules.rs`, `net_trace.rs`, `door_watch.rs`, `net_watch.rs`
- A small timing helper in net_watch (`pub(crate) fn hook_time(slot: HookSlot, started: Instant)`; fixed slots:
  condition 'character type 1', 'multiplay state', grace usable, any other condition, net_trace read, net_trace send,
  OS asks): per 2 s window, calls, total µs, max µs; one `Instant::now()` pair per call only when `hook_timing` is on
  (read once per frame into a static, not per call).
- net_watch's slow-frame line ("this game had n frame(s) of 25 ms or more") gains, for each frame of 250 ms or more,
  the hooks' total in that frame and the largest slot.
- A per-2 s line only when any slot's total passes 2 ms in the window, or a 250 ms frame happened in it.

### Item 2: horse_watch cap

`crates/unseamless-coop/src/horse_watch.rs`
- The "another player's horse" line compares its text without the +1C4 and +1C5 bytes (they are printed, not
  compared); at most 10 lines per rider per load, then one `(n more changes)` count at the next load.

### Item 3: forward filter lines

`crates/unseamless-coop/src/forward.rs`, `crates/unseamless-coop/src/coop.rs` (under the existing `forward_priority`)
- Each forwarded file starts with one line: `forwarded from {peer}: its clock reads {+/-ms} against this PC's (shared
  clock, {age} s old)`, from the shared-clock ping of plan 2026-12-06/04, and repeats it every 5 min.
- "(repeated N times)" lines carry the time of the first repeat and of the last (`first {t1}, last {t2}`).
- npc_plain_look's probe lines rank with the probes that drop first in the join burst.

### Item 4: character names masked

`crates/unseamless-core/src/scrub.rs`, `crates/launcher/src/logsend.rs`, `crates/unseamless-coop/src/forward.rs`
- The scrub learns the character names this game knows (its own and the session members' from the roster) and
  replaces them with `char-<tag>` (the same keyed tag scheme as player tags) in uploads and forwarded copies; the
  launcher learns them from the mod log's own name lines before staging. A hit count joins the scrub counters.

### Item 5: no dirty publish

`scripts/win/publish.ps1`
- Before building: `git status --porcelain` not empty -> stop with a plain message naming the changed files, unless
  `-AllowDirty`; with `-AllowDirty`, the release description notes it.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `HookTiming` (151) to `enum Live`; `LIVE_NAMES`:
  `("hook_timing", "log only: the time spent in the hot hooks (world conditions, the session's per-member read and send, the OS memory asks) per 2 s, and their share of any frame of 250 ms or more (net_watch.rs)")`;
  `LIVE_ON` one `true`; `LIVE_FILE_STAMP` -> `"[defaults 2026-12-07d]"`; `live_hook_timing()`.

### `docs/PORT-2.7.2.0.md`

- Item 123: the timing slots, the cap, the forward lines, the masking, the publish check.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `hook_timing` | 151 | on | probe | no clock reads in the hooks, no timing lines |

Stamp: `[defaults 2026-12-07d]`. Items 2-5 have no switch (log and script changes).

## Log lines

- `net_watch: hooks over 2 s — {slot} {calls} calls {total_us} µs (max {max_us} µs); ...` (only when a slot passes
  2 ms or a 250 ms frame happened)
- the slow-frame line's tail: `; the hooks took {us} µs of the {ms} ms frame at {t} (most: {slot})`
- `horse_watch: another player's horse — ({n} more changes since the last load)`
- `forward: forwarded from {peer}: its clock reads {+/-ms} against this PC's`
- `logsend: masked {n} character name(s)` (in launcher.log)
- `publish.ps1: the working tree has uncommitted changes: {files}; commit first or pass -AllowDirty`

## Failure paths (what the player sees)

- Nothing in the game changes. A timing bug costs at most two clock reads per hook call while on; off removes them.
- A character name the scrub does not learn (a third player's, an old name) stays in an upload; the hit count shows
  how many were masked.

## Tests

- `net_watch::tests`: `hook_time_sums_per_window`, `a_long_frame_names_its_largest_slot`,
  `no_timing_line_below_the_threshold`.
- `horse_watch::tests`: `the_flickering_byte_is_not_a_change`, `ten_lines_per_rider_per_load`.
- `forward::tests`: `the_clock_line_leads_each_file`, `a_repeat_line_carries_its_first_and_last_time`.
- `unseamless_core::scrub::tests`: `character_names_become_tags`, `a_name_inside_a_longer_word_is_left` (whole words
  only).
- `logsend::tests`: `the_upload_has_no_character_name`.
- `solo_rules::live_default_tests`: `hook_timing` at 151, on; stamp `[defaults 2026-12-07d]`; the table's end pinned
  at 151 (152 entries).

## One-run proof

SEAMLESS-TEST-9, no extra steps: any 250 ms frame on either game gets a hooks share; if the share is a small part of
the frame, the stalls are the PC's; if one slot dominates, the next plan cuts it. The uploads carry `char-<tag>`
instead of names; the forwarded copies start with the clock line; horse_watch writes at most 10 lines per rider per
load.

## PORT item

- Item 123 (above).

## Not doing / still unknown

Not doing
- No change to the OS ask budget (it works), to presence_probe (the judges used it) or to the log size.

Still unknown
- Whether the guest's 400-450 ms frames are ours: the timing answers it.

## Implementation notes

Built 2026-12-07 in a parallel copy (`re-output/par23b/sweep_side_fixes`), NOT run in game. PORT item 123.

Where the code's facts differ from the spec (the spec's intent kept):
- **Switch index and stamp.** Built as if `hook_timing` were the only new switch: index 145 (after
  `melina_share_guest_first`, 144), 146 entries, stamp `[defaults 2026-12-07a]`. The batch plan's index 151 and stamp
  `[defaults 2026-12-07d]` are the merge's (it assigns the final index and letter); the test is
  `hook_timing_sits_after_melina_share_guest_first` (adjacency, and the table's end pinned at 145 here).
- **The timing helper.** `hook_time(slot, started)` exists as specified; the hooks use a drop guard over it
  (`HookTimer::start(slot)`, so a hook's every return path is timed) and the OS asks use `hook_time_us` (door_watch
  already measures each ask, so no extra clock read). Totals are kept in ns (the condition hooks take well under 1 µs a
  call; µs totals would read 0) and printed in µs. A hook is timed from after the original returned: this mod's own
  part, not the game's function. Slot names in the lines: `condition 'character type'` (the test's `'character type 1'`
  is that hook at chr type 1), `condition 'multiplay state'`, `grace usable`, `other conditions` (client type count, is
  my world, is my world now, is my map owner, grace level, the co-op count, the talk question), `session read`,
  `session send`, `OS memory asks`. Hooks with work before the original too (the guest's grace check in `grace usable`,
  the talk question) count once with both parts (`HookTimer::start_with`, `hook_part`; review fix).
- **The slow-frame tail.** Long frames (250 ms or more, in a session) are kept by the hook tick, which runs right before
  net_watch's frame on the same tick, and drained into the next slow-frame line (8 kept per window). A 250 ms frame
  during a cutscene gives no slow-frame line (build 22's rule): its tail gets a line of its own then (review fix). With
  `net_watch` off the tails go into the hooks line. The hooks lines are capped at 900 a game for the slot-only windows
  and 900 apart for the windows with a long frame (review fix).
- **horse_watch.** The count line also goes out when a rider leaves this game with changes unsaid (its count would be
  lost with its entry).
- **The clock line.** Written by the host (it is the host's file and the host's own sample of that guest: the guest's
  clock minus the host's), not sent by the guest, so a build 22 guest's file gets it too. It is the first line after the
  file's header block (`[clock] forward: ...`), and the 5-minute repeats go in after the record that was last when they
  were taken; the file is rewritten whole at each write, so the header line always shows the latest sample (or the last
  known one, with its age grown, once the session is over). `{peer}` is the file's peer tag. Under `forward_priority`
  (off: build 22's file).
- **npc_plain_look's lines.** "Rank with the probes that drop first" is the probes' rank, `Drop`: they stay in the
  guest's own log (no partial-drop rank exists).
- **Character names.** Learned by a new module tick in privacy.rs (once a second): this game's own name and every
  other player's in its player set (status 2 only; read only in the world with no load: review fix); the session roster's entries carry Steam persona names, not character
  names, and those are not learned (not in the spec's scope). The name line is `privacy: character name to mask:
  {name}` (the launcher reads the rest of the line), not a `logsend:` line; it is masked like every name in what
  leaves the PC. Names of fewer than 2 characters are not masked (a one-letter name would mask that letter in every
  line). The masking is not switchable (owner decision 9); it also runs when `log_privacy` is off. A host masks in
  `LogBundle::add` too, so a build 22 guest's lines lose the names on arrival (they count in "privacy rewrites on
  arrival").
- **publish.ps1.** The check is `git status --porcelain --untracked-files=all` over what the build is made of (crates/,
  scripts/, the workspace's Cargo files, rust-toolchain.toml, .cargo/, `Publish build.cmd`; review fix: not docs/),
  before the build number is taken; the release description's note is the label suffix ` (built from uncommitted changes)`.
- **Gates.** `git diff --stat -- Cargo.lock` from the copy reads the parent repo (the copy has no `.git`): empty; the
  copy's Cargo.lock was also compared byte for byte with the base copy's: identical.

### Review fixes (2026-12-07, same copy, NOT run in game)

Fixed
- **Cutscene long frames kept their share** (net_watch.rs): `frame()` drained the long frames before knowing whether a
  slow-frame line is written, so a window whose only slow frames were in this game's cutscene lost them. Now such a
  window writes `net: this game's frames of 250 ms or more during a cutscene; the hooks took ...` (`cutscene_long_note`).
  Test `a_cutscene_long_frame_still_gets_its_share`.
- **Every logged condition is timed** (solo_rules.rs): `gate_grace_check` (the guest's grace check: grace repair and
  grace_map before the original, leave_watch / grace flags / set-usable after; slot `grace usable`), `log_talk_env`
  (before and after the original, or the whole of a refused question; `other conditions`) and `gate_coop_count` (after
  the original; `other conditions`). `HookTimer::start_with(slot, hook_part(started))` moves the timer's start back by
  the part before the original, so the original's time is left out and the call counts once. Test
  `a_two_part_hook_counts_once_with_both_parts`.
- **A long frame's hooks line has its own cap** (net_watch.rs): `HOOK_LONG_LINES_MAX` 900 apart from the slot-only
  lines' 900 (`hook_line_cap`), so 30 min of slot-only lines cannot silence a later stall. Test
  `a_long_frame_window_has_its_own_cap`.
- **The name reads are guarded** (privacy.rs): only while `runes::world_readable_for_logs()` (this game's player
  active, no load, no map exit) and not `join_speed::in_load()` (`names_readable`); GameDataMan's player data
  null-checked (as diag.rs does); the player set's entry array read as a number and checked; other players at status
  2 (Active) only, never the main player's entry; each player data pointer checked; a name with a control or
  undecodable character is not learned (`plausible_name`, so garbage cannot fill the 32-name list). The tick no
  longer reads at the title, in a load, at a quit or while a copy is torn down. Test
  `names_are_read_only_in_the_world_and_garbage_is_not_learned`.
- **publish.ps1's check covers the build's inputs only** (see above): a change under docs/ (another plan's folder, a
  research note) no longer stops the owner's double-click publish or mislabels a clean build.

Rejected
- **Switch index 151 / stamp `[defaults 2026-12-07d]` now.** This copy follows the parallel-copy rule (index 145, stamp
  `[defaults 2026-12-07a]`, test by adjacency); the merge renumbers to the batch's final index and letter and updates
  PORT item 123's wording.

Left open (need a live run or an owner decision)
- Whether the guest's 400-450 ms frames are ours: SEAMLESS-TEST-9's hooks lines answer it.
- Steam persona names are not masked (not in this spec's scope; an owner decision).
- Names this game never had in its world (a third player who never loaded in, an old character's name in an old log)
  stay in an upload.

### Merge (2026-12-07, static, NOT run in game)

Merged last. Final index `hook_timing` 151, stamp letter `d`, the batch's last: `[defaults 2026-12-07d]`, 152 entries.
The switch test is renamed `hook_timing_sits_after_death_move_follows` (adjacency to spec 03's `death_move_follows`) and is
the only test that pins the table's end (index 151, 152 entries) and the stamp. The references above to
`hook_timing_sits_after_melina_share_guest_first` mean the renamed test. Combination fixes: net_trace `gate_read` (spec
02 rewrote its tail): the timer starts right after the original call, so spec 02's read book and 0x0e drop are timed as
this hook's own part; spec 01's logsend flags test sets the new `names_known` field to 0. PORT item 123 has a "Merged"
line. Gates on the merged tree (all passed): cargo test --workspace, both clippy runs with -D warnings, the release
build, check-source (exit 0, no failures), Cargo.lock unchanged.

### Cross review (2026-12-07, static, NOT run in game)

- **Fixed (important): the partner's character name was never learned.** `world_player_names` read other players'
  copies at entry status 2 only; in this mod's sessions a partner's copy normally sits at 4 (test 8 host run 1:
  "players status/target/mask ... 1:4/4/0x496"; revive_players and boss_rules read 4), so each game learned only its own
  name and revive_players' lines carried the partner's name unmasked into the forwarded copies and the uploads (owner
  decision 9, test 9's check). Now status 2 or 4 (`privacy::copy_name_readable`, as `revive_players::copies`); a copy
  still being built stays out by the player-data pointer check, the in-load guard, `plausible_name` and the 2-32
  character name rule. Test `a_partner_copy_at_status_4_has_its_name_read`. PORT item 123 ("Cross review").

### Review of build 23 (2026-12-07, static, NOT run in game)

- **Fixed (privacy): names that arrive in a message or a file are learned.** Names were learned only from this game's
  own name and the copies in its world, but melina_share also logs the name a Melina bundle carries, and the pending
  file keeps that bundle across runs: in a later run (solo, or with another host) the bundle's player never loads, so no
  name line was written and the upload kept that name. `privacy::learn_name` (the plausible-name check, the scrub's
  learn, the name line once) is now the one way a name is learned (`learn_names` uses it too); melina_share learns a
  bundle's name (`bundle_name`: before the last `|`, also when the ids do not read) before any line prints it, and the
  pending file's entry before its line; handins learns the sender's name in `on_count` and `on_handin`. Tests
  `a_name_from_a_message_or_a_file_is_learned_once`, `a_bundles_name_is_found_before_it_is_logged`. The failure path
  above ("an old name") now covers only a name no line of this run carries with it.
- **Fixed (minor): the summary's flags no longer read the masked copies.** A character named exactly like a lowercase
  word of a flag line (`session`, `coop`, `join`) was masked as a whole word in the staged copy (`-` and `:` end a
  word), so `log_flags` missed its line and the Discord summary lost the flag. `send` now reads the flags from the
  originals of the staged mod logs (`staged_flags(root, names)`); the flags are fixed words, nothing of the originals
  leaves. Test `a_name_like_a_flag_word_keeps_the_flags`. PORT item 123 ("Review of build 23").
