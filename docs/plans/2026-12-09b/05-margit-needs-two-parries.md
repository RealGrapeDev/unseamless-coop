# 05 - A claimed parry requests the reaction the vanilla way (Margit's two parries)

Date: 2026-12-09 (plan). Labels and clock as in 01.

Source: report "Margit staggered (riposte) after one parry instead of the usual two".

## Goal

A parry claimed by the guest affects the enemy exactly as the host's own parry would: Margit needs his usual number of
parries before the riposte stagger.

## What is true today

- LIVE: only the guest parried, 8 times (G 05:00:43 - 05:02:12). Each gave one host apply ("parry bytes set, kind
  0x40"), one "pending reaction 5, stagger play 2008500 after 32 ms", then crit_coop "thrown" 2011010 and the riposte.
  The first parry of the fight (claim 1, H 05:00:38.66) already staggered fully. Not counted twice (refuted).
- LIVE: 211 `force_parry_sole` was idle (no "force parry left" lines); 213 unrelated (stance 80 -> 80).
- STATIC (PORT 161 research 1(b)): 0x140445FA0 has two callers; the vanilla parry block requests the reaction twice:
  slot 9's success path with the parry bytes (+0x25E/+0x25F) clear, then slot 7's tail with the bytes 0x0101.
  `parry_sole`'s apply skips slot 9, so only the bytes-set request runs; 0x140446160 branches on +0x25F/+0x260.
- INFERRED (low-medium): that single request yields reaction 5 (the full stagger) at once. Other possibility: the count
  lives in Margit's behaviour (HKS/SpEffect) that this path bypasses. No vanilla control exists (no host parry of Margit
  in any log; 2008500 appears only in build 26).

## Decisions

1. A (preferred): in the apply, before writing the bytes, call 0x140445FA0(enemy damage module, struct) as slot 9's
   success path does (without slot 9's angle/position tests, which fail against the late copy); then 0x0101, slot 7,
   the latch. The vanilla order.
2. B (fallback): the guest's game ran the full vanilla block on its own copy; the claim carries that copy's pending
   reaction id and the owner requests that reaction.
3. Neither safe: build 26 behaviour (one verdict, the parrier unhurt), logged.

## Research before code (PORT item 174)

1. 0x140446160's +0x25F/+0x260 branch and the damage module's slot +0x50 (0x14044C310): a per-character parry count,
   and which pending reaction each path writes.
2. What 0x140445FA0 needs that slot 9 set before it (+0x1C0 direction, attacker), checked against the force-parry
   block's constructor defaults. Byte-check its prologue like the other calls.
3. Live control from the probes: the guest's copy shows vanilla's choice. If its first parry is also 5/2008500, the
   two-parry rule is in behaviour -> B, or the SpEffect the reaction's TAE applies.
Stop rule: (1)-(2) cannot show a safe call -> B; B's id not in the claim -> decision 3, probes ship, 228 reserved.

## Changes

- `crates/unseamless-coop/src/parry_sole.rs`: the request before the bytes; B's reaction request.
- `crates/unseamless-coop/src/claim_watch.rs`: the claim carries the parrier copy's pending reaction (B; the claim
  message gains a field, versioned).
- `crates/unseamless-core/src/` (pure, the parry claim module): `apply_steps(kind) -> [Step]`.
- `solo_rules.rs`: switch 228.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `parry_two_requests` | 228 | on | behaviour | build 26: one reaction request after the bytes |

Stamp `[defaults 2026-12-09m]`.

## Log lines

- Both games, vanilla parry block: `combat: parry reaction trace enemy {h}: pending after slot9 {r1}, after slot7 {r2},
  next anim {a} in {ms} ms, parry #{n} on this enemy this fight`.
- Host apply: `parry claim N reaction requests: {before bytes r1 | none}, after slot7 {r2}`.

## Failure paths

- The early request crashes or does nothing: the prologue check refuses the call -> decision 3, logged once.

## Tests

`apply_steps`: switch on -> a request before the bytes, then bytes, slot 7; off -> build 26's list.

## Proof from normal play

