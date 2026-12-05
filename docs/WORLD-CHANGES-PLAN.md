# World changes done together (plan, 2026-12-03; built the same day, NOT run in game)

Your rule 2: "World changes (the Erdtree burning, Ashen Capital, the endings) happen in the guest's own world only if
the guest was there for them. No catch-up of anything a player was not there for." The endings and NG+ are built
(PORT item 60). This plan covers the rest: the Erdtree burning, the Ashen Capital, and the DLC's Sealing Tree.

Everything below is static research (the game's own event scripts and code, 2.7.2.0). Nothing has been seen in game.
You read it and said "Yes build it": built as written, with the host-only map (switch `world_changes`, on). One
change from the plan: fix 1 does not change any flag data. It closes the map pin (`CS::WorldMapWarpPinData::IsOpen`
`0x14088D210`) of a grace lit only in the guest's own world, so no save byte can change. Details: PORT item 83.

## How the game makes these changes

The three world changes are each run by one event script. Each script runs only in the player's own world
(`EndIf(!PlayerIsInOwnWorld())` or the same test inside its wait). So in a session only the host's game runs them.

| Change | Script | It waits for | It sets | Then |
|---|---|---|---|---|
| **Erdtree burned** (at the Forge) | common 901 (902: the same, a second way in) | the Forge's burn flags (1054539205 and 1054539200 or 201) | 110 "burned", 111 or 112, 302, 9021 | the burning cutscene, a warp to Farum Azula (m13_00) |
| **Ashen Capital** | common 900 | 9116 (Maliketh dead) | 300, 301 "Ashen", 302 off, Maliketh's grace on, **the Leyndell graces 71100-71110 off**, 118 "done" | the cutscene, a warp to Ashen Leyndell (m11_05) |
| **Sealing Tree burned** (DLC) | common event at the tree | the Messmer's Kindling prompt | 20010196, 330 "unsealed", 9021 | the cutscene, a warp to Enir-Ilim (m20_01) |

Script 900 starts by checking 118. If 118 is off it waits for 9116, then plays the Ashen cutscene and warps. Script
901 checks 110 only once, at its start. Ashen Leyndell (m11_05) and Leyndell (m11_00) are two different maps. The
game reaches each one only through its own graces, and script 900 turns the old ones off.

**Can the host do these with a guest there?** Yes. The Sealing Tree prompt also asks "not in multiplayer". The mod
already answers that question as single player on the host (solo_rules item 4, the game's only multiplayer-state
test `0x1405806A0`). The Forge's own prompt script is not in the files I have, but it goes through the same test.

## What already works

- **The guest sees the host's world.** On a guest in the host's world, flags 0-5999 and 9000-9999 are the host's
  copy (the game's packet 0x10 at the join, then our flag sync). So the burned tree, the Ashen Capital and the map
  entrances the guest's game shows are the host's. A guest that burned the tree alone sees the host's green tree.
- **Done together, it reaches the guest's own world.** The host's script flags (110, 300, 301, 118, 330, ...) reach
  the guest as story flags and go into its own-world queue (pending-world-flags.txt). The host's cutscene warp takes
  the guest along (the follow-host work).
- **Not there, nothing changes.** A guest that was offline when the host burned the tree gets none of those flags.

## The risks the research found, and the fix for each

**1. The guest's map can offer a place that does not exist in the host's world.**
- In the host's world, the guest's map shows its own graces **plus** the host's (grace_map). Suppose the guest burned
  the tree alone. Its own Farum Azula and Ashen Leyndell graces show in an unburned host world.
- Traveling there loads a map that does not belong to the host's world (risk B10). A host who follows that trip loads
  Farum Azula in its own unburned world. If it kills Maliketh there, script 900 turns its world to ash without the
  tree ever burning.
- The same happens the other way round: a guest's own Leyndell graces in an Ashen host world.

**Fix:** in the host's world, the guest's map shows **the host's graces only**. That is your rule 10 as written:
"they should still see the hosts graces on the map, and when they leave it should go back to their own graces".
- The guest's own grace bits stay in its save and come back at home.
- Graces the guest discovers in the host's world are still its own too, as now.
- This removes the whole class (Farum, Ashen, Enir-Ilim, and any other place only the guest has reached) with no
  list to keep.
- Cost: a grace only the guest has found cannot be used while in the host's world.
- The other choice: keep the guest's own graces and hide only the era maps (Farum Azula, both Leyndells,
  Enir-Ilim). It keeps more, but needs the era list below in one more place. I recommend host-only.

**2. Graces a world change turns off stay on in the guest's own world.**
- Script 900 turns the Leyndell graces 71100-71110 off on the host. Grace flags are the guest's own save even in the
  host's world, and our sync shares only graces turning on.
- So after an Ashen Capital done together, the guest's own world is Ashen but its map still offers old Leyndell.
  That is a map the game never loads after the change.

**Fix:** a grace the host's event script turns off, once the guest has settled in its world, is turned off for the
guest as well, in its own save. Graces never go off any other way, so this is general, not a list. Not during the
start-up burst of a join (the same settled rule the door fix uses).

**3. Era graces seen in the host's world reach the guest's own save.**
- Graces discovered in a session go into the guest's own save (rule 10).
- A guest that was not there for the burn, but walks Farum Azula or Ashen Leyndell with the host, takes those graces
  home. At home it can travel to Ashen Leyndell in a world whose tree never burned, and "going home" can even land it
  there (its spot is "reachable": the nearest grace is lit at home).
- That is exactly the catch-up rule 2 forbids.

**Fix:** a grace whose map belongs to a world era reaches the guest's own save only if its own world is in that era.
Changes queued in the same session count, so the together case works. The eras come from the scripts above, by the
grace's map (BonfireWarpParam), not by grace id:

| Map | Its own world needs |
|---|---|
| Farum Azula m13_00 | 110 on (burned) |
| Ashen Leyndell m11_05 | 300 on (Ashen) |
| Leyndell m11_00 | 300 off |
| Enir-Ilim m20_01 | 330 on (unsealed) |

Any other grace is unchanged. A grace held back is logged; the guest finds it itself once its own world gets there.

**4. Flags written at home after the load make the home world's own scripts run again.**
- The guest's queue is written after its home load ends.
- The home world's scripts started earlier, during the load. Script 900 had seen 9116 off and waits for it, so
  writing 9116 starts the Ashen cutscene and warp at home, possibly hours after the fight.
- Script 901 does the same with the burn, and so would any script that waits on a queued flag.
- The "the guest died the moment it was home" logs of 2026-12-02 fit the same pattern.

**Fix:** write the queue **during** the home load, before the scripts start.
- The home load's first step (MoveMapStep constructor `0x140AF40A0`) switches the flag store back to the guest's own
  save (`0x1405D20C0(fm, 0)` at `0x140AF488D`), frees the host-world copy (`0x1405D0920`) and rebuilds the group
  index (`0x1405D0610` at `0x140AF490B`).
- A hook at the return `0x140AF4910` (own-world path only) writes the queue there through the game's setter. The
  game calls the same setter in the same function after the same rebuild for flag 2052 (`0x140AF4AB8`, join path).
- Each script then starts with the final state and ends at once: 900 at 118, 901 at 110, the Sealing Tree at 330.
- A change the session cut short is finished by the guest's own script, as after a reload in single player. Example:
  the guest left in the 5 s between Maliketh's death and the host's Ashen flags. Then the guest's world turns to ash
  with the cutscene, because it was there for the kill.
- The write after the load stays as a fallback for any flag the early write could not set, and the log names them.
- A leave with no load (instant_leave) can't write before the scripts. When the queue holds a world-change flag
  (110, 118, 300, 330, 9116, or a Forge burn flag), it takes the trip home with a load instead.

**5. The trip home can pick a grace a world change turned off.**
- After an Ashen done together, the guest's last grace can be an old Leyndell one.
- grace_watch's last fallback ("its own world's last grace") is used unchecked. Its "lit at home" reads a snapshot
  taken before the session.

**Fix:**
- "Lit at home" also counts graces turned off in the session (fix 2).
- The last fallback is used only if still lit. Otherwise the trip home goes to the lit grace nearest to it.
- The home point is written as it is now, so later deaths at home go there too.

**6. The own-world queue belongs to the game, not to the character.**
- pending-world-flags.txt has no character in it.
- A guest that quits to the title from the host's world, then loads another character, would get the first
  character's world changes written into the wrong world.

**Fix:** each line names its character (as remembrances.txt does), and only that character's lines are written.
Other lines wait for their character.

## What I would build (one switch, `world_changes`, on by default)

1. grace_map: host-only grace bits in the host's world (fix 1).
2. flag_sync: share an event script's grace-off (fix 2); era check before a grace reaches the own save (fix 3); queue
   lines per character (fix 6).
3. flag_sync: write the queue in the home load (fix 4), the after-load write as fallback; instant_leave takes the load
   when a world-change flag waits.
4. grace_watch: the trip home's fallback checks "still lit" (fix 5).
5. Unit tests: the era table by map, the per-character queue, the off-then-on order, the instant-leave refusal.

## How a test would show it

These changes need late-game characters, so a live test is rare. The logs name each case:
- "era grace held back";
- "grace off shared";
- "home flags written in the load: N, after the load: M";
- "instant leave refused: a world change waits".

A short check that needs no late game: the guest joins a host that has fewer graces. The guest's map should show
the host's graces only, and its own again at home.

## Revision: apply to the guest's own world when it happens (2026-12-03; built the same day, NOT run in game)

You asked: "Will writing only when the character go home have issues? ... what if the guest crashes", then: "It should
apply them to the guest world when it happens like the host."

### What the game already has (static research, 2.7.2.0)

- **The guest's own flags stay in memory the whole session.**
  - The flag store keeps every flag group of the character's save in one main array: `[flagman+0x28]`, 0x394B blocks
    of 125 bytes. That is exactly the size of the save's event-flag block, and the constructor `0x1405CCE10`
    allocates it.
  - At home (mode 0, `0x1405D3B20`) every group points into that array.
  - In the host's world (mode 1) some groups are pointed at the host's copies instead. The main array itself is
    never touched, so the guest's own values sit there all session.
- **The game has its own "write this flag into the home world" routine.** The game-manager flag setter
  `0x14067E6E0` (and its getter `0x14067E560`) switches to it whenever the player's home slot is in use (GameMan
  +0xB28), meaning the player is away from its own world.
  - The setter is `0x1405D3600(flagman, &id, state, tag)`, and `0x1405D2660` reads the same way.
  - Steps: `0x1405D5380` asks whether the flag's group points at the own storage. If not, `0x1405D5690` points it at
    its own block, a main array index from `0x1405D4B90` / `0x1405D4CC0` (open-world tiles: the own tile tree at
    flagman+0x188). The normal setter `0x1405D3410` writes, then `0x1405D5890` points the group back at the host's
    copy.
