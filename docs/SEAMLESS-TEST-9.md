# Seamless Test 9: Leave and Join Again With No Restart, a Boss With the Guest, the Chapel Fall (the 2026-12-07b Fixes)

The build with the fixes from docs/plans/2026-12-07b/ (build 23). **Nobody edits any file**, neither the host nor the
guest: no switch file, no settings. Nobody switches anything on or off. Everything this test needs is already in the
build, on both PCs.

- **This PC (host):** `run\unseamless_launcher.exe`
- **The second PC (guest):** start the unseamless-coop launcher as usual. It updates itself at that start.

Four parts, in this order: leaving and joining again in every way test 8 got stuck (about 45 minutes), a boss with the
guest (about 25), the host's fall in the Chapel (about 20), then a short run through build 22's checks that test 8
never reached, Margit included (about 50). With the start (about 5) and the finish (about 3): **plan for about 2 hours
30 minutes.** Steps marked **(optional)** add about 10 minutes; skip them when time is short. If time runs out in part
4, skip steps 24-26 and ride straight to Margit. Every step names its player. Tick what you see, or write a word if
something is off. I read both games' logs afterwards.

**Write the time** where a step asks for it: minutes and seconds if you can (a phone stopwatch helps). The logs carry a
shared clock, but your times still say which moment you mean. A **screenshot** (Steam's F12) is welcome wherever
something looks wrong; write its step.

NAME in a sentence stands for the other player's name. F9 is the host's "Co-op: Open World" and the guest's "Co-op: Join
World", F10 is "Co-op: Close World" and "Co-op: Leave World". If an item does nothing, write "item" at the step, press
the key and go on.

**Logs:** every time a game closes in this test (the quits in part 1 too), its launcher sends that game's logs by
itself (it has no window). Nothing to do for it.

What this build should show, in short:
- **Leaving and joining again always works in the same game, with no restart:** after a long wait at home, a quit and
  relaunch of either side, F10 then F9 (guest and host), a lost connection, and new characters. Last time the guest was
  told to restart the game, and then both were told "Couldn't reach your friend" even after both restarted.
- **After a lost connection the guest comes back by itself:** "Reconnecting to your partner's world..." and then the
  join, with no key to press.
- **After a boss kill the guest stays in the session:** both get the reward, the guest can close the item screen, the
  host keeps seeing the guest, and the connection is not lost (last time, after the Scion win, all four went wrong).
- **The host's fall in the Chapel moves both of you on to the Stranded Graveyard** within a few seconds (last time the
  host stayed in the falling screen until it quit the game).

**A failed row:** any of these texts on either screen, at any step, means that step failed:
- "Joining again needs a game restart."
- "Your world cannot be opened again in this game session. Restart the game."
- "Couldn't reach your friend, no response. Try again."
- "Couldn't reach your partner's world. Press F9 to try again."
- "Joining is not available with this game version." or "Opening your world is not available with this game version."

*If a step fails:* write "failed", the time and the text word for word. Wait 30 seconds and press F9 once more (the guest;
the host only if its world is closed). If that fails too, the guest closes its game, starts the launcher again, loads
the same character and presses F9; only if that does not help either, the host does the same. Write what it took, then
go on with the next step. Any other text you did not expect: write it word for word.

**Not built yet, so expected as last time** (part 4 asks about them once more; the logs record what the fix needs):
- The guest does not see Melina standing or hear her voice (the scene itself plays).
- The guest sees no golden summon signs.
- After F10 the guest gets no grace prompt until a map travel.

**All through the session:**
- At every **fog wall, imp statue (a sealed statue) or lever** you meet, write who walked up first, whether the prompt
  showed for that player, and for the other one.
- If the guest's screen ever stays black (after a cutscene, a loading screen, anything): **go to steps 31-34** at once,
  then come back to where you were.

## Before Playing (about 5 minutes)

1. [ ] **Both, the same build:** the host starts its launcher after build 23 is published. The guest's launcher updates
   at its start.