The next Margit (or any parryable boss) fight with guest parries: the trace lines on both games; the first parry shows
a lighter reaction than 5 if the rule is the request count.

## Still unknown

- Whether the two-parry rule is in the request path or in behaviour (the trace answers).

## Implementation notes

Built 2026-12-09 (build 27), NOT run in game. PORT item 174. Live switch 228 `parry_two_requests`, default on, stamp
`[defaults 2026-12-09m]`, end pin `parry_two_requests_ends_the_table` (the old pin renamed
`title_leave_sits_after_spectate_swap_highlight`).

- Research 1 (static, read-only, listings in the session scratchpad): `0x140445FA0` picks the id (HP 0 with the
  ChrIns +0x1C4 bit 0x20 test -> 9, +0x263 -> 7, HP 0 -> 2, kind 0x40 -> the damage module's slot +0x50, ...) and hands
  it to `0x140446160` with the direction it builds from struct +0x1C0 and the victim's position. `0x140446160` writes
  the action-flag pending reaction +0x34 and +0x1C (the byte `0x140691550` returns from struct +0x24 when +0x25F and
  +0x260 are both clear, from 0 when either is set), +0x20/+0x24..+0x27, +0x30 bits, +0x38. That is the only use of
  +0x25F/+0x260 there; no counter is read or written. Slot +0x50 of the enemy module (`0x14044C310`) returns 5, or
  0x3F3/0x3F4/0x3F5 when action-flag byte +0x1D0 is 6/7/8. So both vanilla requests compute the same id and the second
  (slot 7's tail) overwrites the first before any per-frame consume: design A's extra request changes nothing. No
  per-character parry count exists in the request path.
- Research 2: not needed (A dropped); recorded: `0x140445FA0` reads struct +0x1C0, +0x263, +0x34, +0x24, +0x258..+0x25A,
  +0x267; the force-parry block's constructor defaults are enough for the game itself.
- Design B as built: the parrier's game reads its copy's pending reaction at the parry block's slot-7 entry
  (combat_watch's hit hook: after slot 9's request) and sends it in a `claim2` word (claim1 + the reaction) only while
  every other game offers the new hello bit `caps::PARRY_REACTION` (64; build 26's `ALL` 63 drops it, so a build 26
  peer always gets `claim1`). The owner's apply, after its slot 7, writes the claimed id into the action-flag pending
  reaction when both its own and the claimed id are parried ids (5, 0x3F3-0x3F5) and differ (`combat::reaction_pick`,
  `combat::apply_steps`). The likely gap it covers: the claim arrives after the parry window, when the owner's
  +0x1D0 may no longer hold the value the copy had at the parry.
- Trace (both games, switch on): `combat: parry reaction trace enemy {h}: pending after slot9 {r1}, after slot7 {r2
  (read N ms later) | none left (consumed)}, parry state {s}, next anim {a} in {ms} ms, parry #{n} on this enemy this
  fight` (r2 is read at the first tick after the hit, so a consume before it reads 99999; its own budget). Owner:
  `combat: parry claim N reaction requests: before bytes none (one request, research R1), after slot7 {own} (parry
  state {s}); claimed {c | none (a claim1 word)} -> {used the claimed c | kept its own}`.
- Deviation: the spec's "after slot9 / after slot7" on the owner's apply has no slot-9 value (A not built);
  `apply_steps(switch, claimed)` replaces `apply_steps(kind)`.
- Stop rule: not reached (B's id is in the claim). If the trace shows the copy's first parry also at 5 / 2008500, the
  two-parry rule is behaviour data (HKS / SpEffect), not the exe's request path.
- Tests: `combat::tests::a_claim_with_a_reaction_is_claim2_and_claim1_is_unchanged`,
  `the_claimed_reaction_is_used_only_over_a_parried_request`, `a_parry_trace_ends_at_the_next_animation`,
  `the_own_mask_offers_only_what_its_switches_and_hooks_allow` and `a_build24_hello_keeps_vanilla` (updated);
  `claim_watch::tests::a_claim_carries_the_copys_reaction_only_when_every_game_reads_it`;
  `solo_rules::live_default_tests::parry_two_requests_ends_the_table`.
