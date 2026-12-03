# Near-instant join: feasibility (2026-12-02)

Owner: "Is it possible to build our own system to load even faster? Theoretically joining and near
instantly popping up?", then "I don't mind if we reload the world once the player is there, as if a
grace was touched."

Static analysis of Elden Ring 2.7.2.0 only (read-only; nothing here has run in the game). "Sure" means
read in the code, "guessed" means inferred. Full working notes stay in the session scratchpad
(`inworld-join-A.md`, `inworld-join-B.md`); this file is the record.

## The idea

Today a guest's join is a full map reload into the host's world (~10 s on the rig; a grace trip ~5-6 s,
now about the guest's own solo load). The idea: when the guest is already standing in the same area as
the host, its game does not load anything. It switches its own loaded world over to "the host's world",
then both games do what a rest at a grace does (a short fade, enemies respawn, no loading screen), so
the guest's copies of the characters come back under the host's control.

Why this can work in this fork in particular: flag_sync already shares the story, quest and world flags
both ways, so the guest's own world is close to the host's already (bosses, doors, chests, NPC
progress). What still differs is mostly transient (which regular enemies are alive, their HP and
positions) — and a rest resets exactly that, on both games.

## What a join changes in the guest's game

- **The world type (GameMan+0xBCA, 0 own world, 1 someone else's) changes only when a load starts.**
  Its only setter is `0x14067C1B0`; its callers are the MoveMapStep constructor `0x140AF40A0` (protocol
  4 join -> 1, 7 re-entry keeps it, anything else -> 0: that is how going home resets it) and the
  InGameStep destructor at quit. (sure)
- **Set beside it, in the same constructor** (sure): the multiplay role (PlayerGameData+0xE5), the flag
  world mode (`0x1405D20C0`, flagman+0x78; Remote = 1), the host's NG+ cycle and random-appear lot
  (`0x140257E80`; own restored by `0x140257DE0`), the chr type (`0x140AFE540` -> `0x140A61C80` from the
  summon row), and a few small flags. Each is a single call or a plain field.
- **Most of the game reads the world type live** (sure): the session's "authoritative" predicate
  `0x140CB0FC0` (40+ callers in character sync), host-synced character checks, the player update,
  graces, item and EMEVD checks, the warp core, time and lighting. A switch in place is followed at once.
- **Decided only when something loads** (sure): the block gate `0x140CB0D50` (block load state 7 only),
  the owner-map notices on block load/unload, PlayerGameData+0xE7 "own world" (written when party members
  are added), per-world snapshots restored in TexStabilizeWait, and the home record (`0x140AFEED0` at
  Finish).
- **Join load steps that are about the host's world** (sure): the constructor's setup, the spawn at the
  join position, block claims (0x35) and the host's block state (0x43) per block, the per-world restore,
  and Finish's home record. LeaveSessionWait, SignIn and WaitChrTypeSyncReady do nothing for a normal
  join. The rest is ordinary map loading.

## What the game already does in place

- **The host never reloads when a guest joins** (sure): it claims every block it has loaded
  (`0x140CB5FE0` -> `0x140C95D20`), sends the owner table, builds the guest with TestNetStep, and its
  character sync leaves its solo branch. All switches, no rebuild.
- **Character control moves at runtime** (sure): authority (`0x1403F4060`) is computed per query; the
  manipulator (own AI vs network) is chosen every frame (`0x1404D0FB0`); a character's sync entry gets
  its authority from the owner's packet 0x17 (`0x1404E1960` -> `0x1404DB980`). Every map enemy is created
  with both an AI and a network manipulator. So a loaded enemy can be handed to the host without being
  destroyed. (Its HP and position stay this game's until the host's sync overwrites them — guessed.)
- **Block ownership moves at runtime** (sure): claims and releases update a member's set of loaded blocks
  (`0x140C97870`); an unowned block goes to the claimer (`0x140C978F0`); a released block is handed to
  another member who has it loaded (`0x140C977A0`). The owner answers a block-state request (0x42) at any
  time (`0x140C94380` -> 0x43). Each block load tells the session through `0x140CB1810` (tracker node,
  0x42 request, 0x35 claim) — callable for a block that is already loaded (guessed: untested).
- **The rest's world reset `0x1405F48C0` rebuilds the world without a load** (sure): it clears the state
  kept for unloaded blocks (characters, geometry, events), then over several frames re-creates every map
  character with the block-load creation path (`0x14050F220` states 1-5), **resets the character-sync
  tables** (`0x1404DE910`), refreshes geometry (`0x1406D2E40(.., 0x200)`) and restarts the "restart on
  rest" event scripts. Called by the grace, the fade warp (`0x140601E50`) and passing time. Character
  creation does not read the world type, so a reset after the switch should bring the characters back as
  copies waiting for the host's sync (guessed, consistent with the code).

## The design this points to

1. **Arrive.** If the guest is not in the host's area, it travels there first as itself (its own world, a
   solo-speed load — the same as a grace trip now). If it is already there, nothing loads.
2. **Switch.** The guest's game does the constructor's join setup by hand: world type 1, flag world mode
   1, the host's NG+ / lot, role and chr type, the home record (its current place, for going home).
3. **Blocks.** For each block it has loaded, `0x140CB1810` (claims + the host's block state), so the host
   owns them all, as it does on its own game.
4. **Rest on both games** ("as if a grace was touched"): the world reset on the host and on the guest at
   the same moment. Both come back fresh; the guest's characters are network copies of the host's.
5. **Session to Ingame.** The guest's session goes on as it does at the end of a join (TestNetStep builds
   the players; the fork's show/rebuild code already handles visibility).

Expected feel: the join is a fade like resting at a grace (about a second plus the respawn), instead of
a loading screen, when both are in the same place; when apart, a solo-speed trip and then that fade.

## What is not known yet (the risks)

1. **What moves the session from join (4) to Ingame (6).** The join's protocol steps may be driven by the
   guest's MoveMapStep finishing. If the session waits for a load, step 5 has to drive it by hand. Not
   traced. (This is the first question to answer.)
2. **Whether the host's block state (0x43) lands in a block that is already loaded.** The block gate only
   runs while a block loads; the 0x43 receiver `0x140C9AA60` was not traced for live blocks. With flags
   shared and a world reset after, what this would still miss is per-block object state that is not a
   flag (guessed: small).
3. **The guest's own world keeps running until the switch**: its event scripts and entities (the Melina
   event is an example of an own-world script). The reset restarts only "restart on rest" scripts.
4. **Whether the phantom look, draw state and party data follow** plain writes of chr type / role /
   "own world" (PlayerGameData +0x98 / +0xE5 / +0xE7), which the game writes during a load.
5. **Going home** would need the same in reverse (world type 0, flag mode 0, own NG+ / lot), or a normal
   trip home.
6. **Save safety.** The guest's save is written differently in a Remote world (the home record instead of
   the current place). A wrong flag mode during the switch could put the host's flags in the guest's own
   set. The fork's co-op saves are separate from the vanilla ones, which stay untouched either way.

