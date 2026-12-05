# Seamless co-op plan (2026-12-02)

Status: **for the owner's review. No code written yet.**
Basis: static analysis of eldenring.exe 2.7.2.0 (every address checked by its bytes) plus the logs of the
2026-12-02 rig runs. Nothing here has been tested in game yet.

Goal (owner): "a true coop experience that should be seamless" — each player feels like they are playing their
own single-player game, together in one world.

---

## 1. The design in one paragraph

The guest keeps joining the **host's world** (the game's "Remote world" mode stays on). We do **not** make the
guest's game believe it is in its own world everywhere: that byte also decides character sync, block ownership,
saving and warping, and flipping it would put the host's world into the guest's save and stop enemies syncing.
Instead:

- **The host runs everything that changes the shared world:** doors, levers, lifts, bosses, enemies, NPC quests,
  weather and time, warps. The guest presses, and the host's game carries out the change. The result reaches the
  guest through the game's own flag sync, and it goes home with the guest.
- **Each player keeps their own progress in their own save:** item pickups, NPC gifts, key items, graces,
  map pieces, visited regions, stakes of Marika, tutorials. For these, the guest's game answers "own world"
  at the exact places that ask, and its personal flag groups are written straight into its own save.
- **Everything that refuses, hides or punishes because "this is multiplayer" is switched off**, except what the
  owner chose to keep (enemy scaling: kept, see 5).

## 2. The bugs from the last runs and their fixes

| What you saw | Cause (found) | Fix |
|---|---|---|
| Guest dies the moment it gets home with F10 | The game restores the guest's HP, FP and flasks at home from a "home record" that a normal join writes. Our instant join skips that step, so the record is 0, and 0 HP kills you after half a second. | Write the home record ourselves when the guest joins. Safety net: if a trip home would restore 0 HP, skip the restore. Your choice in Q1. |
| Guest could not open the door | The door's guest-side script (event 90005501) checks "am I in my own world?". On the guest the answer is no, so the script leaves the door's action switched off. | The guest answers "own world" **only for the door scripts** (9000550x). The host still opens the door, so both games see it open. The test build also logs this script's instructions once, from game memory, because nobody has published it. |
| Fog wall at the door after it opened; it vanished when the guest left | The game asks "is this multiplayer or single player?". Our answer on the guest was "neither" (a bug in our own override). Scripts that put up multiplayer-only fog took the multiplayer path. | The guest answers "single player" in a session, as the host already does. |
| Host's pickups came back after quitting (items kept) | The game skips a save request if the last save was under 60 s ago. A pickup right after loading is not saved until something else saves. | After every pickup, and before quitting or leaving, ask the game for a save without the 60 s limit. Logs to pin down the rest (see 7). |
| Elevator down when the guest got home | The lift in the guest's own world is a separate lift. Most lifts go back to their start position when the area loads, in single player too. | Check in the test: if the lift's flag came home, it is the game's normal reset. |

## 3. New problems found by the survey (not seen yet, but would be)

| Problem | Who | Fix |
|---|---|---|
| **Flasks:** after every join, death reload and re-entry, the guest's flask charges are cut to the phantom amount, and it never gets the normal refill. | guest | Two 5-byte changes at the flask setup (0x140AFDB94, 0x140AFDDAD): treated like single player. |
| **Cutscenes stop reaching the guest:** after the first boss kill, or after the guest's first death, the host marks the guest "skip cutscenes". Normally that guest would have been sent home. | both | Remove the two marks (0x140598899, 0x14059DED9). |
| **"Too far from the host" warning and countdown** still run on the guest. Only the final send-home is blocked today. | guest | One jump at 0x1405AF2CE. |
| **NPC gifts and key items taken in the host's world are lost at home:** our home queue skips flag ids 100,000–9,999,999, and that is exactly where they are. | guest | Those flag groups (400/700/710/720 and map loot) are written straight into the guest's own save (section 4). |
| **Passing time at a grace on the guest does nothing.** The game drops it because only the host owns the clock. | guest | Send the request to the host, so the host's game passes the time for both. |
| **Stray "room closed / bad connection / kicked" messages.** The mod stops the leave, but the game's message events still fire. | both | Stop those events while the mod keeps the session. |
| **Graces:** two grace lookups still read the host's list on the guest: the nearest-grace search, and the grace level. | guest | The same fix as the other grace lookups. |
| **Stakes of Marika** are never used by a guest. **Visited regions** are not recorded in its save. **World map** entries differ. | guest | Answer "own world" at those places only. |
| **The guest never records a "safe ground" position** (likely where its runes drop). | guest | Treated like single player. |
| **Spells:** some spells are refused for both players in multiplayer, and a guest also loses spells marked "not for white phantoms". This is a separate check from items. | both | Allow them, as we already do for goods. Spirit ashes: your choice in Q3. |
| **Region multiplayer restrictions:** some areas refuse items and spells while multiplayer. | both | Those area checks answer "no restriction". |
| **Runes from kills and bosses use the co-op rate:** the guest always, the host while a guest is there. | both | Your choice in Q2. |

