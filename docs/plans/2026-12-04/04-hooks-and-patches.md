# 04 - Hook collisions, the patch that never applies, and silent no-ops

Date: 2026-12-04. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live** (a session log), **static**
(read in the code, in ilhook 2.3.0's source, or in the game image's listing) or **inferred**.
Logs used: the build-16 host log `run/unseamless-coop/logs/unseamless_coop-1796342898-5248.log`
and the same night's guest log `unseamless_coop-1796342909-26484.log` (under
`dist/session-logs/`, the Partner folder of 2026-12-04).
Checked on 2026-12-04 against the working tree (with its uncommitted changes in `door_watch.rs`,
`flag_sync.rs`, `solo_feel.rs`, `solo_rules.rs`) and against the listings. What the check changed
is listed at the end of "Decisions".

This spec is implemented before the session spec of the same batch (`01-session-reopen-and-items.md`).
Where both touch `session_probe.rs` this spec leaves the file in the shape that spec expects: one
hook on `0x1423FF8B0` labelled `session-wait`, `log_session_wait_handler` and its two statics
kept, `VMETHOD_TARGET_CAPTURED` and `SESSION_FAIL_LOGS` kept. That spec then retires the rest of
`join_swallow_fail` and adds the hook registry; this spec adds neither.

## Goal

- A failed join can no longer freeze the game: one byte-checked hook sits on the game's session
  `Fail(code)` function instead of two hooks that decode each other.
- Every hook that lost its site to another module gets its data again (the ceremony logs, the
  reload trace, the save log), with one owner per site.
- The partner-smoothness change (network thread every 8 ms) takes effect for the first time,
  but only while both players are settled in the world. A join and each game's own loads keep the
  proven 33 ms.
- Nothing fails silently any more: each no-op named here either works, is removed, or writes one
  line that says why.
- A landmark that can never match in a running game is caught when a build is published.

## What is true today

Two hooks on `Fail(code)` (`0x1423FF8B0`)
- static: `SESSION_WAIT_HANDLER_OFFSET` and `SESSION_FAIL_OFFSET` in `session_probe.rs` are the
  same address. Both are installed by `install_stall_b_trace` (`session-wait`, then
  `session-fail`), neither byte-checked. The function is `Fail(code)`: it finds the session's step
  holder through `[session+0x18]` -> `[..]` -> `+0x10`, keeps the first error code at
  `holder+0x28`, then tail-jumps to the step setter `0x142403C10` with the step `0x1424003B0`.
- static (ilhook 2.3.0, `x64.rs` `get_moving_insts` / `modify_jmp`, `x64/move_inst.rs`): the second
  install decodes the first hook's `jmp [rip+0]` and its 8 address bytes as code. If those bytes
  are not valid code it fails; otherwise the moved jump is rebuilt as "push the qword at site+6,
  return", read at run time, and `modify_jmp` has just written the second trampoline's own address
  there. The first call loops forever.
- live: guest log `gate-trace failed to hook session-fail: Disassemble`. Host log: both
  `hooked session-wait` and `hooked session-fail` at the same address. So build 16's host was one
  `Fail(code)` call from a hang and its guest had no fail trace.
- live: `Fail(code)` is really called. Two older joiner logs (forwarded logs `1796087567-28780`
  and `1796088000-24616`) show `session-wait — 0x1423ff8b0 status=0x8114000200000002` on join
  attempt 2; the game went on and attempt 3 followed 1200 frames later (inferred: that build had
  one hook at the site, or the call would not have returned).
- static: the caller is the join-check step `0x142402A70` (calls at `0x142402AF9` and
  `0x142402BA3` through vtable `+0x118`). It polls a finished request each time it runs; a
  swallowed failure leaves the step in place, so it would run again every frame.
- live / inferred: the "guest hung on a second join to a gone host" of join11 run 4
  (`session_probe.rs`, comment on `WAS_CLIENT`) fits the two-hook loop: no log anywhere has a
  `SWALLOWED` line, so the swallow itself has never executed.

The helper's two hooks (`0x1423FEF74`, `0x1423FEF7C`)
- static: the helper `0x1423FEF10` keeps the session in `rdi` (set at `0x1423FEF26`, still used
  at `0x1423FEFA0`), loads `container = [session+0x58]`, `vtable = [container]` and calls
  `[vtable+8]` at `0x1423FEF79`. The `0x1423FEF7C` hook steals 18 bytes (`test`, `je rel32`,
  `lea`, `call rel32`); the `0x1423FEF74` hook steals 14 and overwrites the first hook's jump
  opcode but not its pointer slot.
- live: it works (host: `vmethod-target CAPTURED` then `gate4-vmethod ... al=1`), but only in
  this install order and only through ilhook's handling of a foreign jump. No branch targets
  either window (static).

Sites lost to another module
- live (both games): `pseudo_multi: ceremony start (log) ... not hooked` and
  `ceremony cleanup (log) ... not hooked`: `session_probe`'s unguarded `move-arm` /
  `move-run` tracers took `0x1409FC780` and `0x1409FC150` first.
- static: `0x1409FC780` uses `rcx`, `rdx`, `r8` only and `0x1409FC150` uses `rcx` only (no read
  above the home space, no xmm argument); the stolen windows are 16 and 14 bytes with no relative
  instruction. `pseudo_multi`'s four-register forward is correct for both. live: the same forward
  already runs on the build-16 host (`pseudo_multi: NPC host registered: ...`).
- static: `pseudo_multi::install` is called only from `solo_rules::install`, which returns at once
  when `gameplay.solo_rules` is off.
- live (both games): `solo_feel: the save write at ... does not read as expected; not hooked`:
  `grace_watch`'s save-entry hook owns `0x14067CC40`.

`suppress_leave`
- static: `session_probe.rs` writes `B0 01 C3` at `0x140DE5B80` with no byte check. The function
  opens by copying `rsp` to `rax`, saving `rbp`, `r14` and `r15`, setting `rbp` and reserving 0x80
  bytes of stack (six instructions, none relative). live: applied on both games.
- static: the shipped settings (`dist/friend-settings.toml`) set `suppress_leave`,
  `join_swallow_fail` and `gameplay.solo_rules` to true, so every branch below that depends on
  them is the one both players run.

The landmark that never matches (`solo_feel.rs`, "areas: no multiplayer spell restriction")
- live (both games): `patch 'areas: no multiplayer spell restriction': landmark not found or not
  unique`. Its twin ("item restriction", the `+0x2E` getter `0x1406F38A0`) applies.
- static: the two getters are 8-byte functions 16 bytes apart; the padding between them at
  `0x1406F38A8` holds the 8-byte address `0x14009BC97`. The failing landmark starts with the high
  half of that address. inferred: the loader relocates it (live: the image is rebased, hooks log
  at `0x7ff6...`), so those bytes differ in a running game. `check-source.cjs` scans file bytes
  and passed it. `resolve_landmark` scans the loaded image.
- static, new in this spec: fixing the landmark would do nothing useful.
  - The `+0x2F` getter `0x1406F38B0` has one caller, the predicate `0x1409FAB60`:
    `[PMI+0x20] > 1` OR the area row's `+0x2F` byte (`PMI = [GameMan+0xD90]`).
  - `[PMI+0x20]` is written by PMI's per-frame update at `0x1409FE006`: the session roster's
    entry count (`([G+0x80] - [G+0x78]) / 0x100`), at least 1. live: the roster is 2 in a
    two-player session. So with a guest present the predicate is true whatever the getter says.
  - The predicate has three users: the item check `0x14068F310` (call at `0x14068F4B4`), where it
    only decides whether goods id 150 (Furlcalling Finger Remedy) may be used; `0x140C98C00`,
    which ends a `PlayerGameData+0xDF` state when the predicate is false; and `0x1409FAC10`
    (used at `0x140C98F59`, an item refund path that calls the direct item give `0x1405EBC80`).
  - So the patch could only change a player who is alone, in an area whose row has `+0x2F` set:
    base-game behaviour, including a state-cancel and refund path this mod has never run.

`quick_net_tick` (`net_watch.rs`)
- live: no `net: network thread` line in any log. The period was never changed.
- static: the walk needs `[sub+0x10] == 1`. That state is stored only inside the game's own
  bring-up `0x140CAD600` (at `0x140CAD7F7`; `3` on failure, `9` for a disabled sub). This mod
  calls the establish handler `0x1423F67D0` itself, so the state is never 1.
- live: every other link exists. Host: the driven establish reaches the native builder and
  `holder[+0x10]` is a wrapper with vtable `0x14327BF80`; the driven container is
  `[CSSessionManager+0x60]`. Guest: `conn-graph` shows the wrapper vtable `0x14327BF80` and
  `[wrapper+8]` with vtable `0x14327C238`. The worker ticks every 33.5 ms on both.
