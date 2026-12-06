# Seamless Test 6: The Grafted Scion, the White Walls and the Doors (the 2026-12-05 Fixes)

The build with the fixes from docs/plans/2026-12-05/ (build 20). Everything is switched on, on both PCs. You don't
need to change anything.

- **This PC (host):** `run\unseamless_launcher.exe`
- **The second PC (guest):** start the unseamless-coop launcher as usual. It updates itself at that start.

One session of about 40 minutes, with **new characters** for both of you and no restart. Every step names its
player. Tick what you see, or write a word if something is off. I read both games' logs afterwards.

**Write the time** where a step asks for it: minutes and seconds if you can (a phone stopwatch helps). The two logs
are matched by time. A **screenshot** (Steam's F12) is welcome wherever something looks wrong; write its step.

NAME in a sentence stands for the other player's name. F9 is the host's "Open World" and the guest's "Join World",
F10 is "Close World" and "Leave World". If an item does nothing, write "item" at the step, press the key and go on.

What this build should show, in short:
- After the Grafted Scion the guest comes back **by itself**, next to the host in the Stranded Graveyard, about
  15-20 seconds after the host's cutscene ends. Nobody rests.
- **No white multiplayer walls**, on either screen, anywhere.
- The doors are **not fixed yet**: this build writes down what each game does at a door. So at each door the
  **guest goes first** and the host waits a few steps back.

## Before Playing

1. [ ] **Both, the same build:** the host starts its launcher after build 20 is published. The guest's launcher
   updates at its start.
2. [ ] **Both:** make a new character, with a name you have not used before. **Host:** do not open any Chapel door;
   stay where you start.
3. [ ] **Host:** a controller is plugged in (for the button pictures, steps 33-35).

## The Join in the Chapel

4. [ ] **Host:** shortly after loading in, the screen says "Your world is open. Waiting for your partner."
5. [ ] **Guest:** in your own Chapel, press F9. You read "You joined NAME's world." and stand next to the host.
6. [ ] **Both:** look at the Chapel's doorways for half a minute. No white wall on either screen. If one shows: write
   which doorway, the time and whose screen, and take a screenshot.
7. [ ] **Both:** every Chapel door is shut, on both games (the host has opened none).

## Door 1, the Guest First: the Chapel Exit

8. [ ] **Guest:** walk to the Chapel's exit door before the host. **Host:** stay about five steps behind the guest,
   not at the door. **Guest:** stand at the door for 5 seconds, write the time, then press the button. Write:
   - "Open" showed on the guest's screen: yes / no
   - the door opened on the guest's game: yes / no
   - **Host:** the door opened on your game: yes / no

   *If "Open" never shows:* step back three steps, come back and wait 5 seconds once more, press the button anyway,
   and write it down. Then the **host** opens the door so you can go on; write whether "Open" showed for the host.

## The Grafted Scion

9. [ ] **Both:** fight the Grafted Scion together. **Guest:** let it kill you first; write the time. You see no
   "YOU DIED" and you watch the host.
10. [ ] **Host:** fight on until the game's own scripted loss. After the cutscene you wake in the Stranded Graveyard.
    Write the time the cutscene ends (you can move again).
11. [ ] **Host:** from then on, for at least **90 seconds**: do not rest, do not touch a grace, do not travel. Stay
    near where you woke. **Guest:** press nothing. The guest's game shows a loading screen, and the guest appears
    next to the host by itself, **about 15-20 seconds after the host's cutscene ended**: no "YOU DIED", no message.
    **Both:** write the time the guest appeared.
    *If the guest is not back after 90 seconds:* write "not back", then the host rests at the Stranded Graveyard's
    grace (just past the first door) and the guest comes back as in test 5. Go on with step 12.
12. [ ] **Guest:** you are alive and can move. Your death at the Scion counted as a real death (a death debuff, your
    runes left in the Chapel): that is expected, nothing to write.
13. [ ] **Both, the moment the guest appears:** look at every doorway in view. No white wall on either screen. If one
    shows: which doorway, the time, whose screen, a screenshot, and stand at it for 5 seconds.

## The Stranded Graveyard: the Guest First at Every Door

**All through this part:** at each doorway where a white wall stood last time, walk through it **side by side**.
Write any wall you see (doorway, time, whose screen, screenshot) and anything that sends the guest home (a loading
screen nobody asked for, or "You are back in your own world.").

14. [ ] **Door 2, the first door of the Stranded Graveyard. Guest:** go first, as in step 8. **Host:** about five
    steps behind. Write the time, whether "Open" showed for the guest, and whether the door opened on both games.
15. [ ] **Host:** rest at the Stranded Graveyard's grace first (resting is allowed now). Then the **guest** walks up
    to it and can rest there too, and it is lit on the guest's map.
16. [ ] **Optional, host (it proves what the walls were):** stand with the guest at a doorway where a wall stood. Open
    `run\unseamless-coop\live-switches.txt`, change `no_multiplay_walls = on` to `off`, save, and look again within
    5 seconds: the wall should come back **on the host's screen only** (the guest's game keeps its own switch). Then
    set it back to `on` and save: the wall goes away. Write what you saw.
