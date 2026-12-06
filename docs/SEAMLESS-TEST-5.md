# Seamless test 5: open, close, join and leave without a restart (the 2026-12-04 fixes)

The build with the fixes from docs/plans/2026-12-04/ (build 19; build 18 froze the host while a new character loaded, fixed in 19). Everything is
switched on, on both PCs. You don't need to change anything.

- **This PC (host):** `run\unseamless_launcher.exe`
- **The second PC (guest):** start Unseamless Co-op's launcher as usual. It updates itself at that start.

One session of about 40 minutes, with **one** restart of both games in the middle. Every step names its player.
Tick what you see, or write a word if something is off. I read both games' logs afterwards.

NAME in a sentence stands for the other player's name. The co-op items have keys that do the same: F9 is the host's
"Open World" and the guest's "Join World", F10 is "Close World" and "Leave World". If an item does nothing, write
"item" at the step, press the key instead and go on.

## Before playing

1. [ ] **Both, the same build:** the host starts its launcher after the new build is published. The guest's
   launcher updates at its start.
2. [ ] **Only if the guest was already in its game when the new build was published** (skip it otherwise): before
   restarting, the guest presses F9. The **host's** screen says "Friend's mod is out of date. Friend must restart
   launcher.", twice. Then the guest closes its game and starts the launcher again.
3. [ ] **Guest:** after the update, the mod's folder holds a new file, `THIRD-PARTY-NOTICES.txt`.
4. [ ] **Both, characters:** load the ones you already have. New characters are needed only for the last part, from
   step 34. **Host:** stand at a grace with these near it: a few enemies, a door, lever or lift you have not used
   yet, and a treasure still on the ground. You also need a second grace to travel to, with another treasure near
   that one.
5. [ ] **Host:** a controller is plugged in (for the button pictures, step 28).
6. [ ] **Both:** your items hold two co-op items. Host: "Co-op: Close World" (your world opens by itself) and
   "Co-op: Join World (your partner's item)". Guest: "Co-op: Join World" and "Co-op: Open World (the host's item)".

## The first join

7. [ ] **Host:** shortly after loading in, the screen says "Your world is open. Waiting for your partner."
8. [ ] **Guest:** press F9. You read "Looking for your partner's world...", "Found your partner. Joining their
   world..." and "You joined NAME's world.", and you stand next to the host. Write which sentences you did not see.
9. [ ] **Both:** no "mod is out of date" message on either screen in the next minute.
10. [ ] **Both:** from about 10 seconds after the join, the other player moves smoothly, with no stutter every few
    seconds.

## Playing together

11. [ ] **Host:** open the door (or use the lever or lift). It is open on the guest's game too.
12. [ ] **Guest:** pick up one treasure from the ground. The host gets its copy, as before.
13. [ ] **Both:** fight a few enemies near the grace. Then the **host** rests, stands up, waits 10 seconds and rests
    once more. Both times the enemies are back on **both** games, the door stays open, and nothing differs between
    the two screens.
14. [ ] **Host:** fast-travel to the second grace. The **guest** answers Yes to the follow question. Both arrive,
    and about 10 seconds later the other player moves smoothly again.

## The guest leaves and comes back (same game start)

15. [ ] **Guest:** use "Co-op: Leave World". You read "You left NAME's world." and then "You are back in your own
    world.", and you stand in the same place in your own world. **Host:** you read "NAME left your world. Your
    world stays open.", and nothing else changes.
16. [ ] **Both:** wait one full minute; the host keeps playing. **Host:** your item still reads "Co-op: Close
    World", and no message says your world closed or opened again.
17. [ ] **Guest:** use "Co-op: Join World". It can take up to half a minute to start; if it says "Still returning
    to your own world. Try again in a moment.", try again. You are in the host's world again, and the host did
    nothing for it.
    *If it says "Joining again needs a game restart.", or nothing happened after a minute:* write that down. The
    guest restarts its game and joins with F9. Go on with step 18.

## The host closes and opens its world (same game start)

18. [ ] **Host:** use "Co-op: Close World". You read "Your world is closed." **Guest:** you read "NAME closed their
    world." and stand in your own world, alive.
19. [ ] **Guest:** press F9. You read "Looking for your partner's world..." and, about 20 seconds later, "No open
    world found ...". Your game keeps running normally. **Host:** your world stayed closed.
20. [ ] **Host:** use "Co-op: Open World". You read "Your world is open. Waiting for your partner."
    *If it says "Your world cannot be opened again in this game session. Restart the game.":* write that down. The
    host restarts its game (its world opens by itself). Go on with step 21.
21. [ ] **Guest:** press F9. You join the world the host just opened.

## The wrong item, and leaving during a join

