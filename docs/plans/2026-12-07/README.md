# Combat Timing Plan, 2026-12-07 (Build 24, after the fix batch)

**Fitted 2026-12-07 after the fix plan `docs/plans/2026-12-07c/`** (build 23's first normal playthrough): build 24 is
that fix batch (its specs 01-11) first, then this combat batch on top of it, in the same build. This plan was written
for build 23 and was not built there; its numbers now follow the fix batch's last: live switches 180-184 (after
`os_query_budget`, 179), stamps `[defaults 2026-12-07s]`-`v` (after `r`), PORT items 137-141 (after 136); progress
kinds 48-50 unchanged (the fix batch uses 51-61). "Build 23" below, where it meant this batch, now reads "build 24"; an
older peer (no combat hello) is "a build 23 peer" (build 23 or older). Where the two plans meet (hooks, files, message
kinds, the boss's target, the order of the merge) see "Fitting After the Fix Batch" below. Facts about our code were
re-checked against build 23 (16c8ac9) with nothing of build 24 in it.

Owner, after build 21's live session (test 7: host = the owner, guest = a friend on another PC):

- "The guest claimed they had to parry earlier than normal to get the timing off. They claimed the ping seemed more
  noticeable compared to playing on regular Seamless Coop. I noticed when they got hit it was significantly more
  delayed than playing on Seamless Coop."
- "Is it possible to have it have virtually zero delay? The guest's own client could see if the parry landed, dodge
  landed, hit landed and have that sent to the host. That way the guest could experience zero delay in their own
  inputs." Approved: "Yes, research now" (research and a written plan for build 23; no code now; now built in build 24,
  after the fix batch).
- "I guess when I say the guest, could each player handle their own hits and send it to eachother rather than the
  guest handles it all?"

**Revised 2026-12-07 to the owner's rulings** (section "The Owner's Rulings" below): the parrier's game decides a parry
and the enemy's owner applies it, built in build 24 (after the fix batch), with no timing window; no trials, no rows, no
toggles of any kind; every new switch ships on and stays in the file only as a rollback lever that a patch flips.

So the target design is **symmetric**: every player's own game decides what happens to its own character (the hits
it takes, its dodges and i-frames, its guards and its parries, judged on what that player sees) and tells the other
games; and every player's own game decides what its own attacks do to enemies, with the enemy's owner applying it.

Where this plan came from: three researchers (a static read of the game's combat code, a static read of its network
messages, the two logs of the last session, our own code, and outside sources), then a judge who re-read the key
places in the 2.7.2.0 executable himself (read-only), re-counted the messages per minute in both logs, and ranked the
designs; then two critics, whose static reads this plan re-checked from their listings (marked "static, a critique").
Their write-ups and listings stayed in the session scratchpad (not kept in the repo; every fact the specs use is
restated here in words and addresses). This plan adds a few static reads of its own (marked "static, this plan").
**Nothing in these specs has been built or run in the game.**

Evidence labels: **live** = the last session's logs; **static** = read in the 2.7.2.0 executable or our code;
**outside** = web or community sources (listed under "Sources" at the end); **inferred** = worked out from those.

Logs: host `run/unseamless-coop/logs/unseamless_coop-1796602075-21820.log` (H), guest
`dist/session-logs/2026-12-07-00-36-32_Partner_<id>/logs/unseamless_coop-1796602088-24304.log` (G). The guest's clock
read about 13.2 s ahead of the host's. Build 22 (published, f5bfbff) added the shared clock (its spec 04 B2) and the
hit and animation stamps (B3) that the next session's logs will carry.

## The Short Answer

**Yes for most of it, and most of it is already how the game works.** ELDEN RING's own co-op code is already
symmetric for the damage part of hits:

| what | which game decides it today | delay the player feels on its own input | label |
| --- | --- | --- | --- |
| an enemy's hit on you, your dodge (i-frames), your guard (the damage you take or block) | **your own game**, against your own copy of the enemy; nothing is sent | none | static, verified; live |
| the damage of your hit on an enemy | **your own game**; it shows at once on your copy and goes out as message 0x0F to **every** game; each applies it, and the enemy's owner's copy is the real one | none | static, verified; live |
| the enemy's reaction to your guard (guard recoil, a deflect) | probably the enemy's owner, from its own late copy of you, like the parry (the attacker-side on-hit callback is not traced) | unknown; probably like the parry | inferred |
| the enemy's stagger or stance break from your hits, and the critical after a stance break | poise damage travels as 0x57 (and in 0x0F); which game decides the break is not traced | unknown | inferred |
| backstabs and ripostes (throws) | the thrower's game starts them against its copy and sends 0x12 to all; what the owner's real enemy must be doing for it to hold is not traced | unknown | static (the researchers), inferred |
| your parry: you take no damage | **your own game** | none | static, verified |
| your parry: **the enemy is staggered** (and so the riposte) | **the enemy's owner** (the host for bosses), from its own late copy of you; nobody sends a parry | **about 135-180 ms early** you must press | mechanism static, verified; size inferred |

So the guest already decides the damage it takes, its dodges, its guards and the damage it deals with zero input
delay. What the game leaves to the enemy's owner is how the **enemy reacts**: certainly the parried stagger, and
probably guard recoil, stance breaks and the throws that follow them (spec 01 traces those). The parry is **the likely
cause of "had to parry earlier"** (the mechanism is static; the size is inferred).

A prediction that follows from the victim-side rule (inferred): in vanilla an early parry often means **"hit and boss
parried"**. The guest presses early so that the host's boss is parried; its own parry is then usually over by the time
its late copy's swing arrives, so the guest's own game decides the hit on itself (row 1): it takes the damage, and the
boss staggers anyway on the host.

