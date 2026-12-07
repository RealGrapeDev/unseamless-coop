# 01 - Boss fog prompts come back: our probe hook passes the game all its arguments

Date: 2026-12-06. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live** (a session log), **static** (read in the code
or, read-only, in the game executable) or **inferred**.
Logs (build 21, test 7): host `run/unseamless-coop/logs/unseamless_coop-1796602075-21820.log` (H), the guest's full
log `dist/session-logs/2026-12-07-00-36-32_Partner_<id>/logs/unseamless_coop-1796602088-24304.log` (G).
The guest's clock reads about 13.0-13.3 s ahead of the host's this run (build 20: 5.6 s; re-check every run); times
below are each PC's own clock.

Source: the boss-fog judge (two investigators, one judge who re-read the logs, the code and, read-only with dumpbin,
the executable; listings stayed in the session scratchpad).

Owner: "Neither the guest or the host could enter through a yellow boss fog wall. The prompt never appeared."

## Goal

- Every script prompt the game builds with EMEVD 3[24] (boss fog walls, imp-statue seals, script levers and lifts)
  shows again, on the host and the guest.
- No hook of ours can again call a game function with fewer arguments than its callers pass: every forwarding hook
  declares its argument count, a table test checks it, and the port script fails when a caller passes more.
- With `door_watch` off at start, the region function is not hooked at all.

## What is true today

The cause (static, high confidence)
- `door_watch.rs` `region_hook` is a `Retn` hook on the action-button region function `0x140A67800`. It calls the
  trampoline with five arguments (rcx, rdx, r8, r9 and the key read at `[rsp+0x28]`).
