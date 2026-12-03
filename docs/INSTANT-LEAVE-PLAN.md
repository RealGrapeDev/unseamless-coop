# Instant leave plan (2026-12-03)

Owner: "Can we also start a research on instant leave if the players are in the same location, like how the
instant join works?"

Goal: when the guest leaves (F10, or the session ends) while standing somewhere that exists in its own world too, it
is back in its own world **without a loading screen**. This mirrors the instant join.

Static analysis of 2.7.2.0 plus the guest's log of the 2026-12-02 F10. Labels: **read in code**, **seen in a log**,
**guess**. Nothing below has been tried in the game.

## 1. What happens today (F10 to control at home: about 13 s)

| Time | What happens | Source |
|---|---|---|
| 0 s | The leave starts: the lobby becomes "leaving", Steam leaves, then the game's own clean-up runs. | code |
| 0.7 s | The session is gone and the host's character is removed. 40 map characters stay in the "remote" state; world type and the flag mode still say "in another's world". | log |
| 5 s | A 5-second timer (an event queue) does nothing until it runs out, then starts the shared "go home" warp. That warp marks "start at home" and "restore the home record", then loads. | code + log; that this timer is the one that fired is a guess |
| 5–13 s | A full load builds a new player character and puts back the snapshot of the guest's own world (characters, map, geometry) that the game saved at the join. The instant join keeps that snapshot. | code + log |

## 2. What an in-place return would do

The instant join switched the guest into the host's world with a handful of the game's own calls. Each has a reverse:

- World type back to "own world".
- Role and player data back to "not a guest".
- Flag world mode back to 0 (the guest's own flags).
- New Game+ level back to its own.
- Character type back to normal (no phantom look), with the same refresh the join uses.
- The "came from another world" marks cleared.

The session and map blocks need nothing: the game has already removed them by then (seen in the log). The player is
not moved: the game tracks its position live.

Then:
- the own world is reset, as the instant join does for the guest;
- the queued 5-second "go home" is **skipped**. If it still ran, it would teleport the player home and restore the
  empty home record (the 0 HP death).

## 3. What it cannot do without a load

Events (NPC quests, weather, respawns, warps) decide "is this my world?" when they start. Events started while the
guest was in the host's world end at once and stay ended until the next load. That affects:
- blocks the guest entered during the session;
- everything after a death or a grace reload in the session.

Treasure placement also refreshes only at a block load. **Any later ordinary load (a grace trip, a death, quitting) fixes
all of it.** Straight after an instant join, with no loads since, the own world's events are probably still alive
(guess).

## 4. Risks

- **Crash (main risk):** the game normally puts the snapshot back during a load, behind the fade. Doing it with the world
  running is untested. The character-type switch is lower risk, because the join already does the reverse cleanly.
- **World state:** own-world events missing until the next load. The host's time of day stays.
- **Saves:** the guest's own co-op save could keep host-world state of the blocks it visited, until the next load. Your
  normal saves are never involved.

## 5. Steps

1. **Faster F10 (no risk):** start the game's own trip home as soon as the session is gone, instead of after the 5 s
   timer. F10 to home drops from about 13 s to about 8 s. It is still a load.
2. **Logs (no change):** at the moment the session is gone, log everything the in-place return would change or
   depend on: world type, flag mode, character type, the "came from" marks, where the player is, and how many loads
   since the join.
3. **Experiment A (its own switch):** the in-place return without putting the snapshot back. Test: join, stay at a
   grace, guest presses F10. Check:
   - no loading screen;
   - a normal (not phantom) look;
   - enemies, NPCs and graces of the own world;
   - after a grace trip and a quit/reload: position, HP, flasks, pickups and flags are right.
4. **Experiment B:** add the snapshot parts one at a time (characters, then geometry, then the area).

**Go:** three crash-free leaves, all characters back to normal, the normal look, and a reload that matches.
**Stop at step 1** if putting the snapshot back crashes, or if missing events show up and nothing short of a load
brings them back.
