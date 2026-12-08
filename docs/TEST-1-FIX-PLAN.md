# Seamless test 1: what the logs show, and the fix plan (2026-12-03)

The test: two PCs, two new characters, build 14 ("single-player feel", spirit sharing, instant leave). The host played
on this PC, the guest on the second PC. Logs: `dist/session-logs/2026-12-03-00-23-42_Host_…` and
`…-00-21-34_Partner_…`. The guest's clock runs about 19 s ahead of the host's.

Labels: **seen in a log**, **read in code** (our code or the game's), **guess**. Nothing in this plan is built yet.

Your normal saves on this PC are unchanged. Only `GraphicsConfig.xml` differs from the baseline: the game rewrites
that settings file itself when it starts.

## What happened, note by note

### Note 3: the guest crashed when the host rested (our bug)

**Seen in a log:** the guest's game crashed in our DLL (`unseamless_coop.dll+0x95691`, a read of address `0x1e538`)
0.4 s after it started the respawn reload that the host's rest triggered.

**Read in code:** the new spirit-sharing code (`spirit_share.rs`, `own_handles`) reads two fields of the game's
character manager **before** it checks that the manager exists. During a reload the manager is briefly gone, so the
read lands on address `0 + 0x1e538`. Our read guard only catches addresses below `0x10000`, and `0x1e538` is above it,
so the read went through and crashed.

One more spot has the same pattern: a log line in `join_speed.rs` reads three managers with large offsets. It has not
crashed so far, but it can.

**Fix:**
- Check each manager pointer before adding an offset (both files).
- Add a helper that reads "field X of object Y" and returns nothing when Y is missing, so new code can't repeat this
  mistake.

### Note 1: the guest's pickup gave the host the item too

**Seen in a log:**
1. The guest picked up a treasure (flag 60210).
2. The host's game got a copy at once ("test3 found an item — you got yours").
3. When the host then went to the same item on the ground, our code refused the pickup: "You already have this item".

**Read in code:** this is the "unique items go to both players" rule from 2026-12-02 (`items_both.rs`). It hands every
other player a copy the moment one player picks something up.

**Fix (as you described):** no copies for map pickups. Each player picks up their own:
- The guest's pickup gives the item to the guest only. It stays on the ground for the host.
- The host picks it up normally.
- Each character's ledger (what it has taken) stays, so the item won't show again in that character's own world.

**To check in the next test:** after the **host** picks something up, it should still lie on the **guest's** ground
until the guest takes it. Our flag sync never shares pickups (read in code). Whether the game itself removes it on
the guest's screen has not been seen yet.

### Note 5: no "<player> received this item" messages

**Seen in a log:** "test3 received a reward — you got yours" was shown on the guest after the host got the Stranded
Graveyard reward (lot 2000).

**Read in code:** the game's own "item received" popup already appears for the copy, because we hand the item over
with the game's own award call. The extra line is ours. We show four messages like it:
- "found an item — you got yours"
- "received a reward — you got yours"
- "received an item from an NPC — you got a copy"
- "got a remembrance — you received your own copy"

**Fix:**
- Rewards, NPC gifts and remembrances still reach both players.
- They arrive quietly with only the game's own popup, as in single player.
- All four of our item messages are removed. "You already have this item" goes too, because map pickups are no longer
  copied.
- The other messages stay: "discovered <place>", "your world caught up". (Build 25, docs/plans/2026-12-08/09: the boss
  text "defeated a great enemy" is gone, the game's own felled banner covers it; "discovered <place>" only for a far
  partner, a near one gets the game's banner.)

### Notes 2 and 7: death, spectating and the Grafted Scion

See the "Death" section below.

**Seen in a log:**
1. The guest died in the Grafted Scion fight (guest 00:17:52). Our boss rule held its respawn and started spectating.
   The hold sits at a late step of the game's death sequence, so "YOU DIED" and the fade had already played (read in
   code; this matches note 2).
2. The host "lost" by script (host 00:18:28): the game's event played the Grafted Scion cutscene, then the Stranded
   Graveyard arrival cutscene.
3. Both cutscenes played on the guest too. Its dead player was carried to the Stranded Graveyard with the host.
4. But the guest stayed dead and held: no boss was defeated, so nothing released it. This is the "stuck spectating" in
   note 2.
5. It was released only when the host rested at a grace (00:21:13). That release started the guest's respawn reload,
   which crashed (note 3).

### Note 4: spectating should show the watched player's HP, FP, stamina and items

Today spectating only moves the camera. See "Spectator HUD" below.

### Note 6: after the crash, the rejoin spawned the guest at the Chapel and it fell into the void

**Seen in a log (host's side only):**
- The host published its spot in the Stranded Graveyard (block m18).
- The guest's game found the host, but the join's handshake never finished. The host gave up after 20 s.

The guest's own log for that second start **has not arrived**. The launcher uploads it when the game closes through
it, so the guest's game was probably still open, or was closed some other way.

**Guess (two candidates, the log decides):**
1. At the crash the guest was half-way through a reload. Its save may hold the Stranded Graveyard **position** with the
   Chapel **map**, which puts it outside the Chapel's floor.
2. The host's story flags reached the guest's own world, and its saved spot is in the Chapel. The Chapel may not
   behave normally once the game believes the tutorial is over.

The guest's log of that second start never arrived, and we're not chasing it (owner's call).

**Plan:**
- No separate change for note 6 this round. The note 3 fix removes the crash in the middle of a reload, which is the
  likely cause (candidate 1).
- The next test sheet asks for one check: after any death or rest in the host's world, the guest quits and reloads
  alone, and lands on solid ground.

### The host crashed on quit

**Seen in a log:** `0xc0000374` (heap corruption) right after the quit, the fifth time overall. The cause is still
unknown.

**Read in the crash dump:**
- The heap check fired in the game's own code on the main thread.
- Our DLL was still loaded, but it is not on that thread's stack.
- The dump can't show who damaged the heap; only a run with Windows' page-heap checking could catch that.

**Plan:** not part of this round. It only happens on quit, after saving.

## Spectator HUD (note 4)

Goal: while spectating, the game's own bars at the top left show the **watched** player's HP, FP and stamina. Our
imgui overlay stays off; it crashes on some PCs.

**Read in code (static analysis of 2.7.2.0):**
- Each frame the HUD's update (`0x140772F00`) first calls a gauge-fill function (`0x140773DB0`). That function copies
  the local player's HP, FP and stamina, current and max, into the HUD's own copy (`CSFeMan` +0x84 … +0xB8).
- Right after that, the HUD reads that copy.
- The local player's own values are never written by any of this: only the HUD's copy is.
- Nothing in that code hides the bars when the player is dead. A per-frame visibility byte (`CSFeMan+0x82C1`) that the
  game never writes can force the HUD on.

**Plan:**
1. **Partner's numbers over our own channel.** Each game sends its own player's HP, FP and stamina (current and max)
   to the others about 10 times a second. These values come from the sender's own game, so they are exact.
   - Whether the game itself keeps another player's FP and stamina up to date is unknown. HP is.
   - Our own message avoids relying on that.
2. **Hook the gauge fill** (byte-checked, its own live switch `spectate_hud`). The original runs first. While this
   player is spectating, we then overwrite the HUD's copy with the watched player's numbers. Otherwise nothing changes.
3. **Bars stay visible while spectating.** Use the visibility byte only if a live test shows the HUD hidden while
   dead.
4. **Items (second step, after the bars work):**
   - The same fill function also fills the weapon, spell and quick-item icons from the local player's equipment.
   - Which slot is which is not mapped yet.
   - Showing the partner's equipment means sending its equipped item ids over our channel and writing those slots too.
   - Research first, then build. Not in this round unless the bars go smoothly.

**Risk:** low. This only changes what the HUD shows for one frame at a time, and only while spectating.

## Death (notes 2 and 7): hold everything until all players are down

**Owner's answer (2026-12-03), built this way:** "id like the player death animation to play out for them still so it
doesnt instantly go to spectating. It should still hold the You Died until someone touches a grace", then "the you
died shouldnt show for the new host game moves script. it should only show when someone touches a grace, or when the
boss is defeated."

What was built:
- The death animation plays; spectating starts when the game itself ends the death animation (its YOU DIED moment,
  the death sequence's first step), on the next frame (build 21, live switch `spectate_at_death_end`; off: 4 s after
  that moment, as built here and through build 20).
- **"YOU DIED" and the usual respawn** run when a living player rests at a grace or the boss is defeated. They also run
  when every other player is down, the session ends, or after 15 minutes.
- **No "YOU DIED"** when the host's world moves on by script: the held player comes back with a respawn load and no
  banner.

Owner: "for death, we should hold the You Died, and the whole death process until all the players die. That way if
there is an event like the Grafted Scion that doesn't actually kill you, we can run the same events that the host runs
to sync it together."

### What the game does (static analysis of 2.7.2.0, read in code unless marked)

- A player's death is noticed by an event watcher. It calls the death sequence's **first step** (`0x14059FB20`), and
  keeps calling it while the player stays dead.
- That first step is what asks for "YOU DIED" (a request to the HUD; that it is the banner is a strong guess). It also
  starts the rest of the chain:
  - **host/solo:** on-death event → … → the step we hold today (`0x1405A8590`) → fade → respawn load;
  - **guest:** its own chain ending in `0x1405A9330`.
- **Today's hold sits near the end of that chain.** That is why the whole "YOU DIED" played before spectating (seen in
  a log: 13.6 s between the death and the hold).
- **If we skip the first step, everything waits:** no banner, no on-death events, no fade, no load. The death
  animation, the 0 HP and the camera still happen; they are not part of this chain.
- There is **no "revive in place"** in the game. Every way back from death is a respawn load. The game refills HP, FP
  and stamina during that load.
- **Grafted Scion (seen in a log):**
  - The host never died: the event gave it an HP floor (SpEffect 4290) and then played the scripted loss.
  - On the guest's game the same event gave that floor to the **host's** character (entity 10002), not to the guest's
    own (guess: the event names one player, and on a guest that resolves to the host). So the guest really died.

### The plan

1. **Hold at the first step.** It holds every death in a session while at least one other player is alive, and
   replaces the late hold:
   - no "YOU DIED", no fade;
   - straight to spectating a living player, with that player's bars on the HUD (see "Spectator HUD").

   This covers deaths outside boss fights too, as you described: you spectate until something below brings you back.
2. **Back into the game** (the respawn load near the living players, without the banner). Our code runs the later
   steps of the chain directly, and keeps the first step held until the load. Any of these brings a held player back:
   - a living player rests at a grace (works today);
   - the boss is defeated (works today);
   - **the host's world moves on by script** while you are held (new): a cutscene or map change that the host's game
     sends, such as the Grafted Scion's arrival in the Stranded Graveyard. The held player then loads in where the
     host is.
3. **Everyone down:** when the last living player dies, every held player is released through the **normal** death,
   with "YOU DIED", the fade and the respawn at the grace, together.
4. **Scripted "deaths" like the Grafted Scion:**
   - Step 2 covers what you saw: the guest follows the host into the Stranded Graveyard instead of being stuck.
   - Better still, the guest shouldn't die there at all. When the host's game gives its player one of these scripted HP
     floors, the guest's own player gets the same one. Research first: which event and effect, and how to mirror it
     safely. Its own switch.
5. **Lost runes:** unchanged. A held player's runes drop when its death finally runs, as today.

**Risks:**
- Skipping the first step every frame is new. The game calls it again while the player is dead, so the hold is just
  "don't run it". A mistake here could leave a player stuck dead, so everything stays behind a switch, and a long-hold
  timeout falls back to the normal death (today 15 min; for non-boss deaths I'd use 5 min).
- Releasing by calling the later steps directly is how today's release works. The difference is that the banner step
  is skipped.

## Order of work (built 2026-12-03, untested in game)

1. Crash fix (note 3) and the safe field reads. Small, first.
2. Items: per-player pickups and no item messages (notes 1 and 5).
3. Death hold at the first step, release paths, "everyone down" (notes 2 and 7).
4. Spectator HUD bars (note 4), then equipment as a second step.
5. Grafted Scion HP-floor mirroring (research, then build).

Each piece gets its own live switch (ON by default), tests and the address checks. Then one build and one test sheet
for all of it, published to the friend only after you say yes.
