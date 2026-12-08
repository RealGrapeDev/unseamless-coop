# 01 - Combat Probes: Who Decided Each Hit and Parry, and How Late the Guest's Enemies Are (Log Only)

Date: 2026-12-07. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live** (the last session's logs), **static** (the
2.7.2.0 executable or our code, read-only), **outside** (web/community) or **inferred**.
Logs: host H, guest G, as in the README; the guest's clock read about 13.2 s ahead of the host's.

Source: the combat judge (three researchers: static combat, static network, logs and our code, outside; one judge
who re-read the authority tables, the slot-7 function, the parry block, the 0x0F receive check and the 0x04 gate in
the executable and re-counted the messages per minute in both logs). Addresses marked "static, this plan" were read
for this plan with `scripts/port/peek.cjs`.

Owner: "The guest claimed they had to parry earlier than normal ... I noticed when they got hit it was significantly
more delayed than playing on Seamless Coop." and "could each player handle their own hits and send it to eachother".

## Goal

The next session's logs answer, on one shared clock and without a switch being touched:
- **P1** every parry the game's parry test fires on each game: who parried whom, whether the parried one was a copy,
  its animation and how far into it; so the two logs give how often the guest's game parried and the host's real
  enemy was not (the mismatch rate) and how far apart.
- **P2** every hit between a player and anything else: which game decided it (the game's own authority table value)
  and what it sent; this confirms design A (each game decides the hits its own player takes) per hit.
- **P3** the rare combat messages one by one in fights (0x0F, 0x15, 0x57, 0x1C, 0x12, 0x30, 0x46, 0x47) with the
  shared-clock time and their first 16 bytes.
- **P4** the guest's copies of the enemies in a fight: when their animations start (against the owner's), how far
  into the animation the copy is when it first shows it, how often their 0x04 records arrive, their update rate.
- **P5** which game runs (has network authority over) which enemy near the players, and when that changes.
- **P6** HP lines (players, bosses, enemies in the fight) with their own allowance, never dropped behind animation
  lines.
- **P7** the enemy's reaction that the parry may not be alone in leaving to the owner: guard recoil and deflects
  (the attacker-side on-hit callback) and stance breaks (the poise break and the critical after it), on both games
  on the shared clock, so the logs show which game decided each and how late the other followed.

## What Is True Today

