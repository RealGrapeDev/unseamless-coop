# 07 - A guest's touch on a gold sign summons: our own hook no longer switches the sign calls off

Date: 2026-12-08 (plan; decision 2 widened after the plan check). Game: ELDEN RING 2.7.2.0. Paths relative to the repo root. Nothing built or run. Evidence
labels as in 01. Logs and clock as in 01.

Source: the npc_sign_guest judge (report 3, high confidence), sweep A (spec 10), sweep B (B2). Restores 2026-12-07c
owner decision 5 (built in build 24 spec 10, never effective).

Owner: "The guest could see the yellow summon sign, but it said the host could not summon. The host walked up and
summoned the NPC just fine though"

## Goal

- A guest's touch on a gold sign summons that NPC into the host's world through the host's game, as spec 10 designed.
- No module can ever again read its own hook or its own byte patch as "the game's code differs": every byte check in
  the crate reads through every write the mod made, whichever module made it and however it was placed.

## What is true today

The bug (static, our code; live on both PCs in every build 24 run)
- `sign_watch::install` (sign_watch.rs about 457-483) places the add hook on `0x14060BA50` (about line 467), then the
  summon hook on `0x1406F8DB9` (about 477), then calls `install_signs(base)` (about 479). `install_signs`' 13-site `calls`
  byte check (about 1742-1762) includes the sign add; by then that entry holds our hook's jump, so the check fails, the
  WARN "sign_watch: the sign add differs at 0x14060ba50; no game call of the gold signs (summon, add, delete, lookup)" is
  written, and `CALLS_OK` stays false for the session.
- Live: host log line 341 at 07:53:12.96; the guest upload G2 line 345 (guest clock 07:59:34.59), 30 us after "the NPC
  sign add hooked at" the same function.
- Static: `check-source.cjs` on the clean exe reports every SIGN_* landmark "matches", failures []: the runtime
  difference can only be our own hook.

From `CALLS_OK` false to the owner's message (live)
- `npc_found` returns false -> `answer_request`'s `npc` false -> `npc_signs::host_answer` returns `Summon::Busy`. The host
  logs "sign_summon: request NPC 10000716 from a guest -> busy (party 2/6)" at 08:16:44.375, 47.207, 58.633 and
  08:17:01.585; the guest "result busy after 308/393/410/358 ms" and showed "The host cannot summon right now".
- Every other input was good: the host showed the sign (verdict y from 08:16:25.76), party 2/6, the host alive and
  active. The host's own touch at 08:17:03.27 (caller rva 0x5b20c1) summoned.
- No game check refused and the game wrote no refusal: the guest's own summon never runs (our hook returns 0 for the touch
  at 0x5B20C1, by design); the only game text was the touch's broadcast 0x0e family 0x36 id 4058 ("Summoning another
  cooperator..." on the guest, "Summoning cooperator..." on the host about 80 ms later), both hidden by our filter.
- The delivery half is proven live: after the host's own touch, flag 10002164 came on through
  `CS::PartyMemberInfo::Update_PartyMemberState` at H 08:17:13.297 (world 0) and G 08:17:13.92 (world 1), and both games
  had the game's (hidden) "Sorcerer Rogier summoned as a cooperator" row.
- The same flag silently disabled the guest's field-sign mirror (`mirror_step`), copy deletes including delete-on-leave
  (`delete_copy`), the "guest copy gone" lines, and the view line's rule and region terms ("rule ?, region ?").
- Overlap audit (static): no other `calls` entry overlaps a hook; only `solo_rules` also byte-checks `0x14067B5D0`, which
  nothing hooks.
- The bug class is wider than `door_watch` (plan check concern 7; static, our code, counted 2026-12-08): byte checks are
  made by `patch::code_matches` (21 call sites), `door_watch::code_matches` (about 34) and 17 module-local `code_reads`
  helpers (about 83 calls); hooks are placed by `door_watch::install_probe_retn` (7 sites) and directly with ilhook's
  `hook_closure_*` (78 call sites in 43 files); byte patches by `patch::overwrite_landmark` / `nop_landmark`. None of
  these records what it wrote, so any check placed after another module's write over the same bytes repeats this bug.

