# 06 - The Chapel's scripted loss treats the host like the guest

Date: 2026-12-09 (plan). Labels and clock as in 01 (guest = host + 4.38 s).

Source: report "the host goes down first in the Chapel Grafted Scion fight: both players are taken to the Stranded
Graveyard".

## Goal

"If it happens to the host, it happens to the guest": in a session, the host who drops in the Chapel fight dies like the
guest does (held death, spectating) while another player is alive in the fight; the story move comes only at the fight's
end (a win or a wipe). Alone: vanilla.

## What is true today

- LIVE: H 00:43:58.86 SpEffect 4290 on 20000 (the guest: on 10002, not its player). H 00:44:25.27 host HP 1; H 25.286
  4790/9021, event 10010030 2002[12] (cutscene 10010000, map 18002020), 0x68 sent; the guest's own 10010030 fires at
  H 25.345 and waits for that 0x68 (read at H 25.38). Guest HP 455-522, alive. Both leave 0xa010000 for 0x12000000;
  no death line on either game. boss_intro: 10010030 "unknown - vanilla".
- The host's held death with spectating is live-proven (H 01:16:24).
- INFERRED: the guest's copy is triggered by the host's synced HP (medium).

## Decisions

1. Host: the `solo_rules` SpEffect-apply hook vetoes the event's apply of 4290 to the own player when another living
   player is in the fight (map 0xa010000, boss flag 10010800 off). The host takes a real 0 HP death and the existing held
   death.
2. Backup: the boss_intro bank-2002 hook holds 10010030's 2002[12] while the host is held and another player in the
   fight is alive; no 0x68 is sent, so the guest's copy waits too.
3. Ends: the guest wins (10010800) -> normal release, restart at +0xB60 18002020. The guest dies too -> wipe owed ->
   release; the load drops the waiting instruction. The guest follows by spec 2026-12-08/01's path.
4. Alone, or nobody else alive in the fight: vanilla.

## Research before code (PORT item 163)

1. R1: what holds HP at 1: SpEffectParam 4290's no-death/HP-floor field (one runtime line at its apply) or the damage
   path's clamp. Fallback: an event instruction or a second effect -> veto that instead (door_watch prints instructions).
2. R2: does 10010030 also fire at HP 0? Decision 2 covers either answer.
3. R3: story flags after a death restart to 18002020 without 10010030's scene (1020/9021/10010030); compare build 23
   test 8. Fallback: on a wipe let the held 2002[12] run so the vanilla scene sets the flags.
Stop rule: R1 finds no veto point -> decision 2 alone (the host stays at HP 1 but the move waits); both fail -> 214
reserved.

## Changes

- `crates/unseamless-coop/src/solo_rules.rs`: the 4290 veto in the SpEffect-apply hook; `ScriptedLossHostDies` (214),
  stamp `[defaults 2026-12-09e]`.
- `crates/unseamless-coop/src/boss_intro.rs`: hold of 10010030 2002[12] and its release reasons.
- `crates/unseamless-coop/src/boss_rules.rs`: `SCRIPTED_LOSS_STORY` / `note_death_start` for the host's real death.
- `crates/unseamless-core/src/wipe.rs` (pure): `scripted_loss_held(view) -> Hold`.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `scripted_loss_host_dies` | 214 | on | behaviour | build 25: the host's HP floor ends the fight for both |

## Log lines

- `scripted_loss: floor effect 4290 vetoed for the host (partner alive in the fight, boss not beaten)`.
- `scripted_loss: 10010030 2002[12] held (host held, partner alive)`; release `({won|wipe|load})`.
- One line with 4290's floor field; at the graveyard after a restart: flags 1020/9021/10010030, events 18000020/60430000.

## Failure paths

- A missing story flag after the restart: R3's fallback; logged so the next build fixes it.

## Tests

`wipe::tests`: `the_host_dies_while_the_partner_fights`, `alone_the_loss_is_vanilla`, `a_wipe_releases_the_hold`.

## Proof from normal play

The next new character's Chapel fight with the host dropping first: "vetoed", a held death, spectating, then a win or a
wipe and the graveyard with the flags line.

## Still unknown

- The exact trigger of the guest's copy of 10010030 (R2).

## Implementation notes

Built 2026-12-09 for build 26 (PORT item 163; NOT run in game). Switch 214 `scripted_loss_host_dies`, on, stamp
`[defaults 2026-12-09e]`.

- Decision 1: the event SpEffect hook (solo_rules) vetoes 4290 from the event-script caller (`0x1405698C2`) by
  returning to the apply's own `ret` (`0x1405E2EC7`, byte-checked) while boss_rules' tick says: host, Chapel, boss
  not beaten, another player alive, this host alive, not spent.
- Decisions 2-3: a vetoed host has no floor, so its death is held like any boss death (note_death_start, the
  scripted-loss "never held" skip and the partner-gone wait follow `floor_vetoed()`); boss_intro answers 0 to
  10010030's 2002[12] on the host while held with a partner alive; a win releases it, a wipe leaves it to the load.
- Decision 4: if nobody else is alive while the host still lives, 4290 is put back once (the loss is the game's).
- Loop guard: a load after a veto with the boss not beaten spends the veto for the session (the next Chapel fight is
  vanilla), with a line of the map, respawn point and flags 1020/9021/10010030/10010800 (R2/R3).
- R1 is not answered statically: a param line logs 4290's state info, HP change and condition fields once a session.
  If 4290 is not the floor, the veto changes nothing (build 25's behaviour).
- Tests: wipe `the_host_dies_while_the_partner_fights`, `alone_the_loss_is_vanilla`, `a_wipe_releases_the_hold`;
  boss_intro `only_the_chapel_loss_scene_is_held`; solo_rules `scripted_loss_host_dies_ends_the_table`.
