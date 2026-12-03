# Seamless test 3: the test 2 fixes and "the guest follows the host" (2026-12-03)

Build 17: the fixes from docs/TEST-2-FIX-PLAN.md and docs/FOLLOW-HOST-PLAN.md, the spectator's items and the quit-crash fix. Everything is switched on, on both PCs. You don't need to change
anything.

- **This PC (host):** `run\unseamless_launcher.exe`
- **The second PC (guest):** start Unseamless Co-op's launcher as usual. It updates itself at that start.

New characters are best: the Chapel and the Grafted Scion test items 1, 5 and 9. Tick what you see, or write a word if
something is off. I read both games' logs afterwards.

## Doors

1. [ ] **The guest opens a door:** in the Chapel, the guest walks to a door the host hasn't opened yet. It shows
   "Open" and opens. The door is open on the host's game too.

## Death

2. [ ] **The living player is left alone:** the guest dies while the host lives. On the **host's** game nothing
   changes: no zero bars, no going invisible, no camera move.
3. [ ] **Spectator bars:** the dead player watches the living one. HP, FP **and** stamina bars show the watched
   player's numbers, and they move when that player is hit, casts or rolls.
4. [ ] **Rest brings you back:** the living player rests at a grace. The dead player gets "YOU DIED" and comes back
   **next to them**, not at its own last grace. Try it both ways: the guest dead, and the host dead.
5. [ ] **Grafted Scion** (new characters): the guest dies first, then the host loses the scripted fight. The guest
   comes along to the Stranded Graveyard, **next to the host**, without "YOU DIED" and without the main menu.
6. [ ] **Everyone down:** both players die. Both get "YOU DIED" and come back at the host's grace.

## The guest follows the host

7. [ ] **Fast travel still asks:** the host fast-travels from the map. The guest gets the follow question, as
   before, and can say no.
8. [ ] **Other warps take the guest along:** the host takes a waygate, a teleport trap chest, or Melina's first trip
   to the Roundtable Hold. The guest's game shows "Following ..." and loads there too, **without** a question.
9. [ ] **Grafted Scion, both alive** (new characters): the guest stays alive and the host loses the scripted fight.
   The guest ends up in the Stranded Graveyard **next to the host** (by the game itself or by a short load).
10. [ ] **Dead while the host travels:** the guest dies, then the host (alive) fast-travels or takes a waygate. The
    guest comes back **next to the host** once the host has arrived, **without** "YOU DIED".

## Items while spectating

11. [ ] While spectating, the four bottom-left slots (right weapon, left weapon, quick item, spell) show the
    **watched player's** items, and change when that player switches weapon, spell or quick item. The two small
    "next" icons are hidden. A switch shows almost at once. No icon should ever flash back to your own items while
    you spectate; tell me if one does.

## Boss phases

12. [ ] **Dead through a second phase:** one player dies in a boss fight with a phase cutscene (for example Rennala,
    or Radagon to the Elden Beast). The cutscene plays, and the dead player **keeps spectating** (no "YOU DIED", no
    coming back mid-fight) until the boss is defeated.

## Graces on the map

13. [ ] **The host's graces only:** best when the guest has found a grace the host has not. While the guest is in
    the host's world, its map shows the host's graces (and any it lights there), not the ones only it has found.
    Back home, its own map is complete again.

## Nothing blocked for the guest

15. [ ] **Guest items and spells:** in the host's world the guest:
    - activates a Great Rune (its effect shows, e.g. more HP for Godrick's);
    - kills a few enemies (drops appear for it);
    - casts its usual spells.
    If you have them, it also uses a lift medallion (Dectus or Rold) or the Pureblood Knight's Medal.
16. [ ] **World change, then Alt+F4** (when it comes up): after the host burns the Erdtree, or does another world
    change, with the guest there, the guest closes its game with Alt+F4 before going home. Then it loads its own
    world. The change must be there.

## NPC quests together

17. [ ] **An NPC step together:** with an NPC both players are at the same step (Boc, Rya, ...), the host talks the
    quest on. The NPC moves on in the guest's game too, and stands in one place only.
18. [ ] **A hand-in together** (when it comes up, e.g. Rya's Necklace): with the item on both, the host hands it in;
    the guest's copy goes. With the item on the host only, the hand-in option does not show and a notice names the
    guest.

## Quitting

19. [ ] **Clean quit:** both players quit through the menu at the end. The host's launcher window says the game
    closed normally, not "CRASHED".

## Afterwards

Close both games through their launcher windows, so the logs are sent.