22. [ ] **Host:** use "Co-op: Join World (your partner's item)". A sentence says it is your partner's item, and
    nothing else happens. **Guest:** use "Co-op: Open World (the host's item)". You read "Only the host opens a
    world. Use Co-op: Join World." and stay in the host's world.
23. [ ] **Guest:** press F10 (you go home), then F9, then F10 again the moment "Found your partner. Joining their
    world..." shows. You end up in **your own** world, not in the host's.
24. [ ] **Both:** these three sentences are said while no session is up: "Your world is closed." (host), "You are
    back in your own world." and "Looking for your partner's world..." (guest). Write the ones you never saw.

## The guest quits inside the host's world

25. [ ] **Guest:** join once more (item or F9) and pick up another treasure in the host's world. Note the time.
26. [ ] **Guest:** at least one minute after that pickup, and **without leaving first**, choose Quit Game in the
    system menu. Then close the game completely through its launcher window, as at the end of a session.
    **Host:** you read "NAME left your world. Your world stays open." or "NAME lost connection. Your world stays
    open." Write which one. You stay in your world.
27. [ ] **Guest:** start the launcher again and load the **same** character. In your own world: a treasure you took
    in the host's world does not lie there any more (look if you are near one), and any other treasure on the
    ground can be picked up normally, without "You already have this item". Then go back to the title screen and
    wait for step 34.

## Button pictures (the host alone, while the guest does step 27)

28. [ ] **Host:** in the game's options, find the row "Device for On-Screen Prompts". It offers four choices: Game
    Pad, Keyboard and Mouse, DualShock 4, DualSense.
    *If the game freezes or closes, or the row looks broken:* write down what you saw, restart the game, do not
    open that page again, and go on with step 34.
29. [ ] **Host:** pick DualSense and close the menu. A button prompt in the world, the bar at the bottom of a menu
    and the map show PlayStation pictures. Write down every button that still shows its Xbox picture, and any "...
    button pictures not found" message.
30. [ ] **Host:** pick DualShock 4, then Keyboard and Mouse, then Game Pad, then DualSense again. The pictures
    follow each pick, and when you open the page again the row shows what you picked last. Write whether pictures
    already on screen changed at once or only after the menu was opened again.
31. [ ] **Host:** open every screen under Controller Settings and Key Bindings once. Nothing is changed there yet;
    only look.
32. [ ] **Host:** press F10 (you read "Your world is closed."), choose Quit Game, and close the game completely
    through its launcher window. The window says the game closed normally, not "CRASHED".

## After the restart

33. [ ] **Host:** start the launcher again. The button pictures are still the PlayStation ones (the bar at the
    bottom of any menu shows it). Set the row back afterwards if you prefer another choice.
34. [ ] **Both:** make a new character, with a name you have not used before. **Host:** do not open any Chapel door
    yet.

## Still open from test 4 (new characters)

35. [ ] **A fresh world for the guest:** the guest presses F9 in its own Chapel. In the host's Chapel every door the
    host has not opened is shut, on both games.
36. [ ] **Chapel door:** the **guest** walks to a shut door. It shows "Open" and opens, and it is open on the host's
    game too.
37. [ ] **No white wall:** both lose to the Grafted Scion. In the Stranded Graveyard the **host** opens the first
    door; the guest is there too, not spectating. No white wall in the doorway, on either game. If one shows, stand
    at it for a few seconds.
38. [ ] **A grace the host lit:** the **host** rests at the Stranded Graveyard's grace first. Then the **guest**
    walks up to it and can rest there, and it is lit on the guest's map.
39. [ ] **Boss fog, the guest first** (the tutorial cave down the hole near that grace has one): the **guest** goes
    through the fog before the host. The fight starts; then the host goes through too and joins it. If you get a
    second try, do it the usual way once: the host first.
40. [ ] **Anything else by hand** (when it comes up): a lever, a lift, a chest, a fog wall with no boss behind. The
    **guest** can use it alone, and the host sees the result.
41. [ ] **The door at the top of the Stranded Graveyard:** the **guest** opens it first. Open on both.
42. [ ] **A grace nobody lit:** the **guest** touches it first and it lights. Then the **host** walks up to it and
    can rest there too.

The unticked items of test 3 still count; tick them here in a word if they came up.

## How to finish

43. [ ] **Guest:** while still in the host's world, close your game with Alt+F4. **Host:** you read "NAME lost
    connection. Your world stays open." or "NAME left your world. Your world stays open." Write which one. You stay
    in your world.
44. [ ] **Host:** press F10, then quit through the menu.
45. [ ] **Both:** close the games through their launcher windows, so the logs are sent. The host's window says the
    game closed normally, not "CRASHED".