**What build 24 does about the parry: the parrier's game decides, the enemy's owner applies (spec 05, built in build
24).** When your own game parries its copy of an enemy that another game runs, that verdict is final: your game judged
the parry against what you saw. It tells the enemy's owner at once over the game's own link (a small message of our
own, not the 100 ms side channel), and the owner puts its real enemy into the parried stagger when the message
arrives. There is **no timing window**: no "was the enemy parryable within N ms", no "same attack only", no age limit.
The owner refuses a claim only where a stagger is impossible or would break the game (the enemy gone or dead, in a
scripted phase change, in a throw, already in its parried stagger, a load), each named and justified in spec 05. A
claim lost on the network is resent until the owner answers, so a lost copy makes the stagger later, never lost. The
game's own damage record cannot carry a parry (static, a critique, re-checked by this plan: its writer copies none of
the parry's bytes), so the owner makes the parry hit itself on its own enemy (route (ii)). The game's parry block is
not one call: it runs six steps, three on the parrier's side and three on the parried side (static, a critique,
re-checked by this plan; spec 05 lists them). Route (ii) replays **the parried side's steps** on the owner, in the
block's order: it builds the parry damage struct with the game's own constructor, requests the parried reaction (only
if slot 7 alone does not), calls the enemy's damage module slot 7 with the owner's copy of the parrier, sets the
enemy's parry latch as the block does, and runs the game's destructor. It never runs the block's "is the enemy
parryable now, at this angle" test, which would be a timing check against the owner's late copy. **The owner's message
("Shouldn't the guests game be able to check if its a successful parry and just tell the host?") is the approval of
exactly these steps, for this purpose only**; any other call or write needs its own approval; the exact list is
recorded in spec 05 and PORT item 141 once its research settles it. Spec 05 starts with mandatory read-only research
(the struct and the reaction request, the carrier, the apply and send points, apply-once, ripostes, the state reads,
the game's own guards, the link); if that research shows the stagger cannot be applied safely, spec 05 stops and is
reported (no workaround), build 24 ships with parries as today, and spec 04's claim logging still runs.

Two things the owner should know as host:
- **What you see as host (your friend getting hit about 140-190 ms after the swing on your screen) does not change in
  build 24.** Only running the guest's enemies ahead (design D) would shorten it, and that is not planned.
- **A boss your friend parried staggers on your screen about one network delay after the parry**, together with the
  friend's parry animation; its swing may seem to pass through your friend first. Accepted by the owner (ruling 4). If
  that swing already hit you, your spirit ash or an NPC summon before the claim arrived, both stand (ruling 2).

Three things the owner should know as guest (or for whoever parries an enemy the other game runs):
- **A parry on your own timing counts.** Your screen shows the parry and the stagger at once; the real boss follows
  about one network delay later.
- **A refused or lost claim looks exactly like today's failure.** If the host's game refuses the claim (the boss
  already dead, in a scripted phase change, in a throw, a load on the host, an enemy the host does not run), or the
  link is down for more than 3 s, you still take no damage and your screen still shows the stagger, but the real boss
  carries on and your copy of it snaps back into its next move, as in builds 22 and 23.
- **Your copy of the boss may hitch** about one round trip into each stagger, when the host's stagger start reaches your
  game (spec 05 research 5a sizes it; README D4: you chose to test it with the hitch). And **ripostes are not yet sure**
  (inferred, pending spec 05 research 5b): if the host's boss refuses your riposte, your screen plays your riposte, its
  damage probably still lands (as an ordinary hit), but the host's boss is not thrown and your copy of it snaps back to
  the host's boss; the host sees you swing at a boss that stays on its feet or keeps staggering. Making the host accept
  your riposte would be a later build (ruling 6).

## Where the Guest's Delay Comes From Today

Live link numbers (build 22 spec 04, high confidence): game-link **minimum** round trip about 76 ms (38 ms each way);
one way 59 ms host to guest and 74 ms guest to host (medians, so a median round trip of about 133 ms) at our 8 ms
network tick; nothing queued or relayed; unreliable sends. Our transport adds nothing measurable; `quick_net_tick`
already takes 25-40 ms off each way (live).

| piece | size | confidence |
| --- | --- | --- |
| one way, host to guest | 59 ms p50 (minimum about 38 ms) | live, high |
| one way, guest to host | 74 ms p50 (minimum about 38 ms) | live, high |
| the enemy's position sync 0x04 waits for the game's own 67 ms timer, polled once a frame: sent every 83 ms | 0-83 ms, mean about 42 ms | live + static, high |
| the guest's copy smooths the enemy's position | not measured | unknown |
| an enemy's swing starts on the guest's copy (probably event messages 0x46/0x47, not the timer) | about 65-100 ms after the host | inferred, medium |
| **age of the enemy the guest sees** (position) | **about 100-160 ms, more with smoothing** | inferred, medium |
| **how early the guest must parry for the host's real enemy to be staggered** (today) | **about 135-180 ms (8-11 frames at 60 fps), at least about 100 ms** | inferred, medium |
| **with spec 05: a guest parry's claim, sent at once, reaches the host after the host's own view of that swing's parry moment by** | **about 140-175 ms at the median one way (the swing's lag on the copy 65-100 ms + guest to host 74 ms), up to about 195 ms with jitter and frame ticks**: this is how late the host sees the stagger, not a limit on the claim | inferred, medium |
| **when the host sees the guest get hit**, after the host saw the swing | **about 140-190 ms** | inferred, medium |
| our side channel (the mod's own messages) | polled every 100 ms: unusable for combat results | static, high |

Why the parry: the guest's own game parries its copy of the enemy at once (the guest takes no damage and sees the
stagger start), but no message tells the host. The host's real enemy is parried only if, on the host, the enemy's
real swing meets the parry of the host's copy of the guest, which shows the guest's press about one way later. So the
guest has to press early by both trips plus the smoothing on both sides. Pressed on its own timing, the guest gets a
parry on its own screen, takes no damage, and then sees the boss carry on (its copy follows the host again): no real
stagger, no riposte. A community report of exactly that on a boss fits (outside, low trust). Spec 05 closes exactly
this gap.

