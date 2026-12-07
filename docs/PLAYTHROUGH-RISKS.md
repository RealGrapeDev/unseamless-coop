# Full-playthrough risk register (2026-12-02)

What is likely to break, drop the session, desync or soft-lock when two players play the whole game on this
fork, found before they get there. Read-only research on the 2.7.2.0 exe plus game knowledge; nothing here was
played. Labels: **static** (read in the exe), **inferred**, **game** (general game knowledge). Full working
notes in the session scratchpad (`risks-world.md`, `risks-player.md`). Fixed this session: marked **built**.

## The owner's model (2026-12-02)

"People should be able to play on a solo world, and join someone to help fight if they want, then go back into
their own world." "A unique item should go to both players ... It should be as if you are playing a single
player game, with another person also playing a single player, but together." So: two single-player games played
side by side; what happens while together counts in both; playing solo between sessions is normal.

## The owner's rules (2026-12-02, all settled)

1. **Unique items and rewards go to both players** (treasure, boss and event rewards: Great Runes, Talisman
   Pouch, bell bearings, Divine Tower items), with a per-character record of what each character already took
   (also in solo play) so nobody ends up with two or none.
2. **Progress done together counts in both worlds**: "I can start a brand new world, join someone to kill Godrick,
   go back to my world, and play normal solo game until I get to Godrick, he would already be dead." World
   changes (the Erdtree burning, Ashen Capital, the endings) happen in the guest's own world only if the guest
   was there for them. No catch-up of anything a player was not there for.
3. **Quests**: "If the guest and the host are at the same step while the guest is in the host world, they should
   be able to continue the quests together" — a quest step is shared only when both were at the same step.
4. **A guest's death**: its runes drop in the host's world, seen only by the guest, and it runs back for them as in
   single player; if it leaves with them on the ground, they lie at the same spot in its own world.
5. **Going home**: the guest appears where it was in the host's world if that spot is reachable in its own
   world; otherwise at its own last grace.
6. **Pseudo-multiplayer signs** (Tanith's letters, Millicent's signs, etc.): they appear and can be used in a
   session; the guest sees only the signs the host can see (not its own), and using one takes both players into
   that fight.
7. **Endings**: if the guest is in the host's world for the ending, the guest's world follows the host's ending;
   only if the guest was there.
8. **NG+**: "If the host decides to go into NG+ while the guest is there, then the guest follows the NG+ rule" — the
   guest's own world goes into NG+ with the host's, only if the guest was there.
9. Playing solo between sessions is normal.
10. **Graces are per player** (2026-12-02): "if the guest joins late, they should still see the hosts graces on the
    map, and when they leave it should go back to their own graces discovered on the map. Discovering the grace in the
    hosts world as the guest goes to their own world, and if the host discovers it while the guest is there, it
    discovers for the guest as well."
11. **Session items** (2026-12-02): an in-game item, as Seamless has, to open / close the world (host) and join /
    leave (guest).

## Where each rule stands (build 56238f79, nothing of it played)

| Rule | State |
|---|---|
| 1 Items to both | **Built**: guests roll lots as single players, treasure and event-reward copies, per-character ledger (item 62) |
| 2 Progress together | Built earlier (flag sync, own-world queue); world-change gating (burning, Ashen Capital) open |
| 3 Quests at the same step | Log built (item 64); the design waits for that log |
| 4 Guest's lost runes | **Built** (item 61) |
| 5 Going home | **Built** (item 63) |
| 6 Pseudo-multiplayer | Return trip and logs built (item 59); the team entry waits for that log |
| 7 / 8 Endings, NG+ | **Built** (item 60) |
| 10 Graces per player | **Built** (item 65): the host's graces on the guest's map while there, its own map at home; discoveries and rests reach its own save |
| 11 Session items | Built (build 211afd7a, NOT run): two reused goods rows, use hook, give once (PORT item 68) |

## Earlier decision list (superseded by the rules above)



1. **Loot — settled: a unique item goes to both players.** Today a unique pickup (Golden Seeds, Sacred Tears, talismans, keys, medallion halves, maps) is
   first come: when the host takes it, it is gone from the host's world and the guest's copy goes on its next
   block sync; a guest's own pickup lands in the per-world flag set, so it would reappear after every guest
   reload (a dupe) and still be there in its own world. The owner's rule is "loot per player". Options: copy every
   unique lot to the other player (as NPC gifts are copied) and queue its flag for their own world; or keep
   host-world loot flags out of the guest and keep a per-character ledger.
2. **Event and boss rewards other than remembrances** (Great Runes, the Talisman Pouch, boss bell bearings and
   talismans, Divine Tower swaps, medallions): only remembrances are copied now. Copy every event-awarded lot to
   the other player, deduplicated by lot flag?
3. **Does a guest drop runes when it dies?** The game never makes a white phantom drop runes (static: the drop's
   chr-type mask 0xCC1E003C at `0x1405A938B`), so a guest never loses any. The owner's earlier rule spoke of
   picking up "your own lost runes"; if the guest should lose them, the fork calls the drop `0x1405961D0` itself.
4. **Pseudo-multiplayer quests** (Tanith's letters: Istvan, Rileigh, Juno; Millicent's gold and red signs): the
   host sees these signs because its world answers "single player", and using one starts a pseudo-world join
   while it hosts a session; the fork's go-home skip would then keep it from coming back. Until it is handled:
   leave the session (F10) for these, do the quest, join again.