Who decides (judge, high confidence where marked verified)
- The damage module's "receive a hit" method, vtable slot 7 (+0x38), is `0x140445650` for the plain and enemy damage
  modules; the player damage module's slot 7 `0x14044D130` ends in it, after two special cases on the damage struct's
  byte +0x115 (static). It sorts the victim and the attacker into categories (`0x14044A7F0`: 0 none, 1 this game's
  main player, 2 a player special case, 3/4 a player-id character this game runs / does not run, 5/6 any other
  character this game runs / does not run) and reads a 7x7 table at `0x142A3B3F0` (or `0x142A3B4C0` when the damage
  struct's +0x11C is set), index victim x 7 + attacker (static, verified by the judge).
- The row "victim = this game's main player" is 1 for every attacker, enemy copies included: apply here, send nothing.
  A remote copy hit by a character this game runs gives 3: apply here and send the full record 0x0F (320 B) to all
  (`0x140CA1A80`). A character this game runs, in a block another game owns, gives 2: apply here, 0x15 (16 B) to the
  block's owner (`0x140CA3D10`) and 0x57 (poise, 16 B) to all (static, verified).
- The receivers refuse 0x0F and 0x15 aimed at a player (`0x140CA8FD0`: the victim's handle in the player set) (static,
  verified).
- Live: while the host lay dead (H 00:34:29.7 to about 00:34:45.0) the guest went from 205 HP to 0 with no 0x0F, 0x15,
  0x57 or 0x1C from the host. The guest sends 0x15 and 0x57 in exactly equal counts every field minute (enemies its
  game ran in the host's blocks); the host sent 0x0F only in field minutes and none in the Margit minutes; the guest
  sent 0x0F in Margit (3, 13, 14 per minute).
- **The parry** (static, verified by the judge; call site static, this plan): the parry block in `0x14044AF50`
  (`0x14044B492`..`0x14044B577`) needs the touched character's `parryable` modifier (bit 10 of the SDK's
  `CSChrActionFlagModule::action_modifiers_flags`), a range check and a not-yet-latched bit (the action-flag module's
  +0x214 bit 4). It writes 0x0101 to the damage struct's +0x25E/+0x25F and calls the parried character's slot 7 at
  `0x14044B562` (a 3-byte call through the vtable slot +0x38, returning to `0x14044B565`; the parried character's
  damage module in rcx, the parrier in rdx, the damage struct in r8). In slot 7 a set +0x25E goes straight to the
  apply (`0x140444BD0`, network flag 1) and sends nothing. Every game runs this test on its own copies; nobody sends a
  parry. A second block (`0x14044B1F9`..`0x14044B330`, the defender's `force_parry_mode`, bit 37) does the same the
  other way round.
- Ripostes and backstabs: throws started by the thrower's game against its copy, 0x12 (60 B) to all (static, from the
  researchers; not re-read by the judge).

What the build 22-23 probes give and miss (static, our code at 16c8ac9: partner_motion.rs `events_tick`, net_trace.rs)
- B3 (under `net_watch`) logs HP drops of this player and the other player (`EventKind::Plain`), both players'
  animation changes in boss fights (`FightAnim`, 200 a fight) and within 10 s of an HP drop (`FieldAnim`, 200 a
  session), and the fight bosses' animations with their elapsed time, under one allowance of 4 lines a second for every
  kind together (`motion::EVENTS_PER_SECOND`) and 600 a session (`EVENTS_MAX`): in a boss fight the animation lines
  use the 4 a second up and HP lines are dropped, and build 23's session cap cut every fight line at H 02:21:38 (the
  fix batch's spec 04 gives fight lines their own caps per fight, `EventKind::FightHp`).
- No line names a parry, a hit's decision or what it sent. Field enemies' animations are not logged.
- net_trace logs single messages only while a load is near (`detail_for`); fights have counts per 2 s only.
- Nothing logs which game runs an enemy, the enemy copies' update rate or their 0x04 arrival.

## Decisions

- One new probe switch, `combat_watch` (180, on), not `net_watch`: the hit hook runs on every hit and the owner may
  want it gone without losing the network lines.
- The hit hook is **log-only and jmp-back** at the entry of `0x140445650`: it reads registers and memory and returns; it
  forwards nothing (no arity risk, the build 22 spec 01 lesson). It is installed only when `combat_watch`,
  `parry_claim_watch` (04) or `parry_claims` (05) is on in the switch file at start (the `sign_watch_off_at_start`
  pattern); with all three off at start the function is not hooked at all. All three ship on (owner ruling 1).
- The hook calls no game function: it reads registers and memory only. The one game function the probes call is the
  game's handle lookup inside the existing guarded `horse_watch::chr_by_handle` (documented "game thread only"), and
  only from `tick()` (handles noted in the hook are resolved there), never from inside the hook.
- **Threads** (until research 11 proves where the hook, net_trace's send hook and `gate_read` run): state shared
  between them and `tick()` is atomics or `try_lock` only (a busy lock = the line is lost and counted), never a
  blocking lock, and no lock is ever held across a game call. A send is attributed to the open hit only on the same
  thread and at the same nesting depth: the hook keeps a small per-thread stack of open hits keyed by the entry's
  stack pointer; an entry at a stack pointer at or above the top's means the top has returned (it is closed then),
  and a send whose stack pointer is below an open hit's entry belongs to the innermost such hit. So a nested slot-7
  call (the `force_parry_mode` counter) neither steals nor loses the outer hit's sends.
- The table values are read from the game's own tables at run time, never copied into our source.
- Every line carries the shared clock (build 22 `net_watch::shared_clock_ms`) so the two logs can be matched.

## Research Before Code (read-only; results go in PORT item 137)

1. **The damage module's owner.** The damage module (ChrIns modules +0x98, per the static read; not charted in the
   pinned SDK) holds a pointer to its character; expected right after its vtable, as the SDK's other modules (for
   example `CSChrActionFlagModule::owner`). Confirm from the classifier `0x14044A7F0`, which reads the victim from it.
2. **Is the attacker a character?** The classifier treats rdx as a character only when a virtual call says so. The
   probe must not call it: list, from the executable's RTTI, the vtables of ChrIns and its derived classes; the hook
   reads rdx as a character only when its first quadword is one of them, else "not a character" (bullets, assets).
3. **Does every hit pass `0x140445650`?** Trace `0x14044D130`'s two special cases (+0x115 bit 1). If a hit on a player
   can skip `0x140445650`, add the same log-only entry hook at `0x14044D130` (its first 15 bytes hold no relative
   operand: static, this plan).
4. **The second parry call.** Find the slot-7 call of the `force_parry_mode` block (`0x14044B1F9`..`0x14044B330`) and
   its return address, so P1 knows both parry sites by `[rsp]`.