## Decisions

1. **Check before hooking.** The 13-site check runs first in `install`, before any hook; every differing site is logged.
2. **Harden the whole bug class, crate-wide:**
   - One registry of the mod's own writes, `patch::OURS`: (site, original bytes) for every range the mod changed.
   - Every hook goes through one place: `hook::place_retn` / `hook::place_jmp_back` / `hook::place_jmp` (thin wrappers
     over ilhook's `hook_closure_*`) snapshot 32 bytes at the site before the hook and after it, and record exactly the
     bytes that changed with their originals (so the stolen length needs no decoder). `install_probe_retn` and the 78
     direct `hook_closure_*` calls are switched to the wrappers (mechanical; the closure and options unchanged).
   - Every byte patch records the same way (`overwrite_landmark`, `nop_landmark`, and any direct `write_volatile` to
     code found by research 1).
   - Every byte check goes through one place: `patch::code_matches` compares against live memory overlaid with
     `OURS`' originals; `door_watch::code_matches` and the 17 local `code_reads` helpers become calls to it (their
     signatures kept). A mismatch left inside a recorded range logs "...differs at X: our own {hook|patch} of {name}
     sits there"; outside, the old warning.
   - A source test keeps it so: no file but `hook.rs` names `hook_closure_`, and no file but `patch.rs` reads code bytes
     for a comparison (a scan of the crate's sources in a unit test, the way the live-switch tests scan names).
   - Calling a hooked entry is fine: the hook forwards.
3. **No behaviour change otherwise:** the host-run summon of spec 10 decision 2 is unchanged; no wire change; no new
   switch (`guest_npc_signs` 177 stays the behaviour switch).
4. Related, not built (owner decision 6): if the next logs show a host far from a boss has no sign for a guest's request
   ("host block loaded n", "no sign"), a later spec lets the host's game add its own copy of that sign and summon it.

## Research before code (read-only, results go in PORT item 149)

1. Cross-module overlap audit (grep and the install order): every byte check (`patch::code_matches`,
   `door_watch::code_matches`, each module's `code_reads`, landmark resolves) and every write to code (`install_probe_retn`,
   every `hook_closure_*` call, `overwrite_landmark`, `nop_landmark`, any direct code write), in `solo_rules`' and each
   feature's install order. The item lists each (module, site, length) and every check whose range overlaps an earlier
   write, and which of them decision 2's overlay now reads correctly. Any code write that cannot go through the
   wrappers (a write made by another library, a hook placed by the SDK) is listed and its range recorded by hand at its
   install. Decision 2 is not narrowed: if the audit finds a check the overlay cannot serve (a check of bytes that a
   hook moved elsewhere, e.g. a trampoline), that check is reordered before the write, like decision 1.
2. Lock check: `host_frame` runs `answer_request` with the SIGNS lock released (requests taken with `std::mem::take`, then
   the lock dropped); `summon_hook` -> `read_summon` / `note_summon` for an Unknown caller (our tick) does not take the
   SIGNS lock re-entrantly or spend the OS-check budget in a way that blocks the summon. If either does: skip the probe
   read when the caller is our own tick (a thread-local `HOST_TICK_SUMMON` flag around the call, mirroring
   `MIRROR_ADDING`).
3. The tick summon: re-read PORT 135 research 2 and the add-time caller `0x1406FEDB0`; confirm the NPC path needs nothing
   from the touch handler's state set before its call at `0x1405B20BC` (the touch-state reset `0x1406FADF0` runs after;
   the 0x0e id 4058 broadcast is only text). If something is needed: replay that minimal state from the tick, or call the
   touch handler's inner step on the host. Never let the guest's own summon run (it would add the NPC to the guest's
   party, not the host's world).
4. `check-source.cjs` after the change: all SIGN_* still match; it reads the new CALL_CHECKS / HOOKS tables if it scans
   sign_watch's constants.

Stop rule: research 3 finding the tick summon unsafe with no replay -> the host summons only on its own touch (build 24),
and the guest's request answer says "busy (tick summon unsafe)"; decisions 1-2 still ship (they re-enable the mirror and
the delete-on-leave).

## Changes

### `crates/unseamless-coop/src/sign_watch.rs`