2. [ ] **Both:** load the characters you made at the end of test 8 (they never got past the Chapel). This sheet calls
   them **the Chapel characters**. If yours is gone or has left the Chapel, make a new character now, with a name you
   have not used before. **Both, for all of part 1:** stay inside the chapel building where you woke. Do not go out of
   its door: the Grafted Scion waits outside, and part 3 needs this Chapel untouched.
3. [ ] **Host:** shortly after loading in, the screen says "Your world is open. Waiting for your partner." Write the
   time. (If it says "Your world is closed. Use Co-op: Open World or press F9.", press F9 and write that you did.)

## Part 1: Leaving and Joining Again, With No Restart (about 45 minutes)

Every step of this part must end with the guest in the host's world again, with no restart and none of the failed-row
texts. Press F9 only when a step says so. Write each time.

4. [ ] **Guest, a long wait at home first:** after your character stands in your own Chapel (step 2), press nothing
   for **3 minutes** by the clock ("Press F9 to join your partner's world." may show: leave it). Write the time your
   loading screen ended. Then press F9; write the time. You read "Looking for your partner's world...", "Found your
   partner. Joining their world..." and "You joined NAME's world.", and stand next to the host. **Host:** you read
   "NAME has joined your Unseamless session". Write: joined yes / no.
5. [ ] **Guest quits and comes back:** play side by side for a minute. **Guest:** quit to the desktop: system menu, Quit
   Game, then close the game at the title screen (Alt+F4 there is fine). Write the time. **Host:** you read "NAME left
   your world. Your world stays open." (if it said "NAME lost connection. Your world stays open." instead, write that).
   Stay where you are and press nothing. **Guest:** start the launcher again, load the same character, and press F9
   **within 30 seconds** of standing in your Chapel; write both times. Write: joined at once yes / no.
6. [ ] **Host quits and comes back:** **Host:** quit to the desktop the same way; write the time. **Guest:** you read
   "NAME closed their world." and, after a loading screen, "You are back in your own world." Press nothing while the
   host is away; write any other text that shows. **Host:** start your launcher again and load the same character. Write
   the time "Your world is open. Waiting for your partner." showed, and tell the guest. **Guest:** now press F9. Write:
   joined yes / no, and the time.
7. [ ] **Guest, F10 then F9:** **Guest:** press F10; write the time. You read "You left NAME's world." and "You are back
   in your own world." **Host:** you read "NAME left your world. Your world stays open." **Guest:** after the loading
   screen, wait 10 seconds and press F9. Write: joined yes / no, and the time. ("Still returning to your own world. Try
   again in a moment." is not a failure: press F9 again a few seconds later and write it.)
8. [ ] **Host, F10 then F9:** **Host:** press F10; you read "Your world is closed." **Guest:** you read "NAME closed
   their world." and you go back to your own world. **Host:** wait 10 seconds and press F9; write the time "Your world
   is open. Waiting for your partner." showed. **Guest:** press F9. Write: joined yes / no, and the time.
9. [ ] **The guest's network goes away for 30 seconds:** **Guest:** unplug your network cable (on Wi-Fi: switch Wi-Fi
   off) for **30 seconds** by the clock, then plug it back in (Wi-Fi on). Write both times. Then press nothing for up to
   5 minutes. Either of these is a pass; write which one happened and the times:
   - you never left: perhaps "The co-op link to NAME is unstable." and later "The co-op link is back."
   - "The connection to NAME's world was lost.", a loading screen back home ("You are back in your own world."), then
     "Reconnecting to your partner's world..." and, with **no key pressed**, "You joined NAME's world."
   **Host:** write what showed on your screen ("NAME lost connection. Your world stays open." is fine) and the time the
   guest stood next to you again. **Guest:** *if you are still at home 5 minutes after plugging back in:* write "not
   back", then press F9.
10. [ ] **The host's network goes away for 30 seconds:** **Host:** the same: cable out (or Wi-Fi off) for **30
    seconds**, then back in; write both times. Press nothing for 3 minutes. Your world should be open again by itself:
    "Your world's session ended. Opening it again..." and "Your world is open. Waiting for your partner." may show, or
    nothing at all if the guest never left. *If your world is not open 3 minutes after plugging back in:* write "not
    reopened", then press F9. **Guest:** press nothing. Either you stay in the host's world, or you are sent home and
    "Reconnecting to your partner's world..." brings you back by itself once the host's world is open again. Write which
    one and the times. *If you are still at home 5 minutes after the host plugged back in:* write "not back", then press
    F9.
