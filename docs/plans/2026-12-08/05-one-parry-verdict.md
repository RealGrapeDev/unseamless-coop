# 05 - One parry verdict: the parrier's game decides, the enemy's owner applies the stagger

Date: 2026-12-08 (plan). Game: ELDEN RING 2.7.2.0. Paths relative to the repo root. Nothing built or run. Evidence
labels as in 01. Logs and clock as in 01.

Source: the parry_damage judge (report 7, high confidence), sweep A (combat 04), sweep B (B7, the shared clock). This
spec lifts the stop of combat spec 2026-12-07/05 (`parry_claims`, PORT item 141) with the answers below.

Owner: "The guest appeared to land parries, but they still took the damage from the boss."

## Goal

- A parry that counts on the parrier's screen counts on the enemy: the parrier takes no damage, the real enemy staggers,
  a riposte is possible, on both screens.
- A press that is a miss on the parrier's screen is a miss everywhere: never "the boss staggered but I took the damage".

## What is true today

Each parry exchange is judged twice and nothing reconciles the two verdicts (live, 15 presses by the guest; static).
- Damage to the guest is decided by the guest's own game only: the hit-table row "victim = this game's main player" is
  1 (apply here). The host's real swing meeting the guest's copy is cell 0 (nothing applied, nothing sent; live 231954,
  270287). The guest's game parried its copy 9 of 9 times with no own hit within 1.5 s.
- The real enemy's stagger is decided by the host's own parry block only, against its copy of the guest, whose parry
  animation reaches the host 93-142 ms late (10 pairs). The guest's parry never reaches the host (the vanilla block sends
  nothing; build 24's claim word is log-only).
- The 15 presses: both games parried 3 (claims 4, 6, 8: correct, one stagger, a riposte at 8); only the guest's game 6
  (claims 1, 2, 3, 5, 7, 9: no damage, the boss never staggered, its combo went on); only the host's game 2 (434942,
  437726: the guest pressed early, its own game hit it for 177, 373 ms into the parry at 434942, then the host's late
  copy-parry staggered the boss, 2020015 at 434988, 2008500 at 437771, seen by the guest 16-45 ms after its hit
  reaction: report 7 word for word); missed on both 4.
- Claim words (kind 49) took 180-292 ms to arrive: the side-channel driver sleeps `POLL_INTERVAL` 100 ms (coop.rs). The
  side channel is Steam reliable and ordered: 9 of 9 delivered.