- Split the 13-site byte check out of `install_signs` into `fn check_calls(base) -> bool`; in `install`, when signs are
  on, call it first and store `CALLS_OK`; then place add, summon, context and delete as today (the add and summon hooks
  keep their own check-then-hook). One WARN per differing site; when all match one INFO line.
- Pure `CALL_CHECKS` and `HOOKS` tables (offset, stolen length = prologue length) and an install step list for the test.
- The request line gains its failure names (below). Paths that go live for the first time (the host tick summon, the
  guest mirror `add_copy` through our forwarding add hook with `MIRROR_ADDING`, `delete_copy`, the view line's rule and
  region calls) are re-read once by the builder; all are already guarded by the caller filter, `catch_unwind` and caps.

### `crates/unseamless-coop/src/patch.rs`, `hook.rs` (built in step 0, before spec 01; see the README's build order)

- `patch::OURS` (a small static list behind a mutex, appended at install time only), `patch::record_write(name, site,
  before, after)`, the overlay in `code_matches`; `overwrite_landmark` / `nop_landmark` record.
- `hook::place_retn`, `place_jmp_back`, `place_jmp`: snapshot, place through ilhook, record. Each takes the hook's name
  for the lines.

### Every module that hooks or byte-checks (mechanical)

- The 78 direct `hook_closure_*` calls (43 files) call the wrappers; `door_watch::install_probe_retn` uses
  `hook::place_retn`; `door_watch::code_matches` and the 17 local `code_reads` helpers call `patch::code_matches`. No
  logic changes; each file's own spec ownership is unaffected. Specs 01-06 and 08-14 write their new hooks and checks
  with step 0's wrappers from the start (their copies are made from the step 0 base), so this switch covers build 24's
  call sites only; the source-scan test lands here and holds for every spec merged after.

### `crates/unseamless-coop/src/door_watch.rs`

- `install_probe_retn` through `hook::place_retn`; `code_matches` delegates to `patch::code_matches`.

### `docs/PORT-2.7.2.0.md`

- Item 149 (the install order, the overlay rule, the registry, the audit's list); item 135 gets a pointer.

## Live switches

None new. `guest_npc_signs` (177) stays. Progress kinds unchanged (57-61). Mixed builds: the wire is unchanged; build
24's `decode_result` rejects a 5th field and any unknown code, so none is sent. A build 25 host with a build 24 guest
works fully; a build 24 host with a build 25 guest stays "busy" as today.

## Log lines

- Start, both games: `sign_watch: the gold signs' game calls read as charted (13 sites)`, or one WARN per differing site
  (a check over our own hook names that hook).
- Host per request: `sign_summon: request NPC {e} from a guest -> {answer} (party {p}/{l}; ready {y} [alive {y}, active
  {y}, scene {n}], walked {y}, sign {y}, shown {y}, npc {y|n}, calls {on|off}, host block {b} loaded {y|n})`.
- Host after its call: `sign_summon: summoned NPC {e} for a guest (party {p}/{l})`, then within 20 s one of `NPC {e}
  joined for a guest after {s} s (party {p2}/{l}, summon flag {sf} on)` or `NPC {e} not joined after 20 s (party {p},
  flag off, sign shown {y|n})`.
- Guest: the existing `result {r} after {N} ms`, the flag_sync line for the summon flag through PartyMemberInfo, the
  first-time mirror lines and the view lines with real rule and region values.

## Failure paths (what the player sees)

- The host cannot summon (party full, no sign, busy): the guest sees the host's reason, as spec 10.
- A check still fails for a real game difference: the WARN names the site; the guest's touch answers "busy" as today.

## Tests

`sign_watch::tests::no_call_check_reads_an_entry_this_module_already_hooked` (every call check overlapping a hook range
of this module runs before that hook); `patch::tests::a_check_over_our_own_hook_reads_the_saved_bytes`,
`a_check_over_our_own_patch_reads_the_saved_bytes`, `a_real_difference_outside_our_writes_still_fails` (on byte
buffers); `hook::tests::only_the_changed_bytes_are_recorded`; `patch::tests::no_module_hooks_or_reads_code_bytes_outside_hook_and_patch`
(the source scan).

## Proof from normal play (no test sheet)

At every start: "read as charted (13 sites)" on both games. The next gold sign the guest touches: the host's "-> summoned"
and "joined for a guest after N s", the NPC in both games, and the guest's "result summoned".

## Still unknown

- Whether the host's tick call of `0x1406F8DB0` (not from its touch) produces a join in game (never ran live; the
  follow-up line answers it).