- static: the bring-up runs on three singletons with one layout (`0x140CAE1C4`, `0x140CAE1D9`,
  `0x140CAE1F2`). The session's own is `CSSessionManager + 0x48`.
- live: on the guest the manager's address lies inside the game image (static memory).
  inferred: it outlives a session, so a period left at 8 ms would still be there at the next join.
- live (host): the socket manager its receive drain runs on is a heap address, outside the image
  (`host-worker-drain` lines). inferred: the host's natively built thread manager is heap memory
  too and belongs to its session; a new session builds a new one, which starts at 33.
- static: `[sub+0x10]` is a `u32` state and `[sub+0x20]` a one-byte enable flag (the bring-up's
  own reads at `0x140CAD620` and `0x140CAD63B`).
- static: `net_watch::tick` runs on the game thread from `features/session_actions.rs`
  (`module_ticks`), after `solo_rules::tick` and `flag_sync::tick` (which hands the guest's "rest
  now" word to `instant_join::on_rest`) and before `show_players::tick` and `instant_join::tick`.
  The instant join's switch itself runs earlier in the frame, in the hook on InGameStep's update.
- static: `instant_join::rest` (the world reset) runs on the guest when its in-place join is done,
  on the host when the guest's word arrives, and on a guest's instant leave; nowhere else.
- inferred: a real load of this game empties its player set (`rebuild_players.rs` exists because
  the other members' characters go missing in this game's reload), so "the other player's
  character is in this game" is false during it even if `join_speed`'s step hook is missing.
- live: the host's protocol word stays 6 (Ingame) during its own loads (no session change line at
  its load of 00:13:31), so the protocol alone does not show a load. static:
  `join_speed::loading()` is true while this game's own MoveMapStep load runs.
- live (build 16): `net: peer-... — in ~30 packets/s ... | out ~30 packets/s, longest gap 34 ms`.

`ask_owners` after an instant join (`solo_rules.rs`)
- static: `ask_owners` asks only when `world_load::seq()` changes; an instant join never changes
  it.
- live: no wrong owners in build 16. The guest read the host's owner table (packet 0x36) at lobby
  Client, protocol 1, 30 ms before the instant join; its next line reads `block owners known 2`.
  The host sends the table at other moments too (`the host claimed new blocks`), and the guest
  reads it in protocol 6 and 7.
- inferred: if the join-time table were ever missed, the guest would know no owner and the host's
  map characters would stay inactive until the host's next claim or the guest's first load.

Other duplicates
- static: a scan of every code address in `crates/` finds no other two hooks on one site. Shared
  addresses elsewhere are a hook plus a call (checked at install, before the hook goes in) or
  already handled (`travel.rs` `entry_ok` accepts a hooked warp core). Every module except
  `session_probe` byte-checks before hooking, so a second hook refuses with a line;
  `session_probe` installs first and most of its hooks are unguarded.

## Decisions

Critic problems

1. **The merged Fail hook would switch on a swallow that has never run - accepted.**
   Checked: `Fail(code)` is called live on a joiner; the join-check step would re-run every frame
   under a swallow, up to 600 times. The merged hook is **log-only**: it never changes `rcx`.
   The decoy session, the swallow counters and `SWALLOW_MAX` are removed.
   After this spec `join_swallow_fail` only has its other half (the leave-by-id swap at
   `0x1423FA4A0`), untouched here; the session spec retires that too. A joiner whose join fails
   behaves exactly like the build-16 guest (one hook failed there): the session leaves and the
   driver retries after `JOIN_RETRY_FRAMES`.
2. **The repaired landmark would apply the `+0x2F` patch for the first time - accepted, and the
   patch is removed instead of repaired.** Checked in the listing (see "What is true today"): in a
   session with a guest the patch cannot change anything, and alone it changes base-game
   behaviour. No own switch is needed for a patch that no longer exists. `solo_items_spells`
   keeps exactly its three live-proven patches. The critic's research questions are answered for
   `[PMI+0x20]`; the meaning of `PlayerGameData +0xDF/+0xE0/+0xE1` no longer matters because
   nothing near them changes.