- Spec 05's open questions answered: "already staggered" needs no game field: our own mark is `combat_watch`'s slot-7
  hook at the parry return site `0x14044B565` (plus the force-parry site `0x14044B32A`), which fires on every
  parry-block success; with the owner record's bit-10 edges it decides "already parried in this window" (the dry run
  refused exactly claims 4, 6, 8 that way). Research 1(e) (slot 7 with the host's copy of the guest as attacker staggers)
  is answered live 5 of 5; 1(g) (claims find their enemy) live 9 of 9 for a field enemy and a boss.
- Static: in the parry block, slot 9 false (`0x14044B53D`) goes to the return-0 exit `0x14044B57B`, the same exit as the
  bit-10, range, may-hit and parrier-flag tests. Slot 9: rdx = parrier, rcx = the parried's damage module, r8 = struct.

## Decisions

1. **The host's game stops judging a claiming partner's parries** (owner decision 4, default yes): an enemy slot-9 hook
   returns the vanilla "no parry" for that partner's copy, so the partner's own game is the only judge. This replaces
   combat ruling 2's "if the owner's game also parried, apply once".
2. **The carrier stays the side-channel claim word** (kind 49 "claim1", answered by kind 50); it is made faster
   (park/unpark instead of a 100 ms sleep). Spec 05's research 2 and 8 (a new game message type) drop out.
3. **The owner applies the stagger** by spec 05 route (ii), the approved steps only: constructor `0x1405294B0` in a
   0x270-byte buffer, kind 0x40, fields per spec 05, +0x25E/+0x25F = 0x0101; enemy damage module slot 7 with this
   game's copy of the claimer in rdx; latch |= 0x10; the destructor behind a drop guard. Never slot 9, `0x1404449D0` or
   `0x1404455F0`.
4. **Refusals** (state only): not in session, unreadable, loading, gone, not run here, dead (HP), in a throw (the throw
   node, both roles; never bits 2/3, because crit_coop clears bit 3), **already parried** (a parry mark on this enemy at
   or after the start of the parry window the claim names, found from the owner ring's last rising edge of bit 10 at or
   before T), **scripted** (owner decision 4: `cutscene_watch::playing()`, or a current base-layer play that is neither
   the claimed play nor one ever seen with bit 10 on this enemy; not a time window). Every outcome is answered with kind
   50.
5. **The force-parry path stays vanilla**, logged only (owner decision 4).
6. **Automatic breaker:** two applies with no parried-reaction play within 10 frames, or a parry mark on an enemy still
   inside a stagger we applied -> `PARRY_SOLE` leaves the hello for the session, both games fall back to vanilla
   copy-parries, one warn line.
7. **Symmetric:** the guest's game suppresses its own copy-parries of the host on enemies the guest runs, and applies the
   host's claims.

## Research before code (read-only, results go in PORT item 147)

- R1, slot 9: every caller of damage-module vtable +0x48 (the parry block at `0x14044B538`, the force-parry block, any
  other); every false exit of `0x140444E30` is a vanilla "no parry" (`0x140445470` only returns r14b = 0); arity 3, bool
  in al; which vtables hold `0x140444E30`, and whether the player damage module's slot 9 differs (not hooked); the
  prologue takes an ilhook retn hook (no relative operand before +0x15).
  - A caller that treats false differently: the [rsp] == base+0x44B53B filter already limits the hook to the parry block.
  - Slot 9 cannot be hooked: the same filtered retn hook on the may-hit test `0x1404449D0`, keyed on [rsp] ==
    base+0x44B4C2 (same return-0 exit).
- R2, the apply point: the task and phase that runs the hit test `0x14044AF50`, and the per-frame caller of the 0x0F
  remote-hit receive `0x14050F520`, where the game applies remote hits to its own enemies. Primary: run pending applies
  in a jmp-back hook at the start of that receive. Fallback A: a registered Feature in the same phase, shown serial
  against the hit-test workers (17-30k hook calls a minute ran off the tick thread). Fallback B: a jmp-back hook at the
  start of the enemy's pending-reaction consumer (PORT 141 research 4).
  - Fallback C (none of the three proven serial): no apply point of our own. The owner's game answers the claim inside
    its own parry test instead: the slot-9 hook (R1) returns the game's own "parry" (true) for that claimer's copy and
    that enemy when a fresh claim (kind 49) for the enemy's current attack is already pending, so the game's own parry
    block applies the stagger inside its own hit test (serial by construction); without a pending claim it returns
    false (decision 1). A claim that arrives after the owner's test for that attack is answered "late" (kind 50) and
    logged. Decisions 1, 4 and 6 stand; decision 3's constructor path is not built.
  - Stop rule, last resort: R1 also fails (slot 9 and the may-hit test both unhookable) -> nothing of this spec is built
    (no suppression without an apply); `parry_claims` is reserved, the probes ship, and the item names the blocker.
- R3, the base layer: which time-act field gives the full-body play rather than the 2009000 hit-flinch overlay (it
  replaced the attack id in claims 4, 5, 7, 9). Fallback: learn overlays from data: an id that starts within 80 ms after
  a hit on that enemy, 3 times of 3, is an overlay, excluded from play tracking and from the scripted rule.
- R4, the side channel: the driver loop can use park_timeout / unpark safely; whether a per-message NoNagle flag can be
  set for kinds 49/50. Fallback: the 8 ms combat poll alone (about 70-130 ms).
- R5, copy to peer: the map `boss_target` uses ("peer copy peer-...") maps a ChrIns to its Steam peer without a game
  call and can be read from the hook thread (an atomic snapshot updated on the tick). Fallback: suppress only when
  exactly one remote player is present and its peer offers `PARRY_SOLE`.

## Changes

### `crates/unseamless-coop/src/parry_sole.rs` (new)

- An ilhook retn hook on enemy slot 9 `0x140444E30`: returns false without calling the original only when [rsp] ==
  base+0x44B53B (the parry block's call; the force-parry block stays vanilla), rdx is a player ChrIns that is not
  WorldChrMan.main_player, that copy's peer has a fresh hello offering `caps::PARRY_SOLE` (16) and this game offers it
  too, and the parried runs here (`combat_watch::runs_here`). Otherwise the original.

### `crates/unseamless-coop/src/claim_watch.rs`, `crates/unseamless-core/src/combat.rs`

- `received()` queues the apply; the apply runs at R2's point (decision 3); `state_check` gains the refusals of decision
  4 with the parry-mark window and the scripted rule; the breaker (decision 6). `caps::PARRY_SOLE` = 16 in the hello.
  `combat_caps.rs` offers 16 when `parry_claims` is on and the slot-9 (or may-hit) hook installed; the breaker withdraws
  it.
  Dedup by (peer, boot, seq).

### `crates/unseamless-coop/src/combat_watch.rs`

- The slot-7 hook at `0x44B565` and `0x44B32A` records parry marks per enemy (any parrier) for the "already parried"
  rule; our own applies record theirs.

### `crates/unseamless-coop/src/coop.rs`, `progress.rs`

- `park_timeout(POLL_INTERVAL)` replaces the sleep; `progress::report` unparks the driver for kinds 49/50; the driver
  polls every 8 ms while the combat pair has `PARRY_SOLE` and a fight or a candidate enemy is near. Expected arrival about
  60-110 ms instead of 180-290 ms. (Every progress word benefits; spec 09's banners included.)

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `ParryClaims` (197, behaviour, research-gated); `LIVE_ON` `true`; stamp `"[defaults 2026-12-08e]"`. Stopped by
  the last-resort stop rule (R1 fails, so neither R2's apply points nor fallback C can be built): text `"reserved: not
  built in build 25 (see PORT item 147)"`.

### `scripts/port/check-source.cjs`, `docs/PORT-2.7.2.0.md`

- The slot-9 prologue and arity row (or the may-hit test's; the matching `hook::RETN_ARITY` row), R2's hook site, the return sites. Item 147; item 141's
  status: "unstopped by plan 2026-12-08/05"; combat spec 05's status line updated.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `parry_claims` | 197 | on | behaviour (research-gated) | vanilla copy-parries on the owner, claims logged as "would apply" (build 24) |

Stamp `[defaults 2026-12-08e]`. Mixed builds: `PARRY_SOLE` must be offered fresh by both games; build 24 never offers 16
and its `caps::ALL` ignores the bit, so with a build 24 peer both directions stay exactly build 24. A third player without
the side channel stays vanilla.

## Log lines

- Claimer: `combat: parry claim {N} sent (enemy {H}, anim {A}, T)`; `... answered applied|refused {why} after {ms}`;
  `... own hits by {H} between the parry and the stagger's arrival = {k}` (measures the multi-hit risk).
- Owner per claim: `combat: parry claim {N} from {peer} applied: enemy {H}, play at apply {p}, arrival {ms} after T,
  apply {f} frames after arrival, stagger play {X} after {ms}` or `... no stagger within 10 frames`.
- Owner per suppressed press: `combat: copy parry left to {peer} (enemy {H}, anim {A}, copy parry anim age {ms})`.
- Owner per apply: bit-10 frames and parry marks seen on the enemy during the stagger play (expect 0; any trips the
  breaker with one warn line).
- `combat: claim {N} refused scripted: play {X} (parryable ever: no) cutscene {y|n}`; `combat: overlay learned: {type},
  {id}` once per id.
- Both games: the 60 s off-tick count split per hook (hit / gate_read / send); once each, the thread of the remote-hit
  receive and of our apply; once a minute in fights, the claim carrier's delay (min / median / max).

## Failure paths (what the player sees)

- A claim lost when the link breaks: no stagger; the guest took no damage; both logs "no answer".
- A refused claim: no stagger, logged with the reason. A stale hello or a link end: the slot-9 hook passes through at
  once (vanilla).
- The breaker trips: vanilla copy-parries for the rest of the session (build 24 feel).

Expected on this session's 15 presses: 9 staggers, 0 "boss staggered but I took damage" (the 2 early presses become plain
misses on both screens), 4 real misses.

## Tests

`unseamless_core::combat::tests`: `suppress_only_for_a_fresh_sole_peer_at_the_parry_block`,
`already_parried_by_the_bit10_window`, `scripted_by_play_not_time`, `throw_refused_by_the_node`,
`breaker_after_two_applies_with_no_reaction`, `dedup_by_peer_boot_seq`, `a_build24_hello_keeps_vanilla`.
`solo_rules::live_default_tests`: 197 on, stamp `[defaults 2026-12-08e]`, end pinned at 197.

## Proof from normal play (no test sheet)

The next fight with parries: per press, the claimer's "answered applied" and the owner's "applied ... stagger play X",
or "copy parry left to" for a late copy press, and no own hit on the claimer between its parry and the stagger.

## Still unknown

- The apply point's thread safety (R2); slot 9's other callers (R1); the base-layer field (R3).
- Multi-hit swings: whether a later hitbox of the same swing can hit the guest in the ~120-180 ms before the real
  stagger reaches it (the "own hits between" line measures it).
- Handles of event-spawned adds and boss summons; whether any parried-stagger or phase play carries bit 10 (inferred no).
- The shared clock is good to about +-50 ms (sweep B B7); the leads carry that error. The design does not depend on it.

## Implementation notes

Built 2026-12-08 in build 25 (NOT run in game); the research answers are in PORT item 147. Where this plan and the code
differed, the code won:

- **Numbering.** In this copy `parry_claims` is switch 185 (right after `crit_every_enemy`) under the stamp
  `[defaults 2026-12-08a]`; the plan's 197 and `e` are the merged numbers.
- **Research.** R1 and R2 hold as planned (slot 9 hookable, same function in the plain, enemy and player damage
  modules; the receive is called every frame by WorldChrMan's ChrNetwork task, index 64, before the damage manager's
  120-122), so fallback C and the stop rule were not needed. R3 (no layer field charted) and R4 (no per-message NoNagle:
  the Transport sends bytes with one flag set) use their fallbacks: overlays learned from data, park/unpark plus the 8 ms
  poll. R5: `show_players::copy_views` gives the copy-to-peer map; the tick stores sole copies in atomics.
- **No step-0 wrappers.** This tree has no `place_*` hook wrappers; `parry_sole.rs` uses ilhook directly with byte
  guards (as `combat_watch` and `solo_rules` do), the apply point first and slot 9 only once it is in (never suppression
  without an apply), and slot 9 only when all three vtables hold it.
- **The struct.** Decision 3's "fields per spec 05" is the force-parry block's own sequence: the constructor's defaults,
  kind 0x40 and +0x25E/+0x25F = 0x0101; nothing else is written.
- **Decision 4 as built.** The state checks of build 24 (`state_check`, its own scripted flag left out), then `already
  parried`, then `scripted`, at the tick (`combat::sole_check`); the apply point reads the enemy again (age, switch,
  class, runs here, HP, throw node, latch, a mark since the window, the claimer's copy, the damage module's class and
  slot 7). Refusal codes appended after build 24's (13 already parried, 14 not applied in time, 15 apply point check
  failed); the would path for a non-sole peer keeps build 24's checks, so a build 24 game never gets a new code. With no
  rising edge of bit 10 in the record at or before T, the window starts 300 ms before T. An unknown base play is not
  scripted.
- **Breaker.** "Two applies with no reaction" counts misses in a row (a reaction resets it); a reaction is a new play
  (not an overlay) within 10 frames. Only a parry mark that is not ours, inside our stagger play, trips it; bit-10 frames
  during that play are logged only. It resets at the session's end.
- **Late applies.** The apply point refuses an entry queued more than 500 ms before it runs; the tick answers `not
  applied in time` when no result came within 1.5 s (a load).
- **Lines.** The owner's per-apply line also names the pending reaction id read after slot 7 (action-flag +0x34). The
  claimer's own-hits line counts to the first animation start on its copy after the answer (or the answer itself).
- **Review fixes (2026-12-08).** Our own apply's slot-7 hit (the function `combat_watch` hooks) no longer feeds the
  overlay learner (a thread flag around the call, the parry shape, and no "after a hit" for a play within 250 ms of a
  parry mark): three applies had taught the stagger as an overlay and tripped the breaker. The suppression also needs
  the side channel heard within 3 s (`combat::sole_link_live`), so a silent or lost link goes vanilla at once. A claim
  more than 1 s old at arrival (shared clock) is refused `not applied in time`. The queue lock is blocking; a full
  queue is logged as such. The per-enemy maps empty at each load and make room from non-candidates. Hit records for the
  learner wait one per enemy and never fill the inbox's last 16 slots. Details in PORT item 147.
- **Left for live play:** whether 3 s of silence ever flips the suppression during a healthy session (the edge lines);
  whether a claim is ever refused for age (its line names the age); a session with no shared clock skips the age check
  (two own clocks cannot be compared).

## Build 25 merge

- Build 25 merge (2026-12-08): final switch 197 `parry_claims`, stamp `[defaults 2026-12-08e]`, PORT item 147.
  Combination fixes: `caps::ALL` also carries spec 04's `INTRO_WALKER` (32); `combat::tests::a_build24_hello_keeps_vanilla`
  now checks that build 24's parse drops both 16 and 32; `combat_caps` offers both. parry_sole's receive and slot-9
  hooks go through `hook::place_jmp_back` / `place_retn` and its byte check through `patch::code_matches` (spec 07's
  source-scan test).