5. **Ending and NG+.** The ending follows the host; the guest's save would get the ending's world flags without
   its own cycle change. Rule for now: leave the session before the final ending choice.
6. **Playing solo between sessions — settled: allowed and normal.** The worlds will be at different points; the
   rules below have to handle that (no catch-up of what a player did not take part in).
7. **The DLC** needs both players to own it (the ownership flag is never shared).

## Session drops and soft-locks (highest first)

| # | Risk | When | Status |
|---|---|---|---|
| A1 | Pseudo-multiplayer signs (rule 6) | Mid/late game | Signs are refused in a session by the game itself; the fight's return trip is no longer skipped; logs built (item 59) |
| A2 | "Send all phantoms home" events silence the host's cutscenes for the rest of the session (member +0xEE, static) | Story moments | **Built** (marks cleared after the handler) |
| A3 | Boss fog walls for the guest: the guest answers "not a client, no phantoms", so fog scripts may take neither branch (can't enter, or its own copy of the fight) | Every fog boss; first test Margit | Open — the condition log at Margit's fog shows it |
| A4 | Story warps the partner must follow (Melina to the Roundtable, Forge to Farum Azula, the ending, sending gates, trap chests, coffins) | Throughout | **Built**: offers stay 30 s and re-show; still to do: auto-follow cutscene warps (`0x1405FEB26`) and TriggerAreaReload |
| A5 | Endings / credits / NG+ (rules 7, 8) | End | **Built** (item 60): the host's request is held, the session closes, the guest follows at home |
| A6 | The network drop during long black screens (run 33's Melina scene, connection state 0) | Big cutscenes | Open — net_watch at the next Melina scene |
| A7 | Roundtable Hold (m11_10) map-level gates | Hour 1+ | Open — condition log on the first visit |
| P6 | The guest's saved place in a world that is behind (loading solo into a live boss arena, past a shut gate) | After any session | **Built** (item 63): the spot only if its block's nearest grace is lit at home, else the last grace |
| P3 | Graces found in a session never reached the guest's own save (groups 60-99 live in the per-world flag set, static) | Every session | **Built** (queued for the guest's own world) |

## Desyncs

| # | Risk | Status |
|---|---|---|
| B1 | Flags of 8+ digits are shared "on only": NPC state groups (set one, clear the rest) end with two states on — NPCs doubled, missing or stuck (Patches, Boc, Blaidd, Fia, Millicent, Nepheli, Ranni) | Built, not tested: NPC steps shared whole, same-step rule for NPC blocks, the guest's own world too (item 88, switch `npc_steps`) |
| B2 / P2 | Great Runes and other boss/event rewards (rule 1) | **Built** (item 62): event-script lots copied, ledger-deduplicated |
| B3 | Quest items given by event scripts reach only one player | Open — list them from the logs |
| B4 | Shared chest/lever flags fire the partner's events (trap chests teleport the partner) | Open — watch the first trap chest |
| B5 | In-map boss phase warps (Rennala phase 2): each game moves only its own player | Open — test Rennala early |
| B6 | NPC summon signs (golden): the map scripts place them only in the player's own world, so a session guest sees and touches none, as a vanilla phantom (corrected 2026-12-06: not item 59's ceremony `0x1409FC780`); the host summons as in vanilla. Spirit ashes: handled (item 87) | Open — probe built (item 115, `sign_watch`); the guest seeing and touching the host's signs is planned for build 23 |
| B7 | Items with multiplayer bits (Pureblood Knight's Medal...) unusable in a session | **Built** (item 87): medal, lifts, Great Runes, drops, spells; NPC signs are B6 / item 115 (corrected 2026-12-06: not item 59) |
| P4 | Story flags shared both ways from mismatched states (Frenzied Flame, Ranni's ring, Dung Eater, Volcano Manor) | **Built** (item 85): main-story flags (0-999) go host -> guest only; NPC quest choices are held by the same-step rule |
| P5 | Boss runes while spectating were lost (added to the previous bloodstain, which the death's drop then replaced) | **Built** (credited as usual; the drop takes them; guests drop runes too now, item 61) |
| P7 | The catch-up files are per install, not per character; "off" states are never queued | Open |
| P8 | The instant join skips the game's queued-flag replay `0x1405CEB90` (ceremony only) and the NG+ swap needs packet 0x1E | Low for a fresh NG0 pair |
| P9 | A crash or Alt-F4 loses per-world flags since the last autosave | **Built** (item 84): written into the guest's own world when they happen; the autosave carrying them is inferred, not tested |
| P10 | A host death reloads the host's world but the guest's copy is not reset | Open — bump the reset count on the host's death reload |
| P11 | The guest's own first-Melina / Roundtable events firing on its rests in the host's world (run 33's black screen) | Open — test the guest's first rest after the host's accord |
| P13 | Phantom stats: SpEffect 4271 is removed for both; flask rules for phantoms; the guest's own riding (env 316, `0x140412DDE`, not patched) | Checked (item 87): all handled (env 316 patched at `0x140412DE6`) |
| P15 | Copied hand-in quest items (Seluvis's potions, Rya's necklace, Irina's letter, Thops's key, Boc's needle) — a second hand-in picks another branch | Hand-in-as-gift bug fixed (item 86); hand-ins together built, not tested (item 88, switch `handins_together`) |

## Cosmetic

Boss music and banners on the guest; network messages 0x105 / 0x109 / 0x111; NPC ghost look on the guest (logs
built to name the SpEffect, docs/PORT-2.7.2.0.md item 56); Torrent invisible when loading in beside a rider
(**built**, item 53).