17. [ ] **Door 3, a lever or lift (the lift on the way up, or the first lever you meet). Guest:** go first. **Host:**
    wait below or a few steps back. Write the time, whether a prompt showed for the guest (for a lever), and whether
    the lift or lever moved on both games.
18. [ ] **Door 4, the door at the top of the Stranded Graveyard (out to Limgrave). Guest:** go first, as in step 8.
    **Host:** about five steps behind. Write the time, whether "Open" showed for the guest, and whether the door
    opened on both games.
19. [ ] **Both:** walk out into Limgrave side by side and on for about a minute, past The First Step grace. Write:
    - any white wall in the Stranded Graveyard or at its exit, on either screen (or "none")
    - the guest sent home at any moment (or "never")
20. [ ] **Guest:** touch The First Step grace before the host; it lights. Then the **host** walks up to it and can
    rest there too.

## A Door the Host Opens Alone

21. [ ] **Guest:** stay at The First Step grace. **Host:** go well out of the guest's sight (a few hundred metres)
    and use the first closed door, gate, lever or lift that neither of you has used. Write the time and tell the
    guest where it is. *If you find none within 5 minutes, write "none" and go on with step 23.*
22. [ ] **Guest:** at least a minute later, walk to that door. Write:
    - it was already open when you came near: yes / no
    - if it was shut: "Open" showed: yes / no; pressing it opened it: yes / no
    - **Host:** after the guest's press, the door is still open on your game: yes / no

## Still Open From Test 5 (Shorter)

23. [ ] **Guest:** use "Co-op: Leave World". You read "You left NAME's world." and then "You are back in your own
    world." **Host:** you read "NAME left your world. Your world stays open.", and nothing else changes.
24. [ ] **Guest:** half a minute later, use "Co-op: Join World" (the item, not F9). If it says "Still returning to
    your own world. Try again in a moment.", try again. You are in the host's world again.
    *If it says "Joining again needs a game restart.", or nothing happened after a minute:* write that down, restart
    your game and join with F9.
25. [ ] **Host:** use "Co-op: Close World". You read "Your world is closed." **Guest:** you read "NAME closed their
    world." and stand in your own world, alive.
26. [ ] **Guest:** press F9. You read "Looking for your partner's world..." and, about 20 seconds later, "No open
    world found ...". Your game keeps running.
27. [ ] **Host:** use "Co-op: Open World". You read "Your world is open. Waiting for your partner." **Guest:** press
    F9 and join.
    *If the host reads "Your world cannot be opened again in this game session. Restart the game.":* write that
    down. The host restarts its game (its world opens by itself), then the guest presses F9.
28. [ ] **Both, the wrong items:** the **host** uses "Co-op: Join World (your partner's item)": a sentence says it is
    your partner's item, nothing else happens. The **guest** uses "Co-op: Open World (the host's item)": "Only the
    host opens a world. Use Co-op: Join World." You stay in the host's world.
29. [ ] **Guest:** press F10 (you go home), then F9, then F10 again the moment "Found your partner. Joining their
    world..." shows. You end up in **your own** world. Then press F9 once more and join.
30. [ ] **Host:** fast-travel to a grace you both have lit (The First Step, or the Stranded Graveyard's if you are
    already at The First Step). The **guest** answers Yes to the follow question. Both arrive, and about 10 seconds
    later the other player moves smoothly again.
31. [ ] **Guest:** pick up a treasure still on the ground in the host's world and write the time. At least one
    minute later, **without leaving first**, choose Quit Game in the system menu, then close the game completely
    through its launcher window. **Host:** you read "NAME left your world. Your world stays open." or "NAME lost
    connection. Your world stays open." Write which one.
32. [ ] **Guest:** start the launcher again and load the **same** character. In your own world, the treasure you
    took in the host's world does not lie there any more (look if you are near it), and any other treasure on the
    ground can be picked up normally. Then press F9 and join the host again.

## Button Pictures (the Host Alone, While the Guest Does Steps 31-32)

33. [ ] **Host:** in the game's options, "Device for On-Screen Prompts" offers four choices: Game Pad, Keyboard and
    Mouse, DualShock 4, DualSense. Pick **DualSense** and close the menu. A prompt in the world, the bar at the
    bottom of a menu and the map show PlayStation pictures. Write any button that still shows its Xbox picture.
34. [ ] **Host:** open that page again: the row shows DualSense. Key Bindings shows PlayStation pictures.
    Controller Settings keeps its PC picture: that is expected (the game's PC menu has no PlayStation picture
    there), nothing to write.
35. [ ] **Host:** leave DualSense picked for step 39.

The unticked items of test 5 still count (the boss fog with the guest first, a chest or a fog wall with no boss by
the guest alone); tick them here in a word if they came up.

## How to Finish

36. [ ] **Guest:** while still in the host's world, close your game with Alt+F4. **Host:** you read "NAME lost
    connection. Your world stays open." or "NAME left your world. Your world stays open." Write which one. You stay
    in your world.
37. [ ] **Host:** press F10 (you read "Your world is closed."), then quit through the menu.
38. [ ] **Both:** close the games through their launcher windows, so the logs are sent. The host's window says the
    game closed normally, not "CRASHED".
39. [ ] **Host, at your next start (any day):** the button pictures are still the PlayStation ones (the bar at the
    bottom of any menu shows it). Set the row back afterwards if you prefer another choice.