Why the hit looks late on the host: the guest's own game decides the hit when the swing reaches the guest's copy (one
way after the host's), and the guest's reaction comes back one more way, plus the host's own smoothing of the guest.

**Why it felt worse than regular Seamless is not explained.** Seamless runs the same game rules (inferred), and this
pair's ping on a Seamless evening was never measured. Candidates: a different route or ping that evening; our own
netcode changes (`fast_sync`, `quick_net_tick`, and build 22's two-frame `smooth_partner` floor, which itself delays
the displayed partner a little); build 21's stutter of the guest on the host (fixed by build 22 spec 04), which makes
every reaction look later; enemy copies on the guest updated less than every frame (probe P4). Build 24 has **no
trial and no baseline session** for it (owner ruling 1): the answer comes from the players' words and the logs
(against builds 22-23's) only. If the owner happens to play regular Seamless anyway, his words about it count.

## What "Virtually Zero Delay" Can and Cannot Mean Between Two PCs

It **can** mean: whatever **you** do takes effect on **your own screen** at once and counts. That is already true for
moving, dodging, guarding (the damage), being hit and hitting (the damage). For the parry's stagger it becomes true
with spec 05 in build 24 (if its research passes): your screen shows the stagger at once, it counts, and the real enemy
follows about one way later.

It **cannot** mean that both players see the same moment. Each game sees the other's actions at least one way late
(38 ms at best, 59-74 ms typical between these two PCs; the light-speed and routing floor, not our code). An enemy
can only be really changed by the game that runs it, so a guest's effect on a host enemy always needs one trip to
become real. Someone always absorbs that trip; the designs below only choose **who**.

## Who Absorbs the Delay, Design by Design

| design | the guest feels | the host sees | who absorbs the trip |
| --- | --- | --- | --- |
| today (vanilla rules) | own hits, dodges, guards (damage): instant. Parry stagger: must press 135-180 ms early; an early parry often means "hit and boss parried" | the guest reacting 140-190 ms after its own view of the swing; a guest parry staggers the boss only when pressed early | the guest, for parries; the host's view, for hits |
| **A** every game decides its own hits taken, dodges, guards | the same: already vanilla | the same | nothing changes (nothing to build) |
| **B** (spec 05, build 24; spec 04 logs it) the parrier decides the parry, the enemy's owner applies it | parry on its own timing; the stagger counts as it saw it; refused only where a stagger is impossible (dead, phase change, throw, already parried, a load) | its real boss staggered about 140-195 ms after its own view of the swing's parry moment, together with the guest's parry animation; the swing may seem to have passed through the guest first (accepted, ruling 4) | the host's view of the boss |
| **C** (spec 03, build 24, on wherever every game can; built only if its research shows the enemy copies stay smooth at 60 updates a second) enemy sync 0x04 every frame | the enemy's position about 40 ms fresher on average; swings start no sooner | nothing new | nobody; costs a few KB/s |
| **D** run the guest's enemy copies ahead by one way | the enemy closer to its real present; wrong guesses (turns, cancelled swings) show as snaps | the guest reacting one way sooner: the only design that shortens the host's late view of the guest's hits | the guest's screen, through corrections (not in build 24) |
| **E** hand an enemy to the player fighting it | that player: zero delay against that enemy; the other player: today's guest experience | ditto | the other player (field enemies only, ever; not in build 24) |

## The Designs, Ranked

1. **B, the parrier decides, the enemy's owner applies (the owner's symmetric rule).** The only design aimed at "parry
   earlier". Ripostes probably follow, because the real enemy is staggered about one way after the press (inferred,
   pending spec 05's research 5b, which may instead find that the owner refuses an early or late riposte: then riposte
   acceptance waits for a later build, ruling 6). Built in build 24 (spec 05) after its mandatory research, on by
   default between games that can both do it; logged in detail by spec 04.
2. **Probes P1-P7, log only (spec 01).** Who decides each hit, how late the guest's enemy copies are and whether they
   skip ahead, which game runs which enemy, who decides guard recoil and stance breaks (ruling 6: build 24 only logs
   those). Low risk; built regardless.
