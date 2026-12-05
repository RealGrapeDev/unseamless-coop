# Test 3 (build 16) — findings and fix plan

Run: 2026-12-04 00:08–00:16 (log clock), both games on build 16 (b743c18), both players on brand-new
characters. Host started in the Chapel of Anticipation (m10_01), died to the Grafted Scion, woke in the
Stranded Graveyard (m18_00) at 00:11:19. The guest joined at the Chapel at 00:09:53, stayed there until the
host's rest pulled it into m18 at 00:12:43, and left with F10 at 00:14:44 (home in place 00:15:16).
Saves checked before and after: only the `.uco` / `.bak` files changed.

Owner's report:
1. "The guest couldn't touch graces or open the door."
2. "The fog walls behind the doors that I was able to open are still there as well."
3. "When they joined me, a door that neither of us had open appeared open for only the guest."

## 3. A door open only for the guest — cause found (logs)

At its first load, 33 s before it joined (00:09:20), the guest's game wrote **26 flags into the brand-new
character's own save**: `flag_sync: home (in the load, before the map's scripts) — wrote 26 of 27 world
flags kept from the host's world`. The list holds Chapel flags (object flag 10018540, 10010502,
10010801, 10012682, 10012810, 10015006, 10019200, 10010792, 10010030/031), Stranded Graveyard flags
(18000050, 18000530/531/532, 18000870), story flags 100, 101, 1020, 9021 and 60210.

They came from `pending-world-flags.txt`, the own-world queue that builds before 2026-12-03 kept next to
the logs. Build 16 never writes that file any more, but it still reads it once and writes its lines into
"this character" — and lines written by old builds carry **no character name**, so the first character
to come home takes them (`parse_queue`: "a line with no name belongs to whoever comes home first"). The
previous test (12-03 01:03, guest character "test4") set 10018540 in the host's world; its leftovers
landed on "test5". That is the door that neither of you opened.

Fix A (small, certain):
- Retire the old queue: on first sight, rename `pending-world-flags.txt` to
  `pending-world-flags.retired.txt` (kept, not deleted) and write nothing from it. Log one line.
  Every build since 2026-12-03 writes own-world flags at once, so nothing new can be lost; a friend who
  ran build 16 already had the file consumed.
- Check every other file the mod keeps next to the logs for the same mistake (one file shared by all
  characters on that PC): `npc-groups.txt` and `handin-items.txt` are game data (safe); go through
  `items_both`'s ledger, grace_watch's snapshot and any other per-character state and key each by the
  character (name + save slot), not the PC.
- The "test5" character already carries the 26 flags; it is a throwaway test character (say so in the
  sheet: make a new one for the next test).

## 2. Fog walls behind the opened doors — likely cause (logs, to confirm statically)