## Stage 1 results (static, 2026-12-02): go

**The session never waits for a map load** (sure). Every writer of CSSessionManager+0x10 is a one-line
setter called by a load step or a packet handler; only protocols 1 and 2 have timers (30 s). For a join:
- 3 -> 4: `0x140CB29E0`, called from `0x1405F83A0` (the Lua `SummonReloadStart` / `ForceSummonReloadStart`);
  the InGameStep check at `0x140AFC085` then starts the MoveMapStep.
- 4 -> 5: `0x140CB2960` (sends 0x0A to the members still to build), from CreateDrawPlan `0x140AF6FD9`.
- 5 -> 6: `0x140CB2950`, from TexStabilizeWait `0x140AFB246`; that branch also sends the 0x2C item request
  and calls the player's vt+0x568 and two GameDataMan handlers.
- End of HorseWait: `0x140CB2420` -> `0x140CA1DD0` sends this game's player data (0x0B chr type, 0x08 base
  data, 0x0C, 0x0D) to every member; then `0x140CB2B30`.
- The host never looks at the guest's protocol. It answers 0x0A once it is in the world (`0x140C9EF40` ->
  `0x140CA1B40`: its 0x0B / 0x08 / 0x0C / 0x0D, character sync data, party info). Each game builds the
  other's character in TestNetStep (`0x140CB1AC0`) once its slot has 0x08, 0x0C and 0x0B (slot status
  0x0F); it retries every frame.
