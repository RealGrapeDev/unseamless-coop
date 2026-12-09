# 08 - An opened crit hit no longer ends the enemy's throw early

Date: 2026-12-09 (plan). Labels and clock as in 01.

Source: the build 26 check of spec 2026-12-09/05 (not reported by the owner): 212 `crit_thrown_hits` and 213
`crit_stance_kept` worked; one side effect.

## Goal

The other player's hit on a riposted enemy takes HP (212) and no stance (213) and does not end the riposte: the enemy
gets up on the thrower's timing, never while the thrower is still in its riposte.

## What is true today

- LIVE: 7 Margit crits, all thrown by the guest. Only crit 5 had host hits: thrown H 05:01:20.29, two own-player hits at
  25.257 / 25.291 ("local apply; throw state 4"), boss HP -116, stance 80 -> 80 -> 80 ("2 opened hits took 0.0").
  Per-crit line "hit-test calls by non-thrower 2, ... invincibility test answered 2, slot-7 hits 2". The window closed
  right (a host hit at 05:02:15.3, 1 s after a get-up with bit 3 down, was not opened).
- LIVE (one sample): crit 5's get-up on the host came 5017 ms after the throw, every other host crit 5667-5684 ms
  (spread about 20 ms); its get-up line has flag 0x8 (bit 3 still up), every other 0x0. Margit attacked the host 1 s
  later (2003025) while the guest's own throw ran its normal 6217 ms. Both riposte hits had already landed.
- STATIC (this plan, read-only): the real apply 0x140449E10 (called only from 0x140444D1A, after the gate) has a branch
  on the damage struct: if the kind byte +0xD9 path does not start a throw and the int +0x70 is negative, a byte +0x24
  above 0 calls the victim's throw module (container +0x88) at 0x140481180; that resets the throw node's state (+0x68,
  the SDK's throw_state) to 0 through 0x140481AD0 unless the state is 1 or 2. Thrown states 4/6 are released. +0x24 and
  +0x70 are read nowhere else in the apply. The gate's +0x100 zeroing (213) edits the same struct the apply reads (live
  proof: "took 0.0").
- INFERRED (medium): an opened hit with +0x24 > 0 released Margit's throw on the host (node 4 -> 0), so the owner's
  get-up came 0.65 s early. A hit early in the riposte could release it before the thrower's riposte damage.

## Decisions

1. Switch 234 `crit_hit_no_release` (on): in the gate's open path, next to 213's +0x100 zeroing, set byte +0x24 to 0
   for an opened hit while the victim's throw state is 4 or 6. HP damage, +0x70 and everything else stay. Off = build 26.
2. Fallback (research 1 shows the release comes from elsewhere, or +0x24 is already 0 on the logged hits): an opened
   hit is let through only after the thrower copy's last riposte damage event of this throw (a combat hit by the thrower
   during the throw); before that it is refused and counted with the reason "riposte not landed".
3. The per-crit line no longer says "the filter is before it" when no non-thrower swung: "nobody else swung".

## Research before code (PORT item 177)

1. Confirm the branch order statically (the +0xD9 throw-start path, then +0x70 >= 0 to the knockback module +0xA8,
   else +0x24 > 0 to the throw module) and that the stack flag at the apply's call (0) does not skip it.
2. Whether +0x24 has another reader in the hit path after the gate (the hit test 0x14044AF50, 0x140444BDC) that HP
   damage depends on. If yes, keep it and use decision 2.
3. The throw module checks at 0x140444CE0/0x140444CFF (both true -> no apply at all): what they test, for the probe.
Stop rule: 1-2 fail -> decision 2 behind 234; decision 2 not buildable -> 234 reserved, probes ship.

## Changes

- `crates/unseamless-coop/src/features/crit_coop.rs`: the +0x24 write in the open path; the probe; the reworded line.
- `crates/unseamless-core/src/combat.rs` (pure): `release_byte_kept(switch, opened, throw_state) -> bool`;
  `riposte_landed(...)` for decision 2.
- `crates/unseamless-coop/src/solo_rules.rs`: `CritHitNoRelease` (234), the new end pin.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `crit_hit_no_release` | 234 | on | behaviour | build 26: an opened hit may release the throw |

Stamp `[defaults 2026-12-09p]`.

## Log lines

- `crit co-op: opened hit on cid {cid}: struct +0x24 {b} +0x70 {k} +0xD9 {d}; throw state {s} -> {s2} one frame later,
  animation {a} -> {a2}; release byte {kept 0 | left}` (first 40 a session).
- Per-crit line: `get-up after {ms} ms (thrower's game {ms2} ms if known)`; "nobody else swung" when n = 0.
- Decision 2 only: `crit co-op: opened hit refused on cid {cid}: riposte not landed ({t} ms into the throw)`.

## Failure paths

- Zeroing +0x24 also removes a flinch the hit should show: the enemy is thrown, so no flinch is expected; logged.
- The release comes from another path: the probe shows state 4 -> 0 with +0x24 already 0; decision 2 next.

## Tests

`combat::tests`: `an_opened_hit_keeps_the_throw` (state 4 and 6 -> byte 0), `the_thrower_and_closed_windows_are_vanilla`,
`switch_off_is_build_26`; `crit_coop::tests::the_per_crit_line_says_nobody_swung`;
`solo_rules::live_default_tests::crit_hit_no_release_sits_after_whistle_after_share`.

## Proof from normal play

Any crit with the other player hitting: the opened-hit line shows state 4 -> 4 and the get-up within about 20 ms of the
other crits.

## Still unknown

- Whether one sample's 0.65 s was the release (the probe's state line answers it).

## Implementation notes

Built 2026-12-09 (NOT run in game), PORT item 177. Switch 234 `crit_hit_no_release` (on, stamp `[defaults 2026-12-09p]`);
the end pin is `crit_hit_no_release_ends_the_table` (it takes this spec's name `..._sits_after_whistle_after_share` when
a later switch moves the pin).

- R1-R2 confirmed statically: +0x24 is written at `0x140444C3C` just before the gate and read once, in the real apply's
  release branch; decision 1 built (`combat::release_byte_kept`), decision 2 not needed and not built
  (`riposte_landed` not added).
- R3: the two pre-apply checks are the throw node's own state queries (`0x140482C60` == 1, `0x140482CB0`).
- The opened-hit line follows each opened hit over the next two frames of the tick's walk (throw state, TimeAct
  animation); the per-crit line says "get-up after {ms} ms" and "(nobody else swung)"; the thrower's game's get-up time
  is not known on this game and not printed.