The Stranded Graveyard fog gates (entities 18001800 and 18001850, action button 10000 "traverse the
mist") run two common scripts on every game:
- **9005800**, the world owner's version: on the host it ran for both gates the whole time.
- **9005801**, the cooperator's version.

On the guest, during the session **only 9005801 ran**; 9005800 ran again only after the guest was home
(00:15:16). The guest's game therefore treats every fog gate the way the base game treats a summoned
cooperator: it may pass only after the world owner has gone through first. Doors behave differently
because their scripts (90005620/21, 90005632, 90005570, 90005510/12) are already on the "answer as in
solo" list (`solo_feel::MORE_OWN_WORLD_EVENTS`, all of them logged "answered as in solo" on the guest);
the fog scripts are not on it.

Fix B (needs research first):
- Read 9005800 and 9005801 (and the other gate scripts of that family that show up in the logs) from
  door_watch's instruction dumps to confirm: which instruction asks "is this my world", what each
  version does after it, and which flags the owner's version sets when someone walks through.
- Then add the owner's version to the own-world list and make the cooperator's version end at once on a
  guest, so the guest walks through a gate exactly as when playing alone.
- Risk to design out before building: the owner's version sets the "entered the boss area" flags and
  starts the fight in the guest's game. Check how those flags reach the host (flag_sync / boss_rules)
  so a guest entering first starts the fight on both games and never leaves the host outside a fog the
  guest is behind.

If the fog walls you mean are not boss gates (for example ones in the Cave of Knowledge tutorial), the
cause may be different; see the question at the end.

## 1a. The guest couldn't open the door — cause found for the Stranded Graveyard door (logs + script dump)

The door at the graveyard's top (asset 18001510, flags 18000510 / 18000511 / 18001510) runs two common
scripts on every game:
- **90005501** (decoded from the guest's dump with `doorfog/emdec.cjs`): waits for the door's model,
  then shows it open or shut from the door flag, and **always ends with the door's "Open" action
  disabled** (`2005[6] Set ObjAct State ... Disabled`). It only draws the door; it never offers it.
- **90005500**: the script that actually offers "Open" and opens the door. It first asks "is this game
  the map's owner". On the host: yes. On the guest: **no** (00:12:50, `is my map owner ... -> 1` with
  "expected not owner"), so on the guest it takes the non-owner path and the action stays disabled.

So the guest never gets the "Open" prompt on that kind of door. Our earlier fix (12-02) made 90005501
answer "my own world" on the guest; that changes which flag it resets but not the disabled action, so
it could not help. The game's own rule here is "only the map owner opens it", and the host is the owner
of every block of its world.

When the host opened it (13:44: 18000510/511 and 18001510 on), the guest's game got the same flags
through the game's own network sync 31 s later (14:15), so the door did end up open on the guest after
the host opened it.

Fix D (research, then build):
- Static: read 90005500 (dump it next run; it has no action-button condition, so door_watch never
  dumped it) and the "map owner" test it uses, and list the other door / lever / lift scripts that ask
  the same question (the `9000550x` family and any with `IfMapOwner`).
- Then answer "map owner: yes" on the guest for those scripts only (the same per-script list mechanism
  `own_world_event` uses for "is this my world"), so the guest's game offers "Open" and opens it. The
  open sets the door flags with the game's networked setter, which reaches the host the same way the
  host's reached the guest; flag_sync covers it as well.
- Risk to design out: both games running the owner path for one door at the same moment (both press
  within the sync delay). The second open must read the flag first and do nothing; confirm in the dump
  that the owner path checks the flag before playing the open.
- The Chapel doors (90005620 / 90005621 / 90005632) are a different script family and already answered
  "my own world"; the guest stood at one (10001575, 00:10:58) but the log cap hid what happened there.
  The door_watch logging change below is needed to see it.

Also seen (flag_sync, separate small fix): the 90-second "this game changed it" rule counts a door
script's own reset of the door flag on a load as "changed here", so the host's door flags were refused
by flag_sync on the guest at 14:35 (the game's own sync had already delivered them). The guest also sent
its reset of 18001510 to the host (refused there by the same rule). A door script's reset on a
non-owner must never be sent, and must not block the owner's state. Fix: flag_sync ignores, for the
90-second rule and for sending, map-block flags set by an event script while this game is not the
block's owner, unless the player pressed something (ObjAct tag).

## 1b. The guest couldn't use graces — cause found (logs + static)

Correction: an earlier draft of this section said the grace condition never ran for an m18 grace on the guest.
It did: `CSLuaEventConditionBonfire::check_condition` (`0x1405AB070`) ran for the Stranded Graveyard graces at
00:12:50, with every flag 0. The cause is a mismatch between two answers about the same grace:
- **Lit?** grace_map overlays the host's grace bits on the guest while it is in the host's world, so a grace the
  host lit (the host rested at the graveyard's grace at 00:12:30, before the guest arrived) reads **lit** on the
  guest.
- **In this game's grace list?** The guest's own list (read by `0x1401C9B50`, "grace lookup reads this save's
  list") has it at **level 0**: a brand-new character never touched it.

The touch prompt only shows for an unlit grace and the rest prompt only for a grace in the list, so the guest got
neither. On 12-03 a guest that reached a grace before the host lit it (71801) the normal way, which is why this
never showed up earlier. It happens on every grace the host has lit and the guest has not, in every area, and the
other way round on the host for a grace only the guest lit.

## Boss fog gates — the guest may go first (owner, 2026-12-04)

Owner: "Guests should also be able to go through boss fog walls first if they want to. The host should be able to
follow the guest into the boss fight, even if the guest is on the hosts world."

How the game does it (Souls Modding wiki, "Intro to Elden Ring EMEVD", the commented 9005800; matches the test 3
dump instruction for instruction): 9005800(X0 defeat flag, X4 fog asset, X8 the region inside the fog, X12 the
"traversed" flag, X16 the boss, X20 the action button, X24/X28 an optional first-encounter flag and region).
- In its own world a player gets "Traverse" (ActionButtonInArea X20 on X4), walks through (RotateCharacter 60060),
  and once inside X8 the script reaches L1: boss room entry (2009[6]) and network authority over the boss (2004[28]),
  then L2: multiplayer buffs (2009[4]) and the networked flag X12 (2003[69]). Every boss start waits for X12.
- In another's world it goes straight to "wait for X12" and, once set, to L2 only (no entry, no authority). The
  summon's own walk is 9005801, which needs X12 first: that is why the guest had to wait for the host.

Built (switch `guest_boss_fog_first`, solo_feel `boss_fog_own_world`): on a guest, 9005800 answers "own world" to
its 3[26] conditions and to the two world-type gotos before the walk (instructions 15 and 22, read from the event's
current instruction `[event+0xD0]`). The guest gets "Traverse" and walks through. The goto at 43, after the walk,
keeps the true answer, so the guest skips the boss room entry and the network authority, and sets X12 the same way a
summon does after a host (L2). X12 starts the boss and reaches the host (the game's networked flag, and flag_sync).
The host's own 9005800 is still waiting at its prompt; when the host goes through, its entry takes the boss's
authority as usual. The rule checks the script's shape (10 instructions at known places) once and does nothing if it
differs. A test holds the test 3 dump against it.

To watch in the next test: whether a boss whose start event waits for the host inside the arena stays idle until the
host follows (the guest alone with it until then); whether X12 reaches the host's game at once.

## White walls that keep the guest in the host's area (owner, 2026-12-04)

Owner: "When we were in the stranded graveyard, the first door you open had a white fog wall. The fog wall wasn't
there when they were spectating me, but as soon as they spawned in, it appeared." The Chapel had none.

- The Chapel's door wall is drawn by the map script 90005621: it shows the wall's effect (806042) on its asset and
  removes it only when "my own world" and the door's flag are both true, so in another's world it stays. It was
  already answered "own world" on the guest (per-script list), which is why the Chapel had no walls.
- No graveyard script asked about multiplayer (state, player count) on either game when the guest spawned. The
  graveyard scripts that asked "is this my world" on the guest and got "no" are 18002640, 18002651, 18002671,
  18002411, 18002662/663/665, 18002690. Their contents were not logged (only door / fog scripts are dumped), so which
  one draws the wall is not proven.

Built (switch `guest_world_drawing`, solo_feel `drawing_event`): on a guest, a script that only reads the world and
only shows or hides assets and effects (2005[3], 2006[*], 2003[18], 2010[2]; no flag writes, items, characters, warps
or bosses) answers "my own world", so it draws exactly what the host's game draws, in every area. 90005621 fits (a test
holds its dump). If the graveyard wall's script also sets a flag, this rule does not reach it: the next run logs the
instructions of every script that asks "is this my world" on both games (door_watch dump, up to 600), so the script is
known after one more look at that door.

## What was built (switches on by default, appended at the end of the live list, stamp 2026-12-04a)

1. **The old own-world queue is retired** (fix A, `flag_sync::write_home_queue`). `pending-world-flags.txt` is
   renamed `pending-world-flags.retired.txt` on sight (kept, not deleted) and nothing in it is written into any
   character. One log line says so. `Queue` / `parse_queue` and their test are gone.
2. **Interactions by what the script does, not by a list** (fix D, switch `guest_interactions`,
   `solo_feel::interactive_event`). On a guest, any event script that waits for this player's action button in an
   area (3[24]), an ObjAct use (5[2]) or sets an ObjAct's state (2005[5]/[6]/[14]) gets the single-player answers
   to "is this my world" (3[26] / 1003[12-14]) **and** "may this game update this map" (3[32] / 1003[203-205],
   `solo_rules::log_map_owner` writes the solo verdict to bit 0 of `[this+0x18]`). Scripts with 2009[6] or 2004[28]
   are left alone (boss authority; the boss fog has its own rule, above). The script's instructions are read once per event id
   (`door_watch::instruction_ids`) and cached. This covers doors, levers, lifts, chests and plain fog walls in every
   area, including ones nobody has looked at yet. The old per-script lists still apply as well.
   The door flags the guest's open sets go to the host through the game's own sync and flag_sync, as the host's
   did to the guest at 14:15.
3. **Grace list repair** (switch `grace_list_repair`, `solo_rules::grace_repair_before/after`, around
   `check_condition`). In a session, when a grace's check runs and the grace reads lit but this game's own list
   has it at level 0, the mod sets the game's touch request (`0x143D61EB0`) to that grace for the one call, so the
   game's own lighting path adds it to the list (and to this character's save), then puts the request back. Once
   per grace per load; skipped while the player is touching another grace; on a guest only for a grace of its own
   world's era (as grace_map does). Works on the host too, for a grace only the guest lit. Log line: "grace ...
   read lit but was missing from this game's grace list — lit the game's own way".

Tests: workspace tests pass (core 463, unseamless-coop 27, with the new `a_script_the_player_works_by_hand_is_the_
guests_own`), clippy clean. Nothing was live-tested.

## Not done

- The flag_sync 90-second "this game changed it" rule still counts a door script's reset of the door flag on a
  load as "changed here" (14:35). It did no harm this run (the game's own sync delivered the door) and the guest
  now runs the owner script itself; revisit if a door shows shut on one game after the next run.
- Files the mod keeps per character are keyed by the character's name (items_both's ledger, remembrances.txt,
  pending-ending.txt): a new character with the same name as an old one would inherit them. Use new names for test
  characters until this is keyed by save slot too.
- The "test5" character carries the 26 leftover flags; make new characters for the next test.

## Logging gaps found on the way

- door_watch stops logging a key after 8 changes ("keeps changing"), so a door the player actually
  stood at shows only "not in it" / "not reached". Log the first "player in it" and every verdict 1 of
  a key regardless of the cap.
- Warnings on the guest worth a look while in there: `solo_feel save write at ...cc40 not hooked`,
  `patch 'areas: no multiplayer spell restriction' landmark not found`.