- Re-entry (protocol 7) is not a cheaper template: it has a 0x55 barrier and assumes filled slots.

**Loaded blocks can come under the host in place, in this order** (sure):
1. The world switch first (world type 1 `0x14067C1B0`, flag mode 1 `0x1405D20C0`): the host's block flags
   land in the set the flag mode picks, so a 0x43 arriving while the mode is still 0 would overwrite the
   guest's own world flags.
2. Per loaded block, in the same frame: the unload notice `0x140CB1880` then the load notice `0x140CB1810`
   (a solo block already has a ready tracker node, so the load notice alone does nothing; between the two,
   four character-sync functions see the block as untracked). This queues a release and a claim (0x35).
3. The host never gives a block away on a claim (only an unowned block goes to the claimer); its replies
   (0x43 types 0/1/2) bring the block's state. A node is ready once both flag parts arrived.
4. What lands live: the block flags (a full group overwrite), asset states (broken etc.), and kills of
   characters the host has dead. What does not: reviving characters, their HP / position / AI, the initial
   character-sync table (the 0x16 / 0x17 handshake covers it), pickups already spawned (guessed). The world
   reset re-creates respawnable characters from the map file and the host's sync then drives them.

## The in-place join recipe (to build, behind a live switch `instant_join`, off by default)