5. **"Runs here", as reads.** `0x1403F4060` says whether this game runs a character: always outside a session; the main
   player; a rider's mount follows its rider; ChrIns +0x53B bit 4; else the per-character NetChrSync entry at
   WorldChrMan +0x1E5E0 through `0x140509BC0` / `0x1404DEE70`. Start from the fix batch's spec 04 R3 answer (PORT item
   129: what the kind 5 of the chr's +0x58 object, tested by `0x1403F2C10`, means): if it is "run by another game" for
   every character kind, use that same field rather than a second chart. Else chart the entry for a handle so the probe
   reads the same answer without a call. If the lookup is too involved, log the SDK's ChrIns `network_authority` and
   `net_chr_sync_flags` raw and say in the PORT item what their values mean.
6. **The table value.** Which byte selects the second table (+0x11C), and that the tables are read-only data (so the
   probe reads them at run time). Our categories approximate the game's: 3/4 (a "player-id" character, a virtual
   call) cannot be told from 5/6 by reads alone; if research finds a field for it, use it, else the line marks the
   value `~`.
7. **Are a hit's sends synchronous?** 0x0F (`0x140CA1A80`), 0x15 (`0x140CA3D10`), 0x57 and 0x1C (`0x1404471F0`)
   reach the per-member send `0x140CB2130` on the game thread inside the slot-7 call. If one is queued for later,
   P2 attributes sends to the frame instead of the hit.