3. **C, enemy sync every frame (spec 03).** Small gain, low effort; on by default in every session where every game
   can take it (spec 02's hello). Its research is a gate: unless it shows how enemy copies take 60 updates a second
   without jerking (the floor, or a path proven smooth), C is not built. No A/B: the logs against builds 22-23's and the
   players' words.
4. **A, each game decides its own hits taken, dodges and guards.** Already vanilla for the damage (static + live).
   Nothing to build; P2 confirms it per hit.
5. **D, run the enemy copies ahead.** Writing a copy's animation time is a new kind of write; AI turns and cancels
   mispredict; parry and hit frames can be skipped. If the copies already skip ahead (P4), it would make things worse.
   Not in build 24.
6. **E, other.** Handing enemy control to the player fighting it: the game already lets a guest's game run some field
   enemies (live: the guest's 0x15/0x57 hits and its own 0x04); far too risky for bosses (scripts, phases and rewards
   assume the host). Research with P5 only. Rollback netcode (as in fighting games): not feasible, the engine cannot
   save and restore its state (outside + inferred).

## Three or More Players, Spirits, Summons, Guest-Run Enemies

- **Hits taken, dodges, guards** (static): each player's game decides for its own player, whatever the number of
  players. Hits **on non-player characters** (spirit ashes, NPC summons, enemies) are decided by the **attacker's**
  game (the game's table: a hit on a copy of an NPC by a character this game runs is applied here and sent as 0x0F to
  **all** games; each applies it, and the owner's copy is the real one). Nothing changes there.
- **Parry claims (specs 04 and 05), symmetric (ruling 3)**: every game claims its own player's parries of enemies
  another game runs; the game that runs the enemy applies. The host's own parries of host enemies stay vanilla; a
  guest's parry of an enemy its own game runs stays vanilla (nothing to send). The claim goes to the enemy's owner
  only; third players see the stagger through the owner's own sync (two trips for a guest-to-guest view).
- **Who is sent a claim**: a game whose hello (spec 02) says it can apply claims. Our side channel is one link to one
  partner today (static, coop.rs), so in build 24 a game hears one partner's hello: claims run between those two
  games; any other player keeps vanilla parries (it never sends or gets a claim) and sees the stagger through normal
  sync (open decision D1). A claim that reaches a game which does not run that enemy is refused "not run here" and the
  parry stays vanilla for that enemy (no forwarding in build 24: nothing tells a game which other game runs a given
  enemy; P5 measures it).
- **Fast enemy sync (spec 03)** reaches every game (0x04 goes to all), so it runs only when every game in the session
  has said it can take it (open decision D2 for a third game whose hello is not heard).
- **Named for a later build: a side channel to every player** (each game's mod linked to every other's), so a third
  player's hello is heard and claims and fast enemy sync reach every pair.

## What Build 24 Builds (This Batch, After the Fix Batch)

Build order: the fix batch (docs/plans/2026-12-07c/, specs 01-11) first, then this batch in spec order. Each behaviour
has its own live switch, **default on**. **Nobody toggles anything** (owner ruling 1): no rows, no overlay group, no
trial, no A/B. The switches stay in the file only as rollback levers; a rollback
is a patch that ships the default off (the stamp moves the file), never an edit by a tester or the owner.

| spec | what | switches (index, kind, default) |
| --- | --- | --- |
| [01](01-combat-probes.md) | probes P1-P7, log only: parries on each game, every hit's decision, a message trace in fights, the enemy copies' lag, who runs which enemy, HP lines with their own allowance, guard recoil and stance breaks | `combat_watch` (180, probe, on) |
| [02](02-combat-capabilities.md) | each game's hello (what it can do), so fast enemy sync runs only when every game can take it and parry claims only go to a game that can apply them; a build 23 peer keeps vanilla | none of its own (sent while any of 03-05 is on) |
| [03](03-fast-enemy-sync.md) | C: every game sends the positions of the enemies it runs every frame whenever every game can take it, paused around loads; the receiving game's chase gets the two-frame time base for enemy copies too; built only if its research 4 shows the copies stay smooth (else not built, the rest unaffected) | `fast_enemy_sync` (181, behaviour, on), `smooth_enemy` (182, behaviour, on) |
| [04](04-parry-claims-dry-run.md) | the claim logging (file name kept from the dry-run draft): each claim sent, received, applied or refused with the state reason, the lead, whether the owner's own game also parried it, the parrier's copy around it; a side-channel claim word, log only, when the fast claim is not in use | `parry_claim_watch` (183, probe, on) |
| [05](05-parry-claims-apply.md) | B: the parrier's game sends its parry over the game link, resent until answered; the enemy's owner applies the parried stagger to its real enemy (the parried side's steps of the game's parry block), refused only by the state checks; research before code mandatory, with a stop rule | `parry_claims` (184, behaviour, on; not added: stopped at its research) |

Not in build 24: D (running copies ahead), handing enemy control to a player, a side channel to every player, any
change to A, enemy copies forced to full update (waits for P4), and any apply for guard recoil, stance breaks or
riposte acceptance (ruling 6: build 24 logs them; a later build, after the owner sees the parry working).

Files edited by more than one spec (build in spec order, keep each spec's part separate):
- `solo_rules.rs`: every spec's switches (appended in spec order, after the fix batch's 158-179).
- `net_trace.rs`: 01 (the fight trace, the sends attributed to a hit, the thread check, the 0x04 walk), 05 (the
  carrier's read, if its research picks our own call of the per-member read). The fix batch's spec 11 edits it first.
- `combat_watch.rs` (new in 01): 01 (the hit hook, P1-P7), 04 (the claim log, the owner's animation starts), 05 (the
  claim capture at the parry site, the owner's queue, checks and apply).
- `combat_caps.rs` (new in 02): 02 (the hello), 03 (whether fast enemy sync runs), 04 and 05 (whether a peer takes
  claims).
- `partner_motion.rs`: 01 (P6 HP lines through build 22's B3 `events_tick`, after the fix batch's spec 04), 03 (the
  chase floor for enemy copies, `on_chase`).
- `unseamless-core/src/combat.rs` (new in 01): 01, 02 (the hello words, the peer rules), 03 (the expected gap), 04 (the
  claim words, the lead, and the pure claim values and state checks it needs from 05's list: `FastClaim`,
  `EnemyState`, `Refuse`, `state_check`, so they exist even if 05 stops), 05 (the fast message bytes, the ack, the
  resend, the dedup).
- `net_watch.rs`: 01 (a `HookSlot` for the hit hook), 02 (`other_members()` made `pub(crate)`), 03 (a `pub(crate)`
  read of the partner-load state and a `HookSlot` for the timer hook); the fix batch's spec 11 edits it first.
- `flag_sync.rs` (the progress dispatch): 02 (kind 48), 04 (kinds 49 and 50), after the fix batch's arms for 51-61.
- `scripts/port/check-source.cjs`: every new `*_PROLOGUE` and `RETN_ARITY` row.
- Where the ticks and hooks are registered (re-checked in build 23's code): `mod` lines in `lib.rs`; hook installs in
  `solo_rules::install`'s list (net_trace's is there, after partner_motion's and horse_watch's); per-frame ticks in
  `features/session_actions.rs` `module_ticks` (the `timed(..)` list, phase `FrameBegin`); a task in another named
  phase (spec 05's send and apply point) is a new `Feature` registered by `app.rs` `build_features`.

Shared numbers (assigned here; renumbered twice on 2026-12-07: first after build 23's rejoin batch, then after build
24's fix batch in docs/plans/2026-12-07c/; the implementer takes the next free one if the tree moved on)
- Live switches: 180-184 after build 24's fix batch's last (`os_query_budget`, 179, stamp `[defaults 2026-12-07r]`;
  that batch keeps a stopped research-gated fix as a reserved entry, so its last index is 179 whatever its research
  finds); stamps `[defaults 2026-12-07s]` (01), `[defaults 2026-12-07t]` (03, both switches), `[defaults
  2026-12-07u]` (04), `[defaults 2026-12-07v]` (05); `LIVE_NAMES` and `LIVE_ON` grow from 180 to 185 entries. If
  spec 05 stops at its research, 184 and stamp v are not added (184 entries) and the last switch test pins 183.
  Likewise, if spec 03's research 4 stops C, 181-182 and stamp t are not added (or only 182 is left out when the
  copies are proven smooth without the floor), and the later switches take the next free indexes.
- Progress kinds: 48 `KIND_COMBAT_HELLO` (02), 49 `KIND_PARRY_CLAIM` (04, the side-channel claim word, log only) and 50
  `KIND_PARRY_ANSWER` (04 and 05, the owner's answer, log only), after the highest in use in build 23 (47). The fix
  batch takes 51-61 (51 `KIND_DEATH_RESET`, 52-53 Melina, 54-56 the world mirror, 57-61 the gold signs) and none of
  48-50 (checked in its README and specs). Still free after both: 38, 39, 41-43, 62 and up.
- PORT items: 137 (01), 138 (02), 139 (03), 140 (04), 141 (05), in docs/PORT-2.7.2.0.md, after the fix batch's last
  (136; build 23's last is 125, the fix batch takes 126-136).
- **Merged (build 24, 2026-12-07):** 180 `combat_watch` (`[defaults 2026-12-07s]`), 181 `fast_enemy_sync` and 182
  `smooth_enemy` (`t`), 183 `parry_claim_watch` (`u`); spec 05 stopped at its research, so no 184 `parry_claims` and no
  stamp v: `LIVE_NAMES` and `LIVE_ON` have 184 entries, the final `LIVE_FILE_STAMP` is `[defaults 2026-12-07u]` and
  `parry_claim_watch_sits_after_smooth_enemy` pins 183. Progress kinds 48-50 as above (the fix batch's 51-61 distinct).
  PORT items 137-141 (141 records spec 05's stop).

## Fitting After the Fix Batch (Build 24)

Build 24 = the fix batch `docs/plans/2026-12-07c/` (specs 01-11, in its order), then this batch (01-05, in spec order),
each spec built on the tree the one before it left. Neither plan edits the other's functions; where a combat spec
touches a file a fix spec edited, it starts from the fix spec's version of that file and adds its own functions or its
own branch. Re-checked against build 23's code (16c8ac9) with nothing of build 24 in it. Both plans were then checked
together (numbers, hooks, files, build order): the fixes and the open design concerns are listed in the fix batch's
README, "Second plan check (both plans together)".

### One owner per hook and per game function

No address gets two hooks. The fix batch hooks none of the combat addresses, and this batch hooks none of the fix
batch's:

| hook or game function | owner | the other plan |
| --- | --- | --- |
| damage module slot 7 entry `0x140445650` (log-only jmp-back) | combat 01 (`combat_watch.rs`); 04 and 05 use it through 01 | none |
| player damage module slot 7 `0x14044D130` | combat 01, only if its research 3 adds it | none |
| per-member send `0x140CB2130` (jmp-back, log only) | net_trace (build 21-23); combat 01 appends its hit attribution to the existing closure; combat 05 only calls the function (no hook) | fix 11 edits `on_message`'s trace lines only, not the hook |
| per-member read `0x140CB7820` (`gate_read`, Retn) | net_trace (build 21-23); combat 01 adds the 0x04 walk inside `gate_read`; combat 05's carrier (a) calls the read from its own task (it then passes `gate_read`); carrier (b) is a take-out at a different address (research 2), never a second hook here | none |
| the enemy sync timer check `0x140CB1360` (Retn) | combat 03 | none |
| the chase `on_chase` / `on_chase_done` hooks (partner_motion, build 22) | partner_motion; combat 03 widens `on_chase`'s owner filter | none (fix 04 edits `events_tick` only) |
| the AI target read (`0x1402CA600` chain: `0x14033E830`, vtable +0xE0), clear `0x1402CA4F0`, replan `0x1402CA830`, kind test `0x1403F2C10` | fix 04 (`boss_watch.rs`) | combat calls and hooks none of them; combat 04 reads fix 04's last stored target through a read-only accessor (below) |
| "runs here" `0x1403F4060` (read, never called) | combat 01 research 5 | fix 04's R3 reads `0x1403F2C10` (chr +0x58 object kind 5): a different function; combat 01's research 5 starts from fix 04's R3 answer (PORT item 129) and uses the same field if kind 5 means "run by another game" for every character kind, instead of charting a second one |
| the guarded handle lookup `horse_watch::chr_by_handle`, `boss_rules::fight_boss_handles()` / `held()` | build 23 (read by both plans) | fix 05 owns `boss_rules.rs`; combat reads its public functions only |
| the hook clock (`net_watch::HookSlot`, `HOOK_SLOTS`) | build 23 | both plans may append a slot (combat 01: the hit hook; combat 03: the timer hook), after the fix batch's, so fix 11's slow-frame line counts every hook's time |

Game calls on one boss in one frame: fix 04's clear and replan run from `boss_watch`'s per-frame tick (with the other
watchers; build 23 ticks them in `FrameBegin`); combat 05's apply runs at its own apply point (research 3). They never
nest (neither runs inside the other's call or hook), each resolves the boss by handle in its own task and drops the
pointer, and both are the game's own state changes (an AI replan, a parried reaction), so their order inside a frame
does not matter.

### The boss's target and parry claims (fix spec 04, report 10)

Report 10 ("it did not attack the guest", "when the host died, the boss simply stopped") is unsettled: in the build 23
logs Margit hit the guest as often as the host and Godrick hit the guest 6-11 s after the host's death, and fix 04
researches the target first, then clears a dead, held host as the boss's target (`boss_retarget`, research-gated).
What the parry claims assume, and what they do if the boss ignores the guest:
- **A claim needs no AI target.** The guest's game parries when its copy of the boss swings and the swing's hitbox
  meets the guest on the guest's screen (whomever the real boss was aiming at). The owner's apply is a damage-module
  reaction (slot 7 and the reaction request), not an AI decision. No row of spec 05's table reads the target, and by
  ruling 2 none may: whom the boss was swinging at does not make a stagger impossible. So a boss aiming at the host
  while the guest stood in its swing and parried is staggered on the host like any other claim.
- **What it does assume** (combat 05 research 1(e)): the owner's copy of the parrier exists and serves as slot 7's
  attacker. Whether slot 7 or the reaction code reads the attacker's team type or chr type is research 1(e); fix 04's
  R4 reads the guest copy's chr type and team type as the host holds them, before and after a death reload (build 23's
  copies were chr type 0 or 1). Combat 05 uses that answer: if the reaction refuses a copy of a type the copy can
  hold, that is a state in which a stagger is impossible, so it gets its own row (`parrier copy not hostile`, read
  from the copy's fields, logged with both values) instead of an `applied` that never staggers; the copy's type itself
  is fix 04's (R4) and a later plan's.
- **The boss ignores the guest** (it swings only at the host, or not at all): no swing reaches the guest, the guest's
  game parries nothing, no claim is made, nothing changes. If it swings at the host and the guest steps in and parries
  on its own screen, the claim applies as usual; the stagger does not change the boss's target (nothing in this batch
  reads or writes a target).
- **The boss holds a dead, held host or no target** (fix 04's case): it does not swing, so there is nothing to parry.
  With `boss_retarget` built, the boss turns to the guest and claims follow as usual; with it reserved (stopped by its
  research), the boss stays as in build 23 and this batch changes nothing there.
- **A phase cutscene on the owner** (Godrick's 10000030 played on the host while its player lay dead and held): a
  claim that arrives while a cutscene plays on the owner (`cutscene_watch::playing()`, the read fix 04 also uses) is
  refused `scripted`, besides research 6's read of the scripted transitions.
- **In the logs**: combat 04's owner line adds the boss's target at the claim's arrival as fix 04 last read it
  (`boss target {this player|peer copy {tag}|none|other|unknown|not read}`), through a read-only
  `boss_watch::target_now(handle)` that combat 04 adds to fix 04's file: it returns the value `boss_watch`'s own
  once-a-second read stored (no new read of the AI chain, no change to `boss_watch`'s functions); `not read` for a
  field enemy or with `boss_target_watch` off. So the logs show how many claims staggered a boss that was not
  targeting the parrier.

### Message kinds, the dispatch, files and the order of the merge

- **Progress kinds**: this batch 48 `KIND_COMBAT_HELLO`, 49 `KIND_PARRY_CLAIM`, 50 `KIND_PARRY_ANSWER`; the fix batch
  51-61 (51 `KIND_DEATH_RESET`; 52-53 Melina; 54-56 the world mirror; 57-61 the gold signs); build 23's highest is 47.
  No clash; the fix batch's README reserves 48-50 for this plan. Spec 05's fast claim and ack are a game message type
  (research 2), not a progress kind.
- **`flag_sync.rs` progress dispatch** (`match` with the `unknown progress kind` arm last): one arm per kind, appended;
  this batch's arms for 48 (to `combat_caps`) and 49-50 (to `combat_watch`) come after the fix batch's 51-61 arms, all
  before the unknown arm. No arm is shared. Build 23 logs 48-61 as unknown, one warn per message.
- **`solo_rules.rs`**: the fix batch appends 158-179 to `enum Live`, `LIVE_NAMES`, `LIVE_ON` and moves
  `LIVE_FILE_STAMP` to `r`; this batch appends 180-184 and moves it to `s`, `t`, `u`, `v`; each spec's last-switch test
  pins its own last index. New `*_off_at_start` readers sit with the others.
- **`unseamless-core/src/motion.rs` and `partner_motion.rs` `events_tick`**: fix 04 adds `EventKind::FightHp`,
  `FIGHT_HP_MAX`, `FIGHT_LINES_MAX` (reset by `fight_started()`) and passes the own and partner HP lines as `FightHp` in
  a boss fight. Combat 01 (P6) then adds `EventKind::Hp` (outside a fight) and the boss and enemy HP lines. One kind per
  line: in a boss fight `FightHp`, outside `Hp`; no second fight cap. P6's aim (HP lines never dropped behind animation
  lines) needs HP lines outside the shared 4-a-second allowance: if fix 04 leaves `FightHp` inside
  `EVENTS_PER_SECOND`, combat 01 gives both HP kinds their own `HP_PER_SECOND` (8) inside fix 04's per-fight caps
  (`EventBudget::take`, after fix 04's change).
- **`net_trace.rs`**: fix 11 first (the trace window's own budget, messages to this game itself counted, 0x26 counted,
  `DETAIL_MAX` 60,000, all in `on_message` / `detail_ms` / `frame`). Combat 01's P3 is its own branch in `on_message`,
  taken before `on_message`'s `net_watch` gate and outside fix 11's window budget (P3 has its own budget); like fix
  11's window it skips messages addressed to this game itself. Combat 01's send-hook attribution and 0x04 walk, and
  combat 05's carrier, are new functions called from the existing hooks.
- **`net_watch.rs`**: fix 11 edits the stats line and the hook-timing caps. This batch only reads: `shared_clock_ms`,
  `mono_ms` (both `pub(crate)` today), the roster reader `other_members()` (private today, about line 897; combat 02
  makes it `pub(crate)`) and the partner-load state behind `partner_loading_now` (private; combat 03 adds a
  `pub(crate)` read of it), plus the `HookSlot` entries above.
- **`door_watch.rs` (OS memory asks)**: fix 11 budgets `readable_with` (2 ms a frame for budgeted callers). This
  batch's hooks (the hit hook, the timer hook, the capture) never ask the OS: their reads are of characters the game's
  own sets or lookup gave this frame and of read-only image data. Log-only reads in `tick()` that need an OS answer use
  the budgeted callers; spec 05's state reads are the guarded handle lookup and the entry-status check, never an OS ask.
- **Line budgets**: fix 11's lesson (session caps ran out before the evidence was needed): this batch's caps are per
  boss fight in a fight and per load outside one (reset at `fight_started()` and at each load's end), with a session
  safety cap ten times the old session number (spec 01's `LineBudget`, spec 04's claim lines).
- **`boss_rules.rs`** (fix 05 owns it) and **`boss_watch.rs`** (fix 04 owns it): read only (combat 05: `held()`;
  combat 04: the accessor above).
- **Registration** (build 23's code): hook installs in `solo_rules::install`'s list, per-frame ticks in
  `features/session_actions.rs` `module_ticks`, `mod` lines in `lib.rs`, a task in another phase as a `Feature` in
  `app.rs` `build_features`. Both plans append there; this batch's entries come after the fix batch's.
- **`scripts/port/check-source.cjs` and `docs/PORT-2.7.2.0.md`**: rows and items appended after the fix batch's (items
  137-141 after 136).
- **New files of this batch** (no fix spec touches them): `combat_watch.rs`, `combat_caps.rs`, `enemy_sync.rs`,
  `unseamless-core/src/combat.rs`.

### Other fix specs this batch leans on

- **Fix 01 (a session end never crashes)**: built first. Combat 05's resends go over the game's own per-member send to
  the member resolved at each send; they also stop at once at fix 01's link-end events (link end, channel 0 close,
  LEAVE-REQUEST, TEARDOWN) and when the member leaves the session manager's list. A stray send into a closed session
  can then only meet fix 01's refusing callback, never the build 23 crash.
- **Fix 02 and 03 (boss intros; a guest's entry pulls the host in)**: the host's intro is a cutscene with a warp, a
  guest's start of the boss waits while the host loads, watches a cutscene, is dead or held. Combat 03 pauses on loads;
  combat 05 refuses `loading` or `scripted` through them.
- **Fix 05 (wipe, hold, grace)**: `hold_by_place` holds a dead host more often while the guest fights; the host's game
  still runs its enemies, so claims apply as usual (spec 05's "Death hold").
- **Fix 09 (the revived copy)**: the owner's copy of a revived parrier is slot 7's attacker in an apply; fix 09's
  revive line names its path, and combat 05's stagger-check line logs the copy's state, so a claim made right after a
  revive is readable in both.
- **D4 is decided**: the owner said "We will test it with the hitch". Spec 05 builds nothing to hide the parrier's copy
  hitch; research 5a sizes it, spec 04's copy-animation line shows it.

## How Each Piece Stays Safe With a Build 23 Peer

- 01: local reads and log lines only; no message is sent.
- 02: the hello is a new progress kind; build 23 (and 22) logs `unknown progress kind 48` (one warn per message) and
  ignores it (static, flag_sync.rs). A game answers a newly heard hello at once; an unanswered one is sent 3 times, then
  every 5 minutes (the build 22 clock ping's rule), and the count starts again at each session start and roster change.
  No answer = that peer can do nothing new: 03 stays off for the session, 04 and 05 never send it anything.
- 03: runs only when every game, the host included, says it can take fast enemy sync. A build 23 game is never sent
  60 records a second.
- 04: a side-channel claim word or answer word is sent only to a game whose hello offers claim logging.
- 05: our fast claim (and its ack) is a message type the game never uses, inside the game's type bound, sent only to a
  game whose hello says it applies claims; a receiver drops every claim its checks refused. A build 23 peer keeps
  vanilla parries both ways: it never claims, and its parries of our enemies are decided by our own game's parry test,
  as today.

## The Next Session: Normal Play, Nothing to Toggle, No Test Sheet

No test sheet: the owner and the friend just play build 24 (the playthrough is past Godrick; parryable field enemies
and whatever parryable boss comes next are enough). Nobody switches anything on or off, in the overlay or in a file: the
patch ships every setting (owner ruling 1). Everything left unknown is answered by the log lines below, written during
that normal play.

1. **Play as usual.** The guest parries **on its own timing**, as it would alone; ripostes when it can.
2. **If they want, say how it felt, in their own words**, afterwards: did the guest's parries count when its screen
   showed them; did ripostes follow; how the parried boss looked on the host's screen; whether enemies on the guest
   moved smoothly or jerked; how hits felt, compared with build 23 (and with regular Seamless, from memory).
3. **The logs carry the numbers** (both games, on the shared clock):
   - spec 05 and 04: every claim sent, received, applied or refused (with the state reason), how many copies it took,
     its arrival after the parry (a number, no pass mark), the lead (how far behind the parrier's view was), whether
     the owner's own game also parried it, the hits that swing landed on the owner's game before the claim, the
     parrier's copy around the claim (a hitch, if any), ripostes (0x12) after it and their lead against the stagger;
   - spec 01: P1-P7 (who decided each hit, the copies' lag, who runs which enemy, guard recoil and stance breaks);
   - spec 03: the enemies' 0x04 every about 17 ms instead of 83 where every game can, and the copies' chase;
   - spec 02: which game said it can do what.

No baseline session is asked for (ruling 1). If the owner happens to play regular Seamless anyway, his words about it
count.

If spec 05 stopped at its research: the same session; parries are as today, and spec 04's side-channel claim words show
what the owner would have done with each claim.

## The Owner's Rulings (2026-12-07)

These override the earlier draft of this plan where they differ.

1. **No trials, no toggles.** Owner, earlier and standing: "I'm not gonna enable/disable any tests myself, make sure
   what we need is on for testing please" and "I do not want to go into the file or edit any switches manually or have
   my partner do that either. Please just include it in the patch." So: no trials, no rows, no toggles of any kind, no
   A/B by the players. The plan picks each setting and ships it on; switches stay only as rollback levers in the file,
   flipped by a patch. Fast enemy sync (spec 03) ships on. The "Vanilla netcode" trial is dropped. Any comparison comes
   from the players' words and the logs.
2. **The parrier's game decides.** Owner: "I don't like the 200ms check. Shouldn't the guests game be able to check if
   its a successful parry and just tell the host? The parry may arrive late for the guest, but they wouldnt have to
   swing at an improper time". So: the parrier's own parry block already judged the parry against what that player
   saw; that verdict is final. The enemy's owner applies the parried stagger to its real enemy when the claim arrives,
   with no timing window, no "was the enemy parryable within N ms" check and no "same attack only" rule. The owner
   keeps only state checks that are not about timing and that a successful parry cannot fail on, each justified as "a
   stagger here is impossible or breaks the game", never as "the parry might be wrong" (spec 05's table). Duplicates
   of one claim apply once; if the owner's own game also parried the same swing, it applies once; if the swing already
   hit someone on the owner's game (the host, a spirit ash, an NPC summon) before the claim arrived, both stand.
3. **Symmetric.** Owner, earlier: "could each player handle their own hits and send it to eachother". So every
   player's game claims its own parries of enemies another game runs, and that game applies. The host's own parries of
   host enemies stay vanilla; a guest's parry of an enemy its own game runs is vanilla already (nothing to send).
4. **Built in the same build as the probes.** Ruled for build 23: spec 05's apply is not deferred to a later build than
   the rest of this plan. The plan now ships in build 24 (after the fix batch), the apply with it, behind its own live
   switch, default on where the games can do it (spec 02's hello); a build 23 peer keeps vanilla parries. Spec 05's
   research steps stay as the mandatory "Research Before Code" step; if research shows the stagger cannot be applied
   safely by route (ii), spec 05 stops and reports (no workaround). The owner accepts the look on the host: the boss
   staggers about one network delay after the guest's parry (its swing may seem to pass through the guest on the host's
   screen). **The owner's message counts as the approval of route (ii)'s new kind of call: our code makes the enemy
   owner's game run its own parry hit on its own enemy, that is the parried side's steps of the game's parry block (the
   damage struct built by the game's own constructor and freed by its destructor, the parried reaction request if slot 7
   alone does not make it, slot 7 with the owner's copy of the parrier, the enemy's parry latch set as the block sets
   it), for this purpose only**; any other call or write needs its own approval. Spec 05 and PORT item 141 list the
   exact calls once its research settles them.
5. **No dry-run gate.** Spec 04 is no longer a gate: what is still useful becomes logging (each claim sent, received,
   applied or refused with the state reason, the lead, and whether the owner's own game also parried it) under its
   probe switch; no window logic, no "too old" or lead verdicts as decisions.
6. **Guard recoil, stance breaks, riposte acceptance: later.** If research shows they have the same "owner decides from
   a late copy" shape, the same rule is applied in a later build, after the owner sees the parry working; build 24 only
   logs them (spec 01's P7 and P3).

Earlier decisions that still stand: no code before the owner approves this revised plan; D (running copies ahead, a
new kind of write) not now, revisit after P4; steering enemy control to the player fighting it: research only (P5),
never for bosses.

## Decisions Still Open (each with the default the specs use)

| decision | default used (recommended) |
| --- | --- |
| D1. Ruling 4 says "default ON when every game in the session can do it" and "a build 22 peer keeps vanilla parries" (now: a build 23 peer). With three or more players, or a mixed session: are claims on only when every game can, or between each pair of games that can? | **Per pair**: claims run between two games whose hellos both offer it; any other player keeps vanilla parries. Safe because a claim is only ever sent to a game that said it applies claims, and the other players only see the result through the owner's normal sync. In a two-player session both readings are the same. The literal reading ("every game") would turn claims off in every 3+ player session of build 24 (a third game's hello is not heard over the one-link side channel). |
| D2. Fast enemy sync with a game in the session whose hello is not heard (a third player in build 24, or a build 23 peer) | **Off for the session**, logged with the reason: 0x04 reaches every game, and an unheard game may be build 23 with no floor for 60 records a second. On again as soon as every game is heard. |
| D3. A claim that reaches a game which does not run that enemy (ownership moved in flight; 3+ players) | **Refused "not run here"** and logged; the parry stays vanilla for that enemy. No forwarding in build 24. |
| D4. Spec 05 research 5a shows the parrier's copy restarts its local stagger when the owner's stagger start arrives (a hitch about a round trip into the stagger, on the parrier's own screen) | **Owner decided 2026-12-07: (1) accept it** ("We will test it with the hitch"). Spec 05 is built with no change to how the parrier's copy applies the owner's stagger start; research 5a still sizes the hitch (ms and what is seen) and spec 04's copy-animation lines show it live, so the players can judge it in the test. Choice (2), having the parrier's game ignore the owner's restart of the same stagger animation on that enemy's copy, is NOT built: it changes how the game applies an incoming animation start, a new kind of change that needs its own approval, and comes back only if the owner asks after the test. |
| D5. Spec 05 stops at its research | **Ship the rest of build 24** (the fix batch and combat 01-04; parries as today) and report the finding; no workaround. |
| D7. A parry claim lost on the network (the game link is unreliable) | **A burst of three copies, then a resend every 100 ms with the same seq until the owner's ack arrives (up to 3 s, stopped by a load), applied once.** Ruling 2 makes the parrier's verdict final and the owner said "The parry may arrive late", so a late claim is a slower stagger, not a lost one. Only a link outage longer than 3 s loses one; that parry is then as today, and both logs show it (spec 05). |

(D6, a regular Seamless baseline evening, is dropped: ruling 1 rules out an A/B by the players.)

## Live Switches of This Batch

| index | name | spec | kind | default | stamp |
| --- | --- | --- | --- | --- | --- |
| 180 | `combat_watch` | 01 | probe | on | `[defaults 2026-12-07s]` |
| 181 | `fast_enemy_sync` | 03 | behaviour | on (acts whenever every game in the session can take it smoothly; not added if spec 03's research 4 stops C) | `[defaults 2026-12-07t]` |
| 182 | `smooth_enemy` | 03 | behaviour | on (acts only on enemy copies received every frame; not added if research 4 shows the floor is not the way) | t |
| 183 | `parry_claim_watch` | 04 | probe | on | `[defaults 2026-12-07u]` |
| 184 | `parry_claims` | 05 | behaviour | **not added** (spec 05 stopped at its research: no 184, no stamp v; build 24 ends at 183 with `[defaults 2026-12-07u]`). As planned: on (acts with every peer whose hello says it applies claims; a build 23 peer keeps vanilla) | (`[defaults 2026-12-07v]`, not added) |

Before these, the fix batch appends 158-179 (stamps `h`-`r`, reserved entries included). Unlike that batch's
research-gated fixes (which stay as reserved entries), a stopped spec here adds no switch, as "Shared numbers" says;
nothing after 184 depends on these indices in build 24.

Spec 02's hello has no switch of its own: a game sends it while any of 181-184 is on, and offers only what its own
switches allow.

How to roll back, in plain words: **a patch that ships the switch's default off** (the new stamp moves the file on
both games). Nobody edits the file (ruling 1). The hooks installed at start (spec 01's hit hook, spec 03's timer hook,
spec 05's receiver) pass straight through to the game when their switch is off.

Existing switches keep their meaning: `fast_sync` (25), `quick_net_tick` (48), `smooth_partner` (125) (the vanilla
netcode override of the earlier draft is dropped with its trial); `net_watch` (21) keeps its lines (the new probes have
their own switches); `smooth_enemy` is separate from `smooth_partner`; build 22's B3 event lines (under `net_watch`)
give HP lines their own allowance (spec 01, P6; in a boss fight through the fix batch's spec 04 `EventKind::FightHp`).

## Honest Limits: What the Host Sees, What Stays Unknown, What Comes Later

- **The host's view.** A guest-parried boss staggers on the host's screen about 140-195 ms after the host's own view of
  that swing's parry moment; its swing may seem to pass through the guest first, and may even have hit the host or a
  summon in between (both stand). The host keeps seeing the guest get hit about 140-190 ms after its own view of the
  swing (unchanged; only D could shorten it).
- **The guest's view.** Its parry counts as it saw it. Between its press and the owner's stagger (about a round trip)
  its copy of the boss gets the owner's last swing frames; whether the copy hitches is spec 05's research 5a, sized
  there and kept for the test (D4: the owner decided "We will test it with the hitch"). A refused or lost claim looks
  like today (the guest's local stagger, the real boss carrying on); a riposte the owner refuses plays on the guest's
  screen while the host's boss is not thrown (pending research 5b).
- **Still unknown** (the logs or research answer them): how the guest's copies start and smooth enemy animations (P4);
  whether the parried enemy on the owner accepts a fast riposte at once (spec 05 research 5); who decides guard
  recoil, deflects and stance breaks (P7); which field enemies a guest's game runs and when that changes (P5); how much
  fast enemy sync is felt (players' words); why build 21 felt worse than Seamless (the pair's ping there was never
  measured).
- **What a later build may do**: the same "the player's game decides, the owner applies" rule for guard recoil, stance
  breaks and riposte acceptance, if spec 01 shows they are owner-decided from a late copy, after the owner sees the
  parry working (ruling 6); a side channel to every player (claims and fast enemy sync for 3+ players); D, after P4.
- **Why build 21 felt worse than Seamless** stays unknown, answered from the players' words and the logs only (no
  baseline session).

## Gates for the Whole Batch

`cargo test --workspace`, both clippy runs with `-D warnings`, the release build,
`node scripts/port/check-source.cjs "<eldenring.exe>"` exiting 0 with every new `*_PROLOGUE` listed as `matches` and
every new forwarding hook as `arity ok`, no Cargo.lock change. Each spec's "Research Before Code" step is done first
(read-only, listings only in the session scratchpad) and its answer recorded in its PORT item; a research answer that
breaks a spec's design stops that spec and is reported, not worked around. Before the owner publishes: reviewers per
spec, a fixer, an independent second review, as for builds 22-23; build 24 is published from a clean commit (the fix
batch's gate).

## Sources (outside)

Community and engineering sources the researchers read (not re-fetched by the judge; community posts are low to
medium trust, the engineering talks and articles medium to high):
the ELDEN RING PvP lexicon (community document: attacker-side detection, victim-side veto, for PvP), a DS3 netcode
mod's notes (roll windows grow with latency), Steam forum threads (a cooperator's parries not staggering a boss;
"dodges are player side" in Dark Souls co-op), a DS1 overhaul mod (throws started by the attacker, the victim aligns),
the Fextralife parry frame data (parry windows of about 4-12 frames at 60 fps), Bungie's Destiny networking talk
(players authoritative over themselves, a host over AI), Halo Reach's "I Shot You First" (shooter decides, host
checks), Riot's Valorant netcode post (a capped acceptance window; not used: owner ruling 2), Glenn Fiedler's networked
physics article (authority, sequence numbers), and the local perception filter papers (design D). Where these disagree
with the static read (the "host detects, guest vetoes" model for enemies), the static read and the logs won.
