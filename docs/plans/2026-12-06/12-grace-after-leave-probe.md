# 12 - No grace prompt after leaving with F10: probe only in build 22

Date: 2026-12-06. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: as in 01. Clock: the guest reads about 13.1 s ahead (the guest's "said goodbye" at G 00:22:32.124 matches the
host's H:26970 at 00:22:19.007).

Source: the grace-after-leave judge (two investigators, one judge; static read-only) and the sweep's point 10. The
judge's confidence in the cause is LOW and it said: not build now. This spec adds log lines only.

Owner: "The guest is unable to touch the grace after pressing f10 to leave the game. This is fixed by the guest opening
the map and teleporting to the grace, causing the prompt to reappear after they reload."

## Goal

- The next run names the gate that refuses the grace prompt after an in-place leave (F10), with a control at a normal
  load, so build 23 can fix that gate without a reload.
- No behaviour change; the map travel stays the workaround (owner decision 3: no automatic reload fallback).

## What is true today

Settled (live)
- The flag and event side of the in-place leave finished at G 00:22:33.4: world type 0, flag mode 0, chr type 0/0
  (G:23850-23853); the flag groups pointed at the own save again (G:23851); the world reset ran (G:23880); the common
  events and 23 block events restarted (G:23884). Event 710's "not my world now" answered 0 at home (G:24159), so its
  home branch ran in the own save. `guest_objacts` put back the 39 rows gated by flag 201 (G:23814).
- The env 19 client flag was not newly set: its setter `0x140EA8610` sets [talkEnv+0x21] only when the main ChrIns
  +0x68 (read via `0x1403EEE40`, ignoring bit 3) is non-zero, and the chr type read 0 at the leave (static).
- From G 00:22:33 to the map travel at G 00:22:58.917 (G:24658) no grace condition ran at all (no "grace level" /
  "grace usable" call), although the player stood near it (objact finder positions G:24654-24656). After the travel's
  load (G:24657-24823) grace checks ran at once (G:24711) and resting worked (G:24822-24823, 00:23:05.9).
- Several "is my world (now)" checks with operand 1 read 0 at home from G 00:22:33.420 on, while the plain "is my
  world" reads 1 (sweep).
- So the gate is per-load grace state that the in-place leave does not rebuild and a load does. Every grace-gate log
  (talk questions, "grace flags", flag writes) is off outside a session, so which gate refused is unknown.
- Refuted: an investigator's "positive marker" (the env-38 polling pair last logged at 00:22:15.07, G:23542, 17 s
  before the F10, and was also silent from 00:23:06 to 00:23:35 after the travel load: its silence proves nothing).

