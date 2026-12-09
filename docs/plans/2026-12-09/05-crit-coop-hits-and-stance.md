# 05 - Crit co-op: the other player's hits land during the riposte, without a stagger loop

Date: 2026-12-09 (plan). Labels and clock as in 01 (guest = shared + 4.40 s).

Source: reports "the other player still cannot hit during the riposte animation" and "crit co-op makes enemies stagger
too often". Merged: both edit the gate in `features/crit_coop.rs`.

## Goal

While an enemy is being riposted ("while they are actively in the animation of being riposted", owner), the other
player's hits land on it; outside that the game is vanilla. Opened hits never feed a stagger, crit, stagger loop.

## What is true today

- LIVE: the gate at `0x140444C61` works (30 opened, 7 refused, 0 owner mismatches). But during the thrown phase the
  non-thrower's swings never reach slot 7: host 00:51:03.357 thrown -> no own-player slot-7 hit until 06.922 -> 06.940
  get-up plus a hit at throw state 4; the same at 00:51:15.9/18.5, 40.9/44.7, 53.8/57.7, 01:01:04.4/07.2,
  01:01:13.4/18.3, 00:44:12.35/13.24. Every opened hit came on the last frame or in the 3 s tail.
- LIVE: the gate opened hits from the thrower's own copy (H 01:06:27.42, 01:06:39.34); "not a player" at 01:07:00.94;
  the enemy changed owner mid-crit at 00:51:04-06.
- LIVE: boss cid 2130 broke stance 6 times in 70 s (01:06:25-01:07:33), each after opened hits in the tail.
- STATIC: PORT 147 R1 lists the hit test `0x14044AF50`'s return-0 exits (parrier flag, may-hit, bit 10, range).

## Decisions

1. Thrown hits: a register-only hook on the hit test's exit that refuses thrown targets lets the hit through only in
   the gate_verdict case: session on, `crit_every_enemy` on, a PlayerIns attacker that is not the thrower, an enemy not
   friendly, throw node 4 or 6. The existing gate at `0x140444C61` opens it.
2. Thrower check for copies: when `counter_party` does not match, use show_players `copy_views` or the `claim_watch`
   thrower, so the thrower's own follow-ups stay vanilla.
3. Window: the thrown phase plus while the get-up's bit 3 stays up, instead of a fixed 3 s tail.
4. Stance: an opened hit's stance-damage field in its damage struct is zeroed (HP damage kept), only on the game whose
   apply runs.

## Research before code (PORT item 162)

1. R-a1: each return-0 exit of `0x14044AF50` before its slot-7 sites and what it reads; does a thrown target reach the
   hit test at all? Not reached -> fallback B: clear the per-character filter flag in a register on the reading path
   (or, memory, only while thrown in a session, restored at the get-up). No usable gate -> fallback C: run the game's own
   hit test for an overlapping non-thrower swing. Stop rule: C unsafe -> 212 reserved, the per-crit probe ships.
2. R-b1: where the apply past `0x140444C70` subtracts super armor durability and which struct field it reads. No single
   field -> fallback: save durability at the first opened hit, write it back in PostPhysics after each (owner's game,
   still in the crit or window); copies follow via 0x0F/0x57.
3. R-b2 (live lines): durability at thrown, get-up, window end, per opened hit (vanilla's refill timing).

## Changes

- `crates/unseamless-coop/src/features/crit_coop.rs`: the exit hook, the window, the stance zeroing, the copy thrower
  check, the per-crit line.
- `crates/unseamless-coop/src/combat_watch.rs`, `claim_watch.rs`: thrower lookups; totals.
- `crates/unseamless-core/src/combat.rs` (pure): `thrown_hit_allowed(view) -> bool`, `crit_window_open(node, bit3)`.
- `crates/unseamless-coop/src/solo_rules.rs`: `CritThrownHits` (212), `CritStanceKept` (213), stamp `[defaults 2026-12-09d]`.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `crit_thrown_hits` | 212 | on | behaviour | build 25: hits only from the last thrown frame and the 3 s tail |
| `crit_stance_kept` | 213 | on | behaviour | opened hits take stance (build 25) |

## Log lines

- Per crit (capped, atomics through the ring): `crit co-op: enemy cid {cid} thrown {ms} ms: hit-test calls by
  non-thrower {n}, exits by {test} {m}, slot-7 hits {k}` (n = 0: the filter is before the hit test).
- `crit co-op: enemy cid {cid} stance {thrown} -> {get-up} -> {window end}; {n} opened hits took {d}`.
- `thrower check: attacker handle {match|copy view match|no match}`; zeroed-stance count in the 60 s totals.

## Failure paths

- Fallbacks fail: build 25 behaviour plus the probes; nothing worse.

## Tests

`combat::tests`: `a_non_thrower_hits_a_thrown_enemy`, `the_thrower_copy_stays_vanilla`, `the_window_closes_with_bit_3`.

## Proof from normal play

The next crits with both players swinging: slot-7 hits k > 0 during thrown, "took 0" stance, and no stance break within
a few seconds of each get-up.

## Still unknown

- Vanilla's stance refill at a crit's end (R-b2); the cause of the mid-crit owner change.

## Implementation notes

Built 2026-12-09 for build 26 (PORT item 162; NOT run in game). Switches 212 `crit_thrown_hits` and 213
`crit_stance_kept`, on, stamp `[defaults 2026-12-09d]`.

- R-a1 (static): the crit flag (bit 3) is not read on the hit path; the only thrown-relevant filter is the may-hit's
  victim slot +0x1D8 (invincibility/dodge/jump words). Decision 1 is built as a jmp hook on that call
  (`0x140444A80`, normal-hit call only, return `0x14044B3A0` checked by check-source) answering "not invincible" when
  `thrown_hit_allowed`. Whether thrown targets reach the hit test at all is left to the probe: the per-crit line's
  `hit-test calls by non-thrower 0` means the filter is at collision; fallbacks B/C are not built (open).
- Decision 2: the copy view is this game's own throwing players (throw node 3/5, kept while the window of an enemy
  thrown with them stays open), not show_players' copy_views (deviation: an address list the hook can read).
- Decision 3: the tail table holds the open windows (`crit_window_open`, at most 8 s after the get-up); off: build 25.
- R-b1 (static): one field, damage struct +0x100 (x +0x244), feeds super armor and toughness: decision 4 zeroes it in
  the gate's open path; no fallback. R-b2: the per-crit stance line (throw -> get-up -> window end).
- Tests: combat `a_non_thrower_hits_a_thrown_enemy`, `the_thrower_copy_stays_vanilla`, `the_window_closes_with_bit_3`;
  crit_coop `the_thrown_hooks_sit_where_charted`, `the_copy_view_tells_the_thrower`,
  `the_window_list_holds_the_open_crits`, `the_per_crit_lines_name_the_exits_and_the_stance`; solo_rules
  `crit_switches_sit_after_force_parry_sole`.
