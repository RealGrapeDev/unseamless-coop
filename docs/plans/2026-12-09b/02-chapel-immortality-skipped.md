# 02 - The Chapel: the host's immortality, not 4290, is what holds HP at 1

Date: 2026-12-09 (plan). Labels and clock as in 01.

Source: report "the scion fight still ended when the host died first; the guest was still alive" (build 26 spec 06,
switch 214 `scripted_loss_host_dies`).

## Goal

As planned in 2026-12-09/06: in a session the host who drops first dies like the guest (held death, spectating) while
the partner fights on; the story move waits for a win or a wipe. Alone: vanilla.

## What is true today

- LIVE: the veto fired (H 04:44:09.64 "floor effect 4290 vetoed for the host"), yet HP went 455 -> 357 -> 289 -> 208 -> 1
  (the last hit logged -207, exactly 208 - 1: clamped). H 14.71 respawn point 18002020; H 15.72 4790, 9021, 10010030's
  2002[12], 0x68 sent, no "held" line (the host was alive at HP 1). The guest (HP 522, never hit) followed.
- LIVE: the R1 param line: 4290 has state info 69, HP change 0, no HP condition. It has no HP role.
- STATIC (event dump at the Chapel load, EMEDF local copy): event 10010031 runs only in its own world (host), waits for
  flag 10012805 (fog passed, H 04:44:05.61), then 2004[12](10000, 1) = SetCharacterImmortality on the player, and turns
  it off (2004[12](10000, 0)) when the player leaves area 10012031 or boss 10010800 dies. 10010030 fires on OR group 2
  (player HP == 1) or group 3 (player dead).
- So the floor is immortality; the guest's 10010031 ends at the own-world check (the guest was never immortal).

## Decisions

1. Skip the instruction: `draw_watch`'s hook on the bank 2004 handler (0x140569740, live "hooked at") gets a matcher:
   bank 2004, index 12, event 10010031 (`door_watch::event_of`), args (10000, 1), lobby Host, and
   `wipe::scripted_loss_veto(view)` true (switch on, Chapel 0xa010000, 10010800 not beaten, another player alive, host
   alive, not spent). Then `boss_rules::take_loss_veto()` and return the handler's "done" value without the original.
   The off instruction (10000, 0) always runs.
2. The 4290 veto is removed: its apply is vanilla again; the R1 param line stays.
3. `speffect_vetoed`/`floor_vetoed` mean "immortality skipped in this load"; LossView, note_death_start, the 2002[12]
   hold (now via group 3, player dead) and the loop guard are unchanged. A guest win releases the scene; a guest death
   is a wipe -> the graveyard (vanilla's outcome).
4. The partner dies while the host is alive: put immortality back through the setter case 12 calls (R b). Fallback: no
   put-back; the host dies later, group 3 fires, the graveyard (where vanilla ends).
5. The guest's side: no change.

## Research before code (PORT item 171)

a. The 2004 handler's return convention: the value that means "done" and advances the event (as boss_intro answers bank
   2002), and that the hook at 0x140569740 can return without calling the original (as boss_intro's place_retn). If not,
   re-place it as boss_intro's kind.
b. The setter case 12 calls and the character field it writes (for decision 4 and a read-only "host immortality on/off"
   line in 0xa010000).
c. 2004[12]'s args layout (uint entity, byte enabled), read by `instruction_args`.
d. Optional: any other Chapel event applying 2004[12] to 10000 (the door_watch dump at the Chapel load); if so, the
   matcher includes it.
Stop rule: (a) fails -> run the original, then call the setter with 0 in the same hook (vanilla's own off path); that
fails too -> 214 off by default (build 25), stamp bump, lines only.

## Changes

- `crates/unseamless-coop/src/draw_watch.rs`: the 2004[12] matcher and the skip.
- `crates/unseamless-coop/src/solo_rules.rs`: the 4290 veto removed; 214's LIVE_NAMES text updated (same index, name,
  off meaning).
- `crates/unseamless-coop/src/boss_rules.rs`: the veto flag renamed in meaning; decision 4's put-back.
- `crates/unseamless-core/src/wipe.rs` (pure): `chapel_immortality_skip(event, idx, args, lobby, view) -> bool`.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `scripted_loss_host_dies` | 214 (kept) | on | behaviour | build 25: the host's immortality ends the fight for both |

No new index and no stamp (the default does not change).

## Log lines

- `scripted_loss: immortality 2004[12] on the host skipped (event 10010031, entity 10000; partner alive in the fight,
  boss not beaten)` (once per load).
- `scripted_loss: 2004[12] event {id} entity {e} {on|off} -> {ran|skipped}` for each 2004[12] in 0xa010000, either game
  (first 10 per load).
- `scripted_loss: host immortality {on|off}` on change (if R b finds the field).
- `scripted_loss: 10010030 fired by {hp==1|dead}`, next to the held/released lines.

## Failure paths

- The skip leaves the event stuck before its wait: the off instruction never runs, which is harmless (nothing on); the
  line shows it; the loop guard still spends the veto at the next load.

## Tests

`wipe::tests`: `the_host_dies_while_the_partner_fights` (drives the 2004[12] skip), new
`only_the_chapel_immortality_on_the_host_is_skipped` (event 10010031, idx 12, args (10000, 1) skipped; (10000, 0), other
events and the guest run), `alone_the_loss_is_vanilla`, `a_wipe_releases_the_hold`.

## Proof from normal play

The next new character's Chapel fight with the host dropping first: "skipped", "fired by dead", "held", spectating, then
a win or a wipe.

## Still unknown

- Whether the skip leaves 10010031 consistent in every later step (R a).

## Implementation notes

Built 2026-12-09, NOT run in game (PORT item 171). Switch 214 kept (same index, name and default; no stamp).

- R a: the 2004 handler answers 1 for a run instruction; draw_watch's hook answers 1 without the original for the
  skipped 2004[12](10000, 1) of event 10010031 (host, veto due). The off instruction runs.
- R b: the setter's single-character path sets bit 7 of byte +0x19A of the data module (`[[ChrIns+0x190]+0]`). The
  put-back writes that bit on this game's player (guard 0x1405F5F08); the setter itself needs the event's resolved
  target, so it is not called. Without the guard: no put-back (the game's loss at the host's death).
- R c: entity u32 at +0, enabled byte at +4. R d: left to the per-load 2004[12] line in 0xa010000.
- The 4290 veto is removed (its apply runs; R1's param line stays).
- Lines: the skip line, `2004[12] event .. entity .. on|off -> ran|skipped` (10 a load), `host immortality on|off`,
  `10010030 fired by hp==1|dead`.
- Tests: `wipe::tests::only_the_chapel_immortality_on_the_host_is_skipped`, `the_host_dies_while_the_partner_fights`
  (drives the skip), `alone_the_loss_is_vanilla`, `a_wipe_releases_the_hold`.
