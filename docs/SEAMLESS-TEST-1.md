# Seamless test 1: two new characters (2026-12-03)

Build: the "single-player feel" build (docs/SEAMLESS-PLAN.md, docs/PORT-2.7.2.0.md item 75).
Every fix is switched on, on both PCs. You don't need to change anything.

**Two PCs (build 14):**
- **This PC (host):** `run\unseamless_launcher.exe`
- **The second PC (guest):** start Unseamless Co-op's launcher as usual. It updates itself to build 14 at that start
  (nothing to send or copy).

**One PC (the rig) instead:** `run\unseamless_launcher.exe` for the host, `run-p2\Start P2.cmd` for the guest.

Make a **new character** in each game, then play together as usual. Tick what you see, or write a word if
something is off. Each test has a line with what to check. You don't need to read logs: I read both games' logs afterwards.

## While playing together

1. [ ] **Flasks:** the guest's flask charges stay the full amount after joining, and again after the guest dies
   (no cut to half).
2. [ ] **Death of the guest:** after the guest's first death, the next cutscene still plays on the guest's screen.
3. [ ] **The Stranded Graveyard door** (after the lift, into Limgrave): the guest sees "Open", and no fog wall
   stays behind once it is open.
4. [ ] **Distance:** the guest runs far away from the host (much further than usual). No "too far" warning, no
   countdown, no send-home.
5. [ ] **Runes:** a kill gives the same runes as it would alone (try one weak enemy alone first, then together).
   Boss runes too.
6. [ ] **Spells and items:** nothing says "can't use this now" in co-op, for either player.
7. [ ] **Spirit ashes** (if you get the bell from Renna): both players can summon and dismiss their spirit at a
   monument, each spirit follows its own player, and **both** players see both spirits. Also tell me if a spirit
   stays visible on the other game after its owner died, travelled or called it back (a "ghost").
8. [ ] **Pass time (guest):** the guest rests at a grace and picks "Pass time". The sky changes on **both** games.
9. [ ] **Messages:** no "room closed", "bad connection" or "disconnected" messages while you stay together.
10. [ ] **Guest's map:** the guest's world map shows the places the guest found. A Stake of Marika works for the
    guest after a death.

## Going home (guest presses F10)

New: **instant leave.** If the guest stands somewhere its own world can reach (near a grace it has lit), alive and
not riding or in a boss fight, it should be home in about a second, **with no loading screen**, also after deaths
and grace trips in the session. Otherwise you get the normal load.

11. [ ] The guest arrives home **alive**, with the **same HP and flask charges** it had when it left.
12. [ ] Anything the guest picked up or was given in the host's world (items, a key item, an NPC gift such as
    Melina's whistle) is still in its inventory at home.
13. [ ] Alone, the NPC who gave the guest a gift does **not** offer it again.
14. [ ] **Instant leave:** no loading screen; the guest looks normal (not a phantom); its own enemies, NPCs and
    graces are there. Then rest at a grace, travel once, and quit and reload: position, HP, flasks, items and
    pickups are all right.

## Host's pickups (after the session)

15. [ ] The host picks up something during the session, then quits to the title and loads alone. The item is in
    the inventory **and** gone from the ground.
16. [ ] An elevator that was down when the guest got home: note which one. It may be the game's normal reset.

## Afterwards

Close both games. I'll read the logs from `run\` and `run-p2\` and check that your normal saves were not touched.