11. [ ] **New characters (where test 8 ended):** **Guest:** while still in the host's world, quit to the title (system
    menu, Quit Game); write the time. **Host:** you read "NAME left your world. Your world stays open." (or "NAME lost
    connection. Your world stays open.": write which); then quit to the title too. Do not close the game. **Both:**
    make a new character, with a name you have not used before, and pick **two different classes**. This sheet calls
    them **the route characters**. **Host:** do not open any Chapel door; stay where you start. Shortly after loading
    in, "Your world is open. Waiting for your partner." Write the time.
    **Guest:** in your own Chapel, press F9. You read "You joined NAME's world." and stand next to the host (the first
    join of a new character into a new world). Write: joined yes / no, and the time.

## Part 2: A Boss With the Guest (about 25 minutes)

12. [ ] **Both, the Grafted Scion:** walk out of the chapel and fight it together. You do not need to win: the game's
    own scripted loss is the normal end. **Guest:** let it kill you first; write the time. **Host:** fight on until the
    scripted loss; you may skip its cutscenes (the guest's game follows your skip). Write the time the last cutscene
    ends (you can move again in the Stranded Graveyard). **Guest:** press nothing: you appear next to the host by
    yourself about 5 seconds after the host's cutscene ended; write the time. **Host:** you see the guest at once:
    yes / no. **Guest:** no "Afflicted by Emaciation" showed after the Scion: right / wrong. Sprint until the stamina bar
    is empty and let it refill: normal speed / slower.
    - *If you beat the Scion instead (it happens):* do steps 13-14 first, then go on with step 15.
13. [ ] **(only after a Scion win) Both:** write what the win gave you (an item screen, runes). **Guest:** close the
    item screen with the confirm button: it closed at once yes / no. **Host:** for **1 minute**, the guest walks around
    you; write: visible and moving all the time / invisible (its name still above it) / something else, and whether
    "NAME lost connection. Your world stays open." showed (expected: no). **Guest:** you are still in the host's world
    (no loading screen, no "You are back in your own world."): right / wrong.
14. [ ] **(only after a Scion win) Guest:** jump off the cliff first; write the time. You wake at the Stranded
    Graveyard, still in the host's world (no "You are back in your own world."): right / wrong. **Host:** your message
    line names the guest and says "has moved on to" a place: yes / no, which place. **Host:** then jump too; write the
    time. A loading screen comes within about 5 seconds and you wake at the Stranded Graveyard next to the guest: yes /
    no; write how long the falling screen lasted.
    - *If the host is still in the falling screen after 60 seconds:* write "stuck" and the time, then system menu, Quit
      Game, and load the character again. **Guest:** press F9 if you were sent home.
15. [ ] **Both:** go into the Cave of Knowledge (the optional tutorial near the Stranded Graveyard grace). At its end is
    a fog wall with the Soldier of Godrick behind it. **Guest:** stay about five steps behind the host. **Host:** stand at
    the fog for 5 seconds. Write: the prompt showed for the host yes / no; **guest:** after the host went through, the
    prompt showed for you too yes / no. *If no prompt shows:* step back three steps, come back and wait 5 seconds more;
    if still nothing, write it and go to step 17.
16. [ ] **Both:** beat the Soldier of Godrick, both alive at the end if you can. Write the time of the kill. Then:
    - **Both:** what the kill gave you (runes, an item screen). **Guest:** every item screen or pop-up closed at once with
      the confirm button: yes / no.
    - **Host:** for **1 minute** after the kill, the guest walks around you: visible and moving all the time: yes / no.
      "NAME lost connection. Your world stays open." did **not** show: right / wrong.
    - **Guest:** you stay in the host's world (no loading screen nobody asked for, no "You are back in your own
      world."): right / wrong.

## Part 3: The Host's Fall in the Chapel (about 20 minutes)

17. [ ] **Both:** quit to the title (the guest first) and load **the Chapel characters** from part 1. **Host:** "Your
    world is open. Waiting for your partner." **Guest:** press F9: "You joined NAME's world." Write: joined yes / no, and
    the times (this is one more join after a change of character).
    - *If the host's Chapel character has left the Chapel:* the host makes a new character for this part instead
      (about 5 minutes more), and the guest presses F9 once its world is open.
18. [ ] **Both:** walk out of the chapel together to the cliff where the Grafted Scion waits. **Guest:** stay alive:
    keep a few steps from the host, away from the Scion and away from the edge. **Host:** before the Scion kills you,
    **jump off the cliff's edge**; write the time. Write:
    - **Host:** a loading screen came within about 5 seconds of the fall, and you woke at the Stranded Graveyard: yes /
      no; how long the falling screen lasted (last time it never ended).
    - **Guest:** within a few seconds you went to the Stranded Graveyard too (you may die on the way: that is fine), still
      in the host's world (no "You are back in your own world."), next to the host: yes / no. Write what you saw (a
      death, a loading screen) and the time.
    - **Host:** you see the guest at once when you both stand there: yes / no.
    - *If the host is still in the falling screen after 60 seconds:* write "stuck" and the time, then system menu, Quit
      Game, and load the character again. **Guest:** press F9 if you were sent home.
    - *If the Scion killed the guest before the host jumped:* write it, and go on the same way.
19. [ ] **Both:** quit to the title (the guest first) and load **the route characters** again. **Host:** your world
    opens. **Guest:** press F9. Write: joined yes / no, and the times.

## Part 4: Build 22's Checks That Test 8 Never Reached (about 50 minutes)

Short versions of test 8's steps, from where the route characters stand. **Host:** do not rest at any grace but The
First Step before Gatefront. **Guest:** do not rest at any grace until step 23.

20. [ ] **Kale:** at the Church of Elleh, the **guest** talks to Merchant Kale, opens his shop and closes it. **Host:**
    stand next to the guest. **Guest:** Kale looks solid (normal colours), not a ghost: yes / no; talking and the shop
    worked: yes / no. **Both:** each of his lines played once: yes / no.
21. [ ] **Melina at the Gatefront grace:** **Guest:** stand within two or three steps of the host. **Host:** sit at the
    grace (write the time), let the scene play a few seconds, then skip it. **Guest:** your scene follows the skip; the
    world came back within a few seconds and you are still in the host's world: yes / no. **Host:** accept Melina's offer
    of Torrent. **Guest, honestly** (a "no" is expected): you saw Melina standing / heard her voice / saw her subtitles:
    yes / no each. **Both:** Key Items: the **Spectral Steed Whistle**, exactly one each: host yes / no, guest yes / no.
    - *If Melina offers the **guest** Torrent first (at any grace):* the guest accepts and tells the host; the host
      turns her offer down. **Host:** a few seconds after your own talk with her ended, your message line names the
      guest and says "accepted Melina's offer" and "Torrent's whistle is yours too": yes / no. Then the whistle check
      above.
22. [ ] **Torrent:** **Host:** whistle about five steps from the guest. **Guest:** write: the host and its horse were
    visible at once (only a short fade-in) / invisible for a moment (about how long). Then the **guest** whistles and
    the **host** writes the same. **Both:** ride side by side for 20 seconds: anything invisible, shaking or jumping
    (or "fine").
23. [ ] **One plain death each, with the other alive** (near the Gatefront grace): **Guest:** get off Torrent and let an
    enemy kill you (or jump off a high ledge); write the time. While you watch the host, your skill box (the Ash of War
    icon, bottom left) shows the host's skill: yes / no. **Host:** stay alive, then rest at the Gatefront grace; write
    the time. **Guest:** after a loading screen you stand next to the host; the message line said "Afflicted by
    Emaciation": yes / no; sprint and let the bar refill once: only a little slower / much slower. **Host:** you saw the
    guest at once when its loading screen ended: yes / no. **Then the other way round:** the **host** dies the same way
    (its skill box shows the guest's skill: yes / no), the **guest** rests at the grace, and the guest writes whether it
    saw the host at once.
24. [ ] **The guest goes home and comes back:** **Guest:** at the Gatefront grace press F10; you read "You left NAME's
    world." and "You are back in your own world." **Host:** you read "NAME left your world. Your world stays open." and
    wait at the grace. **Guest, at home:** stand at the Gatefront grace 10 seconds and press interact: the grace prompt
    showed (expected: no). Open the map and travel to the Gatefront grace (if it is not on your map, travel to The First
    Step and ride there): the grace prompt showed now (expected: yes). **Rest** there: Melina's scene or talk started
    for you (expected: no). Then press F9: "You joined NAME's world." Write the times.
25. [ ] **Ride before anyone rests:** right after the rejoin, nobody rests, touches a grace or travels. **Guest:**
    whistle and ride a few metres around the host. **Host:** write what you see: normal / invisible / shaking or jumping
    / something else. Then the other way round. *If a rider looks wrong:* that rider gets off Torrent (did that fix it?),
    then the host rests at the Gatefront grace once and you do this step again.
26. [ ] **(optional) Smoothness:** about 2 minutes on foot around each other, 2 minutes riding, and one fight with a group
    of enemies (the guest parries or dodges a few attacks). **Each of you** writes two or three sentences comparing it
    with the original Seamless Co-op: parry and dodge timing, hits shown on time or late, how smooth the other player and
    its nameplate look on foot and on Torrent.
27. [ ] **Margit:** ride north through the Stormgate to Margit. **Guest:** write every golden summon sign you see, or
    "none". **Fight together.** When he says his line at about half health, **each** write how many times you heard it
    (expected: once). **Guest:** let him kill you while the host fights on; write the time. **Both:** did Margit speak
    when the guest died, and on whose screen (expected: on neither)? If you win, go to step 28. If you lose, fight
    again, and this time the **guest** walks up to the fog first, alone (the host stays at least 20 metres back): the
    prompt showed for the guest yes / no; then for the host yes / no. Fight until you win or time runs out.
28. [ ] **After the Margit kill:** as in step 16. **Both:** what the kill gave you. **Guest:** every item screen or
    pop-up closed at once: yes / no. **Host:** for **1 minute** the guest walks around you: visible and moving all the
    time: yes / no; "NAME lost connection. Your world stays open." did not show: right / wrong. **Guest:** still in the
    host's world: right / wrong.
29. [ ] **(optional) Ranni:** at the Church of Elleh's grace at night (the host passes time to night if the grace menu
    offers it), Ranni may come once the host has Torrent. **Guest:** she looks solid, not a ghost: yes / no; talking
    worked: yes / no. If she does not come, write "no Ranni".

## How to Finish (about 3 minutes)

30. [ ] **Guest:** at the grace you last rested at with the host, press F10; write the time. You read "You left NAME's
    world." and "You are back in your own world." **Host:** you read "NAME left your world. Your world stays open."
    **Guest:** stand at that grace 10 seconds, press interact, and write whether the grace prompt showed. Then quit the
    game through the system menu. **Host:** press F10 (you read "Your world is closed."), then quit through the menu.
    **Both:** nothing more to do: once the game has closed, the launcher sends the logs by itself. The log channel's
    message for each PC says "closed normally" or "CRASHED".

## Only If the Guest's Screen Stays Black

31. [ ] **Guest:** press nothing for 60 seconds. Write the time the screen went black and the step you were on. The game
    should close the stuck scene by itself within about 20 seconds, with the message "The cutscene did not end on this
    game; it was closed.", and you see the world again. Write whether it did and after how long.
32. [ ] **Host:** write whether you saw "NAME lost connection. Your world stays open." and its time.
33. [ ] **Guest:** if the connection was lost, your game takes you back to your own world by itself ("You are back in
    your own world."), and "Reconnecting to your partner's world..." should bring you back with no key pressed. Write
    what happened; if you are still at home after 5 minutes, press F9.
34. [ ] **Guest:** *only if the screen is still black after the 60 seconds:* write "still black", close the game with
    Alt+F4 (the launcher still sends the logs), start the launcher again, load the **same** character and press F9.
    Then go back to the step you were on.