3. **The 8 ms period would first take effect inside the join - accepted and widened.** The fast
   period is held only while the session is settled, and is dropped the frame it stops being
   settled. That covers the first join, later joins on a host that keeps its session and each
   game's own loads. Two cases need their own rule (added at the check):
   - The host during a guest's instant join. The host has no join stage of its own, and its 10 s
     could run out while the guest still waits for its blocks (up to 10 s). So the settle clock
     starts again at every world reset this mod runs (`instant_join::rest`, which the host runs
     when the guest's join is done): on both games 8 ms starts no earlier than 10 s after the
     join's world reset.
   - A session that ends while the period is 8 ms. A thread manager inside the game image (the
     guest's, live) outlives the session and would run the whole next join at 8 ms. It gets 33
     back on the frame the session ends: the remembered address is written only if it lies inside
     the image, still carries the thread manager's vtable and still reads 8. A manager outside the
     image (the host's) is never touched after its session.
   While the partner loads, this game drops to 33 ms when the partner's character leaves its
   player set (inferred; the run shows it). The chain is reported without writing as soon as the
   session exists.
4. **The trailing `C1 C5` of the new pattern is unproven - moot.** There is no new pattern.
5. **The host cannot tell the join-time ask from the load ask - accepted.** The join-time ask
   carries id 1 and the host logs a different reason. An older build ignores the id.

Design claims re-checked, and what changed

- `Fail` entry bytes: confirmed from the listing (four instructions, 16 bytes, none relative,
  each with a single possible encoding). The one branch the listing shows into the window comes
  from undecodable padding, not code.
- The 18-byte `0x1423FEF7C` window and both rel32 values: confirmed by arithmetic. A unit test
  recomputes them from the addresses.
- ilhook's rebuilt jump reads its target at run time: confirmed in its source.
- `0x140DE5B80` prologue: confirmed by instruction lengths. Two of its instructions (the copies
  of `rsp` into `rax` and into `rbp`) have two possible encodings; the spec uses the form every
  other live guard on this image has (`48 8B C4`, `48 8B EC`; `grace_watch`'s save-entry guard and
  `pseudo_multi`'s team-read guard carry the same two). `check-source.cjs` must say `matches`
  before any game run.
- Network singletons: the design walked all three and left "do they share a manager" unknown.
  Only the session's own (`CSSessionManager + 0x48`) is walked now; the session worker hangs
  there (live), and the other two are not needed.
- Owner ask at the join: the design always asked. It now asks only when the table is missing or
  has blocks without an owner, so the proven flow sends nothing new; the counts are logged either
  way.
- Relocation check: the changing bytes of a relocated address are `+2..+5` (the low 16 bits and
  the two top bytes stay). The check fails only on those.
- A refusal of a site that already holds a hook is added by the session spec (its registry in
  `place_jmp_back_hook`, which also refuses a site that begins with `E9` or `FF 25`). This spec
  adds no second one. Static cross-check for that rule: of the 120 addresses `session_probe.rs`
  names that the listings show as instruction starts, none of the hooked ones begins with a jump
  of the game's own.

What changes on the path that works today (build 16), and why

- `Fail(code)`: the host gets one hook instead of two (with two, its first `Fail` call could not
  return). The guest keeps exactly what it ran: one hook, no swallow of `Fail`, the leave-by-id
  swap.
- The helper: one hook does both jobs. Its 18-byte window is the one that already ran live.
- `0x1409FC780` / `0x1409FC150`: with `gameplay.solo_rules` on they are hooked by `pseudo_multi`
  (retn hook, four-register forward) instead of `session_probe` (jmp-back). Both functions take
  register arguments only (static). The one-run proof has a row for the forward.
- The save entry: one more read-only log call inside the hook that is already there.
- The host-validity gate: the same three bytes, written after a check.
- The network period: 8 ms from 10 s after the session settles (existing switch
  `quick_net_tick`).
- The owner table: nothing new is sent unless the table is missing or has gaps.
- The `+0x2F` patch never applied, so removing it changes nothing.
- Nothing here has to be seen by a player. No `notify` toast and no `coop_messages::show` line is
  added; every new line is a log line for the owner.

What the check of 2026-12-04 changed in this spec

- Every name was checked against the working tree. `Link` got unambiguous names (the old "sub" and
  "manager" each meant two things), the unreachable-chain line got its own reader (`chain_text`),
  `session()` stays and `session_view()` is added beside it, the tests name their modules.
- Added: the settle clock restarts at a world reset, and 33 is put back at a session's end into a
  manager inside the image (Decision 3).
- Added: the "stays at 33 ms" line prints only if 8 ms never started in the session (it could
  otherwise print during a load that happens to run at the 60 s mark). A foreign period is logged
  once per value, not at every poll.
- Added: with `gameplay.solo_rules` off, `move-arm` and `move-run` are byte-checked with
  `pseudo_multi`'s two guards before `session_probe` hooks them (the only unguarded hooks this
  spec touches).
- `others_here + 1` is a saturating add. The player-set walk is skipped while an earlier term
  already says "not settled".
- Instruction sequences in prose and in code comments are now described in words; only guard
  bytes remain.

## Changes

Source files use CRLF and are not rustfmt-clean: match the surrounding style. Byte arrays for
hook sites are named `X_PROLOGUE` next to `X_OFFSET`, so `check-source.cjs` checks them.

### `crates/unseamless-coop/src/session_probe.rs`

**a. One hook on `Fail(code)`.**

Remove: the constant `SESSION_WAIT_HANDLER_OFFSET` (a second name for `SESSION_FAIL_OFFSET`),
the `session-fail` install line, `SWALLOW_SESSION`, `SWALLOW_COUNT`, `SWALLOW_MAX`,
`struct Decoy`, `DECOY`, `decoy_session`.
Keep: `log_session_wait_handler`, `LAST_WAIT_STATUS`, `WAIT_STATUS_LOGS`, `SESSION_FAIL_LOGS`,
`SWALLOW_FAIL` (still read by `log_leave_by_id`), `this_game_joins`, `step_holder`,
`JOINING_STOPPED`, `WAS_CLIENT`, `NO_SESSION_ID` and `log_leave_by_id` itself, unchanged.

Add next to `SESSION_FAIL_OFFSET`:

```rust
/// The first four instructions of Fail(code) (16 bytes, none relative): exactly what a hook moves.
const SESSION_FAIL_PROLOGUE: [u8; 16] =
    [0x48, 0x8B, 0x41, 0x18, 0x48, 0x8B, 0x00, 0x4C, 0x8B, 0x40, 0x10, 0x49, 0x83, 0x78, 0x28, 0x00];
```

Install (in `install_stall_b_trace`, in place of today's `session-wait` line; the label stays
`session-wait`):

```rust
let fail = exe_base + SESSION_FAIL_OFFSET;
if prologue_ok("session-wait", fail, &SESSION_FAIL_PROLOGUE) {
    install_offset_hook("session-wait", fail, on_fail_call);
}
```

`SWALLOW_FAIL.store(..)` stays where it is. Hook kind: jmp-back at the function entry; the jump
back lands on the fifth instruction, at `0x1423FF8C0`. The callback runs on whichever game thread
calls `Fail` (the session's task thread); it reads and logs, nothing else.

`fn on_fail_call(name: &'static str, regs: *mut Registers)`, in this order:
1. `log_session_wait_handler(name, regs)` (unchanged body: stores `rcx` in `STALLB_SESSION`,
   logs a new code, capped at 8);
2. `log_session_fail(name, regs)`.

`log_session_fail` becomes read-only: take `&*regs`; delete `swallowed`, `n`, `log_this`, the
`rcx` write and the `SWALLOWED` suffix (its `format!` argument and the trailing `{}` go with it).
It logs every call up to the existing cap of 80 (`SESSION_FAIL_LOGS`). New end of the line:
`(logged only: Fail -> state 4 -> Session::Leave() runs)`. Its doc comment loses the half
sentence about `DECOY`.

Failure paths: guard mismatch -> `prologue_ok`'s one warn line, no hook, the game is untouched.
ilhook error -> the existing `failed to hook` line.

Text fixes: `0x1423ff8b0` is `Fail(code)`, not a wait handler.
- The comment block above `SESSION_INIT_GATE_OFFSET` ("the init-gate/wait hooks ...") and the doc
  of `STALLB_SESSION` say "the init-gate and `Fail(code)` hooks". The two doc lines that belong
  to `SESSION_WAIT_HANDLER_OFFSET` go with the constant.
- The doc of `log_session_wait_handler` says: the first half of the `Fail(code)` hook; it
  remembers the session and logs a failure code the first time it is seen.
- In the "stall-B trace installed" line, `wait handler 0x1423ff8b0` becomes
  `Fail(code) 0x1423ff8b0`. Nothing else in that line changes.
- The bracket of the `session-wait — 0x1423ff8b0 status=…` line becomes
  `(Fail(code): the session's failure code; the SESSION-FAIL line follows)`. The part before the
  bracket is unchanged.
- The docs of `SWALLOW_FAIL` and `WAS_CLIENT` say what is left: only the leave-by-id swap. The
  comment in `install_stall_b_trace` that ends "except the opt-in `join_swallow_fail` on the
  joiner" ends "except `join_swallow_fail`'s leave-by-id swap on the joiner".

**b. One hook in the helper.**

Remove: `VMETHOD_TARGET_OFFSET`, `VMETHOD_TARGET_PROLOGUE`, `log_vmethod_target`, and its install
block in `install_create_gate_trace`. Keep `VMETHOD_TARGET_CAPTURED`.

Replace the guard with the whole stolen window:

```rust
/// The 18 bytes a hook here moves: the test of the verdict, the branch to the helper's fail exit
/// 0x1423ff17b, the load of the address of the local at [rsp+0x40], the call of 0x141ed90e0.
const GATE4_VMETHOD_PROLOGUE: [u8; 18] = [
    0x84, 0xC0, 0x0F, 0x84, 0xF7, 0x01, 0x00, 0x00, 0x48, 0x8D, 0x4C, 0x24, 0x40, 0xE8, 0x52, 0xA1, 0xAD, 0xFF,
];
```

Add a pure reader:

```rust
/// (container vtable, its slot +8) of the session the helper holds in rdi, or None on a null link.
fn vmethod_target(read: &dyn Fn(usize) -> usize, session: usize) -> Option<(usize, usize)>
```

`session`, `container = read(session + 0x58)`, `vtable = read(container)` must each be
`>= 0x10000`; returns `(vtable, read(vtable + 8))`.

`log_gate4_vmethod`, in this order inside its `catch_unwind` (`r = &*regs`): if
`VMETHOD_TARGET_CAPTURED` is not set and `vmethod_target(&|a| peek::<usize>(a), r.rdi as usize)`
is `Some((vtable, target))`, set the latch and log the `vmethod-target CAPTURED` line (text under
"Log lines"); then the existing verdict line, unchanged. `rdi` is callee-saved and the helper
itself read the same three links a few instructions earlier, so the reads are of live memory.

Failure paths: guard mismatch -> `prologue_ok`'s warn line, no hook, neither line is logged; a
null link -> no CAPTURED line, the verdict line still prints. The doc comment of
`log_gate4_vmethod` says it also captures the target. The comment line
`// vmethod-target (L3): ...` in `install_create_gate_trace` goes with the install block.

**c. The two sites shared with `pseudo_multi`.**

In `install_stall_b_trace` (the `move-fire` line between the two stays as it is):
- with `config.gameplay.solo_rules` on (the rule the two `return-home` tracers further down
  already use): install neither `move-arm` nor `move-run`, and log, at the place of the
  `move-arm` line,
  `session-probe: move-arm and move-run are traced through pseudo_multi's hooks (gameplay.solo_rules is on)`;
- with it off: install each as today, but only after
  `prologue_ok("move-arm", addr, &crate::pseudo_multi::CEREMONY_START_PROLOGUE)` and
  `prologue_ok("move-run", addr, &crate::pseudo_multi::CLEANUP_PROLOGUE)` (mismatch: the warn
  line, no hook);
- at the end of the function, after the "stall-B trace installed" line:
  `STALL_B_ON.store(true, Ordering::Relaxed)`.

Order across modules (static): `session_probe::install_hooks` runs before `solo_rules::install`
(`app.rs`), so with `solo_rules` on the two sites still hold the game's bytes when
`pseudo_multi::install` checks them. `install_stall_b_trace` returns early when this game drives
no session (`rung3_role`); `STALL_B_ON` then stays false and `pseudo_multi`'s hooks pass nothing
on.

Add:

```rust
/// The stall-B trace is installed: pseudo_multi's hooks on the two shared sites pass their calls on.
static STALL_B_ON: AtomicBool = AtomicBool::new(false);
pub(crate) fn on_move_arm(regs: *mut Registers) // if STALL_B_ON: log_move_arm("move-arm", regs)
pub(crate) fn on_move_run(regs: *mut Registers) // if STALL_B_ON: log_move_run("move-run", regs)
```

Both callees already catch unwinds and only read. `log_move_arm` and `log_move_run` keep their
signatures; the two wrappers pass the fixed names.

**d. `suppress_leave` checks before it writes.**

```rust
/// The gate's first 16 bytes: rsp copied to rax, rbp / r14 / r15 saved, rbp set, and the first
/// five bytes of the 0x80-byte stack reservation.
const HOST_VALIDITY_GATE_PROLOGUE: [u8; 16] =
    [0x48, 0x8B, 0xC4, 0x55, 0x41, 0x56, 0x41, 0x57, 0x48, 0x8B, 0xEC, 0x48, 0x81, 0xEC, 0x80, 0x00];
```

`patch_bytes(gate, &[0xB0, 0x01, 0xC3])` runs only when
`prologue_ok("host-validity gate", gate, &HOST_VALIDITY_GATE_PROLOGUE)`. On a mismatch, after
`prologue_ok`'s warn line, log at error level
`session-probe: host-validity gate NOT forced (its entry does not read as charted); a driven host will reset`
and write nothing. The existing `match` on `patch_bytes` (the `FORCED true` line, the
`force-patch failed` line) moves inside the `if` unchanged. Nothing else in the crate touches
this address (static).

### `crates/unseamless-coop/src/pseudo_multi.rs`

- `CEREMONY_START_PROLOGUE` and `CLEANUP_PROLOGUE` become `pub(crate)` (`check-source.cjs` still
  finds them: its pattern starts at the word `const`).
- `log_start`: first statement `crate::session_probe::on_move_arm(regs);`.
- `log_cleanup`: first statement `crate::session_probe::on_move_run(regs);`.

Both run before `call_original`, with the entry registers (`[rsp]` is the return address in both
hook kinds, which `caller_of` reads). Offsets and guard bytes are unchanged; with
`gameplay.solo_rules` on the two installs now see the game's bytes and succeed. Hook kind stays
`retn` with the four-register forward. Failure path: a guard mismatch or an ilhook error leaves
the site unhooked with `pseudo_multi`'s existing line; the two tracers then log nothing, and the
game is untouched.

### `crates/unseamless-coop/src/grace_watch.rs`, `solo_feel.rs` (the save entry)

- `grace_watch::install`: the save-entry closure becomes
  `|regs: *mut ilhook::x64::Registers| { record_end_place("saving"); crate::solo_feel::save_entry(regs); }`
  (the end place first, as today). Its 14-byte guard and its failure lines stay. Success line:
  `grace_watch: save entry hooked at {site:#x} (the end place, and solo_feel's save log)`.
- `solo_feel.rs`: add

```rust
/// From grace_watch's hook on the save entry (one hook per site): the save log.
pub(crate) fn save_entry(regs: *mut Registers) {
    if BASE.load(Ordering::Relaxed) == 0 {
        return;
    }
    // SAFETY: ilhook's entry registers of the hooked call, read only.
    let r = unsafe { &*regs };
    let _ = catch_unwind(AssertUnwindSafe(|| save_written(r)));
}
```

  The `BASE` check is needed because `grace_watch` installs before `solo_feel` and `game_man()`
  would read a bare offset. `save_written` is unchanged (its cap `SAVE_LOG_MAX` too). The hook
  runs on the thread that asks for the save; `save_written` only reads and logs.
- Remove the `hook_entry("the save write", ...)` line, `SAVE_WRITE_OFFSET`, `SAVE_WRITE_PROLOGUE`.

### `crates/unseamless-coop/src/solo_feel.rs` (the area getters)

- Delete the `live_patch(Live::SoloItemsSpells, "areas: no multiplayer spell restriction", ...)`
  line. Put a comment in its place with the static finding (one caller `0x1409FAB60`; true for
  two or more players through `[PMI+0x20]`; alone it only changes goods 150 and the
  `PlayerGameData+0xDF` path).
- The item twin ("areas: no multiplayer item restriction") is unchanged.
- Add a read-only boot line that settles the relocation question in a running game:

```rust
/// The padding between the two area getters: the file holds the address 0x14009BC97 here.
const AREA_GETTER_PAD_OFFSET: usize = 0x1_406f_38a8 - 0x1_4000_0000;
const AREA_GETTER_PAD_TARGET: usize = 0x1_4009_bc97 - 0x1_4000_0000;
```

  In `install_patches`, as its last statement before `install_spirit_ashes()`: read the `usize`
  at `BASE + AREA_GETTER_PAD_OFFSET` with `peek` and write the line under "Log lines" with
  `log::info!`. `relocated` is `yes` when the value equals `BASE + AREA_GETTER_PAD_TARGET`.
  A read of mapped image memory, nothing is written.

### `crates/unseamless-coop/src/net_watch.rs` (`quick_net_tick`)

Remove `NET_SINGLETONS` and `NET_TICK_FRAMES`. Keep `NET_TICK_MS`, `NET_TICK_VANILLA`,
`NET_SLEEP_CODE`, `NET_SLEEP_BYTES`, `NET_THREAD_VTABLE`, `NET_TICK_CODE`, `NET_TICK_LOGS`,
`session()`, `frame()` and `tick()`. In the doc comment above `NET_TICK_MS`, everything from
"Each of the three network singletons" to the end is replaced by the chain and the settled rule
below.

Constants and one flag:

```rust
const NET_WRAPPER_VTABLE: usize = 0x1_4327_bf80 - 0x1_4000_0000;
/// The CSSessionManager pointer. Its network sub-object ("sub") starts at +0x48.
const NET_SESSION_MAN: usize = 0x1_43d8_1560 - 0x1_4000_0000;
const NET_SESSION_SUB: usize = 0x48;
const NET_SETTLE: Duration = Duration::from_secs(10);
const NET_WAIT_NOTE: Duration = Duration::from_secs(60);
const NET_TICK_LOG_MAX: u32 = 40;
/// A world reset ran on this game (instant_join::rest): the settle clock starts again.
static NET_RESET_SEEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// From instant_join::rest. Sets NET_RESET_SEEN, nothing else.
pub(crate) fn world_reset_seen()
```

`NET_WRAPPER_VTABLE` is the address `session_probe.rs` already holds as `WRAPPER_VTABLE_OFFSET`
(an RTTI-named vtable, so `check-source.cjs`'s VTABLE rule passes).

Pure functions (unit-tested):

```rust
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Link { SessionManager, Container, Holder, Wrapper, WrapperVtable, ThreadManager, ThreadManagerVtable }
impl Link { fn text(self) -> &'static str }

/// The session's network thread manager, or the first link that is missing.
fn net_manager(read: &dyn Fn(usize) -> usize, base: usize) -> Result<usize, Link>
/// None when the session is settled, else why not (the first reason that holds).
fn unsettled(in_session: bool, protocol: u32, players: usize, loading: bool, joining: bool, others_here: usize) -> Option<&'static str>
fn wanted_period(switch_on: bool, settled_for: Option<Duration>) -> u32
#[derive(PartialEq, Eq, Debug)]
enum Step { Same, Foreign, Write }
fn period_step(now: u32, want: u32) -> Step
/// Whether the period field (+0x6C, 4 bytes) of a manager at `addr` lies inside the image.
fn in_image(addr: usize, base: usize, size: usize) -> bool
```

- `Link::text`, in the enum's order: `"session manager"`, `"container"`, `"holder"`, `"wrapper"`,
  `"wrapper vtable"`, `"thread manager"`, `"thread manager vtable"`.
- `net_manager`. A pointer is usable when it is `>= 0x10000` and a multiple of 8. In this order:
  1. `man = read(base + NET_SESSION_MAN)`; not usable -> `Err(SessionManager)`;
  2. `container = read(man + NET_SESSION_SUB + 0x18)` (this is `[CSSessionManager+0x60]`, the
     container the drivers use); not usable -> `Err(Container)`;
  3. `holder = read(container + 0x708)`; not usable -> `Err(Holder)`;
  4. `wrapper = read(holder + 0x10)`; not usable -> `Err(Wrapper)`;
  5. `read(wrapper) != base + NET_WRAPPER_VTABLE` -> `Err(WrapperVtable)`;
  6. `mgr = read(wrapper + 8)`; not usable -> `Err(ThreadManager)`;
  7. `read(mgr) != base + NET_THREAD_VTABLE` -> `Err(ThreadManagerVtable)`; else `Ok(mgr)`.
  It never reads `[sub+0x10]` (`man + 0x48 + 0x10`).
- `unsettled`, in this order: `!in_session` -> `"this game is not in a session"`;
  `protocol != 6` -> `"a join or a reload is running"`; `players < 2` ->
  `"no other player is in the session"`; `loading` -> `"this game is loading"`;
  `joining` -> `"an instant join is running"`;
  `others_here.saturating_add(1) < players` -> `"another player's character is not in this game"`;
  else `None`.
- `wanted_period`: `NET_TICK_MS` when the switch is on and `settled_for >= Some(NET_SETTLE)`, else
  `NET_TICK_VANILLA`.
- `period_step`: `Same` when `now == want`; `Foreign` when `now` is neither 33 nor 8; else `Write`.
- `in_image`: `size != 0 && addr >= base && addr.saturating_add(0x70) <= base.saturating_add(size)`.

Readers and helpers (not pure):

```rust
/// (lobby state, the raw lobby word [G+0xC], the protocol word [G+0x10], the roster count).
fn session_view() -> Option<(LobbyState, u32, u32, usize)>
/// SizeOfImage from the mapped header of the game image, or 0.
fn image_size(base: usize) -> usize
/// The chain's values, for the "not reachable" line.
fn chain_text(base: usize) -> String
/// One `net:` line of this function, under the shared cap.
fn net_note(text: impl FnOnce() -> String)
/// 33 back into a manager that outlives its session. Only inside the image.
fn put_back(t: &mut NetTick, base: usize)
```

- `session_view`: one `with_instance::<CSSessionManager, _>`; the lobby state and the roster count
  from `crate::session::read(s)` (`lobby_state`, `players`), the two words with `peek::<u32>`.
- `image_size`: `e = peek::<u32>(base + 0x3C)`; 0 or above 0x1000 -> 0; else
  `peek::<u32>(base + e + 0x50)`.
- `chain_text`: with `sub = man + NET_SESSION_SUB`, reads `peek::<u32>(sub + 0x10)`,
  `peek::<u8>(sub + 0x20)` and the four pointers the same way `net_manager` does, each only when
  the one before it is usable (else it prints 0). Text: the bracket of the "not reachable" line.
- `net_note`: `if NET_TICK_LOGS.fetch_add(1, Relaxed) < NET_TICK_LOG_MAX { log::info!("net: {}", text()) }`.
- `put_back`: only when `t.holding_fast`. `mgr = t.fast_mgr`. If
  `in_image(mgr, base, image_size(base))` and `peek::<usize>(mgr) == base + NET_THREAD_VTABLE` and
  `peek::<u32>(mgr + 0x6C) == NET_TICK_MS`: one aligned `u32` store of `NET_TICK_VANILLA`, then
  the "sleeps 33 ms per tick again" line. Otherwise the "left alone" line. Either way
  `t.holding_fast = false; t.fast_mgr = 0`.

State, game thread only: `static NET_TICK: Mutex<Option<NetTick>>`.

```rust
struct NetTick {
    frames: u32,
    /// The raw lobby word of the last frame (u32::MAX at start), for change detection.
    last_lobby: u32,
    settled_since: Option<Instant>,
    two_players_since: Option<Instant>,
    /// This function wrote 8 (or found 8) in the manager `fast_mgr` and has not taken it back.
    holding_fast: bool,
    fast_mgr: usize,
    /// 8 ms was reached at least once in this session.
    was_fast: bool,
    chain_seen: Option<Result<(), Link>>,
    /// The last foreign period logged (0: none).
    foreign_seen: u32,
    wait_noted: bool,
}
```

`quick_net_tick`, every frame on the game thread, in this order:
1. `base = BASE`; 0 -> return. The sleep-code check exactly as today (once; not as charted -> the
   existing warn line, and the function returns on every later frame). Lock `NET_TICK`
   (`let Ok(mut g) = NET_TICK.lock() else { return }`), create the state on first use,
   `t.frames = t.frames.wrapping_add(1)`.
2. `session_view()`; `None` counts as `(LobbyState::None, 0, 0, 0)`.
3. `in_session` = lobby Host or Client. `loading = crate::join_speed::loading()`.
   `joining = crate::instant_join::busy()`.
   `pre = unsettled(in_session, protocol, players, loading, joining, players)`.
   `why = pre` when it is `Some`; else `unsettled(.., crate::show_players::others_here())` (the
   player-set walk runs only when every earlier term passes).
   `reset = NET_RESET_SEEN.swap(false, Relaxed)`.
   `settled_since`: `None` when `why` is `Some`; else `Some(now)` when it was `None` or `reset`.
   `two_players_since`: kept or set to now while `in_session && players >= 2`, else `None`.
4. `want = wanted_period(crate::solo_rules::live_quick_net_tick(), settled_since.map(|s| s.elapsed()))`.
5. `changed = raw lobby word != t.last_lobby`; store the word. The walk is due when `changed`; or
   `t.holding_fast && want == 33`; or `!t.holding_fast && want == 8`; or `t.frames % 60 == 0` (a
   re-init writes the period back). Not due -> return.
6. Lobby not one of TryToCreateSession, Host, TryToJoinSession, Client (no session, a failed
   attempt, or a leave is running): `put_back(t, base)`; no walk. When the lobby is None also
   clear `chain_seen`, `wait_noted`, `was_fast`, `foreign_seen`. Return.
7. `net_manager(&|a| peek::<usize>(a), base)`.
   - `Err(link)`: if `in_session` and `t.chain_seen != Some(Err(link))`, log the "not reachable"
     line and remember it. `put_back(t, base)`. Return. Outside Host / Client a failed walk is
     silent (the holder is not built yet).
   - `Ok(mgr)`: if `in_session` and `t.chain_seen != Some(Ok(()))`, log the "reachable" line and
     remember it.
8. `now = peek::<u32>(mgr + 0x6C)`; `period_step(now, want)`:
   - `Same`: `t.holding_fast = now == 8`;
   - `Foreign`: if `t.foreign_seen != now`, the "not changed" line, `t.foreign_seen = now`;
     `t.holding_fast = false`;
   - `Write`: one aligned `u32` store of `want` (the existing `write_volatile`), then the "now
     sleeps" line with its reason; `t.holding_fast = want == 8`.
   After any of the three: `t.fast_mgr = if t.holding_fast { mgr } else { 0 }`, and
   `t.was_fast |= t.holding_fast`.
   Reason for 8: `"the session has been settled for 10 s"`. Reason for 33: `why` when it is
   `Some`; else `"live switch quick_net_tick is off"` when the switch is off; else
   `"the session has been settled for less than 10 s"`.
9. If `two_players_since` is `NET_WAIT_NOTE` or more old, `!t.was_fast`, the switch is on and
   `!t.wait_noted`: log the "stays at 33 ms" line (reason as for 33 in step 8; `other characters
   here` from a fresh `crate::show_players::others_here()`), set `t.wait_noted`.

Every `net:` line of this function goes through `net_note`.

Failure paths: sleep code not as charted -> one warn line, nothing read or written, ever. A missing
link or a wrong vtable -> one line that names the link, nothing written. A period that is neither
33 nor 8 -> one line per value, nothing written. `join_speed`'s hook missing -> `loading` stays
false, and the last term of `unsettled` still drops the period during this game's load (the player
set is empty then). `image_size` 0 -> nothing is ever put back.

Why this is safe: the container is static image memory; nothing is written unless both vtables
match; only the values 33 and 8 are ever replaced, by an aligned store the network thread reads
once per tick; the walk runs on the game thread, which is also where this mod builds the holder;
while a leave runs the chain is not read at all, and the one write that can happen then goes to
image memory that cannot be freed.

What the player gets from the order: a join (first or later), an instant join and this game's own
loads always run at 33 ms, as in every run so far; 8 ms starts 10 s after everyone is in the world
and the join's world reset is done, and stops on the frame this game loads, someone leaves or
joins, or the other player's character leaves this game.

### `crates/unseamless-coop/src/show_players.rs`

Move the "other players' characters here" loop of `frame()` into
`fn others() -> Vec<(usize, u64, bool)>` (same code, same reads) and add
`pub(crate) fn others_here() -> usize { others().len() }`. `frame()` calls `others()` at the
place the loop stands today. With no `WorldChrMan` (a load) `others()` is empty, as today.

### `crates/unseamless-coop/src/instant_join.rs`

- Add, after `joined_at_loads`:

```rust
/// Whether an in-place join is between its switch and its world reset (for net_watch).
pub(crate) fn busy() -> bool {
    STAGE.try_lock().map(|g| g.is_some()).unwrap_or(true)
}
```

  A lock that cannot be taken counts as busy. `STAGE` is only ever locked on the game thread
  (`at_ingame_update`, `frame`), and `net_watch::tick` runs outside both, so this never happens
  in practice.
- `rest()`: first statement after its `base == 0 || !READY` guard:
  `crate::net_watch::world_reset_seen();`.
- `frame()`, `Stage::Blocks` completion: after the `KIND_REST` and `KIND_LOADED` reports and
  before `rest(base, ..)`, call `crate::solo_rules::owners_after_instant_join()`.

### `crates/unseamless-coop/src/solo_rules.rs`, `flag_sync.rs`

New live switch, appended at the END of `Live`, `LIVE_NAMES` and `LIVE_ON` (sizes 90 -> 91, or
the current size + 1 if another spec of this batch was applied first); `LIVE_ON` entry
`const { AtomicBool::new(true) }`; `LIVE_FILE_STAMP` set to a value not used before
(`"[defaults 2026-12-04d]"` or the next free one):

```rust
AskOwnersAtJoin,
("ask_owners_at_join", "a guest whose instant join finds no block-owner table, or blocks with no owner, asks the host for it as it does after a load (solo_rules.rs)"),
```

The text must not contain the upper-case word that `live_default_tests` reads as "starts off".

Also change the `quick_net_tick` description to: `"the game's network thread wakes every 8 ms
instead of 33 ms once a session has settled; a join and this game's loads keep 33 ms (net_watch.rs)"`.

Add, after `ask_owners`:

```rust
/// (blocks in the owner map, blocks whose owner is 0).
fn owner_gaps(pairs: &[(u32, u64)]) -> (usize, usize)
/// Whether a guest's instant join has to ask for the table.
fn join_must_ask(known: usize, without_owner: usize) -> bool // known == 0 || without_owner > 0
/// From instant_join, when this guest's in-place join is done.
pub(crate) fn owners_after_instant_join()
```

`owners_after_instant_join` (game thread, called once per instant join from
`instant_join::frame`): return unless `live(Live::AskOwnersAtJoin)`, `live(Live::ResendOwners)`
and `is_client()`. `mom = peek::<usize>(CSSessionManager + 0x30)` (through `with_instance`, as
`block_owners` reads it); no instance or below `0x10000` -> log
`solo_rules: the instant join is done — no block-owner manager; not asking` and return.
`(n, z) = owner_gaps(&owner_pairs(mom + 0x8))`, `own = peek::<u32>(mom + 0x28)`. Log the counts
line. If `join_must_ask(n, z)`:
`crate::progress::report(KIND_OWNERS_PLEASE, 1, crate::flag_sync::own_name())`.
No Steam id is logged. No game function is called here; the host's answer uses
`send_owners`, which byte-checks `0x140C96A20` before every call (existing).

`owners_requested(from: u64, id: u32)`: the reason passed to `send_owners` is
`"the guest's instant join found no usable owner table"` for id 1, else
`"the guest finished loading"`. `flag_sync.rs`: the `KIND_OWNERS_PLEASE` arm becomes
`crate::solo_rules::owners_requested(e.from, e.id)` (its only caller).
`ask_owners` is unchanged (still id 0). A host on an older build ignores the id and answers as
for a load.

### `crates/unseamless-core/src/config.rs` (comments only)

- `join_swallow_fail`: it now only swaps the id of the network manager's `LeaveSession(id)`
  (`0x1423FA4A0`) on the joiner; `Fail(code)` is logged, never swallowed.
- `suppress_leave`: it patches the host-validity gate `0x140DE5B80` to "return true", byte-checked
  first; it does not touch `leave_session`.

### `scripts/port/pe.cjs`, `scripts/port/check-source.cjs`

`pe.cjs` (two methods on `PE`, reading `this.dirs[5]` and `this.image`):
- `relocs()`: walk data directory 5 block by block: `page RVA u32`, `block size u32` (the size
  counts its own 8 header bytes; a size below 8 ends the walk), then `(size - 8) / 2` entries of
  `u16`, type in the top 4 bits, page offset in the low 12. Return the sorted RVAs
  (`page + offset`) of every type-10 (DIR64) slot. Cached. No directory -> an empty list.
- `relocatedAt(rva)`: the slot `s` with `s + 2 <= rva <= s + 5`, or `-1` (binary search).

`check-source.cjs`:
- every `*_PROLOGUE`: fail when any of its bytes lies on such a slot:
  `X_PROLOGUE covers a relocated address at 0x...: those bytes change when the game loads at another base`;
- every `pelite::pattern!` with one match: fail when a fixed (non-`?`) byte lies on such a slot:
  `file:line: pattern has a fixed byte on a relocated address at 0x...; make it a wildcard`;
- the printed JSON object gains `relocations` (the slot count) and `retired` (a list of strings).
  `retired` comes from a constant table in the script with one entry: name
  `areas: +0x2F getter`, the removed landmark `01 00 00 00 80 79 2F 00 0F 95 C0 C3 C1 C5`. The
  pattern is scanned over the executable sections like the others, and the entry prints
  `retired 'areas: +0x2F getter': one match at 0x1406f38ac, fixed bytes on a relocated address: yes|no`
  (or `no match` / `2+ matches` in place of the address part).
  Informational, never a failure. `yes` proves the cause of the old failure without a game run.

Both new failures go into the existing `failures` list, so the exit code and `publish.ps1` (which
already stops a publish on any `check-source.cjs` failure, static) need no change. A byte on such
a slot cannot match in a running game, so a guard or pattern that logged `hooked` or `patched` in
build 16 must not fail the new check. If one does, the check is wrong, not the guard: fix
`relocs()` and do not touch the guard.

### `docs/PORT-2.7.2.0.md`

- A new item under the next free number: the two-hook loop on `Fail(code)`, the removed
  swallow, the one helper hook, the shared sites and who owns them, the removed `+0x2F` patch
  with its static reason, the relocation rule for landmarks, the session-only chain and the
  settled rule for the network period, the conditional owner ask.
- Item 73: replace "each initialised network singleton ... `[sub+0x10]` == 1" with the new chain
  and the settled rule. Item 75: the `solo_items_spells` line drops `0x1406F38B0`.

## Live switches

| name | description text | default |
| --- | --- | --- |
| `ask_owners_at_join` (new) | a guest whose instant join finds no block-owner table, or blocks with no owner, asks the host for it as it does after a load (solo_rules.rs) | on |
| `quick_net_tick` (existing, new text) | the game's network thread wakes every 8 ms instead of 33 ms once a session has settled; a join and this game's loads keep 33 ms (net_watch.rs) | on |

No switch for the hook changes: they only log, and a switch cannot take a hook out again.
The settled rule, the restart at a world reset and the put-back at a session's end are part of
`quick_net_tick`: with it off this mod never writes 8, and the only write left is a 33 over an 8
it wrote itself.

## Log lines

`session_probe`
- `session-probe: gate-trace hooked session-wait at 0x…f8b0` (exactly once per boot).
- `session-probe: session-wait at 0x… reads […], expected […]` (guard mismatch, warn; same shape
  for `gate4-vmethod`, `host-validity gate` and, with `solo_rules` off, `move-arm` / `move-run`).
- `session-probe: stall-B trace installed (init gate 0x1423ffdc0 + Fail(code) 0x1423ff8b0 + …` (the rest as today).
- `session-probe: session-wait — 0x1423ff8b0 status=0x… (Fail(code): the session's failure code; the SESSION-FAIL line follows)`
- `session-probe: ★ SESSION-FAIL — session=0x… code=0x… state(+0x3cc)=… running step rva=0x… first code so far=0x… caller rva=0x… stack code rvas:… (logged only: Fail -> state 4 -> Session::Leave() runs)`
- `session-probe: vmethod-target CAPTURED — live container vtable=0x…, create-veto vmethod [vtable+8]=0x… (read from the session in rdi at the verdict hook)`
- `session-probe: move-arm and move-run are traced through pseudo_multi's hooks (gameplay.solo_rules is on)`
- `session-probe: host-validity gate NOT forced (its entry does not read as charted); a driven host will reset`
- Gone: `hooked session-fail`, `failed to hook session-fail: Disassemble`,
  `hooked vmethod-target`, any `SWALLOWED #n/600`.

`pseudo_multi`, `grace_watch`, `solo_feel`
- `pseudo_multi: ceremony start (log) hooked at 0x…c780`, `pseudo_multi: ceremony cleanup (log) hooked at 0x…c150` (existing texts, now reached).
- `grace_watch: save entry hooked at 0x…cc40 (the end place, and solo_feel's save log)`
- `solo_feel: save written (arg …, world …, session …, request byte …)` (existing text, now reached).
- `solo_feel: the address in the padding at 0x1406f38a8 reads 0x… with the image at 0x… (the file holds 0x14009bc97; relocated: yes|no)`
- Gone: `patch 'areas: no multiplayer spell restriction': landmark not found or not unique`,
  `solo_feel: the save write at … does not read as expected; not hooked`.

`net_watch`
- `net: the session's network thread is reachable (thread manager 0x…, N ms per tick); 8 ms starts once the session has been settled for 10 s`
- `net: the session's network thread is not reachable: the chain stops at <session manager|container|holder|wrapper|wrapper vtable|thread manager|thread manager vtable> (bring-up state [sub+0x10]=…, enable [sub+0x20]=…, container 0x…, holder 0x…, wrapper 0x…, thread manager 0x…)`
- `net: the session's network thread (0x…) now sleeps N ms per tick (was M ms): <reason>`
- `net: the session's network thread sleeps N ms per tick, neither the game's 33 nor this mod's 8 (not changed)`
- `net: the session ended; its network thread (0x…, in the game image) sleeps 33 ms per tick again (was 8 ms)`
- `net: the session ended while its network thread slept 8 ms per tick; its thread manager (0x…) is not in the game image and is left alone`
- Added at the review (see "Implementation notes", review fixes):
  - `net: the session ended; its network thread (0x…, in the game image) already sleeps N ms per tick, no longer this mod's 8: nothing to put back`
  - `net: the session ended while its network thread slept 8 ms per tick; the object at its thread manager's address (0x…, in the game image) no longer carries the thread manager's vtable and is left alone`
  - each of the four put-back lines begins `the session's chain is no longer reachable` instead of `the session ended` when the walk fails while the lobby still stands;
  - host: `net: no world reset for a guest's join in 15 s (the guest loads as usual, or its word was lost): the settle time no longer waits for it`
  - the 40th line of one kind within 10 min ends `(line 40 of this kind in 10 min: the next ones are not logged until 10 min after the first)`.
- `net: the network thread stays at 33 ms per tick: 8 ms did not start in 60 s with two players (<reason>; protocol …, players …, other characters here …)`
- Unchanged: `net: the network thread's sleep does not read as expected; its period is left alone` (warn).
- Gone: `net: network thread N … now sleeps …`, `net: network thread N sleeps … (not changed)`.

`solo_rules`
- `solo_rules: the instant join is done — no block-owner manager; not asking`
- `solo_rules: the instant join is done — block owners known N (Z with no owner), own blocks O: the host's table is here, not asking`
- `solo_rules: the instant join is done — block owners known N (Z with no owner), own blocks O: asking the host for its block-owner table`
- `solo_rules: sent the block-owner table to a guest (the guest's instant join found no usable owner table)`

## Tests

`session_probe::tests` (existing module)
- `the_vmethod_target_is_read_from_the_session`: `vmethod_target` over a fake memory map; a null
  session, container or vtable gives `None`.
- `the_gate4_guard_holds_the_charted_branch_and_call`: bytes 4..8 equal
  `0x1423FF17B - (0x1423FEF7C + 8)` and bytes 14..18 equal `0x141ED90E0 - (0x1423FEF7C + 18)`,
  little-endian.

`net_watch::tests` (a new `#[cfg(test)] mod tests` at the end of the file; fake memory: a
`HashMap<usize, usize>` behind the `read` closure, a missing key reads 0)
- `the_chain_reaches_the_manager_without_the_bring_up_state`: the closure panics if asked for
  `man + 0x48 + 0x10`; the walk returns the thread manager.
- `each_missing_link_is_named`: one case per `Link` value, and `Link::text` for each.
- `a_small_or_unaligned_pointer_stops_the_walk`: `0xFFFF` and an address ending in 4, at each of
  the five pointer links (session manager, container, holder, wrapper, thread manager).
- `settled_needs_ingame_two_players_no_load_no_join_and_their_characters`: `unsettled` returns
  `None` for `(true, 6, 2, false, false, 1)`, and the right reason for each single change
  (including `others_here = usize::MAX`, which must not overflow and reads as settled).
- `the_fast_period_needs_the_switch_and_ten_settled_seconds`: `wanted_period` for (off, 11 s),
  (on, None), (on, 9.9 s), (on, 10 s).
- `only_33_and_8_are_ever_replaced`: `period_step` for (33, 8), (8, 33), (8, 8), (33, 33),
  (16, 8), (0, 33).
- `only_a_manager_inside_the_image_is_put_back`: `in_image` for an address below the base, the
  last address whose period field still fits, one past it, and size 0.

`solo_rules` (a new `#[cfg(test)] mod owner_join_tests` at the end of the file)
- `owner_gaps_counts_blocks_without_an_owner`: empty, two owned blocks, two blocks with one owner 0.
- `a_join_asks_only_when_the_table_is_missing_or_has_gaps`: `join_must_ask` for (0,0), (2,0),
  (2,1).

`solo_rules::live_default_tests` (existing module)
- `the_new_switch_sits_at_its_own_name`: `LIVE_NAMES[Live::AskOwnersAtJoin as usize].0 == "ask_owners_at_join"`.
- `only_the_switches_that_say_they_start_off_are_off` passes unchanged.

Scripts: no test framework. The proof is the `check-source.cjs` run below.

## One-run proof

Before any game run (static, no game):
- `node scripts/port/check-source.cjs <eldenring.exe>` exits 0. `guards` lists
  `SESSION_FAIL_PROLOGUE`, `GATE4_VMETHOD_PROLOGUE` and `HOST_VALIDITY_GATE_PROLOGUE` as
  `matches`. A `DOES NOT MATCH` on one of them means the hand-encoded bytes are wrong: fix the
  array from the tool's verdict before anything else.
- `retired 'areas: +0x2F getter': ... fixed bytes on a relocated address: yes` proves why the old
  landmark never matched. `no` means the cause is something else; the boot line below then shows
  what the bytes are in a running game.

One session, host and guest, both logs:

| point | proven by | disproven by |
| --- | --- | --- |
| one Fail hook | exactly one `gate-trace hooked session-wait at …f8b0`; no `hooked session-fail`; no `failed to hook session-fail` | a `session-wait at … reads` warn line |
| helper hook | `gate-trace hooked gate4-vmethod`, no `hooked vmethod-target`; at the create / join `vmethod-target CAPTURED … (read from the session in rdi …)` directly followed by `gate4-vmethod — … returned al=1` | no CAPTURED line before the verdict line |
| shared sites | `pseudo_multi: ceremony start (log) hooked at …c780` and `… cleanup (log) hooked at …c150`; the `move-arm and move-run are traced through pseudo_multi's hooks` line; no pseudo_multi `not hooked` warning | either warning still there |
| the forwards at the shared sites | at the first load inside the session: `session-probe: reload — 0x1409fc150 (run) machine=…` (build 16 logged it once per game, at that load) and the load completes. Only if a summon sign or an NPC-world fight is used (build 16 never armed one): `reload — 0x1409fc780 arms map-move machine=…` followed by `pseudo_multi: start req kind … -> …`; its absence proves nothing | a load or a map move that hangs or crashes right after one of those lines |
| save log | `grace_watch: save entry hooked at …cc40 (the end place, …)`; at the first save `solo_feel: save written (…)`; no `the save write … not hooked` | no `save written` line after a save |
| suppress_leave | `host-validity gate 0x140de5b80 FORCED true` as before, no `host-validity gate at … reads` | the `NOT forced` line |
| removed patch | no `landmark not found` line at boot; the three `solo_items_spells` patches still log `patched …` | - |
| relocation | `solo_feel: the address in the padding … relocated: yes` | `relocated: no` (then the value printed is what stands there) |
| chain | on the frame the lobby turns Host / Client, or within a second of it: `net: the session's network thread is reachable (thread manager …, 33 ms per tick); …` | `net: … not reachable: the chain stops at <link> (…)` with no `reachable` line after it; the line names the link and prints every value read |
| settled rule | on each game no `now sleeps 8 ms` line earlier than 10 s after its `instant_join: world reset (…)` line; about 10 s after it: `now sleeps 8 ms per tick (was 33 ms): the session has been settled for 10 s` | an 8 ms line before that; or the `stays at 33 ms per tick: 8 ms did not start in 60 s with two players (<reason>; …)` line, which names the reason |
| the period paces the thread | after a game's own 8 ms line its `net: peer-… — … out` rate rises from ~30 to ~55-62 packets/s with a longest out gap under 30 ms; `in` follows once the other game has its 8 ms line; `host-worker-drain #N` lines (logged until #9000) come ~2.5-3.5 s apart instead of 10 s | `out` stays ~30 packets/s |
| drop on this game's load | fast travel once: `now sleeps 33 ms per tick (was 8 ms): this game is loading` (or `a join or a reload is running`, or `another player's character is not in this game`) on the travelling game; 8 ms again ~10 s after arrival | a load of this game with no 33 ms line before it |
| drop on the partner's load | on the other game, at the same moment: `now sleeps 33 ms per tick (was 8 ms): another player's character is not in this game` | no such line: that game kept 8 ms through the partner's load (if the load then stalls, the rule needs the partner's load state; if it does not, nothing is needed) |
| drop on leave | the guest leaves at the end of the run. Host (it stays Host): `now sleeps 33 ms per tick (was 8 ms): no other player is in the session`. Guest: `net: the session ended; its network thread (0x…, in the game image) sleeps 33 ms per tick again (was 8 ms)`, or `… already sleeps 33 ms per tick, no longer this mod's 8: nothing to put back` (the game wrote its own 33 back at the leave before this mod came to it: the same result, and the manager is static) | guest: the `… is not in the game image and is left alone` line (its manager is not static after all: a next join in that process would start at 8 ms until its `now sleeps 33 ms per tick (was 8 ms)` line, and the put-back needs another rule) |
| owner table at the join | guest: `solo_rules: the instant join is done — block owners known N (Z with no owner), own blocks O: …`. `N >= 1, Z = 0, … not asking` = the join-time table arrives (as in build 16). `… asking …` plus the host's `sent the block-owner table to a guest (the guest's instant join found no usable owner table)` = it was missing and was repaired; the guest's next `block owners known` line shows the result | - |

Only if a join fails (host closed, bad lobby): `session-wait — 0x1423ff8b0 status=0x81140002…`
and `★ SESSION-FAIL — … code=0x81140002… (logged only: …)`, then `lobby TryToJoinSession->None`,
then the next join attempt with the game responsive. A frozen guest after a SESSION-FAIL line
would disprove the fix. To provoke it on purpose: start a join, and close the host's game while the guest shows
TryToJoinSession.

## Not doing / still unknown

Not doing
- No swallow of `Fail(code)`. If a held join is wanted later it needs its own switch, a cap far
  below 600 and a line when the real failure is let through.
- No patch that makes the Furlcalling Finger Remedy usable in a session. That would be the call
  at `0x14068F4B4`, not the getter; the item only reveals online signs, which this mod never has.
  Correction (2026-12-07, PORT item 135): the remedy gates player signs only; an NPC (gold) sign passes the
  rule's last term on ctx+0x33 ("an NPC sign", stored by both callers right after building the context), so the
  remedy is not a factor for gold signs.
- No walk of the other two network singletons.
- No read of the chain while a leave runs, and no write into a manager outside the game image
  after its session.
- No hook registry here: the session spec adds one to `session_probe`'s hook helper. Every other
  module byte-checks before it hooks, so a second hook there refuses with a line.
- `check-source.cjs` still does not see byte tables that are not named `*_PROLOGUE`
  (`instant_join`'s `CALLS`, `*_HEAD`). They are checked at boot and fail safe.

Still unknown (each has its line above)
- How 8 ms feels and whether anything in steady play depends on the 33 ms pace. Static reading
  (PORT item 73): absolute deadlines, no per-tick counters. The run's packet-rate lines and the
  partner's movement settle it; switch `quick_net_tick` off puts 33 back within about 2 s (the
  switch file is read every ~2 s, the write follows on the next frame).
- Whether the other player's character is always in this game's player set while both stand in
  the world (the settled rule needs it), and whether it leaves the set while that player loads.
  The 60 s line and the "drop on the partner's load" row answer both.
- Whether the join-time owner table can be missed at all. The counts line records it per join.
- Whether the host's thread manager is heap memory that ends with its session (inferred). It does
  not matter for safety: a manager outside the image is never written after its session, and a
  kept one gets 33 on the frame the next session's chain is reachable (the `now sleeps 33 ms per
  tick (was 8 ms)` line would show it).
- Whether the guest's thread manager is the same static object in every session (live for one
  session). The "drop on leave" row answers it.
- Whether `0x1406F38A8` is in the relocation table (inferred). The `retired` line answers it
  without a game.
- What `PlayerGameData +0xDF/+0xE0/+0xE1` mean. Nothing in this spec touches code that reads them.

## Implementation notes

Added 2026-12-04, when the spec was implemented (built, NOT run in game; PORT item 90).

- Guard bytes: `SESSION_FAIL_PROLOGUE`, `GATE4_VMETHOD_PROLOGUE` (18 bytes) and `HOST_VALIDITY_GATE_PROLOGUE` were
  confirmed with `scripts/port/peek.cjs` against the 2.7.2.0 executable before use; `check-source.cjs` lists all three
  as `matches`, reports 455004 relocation slots, no failure, and
  `retired 'areas: +0x2F getter': one match at 0x1406f38ac, fixed bytes on a relocated address: yes`.
- Numbers taken: Live arrays 90 -> 91, `LIVE_FILE_STAMP` `[defaults 2026-12-04d]`, PORT item 90.
- `log_gate4_vmethod` and `quick_net_tick` pass `&peek::<usize>` as the reader instead of a closure around it. Same
  reads.
- The gate `cargo clippy --offline -p unseamless-core -p launcher --all-targets -- -D warnings` fails on code this
  spec does not touch: `crates/unseamless-core/src/session_state.rs:169` (a test's array type, `type_complexity`).
  Left as it is; without `--all-targets` both crates are clean, and `-p launcher --all-targets` is clean.
- `net_watch.rs` has one more private helper, `usable(p)` (the "not small, a multiple of 8" test of `net_manager`),
  shared with `chain_text`.
- `check-source.cjs`, a retired landmark with no match or with 2+ matches: the line keeps its ending,
  `retired '<name>': no match, fixed bytes on a relocated address: no` (for 2+ matches the first match is the one
  tested). With one match it reads exactly as specified.
- Text left as it was: the `joined as Client — failures are no longer swallowed` line in `session_probe.rs` (not in
  this spec's list; it now refers to the leave-by-id swap only).
- Docs beyond the listed text fixes: the doc of `LAST_WAIT_STATUS` says `Fail(code)` code, and the doc block that
  described the removed `0x1423FEF74` hook now stands on `VMETHOD_TARGET_CAPTURED` and says where the target is read.

Review fixes, 2026-12-04 (three reviews of the implementation; built, NOT run in game). Each departs from the text
above on purpose:

- **Line budgets instead of one lifetime cap** (`net_watch.rs` `Lines`, `net_note`). One cap of 40 for every `net:`
  line of `quick_net_tick`, never reset, is used up by about 20 loads of either player (two `now sleeps` lines per
  load); after that the put-back line, `reachable` / `not reachable` and the 60 s note of the same process would
  have been dropped. Now the `now sleeps` lines have one budget and every other line of the function another, each
  40 lines per 10 minutes, counted from the window's first line. A budget fills again, and the last line of a
  window says that it is the last. `NET_TICK_LOGS` (kept by "Changes") is gone; `NET_TICK_LOG_MAX` is the lines
  per window, `NET_LOG_WINDOW` the window. The state is two fields of `NetTick`. Test
  `a_line_budget_fills_again_and_is_not_shared`.
- **The put-back says which case held** (`PutBack`, `put_back_case`). The "left alone" text was printed for three
  causes: a manager outside the image; one inside it whose vtable changed; one inside it that no longer reads 8
  (the game wrote 33 back itself, which a leave may well do). The last would have been read as the disproof of
  the "drop on leave" row. Each has its own line now (see "Log lines"), and the call from the failed walk, where
  the lobby still stands, says `the session's chain is no longer reachable` and not `the session ended`. What is
  read and written is unchanged: nothing outside the image, the vtable before the period, 33 only over an 8.
  Test `the_put_back_names_which_case_held`.
- **The host waits for the guest's world reset** (`joins_open`, `NET_JOIN_WAIT`). The host's settle time started
  when the guest's character was in its player set; the guest's block wait is capped at `BLOCKS_MAX` = 10 s, the
  same as `NET_SETTLE`, so after a block timeout the host could write 8 ms just before the world reset
  (Decision 3 promises "no earlier than 10 s after the join's world reset" on both games). On a host a guest's
  join now counts as running (`joining`, the existing reason "an instant join is running") from the roster's
  growth to the world reset the host runs for it. A guest that loads as usual sends no reset: the wait is given up
  `NET_JOIN_WAIT` (`BLOCKS_MAX` + 5 s = 15 s) after the roster last grew, with one line. `BLOCKS_MAX` is
  `pub(crate)` for it. `unsettled` and its test are unchanged. Test
  `a_host_waits_for_the_world_reset_of_each_guests_join`. Proof row "settled rule": unchanged, now also holds for
  a slow join; a host whose guest joined by a load shows the `no world reset for a guest's join in 15 s` line.
- `docs/NEXT-SESSION.md`, row "Smoother partner": the removed `net: network thread N ...` line is replaced by the
  new lines and their timing.
- The clippy gate named above passes now: the test's array type in `crates/unseamless-core/src/session_state.rs`
  got a local type alias (`type Read = fn(&SessionToggles) -> bool`); nothing else in that file changed.
