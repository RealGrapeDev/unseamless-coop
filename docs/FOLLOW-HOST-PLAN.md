# What moves the host moves the guest (2026-12-03)

You asked: "We need to make sure that if it happens to the host, it happens to the guest ... Are these special cases
with the grafted scion? Or can this be a broader fix rather than a targeted one. If the host gets the new location after
the scion, the guest should follow as well like the ..." (the end was cut off; I read it as "like the fast-travel
follow"). And: no more testing tonight, finish the open work and research.

Built tonight as build 17 (local, untested in game, not published).

## The answer: not a Scion special case

The Grafted Scion was one example of a general gap. The host's game can move the host in three ways. Until now the
mod handled only part of the first one.

| How the host is moved | Examples | Guest before | Guest now |
|---|---|---|---|
| **Fast travel** (the map's grace list) | any grace, the Roundtable from the map | a Yes/No prompt to follow | unchanged: the prompt stays, so each player can still travel alone |
| **Any other warp** (scripted trips, through the same warp function) | waygates, teleport traps, coffins, Melina's first Roundtable trip, story warps | the same prompt, easy to miss | a living guest comes along **by itself**, 1.5 s later, no prompt |
| **A move with no load** (a cutscene ends with the player somewhere else) | the Grafted Scion's loss (Chapel to Stranded Graveyard) | nothing; only the game's cutscene sync carried the guest's character along, and only if it was in the same place | the host's game reports the move; a living guest still elsewhere is warped to the host |
| **A dead player while the living one moves** | the host travels or is moved while the guest is dead (or the other way round) | "every other player is gone" after 3 s: YOU DIED, then a reload at the old place or the save's own spot | the dead player waits for the traveller's new place and respawns **there**, with no YOU DIED |
| **The host's own death respawn** (its hold ended by a rest or a boss kill) | the guest rests while the host is dead | the host went back to its own last grace | the host comes back **next to the living player** (everyone down: the grace, as before) |

## How each part works

- **Other warps (travel.rs, switch `follow_host_warps`).** Every trip already goes through the game's warp function,
  and our hook there already sends the trip's destination. A fast travel is recognised by where the warp is called
  from (the grace warp's call site, return rva 0x596686, seen in every past log). Any other warp of the living host is
  marked "come along". A living guest takes it 1.5 s later, once no cutscene of its own is playing. If its own game
  loaded or moved it in that time (the same script ran on both games), nothing more happens. A dead player is never
  offered a trip.
- **Moves with no load (follow_host.rs, switch `follow_host_moves`).** Each game keeps its player's live place (map
  tile and position, which the game refreshes every frame) while no cutscene plays. After a cutscene ends with no
  load, it compares the place 1.5 s later. A move of more than 40 m, or into another map, is sent to the others. Open
  world tiles are compared on one grid, so stepping across a tile edge is not a move. A living guest goes there once
  its own cutscene has ended, unless the game already carried it within 40 m. It warps through the game's home slots,
  the same way the game's own trip home places a player. Only the host's moves pull a living guest; any player's move
  counts for a dead player.
- **A dead player and a trip (boss_rules + follow_host, switch `respawn_near_living`).** When a living player starts
  a trip or is moved, its old place is forgotten, and the hold no longer counts that player as "gone". Once its place
  in the new map arrives (sent once a second while the dead player watches), the dead player respawns there quietly.
  If nothing arrives within 60 s, the usual release applies.
- **The host's respawn (respawn_target, same switch).** The host's death respawn normally takes the grace branch. When
  its held death ends while another player lives, its home slot 0 gets that player's place (no older than 3 s) and its
  flag is set, so the reload lands next to them. That is the same mechanism build 16 uses for the guest.

Each part has its own live switch, on by default.

## What is not covered, and the risks

- **Fast travel still asks.** That was your earlier rule ("Each player should be able to travel to graces on their
  own"). If you want grace trips to take the guest along too, it is a one-line change (the same "come along" marker).
- **A warp the guest's game makes on its own** (both games run the same script). Researched (2026-12-03, static):
  - The game's warp instruction (EMEVD WarpPlayer) has no multiplayer check, so the guest's own copy of a script can
    warp the guest whenever its condition holds there too: a cutscene-and-warp, or a script waiting on a flag the
    host set (a trap chest's open state).
  - Our side channel is ordered. Every flag the host set before its warp is applied on the guest before the trip
    message arrives, so the guest's copy of such a script warps the guest at about the moment the trip arrives. The
    only spread is that script's own waits at the guest's frame rate. The guest's own warp is then seen ("this game
    loaded or moved by itself") and the guest does not follow.
  - After following, the old map's scripts are unloaded on the guest, so they cannot warp it later.
  - **Now:** a trip that comes within 15 s of a flag change from the host waits 5 s instead of 1.5 s, which leaves
    room for the guest's own script. A cutscene of the guest's own is still waited out first.
  - If a second load ever happens anyway (the guest's game warps to the map it just followed the host to, within
    60 s), the log names it ("a second load"). Stopping such a warp in the warp function would be possible: its
    setup writes only +0x14, +0x3C, +0xB64, +0xB5E, the clock and +0xC60, and the load request is +0x10. That is a
    new untested change, though, and not worth it for a case the research says should not happen.
- **The warp to a moved host uses the home slots on a living player.** Static analysis only, but it is the game's own
  case: a living guest's trip home (the go-home wrapper `0x140596450` -> warp core) places a living player through the
  same slots, read by the same resolver (`0x140AFE740`). The difference is that we call the warp core ourselves, as
  fast-travel follow already does. Not yet seen in game.
- **Facing after a move:** fixed (2026-12-03). The move report paired the live position with the game recorder's
  facing. That facing could be from before the move, when the move stayed in the same map tile. It now sends the
  live facing from the same moment: the y angle of the character's rotation (`0x1403EEBF0`, PlayerIns +0x6CC), in
  the same (0, y angle, 0) form the game's own recorder uses for the home slot (`0x1404E5730`). A fast travel or
  scripted warp is unaffected: those use the warp's own destination point.
- **The trip's arrival** is judged by the traveller's place being in the trip's target map, or in any map other than
  the one it left, or 15 s after the trip began.

## Boss phases (your warning, 2026-12-03)

You asked: "There are bosses in the game with second phases followed by a cutscene that moves the player. If the guest
is dead while that happens, would our current rule make the guest alive again if they were spectating?"

**Yes, it would have.** Two rules would each have revived the dead guest in the middle of the fight:

- build 16's map-change rule, if the cutscene carried the dead guest's character into another map;
- build 17's move rule, if the host was moved more than 40 m.

A living guest the game left more than 40 m away would even have been warped there mid-fight.

**Now:** every living game keeps a "fight on" mark.
- It is set while a boss health bar shows, and kept through a cutscene that starts during the fight (the bar goes,
  the cutscene moves the players, the next phase's bar comes).
- It is dropped when that player dies, because a fight it lost is over for it. That is the Grafted Scion: the host
  loses the scripted fight, and its move to the Stranded Graveyard counts as a normal move.
- The mark goes with every place a game sends. A move inside a fight:
  - never revives a dead player: it keeps spectating until the boss is defeated, someone rests, or everyone is down;
  - never warps a living guest: the game's own cutscene moves the players in the arena.

## Test sheet

docs/SEAMLESS-TEST-3.md, items 7 to 10 (added to the test 2 fixes; item 4 now both ways).