Candidates, ranked (judge)
- (a) The loaded graces' bonfire conditions after the event restart. `leave_events` (switch 66) unloads and reloads
  every loaded block's EMEVD outside a load. The condition (CSLuaEventConditionBonfire, vtable `0x142A6CB88`) is built
  by `0x140590680` -> ctor `0x1405AAF40` -> set-up `0x1405AB760`, which resolves the asset handle into +0x28, finds or
  creates the DB item via `0x1401CA510` and fills +0x30 (level) and +0x34; it is reached by a computed call (most
  likely a block's event-0 RegisterBonfire, not proven). So the restart either duplicates each grace's condition or
  sets one up again outside a load. The block-events unload goes `0x140588290` -> `0x140589700` -> EventMan
  (`[0x143D6F788]`) `0x1405E5560(block)`, which clears four sub-managers (+0x18, +0x88, +0x90, +0x20); whether bonfire
  conditions are among them is not settled.
- (b) check_condition's +0x3E "enemy near" (`0x1405AB640`) after the in-place world reset respawned the own world's
  soldiers around a player standing there (the game's own rule).
- (c) A grace talk script stuck in a state it reached in the session (nothing restarts talk scripts in place).
- (d) A player-side or global button gate: `0x1403F2D30` (ChrIns +0x10 -> +8 == 4, +0x1CA bit 0, module +0xC8 +0x24)
  or the global disables in `0x140A656D0`.
- Weak: flags 200/201, talk_sync's "listened" records, env 19.

Static facts (judge): `0x1401C9AC0` (env 38) and `0x1401C9BC0` (env 37) each have one direct caller, in the talk
dispatcher `0x140EA3B90`, so all "grace level/usable" lines are grace talk-script questions. Env 38 reads the DB item's
+0x12, written only by `0x1401CA490`, called only from check_condition (site `0x1405AB42D`) with the level from the
condition's +0x30. The grace patches (lookup, insert and glow from the own list; level from the own list) are
permanent, applied at startup (G:218-220, 330), so the list choice does not change at the leave.

## Decisions

From the judge's design, kept
- Probe first, under a new switch `leave_watch`, armed for 90 s at `instant_leave`'s switch and for 90 s at every
  own-world load end (the control); never in a session.
- Test sheet: two leaves, one with `leave_events` on and one off (owner decision 1): an A/B for candidate (a) with no
  code change. With it off some own-world events stay ended until the next load.
- `log_grace`'s change key includes r8 (the entity) permanently (today it is per script only, `solo_rules.rs` about
  line 1623, so two graces' answers hide each other).
- No fix in build 22 (owner decision 2: keep the in-place world reset for now; decide after the probe if it shows
  "enemy near").

Kept for build 23 (designed by the judge, not built now)
- A new `instant_leave` stage `Graces` between `Events` and the finish (switch `leave_graces`), run only with no load
  or warp pending, the player alive and the menu gate 0, its branch chosen by the probe: (a) remove the duplicated
  conditions through the EventMan sub-manager's per-block removal (found statically first) or skip only the
  re-registration; (b) no write, report it; (c) restart only the loaded graces' talks while no talk is open; (d) clear
  the gate with the release call a load makes. No automatic reload fallback; a failed byte check turns that step off.
- Hygiene in the same later build: talk_sync forgets its "listened" records when the session ends (its
  `busy_elsewhere` answers env 56 "blocked" for 30 s after a listened talk).

## Changes

### `crates/unseamless-coop/src/leave_watch.rs` (new; log only)

- `pub fn arm(why: Arm)` with `Arm::Leave` (called from `instant_leave`'s `switch_home`) and `Arm::Load` (called from
  `world_load`'s own-world load end); armed for 90 s, only when not in a session. Every line carries
  `since_arm_ms` and the arm kind.
- Once a second while armed, on the game thread:
  - the number of distinct bonfire condition objects per grace entity (from the `gate_grace_check` hook below);
  - for each loaded grace, the DB item's +0x10 / +0x11 / +0x12 (through the existing grace database lookup path,
    `grace_database_ready`);
  - flags 200, 201, 202 and the grace flags of the loaded graces;
  - the verdict of `0x1403F2D30(player)` (a read-only call already proven safe, or its three inputs read directly if
    the call is not byte-checkable: research below).
  Each on change only.
- Reads are guarded (addresses under 0x10000 skipped and logged as unreadable), all under `catch_unwind`; no writes.

### `crates/unseamless-coop/src/solo_rules.rs`

- `log_talk_env`: while `leave_watch::armed()`, its `in_session` gate is dropped for scripts that asked env 37 / 38:
  each (script, question id, args) once, with the answer, [env+0x21], [env+0x22], and env 56's answer (whether the
  script reached the button). Its own budget: 200 lines per arm.
- `gate_grace_check`: while armed, also when the player is not a Client: per condition POINTER and entity, on change:
  +0x28, +0x30, +0x34, +0x3C / +0x3D / +0x3E.
- `log_grace`'s key (about line 1623) gains r8, always.
- Append `LeaveWatch` (140); `LIVE_NAMES`:
  `("leave_watch", "log only: for 90 s after an in-place leave and after each own-world load, the grace talk questions and their answers, the graces' conditions and database entries, flags 200-202, the player's button gate (leave_watch.rs, solo_rules.rs)")`;
  `LIVE_ON` one `true`; stamp `[defaults 2026-12-06k]`.

### `crates/unseamless-coop/src/instant_leave.rs`, `world_load.rs`

- One call each to `leave_watch::arm(...)`; nothing else changes.

### `docs/PORT-2.7.2.0.md`

- Item 118: the grace condition chain (builder, ctor, set-up, the DB item field and its single writer), the block-event
  unload path, the candidates, the probe. Research answer below.

## Research before code (read-only; results in PORT item 118)

- Whether `0x1403F2D30` is safe to call from our tick (no side effects; its prologue byte-checkable). If not, read its
  three inputs directly.
- Not needed for the probe, recorded if found: the caller of `0x140590680`; whether EventMan's per-block removal drops
  the Lua conditions.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `leave_watch` | 140 | on | probe | no arm, none of the lines (the r8 key stays) |

Stamp: `[defaults 2026-12-06k]`.

## Log lines

- `leave_watch: armed ({leave|load}) for 90 s`
- `leave_watch: +{ms} ms ({arm}) talk ESD {esd} asked env {id}({args}) -> {answer}; env+0x21 {a} +0x22 {b}; env 56 -> {c}`
- `leave_watch: +{ms} ms ({arm}) grace {entity} condition {ptr:#x}: asset {h:#x} level {l} +0x34 {x} flags {3c} {3d} {3e}`
- `leave_watch: +{ms} ms ({arm}) grace {entity}: {n} condition object(s); database {10} {11} {12}`
- `leave_watch: +{ms} ms ({arm}) flags 200 {a} 201 {b} 202 {c}; grace flags {..}; button gate {open|closed ({why})}`
- Caps: 400 lines per arm, 2,000 a session, through `door_watch::take_line`.

## Failure paths (what the player sees)

- Nothing changes in play. The guest still cannot touch the grace after F10 until a map travel.
- In the `leave_events` off A/B: some own-world events stay ended until the next load (owner decision 1 accepts it for
  the test).

## Tests

- `leave_watch::tests::arms_after_a_leave_and_a_load_never_in_a_session` (pure arm decision).
- `leave_watch::tests::the_arm_lasts_90_s`.
- `solo_rules::tests::the_grace_log_key_differs_per_entity`.
- `leave_watch::tests::conditions_are_counted_per_entity` (two pointers for one entity -> 2).
- `solo_rules::live_default_tests`: `leave_watch` at 140, on; stamp `[defaults 2026-12-06k]`.

## One-run proof

SEAMLESS-TEST-8 (steps for the guest):
1. After F10 (with `leave_events` on), walk to the grace rested at in the session and to one not rested at; stand 10 s
   at each, press interact, and try a door or an item.
2. Travel by the map to the same grace and repeat (the control: a load-end arm).
3. Rejoin, then a second F10 with `leave_events` switched off in the debug panel; repeat step 1.

Reading the result:
- two condition objects per grace after the leave and one after the load -> (a);
- `+0x3E` set after the leave only -> (b);
- the script never asks env 37/38 or env 56 stays "blocked" -> (c);
- the button gate closed after the leave only -> (d);
- the prompt shows in step 3 but not in step 1 -> (a) confirmed by the A/B.

## PORT item

- Item 118 (above).

## Not doing / still unknown

Not doing
- No fix, no reload fallback, no `talk_sync` hygiene in this build.

Still unknown
- Which gate refused the prompt between G 00:22:38 and 00:22:58 (the talk answers, check_condition's fields, the DB
  item, the player gate or the global disables).
- Whether the event restart leaves two bonfire conditions per loaded grace, or sets one up again outside a load.
- Whether the guest stood at the grace and pressed interact, and whether door or item prompts also failed (that would
  point to (d)).
- What env-38 level 2 vs 0/1 means (2 in the session, 0 after the load, 1 after the rest).
- Whether it happens at every grace or only the one rested at in the session.
- Interaction: once graces work after an in-place leave, the guest's first rest at home triggers its own Melina scene
  unless spec 06's bundle has landed: 06 must ship with or before any fix here.
- The second F10 (G:47746) ran the same in-place switch and the game closed normally at 00:36:30 after a map travel;
  a later Graces stage must add no calls in the frames of a load or warp.

## Implementation notes

Built 2026-12-06 in the parallel copy `re-output/par22/grace_after_leave` (NOT run in game; static checks and unit tests
only). Where the code's facts differed from the spec, the code won:

- **The entity of env 37 / 38 is `[rcx]`, not r8.** Both functions take `rcx` = the address of the talk dispatcher's
  local holding the talk's entity id (`0x140EA4D64` / `0x140EA4E48`, filled by `0x140E9BD70`); r8 is not an argument.
  That address is the same for every grace, which is why build 21's key (rcx, rdx) let two graces hide each other.
  `log_grace`'s key is now `grace_log_key(rcx, rdx, entity)` with the entity read from `[rcx]`, always; the line names
  the entity. The test is `solo_rules::grace_readback_tests::the_grace_log_key_differs_per_entity` (no `solo_rules::tests`
  module exists; the grace tests' module was used).
- **The button gate is read, not called.** `0x1403F2D30` is a leaf with no side effects, but it dereferences the set
  entry (`[chr+0x10]`) and the module block (`[[chr+0x58]+0xC8]`) with no null test, so its inputs are read directly
  (null-checked, no OS memory question) in its own order (`button_gate`, pure), and the whole function (85 bytes) is a
  landmark (`BUTTON_GATE_PROLOGUE`). Closed reasons: entry flags bit 0, entry status not 4, entry flags bit 1 or 2 with
  the module's +0x24 bit 0 clear, ChrIns+0x1CA bit 0.
- **The database item is walked, not looked up.** The game's lookup `0x1401CAAD0` moves a found item to the front of
  the list (a write); the probe walks this save's list read-only with the lookup's own layout (landmark
  `GRACE_WALK_PROLOGUE`, `0x1401CAAF9`, 40 bytes, after the boot patch's site). `grace_database_ready` is used through a
  new `solo_rules::grace_database()`.
- **"Loaded graces"** are the graces remembered from `check_condition` calls and env 37 / 38 questions while the switch
  is on, in any lobby state (16 kept, all 16 reported; see the review below). So the session's graces are reported
  after the leave even if nothing checks them any more (the live symptom).
- **Condition objects per grace** are counted as those checked in the last 2 s (and, separately, all seen in the arm),
  so a condition that was freed and replaced is not taken for a duplicate.
- **Talk "args" are not read.** Reading a question's arguments means calling its argument nodes' virtual getters again
  (the game's expression code, which may hold strings with reference counts); the line carries the entity the same
  call asked about instead (`asked env 38(entity N)`), from the env 37 / 38 hooks inside that call. Env 56 is logged
  for the scripts that asked env 37 / 38 in the arm, on change, including a "blocked" answer from talk_sync's
  `busy_elsewhere` (the hook's early return, not logged before): that is candidate (c)'s "env 56 stays blocked".
- **Switch index, stamp and PORT number.** Per the parallel build's instructions: `leave_watch` is appended right after
  `revive_players` (index 124 in this tree, 125 entries), stamp `[defaults 2026-12-06b]`; the merge assigns the final
  index (the spec's 140) and letter (the spec's `k`). The table-end and stamp pins moved from
  `revive_players_sits_after_forward_priority` to `leave_watch_sits_after_revive_players`. The PORT item is numbered 118
  (the README's number; the build instructions gave no usable number) and placed after 108.
- **Arm placement.** `Arm::Leave` at the end of `switch_home` (after the switch and the snapshot discard, before the
  world reset and the events' restart, so the restart's frames are inside the arm); `Arm::Load` in `world_load::tick` on
  the frame the player becomes active after a load (not at `world_load::bump`, which is the in-place leave itself).
  `solo_rules::in_session` became `pub(crate)`; `solo_rules::tick` calls `leave_watch::tick` every frame (it returns at
  once when not armed; the report runs once a second and never during a load).
- Research answers (PORT item 118): the builder `0x140590680` has no direct caller, pointer or RIP-relative reference
  (a computed call; not found); the EventMan per-block removal's four callees are named, whether the Lua conditions
  are among them is not settled.

### Review fixes (2026-12-06, same copy; static checks and unit tests only, NOT run in game)

Four reviewer findings, each checked in the code first; all four were real.

- **The check order decided which graces were reported (fixed).** `remember` moved a grace to the front on every
  check and the report took the 8 most recent, while the game checks the loaded graces in rounds (the build-21 guest
  log: 10001952..10001958 within 0.1 ms, guest log lines 2487-2497). With 9 or more graces a round, the first one
  checked was always 9th at the report. Now a grace keeps its place when seen again (only its "seen" order and
  "asked" mark change), the report takes all 16 kept, and a new grace on a full list replaces the one seen longest
  ago among those no talk question (env 37 / 38) asked about (the oldest of all when every one was asked about), so
  the grace the player stood at, rested at in the session, is not crowded out by graces only checked. Tests
  `the_check_order_does_not_decide_which_graces_are_kept`, `a_grace_asked_about_is_not_crowded_out_by_checks`,
  `graces_are_remembered_least_recent_out` (replaces `graces_are_remembered_most_recent_first`). Cost: up to 16 list
  walks and 19 flag reads a second instead of 8 and 11.
- **Talk lines repeated on each env 56 change (fixed, and one deviation kept).** The key was the whole tuple, env 56
  included, so every new env 56 answer wrote the script's env 37 and 38 lines again. Env 56 is out of the key now:
  env 37 / 38 once per (script, question, entity, answer, env+0x21, env+0x22), carrying the last env 56 answer; env 56
  has its own line, on change. Kept on purpose (a deviation from the spec's "once"): a changed answer or env byte is
  a new line, because a change after the leave (level 2 -> 0, the button gate byte) is what the probe looks for; the
  200-line talk budget bounds it. The logic moved into the pure `Watch::talk_step` / `talk_written`; test
  `a_new_button_answer_does_not_repeat_the_grace_questions`.
- **"No game call" was wrong (documentation fixed).** The report reads flags through `flag_sync::read_flag`, which
  calls the game's event-flag getter (byte-checked by flag_sync), up to 19 times a second; out of a session while
  armed, `log_talk_env` calls each talk question's own id getter, which the dispatcher has just called. The module doc
  and PORT 118 now say: no write; those two calls only; the grace list and the button gate are read, never called.
- **Lines without the arm prefix (fixed where it could be).** The armed line now starts with the arm prefix
  (`leave_watch: +0 ms (leave) armed for 90 s (L{n}; graces seen before: ...)`, instead of the spec's
  `leave_watch: armed (leave) for 90 s`), and a new arm that replaces a running one first writes
  `... over (a new arm: {leave|load})` for the old one. Left as they are, recorded here: the install line
  `leave_watch: ready ...` (one line a game run, written before the switch file is read, so the switch is still at its
  default then; it says the probe is installed and log only), and door_watch's shared run cap line
  `leave_watch: line cap reached (2000 lines) ...` (its text belongs to `door_watch::take_line`, shared by every
  probe; once a run, after the last arm line, which carries the time and arm). The arm replacement and the armed line
  touch the module's statics and the logger, so they have no unit test.

Still open (needs the live run, SEAMLESS-TEST-8, or later research): the probe itself; candidate (d)'s global disables
in `0x140A656D0` (not probed, as the spec asked only for the player's gate); whether EventMan's per-block removal
drops the Lua bonfire conditions, and the computed caller of `0x140590680`.

### Merge into the repo (2026-12-06)

Merged with specs 03-13 in spec order (static: built and unit-tested, NOT run in game). Final live switch indices:
`leave_watch` 141; stamp letter `k` (the file carries only the batch's last stamp, `[defaults 2026-12-06m]`, 145
entries). PORT item 118. Switch test: `leave_watch_sits_after_spectate_skill` (renamed from `..._after_revive_players`;
adjacency to spec 11's `spectate_skill`; its end and stamp pins removed); the table's end (145 entries) and the stamp
`[defaults 2026-12-06m]` are pinned only by spec 06's `melina_share_guest_first_sits_after_os_check_budget`. Conflict with
spec 13 in solo_rules.rs's talk question hook (after the original call): both let the hook run outside a session, this
spec while `leave_watch` is armed, spec 13 to learn the grace talk's ESD id. Resolved: the hook returns early out of a
session only when neither applies; out of a session it writes this spec's line only while armed (as built) and learns
the ESD id only under spec 13's `learn_grace`, then returns. In a session nothing changed.