When `SummonReloadStart` runs (`0x1405F83A0`) and the guest stands in a block the host has loaded, near
the host:
1. **Skip the load:** the hook does not set protocol 4 and the MoveMapStep does not start.
2. **World switch:** world type 1; flag mode 1; the host's NG+ / random lot (`0x140257E80`); the join chr
   type (`0x140A61C80`) and role (PlayerGameData+0xE5 = GameMan+0xD88) — before step 3, since 0x0B
   carries the chr type; the home record (the current place, for going home; grace_watch's setters).
3. **Session:** `0x140CB2960` (protocol 5, 0x0A to the host); optionally the draw plan's look calls
   (`0x14065A7C0`, `0x14076F500`); `0x140CB2950` (protocol 6) with the 0x2C item request and the two
   GameDataMan handlers; `0x140CB2420` + `0x140CB2B30` (this game's player data to the host). TestNetStep
   then builds both players.
4. **Blocks:** for each loaded block, `0x140CB1880` + `0x140CB1810` in one frame; wait until every node is
   ready (`0x140C932A0`).
5. **Rest on both games:** the world reset `0x1405F48C0` on the guest, and on the host through the side
   channel, at the same moment.

Open risks for the prototype: the summon Lua script's steps after `SummonReloadStart`; the "network object
state 1" precondition on the host's answer for a player that already exists; the per-world snapshots
(only restored at a load); the guest's own-world event scripts that a reset does not restart; the
phantom look and draw state for a player that was not created by a load; going home (by a normal trip at
first). Each call's argument shapes still need checking against the game's own call sites as it is
built.

## Recommendation

Feasible enough to prototype, in stages behind live switches, each checked in a run before the next:

1. **Static (done, go):** see "Stage 1 results" above.
2. **Prototype A (blocks only):** while already joined, call `0x140CB1810` for a block the guest has
   loaded and watch (net_trace) whether the claim and the host's 0x43 come back and what they change.
3. **Prototype B (the switch):** with both players at the same grace, the guest switches in place instead
   of loading; then a world reset on both. Check characters, authority, flags, visibility.
4. **Going home** in place, or by a normal trip.

Each stage is a few hours of work and one run. The first stage costs nothing in the game and settles
whether the rest is worth doing.

## The prototype (built 2026-12-02, DLL 67a954df, NOT run yet)

`crates/unseamless-coop/src/instant_join.rs`, live switch `instant_join` (on; owner: no fallback). Hook
point: the entry of InGameStep's per-frame update `0x140AFBEB0` (the function that sees protocol 4 and
starts the join's MoveMapStep; the summon start `0x1405F83A0` and the protocol-4 setter are too short to
hook). On a guest (lobby Client) at protocol 4 in its own world, in that same frame:
1. the constructor's join setup by hand (call shapes from the game's call sites, notes `inworld-join-E.md`):
   SM+0x1E = 1; white role `0x14067BCF0(1)` if GameMan+0xD88 is 0 (the fork's driven join leaves it 0);
   world type `0x14067C1B0(1)`; PGD+0xE5 = role `0x14067A280()`; `0x140248280(PGD+0x2B0, 1)`; flag mode
   `0x1405D20C0(FM, 1)` (3 for join type -27), `0x1405D0610(FM)`, flag 2052 (`0x1405D3410`, 0 for co-op),
   `0x1405CEC10(FM)`; the host's NG+ / lot `0x140257E80()` (acts once packet 0x1E arrived); chr type
   `0x140A61B10()` (white phantom: PGD+0x98 = 1, GameMan+0xAC4 = 1). The snapshot `0x1405F4040` already ran
   in the summon start. No home record (a normal join writes none either).
2. the session: `0x140CB2960(SM)` (5, 0x0A to the host), `0x140CB2620(SM)` (the session chr type and
   Steam id on the live player: the guest's player came from a load with no members), the draw plan's
   phantom refresh `0x14065A7C0(player)` + `0x14076F500([0x143D72910])`, `0x140CB2950(SM)` (6),
   `0x140562D30()` (0x2C), `0x140CB2420(SM)` + `0x140CB2B30(SM)`. The update then finds protocol 6: no load.
3. next frame: every block of FieldArea's active areas (`0x14066AD90([[0x143D70268]+0x18], &vec)`) gets the
   unload then the load notice in one frame.
4. when every tracker node reads ready (or 10 s): progress kind 19 to the others (the host does a world
   reset on it), progress 18 "finished loading" (a load's 4069 would have shown this player on the
   others' games), and a world reset here (`[[0x143D6D228]+0xF4] = 1`, then `0x1405F48C0()`).
Every step is logged ("instant_join: ..."). Each called function's first bytes are checked at start;
any mismatch leaves joins loading as before.

## Run 42 (2026-12-02, DLL 11f43f7c; live): it works

Owner: "Check the logs for the instant join, it seemed to have worked". (Run 41's DLL 67a954df switched itself
off: session_probe's log hook had changed the summon start's bytes, which the module only checked and never
calls; the check list now holds only the functions it calls.)
- Guest, 05:08:08: the session reached WaitReloadWait (protocol 4) at .501; at .521 the module switched the
  world (world type 1, role 1, flag mode 1, chr type 1) and was in the host's world (protocol 6) **6.1 ms**
  later — the game's update then found protocol 6 and no load started. The 21 loaded blocks were handed to the
  host at .616 and all read ready **0.2 s** later; the guest's world reset ran at .789.
- Host: "has joined" at .567; the guest's character was built, shown by show_players at .675 (the module's
  "finished loading" word), and the host's world reset ran at .870 on the guest's word.
- **From the join starting to both games rested: about 0.35 s** (a normal join here: ~10 s of loading).
- Afterwards both games held the other player and the map characters in the same states as run 40's normal
  join (the partner ReadyForActivation / Remote; map characters Remote). No errors, no leave.
Not yet checked: what the owner saw (enemies, NPCs, both players' looks), travel and going home after an
instant join, a guest joining from somewhere else, a second join in the same session.
