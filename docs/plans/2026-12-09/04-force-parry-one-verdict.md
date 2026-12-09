# 04 - The force-parry block also leaves a copy's parry to the parrier's game

Date: 2026-12-09 (plan). Labels and clock as in 01 (shared clock).

Source: report "the guest was damaged after a successful parry".

## Goal

One verdict per parry: the parrier's game decides every parry, force parry included; the enemy's owner applies the
claimed stagger (2026-12-08/05).

## What is true today

- LIVE: H 01:00:27.312-.328 "copy parry left to peer" x4 (enemy anim 1003001, copy parry age 216-233 ms); H 27.334
  "player (copy) parried enemy (runs here) ... the defender's force parry; sent nothing"; G 27.418 (shared) "own player
  by enemy (copy): table 1", own hp -107, no guest parry line or claim. The enemy staggered on both games and the guest
  took damage. Control 00:46:51: left to the peer, no force parry, one consistent verdict.
- STATIC: `parry_sole`'s [rsp] filter covers only `0x14044B53B`; `combat_watch` SITE_FORCE_PARRY only logs; the
  force-parry block (slot 9 return `0x14044B2E8`, slot 7 at `0x14044B32A`) was left vanilla by 2026-12-08/05 decision 5.

## Decisions

1. Extend the sole suppression to the force-parry call (return `0x14044B2E8`): when the defender is a sole copy
   (`sole_copies`, link live, `PARRY_SOLE` on, breaker not tripped), slot 9 returns false there; the claim decides.
2. This reverses 2026-12-08/05 decision 5 (owner decision 4 in the README).

## Research before code (PORT item 161)

1. R-c1: after slot 9 returns false at `0x14044B2E8`, does the block take the normal hit or the `0x14044B57B` return-0
   exit, and does the latch or `0x1404455F0` run before it? Confirm the copy's force_parry_mode comes from its TAE on
   the owner's game.
2. Fallback: a byte-guarded register hook on the block's force_parry_mode test that reads "not set" for a sole copy only.
Stop rule: neither is safe -> 211 reserved, the probe ships.

## Changes

- `crates/unseamless-coop/src/parry_sole.rs`: the [rsp] filter accepts `0x14044B2E8`; the line names "force parry".
- `crates/unseamless-coop/src/combat_watch.rs`: count force-parry blocks on sole copies in the verdict totals.
- `crates/unseamless-core/src/combat.rs` (pure): `sole_return_site(ret) -> Option<Site>`.
- `crates/unseamless-coop/src/solo_rules.rs`: `ForceParrySole` (211), stamp `[defaults 2026-12-09c]`;
  check-source: the return site.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `force_parry_sole` | 211 | on | behaviour | build 25: the force parry judged on the owner's game too |

## Log lines

- `combat: force parry left to {peer} (enemy, anim, copy parry age); claim {arrived N ms later | none in 1500 ms}` (the
  LEFT budget); force-parry count in the totals line.

## Failure paths

- No claim arrives: no stagger (the parrier's game judged no parry); the player sees what its own game decided.

## Tests

`combat::tests`: `the_force_parry_return_is_a_sole_site`, `a_non_sole_defender_keeps_vanilla`.

## Proof from normal play

Any parry of a force-parry attack: "force parry left to", then a claim and "applied ... stagger", no own hit on the
parrier.

## Still unknown

- Whether force-parry attacks exist whose stagger the claim path cannot rebuild (R-c1).

## Implementation notes

Built 2026-12-09 (NOT run in game; PORT item 161), decision 1 as written (switch 211 `force_parry_sole`, on, stamp
`[defaults 2026-12-09c]`).

- R-c1 (static): a "no parry" at `0x14044B2E8` runs the destructor and goes down the hit test's normal path (the parry
  block's own slot 9, already a sole site, then the normal hit); the return-0 exit there is taken only with the game's
  debug byte. The counter call `0x1404455F0`, the parry bytes, slot 7 and the latch all come after a "parry": nothing
  runs before the hook's answer. The copy's force-parry bit is set on the owner's game (live: the build 25 force line
  for the guest's copy; its TAE as the source is INFERRED). The fallback was not needed.
- core combat.rs: `SoleSite`, `sole_return_site(ret_rva, &sites)` (the sites are passed in, the rvas stay in
  parry_sole.rs), `SoleGate.at_force_parry_block` / `force_switch_on`, `force_claim` (1500 ms wait, a claim up to
  500 ms early counts), `RecordCounts::force`.
- parry_sole.rs: the hook suppresses at both sites; force records wait for the claim (claim_watch notes each received
  sole claim) and then log `combat: force parry left to ...; claim arrived N ms later | claim none in 1500 ms`.
- Deviation: the force count goes into claim_watch's record summary (`; force parries left to a partner N (a claim
  followed M)`), not combat_watch (it has no totals line).
- Tests: `combat::tests::the_force_parry_return_is_a_sole_site`, `a_non_sole_defender_keeps_vanilla`,
  `a_left_force_parry_waits_for_its_claim`; `solo_rules::live_default_tests::force_parry_sole_ends_the_table` (new end
  pin).