## 4. Personal flags on the guest's own save ("the hybrid")

The game already writes some of the guest's flags into its own save while it is in the host's world:
graces, map pieces and 60xxx pickups (2026-12-04, PORT item 92: the game's pickup sets no flag at all for a
guest, so the mod sets a guest's pickup flag in its own save at the moment of the pickup, 60xxx included).
Everything else goes into a temporary copy of the host's world that is
thrown away. We add these groups to the own-save list, using the same game call it uses for its own:

- 400xxx / 700xxx / 710xxx / 720xxx: NPC gifts, key items and event items.
- Map-block loot (the 8- and 10-digit loot flags).

The host's copies of those flags still arrive. They are simply no longer what the guest reads for itself.
The guest stops sending its personal flags to the host, so the host's save stays the host's.
Not moved yet: NPC quest groups (3xxx/4xxx). On every arrival the guest's game writes "event done" marks there,
and that needs one logged run first.

## 5. Owner decisions so far

- Enemy scaling: **"Scale for COOP"**. The game's multiplayer enemy boost stays on (no change at 0x1403FAFD9).

## 6. Kept as the game does it (on purpose)

- The host runs doors, lifts, bosses, enemies and NPC quest scripts. The guest sees the results.
- Weather and time of day follow the host, so both see the same sky.
- Summon signs, NPC co-op signs at bosses included, are used by the host. The summon joins both games.
- Character and enemy sync, block ownership and the join handshake are untouched.
- Pausing stays off in a session, because one paused game in a shared world would desync.
- Cutscene skipping is decided by the host for both. Later: a guest's skip could be sent to the host.

## 7. Logs in the test build (so one run answers the open points)

- The home record on join and at the trip home: HP, FP, flasks, before and after.
- The door scripts: their instructions (once), each "own world" answer we force, and every door state change.
- Each event that asks "multiplayer or single player": the game's answer vs ours, when they differ.
- Pickups and saves: every treasure-flag change from game start to quit; every save request (allowed or
  dropped, and why); every save written, with the pickup flags' values; goods 100/103 at each load.
- Personal flag groups: which groups were moved to the own save, every write into them (who wrote it), and
  their values when the guest gets home.
- The fixed door log (its log budget ran out last time).

## 8. How it gets built and tested

1. One build with all fixes in sections 2–4. Each fix has its own switch, and all are **on** in both
   configs (you don't switch anything). The logs from 7 are on too.
2. The usual checks: clippy, release build, saves hashed before and after, staging to run\ and run-p2\.
3. One test session with your two new characters. A checklist comes with the build: guest opens the door, no fog,
   lift, pickups on both, a guest death (flask count), rest at a grace, F10 home (alive, flasks, items, lift),
   quit and reload (pickups stay taken).
4. I read both games' logs before any further change.

## 9. Questions for you

- **Q1. After F10, the guest gets home with:** (a) the HP and flasks it had when it joined (what the game
  normally does), or (b) what it has right now. Recommended: (b), which is what "seamless" means.
- **Q2. Runes from kills and bosses:** (a) the game's co-op rate, or (b) full single-player runes for both.
- **Q3. Spirit ashes in co-op:** (a) allowed, as in single player, or (b) refused, as the game does in multiplayer.
- From the last run, still open (lost pickups): where test1 appeared at the 21:27 load (where you quit, or a grace?),
  when you checked the inventory, and whether the Flask of Crimson/Cerulean Tears charges look doubled.
