# Test 2 (build 15): what the logs show, and the fix plan (2026-12-03)

The logs are both games' logs from the session (host 5 min 10 s, guest 5 min 18 s). The guest's clock runs about 19 s
ahead of the host's; times below are the host's unless marked. Saves: unchanged apart from GraphicsConfig.xml (which
the game rewrites). The host's game crashed again at quit (0xc0000374 after SteamAPI_Shutdown, as in test 1). It isn't
one of your notes; still unexplained, and not part of this plan.

No code until you've read this.

## Note 1: the guest could not open the door

**What happened.** The doors in the Chapel are common door scripts (event 90005620 for the two doors 10001570 and
10001575, and 90005632 for door 10001681). Each script first asks "is this my world?". Alone, the guest's game answered
yes. After the join it answered **no** (the guest is in the host's world), so the script ends there and there is never
an "Open" prompt. Build 12's `door_fog_own_world` gives the single-player answer to only three scripts (90005501,
90005881, 90005883); these doors aren't on that list.

**Fix 1.** Give the guest the single-player answer for the door and lever scripts seen asking in this test: 90005620,
90005621, 90005632, 90005510, 90005512, 90005570. Doors and levers already sync both ways (the ObjAct sync), so a door
the guest opens opens for the host too.

- Also log, once per event, every other script that asks "is this my world?" on the guest and has an action button.
  The next missing prompt is then named in the log.
- `door_watch` logs at most 8 lines per door, and the Chapel doors had used them up before the join. The counts now
  start over at each session change, so the next attempt is logged.
- Option (not my pick): a general rule instead of a list (every script with an action button gets "own world" on a
  guest). It covers more doors, but it could also reach a button meant only for the world's owner.

## Note 2: the host's HUD went to zero when the guest died

**What happened.** When the guest died, the host's game also called the start of the death sequence. Our death hold
(build 15) didn't check whose death it was, so the living host held "its" death.

- 4 s later it pointed the host's camera at the guest, who was dead. Our check for "alive" reads the death flag, and
  this game doesn't set that flag on other players' characters.
- The new HUD code then wrote the watched player's numbers (HP 0 / 522) into the host's HUD.
- 9 s in, the hold let go ("every other player is down"), and the host was back to normal.

The guest saw none of this because it was its own death.

**Fixes.**

- **2a.** The hold starts only when this game's own player is dead (HP 0). Any other call goes to the game untouched, as
  before build 15.
- **2b.** "Another player is alive" means HP above 0, not just "no death flag". This is used for spectating, for "every
  other player is down" and for the HUD in note 4.

## Note 3: at the host's Stranded Graveyard cutscene, the guest went to the main menu

