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