- How the mirror and view paths behave now that they run for the first time.
- R1's far-host case (does the host's sign map hold a sign whose block it has not loaded?); what Seamless does.

## Implementation notes

Built 2026-12-08 (built, NOT run in game; PORT item 149). Where the code and this spec differed, the code won:

- Step 0 was not in the base copy, so it was built here (patch.rs registry and overlay, hook.rs wrappers, the
  mechanical switch).
- Call sites: 76 direct ilhook calls in 42 files (door_watch's `install_probe_retn` among them), not 78 in 43; the 17
  `fn code_reads` helpers are as stated.
- `record_write(name, kind, site, before, after)` takes a kind (hook or patch) for the "our own {hook|patch}" line.
- `patch::apply(addr, bytes)` became `apply_named(name, addr, bytes)` (every caller names its patch; the old name was
  left unused). Direct code writers outside patch.rs record too: session_probe's `patch_bytes`, solo_rules'
  `write_code_byte`.
- Extra helpers in patch.rs: `code_bytes`, `code_view` (bytes read through our writes, for a call's target or a log
  line), `live_code` / `live_view` (raw bytes, only where a check must see a jump already there: session_probe's
  `hook_allowed`, travel's jump test), `call_target`.
- Not in the spec, added to keep the safety the live checks gave: `hook::place_*` refuses a hook over one of our own
  hooks, and a code write over one of our hooks is refused (stay_connected's and session_probe's checks were also
  double-hook guards; through the overlay they pass).
- The source-scan test flags a fixed list of raw code-read forms (and a `code_reads` that does not call
  `patch::code_matches`), not every possible read.
- "host block": the guest sends block 0 in its request, so the line uses the host script's placement of that sign;
  "?" when neither is known. "joined" is the sign's summon flag on or the party larger than before the call.

Review fixes (2026-12-08, built, NOT run in game; PORT item 149 "Review fixes"):

- A second check-after-own-hook was found: solo_rules' `local_session_id` checks the getter `0x140256000` that
  `install` hooked (`gate_local_id`). Build 24 always read the jump there (0, the claim used the Steam id); it now reads
  the live bytes on purpose (`patch::live_code`), so build 24's behaviour is kept and the getter is never called through
  our own hook from there. Item 149's audit names it.
- The audit's per-site list (module, name, site, length) is written at every start: `record_write` logs one INFO line per
  write (`patch: recorded our own {hook|patch} of {name} at {site} ({n} bytes in {r} range(s), {start}..{end})`).
- `code_matches` compares the live bytes first (no allocation, no lock) and takes the registry's lock and the overlay
  only on a live difference (`flag_sync::flag_value` runs inside the game's flag-setter hook).
- Guest copy deletes go through the pure `delete_step`: only while the player is active, only in the load the copy was
  added in, only while a sign of that NPC is in the map (the game's delete takes the first sign of that NPC); else one
  line. `delete_on_leave` uses it too; a waiting delete goes with the leave's list.
- Follow-up waits are removed by their own start (`remove_done`), not by NPC: a second summon of one NPC keeps its line.
- The request line's `loaded` (a game call) is read only while the host is ready; else `?`.
- Tests: `patch::tests::a_live_match_skips_the_registry`, `sign_watch::tests::a_second_summon_of_the_same_npc_keeps_its_own_wait`,
  `a_copy_is_deleted_only_while_active_in_its_own_load_and_present`.

## Build 25 merge

- Build 25 merge (2026-12-08): no switch, PORT item 149. Merged after specs 01-06, so its source-scan test then held
  for every spec: the hooks and byte checks that specs 03, 04, 05, 06, 08 and 09 wrote with ilhook or raw reads
  (their copies had no step 0 wrappers) were converted to `hook::place_*` and `patch::code_matches` at the merge.
