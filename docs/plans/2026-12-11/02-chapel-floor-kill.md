# 02. The host held at 1 HP with its floor off is put down (item 4)

## Facts

Builds 25-27 each removed one floor that kept the host alive at the Grafted Scion (4290 veto in 26, the 2004[12]
immortality skip in 27). In build 27 the skip happened (22:42:24.775) but the host's HP still stopped at 1 at
22:42:35.8, and 10010030's hp == 1 test sent both players to the Stranded Graveyard at 22:42:36.6.

## The change

`unseamless_core::wipe::floor_kill_due(switch, view, hp)`: true when the switch is on, the floor is off for this loss,
the host is alive with exactly 1 HP, another player is alive and the boss is not beaten. In boss_rules'
scripted-loss step the host's HP is then set to 0 (once a load) and the event is held, so the host dies a normal death
and the guest keeps fighting (spectating as built).

## Switch

238 `chapel_floor_kill`, on. Off = build 27.

## Unknown

Which game code holds the host at 1 HP. The line "scripted_loss: the host is held at 1 HP with its floor off" marks it.

## Revised after review (2026-12-12)

The review found the first version could miss or lock up:

- It needed HP to read exactly 1, and wrote HP 0 once per load. If the unknown floor held the host at another value,
  or put HP back after the write, the scene stayed held with the host alive: a soft lock.
- Now (`unseamless_core::wipe::floor_kill_due` / `floor_kill_step`): any living HP counts (the caller is 10010030's
  scene instruction, asked only after the event fired), HP 0 is written every frame for up to 2 s, and after that the
  game's own scene runs (build 27's outcome, both to the graveyard) instead of a hold that never ends. If the partner
  dies first, the floor kill is not due and the game's own loss runs.
- **Effect 4290 (switch 248 `chapel_4290_veto`).** Build 26 vetoed 4290 and kept the immortality 2004[12]; build 27
  skipped 2004[12] and let 4290 apply. The host was held at 1 HP both times, so the two were never both off. With
  this switch on, solo_rules' SpEffect hook vetoes the event script's 4290 again (build 26's byte-checked `ret`)
  under the same conditions as the immortality skip (`boss_rules::loss_veto_ok`). With both off, the floor kill
  should not be needed; it stays as the fallback.

Logging: the first write names the HP read and the immortality bit; later writes and a give-up have their own lines;
each 4290 veto names the entity. No read of the host's active SpEffect list exists in the mod, so the list is not
logged; whether 4290 is the second floor is still unconfirmed until the next Chapel play test.

## Second review (2026-12-12)

- **Which characters.** The 4290 veto now covers only the player entities: this game's player (10000) and the players'
  group (20000, the target build 25 logged for 4290 at the fight's start). 4290 on another character still applies.
- **The veto marks the load.** A 4290 veto marks this load as vetoed (`take_loss_veto`), so the floor kill and the
  loop guard follow it even when the 2004[12] skip did not happen.
- **No soft lock at a wipe.** HP 0 is not the game's death state. If a floor not known keeps the host standing at HP 0
  and the partner then dies, the released wipe would wait for a load that never comes. A released wipe now waits at
  most 20 s (`WIPE_WAIT_MAX_MS`) for its load, then the game's own scene runs (build 27: both to the graveyard).
- **Low.** The "still alive" lines are counted again for each attempt.
- **Not confirmed.** That 10010030 fires by hp==1 without 4290 after the put-back (partner down first).