- **What an autosave in the host's world writes (inferred, not traced to the byte):** the own main array.
  - The array is the save block's size.
  - The game itself writes home-world flags while away, which only makes sense if they get saved.
  - I did not find the exact save-copy call. You chose no backup file ("it shouldn't matter since we are applying
    them as it happens"), so this inference is what a test has to confirm (see "How a test would show it" below).

### The design

1. **Every change the guest keeps for its own world is written into it at once**, through the game's home-world
   setter `0x1405D3600`. This covers what the queue holds now: story and quest steps, bosses, NPC deaths, doors,
   map flags, the world changes.
   - The rules stay the same: never during the join's start-up burst, never the NPC quest blocks (rule 3), never
     ending requests.
   - The guest's own world is up to date in memory the moment the change happens, and the next autosave carries it.
   - Grace groups (60-89) are already the guest's own and are written as now (grace_map).
2. **Era graces are checked at the moment too.** The home getter reads the guest's own 110 / 300 / 330 in the
   session. A grace whose era its own world is not in is turned straight back off in its own save, and logged.
   "Lit at home" (going home) reads its own save the same way: no more snapshot plus queue guesswork.
3. **No backup file** (your answer: "I ideally would not like a crash backup because it shouldn't matter since we
   are applying them as it happens"). Nothing is written to `pending-world-flags.txt` any more. A file an older
   build left is still written in the next home load and removed, so nothing from earlier sessions is lost.
4. **Leaving in place (no load)** still waits for a load when a world change happened in the session. That is the
   one case where the home world's scripts were already running when the change landed.

### Risks, researched

- **Open-world tile flags:** `0x1405D5690` asserts if a tile is not in the own tile tree. The tree is built from
  the same tile list on every game (`0x1405D3C25`, flagman+0xF0). A flag the host's game could store is a tile in
  that list, so the guest's game has it too. Log only: every home write is checked by reading it back with the
  home getter.
- **Our own grace overlay:** `0x1405D5890` would point an overlaid grace group back at the host's copy. Grace
  groups never go through the home setter (1).
- **The home world's scripts:** they are not running in the host's world. Writing into the own array changes
  nothing anyone sees until the guest is home, and then the scripts start with the final state, as with fix 4.

### What was built (2026-12-03)

- `flag_sync::home_write(id, state)`: the game's home setter `0x1405D3600` and getter `0x1405D2660`, both checked by
  their first bytes. Every former queue call writes there now: the guest's own changes in the host's world (after
  the join's start-up burst), the host's changes applied on a guest, quest flags turned off, remembrances, item flags.
  Each write is read back with the home getter and logged ("own world: flag N on written" / "NOT taken").
- Grace groups (60-89) never go through it. A grace lit on the guest is in its own save at once, as before. On the
  next frame its era is checked against its own world's 110 / 300 / 330, read through the home getter. If it does
  not match, the grace is taken out of the own save only. This goes through grace_map's overlay, so the grace stays
  lit in the host's world for the rest of the session. If a later world change done together brings its era, it is
  lit at home again.
- Resting at a grace lit only in the host's world writes it home only if its era matches.
- The trip home (grace_watch) reads the own save's grace bits and its own era flags directly.
- Leaving in place is refused once a world-change flag reached the own world in this session (kept in memory).
- Test `only_the_other_worlds_flags_are_written_home_and_world_changes_are_known` replaced the queue test of the
  leave-in-place refusal.

### Update 2026-12-04 (PORT item 92)

- There is no queue and no queue file. `pending-world-flags.txt` of an older build is renamed
  `pending-world-flags.retired.txt` the first time it is seen (`retire_old_queue`) and never written into a
  character. The "Your world caught up with the changes" notice is gone: it could not show any more.
- The hook in the home load (fix 4) writes nothing now. It sets the old file aside and checks the proof file
  `home-written.txt`: do the flags an earlier run wrote from co-op still read as written in the save?
- Nothing younger than 20 s is sent or written when a session ends (docs/plans/2026-12-04/02-world-state-drift.md).

### How a test would show it (revision)

1. A guest in the host's world sees the host do a world change. The guest's log shows "world change flag 110 on in
   this character's own world now".
2. The guest closes the game with Alt+F4 before going home, then loads its own world. The world must be in the new
   era (for example, the Erdtree burned). This confirms the autosave carried the own flags without the file.