8. **The 0x04 record walk** (for P4's per-enemy gaps): the reader `0x1404E2A70` and the record writer `0x140CA9800`
   (handle, packed position and rotation, a short; 16 bytes more when the short is not negative): the message header
   and each record's length. If the walk cannot be made certain read-only, P4 logs only the per-message gaps.
9. **The 0x46 record** (reader `0x1404E0870`, writer `0x140CA9600`): whether it carries an animation id and a time.
   Recorded for reading P4; no code depends on it.
10. **The parried latch** (action-flag module +0x214 bit 4): whether the SDK charts it (`action_flags`?) and its exact
    offset; P1 logs it before the parry. (A critique reads it as set by the parry block, not by slot 7 or the apply.)
11. **Which thread** (a first-run step, log only): the thread id at the first call of the hit hook, of `gate_read`, of
    net_trace's send hook and of `tick()`, one line each, and a counter of calls whose thread differs from `tick()`'s.
    The hit function and the 0x0F reader `0x14050F520` are character and damage tasks that may run on task-worker
    threads. Until this is answered the decision "Threads" above holds. Spec 05 cannot wait for a live answer: its
    own research 3 settles the apply and send points statically (by the game's task phases, not by a thread id) before
    code, and these lines confirm it live (spec 05 checks at run time only that its apply runs inside its own task).
12. **Guard recoil, deflects and stance breaks** (for P7): the attacker-side on-hit callback (+0x60 in the hit test
    `0x14044AF50`): which game runs it for a guard against an enemy copy, and whether anything is sent; who decides a
    stance break on an enemy copy (the owner from poise in 0x0F/0x57, or the attacker's game), which message carries
    it, and how the critical after it (a throw, 0x12) is started. The reads that tell a guard recoil and a stance break
    apart on a character (an animation id class or a flag) for P7's lines.

## Changes

### `crates/unseamless-core/src/combat.rs` (new; `pub mod combat;`)

Pure, host-tested:

```rust
/// The game's character categories for a hit (0 none, 1 main player, 2 special, 3/4 player-id here/elsewhere,
/// 5/6 other here/elsewhere), from what a probe can read.
pub fn category(present: bool, main: bool, player: bool, runs_here: bool) -> u8
/// The trace types of P3 (never one of net_trace's NOISY types).
pub const TRACE_TYPES: [u8; 8] = [0x0F, 0x15, 0x57, 0x1C, 0x12, 0x30, 0x46, 0x47];
/// In combat: a boss fight on, or within COMBAT_MS (10 s) of a player's HP drop or a P2 hit.
pub fn in_combat(fight: bool, now_ms: u64, last_hit_ms: Option<u64>) -> bool
/// Enemies touched by a hit with a player: the 8 newest, forgotten 10 s after their last touch.
pub struct CombatSet { .. }  // touch(handle, now_ms), active(now_ms) -> impl Iterator<Item = u64>
/// A line budget: per second, per scope (a boss fight while one is on, else a load: reset at fight_started() and at
/// each load's end, the fix batch's spec 11 rule) and a session safety cap of ten scopes' worth, then one cap line per
/// scope (P1 300, P2 and P3 20/s and 3000 each, P4 400 a scope).
pub struct LineBudget { .. } // take(now_ms) -> EventStep (motion's Write / Cap / Quiet); new_scope()
/// Gaps between arrivals of one enemy's records: median and max over a 5 s window.
pub struct Gaps { .. }
```

### `crates/unseamless-core/src/motion.rs` (build 22's B3 budget, after the fix batch's spec 04; P6)

- Built on the fix batch's spec 04, which adds `EventKind::FightHp`, `FIGHT_HP_MAX` (300) and `FIGHT_LINES_MAX` (800),
  reset by `fight_started()`. One kind per HP line: in a boss fight `FightHp` (its per-fight caps; no second fight
  cap), outside a fight the new `EventKind::Hp`.
- `EventKind::Hp` (new, outside fights): `HP_PER_SECOND = 8` and `HP_MAX = 1000` a session; it does not count against
  `EVENTS_PER_SECOND` or `EVENTS_MAX`.
- Both HP kinds take their per-second allowance from `HP_PER_SECOND`, never from the 4 a second the animation lines
  share, so an HP line is never dropped behind animation lines (P6's aim). If fix 04 already left `FightHp` outside
  `EVENTS_PER_SECOND`, nothing changes for it here. `EventKind::Plain` stays for any other plain line.

### `crates/unseamless-coop/src/combat_watch.rs` (new)

- `DAMAGE_HIT_OFFSET = 0x140445650 - base`, `DAMAGE_HIT_PROLOGUE` = its first 20 bytes (seven register pushes, rbp, rsi,
  rdi and r12-r15, and a frame `lea rbp,[rsp-0x1F0]`, no relative operand: static, this plan and a critique).
  `PARRY_RETURNS` = `0x14044B565` and research 4's site. Byte-checked, log-only jmp-back hook (registers read, nothing
  written), installed per the decision above; `catch_unwind` around the body.
- The hook (thread per research 11): returns at once unless one of the three switches is on. Reads the victim
  (research 1), the attacker (research 2), the damage struct's +0x25E, +0x25F, +0x34 (kind) and +0x11C, and `[rsp]`.
  Whether each side is the main player, another player (the player set) or another character, and whether this game
  runs it (research 5); the table value for that pair (research 6), printed as read, whatever it is (the slot-7
  switch also has a value 4, a virtual call through the vtable at +0xA8: static, a critique, re-checked by this
  plan). It opens a hit (victim and attacker handles, the values, the sends seen so far) on its per-thread stack
  (decision "Threads") that net_trace's send hook appends to (research 7); a closed hit is handed to `tick()`, which
  resolves the handles and writes the line at the frame's end.
- **P1**: when `[rsp]` is a parry return site: one line (its values read in the hook, written by `tick()` at the frame's
  end) with the parrier and the parried, whether the parried is a copy, its animation id and elapsed time (the SDK's
  `CSChrTimeActModule`, as B3 reads it), the parrier's animation, the latch before. Also told to spec 04
  (`parried_a_copy`) and spec 05 (the claim capture). A stagger applied by spec 05 does not pass the parry block, so
  it is not a P1 line; it has its own lines in spec 05.
- **P2**: a hit with a player on either side, or with a fight boss or a combat-set enemy on either side: one line
  (budget 20/s, 3000 a scope). The non-player side of a hit with a player is touched into the `CombatSet`. Spec
  05's own slot-7 call (the owner's apply of a claim) is marked `from a claim` (combat_watch knows it is inside its
  apply), never counted as a game parry or an ordinary hit.
- **P4** (per frame, the fight's bosses and the combat set, at most 8): each copy's (not run here) animation id change
  with its elapsed time at first sight (budget 400 a scope), for combat-set enemies only: the fight bosses' animation
  changes with their elapsed time are already B3's `boss anim` lines on both games (no second line); every 5 s per enemy
  in combat: its update rate (ChrIns omission mode +0xB4, as partner_motion reads it for players), whether this game
  runs it, its 0x04 record gaps (from net_trace, research 8).
- **P7**: per research 12, for the fight's bosses and the combat-set enemies on both games: each guard recoil or
  deflect and each stance break, with the shared clock, the character's animation, and whether this game runs it
  (budget shared with P2).
- **P5**: every 30 s in a session, one line: how many active characters within 30 m of any player this game runs,
  and each fight boss's state; a line whenever a combat-set enemy's "runs here" flips.
- `pub fn in_combat() -> bool` for net_trace (a boss fight on, or 10 s after a player's HP drop or a P2 hit).

### `crates/unseamless-coop/src/net_trace.rs`

- Built after the fix batch's spec 11 (which budgets the trace window and counts messages to this game itself and
  0x26 per window, all in `on_message` / `detail_ms` / `frame`).
- **P3**: its own branch in `on_message`, taken before `on_message`'s `net_watch` gate (today the function returns
  at once with `net_watch` off) and outside fix 11's window budget: with `combat_watch` on and
  `combat_watch::in_combat()`, a message of a `TRACE_TYPES` type gets one line (budget 20/s, 3000 a scope) with the
  shared-clock time and 16 bytes of its head (bounded by the message and the handler's buffer, as `head_len` does),
  unless the load detail window already logged it; like fix 11's window it skips messages addressed to this game itself.
- The send hook on the game thread appends the type to `combat_watch`'s open hit (research 7): a call added to the
  existing closure (net_trace's hook stays the only hook on the send).
- The read wrapper, for a 0x04 read in combat: walks its records (research 8) and notes the arrival time of each
  combat-set enemy's record for P4. Reads only, inside the handler's buffer; a walk that does not end exactly at the
  message's length is dropped for that message (one warn line a session).

### `crates/unseamless-coop/src/partner_motion.rs` (B3; P6)

- `events_tick`, after the fix batch's spec 04 (which passes the own and partner HP lines as `FightHp` in a boss fight):
  player HP lines outside a fight use `EventKind::Hp`. New HP lines (`FightHp` in a fight, `Hp` outside): each fight
  boss's HP drop (`boss hp -N`) and each combat-set enemy's (`enemy {h} hp -N`), on both games (the owner's real value,
  the copy's predicted one).

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `CombatWatch` (180); `LIVE_NAMES`: `("combat_watch", "log only: every parry and every hit between a player and
  anything else (who decided it, what was sent), the combat messages one by one in fights, the enemies' copies
  (animation starts, update rate, 0x04 gaps), which game runs which enemy, HP lines with their own allowance, guard
  recoil and stance breaks (combat_watch.rs)")`. `LIVE_ON`: `true`. Stamp `[defaults 2026-12-07s]`. `pub fn
  live_combat_watch()`, `combat_watch_off_at_start()`.

### `crates/unseamless-coop/src/lib.rs`, `solo_rules.rs` `install`, `features/session_actions.rs`

- Where build 23 registers its modules (re-checked at 16c8ac9): `mod combat_watch;` in `lib.rs`; its `install(base)`
  in `solo_rules::install`'s list right after `crate::net_trace::install(base)`; its `tick()` in
  `features/session_actions.rs` `module_ticks` (a `timed(..)` entry, `FrameBegin`), after the fix batch's entries.

### `crates/unseamless-coop/src/net_watch.rs`

- A `HookSlot` for the hit hook (after any the fix batch adds), so its time is in the hook-timing lines and in fix
  11's slow-frame line ("hooks"). The hit hook never asks the OS about memory (`door_watch`'s readable helpers): it
  reads characters the game's own sets or lookup gave and read-only image data only.

### `scripts/port/check-source.cjs`

- `DAMAGE_HIT_PROLOGUE` (and `DAMAGE_PLAYER_HIT_PROLOGUE` if research 3 adds it) found by name.

### `docs/PORT-2.7.2.0.md`

- Item 137: the authority table's meaning in our words, the parry block and its call sites, the classifier's
  categories, every research answer, the line formats.

## Live Switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `combat_watch` | 180 | on | probe | no P1-P7 lines; off at start (with 04/05's switches off): the hit function is not hooked |

Stamp: `[defaults 2026-12-07s]`.

## Log Lines

- `combat_watch: the hit function hooked at {site:#x} (parry sites {a:#x}, {b:#x})` / `log::warn!` `combat_watch: the
  hit function reads differently at {site:#x} - not hooked (no parry or hit lines)` / `combat_watch: the hit function
  not hooked (combat_watch, parry_claim_watch and parry_claims off at start)`
- P1: `combat: parry {t} ms ({clock}) - {parrier} parried {parried} ({a copy|runs here}), its anim {id} ({e} ms in),
  parrier anim {id}, latch {0|1}`
- P2: `combat: hit {t} ms ({clock}) - {victim} by {attacker}: table {v}[~]{, parry counter}{, kind {k:#x}}; sent
  {0x0f 0x1c|nothing}`, where a side reads `own player`, `player {tag}`, `enemy {h:#x} (runs here|copy)`, `not a
  character`
- P3: `combat: msg {t} ms ({clock}) {sent|read} {type:#04x} {len} B {to|from} {peer} [{16 bytes}]`
- P4: `combat: enemy {h:#x} anim {id} ({e} ms in at first sight, {copy|runs here})`; every 5 s in combat `combat:
  enemy {h:#x} 0x04 every {p50} ms (max {max}, {n} records), update mode {m}, {copy|runs here}`
- P5: `combat: this game runs {n} of {m} characters within 30 m of a player; bosses {h:#x} {here|elsewhere}, ...`
  (every 30 s); `combat: enemy {h:#x} now runs {here|elsewhere}`
- P6: `net: event {t} ms ({clock}) - {own|partner|boss|enemy {h:#x}} hp -{n}` (B3's format)
- P7: `combat: enemy {h:#x} {guard recoil|deflect|stance break} {t} ms ({clock}) ({copy|runs here}), anim {id}`
- Research 11 (once each): `combat_watch: thread {hit hook|gate_read|send hook|tick} = {id}`; every 60 s if any:
  `combat_watch: {n} hook calls off the tick thread`
- Each budget's cap line once per scope: `combat: {parry|hit|message|enemy} lines: cap reached ({n}); nothing more this
  {fight|load}` (and once a session at the safety cap: `... nothing more this session`)

## Failure Paths (what the player sees)

Nothing: log only. A prologue mismatch: no hook, one warn line; P3, P5's boss lines and P6 still work. A panic in the
hook: caught, the line lost, the game's hit untouched (the hook writes nothing). Cost: reads only, per hit (a group
fight: tens a second) and per frame for at most 8 enemies; lines capped.

## Tests

`unseamless_core::combat::tests`
- `a_hit_stack_closes_a_hit_when_a_shallower_entry_comes_and_gives_a_send_to_the_innermost_open_hit`
- `categories_follow_the_games_numbering` (main 1; another player copy 4; another character run here 5, a copy 6;
  nothing 0)
- `the_combat_set_keeps_the_eight_newest_and_forgets_after_ten_seconds`
- `a_line_budget_caps_per_second_and_per_scope_with_one_cap_line_and_starts_again_at_a_new_scope`
- `in_combat_opens_for_a_fight_or_ten_seconds_after_a_hit`
- `gaps_report_the_median_and_the_longest`

`unseamless_core::motion::tests`
- `hp_lines_have_their_own_allowance` (outside a fight: four animation lines in a second never stop an HP line;
  HP_MAX caps them)
- `an_hp_line_in_a_fight_uses_fight_hp_and_no_second_fight_cap` (on top of the fix batch's spec 04 tests)

`net_trace` tests: `trace_types_are_not_noisy_types`; the 0x04 walk on made-up buffers (`a_walk_that_does_not_end_
at_the_length_is_dropped`, both record lengths).

`solo_rules::live_default_tests`: `combat_watch_sits_after_os_query_budget` (index 180, on; the stamp is
pinned by the batch's last switch test).

## One-Run Proof

Normal play, no test sheet (nothing toggled; every switch of build 24 ships on; field fights and whatever parryable
enemies and bosses come up; the guest parries on its own timing, as it would alone):
- P2 on the guest: every hit it takes reads `own player by enemy ... (copy): table 1; sent nothing`, and its HP line
  comes before any host message about it (design A confirmed). On the host: each guest hit on the boss is a read 0x0F
  (P3) about 60-75 ms (shared clock) after the guest's P2 `... table 3; sent 0x0f 0x1c`.
- P1 on both: the guest's parries of its copies; the host's own parries of its real enemies (by its copy of the
  guest). Each host-side parry is paired with the guest's parry-animation start (B3 animation lines), its claim (spec
  04's lines) and the guest's HP line on the shared clock: how often the host's own game also parried a swing the
  guest claimed (spec 05 applies once), and how often a parry was "hit and boss parried" (the guest's HP drop and a
  host-side parry of the same swing; inferred in the README). With a build 23 partner, the same pairing gives the
  vanilla mismatch rate (guest yes / host no).
- P7: who decided each guard recoil and stance break, and how late the other game showed it.
- P4: the boss's and field enemies' swing starts on the guest against the host (lag in ms) and the elapsed time at
  first sight (about 0 = starts late from the beginning; about one way = skips ahead); 0x04 every about 83 ms.
- P5: whether the guest's game runs any enemy near the players, and which.

Disproven (for A) by: a hit on the guest whose HP drop on the guest follows a host message carrying it, or any guest
P2 line with a table value other than 1 for its own player as victim.

## PORT Item

- Item 137 (above).

## Not Doing / Still Unknown

Not doing
- No behaviour change, no message sent, no game function called except the guarded handle lookup from `tick()`.
- Guard and deflect ids are not charted until research 12: P2's damage kind, P1 and P7 stand in; a guard shows as a
  hit with a guard reaction (0x1C) in P3.

Still unknown
- How the copies start and smooth their animations (research 9 and P4 tell).
- Guard recoil, deflects and stance breaks on the enemy: probably the same owner-side shape as the parry (inferred);
  research 12 and P7 settle it. If so, the same "the player's game decides, the owner applies" rule comes in a later
  build, after the owner sees the parry working (ruling 6); build 24 only logs them.
- Why the host's value-3 0x0F never fired in the Margit minutes (victim gates `0x1403F4300` / `0x1403F2F80` not
  followed); P2 shows it per hit.
- How poise is shared after the owner applies a remote record (research 12).
- The shared clock's accuracy inside fights (build 22 B2: a few ms typically, up to about half the leg asymmetry).

## Implementation Notes

Built 2026-12-07 in a copy at build 23 (16c8ac9, without the fix batch 2026-12-07c); NOT run in game. Research answers:
PORT item 137. Where this spec and the code disagreed, the code's facts won:
- **Switch index and stamp.** This tree's table ends with `rejoin_retry` (157), so `combat_watch` is 158 under
  `[defaults 2026-12-07h]`, pinned by `combat_watch_sits_after_rejoin_retry` (the spec's 180 / `2026-12-07s` /
  `..._after_os_query_budget` assume the whole batch; the merge renumbers by adjacency).
- **No `FightHp`.** The fix batch's spec 04 is not in this tree: `motion::hp_kind(fight)` returns the new
  `EventKind::Hp` (8 a second, 1000 a session, apart from the other kinds) in and out of fights; the merge makes it
  return `FightHp` in a fight. The second motion test is `an_hp_line_in_a_fight_has_its_own_allowance`.
- **No specs 04 / 05 here.** The hooks install on `combat_watch` alone (`combat_watch_off_at_start`); nothing is told to
  `parried_a_copy` or a claim capture, and no line is marked `from a claim` (the merge adds both switches to the install
  test and the mark).
- **Categories are exact by reads** (research 2 and 5): 3/4 vs 5/6 comes from the PlayerGameData event id, so `~` marks a
  cell only when "runs here" is unknown (then both raw authority fields are printed). `combat::category` takes a fifth
  input (`special`, category 2).
- **"Runs here" by reads, no call** (PORT 137 research 5), including the set index for plain and open-field sets; a
  ridden mount, an unexpected set class, an index not found or masks that overlap read "unknown".
- **A second hook at `0x14044D130`** (research 3) records only the player function's two own applies.
- **Five call sites, not two**: the normal hit, the parry counter and the nested call are named too (`HIT_SITE_RVAS`;
  check-source checks each follows a slot-7 virtual call). A counter hit is a P2 line with `, parry counter`.
- **The latch** is set by the parry block after the call, so it reads 0 at hook time (logged as "latch before").
- **P7** logs stance breaks only (the super armor's durability falling to 0 or below, P2's budget): guard recoil and
  deflect ids are not charted (research 12).
- **Lines in a session only.** All P1-P7 lines wait for a Host/Client lobby; the hooks return at once outside one.
- **`player {handle}`** instead of `player {tag}`: the hook has no Steam id for a player character; the handle is not
  personal.
- **P4's animation lines** are for combat-set copies only (the bosses' are B3's, under `net_watch`); the per-enemy 5 s
  lines cover the bosses and the set. P6's boss and enemy HP lines need `combat_watch`; the own and partner HP lines
  are written with either switch.
- **Time stamps.** The hook keeps the monotonic time; the tick converts it to the shared clock (no clock call in the
  hook).
- `LineBudget::take` returns motion's `EventStep`; `session_full()` tells the cap line's words.

### Review (2026-12-07, after the build; static and unit tests, NOT run in game)

Fixed (details in PORT item 137, "Review fixes"):
- **The hook gates only the hit lines.** `frame()` ran nothing without the hook; now the fight, the combat window, the
  scope resets, the census (P5), the bosses' and the set's 5 s lines and stance breaks, the 0x04 gaps, P3 and P6 run on
  `combat_watch` alone, as the Failure Paths say. A prologue mismatch loses P1 and P2 only.
- **P4's animation line** has the shared-clock time (`combat: enemy {h:#x} anim {id} {t} ms ({clock}) ({e} ms in at
  first sight, {copy|runs here|runs ?})`) and is written for combat-set enemies on both games, so the owner's start is
  on the same clock as the copy's. The animation an enemy is already in when it is first watched gets no line.
- **The first hit of a field fight is traced.** The hook notes a hit with a player at once (an atomic, before the hit's
  own sends pass net_trace), and a sent or read hit record (0x0F, 0x15) opens the combat window in net_trace, so the
  receiving game traces it too (a small widening of "in combat": a hit record is a hit).
- **A hit's sends are its own.** Only 0x0F, 0x15, 0x57 and 0x1C count as the hit's "sent"; anything else seen while it
  is open is listed apart, and a hit closes as soon as its entry's return-address slot no longer holds its return
  address (read on the hit's own thread only).
- **Every parry is a P1 line**, before P2's player / watched filter.
- **No blocking lock on the game thread.** The session-end reset and new scopes of P3's budget never wait: a change the
  tick cannot make at once is made by the budget's next holder; `message_line` writes after letting the budget go.
- **Switch off = build 23's B3.** With `combat_watch` off the players' HP lines are `EventKind::Plain` again.
- **Boss and enemy HP lines cannot use up the players'.** They have a second budget (`EventKind::Hp` in
  `Events::enemy_budget`, its own cap line), kept across loads like the first; at the merge they move to `FightHp`.

Rejected: none of the review's findings (the two blocking-lock findings were one issue, fixed once).

Left open (need a live run, or the merge):
- Research 11's thread answers and the One-Run Proof (a live session).
- P7's guard recoil and deflect lines: their ids are not charted (research 12); stance breaks only, P2's parry counter and
  kind and P3's 0x1C stand in, as "Not Doing" allows.
- Specs 04 / 05 tie-ins (`parry_claim_watch` / `parry_claims` in the install test, `parried_a_copy`, the claim capture,
  `from a claim`), `FightHp` in `motion::hp_kind(true)` and for the boss / enemy HP lines, and the fix batch's spec 11
  window budget in net_trace: absent from this tree, for the merge.

**Merged into build 24 (2026-12-07):** `combat_watch` 180, stamp `[defaults 2026-12-07s]`; the test is renamed
`combat_watch_sits_after_os_query_budget` (adjacency to 179, pins 180). `motion::hp_kind(true)` returns the fix batch's
`EventKind::FightHp`, `hp_kind(false)` this spec's `EventKind::Hp` (its own 8 a second, 1000 a session); the enemy HP
budget starts a new fight with the players' (`enemy_budget.fight_started()`), and the enemy HP line writes the fight cap
line. The two copies' core `combat.rs` are one file (one `LineBudget`; `EventStep::FightCap` never comes from it and is
matched with `Quiet`). `HOOK_SLOTS` is 9 (`CombatHit` and spec 03's `EnemyTimer`). The P1 branch hands every parry to
`claim_watch::on_parry` and every hit an enemy lands to `claim_watch::on_hit`; `hooked()` and `runs_here_now(chr)` were
added for spec 04. Not added: `parry_claims` / `parried_a_copy` / the claim capture / `from a claim` (spec 05 stopped);
the hooks still install on `combat_watch` alone. The table's end (184 entries) and the final stamp `[defaults
2026-12-07u]` are pinned by the combat batch's `parry_claim_watch_sits_after_smooth_enemy`; gates run on the merged tree
(PORT item 137).

**Cross review of build 24 (2026-12-07):**
- The fight scope and the boss handles of the tick come from the fix batch's `boss_watch::fight_bosses()` (its latch
  keeps the fight through this player's own death and hold in it) instead of boss_rules' `fight_boss_handles()`, which
  goes off at 0 HP: a dead or held host no longer logs the fight's boss as a plain enemy, and its combat messages keep
  the fight's scope (`in_combat`) instead of the 10 s hit window. Test
  `claim_watch::tests::the_combat_lines_keep_the_fight_through_this_players_death`.
- net_trace's `detail_open()` (combat_message's "the trace logs it itself") now applies the trace's own limits: the
  session cap `detail_max()` (60,000 with `log_budgets`, not build 23's 40,000) and, with `log_budgets`, the open
  window's 3000 lines. Before, a combat message was written twice past 40,000 trace lines, and not at all in a window
  past its 3000. Test `net_trace::tests::the_trace_takes_a_combat_message_only_under_the_same_limits_as_its_lines`.
- The hooks stay installed on `combat_watch` alone (the merge's choice); the install line with `combat_watch` off at
  start now says that parry claim logging rides on these hooks. `solo_rules::parry_claim_watch_off_at_start` (dead,
  its comment said the opposite) was removed and `live_parry_claim_watch`'s doc says the switch rides on
  `combat_watch`.
