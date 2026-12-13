> **Stale (build 13).** For the current state, build 28 (branch `build-28`), read
> [docs/plans/2026-12-11/HANDOFF.md](plans/2026-12-11/HANDOFF.md) first.

# Next test session (prepared 2026-12-02)

Build 13 (DLL bc200601, published 2026-12-02, PORT items 71-73: the door prompt is logged with its reason (door_watch), the follow offer is the game's own Yes/No dialog with the grace's name, the game's network thread ticks every 8 ms instead of 33, logging no longer costs the game thread, slow frames are counted). Test first: the host alone at the Stranded Graveyard exit door (does the prompt show?), then in a session. Build 12 (DLL 1a091653, published 2026-12-02 after the second two-PC run, PORT item 70: doors no longer shut again by stale flags, an instant join's start-up is not shared or written home, no summon motion on a guest's loads, the Steam link state is logged during joins). Before it: build 11 (c6a6dd7f, item 69). Everything a test needs is on by default; nothing to switch by hand. Off by
default: force_players_active, quick_tex_wait, quick_lod_wait and quick_old_map_release (both crashed the next
load, runs 46-47), reentry_reads_arrivals and reentry_reads_all (not the 15 s cause).

## What changed since the last run that worked (run 43)

| Change | Expect | Log lines |
|---|---|---|
| Door prompt (build 13) | Walk up to the Stranded Graveyard exit door alone, then in a session | `door_watch: #N event E slot S button B entity X: ...` and `door_watch: event E instructions ...` |
| Follow dialog (build 13) | "<name> fast-traveled to <grace>. / Would you like to follow?" with Yes / No; Yes follows | `travel: the follow dialog is on screen`, `answered Yes` |
| Smoother partner (build 13; first takes effect with PORT item 90) | No judder every ~4 s, from about 10 s after a join or a load | at Host / Client: `net: the session's network thread is reachable (thread manager 0x..., 33 ms per tick); ...`; about 10 s after the join's `instant_join: world reset (...)` line: `net: the session's network thread (0x...) now sleeps 8 ms per tick (was 33 ms): the session has been settled for 10 s` (33 ms again during every load of either player, 8 ms again about 10 s after it); `net: this game had N frame(s) of 25 ms or more` |
| Doors (build 12) | A door one player opens stays open on both games | no `applied map block flag 1800...` 20 s after; since PORT item 92: `... already on here` or `left on here — this game's own scripts set it N s ago` (before: `not applied — this game changed it in the last 90 s`) |
| World state (PORT item 92; the one-run proof of docs/plans/2026-12-04/02-world-state-drift.md) | Guest joins; the host opens a door; the guest picks up one ground treasure; the host rests, waits 10 s, rests again; a minute later the guest quits while still in the host's world, starts again and loads the same character | start-up: `the setter's 7 call sites read as expected`, `N of M item flags have ids the game's own flag list carries`; guest: `pickup flag F set in ... (... own save reads on)`, `following a world reset — cleared [..], kept [..]`, `after the world reset <host> has [..] on`; both: `world reset — C of W seen temp map flags ...`, `session over — held flags: ...`; guest's second start: `first load of a new run (in the load) — K of K flags written from co-op in run R still read as written` |
| No summon motion after a trip together (build 12) | The guest is just there after a grace trip, no golden arrival | guest: `this guest's load took the no-arrival-motion mark` |
| F10 home (build 12) | The guest arrives home alive | `back home — written: ...` lists every flag; few now |
| F9 join time (build 12) | Same as before (~5 s); measured | both: `game-p2p link: N ms after our link — ...` |
| The guest's 15 s wait on overlapping trips (the host's 0x52 lighting taken mid-load) | A guest trip right behind the host's loads like any other | `join_speed: a lighting change (N) taken during this guest's load — made instant`; TexStabilizeWait well under 1 s |
| Fades 0.1 s (fade-out, its sound fade, fade-in) | Harder cut to black around loads | `patched 'solo_rules: the map exit's fade-out 0.1 s` x3, sound x2, fade-in x1 |
| HorseWait capped at 300 ms | 0.2-0.7 s off each load; nearby characters finish appearing after the fade | `join_speed: HorseWait capped at 300 ms (...)` |
| F9 joins (guest) | "Press F9 to join the co-op session"; the join is instant | `auto-session: the connect key was pressed`, `instant_join: ...` |
| Torrent when loading in beside a rider | The rider is seen on the horse within a few seconds | rider: `its mount sent again for a game that just loaded`; loader: `horse_watch: ... summoning it here` |
| Graces found together reach the guest's own save | After leaving, the guest's own world has them | back home: `flag_sync: back home — wrote N of M world flags` |
| Boss runes while spectating go into the lost runes (host) | The host's bloodstain after a boss death holds them | `runes: +N ... while spectating: the death's rune drop takes them` |
| Cutscenes after a "send phantoms home" event | Story cutscenes keep reaching the guest | `an event sent all phantoms home ... cutscene-skip mark cleared` |
| Follow offers last 30 s and re-show | A missed prompt comes back | `travel:` lines |
| NPC look log fixed | One line per NPC with its SpEffects | `look of a non-player character ... SpEffects [...]`, `SpEffect N applied to entity E by ...` |
| The host's graces on the guest's map (rule 10) | A guest that has fewer graces sees the host's on the map in the host's world, its own only at home | host: `grace_map: sent this world's N lit graces`; guest: `grace_map: the host's graces are on this guest's map (... N graces only the host has)` |
| Resting at a host-only grace (rule 10) | That grace is the guest's at home too | `grace_map: this guest rested at / touched grace N ... now in its own world too` |
| Unique items to both (rule 1) | A treasure one picks up, the other gets ("... found an item — you got yours"); a boss's reward too | `items_both: picked up a treasure`, `gave this player lot`, `flag_sync: an item award on this guest rolls as a single player` |
| Guest's lost runes (rule 4) | A guest who dies drops its runes there; the host sees nothing; the guest picks them up | `patched 'solo_rules: a guest's death drops its runes'` x5 at start |
| Going home (rule 5) | F10 in a place the guest has a lit grace near at home: there; else its last grace | `grace_watch: trip home ... reachable`, `the trip home goes to grace N` |
| Endings / NG+ (rules 7, 8) | Not tested now (end game); the hook installs | `ending: the ending check hooked` |
| Pseudo-multiplayer (rule 6) | Walk up to one Tanith / Millicent sign in a session if one is near | `pseudo_multi: start ...` |
| Quest flags (rule 3) | Logged at each mode switch | `quest_watch: flag world mode ...` |
| Session items (rule 11) | Both players find "Co-op: Open World" and "Co-op: Join World" in their items (not consumed). Host: use it to open, again to close; guest: use it to join, again to leave | `session_items: goods row N stamped`, `gave goods N`, `goods N used by ... (local true ...)`, `the host item opens / closes this world`, `the guest item joins / leaves` |
| Story flags seen in the host's world (P3) | A story event seen together is done at home too | back home: `flag_sync: back home — wrote N of M world flags` |
| Host death (P10) | After the host dies and respawns, the guest's world resets with it | `solo_rules: the host respawned after its death` |

## Order

1. Both at one grace. Guest: wait for the F9 prompt, press F9 (instant join).
2. **Grace trips:** host travels, guest follows at once; then guest travels, host follows; then one each alone.
   Note any long load (the time of day helps me find it).
3. **Torrent:** host mounts in front of the guest; then the host rides, the guest travels to the host's grace
   (loads in beside a rider); then the other way round.
4. **NPCs:** the guest looks at Kale and, at night, Renna at the Church of Elleh (the look log names the cause).
5. **First fog boss (Margit)** if there is time: both go through the fog (risk A3); one dies (spectate, runes).
6. **Items:** host picks up one treasure the guest does not have (a ground item with a glow); then the guest picks up one.
   Both should get it.
7. **Lost runes:** the guest dies once on purpose (away from a boss), runs back and picks the runes up.
8. **Graces:** use a guest character with fewer graces; open its map in the host's world (host's graces shown), rest at
   a grace only the host had.
9. **Session items:** both check the items menu for the two co-op items. Guest: use "Co-op: Leave World"; then use
   "Co-op: Join World" to come back (the host's world is still open). Host: use "Co-op: Close World" (the guest goes
   home), then "Co-op: Open World" again, and the guest joins with its item (or F9).
10. Guest: F10 (leave), check it loads home (at that spot or its last grace) without a crash; its map shows its own
   graces plus the ones from step 8 and those found together.

## Afterwards (for me)

Read both logs: every "took" line over 1 s; the lighting-fix lines; HorseWait's readiness counters; the NPC
look and SpEffect lines diffed host vs guest by entity (names the ghost-look SpEffect); the condition log at
Margit's fog; any `UNHANDLED`. Then: the NPC look fix, risk A3, the quest design (quest_watch's group map), the pseudo-multiplayer team entry.
