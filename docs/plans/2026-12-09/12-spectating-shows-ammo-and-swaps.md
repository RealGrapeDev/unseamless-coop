# 12 - Spectating shows the watched player's ammo and its item swaps

Date: 2026-12-09 (plan). Labels and clock as in 01.

Source: report "spectating: watched items change instantly with no swap highlight; the host's own arrows stay in the
ammo slots".

## Goal

The spectator's HUD shows the watched player's equipment as the game would: its arrows/bolts, and the game's own swap
effect when a slot changes.

## What is true today

- LIVE: host spectating the guest H 01:16:24.6-01:16:50: quick item alternating every ~0.25 s (35.2-37.1), left weapon at
  42.5, right at 44.4; spectate_hud lists the guest's ammo slots at -1.
- STATIC: `spectate_items` feeds the slot formatter `0x140775E40` our descriptors for four slots only (right, left,
  spell, quick item); the formatter keeps no state; ammo is not in the items message (kind 28). Where the highlight
  starts is not yet known.

## Decisions

1. Ammo: the watched player's game sends its 4 ammo slots (id, count) in version 2 of the items message (on change only).
   The spectator shows them in the HUD's ammo element through the game's own builder, or hides the element when the
   watched player has none.
2. Highlight: when a watched slot changes, set or trigger once the per-slot state the HUD step uses for its change
   animation, after the step on the same thread.
3. Mixed builds: a version 1 sender -> ammo element hidden while spectating.

## Research before code (PORT item 169)

1. R4: the HUD step's ammo element, its builder/descriptor and show byte. Fallback: hide it while spectating (its show
   byte after the step, as the "next" icons).
2. R5: the field the HUD step compares to start a slot's change animation and the call that starts it. Fallback: call
   that start function with the game's own arguments. Stop rule: neither -> 226 reserved (no animation, as now; ammo
   still fixed).

## Changes

- `crates/unseamless-coop/src/spectate_items.rs`: ammo send (v2), ammo show/hide, highlight trigger.
- `crates/unseamless-core/src/spectate.rs` (pure): items message v2 encode/decode, `slot_changed(old, new)`.
- `crates/unseamless-coop/src/solo_rules.rs`: `SpectateAmmo` (225), `SpectateSwapHighlight` (226), stamp
  `[defaults 2026-12-09k]`; `live_default_tests` pins the end at 226 (227 entries).

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `spectate_ammo` | 225 | on | behaviour | the spectator's own ammo shows (build 25) |
| `spectate_swap_highlight` | 226 | on | behaviour | watched items swap instantly (build 25) |

## Log lines

- `spectate_items: ammo of the watched player shown (arrows a/b, bolts c/d)` or `hidden (none)`; an ammo line on the
  watched game's send.
- `spectate_items: slot {n} change highlight started ({old} -> {new})`.

## Failure paths

- Highlight start refused: instant swaps as now, logged.

## Tests

`spectate::tests`: `items_v2_round_trips_ammo`, `a_v1_message_hides_ammo`, `only_a_changed_slot_highlights`.

## Proof from normal play

The next spectate: the ammo line and the watched player's arrows on the HUD; a highlight line per weapon or item swap.

## Still unknown

- The highlight's trigger (R5).

## Implementation notes

Built 2026-12-09, NOT run in game (PORT item 169). Switch 225 `spectate_ammo` built (on); 226 `spectate_swap_highlight`
reserved by the stop rule (on, "reserved: not built in build 26 (see PORT item 169)", one install line, gates nothing).
Stamp `[defaults 2026-12-09k]`; the end pin is `spectate_swap_highlight_ends_the_table` (227 entries).

- R4 (static): the HUD step builds two ammo descriptors with `0x14076FE70` (the equipped weapons' ammo), sets the
  element's shown byte +0x748 (1 found, else 0 and the slots are skipped) and formats the two slots (+0x750, stride
  0x148) through the same formatter `0x140775E40`, select byte 0, sixth argument the PlayerGameData it passes every slot.
- R5: no "changed" compare or animation start was found in the step or the formatter (the formatter keeps no state);
  the stop rule applies to decision 2. Probes ship instead (below).
- Decision 1, deviation: the message carries the two ammo slots the watched player's HUD shows (its own builder's pick
  for the equipped weapons) and the shown byte, not all four ammo slots. Core `spectate::ItemsMsg`: version 1 = 8
  integers, version 2 = 8 + `2` + shown + 2 pairs (14); no ammo read -> version 1. The watched game captures them from
  its own step; the spectator builds two more descriptors with the game's builder, hands them to the step's ammo calls,
  or formats the two slots after the step with the PlayerGameData the step passed (its own player shows no ammo), then
  sets the shown byte; hidden for none or a version 1 sender (`ammo_show`). Off: the step's own element. Mixed builds:
  a build 25 spectator cannot read a version 2 message (it logs "unreadable items"); both players are told of the
  build difference.
- Lines: `spectate_items: ammo sent to the watching player: shown (a x n, b x m) | hidden (...)` (on change, 60 a
  session with the formatted-after-step line); the spectator's items line ends `ammo of the watched player ...`;
  `spectate_items: watched slot {name} changed (a -> b) - no change highlight (spectate_swap_highlight is reserved,
  PORT item 169)` (40 a session); on the watched player's own game `spectate_items: own slot {name} changed (a -> b):
  bytes that moved in the next 1000 ms: +off xN, ...` (the slot's 0x150 bytes compared frame by frame for 1 s, 20 a
  session): the probe for the highlight's trigger.
- Tests: `spectate::tests::items_v2_round_trips_ammo`, `a_v1_message_hides_ammo`, `only_a_changed_slot_highlights`;
  `spectate_items::tests::the_ammo_slots_are_the_steps_loop`, `items_round_trip_as_text` (v2);
  `solo_rules::live_default_tests::spectate_swap_highlight_ends_the_table`.

