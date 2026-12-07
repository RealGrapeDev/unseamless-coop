# 05 - The guest's slow stamina: no death debuff from a scripted loss, and a fair Emaciation

Date: 2026-12-06. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: as in 01. Clock: the guest reads about 13.1 s ahead (strongest pair: the guest's death at G 00:34:58.17,
G:43790, read on the host as "alive false" at H 00:34:45.09, H:41419).

Source: the stamina judge (two investigators, one judge; the judge read the regen code read-only with peek.cjs) and
the sweep's points 2 and 8.

Owner: "The guest experiences stamina regeneration significantly more slowly compared to normal."

## Goal

- A death in a scripted-loss fight (the Grafted Scion at the Chapel of Anticipation) never counts as a death for the
  death debuffs, on either game: the host and the guest are treated the same.
- Emaciation (tier 1) cuts stamina regen by 10 %, like every other tier cuts its own stat, and never by more than
  about half at any intensity.
- The next run measures each game's actual stamina regen and lists every active effect that changes it, so a second
  cause would show.

## What is true today

The cause (high confidence)
- `features/death_debuffs.rs` counts every debounced HP <= 0 edge (`player_is_dead`, `on_frame`, about line 131-175)
  and has no scripted-loss check.
- In the Chapel (block m10_01_00_00) the world owner is held at 1 HP (vanilla's scripted loss): host H:5853 `hp
  1/455`. The guest really reaches 0 HP: G:5940 `hp 0/522`. So only the guest got death #1 and Emaciation, at G
  00:10:45 (G:5843-5844).
- It was re-applied after every load (G:6941, G:13197) until the guest rested at a grace at G 00:14:44 (G:14941):
  about 4 minutes, through the Stranded Graveyard (30 s snapshots: stamina 40/97 and 46/97) while the host had full
  regen. That is the difference the owner noticed.
- After Margit both died and both got it (guest G:43793-43794, re-applied G:44868, G:48490, never cured before the
  guest quit; host H:41328-41329, cured H:46010): symmetric.

The size (static, judge)
- `unseamless-core/src/death_debuffs.rs` `rates()`: `STAMINA_RECOVER_DELTA = -30.0` with the note "units:
  rig-confirm"; `STAMINA_DELTA_FLOOR = -300.0`. Every other tier is a 10 % penalty.
- The regen rate in 2.7.2.0: `0x1406579B0` calls `0x1404F7EB0` on `[chr+0x178]` (it walks the SpEffect entries, next
  at +0x30, skips entries whose flag word +0x60 has any of 0x800C0003, and sums each row's i32 at +0xB8 as a float;
  +0xB8 is stamina_recover_change_speed in the pinned SDK), then adds the float at `0x143B3AC20`, which reads 45.0.
  The sum is then scaled by the animation's regen percent and the equip-load modifier (constants 100.0, 0.8, 0.7,
  1.0 read at `0x1432A3C58`, `0x1429CCBC8`, `0x1432A3BEC`, `0x1432A3BF8`).
- So -30 leaves 15/s: one third of normal. From intensity 1.5 (the 6th death without resting) regen is 0, and the
  -300 floor even allows a negative rate.

Not a vanilla multiplayer rule (static): the regen sum has no character-type branch, and SpEffect 4271 is patched to
its remove branch on both games (guest line 216). Only death_debuffs writes SpEffectParam rows or applies a SpEffect
to the main player; solo_feel, scaling and crit_coop write no stamina field; spectate_hud overwrites the HUD's
stamina copy only while spectating.

The evidence gap (live)
- solo_rules' event-SpEffect log has one global cap of 600 lines (`SPEFFECT_LOGS`, `solo_rules.rs` about line 431)
  with no cap line. The guest hit it at G 00:30:21.33 (287 of its 600 were SpEffect 11826 on entity 1043370340, about
  once a second; 106 were 4211 on entity 20000); the host at H 00:16:59 (H:18356). So nothing after those times,
  Margit included, is logged, and "4211 on the guest only for 108 s" is cut short by the cap, not proven.

## Decisions

From the judge's design, kept (owner decisions 1 and 2: death debuffs stay on by default, ERSC ships them; Emaciation
10 %)
1. **A: a scripted loss's death does not count**, on both games. One source for the maps: `boss_rules`'
   `SCRIPTED_LOSS_BLOCKS`. An unreadable block counts as a death (today's behaviour).
2. **B: Emaciation = -10 % of the base 45/s**, floored so regen never drops below about half at any intensity, and
   the row's other stamina fields are neutralised before our overlay.
3. **Probes** replace the silent 600-line cap with a per-effect throttle and measure the regen rate.

Added by this plan
4. **A and B have their own switches** (`debuff_skip_scripted_loss`, `emaciation_tenth`), so each can be rolled
   back alone. With `emaciation_tenth` off, the next tier write uses -30 / -300 again (build 21).

## Changes

### `crates/unseamless-core/src/death_debuffs.rs`

- `pub const BASE_STAMINA_RECOVERY: f32 = 45.0;` with its doc: stamina points per second the game adds to the sum of
  the active effects' stamina_recover_change_speed (SpEffectParam +0xB8, summed in `0x1404F7EB0`; the 45.0 at
  `0x143B3AC20`).
- `rates()` gains `fair_stamina: bool`:
  - on: `STAMINA_RECOVER_DELTA = -0.10 * BASE_STAMINA_RECOVERY` (-4.5; the binding rounds it to -5, a 10 % cut);
    `STAMINA_DELTA_FLOOR = -22.0` (the binding's `.round()` cannot push it to -23). Regen never below 23/s, at any
    intensity, NaN or infinity (NaN or infinite intensity takes the floor).
  - off: -30 / -300 (build 21).
- `pub fn counts_as_death(own_block: Option<u32>, scripted: &[u32]) -> bool`: false only when the block is known and
  in `scripted`; None -> true.

### `crates/unseamless-coop/src/boss_rules.rs`

- `scripted_loss_here()` (about line 1076) and `SCRIPTED_LOSS_BLOCKS` (about line 1072) become `pub(crate)`; add
  `pub(crate) fn own_block() -> Option<u32>` if the module does not already expose the block it uses there.

### `crates/unseamless-coop/src/features/death_debuffs.rs`

- `on_frame`, on the debounced death edge: when `live_debuff_skip_scripted_loss()` and
  `!counts_as_death(boss_rules::own_block(), &boss_rules::SCRIPTED_LOSS_BLOCKS)`, skip `on_death()`: no tier, no
  toast; log the line below.
- `write_tier_row` (about line 513): after `neutralize_side_effects(row)` and before the overlay, with
  `emaciation_tenth` on: `change_stamina_rate = 0.0` (review fix: the paramdef default; the field is "% of max stamina
  taken per activation", so 1.0 would be a 1 % loss each time), `change_stamina_point = 0`, `consume_stamina_rate = 1.0`, and
  `guard_stamina_cut_rate` / `guard_stamina_mult` copied live from the clean row 6860 (as the icon is today). Pass
  `fair_stamina = live_emaciation_tenth()` to `rates()`.
- Toast text for tier 1 (ER voice, no numbers): "Afflicted by Emaciation" stays; the hover/log text says "(slower
  stamina until you rest at a grace)".

### `crates/unseamless-coop/src/solo_rules.rs`

- The event-SpEffect log (about line 415-431): the global 600 cap goes; per (effect id, entity) the first apply is
  logged, then one count line per id every 60 s (`SpEffect {id} on entity {e}: {n} more applies in 60 s`), at most
  1,000 lines a session with a cap line. Each first line gains the row's stamina_recover_change_speed,
  change_stamina_rate and change_stamina_point, read through SoloParamRepository behind the params-ready guard.
  Under `stamina_watch`. (This is also the sweep's point 8.)
- Append `DebuffSkipScriptedLoss` (127), `EmaciationTenth` (128), `StaminaWatch` (129); `LIVE_NAMES`:
  - `("debuff_skip_scripted_loss", "a death in a scripted-loss fight (the Grafted Scion) gives no death debuff, on either game (features/death_debuffs.rs)")`
  - `("emaciation_tenth", "Emaciation slows stamina regen by a tenth (never below about half), not to a third; the debuff row's other stamina fields are cleared (death_debuffs.rs)")`
  - `("stamina_watch", "log only: every effect that changes stamina regen with its row values, the measured regen rate, the event-SpEffect log by effect instead of a 600-line cap (solo_rules.rs, diag.rs)")`
- `LIVE_ON`: three `true`. Stamp `[defaults 2026-12-06d]`.

### `crates/unseamless-coop/src/diag.rs` (under `stamina_watch`)

- A "stamina" section at each load end and in every 30 s diag block: the local player's active SpEffect ids whose row
  has a non-zero stamina field, with the values and their sum, and the local chr type. Reads through the existing
  peek helpers; stop on a bad pointer.
- `stamina_trace` (WorldChrMan PostPhysics task): when the current stamina rises for 1 s with no drop, log the rate in
  points per second, at most every 10 s, with the SpEffect sum. Expected: 45 x the load modifier with no debuff,
  about 40-41 with the new Emaciation; anything lower with no debuff names a second cause.

### `docs/SEAMLESS-TEST-8.md` (when written)

- SEAMLESS-TEST-7 step 10 is reworded: no debuff after the Scion.

### `docs/PORT-2.7.2.0.md`

- Item 111: the regen formula (addresses, constants, the SpEffect field), the scripted-loss rule, the new constants.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `debuff_skip_scripted_loss` | 127 | on | behaviour | the Scion death counts on the guest, as in build 21 |
| `emaciation_tenth` | 128 | on | behaviour | the next tier write uses -30 / floor -300 and leaves the other stamina fields as they are |
| `stamina_watch` | 129 | on | probe | no stamina section, no regen trace; the event-SpEffect log goes back to its 600-line cap |
| `debuff_messages` (review) | 130 | on | behaviour | the death debuff messages are overlay toasts only (build 21; the overlay is off on both PCs) |

Stamp: `[defaults 2026-12-06d]`.

## Log lines

- `death debuffs: a scripted loss's death (map {map:#x}) - not counted (the world owner is held at 1 HP there)`
- `diag: stamina — effects {id: recover {r}, rate {c}, point {p}; ...} sum {s}; chr type {t}` (load end, every 30 s)
- `stamina: regen {r:.1}/s for 1 s (effects sum {s}; {no debuff | Emaciation x{i}})` (at most every 10 s)
- `solo_rules: SpEffect {id} applied to entity {e} by an event script (row stamina: recover {r}, rate {c}, point {p})` (first per pair) and the 60 s count lines; `solo_rules: event SpEffect log reached 1000 lines; later applies are not logged`

## Failure paths (what the player sees)

- The block cannot be read at the death: the death counts (today's behaviour), one line says why.
- A real death in the Chapel that is not the scripted loss (none known in the vanilla game) would not count either:
  accepted; the map list has one entry.
- The SoloParamRepository is not ready: the row fields read `?`; the debuff itself is unchanged.
- An older build on the other PC: each game decides its own debuff; nothing is sent.

## Tests

`unseamless_core::death_debuffs::tests`
- `emaciation_is_a_tenth_of_base_regen` (rounded -5 with `fair_stamina`).
- `emaciation_never_halves_regen` (intensity 1, 1.5, 3, infinity, NaN: the delta is >= -22).
- `emaciation_off_is_build_21` (-30, floor -300).
- `a_scripted_loss_death_does_not_count` (0x0A010000 -> false, another map -> true, None -> true).
- Update `intensity_deepens_then_floors_every_field_including_infinity` and `each_tier_changes_exactly_its_own_fields`
  for the new stamina numbers.

`solo_rules` tests
- `speffect_log_throttles_by_effect` (pure helper: first apply -> line; repeats within 60 s -> counted; after 60 s ->
  one count line).
- `live_default_tests`: the three switches at 127-129, on; stamp `[defaults 2026-12-06d]`.

## One-run proof

SEAMLESS-TEST-8:
1. The Scion's scripted loss: the guest logs `a scripted loss's death (map 0xa010000) - not counted`; no
   `death #1` line, no toast.
2. After that, both games' `stamina: regen` lines read about 45 x their load modifier.
3. One plain death of each player: Emaciation applied, the regen line reads about 40-41/s; cured at a grace.
4. The SpEffect lines continue past 00:17 / 00:30 (no silent cap), with their stamina fields.

Disproven by: a regen line clearly below 40/s with no debuff active (then a second cause; the stamina section names
the effect).

## PORT item

- Item 111 (above).

## Not doing / still unknown

Not doing
- No change to the guest really dying at the Scion (HP 0, runes dropped, death hold): a separate scripted-loss item.
  A stays as a guard even if a later fix holds the guest at 1 HP.
- No change to the cure-at-grace rule (a debuff kept through F10 into the guest's own world is consistent with it).

Still unknown
- When the friend noticed. If it was during the Margit fight itself (G 00:32:41-00:34:58, no debuff on the guest),
  there is a second cause. Candidates: SpEffect 4211 applied to entity 20000 every second from G 00:28:33 (row
  unread, log capped) or a data-driven vanilla effect on a phantom. The probes answer it.
- The leftover values of row 7210's other stamina fields (the field-diff probe never ran in a logged session); the
  write above sets them anyway.
- Seamless's own Emaciation size (ERSC's tier names are public, its numbers are not).
- (Review) Whether row 7210-7250's `motionInterval` (or another leftover timer field) makes a row act repeatedly; with
  every stamina field neutral it changes no stamina either way, and the stamina section would name a row that did.

## Implementation notes

Built 2026-12-06 in the parallel copy `re-output/par22/stamina` (on top of specs 01-02), NOT run in game. PORT item 111.
Static facts re-checked read-only: `0x1404F7EB0` walks the list at `this+8`, tests the entry's +0x60 word against
0x800C0003, reads the row pointer at +0, its i32 at +0xB8, and follows +0x30; the float at `0x143B3AC20` reads 45.0.
The guest's block at the build 21 death was 0xa010000 (G:5775, G:5965), so the skip would have fired there.

Deviations (the code's facts win; the intent is kept):
- Switch positions and stamp: built as if this spec's switches were the only new ones after `revive_players` (124, 125,
  126 here; 127-129 in the plan's table once 03 and 04 are merged in front), stamp `[defaults 2026-12-06b]` in this copy
  (the merge assigns the final letter, `d` in the plan). The switch test is
  `the_stamina_switches_sit_after_revive_players` (adjacency to `revive_players`, the table's end, the stamp); the
  `revive_players` test keeps its adjacency pins and gives the end/stamp pins to it.
- NaN intensity: stays neutral (delta 0), not the floor. The existing `zero_negative_and_nan_intensity_are_neutral`
  pins NaN -> neutral for every tier, and neutral is within "never below about half"; infinity takes the -22 floor.
- The probes live in a new module `crates/unseamless-coop/src/stamina_watch.rs` (feature `stamina-watch` in the
  WorldChrMan PostPhysics phase, registered right after the death debuffs in `app.rs`), not in `diag.rs`; `diag.rs`
  only adds the "stamina" section to its report (every periodic block, the debug panel and the boot/panic dumps)
  under `stamina_watch`. This keeps `solo_rules.rs` (edited by most specs) to a small hook change. The pure throttle
  test `speffect_log_throttles_by_effect` is in `stamina_watch::tests` for the same reason.
- The load-end stamina line is written 2 s after `world_load` reports the load's end (the self-heal re-applies the
  debuff rows on that frame, so the line shows them); it is a log line in the spec's format plus the recovery modifier
  (ChrIns `stamina_recovery_modifier`), the stamina and the debuff state.
- Event SpEffect count lines are per (effect, entity) pair, not per effect id (the line names one entity, and the
  build 21 evidence is pair-shaped: 11826 on one entity, 4211 on entity 20000); a count line is written at the first
  repeat 60 s or more after the pair's last line and gives the real span (`... {n} more applies in {s} s`); applies that
  stop mid-minute leave no count line. The cap line is the project's standard `take_line` cap line: `solo_rules: event
  SpEffect log: line cap reached (1000 lines); nothing more of this kind is logged this session`. Known pairs are
  bounded at 1000 (no new pair after that; the lines are capped there anyway).
- The chr type in the stamina lines is the ChrIns chr type field (raw i32), not `door_watch::own_chr_type()` (which may
  ask the OS about memory, 6-17 ms each on the game thread); the regen sum mimics the game's skip mask; an entry the
  game leaves out is listed with `(skipped)`. The SpEffect list walk stops after 128 entries.
- The regen trace ends a window on a stall of 0.3 s (no rise) as well as on a drop, a full bar or a 0.5 s frame gap, so
  a guard or an animation that stops regen cannot pass as a slow rate.
- `boss_rules::scripted_loss_here()` stays private (not needed); `SCRIPTED_LOSS_BLOCKS` and `own_block()` are
  `pub(crate)`.
- The toasts still go through `crate::notify` (the overlay, off on both PCs) as in build 21; the skipped death has no
  toast. Moving the death debuff toasts to `coop_messages::show` was not in this spec.
- `docs/SEAMLESS-TEST-8.md` does not exist yet; its step (no debuff after the Scion) is in PORT item 111's "Next run".

Review fixes (2026-12-06, after the two reviews; NOT run in game):
- `change_stamina_rate` neutral is 0, not 1.0 (finding 1, real: `re-output/scratchpad-2026-12-05/spe_def.xml` gives the
  field no default, so 0, and describes it as the % of max stamina taken or given per activation; `consume_stamina_rate`
  and `guard_stamina_cut_rate` do default to 1). Code: `features/death_debuffs.rs` `stamina_fields()` (pure) writes
  change rate 0, change point 0, consume rate 1 and row 6860's guard fields; test
  `a_fair_row_takes_no_stamina_per_activation`.
- The stamina section's filter uses 0 as neutral for all three fields (finding 2, real): `stamina_watch::changes_stamina`
  is `recover != 0 || rate != 0.0 || point != 0`; `only_non_neutral_stamina_rows_change_stamina` and the regen-sum /
  `effects_text` fixtures now use 0, and a 1 %-per-activation row is listed.
- A pair that stops mid-minute gets its line (finding 3, real): `EffectCounts` keeps each pair's last apply, and
  `EffectCounts::stopped(now)` (called by `flush_effect_log` from `StaminaWatch`'s frame tick about once a second, behind
  `try_lock` and the line cap) writes `solo_rules: SpEffect {id} on entity {e}: {n} more applies in {s} s, then none for
  {q} s` once a pair has had no apply for 10 s (`EFFECT_STOP_AFTER`) and 60 s have passed since its last line (still one
  line per pair per minute). The 108 s example reads "48 more applies in 48 s, then none for 12 s" at 120 s; test
  `a_repeating_effect_that_stops_gets_its_last_count`.
- `emaciation_tenth` off is build 21 mid-session too (finding 4, real): each tier row's five stamina fields as the game
  loaded them are saved at our first write (`STAMINA_ORIGINALS`, `first_seen`) and written back with the switch off; a
  flip while tiers are on rewrites and re-applies the active rows at once (`restamp_on_flip`: remove-then-apply as on a
  death, once a player is there, no self-heal that frame), log `death debuffs: emaciation_tenth is now {on|off} - the
  active rows are written again`. Tests `emaciation_tenth_off_restores_the_rows_own_stamina_fields`,
  `a_switch_flip_rewrites_the_active_rows`.
- The implementer's open item "the toasts go through the overlay" is done: `tell()` keeps the overlay toast and also
  calls `coop_messages::show` under a new live switch `debuff_messages` (on; off = build 21's overlay toast only), at
  the end of the table after `stamina_watch` (128 entries here, index 127; 130 once 03 and 04 are merged in front).
  Test `debuff_messages_sits_after_stamina_watch` (adjacency, the table's end, the stamp); the stamina switches' test
  keeps its adjacency pins.
- Still open: `docs/SEAMLESS-TEST-8.md` does not exist; its step (no debuff after the Scion; one plain death shows
  "Afflicted by Emaciation" on the message line, a regen line about 40/s) stays in PORT item 111's "Next run" until the
  checklist is written. Every live claim waits for that run.

Gates (implementer, before the review fixes): `cargo test --offline --workspace` all pass (unseamless-coop 292, unseamless-core 557);
both clippy runs with `-D warnings` clean; `cargo build --offline --release` ok; `check-source.cjs` exit 0, empty
failures (no new hook or called address); Cargo.lock unchanged. Nothing was run in a game.
Gates after the review fixes (this copy, final code): `cargo test --offline --workspace` all pass (unseamless-coop 297,
unseamless-core 557, 1 ignored); both clippy runs with `-D warnings` clean; `cargo build --offline --release` ok;
`check-source.cjs` exit 0, empty failures (no new hook or called address); Cargo.lock unchanged. Nothing was run in a game.

### Merge into the repo (2026-12-06)

Merged with specs 03-13 in spec order (static: built and unit-tested, NOT run in game). Final live switch indices:
`debuff_skip_scripted_loss` 127, `emaciation_tenth` 128, `stamina_watch` 129, `debuff_messages` 130; stamp letter `d`
(the file carries only the batch's last stamp, `[defaults 2026-12-06m]`, 145 entries). PORT item 111. Switch test:
`the_stamina_switches_sit_after_smooth_partner_more` (renamed from `..._after_revive_players`; adjacency to spec 04's
`smooth_partner_more`) and `debuff_messages_sits_after_stamina_watch` (its end and stamp pins removed); the table's end
(145 entries) and the stamp `[defaults 2026-12-06m]` are pinned only by spec 06's
`melina_share_guest_first_sits_after_os_check_budget`. The batch README's table had three switches for this spec; with
`debuff_messages` every later index is one higher than the README's first table (the README now lists the final
indices). Merged without conflicts outside the switch table.


### Build 22 review fix (2026-12-06, static, NOT run in game)

- Found: the skip was decided by the map alone, so every death in m10_01_00_00 was free, also on the Chapel's revisit
  through the Four Belfries waygate (a real Grafted Scion, real falls), on both games. The "none known in the vanilla
  game" in Failure paths was wrong.
- Now a death in a scripted loss's map waits (`loss_pending`) and is decided by what follows it
  (`unseamless_core::death_debuffs::scripted_loss_outcome`, the moves table `boss_rules::SCRIPTED_LOSS_MOVES` =
  Chapel -> Stranded Graveyard m18_00_00_00, from build 21's logs: the dead guest's own block went that way 25 s after
  its death, still held). The story's move follows: not counted. Back alive there, any other map, another death
  first, or no move within `SCRIPTED_LOSS_DECIDE` (120 s, more than the hold's 60 s wait there): it counts then (the
  tier and the toast come at that moment, not at 0 HP). An unreadable block still counts at once. Same switch.
- Lines: `death debuffs: a death in a scripted loss's map {map:#x} - waits for the story's move (not counted if it
  follows)`, then `death debuffs: a scripted loss's death (map {map:#x}, the story moved this player to {to:#x}) - not
  counted` or `death debuffs: a death in a scripted loss's map {map:#x} with no story move after it (now {block:#x},
  {secs} s) - it counts`. The one-run proof's step 1 line now reads with `, the story moved this player to 0x12000000`.
- Test `a_chapel_death_counts_unless_the_storys_move_follows` (core). PORT item 111.
