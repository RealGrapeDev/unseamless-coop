# Seamless test 2: the test 1 fixes (2026-12-03)

Build 15: the fixes from docs/TEST-1-FIX-PLAN.md. Every fix is switched on, on both PCs. You don't need to change
anything.

- **This PC (host):** `run\unseamless_launcher.exe`
- **The second PC (guest):** start Unseamless Co-op's launcher as usual. It updates itself at that start.

Use the same characters as test 1, or new ones. Tick what you see, or write a word if something is off. I read both
games' logs afterwards.

## Items

1. [ ] **Own pickups:** the guest picks up an item. The host does **not** get it, and the item still lies on the
   **host's** ground. The host picks it up and gets it normally.
2. [ ] The other way round: the host picks something up first. It still lies on the **guest's** ground, and the guest
   can pick it up. (This one we haven't seen yet. Tell me if it vanished for the guest.)
3. [ ] **No item messages:** a boss reward or an NPC gift reaches the other player with only the game's normal item
   popup. No "you got yours" or "you got a copy" line.

## Death

4. [ ] **Death animation, then spectating:** one player dies while the other lives. The death animation plays,
   **no "YOU DIED"**, and about 4 s later the camera follows the living player.
5. [ ] **Spectator HUD:** while spectating, the HP, FP and stamina bars at the top left show the **watched** player's
   numbers. Watch them change when that player is hit, casts or rolls.
6. [ ] **Rest brings you back:** the living player rests at a grace. The dead player now gets "YOU DIED" and respawns
   near them.
7. [ ] **Boss defeated:** one player dies in a boss fight, and the other kills the boss. The dead player gets "YOU
   DIED" and respawns.
8. [ ] **Everyone down:** both players die. Both get "YOU DIED" and go back to the grace.
9. [ ] **Grafted Scion** (new characters only): the guest dies first, then the host loses the scripted fight. The
   guest comes along to the Stranded Graveyard **without** "YOU DIED", and is not stuck spectating.
10. [ ] **No crash** when the host rests while the guest is dead (the test 1 crash).

## After a death or rest

11. [ ] After any death or rest in the host's world, the guest quits to the title and loads alone. It lands on solid
    ground in its own world (test 1: it fell into the void at the Chapel).

## Afterwards

Close both games through their launcher windows, so the logs are sent.