- The game passes seven. Both call sites in `0x140577F90` (the calls at `0x1405780FA` and `0x140578197`) store the
  key at `[rsp+0x20]` (the callee's `[rsp+0x28]`), a dword 0 at `[rsp+0x28]` (a dummy-poly offset) and a zeroed
  float from xmm6 at `[rsp+0x30]` (a cylinder radius margin).
- `0x140A67800` (three pushes and a 0x80 frame) reads the dword at its entry `+0x30` for all three shape tests, the
  float at entry `+0x38` for the cylinder test only, and the key at `+0x28`.
- Our five-argument call leaves arguments six and seven to whatever lies in our hook's own outgoing-argument area:
  junk.
- The box test `0x140A687D0` adds argument six to the row's dummy poly before the lookup `0x140A66B70`. When the
  lookup fails, the box falls back to the asset's origin.
- Margit's fog row (ActionButtonParam 10000: a box 1.5 x 1.5 x 1.0 m, dummy poly 101): dummy poly 101 + junk is not
  found, the box sits at the asset's origin and never contains the player. The region answers "out"; the condition
  step jumps past the button manager when the region is false (`0x1405781AC`/`0x1405781AE`), so no "Traverse the
  mist" prompt is drawn, on either game.
- Dummy poly 101 exists on the fog asset: on host L5 draw_watch logged 2006[4] with arguments `10001850,101,3`,
  placing the fog effect there (live). Only the junk offset breaks the lookup.

Scope (static + live)
- `install()` hooks the region function whatever `door_watch` says (`solo_rules.rs` about line 257 calls
  `door_watch::install` unconditionally); the switch gates only the condition hook's logging.
- The five-argument forward has been in every build since 13 (2026-12-02; in b743c18 and in HEAD). Every 3[24]
  prompt has been dead since then. Doors use the ObjAct finder path, not 3[24] (plan 2026-12-05b/02); that is why
  build 21's guest door fix worked while fogs stayed dead.
- door_watch summaries for 9005800 / 10001850 (Margit's re-entry fog after the wipe): host L4 asked 6125, reached
  2538, in 0 (later 607/234 and 395/173); guest L9 asked 2274, reached 1229, in 0. The same for 10001800 and the
  Stranded Graveyard fogs 18001800 / 18001850 (live).
- No box row was ever "in" in any log since build 13. The only "in" lines are one-frame hits on cylinder rows (9260 /
  9220 on the guest at G 00:15:00; 9220 / 4200 in test 6), which fit junk in the radius margin (live).
- After the wipe the host stood at (4.4,-3.3,6.7) from H 00:35:02 to 00:35:10, then (-8.5,0.4,-11.9), then back;
  the guest went to the same spots (live). The second spot is not identified (possibly Godrick's 10001800 key).
- `guest_objacts` (build 21) and `no_multiplay_walls` (build 20) are not involved.
- objact_watch's two `Retn` targets (`0x1405C1080`, `0x1405B98B0`) read no stack arguments (only home-space saves
  above the frame); an investigator's two "hits" there are false positives (static, judge).

## Decisions

1. **Forward all seven arguments.** The hook reads the raw 8-byte slots at the entry's `rsp+0x28`, `+0x30` and
   `+0x38` and calls the trampoline as a seven-argument `extern "win64"` function. The float travels as the raw bits
   of its slot: the callee reads it from memory (movss from its stack), so no xmm register needs forwarding.
2. **A shared helper** `forward_with_stack(r, ori, slots)` in `hook.rs` does this for any `Retn` hook; door_watch is
   its first user.
3. **Byte-checked install, fail closed.** Before hooking: both call sites (the dword store at `[rsp+0x28]`, the xmm6
   store at `[rsp+0x30]`, the call) and the callee's two landmark reads (`0x140A67916`, the `+0xC8` read;
   `0x140A67976`, the `+0xD0` read) must read as expected. Any mismatch: no hook, one line. Without the hook the game
   runs its own region test untouched, which is correct.
4. **Install only with `door_watch` on at start.** Off at start: nothing is hooked on `0x140A67800` (one line).
   Switched off later: the hook stays installed but only forwards (neutral, since it now passes everything through).
5. **The arity sweep ships in the same build** (owner's "research risks away" rule; judge's recommendation). Every
   `Retn` hook that calls its trampoline declares how many arguments it forwards; a table test compares that with the
   count its callers write; `scripts/port/check-source.cjs` fails when a known caller writes more stack slots than
   the hook forwards. `flag_sync` (6) and `coop_messages` (5) already forward stack slots: confirm them against their
   callers.
6. **No new switch.** Forwarding the game's own arguments is a bug fix, not a choice; an "off" that kills every
   script prompt is not a useful rollback. The rollback is `door_watch` off at the next start (no hook).

## Research before code (read-only, results go in PORT item 107)

- For every `Retn` hook in the crate (about 75 install sites: `install_retn`, `install_probe_retn`,
  `hook_closure_retn` calls), record: the target, the number of arguments the body forwards, the number of stack
  slots the game's callers write before the call (from each direct caller found by an E8 scan), and whether the
  callee reads anything above its home space. Only door_watch's region target and objact_watch's two targets were
  hand-checked by the judge; an investigator's scan says none of the others reads stack arguments. Confirm it.
- Any target whose callers write more than the hook forwards is fixed in this build the same way, and listed in the
  PORT item.
- Output (listings) only in the session scratchpad; the repo gets addresses and words.

## Changes

Source files use CRLF and are not rustfmt-clean: match the surrounding style. A byte array for a hook site is named
`X_PROLOGUE` next to `X_OFFSET`, so `scripts/port/check-source.cjs` checks it.

### `crates/unseamless-coop/src/hook.rs`

- `pub(crate) fn stack_slots<const N: usize>(rsp: u64) -> [u64; N]`: the N raw 8-byte slots from the entry's
  `rsp+0x28` on, read with `peek` (pure over a reader, so it is testable on a fake buffer).
- `pub(crate) fn forward_with_stack(r: &Registers, ori: usize, slots: &[u64]) -> u64`: calls the trampoline with
  rcx, rdx, r8, r9 and the given slots (match on `slots.len()`, 0 to 4 slots; more is refused at compile time by a
  const assert in the callers that use it).
- `pub(crate) const RETN_ARITY: &[(&str, usize, usize)]`: (hook name, arguments forwarded, arguments the callers
  pass) for every forwarding `Retn` hook, filled from the research step.

### `crates/unseamless-coop/src/door_watch.rs`

- `region_hook`: read three slots (`stack_slots::<3>(r.rsp)`: the key, the dummy-poly offset, the float bits) and
  call `forward_with_stack`. The key used by the probe stays slot 0.
- New constants for the install guard (checked with `code_reads`, the module's own byte check):
  - `REGION_CALL_A_OFFSET` / `REGION_CALL_A_PROLOGUE` and `REGION_CALL_B_OFFSET` / `REGION_CALL_B_PROLOGUE`: the
    bytes from the `[rsp+0x28]` dword store through the call at `0x1405780FA` and `0x140578197` (read with
    `node scripts/port/peek.cjs` before writing them; the store of xmm6 to `[rsp+0x30]` lies in that run);
  - `REGION_READ_DUMMY_OFFSET` (`0x140A67916`) and `REGION_READ_MARGIN_OFFSET` (`0x140A67976`) with their
    instruction bytes.
- `install(base)` gains `door_watch_on: bool`: the region hook is installed only when it is true and all four
  checks pass. Lines below.
- On the first "in region" line of each key in a load, log the forwarded dummy-poly offset and the float's value
  (both expected 0), once.

### `crates/unseamless-coop/src/solo_rules.rs`

- The call at about line 257 passes `live(Live::DoorWatch)` read at that moment.
- `LIVE_NAMES` text of `door_watch` gains "; with it off at start the region function is not hooked".

### `scripts/port/check-source.cjs`

- Add the four new `*_PROLOGUE` arrays (they are found by name, as today).
- Add an arity check: for each target in a small list kept in the script (door_watch region, flag_sync's and
  coop_messages' stack forwards, and any target the research step adds), count the stack stores before each direct
  call in the executable and fail when that count exceeds the arity written next to the hook in the source
  (`RETN_ARITY`). Output: `arity ok` or `arity: {hook} forwards {n}, caller {rva} passes {m}`.

### `docs/PORT-2.7.2.0.md`

- Item 107: the region function's seven arguments, its two callers, the two landmark reads, the box test's use of
  argument six, the fallback to the asset origin, the condition step's skip; the arity table and its results; a
  note that every 3[24] prompt was dead in builds 13-21.

## Live switches

None new. `door_watch` (index 108, on) now also decides at start whether the region hook is installed.

## Log lines

- `door_watch: the action-button region hooked at {site:#x} (7 arguments forwarded)` (replaces today's hooked line
  for this target).
- `door_watch: region hook off (door_watch off at start; the game's own region test runs untouched)`.
- `log::warn!`: `door_watch: the region's callers or reads differ at {rva:#x} — not hooked (the game's own region
  test runs untouched)`.
- `door_watch: L{seq} first in-region for key {key}: dummy-poly offset {d}, margin {f}` (once per key per load; both
  expected 0).
- The existing `in region` / `verdict` / summary lines are unchanged.

## Failure paths (what the player sees)

- A byte check fails: no hook, the game's own prompt logic runs: fogs work, the probe is silent (one warn line).
- A Retn hook found by the sweep with the same defect: fixed in the same build; if a fix cannot be byte-checked, the
  hook is not installed (its feature degrades to the game's own behaviour, one line).
- The fog opens for the host but the guest walking up alone fails: that is the guest-first fog path
  (`guest_boss_fog_first`, never run live), the next thing that can fail; its existing lines name the step.

## Tests

- `hook::tests::stack_slots_come_from_28_30_38_in_order`: a fake stack buffer with 0x1234 at +0x28, 0 at +0x30 and
  the bits 0x3F800000 at +0x38 gives `[0x1234, 0, 0x3F800000]` unchanged.
- `hook::tests::every_forwarding_retn_hook_passes_what_its_callers_pass`: for each row of `RETN_ARITY`, forwarded >=
  passed.
- `door_watch::tests::the_region_hook_installs_only_with_the_switch_on` (a pure `region_install(on, checks_ok) ->
  Install { Hook, Off, Differs }`).
- `cargo clippy -D warnings`, fmt as the files are.

## One-run proof

Before any game run: `node scripts/port/check-source.cjs "<eldenring.exe>"` exits 0, lists the four new prologues
as `matches` and prints `arity ok`.

SEAMLESS-TEST-8 (judge's retest scope, owner decision 3):
1. At Margit's fog (or any boss fog), the host walks up first: both games log `door_watch: L# in region ... button
   10000 entity 10001850` and `verdict 0->1`, and their summaries show `in N v1 M` with N and M above 0. The prompt
   shows; the host passes.
2. Next fog, the guest walks up alone: it gets the prompt and passes (`guest_boss_fog_first` lines: the guest's X12
   set, the host's later entry).
3. One imp-statue seal and one script lever or lift: the prompt shows (every 3[24] prompt changed with this fix).
4. The first-in-region line shows offset 0 and margin 0.

Disproven by: the in-region line with offset 0 and margin 0 and still no prompt (then a later gate refuses: the
verdict line names it).

## PORT item

- Item 107 (above).

## Not doing / still unknown

Not doing
- No change to `guest_objacts` or `no_multiplay_walls`.
- No change to which fog the guest may enter first (the boss_rules design stands until it runs live).

Still unknown
- No live proof yet that the seven-argument forward brings the prompt back (step 1 settles it).
- The exact junk values in the hook frame were never logged (they depend on code generation); the origin fallback is
  inferred from the code path.
- Margit's exact 3[24] argument row (10000, 10001 or 10010): all three have the same shape, so the answer does not
  change the fix.
- The guest-first fog path has never run live.
- flag_sync wrote Margit's 10000851 into the guest's own world (investigator 2): a world-state item for a later plan,
  not this fix.

## Implementation notes

Built 2026-12-06 on build 21 (1a00456); NOT run in any game. Snapshot of crates/ and scripts/ before the edits:
the session scratchpad `impl/snap7-boss_fog/`.

- Research (PORT item 107): the sweep covered 65 `Retn` targets whose bodies call the trampoline. Method, read-only
  with dumpbin: stack depth from each target's unwind info, every memory operand at entry `+0x28` or above (through
  rsp, the frame register and registers copied from them, tail jumps and thunks followed), argument registers and
  xmm0-xmm3 read before written, and each direct E8 caller's stores to `[rsp+0x20..]`. Only the region function needed
  the fix. flag_sync's setter (6) and coop_messages' queue row (5) are confirmed against all their callers; the sweep
  adds net_trace's per-member read (forwards 6, reads `+0x30`, callers pass 6) to the port check's list. spectate_hud's
  gauge fill takes a float in xmm1 and forwards it (not a stack slot). Listings stayed in the scratchpad.
- Deviation (code fact): `live(Live::DoorWatch)` read at install is always the built-in default, because the switch file
  is first read by `live_poll` on a later tick. `solo_rules::door_watch_off_at_start()` reads the file at install,
  like `melina_watch_off_at_start()`; the call passes `!door_watch_off_at_start() && live(Live::DoorWatch)`.
- Deviation (code fact): in both callers the xmm6 store to `[rsp+0x30]` comes before the dword store to `[rsp+0x28]`,
  so each guard run starts at the zeroing of xmm6 (`xorps`) and ends with the call: `REGION_CALL_A_PROLOGUE` at
  `0x1405780DA` (37 bytes), `REGION_CALL_B_PROLOGUE` at `0x140578174` (40 bytes). The read guards are 7 bytes at
  `0x140A67916` and 9 bytes at `0x140A67976`. The entry's own `REGION_PROLOGUE` is in the same fail-closed check set
  (a moved entry writes the "differ" warn line; the hook no longer goes through `install_probe_retn`).
- Small changes of shape: `forward_with_stack` takes `&[u64; N]` and asserts `N <= 4` itself (an inline const block),
  so no caller needs its own assert. `RETN_ARITY` (65 rows, "module: function" names) and `retn_forwards` are used by
  the tests and read by the port script only (`#[cfg_attr(not(test), allow(dead_code))]`). The port script's result is
  the JSON field `arity` (the script prints JSON): `arity ok`, or `arity: {hook} forwards {n}, caller {rva} passes {m}`
  lines that also go to `failures`. Its store scan reads bytes (mov/movss/movsd/movaps/movups/movq to
  `[rsp+0x20..0x58]` with disp8), inside the caller, after its last `sub rsp` and its last E8 call into code, at most
  0x60 bytes back; compared with the disassembly of all 98 callers of the four targets: the same counts.
- The first in-region line prints the key as `event {id} slot {slot} button {abp} entity {entity}`; 300 lines per
  session and one cap line. door_watch.rs now holds the spec's em dash in the warn line (non-ASCII); its LF line
  endings are unchanged.
- No new live switch; `LIVE_FILE_STAMP` stays `[defaults 2026-12-05j]`; only `door_watch`'s text gained "; with it off at
  start the region function is not hooked".
- Gates (final code): `cargo test --offline --workspace` ok (coop 274 tests); both clippy runs `-D warnings` clean;
  `cargo build --offline --release` ok; `check-source.cjs` exit 0, empty failures, the four new guards `matches`,
  `arity ok`; `git diff --stat -- Cargo.lock` empty.

### Review follow-up (2026-12-06, after the implementation; NOT run in any game)

Three reviewer findings, each checked in the code first.

- **Fixed: switched on later, the probe read "not reached" for every key.** Real: with `door_watch` off at start (or a
  failed byte check) the region function is not hooked, so `REGION` stays 0 and every key's summary read `reached 0`,
  which the module documents as "the script's earlier conditions stopped the test". Now `REGION_HOOKED` is set only
  when the hook goes in. While it is false the first test with the switch on writes one line (`door_watch: on, but the
  action-button region function is not hooked (door_watch was off at start, or its bytes differ: see the start lines);
  region answers read 'unhooked' until a restart with door_watch on`), the verdict lines say `(region unhooked)` and
  the summaries end with `(region function not hooked: reached and in not measured)`. Pure `region_text` and
  `summary_text`; test `door_watch::tests::an_unhooked_region_is_named_not_read_as_not_reached`. With the hook in,
  every line is unchanged.
- **Fixed: the stack-forwarding rows of `RETN_ARITY` were numbers copied by hand.** Real: only the region row was tied
  to code. `hook::Arity` (the argument count of an `extern "win64"` function pointer type, for 0 to 8 arguments) is
  now used by each body that forwards stack arguments through its own transmute: `flag_sync::OriginalFn` /
  `CALL_ORIGINAL_FORWARDS` (6; the setter, item lot award, direct item give, flag group rebuild and the hand-in count
  all call it), `coop_messages::OriginalFn` / `CALL_ORIGINAL_FORWARDS` (5; both queue rows), `net_trace::ReadFn` /
  `READ_FORWARDS` (6). The transmutes use those aliases (same signatures as before, so no behaviour change). Test
  `hook::tests::the_stack_forwarding_rows_are_what_their_bodies_forward`: each of those 9 rows and the region row
  equals what its body forwards, and every row whose callers pass more than 4 arguments must be one of the tied rows.
  Test `hook::tests::every_file_that_installs_a_retn_hook_has_arity_rows`: every source file that installs a `Retn`
  hook (`hook_closure_retn`, `install_retn`, `install_probe_retn`; input.rs excluded: OS functions) has rows by its
  file or folder name, and every row's module installs one (24 files today). Left as it is: a new hook in a file that
  already has rows is still caught only by review (install sites sit in loops over tables, so a per-site count would
  not match the rows); the table's doc comment says to add the row, and the port script's target for a stack-taking
  function, with the hook.
- **Rejected: bump `LIVE_FILE_STAMP` so the new `door_watch` text reaches existing switch files.** The finding is right
  that the text alone does not rewrite a `[defaults 2026-12-05j]` file, but this batch's specs 02-13 add switches and
  bump the stamp to `[defaults 2026-12-06a]` ... `[defaults 2026-12-06l]` (README, "Live switches of this batch"), so
  the build 22 file is rewritten from defaults at its first start, with this text. Bumping it here, with no switch,
  would shift the batch's planned stamps. If spec 01 ever ships without any of those specs, bump the stamp then. For
  SEAMLESS-TEST-8's notes: the rollback is `door_watch = off` in the switch file and then a restart (the region hook is
  decided at install only; turning it off mid-session leaves the hook in, forwarding every argument); the value is read
  only from a file with the current stamp, so set it after build 22's first start has rewritten the file.
- Still open (needs a live run): everything in "Still unknown" above; SEAMLESS-TEST-8 step 1 decides the fix.
- Gates on the final code: `cargo test --offline --workspace` ok (unseamless-coop 277 passed, all suites ok); both
  clippy runs `-D warnings` exit 0; `cargo build --offline --release` exit 0; `check-source.cjs` exit 0, failures empty,
  166 guards `matches` (the five REGION_* ones included), `arity ok` (region 2 callers, most 7; setter 88, most 6;
  queue row 3, most 5; per-member read 5, most 6); `git diff --stat -- Cargo.lock` empty. Line endings unchanged:
  hook.rs and flag_sync.rs CRLF, door_watch.rs, coop_messages.rs and net_trace.rs LF, this spec LF.