**What happened (guest's log).**

1. The host lost the scripted Grafted Scion fight, and its game moved to the Stranded Graveyard (m18).
2. The dead guest's character moved along with it: its map changed from m10_01 (Chapel) to m18. That is our signal
   for the quiet release, which fired as intended (no "YOU DIED").
3. The quiet release then ran the guest's death step, which **reloads at the guest's own respawn point** in the host's
   world. The guest is a new character with no grace of its own, so the game chose the Chapel start. When the load
   began, the grace field read 0.
4. The guest loaded for 40 s and arrived alone in the Chapel, while the host was in m18.
5. The Chapel's own script (the one that sends a defeated player to the Stranded Graveyard) then played its cutscene
   on the guest's game. About 24 s later the guest's game left the session, and it went to the title.

So the release itself worked. The reload went to the wrong place, and the Chapel's script did the rest.

**Fixes.**

- **3a. A dead guest's reload goes to the host.** Before any reload of a held guest death (quiet or normal release),
  the guest's respawn is pointed at the host's grace.
  - The host's game sends its respawn grace (GameMan +0xB60) and its map block, on our side channel.
  - The guest's game sets the game's one-shot respawn override (GameMan +0xB64, which the game reads before the last
    grace) just before the death step.
  - This is also what "respawns near them" needs after a rest (test sheet item 6). Until now, a guest whose last grace
    is somewhere else would have reloaded there.
- **Research first, static analysis only.** Confirm the order in which the reload picks its destination (+0xB64, then
  +0xB60, then the map's default start). This test raises a question: the guest's +0xB60 read 18002020 (an m18 grace)
  a moment before the release, yet the load went to the Chapel. That has to be explained before 3a is written.
- **3b. Guard.** If the host has no grace in its current map, or the override can't be set, the guest stays
  spectating (no reload) until the host rests. The normal release then takes the host's new grace. It never reloads
  into a map the host isn't in.

## Note 4: no FP or stamina bars, and only the guest's own items, while spectating

**What happened.**

- **No gauges were sent.** The living game sends its gauges only while "another player is dead", and it checked that
  with the death flag, which isn't set on other players' characters (as in note 2). So the host never sent them; its
  side-channel traffic stayed at the usual heartbeat the whole time.
- **The fallback was wrong for FP and stamina.** The guest fell back to the host's character as the guest's game holds
  it. The HP was right (455 / 455), but this game doesn't hold other players' FP and stamina: maximum 1, stamina about
  -35. That is why those bars were missing.
- **Items:** not built yet. Build 15 changed the HP/FP/stamina bars only; the equipment and quick items were listed as
  a later step.

**Fixes.**

- **4a. The spectator asks.** While spectating, the dead player's game sends a small "watching you" message once a
  second. A game that receives one sends its gauges 4 times a second until the asks stop (2 s). The HP check from 2b
  remains as a backup trigger.
- **4b. No more invented FP and stamina.** Until the first message arrives, only HP is taken from the watched
  character. FP and stamina keep the last numbers that player's game sent, or stay unchanged if none came yet.
- **4c. Items (bottom left: right and left weapon, quick item, spell, pouch), research first.** Static analysis of
  where the HUD keeps those icons and counts (the fields are known, at CSFeMan +0xD0 onwards, but not yet mapped
  slot by slot).
  - Then the watched player's game sends its equipped item ids with the gauges, and the spectator's HUD shows them,
    the same way as the bars.
  - If the slots don't map cleanly, 4c moves to the next build, and I'll tell you before building.

## Order of work

1. Research: the reload's destination (3a) and the HUD item slots (4c). Notes go in the scratchpad, not the repo.
2. Fixes 2a and 2b, then 4a and 4b. They are small, and 2a removes the host-side effects at once.
3. Fix 1 (door list, the log of other asking scripts, door_watch counts).
4. Fix 3a with the 3b guard.
5. Fix 4c if the research supports it.
6. Tests, address check, a new test sheet (`docs/SEAMLESS-TEST-3.md`), and publish only with your yes.

Each change gets its own live switch, on by default, as before.

## Built (2026-12-03, untested in game)

You said "Build the fixes". What changed from the plan above:

- **3a works differently.** The research showed that a guest's death reload doesn't use the grace fields at all. It
  takes its map from a "home slot" the game records at a join (+0xB00), and our instant join never recorded one (it
  read 0xFFFFFFFF), so the load fell back to the save's own spot: the Chapel. Now, just before that reload, both home
  slots get the host's last safe spot (where the host last stood on solid ground), sent once a second while someone is
  dead. If the host is dead too, the guest goes to the host's grace. The 3b guard is as planned: a map move waits until
  the host's spot in the new map has arrived.
- **4c is only a log.** The bottom-left icons are rebuilt every frame from your own equipment and inventory; they
  aren't plain item ids that could be swapped. Showing the watched player's items would mean making that HUD step read
  the other player's character. That only works if your game holds the other player's quick items and spells. This
  build logs what it holds, once per watched player, so the next test shows whether that route works.
- The rest is as planned (1, 2a, 2b, 4a, 4b). New live switches, both on: `reload_at_host`, `more_doors_own_world`.
  The fixes to 2a, 2b, 4a and 4b sit under the existing `death_hold` / `spectate_hud` switches.

## 4c research result (2026-12-03, static analysis only)

The bottom-left items can be shown, but not by pointing the HUD at the other player's character.

- **What your game knows about the other player.** The game sends weapon and armour changes to the other players
  (packet 0x0C, sent on every equipment change), so your game holds their equipped weapons, kept current. It never
  sends spells, quick items, the pouch or the inventory. Your game has none of those for the other player.
- **Why "read the other player instead" fails.** The item block is built inside the same HUD step as the bars. Its
  weapon and quick-item slots take an index from the watched player and look it up in **your own** inventory. That
  would show the wrong item, or read garbage. The spell would be blank, and the pouch and arrows always stay yours.
- **The route that works:** after the HUD step, while spectating, rebuild only the item slots with the game's own
  builder for an item id and count, which needs no inventory.
  - **Weapons:** read from the other player's equipment as your game holds it (the game's own path for this case).
  - **Spell, quick item, pouch:** their ids and counts sent on our side channel with the bars, once a second.
- **Risk:** each slot holds game strings that have to be released the way the game releases them, otherwise memory
  leaks. That needs care, and a test.

**Built (2026-12-03, owner: "Yes build both"):** spectate_items.rs, switch `spectate_items`. Details in PORT item 81.

**No flicker (2026-12-03, owner: "Look into the flicker case and make sure can't happen").** The first build let the game
draw your own items into the four slots and then drew the watched player's over them, in the same frame. That was not
visible (the HUD reads the slots later in the frame), but it was two writes, and three other things could bring your own
items back for a frame: a late message, a missed read, and a busy lock in the "am I spectating" check. Now:

- Each slot is drawn **once** per frame, by the game's own call, with the watched player's item handed to it.
- What the slots show is kept for the watched player. A late message or a failed read keeps the last items. A weapon
  switch reaches the two sources at different times, so it can no longer swap which player's items are shown.
- The "am I spectating" check keeps its last answer when its lock is busy.
- Items are sent the moment they change, so a switch shows within about a quarter second.

The only changes left are real ones: the watched player switches an item, you watch someone else, or spectating ends.

**Only on change (2026-12-03, owner: "why not once when they die, and whenever the host switches the item it should
update").** How the game does it: the HUD redraws these four slots every frame from your own items, with no "changed?"
check. A one-time write would be gone the next frame, so the hand-off each frame stays, but it is now only a pointer
swap. Everything else happens once per change:

- The watched player's game reads its four items from its own HUD (the game already works them out each frame). It
  sends them once when someone starts watching, then only when one changes. Our side channel delivers reliably and
  in order, so nothing is repeated.
- The spectator's game builds the four items once per change and keeps them.
- HP, FP and stamina are sent when they change (at most 4 times a second) and once a second while unchanged. They
  change constantly in a fight, so they need that.

## The host's quit crash (0xc0000374), research result (2026-12-03, from the crash dumps)

**Not the mod's code, and not Steam:** the game crashes in its own exit cleanup, on the main thread, after WinMain has
returned.

- **What happens:** the cleanup closes the game's archive file devices. One device belongs to a game heap that was
  already destroyed, so the free goes to the wrong allocator, which reads garbage and stops the process. It is a
  teardown-order problem; nothing overwrote memory.
- **The dumps:** all five heap-failure dumps on this PC show the same thing (Nov 30 and four from Dec 2). The Nov 30
  one is from before our Steam shutdown hook existed.
  - It is intermittent: of 9 host sessions on Dec 2, 4 crashed and 5 closed normally.
  - The mod's own threads were idle and its co-op threads had already stopped.
- **The open question:** what leaves that device mounted with the mod loaded. The dumps don't hold enough memory to
  name the archive.
- **Fix (built 2026-12-03, switch `quit_no_crash`):** at exit, let the game skip deleting the file devices it still holds (the process is
  ending anyway, and the saves were written well before). Same byte checks as our other patches. A log of the device
  list at that point would also name the archive.
- **Does it matter?** The saves are fine (checked after each run). The crash costs only the clean exit, and the crash
  dump Windows writes.
