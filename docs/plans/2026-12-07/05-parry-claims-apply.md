# 05 - Parry Claims (Design B): The Parrier's Game Decides, the Enemy's Owner Applies

Date: 2026-12-07. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence labels as in 01.

**Status (2026-12-08): unstopped by plan `docs/plans/2026-12-08/05-one-parry-verdict.md` (PORT items 141 and 147):
`parry_claims` built in build 25 as one parry verdict (the owner's copy-parries of a sole partner suppressed, the
partner's claim words applied at the 0x0F receive's entry by route (ii)), NOT run in game.** Before that:

**Status: STOPPED at its research (2026-12-07; see Implementation Notes, PORT item 141): NOT in build 24, no
`parry_claims` switch, parries as today, spec 04's claim logging still runs.** As planned before the stop: **built in
build 24, after the fix batch `docs/plans/2026-12-07c/`** (owner rulings 2-4 in the README), behind
its own live switch `parry_claims` (184, default on), acting with every peer whose hello (spec 02) says it applies
claims. The "Research Before Code" steps below are mandatory and come first; **if they show the stagger cannot be
applied safely by route (ii), this spec stops and is reported, with no workaround** (README D5): build 24 then ships
without it, parries stay as today, and spec 04's claim logging still runs.

Source: the combat judge (design B, rank 1: the parrier decides, the enemy's owner applies the stagger the vanilla way,
the owner making the counter-hit itself on the game's own task; send only to games that can take it), two critics
(route (i) fails), the owner's rulings, which replace the judge's timing check, and a second pair of critics whose
static reads this revision re-checked (marked "static, a critique, re-checked").

Owner (ruling 2, word for word): "I don't like the 200ms check. Shouldn't the guests game be able to check if its a
successful parry and just tell the host? The parry may arrive late for the guest, but they wouldnt have to swing at an
improper time". Earlier: "could each player handle their own hits and send it to eachother".

**Approval of the new kind of call, and exactly what it covers.** Route (ii) has our code make the enemy owner's game
run **the parried side's steps of its own parry block** on its own enemy, in the block's order: build the parry
damage struct with the game's own constructor (kind 0x40, the parry flags +0x25E/+0x25F, directions and positions from
this game's own reads), request the parried reaction on the enemy's damage module (`0x140445FA0`, only if research 1
shows slot 7 alone does not), call the enemy's damage module slot 7 with this game's copy of the parrier as the
attacker, set the enemy's parry latch (action-flag +0x214 bit 4) as the block does right after slot 7, and run the
game's destructor on the struct. The owner's message above counts as the approval of these steps, **for this purpose
only** (README ruling 4); any other call or write needs its own approval. The exact list, once research 1 settles it,
is recorded in PORT item 141.

## Goal

- When a player's own game parries its copy of an enemy that another game runs (on that player's own timing, as it
  saw the swing), the parry is final: that game's parry block judged it against what the player saw.
- The parrier's game tells the enemy's owner at once, over the game's own link. The owner puts its **real** enemy into
  the parried stagger when the claim arrives, about one way later, so the stagger is real on every screen and a
  riposte can follow (inferred, research 5b).
- **No timing window** on the owner: no "was the enemy parryable within N ms", no "same attack only", no age limit,
  no per-second limit. The owner refuses a claim only by the state checks below, each justified as "a stagger here is
  impossible or breaks the game", never as "the parry might be wrong".
- A claim lost on the network is **resent until answered** (a late claim is a slower stagger, not a lost one).
- Symmetric (ruling 3): every game claims its own player's parries of enemies another game runs; the game that runs
  the enemy applies. The host's own parries of host enemies and a guest's parries of enemies its own game runs stay
  vanilla (nothing to send).
- A peer without the capability (a build 23 game, or `parry_claims` rolled back) keeps vanilla parries both ways.

## What Is True Today

- **The parry block** (`0x14044B492`..`0x14044B577` in the hit test `0x14044AF50`; static, verified by the judge,
  re-read in full by a critique and re-checked by this plan). It runs when the parrier's hitting damage struct is of
  kind 0x40 at +0x34: **0x40 is the parry attack's own kind** (the parrier's parry hitbox struct), not a counter the
  block builds. Roles: the parrier (whose struct it is), the parried (the touched character), the struct. It checks a
  parrier action-flag bit, the parried's `parryable` (action-modifier bit 10), a range (the struct's +0x30 against a
  distance from the parried's vtable +0x390) and the parried's latch (action-flag +0x214 bit 4; set = no parry, at
  `0x14044B526`, as vanilla). Then it does **six things in order**:
  1. `0x1404449D0(parrier's damage module, parried, struct, 0)`: a may-hit test of the parrier against the parried;
  2. the parried's damage module **slot 9** (vtable +0x48, `0x140444E30` for enemies) with the parrier and the struct:
     it needs kind 0x40, re-reads the parried's `parryable`, runs an angle and position test of parrier against
     parried, and **on success calls `0x140445FA0(parried's damage module, struct)`**, which picks the reaction (for
     kind 0x40 through the module's vtable +0x50) and writes it as a pending reaction into the parried's action-flag
     module through `0x140446160`; slot 9 returns true only on that path; the block stops if it returns false;
  3. `0x1404455F0(parrier's damage module, parried, struct)`: the parrier's side (sets the parrier's action-flag +0x210
     bit 0 under a modifier bit, then a call through ChrIns +0x58);
  4. writes 0x0101 to the struct's +0x25E/+0x25F;
  5. calls the parried's damage module **slot 7** (vtable +0x38, `0x140445650`) at `0x14044B562` (returning to
     `0x14044B565`; the parried's damage module in rcx, the parrier in rdx, the struct in r8);
  6. sets the parried's latch (+0x214 |= 0x10) at `0x14044B570`.
  **Nothing is sent** (static, verified by the judge).
- Slot 7 with +0x25E set goes to the apply `0x140444BD0` with its network flag 1, then `0x140449E10`, then
  `0x140446D90`. With the network flag or +0x25F set, `0x140446D90` skips its body and only at its tail calls
  `0x140445FA0`, depending on the struct's +0xD9 and a stack argument from `0x140449E10` (static, a critique,
  re-checked). So **slot 7 alone may never request the parried reaction**: in the block it is step 2 (slot 9's
  success path) that requests it, before +0x25E/+0x25F are written.
- **The game builds this struct from scratch elsewhere**, in two places (static, a critique, re-checked): the
  force-parry block at `0x14044B289` (constructor `0x1405294B0` on a stack buffer, +0x34 = 0x40, then the same steps
  1, 2, 3, 4, 5, 6 with its own roles, then the destructor `0x140529660`), and the 0x0F receive in `0x14050F520`
  (constructor at `0x14050F7F6`, the rebuild `0x140443AE0`, the apply `0x140444BD0` at `0x14050F835`, destructor at
  `0x14050F88F`). The constructor is not a zeroing: it calls `0x14051E420` and sets 1.0 at +0x158, +0x15C and +0x160;
  the destructor must run.
- **The apply's own throw guard** (static, a critique, re-checked): `0x140444BD0` reads the victim's action-modifier
  bit 2 (invincible during a throw, as attacker) and bit 3 (invincible except to throws, as defender) and skips or
  narrows the reaction on them. **Our `crit_coop` feature (on by default, host-enforced) clears bit 3 on every active
  open-field enemy every frame** in `WorldChrMan_PostPhysics` (static, `features/crit_coop.rs`). So on the owner the
  game's own "being thrown" guard is gone for those enemies, and bits 2/3 are no reliable "in a throw" read.
- So the parrier's game staggers only its own copy; the owner's real enemy is staggered only by the owner's own parry
  test, against its late copy of the parrier (static, verified; inferred for the owner's own detection). That is the
  135-180 ms "parry early" of the README.
- **Route (i) fails** (static, a critique's read, re-checked by this plan from its listing): the 0x0F record writer
  `0x140444230`, read to its return, never reads +0x34, +0x25E or +0x25F and passes the struct to none of its calls;
  the rebuild `0x140443AE0` writes neither byte; the apply does not read +0x25E; +0x25F is read in the reaction code
  (`0x140446160`, `0x140446DAB`, `0x140446E0A`, `0x140448A14` among others). The vanilla record cannot carry a parry,
  so this spec uses route (ii): a fast claim of our own, and the owner runs the parried side's steps itself.
- The game's per-member send `0x140CB2130(manager, member entry, type, data, len)` carries every session message;
  every handler reads its type with `0x140CB7820` (per member and per type), which net_trace wraps (`gate_read`); the
  types are one byte, below 0x7C (static, our code's notes). Live: sends ride our 8 ms tick, one way 38 ms at best and
  59-74 ms at the median, unreliable, nothing queued (build 22 spec 04).
- Features tick in a named task phase; the default is `FrameBegin` (static, `feature.rs`); `crit_coop` and `spectate`
  use `WorldChrMan_PostPhysics`, which `crit_coop`'s notes place after the behaviour update and before DmgMan's read.
  DmgMan and the shape-cast tasks are `CSEzUpdateTask`s; which workers run them is **not proven** (research 3).

## Decisions

- **Capture (the parrier's game).** 01's log-only hit hook at slot 7's entry sees `[rsp]` = a parry return site
  (`0x14044B565`, or 01's research 4 site when that block is a player's parry of an enemy). When the parrier (rdx) is
  this game's main player and the parried is a character that is not a player and that this game does not run (01's
  research 5 read), the hook copies the claim's values into a fixed ring of four atomic slots and returns; it calls
  nothing. Spirit ashes and summons as parriers: never.
- **Send (the parrier's game).** A registered task in a named phase **after DmgMan in the same frame** (research 3)
  drains the capture ring and sends, so a parry captured in frame N's damage pass goes out in frame N (not at the next
  frame's start). The member entry is resolved from the session manager's member list **at each send, in that task**,
  and never kept; nothing is sent while the session is joining, leaving or changing its roster (the claim waits for
  the next frame; the resends below cover it), nor to a member no longer in that list.
- **The fast message** (our own bytes, never a game struct or a pointer), one game message type no game code uses
  (research 2), two kinds:
  - `claim`: magic, version, kind, the sender's **boot id** (a random u32 drawn at the game's start), the claim seq
    (u32), the enemy's handle (u64), the shared-clock time T of the parry, the parried copy's animation id and time
    into it (for logs). **No attack values**, unless research 1 finds a reader of the struct that the constructor's
    defaults plus this game's own reads cannot satisfy.
  - `ack`: magic, version, kind, the claim's boot id and seq, the outcome code. Sent by the owner for **every** copy
    of a claim it reads (a lost ack is answered again by the next resend).
- **Who is sent a claim**: the one peer whose fresh hello offers `PARRY_APPLY` (spec 02's `parry_apply_peer()`; per
  pair, README D1). In build 24's one-link topology that is the side-channel partner. No forwarding: a claim that
  reaches a game which does not run the enemy is refused "not run here" (README D3).
- **Lost on the network: a burst, then resends until answered** (README D7). The game link is unreliable (live;
  research 8 confirms it for our type). The claim goes out in three consecutive frames (the burst), then again every
  100 ms with the same boot id and seq until its `ack` arrives, for up to 3 s, stopped early by a load on this game,
  the peer's load word, the session's end, or any link-end event the fix batch's spec 01 logs (the link to that peer
  ended, channel 0 closed, a LEAVE-REQUEST or TEARDOWN). Fix 01 is built first: with its refusing session-request
  callback, even a send that races a session end can only meet a refused request on the other game, never build 23's
  crash. Why: ruling 2 makes the parrier's verdict final and the owner said "The
  parry may arrive late"; a late claim is a slower stagger, never a lost one. The owner applies each (boot, seq) once
  (dedup below), so a resend never staggers twice. The cost: under 100 bytes a copy, about 3 to 6 copies per parry at
  the usual round trip. Only a link outage longer than 3 s loses a claim; then that parry is as today (no stagger on
  the owner, the parrier took no damage), and both logs show it.
- **The owner's receive, lock-free.** Research 2 picks the carrier. With (a) (our own per-member read of our type,
  called from the apply task itself), there is no queue at all. With (b) (taken out below the game's queue on the
  network side), the carrier writes each copy into a **fixed ring of atomic slots** (32), drained by the apply task;
  no lock anywhere, so no copy is ever dropped for contention. Only a full ring is counted (`ring full`); the resends
  recover it.
- **The apply point** (research 3): a registered task in a named phase (or a hook in the game's own network-hit task
  `0x14050F520`), proven statically to run where the character and damage updates run and not alongside them. Each
  claim is checked and applied there, at most one frame after it arrived. Our apply code runs only inside that task:
  the task sets a flag on entry and clears it on exit, and the apply refuses anything outside it (row `not in the
  apply task` below; this replaces the earlier thread-id comparison, which is ill-defined when the game's tasks run on
  several workers).
- **Dedup first, then the checks.** On each copy: `SeenClaims` by (sending member, boot id, seq). **The first copy to
  arrive decides the outcome** (applied, or one refusal with its reason); every later copy is a repeat: counted, never
  applied or re-checked, and answered with the same outcome in its `ack`. Each (boot, seq) gets exactly one answer.
  Entries live 10 s; a member's entries are cleared when it leaves or joins the roster; the boot id keeps a restarted
  parrier's seq 0 from looking like a repeat.
- **The state checks** (the only ones; ruling 2). Each refusal is logged with its reason and answered to the parrier
  (its `ack`, and spec 04's answer word); none is about timing:

  | check | refuse as | why a stagger here is impossible or breaks the game |
  | --- | --- | --- |
  | the claim's sender is a member of this session (the link member resolves to a player in the roster) | `not in session` | ruling 2's own check: a claim can only describe a parry by a player of this session |
  | the claim decodes (magic, version, kind, length) | `unreadable` | nothing to apply |
  | the apply runs inside the apply task (research 3) | `not in the apply task` | calling into the enemy's damage module outside the game's own phase can meet it mid-update and corrupt it (a crash catch_unwind cannot catch). On the first such refusal the game also **takes `PARRY_APPLY` out of its hello** (peers fall back to spec 04's logged claim words) and logs one warn line |
  | this game is in a world and not loading | `loading` | during a load the enemy's character is being torn down or built; calling into it can crash |
  | the handle resolves to a character that is not a player (the guarded lookup plus a class check, research 6) | `gone` | there is no enemy to stagger; a handle that names a player is no enemy |
  | this game runs the enemy (01's research 5 read) | `not run here` | a stagger made on a copy is overwritten by the owner's sync and shows a false stagger here only |
  | the enemy is alive (HP above 0) and not in its death animation (research 6) | `dead` | a parried reaction would cut the death animation and the game's death handling (drops, runes, boss end) that runs from it |
  | the enemy is not in a scripted phase change or cutscene (research 6), and no cutscene plays on this game (`cutscene_watch::playing()`, the read the fix batch's spec 04 also uses) | `scripted` | a stagger interrupting a boss's scripted transition can leave its script stuck or skip a phase (build 23: Godrick's phase-2 cutscene played on the host while its player lay dead and held). Narrow on purpose: ordinary attacks and event animations that carry a parry window are never refused by it |
  | the enemy is not in a throw, as the thrown or the thrower, read from the throw module or the paired-animation state, **never from action-modifier bits 2/3** (research 6) | `in a throw` | a throw is a paired animation of two characters; a stagger on one breaks the pair (stuck or misplaced characters). The game's own bit-2/3 guard in the apply cannot be relied on: `crit_coop` clears bit 3 on open-field enemies every frame |
  | the enemy is not already parried: its latch (+0x214 bit 4) is set, **or** a parried reaction is pending in its action-flag module, **or** it plays its parried animation class (research 4 and 6) | `already staggered` (logged as applied once) | ruling 2's "apply once": the owner's own game parried the same swing (possibly earlier in the same frame, before any animation changed) or a copy got there first; a second stagger would restart it. A latch still set from an earlier parry refuses as vanilla does at `0x14044B526` |
  | the parrier's character is present on this game, alive or dead (research 1) | `parrier not here` | only if research 1 shows slot 7 or the reaction code needs the attacker character; a parry by a player who left the session cannot be replayed |
  | this game's copy of the parrier can be slot 7's attacker: its team type and chr type are ones the reaction code accepts (research 1(e), with the fix batch's spec 04 R4) | `parrier copy not hostile` | only if research 1(e) shows slot 7 or the reaction code refuses an attacker of a team or chr type the owner's copy of a player can hold (fix 04's R4 reads both as the host holds them, before and after a death reload; build 23's copies were chr type 0 or 1). Then a stagger is impossible (the game's own reaction refuses it): an honest refusal instead of an `applied` that never staggers. Logged with both values; the copy's type itself is fix 04's R4 and a later plan's |
  | the enemy has a parried reaction at all (research 7) | `no parried reaction` | only if research 7 shows the game's reaction code misbehaves without one; else not checked |

  **Not checked, on purpose** (ruling 2): whether the enemy is parryable now or was within any time, whether it is
  still in the same animation, how old the claim is, how many parries the enemy took lately, the angle between
  parrier and enemy, **whom the enemy's AI is targeting** (a claim needs no target: the guest parried a swing that met
  it on its own screen; the stagger is a damage-module reaction, not an AI choice; report 10's question belongs to the
  fix batch's spec 04), and whether the swing already hit someone on the owner's game (the owner's player, a spirit ash,
  an NPC summon): **both stand** (the parrier's parry is true on its screen; the other hit on its own).
- **The owner's own parry of the same swing**: caught by `already staggered` in either order and in the same frame.
  Claim first: the apply sets the latch, so the owner's own parry block finds it set (`0x14044B526`) and does not
  parry again. Own parry first: its latch (set synchronously by the block) or its pending reaction refuses the claim.
- **The apply** (route ii), at the apply point, the parried side's steps of the parry block in the block's order
  (research 1 confirms each; the force-parry block `0x14044B289` is the template):
  1. construct the struct with the game's constructor `0x1405294B0` in a buffer of ours of the game's size, behind a
     drop guard that runs the destructor `0x140529660` on every path (applied, refused late, or a panic in our code);
  2. fill what the reaction readers read (research 1): kind 0x40 at +0x34, the direction +0x1C0, +0x24..+0x26,
     +0x40/+0x44, +0x208/+0x20C, the flags +0x259..+0x267 as the parry block leaves them, positions from this game's
     reads of its enemy and its copy of the parrier;
  3. **only if research 1 shows slot 7 alone does not request the parried reaction**: call `0x140445FA0(enemy's
     damage module, struct)` directly, with +0x25E/+0x25F still clear as in the block. **Never slot 9**: its
     `parryable` and angle test against this game's late copy is exactly the timing check ruling 2 forbids;
  4. write 0x0101 to +0x25E/+0x25F;
  5. call the enemy's damage module slot 7 through its vtable with this game's copy of the parrier in rdx;
  6. set the enemy's latch (+0x214 |= 0x10), always, exactly as the block does right after slot 7 (part of the
     approved parry hit; it is what keeps the owner's own parry test from a second parry);
  7. the destructor (the drop guard).
  **Not replayed, on purpose**: `0x1404449D0` (the parrier-side may-hit test: the parrier's game ran it and passed;
  its verdict is final. Research 1 records what it reads; a state there whose failure means a stagger is impossible or
  harmful, not timing, becomes its own row in the table, read without calling it) and `0x1404455F0` (the parrier's
  side: the parrier's own game ran it on the real parrier; on the owner's copy of the parrier it would be overwritten
  by that player's sync). No lock held across the calls; `catch_unwind` around our code (it cannot catch an access
  violation inside the game, which is why research 1-3 must settle before code).
- **The answer**: the `ack` on the game link (above, ends the resends) and the side-channel answer word (kind 50, its
  format in spec 04; sent with `parry_claims` on whatever `parry_claim_watch` says) with the seq and `applied`,
  `already staggered` or the refusal, so both logs carry it. Nothing but the resend stop acts on an answer.
- **Off**: with `parry_claims` off at start, the claim capture, the receiver's take-out and the apply are not
  installed, and the hello does not offer `PARRY_APPLY`. A received fast message with the switch off (cannot happen
  with the hello rule) is dropped by the receiver if it is installed, or never read by the game (research 2).

## Research Before Code (read-only, mandatory; PORT item 141)

Listings stay in the session scratchpad; the PORT item records addresses and words only. Steps 1-4, 6 and 8 must each
end in a safe answer, or **the spec stops and is reported** (no workaround, README D5).

1. **The struct and the reaction request.** Template: the force-parry block (`0x14044B289`: constructor `0x1405294B0`,
   +0x34 = 0x40, destructor `0x140529660`) and the 0x0F receive (`0x14050F7F6`..`0x14050F88F`). Answer:
   (a) does slot 7's path (`0x140444BD0` with network flag 1 -> `0x140449E10` -> `0x140446D90`) request the parried
   reaction for a parry struct: `0x140446D90`'s tail condition on +0xD9 and the stack argument `0x140449E10` passes;
   (b) is slot 9's success path (`0x140445FA0`) where the stagger normally comes from; if so, the apply calls
   `0x140445FA0` itself before +0x25E/+0x25F are written (step 3 above), and whether calling it once more on slot 7's
   tail (if that tail also calls it) is harmless;
   (c) which fields `0x140445FA0`, `0x140446160`, the apply and the reaction code read (the list in the apply's step 2,
   completed), and which of them the constructor's defaults plus this game's reads fill; attack values travel in the
   claim only for a reader they cannot satisfy;
   (d) the struct's size (from the constructor and the stack frames that hold it) and whether it holds pointers;
   (e) whether rdx (the parrier) must be a live character or only supplies a position and a team, and which of the
   attacker's fields slot 7 and the reaction code read (team type, chr type): with the fix batch's spec 04 R4 (the
   guest copy's chr type and team type as the host holds them, before and after a death reload, in PORT item 129),
   this decides whether the `parrier copy not hostile` row is needed;
   (f) what `0x1404449D0` reads (for the "not replayed" note and a possible state row);
   (g) the handle: that the claim's handle is the one the game's own cross-game records (the 0x0F victim, 0x04) use
   for every kind of character a guest can parry (field enemies, bosses, event-spawned adds, boss summons), so the
   owner's lookup finds the same character.
   **Stop** if slot 7 alone gives no stagger and `0x140445FA0` cannot be called safely, if the struct cannot be made
   from the constructor, our reads and the claim, if it holds pointers the owner cannot fill with its own objects, or
   if handles can differ between games for parryable characters.
2. **The carrier.** A message type below the receive layer's per-type bound (one byte, below 0x7C) that no game code
   reads or sends (a scan of every caller of the read and send helpers for their type bytes, as net_trace lists them)
   and that **no handler's or queue's type range covers** (a range check or a table index that would reach it);
   `0x140CB2130`'s arguments for one member; how to resolve the member entry from the session manager's member list
   at each send in the send task, and the session states (joining, leaving, roster change) in which nothing is sent;
   the mapping from the side channel's partner (its Steam id) to the game's member entry. On the receiving side, pick
   one: (a) our own call of the per-member read for that type once a frame in the apply task (it then passes
   `gate_read` like any read), or (b) taking the type out below the game's queue before any handler sees it, into the
   lock-free ring. Whether an unread type piles up in the game's queue (with (a) we read every frame; the hello rule
   keeps every other game from being sent one). **Stop** if no type is provably unused and in bounds, or neither (a)
   nor (b) is safe.
3. **The apply point and the send point.** Which task runs the hit test (`0x14044AF50`'s callers up to the task's
   registration) and the network-hit task `0x14050F520`, in which named phase (`CSTaskGroupIndex`), and the order of
   the named phases against DmgMan's task in one frame. Pick (i) the apply point: a registered task of ours in a named
   phase, or a hook in `0x14050F520`'s task, proven to run on the task that owns the character and damage updates and
   not alongside them (the task system's phase order, not a thread id); (ii) the send point: a named phase after
   DmgMan in the same frame (the same task as the apply is fine). Name `crit_coop`'s phase (`WorldChrMan_PostPhysics`)
   against the apply point's phase. A task in a named phase is a new `Feature` registered by `app.rs`
   `build_features` (build 23's per-frame module ticks run in `FrameBegin` from `features/session_actions.rs`, where
   the fix batch plans its `boss_watch` tick too). **Stop** if no such point is found.
4. **A second stagger.** When the latch (+0x214 bit 4) is cleared, and where a pending parried reaction sits in the
   action-flag module (written by `0x140446160`) until the next behaviour update, so `already staggered` reads it. The
   apply always sets the latch (it is part of the block); this step only says when it clears (a stale latch refusing a
   later claim matches vanilla, which refuses on it at `0x14044B526`). **Stop** if the pending reaction cannot be read
   and the latch does not cover the window before the animation changes.
5. **Riposte alignment and the parrier's copy** (reported; a stop only where the apply could break the game).
   (a) How a copy handles an incoming animation start (0x46/0x47) for the animation it already plays: restart or
   ignore. That decides whether the parrier's locally staggered copy **hitches** when the owner's stagger start arrives
   about a round trip after the press. Size it (ms and what is seen) and record it in the PORT item; it does **not**
   stop the code (README D4, decided by the owner: "We will test it with the hitch"; nothing is built to hide it).
   (b) What the throw start (0x12, PairAnimStateUpdate) receive checks on the target and on the thrower's copy,
   including any state that `0x1404455F0` sets only on the parrier's own game (it is not replayed on the owner);
   whether a 0x12 that arrives early or late against the owner's stagger is forced, deferred or refused; and whether
   any outcome can leave a paired animation half-started (**stop**). Quantify the riposte window's start and length
   against the live jitter: the claim pays one way plus up to a frame to the apply point plus 17-34 ms for a lost
   burst copy, the 0x12 only its own one way (38 to over 100 ms live), so an earliest riposte can reach the owner about
   50-80 ms before the owner's enemy is that far into its stagger; and the other way, if (a) restarts the parrier's
   copy, its window moves about a round trip later. Both numbers go into spec 04's riposte line. A riposte merely
   refused (its damage, an ordinary 0x0F, probably lands anyway; inferred) is reported: riposte acceptance is a later
   build's (ruling 6).
6. **The state reads.** For each check in the table, a read with no game call (or the guarded handle lookup from the
   apply point): the class check on the handle (not a player); alive and the death animation; **`scripted`**: a read
   that is true in the phase transitions of the parryable bosses (Margit at least) and **false in every animation that
   carries a parry window** (shown for those bosses' parryable attacks), or a static proof that the game's own reaction
   code already refuses a parried reaction in those transitions (then no row); **`in a throw`** from the throw module
   or the paired-animation state, as thrown and as thrower, never from action-modifier bits 2/3; the parried stagger
   (the latch, the pending reaction, the animation class). **Stop** if `dead`, `scripted`, `in a throw` or `already
   staggered` cannot be read this way; there is no fallback.
7. **The game's own guards.** What slot 7 and the apply already refuse on their own (invincibility, a dead target, the
   "no parried reaction" case). Record the apply's bit-2/3 guard and that `crit_coop` clears bit 3 on open-field
   enemies, so the `in a throw` row **stays**. Otherwise a check the game makes reliably itself is not duplicated in
   ours, and a case the game handles badly gets its row in the table.
8. **The link.** Whether a `0x140CB2130` send of our type is unreliable and unordered (as live for the game's), its
   size limit, and that the game never resends it; so the burst, the resends and the dedup are right. **Stop** if a
   send of an unknown type can reach a handler of another type.

## Changes

### `crates/unseamless-core/src/combat.rs`

`FastClaim`, `EnemyState`, `Refuse` and `state_check` below are written by spec 04 (built first, and it needs them even
if this spec stops at its research); this spec adds the rest of the block and uses those four as they are.

```rust
/// The fast message's bytes (ours): a claim or an ack; encode and decode, pure; junk, short messages, unknown kinds
/// and unknown versions refused.
pub struct FastClaim { pub boot: u32, pub seq: u32, pub handle: u64, pub at_ms: u64, pub anim: i32, pub into_ms: u32 }
pub struct FastAck { pub boot: u32, pub seq: u32, pub outcome: u8 }
pub enum Fast { Claim(FastClaim), Ack(FastAck) }
pub fn fast_bytes(m: &Fast) -> Vec<u8>;  pub fn parse_fast(b: &[u8]) -> Option<Fast>
pub const BURST_COPIES: u8 = 3;  pub const RESEND_MS: u64 = 100;  pub const RESEND_FOR_MS: u64 = 3000;
/// The parrier's resend schedule for one claim: burst frames, then every RESEND_MS until acked, stopped, or past
/// RESEND_FOR_MS.
pub struct Resend { .. }  // due(now_ms) -> bool; acked(); stop(why)
/// The owner's state reads for one enemy at the apply point (research 6).
pub struct EnemyState { pub in_session: bool, pub in_apply_task: bool, pub loading: bool, pub resolves: bool,
                        pub not_player: bool, pub runs_here: bool, pub alive: bool, pub dying: bool,
                        pub scripted: bool, pub in_throw: bool, pub latched: bool, pub reaction_pending: bool,
                        pub parried_anim: bool, pub parrier_here: bool, pub parrier_usable: bool,
                        pub has_parried_reaction: bool }
pub enum Refuse { NotInSession, Unreadable, NotInApplyTask, Loading, Gone, NotRunHere, Dead, Scripted, InThrow,
                  AlreadyStaggered, ParrierNotHere, ParrierCopyNotHostile, NoParriedReaction }
/// The state checks, in the table's order; no time enters it.
pub fn state_check(s: &EnemyState) -> Result<(), Refuse>
/// Claims seen, by (member, boot, seq), 10 s: the first copy's outcome is kept and returned for every repeat.
pub struct SeenClaims { .. }  // seen(member, boot, seq, now_ms) -> Seen { First, Repeat(outcome) }; forget(member)
```

### `crates/unseamless-coop/src/combat_watch.rs` (01's file)

- **Capture**: in 01's hook at a parry return site with the conditions above: the claim's values into the capture
  ring (four atomic slots; a full ring is counted).
- **Send** (the send task, research 3): each new claim with `parry_claims` on and a `parry_apply_peer()`: the member
  entry resolved now; the burst in this and the next two frames, then the resends until the ack; one log line per
  claim. Told to spec 04 (its claim line).
- **Receive and apply** (the apply task): the carrier (research 2), `SeenClaims` first, then `state_check` with the
  reads of research 6, the apply (research 1, 3, 4) with the destructor's drop guard, the `ack` and the answer word,
  the lines; the apply's own stagger check (the enemy's animation over the next 10 frames). The hit hook sees our own
  slot-7 call: it marks that hit `from a claim` (01's P2) and does not treat it as a game parry (its `[rsp]` is ours,
  not a parry site). On the parrier: an `ack` ends that claim's resends.
- Roster leave or join: `SeenClaims::forget(member)`.

### `crates/unseamless-coop/src/net_trace.rs`

- Research 2's carrier: with (a), the per-member read of our type once a frame in the apply task (it passes
  `gate_read`); with (b), the take-out below the game's queue into the lock-free ring. P3 lists the type in fights.

### `crates/unseamless-coop/src/combat_caps.rs` (spec 02)

- The hello carries `PARRY_APPLY` when `parry_claims` is on, 01's hit hook is in, the receiver is in and the apply
  point is in, and no `not in the apply task` refusal happened this session.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `ParryClaims` (184); `LIVE_NAMES`: `("parry_claims", "when this game's player parries its copy of an enemy
  another game runs, that game is told at once over the game link (resent until answered) and puts its real enemy
  into the parried stagger, refused only when a stagger is impossible there (dead, scripted phase change, in a throw,
  already staggered, loading); a game whose hello does not offer it keeps vanilla parries (combat_watch.rs)")`.
  `LIVE_ON`: `true`. Stamp `[defaults 2026-12-07v]`. `pub fn live_parry_claims()`; counted by 01's at-start rule for
  the hit hook.

### `scripts/port/check-source.cjs`

- The arity rows of every game call: the send `0x140CB2130` (5), the constructor `0x1405294B0` (1), the destructor
  `0x140529660` (1), `0x140445FA0` (2, if research 1 keeps it), slot 7 through the vtable (3), the read if (a); every
  new prologue (the apply point's hook if it is a hook, the take-out if (b)).

### `docs/PORT-2.7.2.0.md`

- Item 141: the research answers, the carrier, the struct, the apply point and the send point with their phases
  (and `crit_coop`'s), the state reads, the exact list of calls and writes route (ii) makes, and the owner's approval
  of them (ruling 4, for this purpose only; any other call or write needs its own approval).

## Live Switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `parry_claims` | 184 | on | behaviour | no claim captured or sent, none applied, not offered in the hello: parries as today |

Stamp `[defaults 2026-12-07v]`. Nobody toggles it (ruling 1): a rollback is a patch that ships it off. If this spec
stops at its research, 184 and stamp v are not added (README).

## Log Lines

- install: `combat: parry claims ready (receiver {a|b} for type {t:#04x}, apply point {phase or site}, send point
  {phase})` / `log::warn!` `combat: parry claims not installed ({the apply point reads differently|no receiver})`
- parrier: `combat: parry {seq} {t} ms ({clock}) - claimed to {tag} (enemy {h:#x}, anim {id}, {e} ms in)`;
  `combat: parry {seq} - not claimed ({no peer applies claims|switch off})` (once a session, then counted)
- owner: `combat: claim {seq} from {tag} for enemy {h:#x} - applied (arrived {d} ms after T; anim at arrival {id};
  own parry {none|at {t2} ms ({d2} ms before|after T)}; that enemy's hits since its anim began {n})`
- owner: `combat: claim {seq} from {tag} - refused ({reason})` / `- already staggered (own parry at {t2} ms): applied
  once`
- owner: `combat: applied parry stagger on enemy {h:#x} ({anim before} -> {anim after} within {f} frames)` /
  `log::warn!` `combat: claim {seq} applied but enemy {h:#x} not staggered within 10 frames`
- owner, once: `log::warn!` `combat: a claim reached the apply outside its task - parry claims taken out of the hello`
- owner, every 5 s while any came: `combat: claims: {n} applied, {r} refused, {p} repeats, {f} ring full; arrival
  after T p50 {a} ms, p90 {b} ms`
- parrier: `combat: parry {seq} - {tag} {applied|already staggered|refused ({reason})} after {c} copies` (the ack) /
  `combat: parry {seq} - no answer from {tag} after {c} copies in 3 s` (only after the last resend)

## Failure Paths (what the players see)

- **Applied** (the usual case): the parrier sees its parry and the stagger at once; the owner sees its enemy
  staggered together with the parrier's parry animation, about 140-195 ms after its own view of the swing's parry
  moment; the swing may seem to pass through the parrier first (accepted, ruling 4).
- **The swing already hit someone on the owner's game** before the claim arrived (the owner's player, a spirit ash,
  an NPC summon): both stand; the enemy is still staggered.
- **The owner's own game parried the same swing**: one stagger (`already staggered`), in either order, also in the
  same frame.
- **A refused claim** (gone, dead, scripted phase change, in a throw, not run here, a load): the parrier keeps its own
  parry and its local stagger (no damage taken); the real enemy carries on, as today, and the parrier's copy follows
  the owner's sync.
- **A load** on the owner (a trip, a death's respawn load): a claim decided during it is refused `loading`; after the
  load the enemy is gone or reset anyway. The parrier stops resending on its own load or the owner's load word. The
  parrier cannot parry during its own load.
- **Death hold** (`boss_rules`' held death): the owner's player dead and held does not matter, its game still runs
  its enemies (live: the boss stayed the host's after the host died), so claims apply as usual. The fix batch's spec
  05 (`hold_by_place`) holds a dead host more often while the guest fights, and its spec 04 (`boss_retarget`, if its
  research lets it be built) turns a boss away from a dead, held host: the guest fighting on alone is then the usual
  case for claims, and they apply as usual.
- **The boss is not targeting the parrier** (report 10, the fix batch's spec 04): if it never swings through the
  parrier, nothing is parried and nothing is claimed; if the parrier steps into a swing aimed at someone else and
  parries it on its own screen, the claim applies like any other (no target check); the stagger does not change the
  boss's target. A boss holding a dead, held host or no target does not swing; with fix 04's `boss_retarget` built it
  turns to the guest and claims follow, with it reserved the boss stays as in build 23. Spec 04's claim line names the
  boss's target at arrival (from fix 04's `boss_watch`). The parrier dying
  after its parry: the claim applies with its copy, alive or dead, as the attacker (research 1); a parrier who left
  the session: `parrier not here` (only if the call needs it).
- **Boss phase change**: a claim reaching a boss that has entered its scripted transition meanwhile is refused
  `scripted`; the parrier's copy follows the boss into the transition.
- **Three or more players**: claims between the games that hear each other's hellos (README D1); a claim to a game
  that does not run that enemy: `not run here`, the parry stays vanilla; a third player sees the stagger through the
  owner's normal sync (two trips for a guest-to-guest view); a third player's own parries stay vanilla.
- **A build 23 peer**: no hello, so no claim in either direction; its parries of our enemies are decided by our own
  parry test against our late copy of it, as today; ours of its enemies stay local, as today.
- **Lost on the network**: the burst and the resends deliver it later; the stagger on the owner is that much later
  (a slower stagger, not a lost one). Only a link outage longer than 3 s loses it; then that parry is as today and the
  parrier's log says `no answer`.
- **The parrier's copy hitches** when the owner's stagger start reaches it (research 5a): sized by research 5a and
  accepted for the test (README D4, decided by the owner: "We will test it with the hitch"; nothing is built to hide
  it); spec 04's line around each claim shows it live.
- **Something goes wrong live** (a stuck boss, a crash in the apply): nobody toggles anything; a patch ships
  `parry_claims` off (ruling 1), and parries are as today.

## Tests

`unseamless_core::combat::tests`
- `a_fast_claim_and_ack_round_trip_and_junk_short_unknown_kinds_or_versions_are_refused`
- `three_copies_of_one_claim_apply_once` (and a resend after 9 s is still a repeat)
- `a_claim_resent_after_a_lost_burst_applies_once` (the burst lost, the third resend arrives: applied; later resends
  repeats with the same outcome)
- `resends_stop_at_the_ack_at_a_load_or_after_three_seconds`
- `a_refused_first_copy_decides_the_claim` (first copy `loading`, a later copy with every check passing: still
  refused, answered the same)
- `a_restarted_parrier_seq_zero_is_not_a_repeat` (a new boot id with seq 0 after an old boot's seq 0) and
  `a_member_leaving_forgets_its_claims`
- `each_state_refusal_has_its_reason` (not in session, unreadable, not in the apply task, loading, gone, a player's
  handle, not run here, dead, dying, scripted by the enemy's state and by a cutscene on this game, in a throw as
  thrown and as thrower, already staggered by latch, by a pending reaction and by animation, parrier not here, parrier
  copy not hostile)
- `a_claim_on_an_enemy_being_riposted_is_refused_with_crit_coop_on` (bit 3 clear, the throw module says thrown:
  `in a throw`)
- `own_parry_and_claim_in_the_same_frame_stagger_once` (both orders, before the animation changes: the latch or the
  pending reaction refuses the second)
- `a_late_claim_still_applies` (T two seconds before arrival, every state check passing: applied)
- `a_claim_for_an_enemy_not_parryable_now_or_in_another_animation_still_applies` (no timing or animation check)
- `a_claim_after_the_swing_hit_someone_here_still_applies` (both stand)
- `a_claim_on_a_boss_targeting_someone_else_still_applies` (no target check)
- `resends_stop_at_a_link_end` (link end, channel 0 close, LEAVE-REQUEST, TEARDOWN, the member gone from the list)
- `only_the_main_players_parry_of_a_copy_not_run_here_is_claimed` (a parry of an enemy run here, a spirit's parry and
  a parry of a player are not claimed)
- `a_claim_is_sent_only_to_a_peer_whose_hello_offers_parry_apply`

In the coop crate (host-side, no game): `the_apply_runs_the_destructor_on_every_path` (applied, refused after
construction, a panic in our fill), with the game calls behind a test seam.

`solo_rules::live_default_tests`: `parry_claims_sits_after_parry_claim_watch` (184, on; pins the stamp `[defaults
2026-12-07v]` and the table's end, 185 entries).

## One-Run Proof

Normal play, no test sheet (nothing toggled, no parry count asked): play as usual; parryable field enemies and whatever
parryable boss comes next (the playthrough is past Godrick); the guest parries **on its own timing** whenever it would,
and ripostes when it can.
- Every claim has a matching outcome: a `claimed to` line on the parrier, an `applied` or `refused ({state reason})`
  line on the owner, and the ack line back on the parrier, matched by seq on the shared clock.
- One stagger per claim: no second stagger start on the owner within that stagger (P1: no own parry of the enemy
  after the claim; `already staggered` lines only where the owner's own test was first).
- The claim's arrival after T is logged as a number (p50 and p90 in the 5 s line); **no pass mark on it**.
- Refusals carry state reasons only; no `scripted` or `in a throw` during plain swings.
- No stuck or snapping boss (the host's words); no HP drop of the boss from the apply itself (P6).
- Ripostes: the guest's 0x12 read on the host after the claim (P3), its lead against the stagger's age (spec 04), the
  boss's HP drop on both (P6).
- If a guest-run field enemy is parried by the host, the same lines with the roles swapped.

Disproven by: `applied` with no stagger (research 1 wrong), a double stagger (research 4 wrong), a stagger followed by
a stuck boss or a riposte that leaves it stuck (research 5 or 6 wrong), a crash in the apply (research 1-3 wrong), or
claims never arriving while the side channel works (research 2 or 8 wrong).

## PORT Item

- Item 141 (above): research answers first, then the design as built.

## Not Doing / Still Unknown

Not doing
- No timing window, age limit, "same attack only", angle test or per-enemy rate on the owner (ruling 2); never slot 9.
- No replay of `0x1404449D0` or `0x1404455F0` (the parrier's game ran them).
- The host's own parries of host enemies, and a guest's parries of enemies its game runs: vanilla already.
- No apply for guard recoil, deflects, stance breaks or riposte acceptance: build 24 logs them (01's P7, ruling 6); a
  later build, after the owner sees the parry working.
- No undoing of the parrier's local stagger after a refusal (its copy follows the owner's sync, as today).
- No forwarding of a claim to a third game; no side channel to every player (a later build).
- Route (i), the vanilla 0x0F record: it cannot carry a parry (What Is True Today).

Still unknown (research answers these before code; the logs confirm them)
- Whether the owner can make the parry hit itself safely (research 1-4, 6, 8: the stop rule).
- How large the parrier's copy hitch is (research 5a, README D4) and whether ripostes are accepted early in the
  owner's stagger (research 5b).
- How a parried boss looks on the owner's screen one way late, boss by boss (the owner judges it live).

## Implementation Notes

**Stopped at its research (2026-12-07, par24 combat copy; PORT item 141; nothing built, NOT run in game).** The
"Research Before Code" was done read-only against the 2.7.2.0 executable (listings in the session scratchpad,
play10/r05). The stop rule applied, so this spec ships as its own Status line says: build 24 without the apply,
parries as today, spec 04's claim logging still running (README D5). Reported, not worked around.

- **Why it stopped (research 6, with research 4's answer).**
  - `scripted`: no read. The reaction request (`0x140445FA0`) and the pending-reaction writer (`0x140446160`) test no
    phase or event state (their only state tests are HP 0, ChrIns +0x1C4 bit 0x20 with module +0x68, and +0x263);
    whether a boss plays the parried reaction in a phase transition is its behaviour scripts' and animation data's
    business, outside the exe. Neither "a read true in Margit's transitions and false in every parry window" nor
    "the reaction code refuses there" can be shown statically. `cutscene_watch::playing()` covers only the cutscene
    half.
  - `already staggered`: the latch (action-flag +0x214 bit 4) and the pending reaction (CSChrActionFlagModule +0x34;
    99999 none; parried ids 5 or 0x3F3-0x3F5) are readable, but both are gone after the event pass that follows the
    game's consume of the reaction (the latch is cleared there when nothing is pending). The stagger animation itself
    has no exe-level mark found. So an owner's own parry of the same swing, consumed a frame or two before the claim
    arrives, cannot be refused by a read: a double stagger, which ruling 2's "apply once" forbids.
- **What passed.** Research 1: slot 7 alone requests the parried reaction (the apply's tail into `0x140445FA0`) for a
  parry struct built from the constructor; the vanilla block requests it twice (slot 9, then that tail); the struct is
  0x270 bytes, owns nothing (the destructor is a bare return), and the game's own force-parry block uses only the
  constructor and kind 0x40 (research 1 (a)-(d); (f) recorded). Research 4: the latch's clear and the pending id are
  charted. Research 6: `dead` (HP) and `in a throw` (spec 04's throw-node read, both roles) are readable. Research 7:
  a dead target gets reaction 2 or 9, never the parry; every damage module has a parried reaction.
- **Open (research 1 has NOT ended in a safe answer).** 1(e): whether the attacker passed to slot 7 must be a live
  character and which of its fields the reaction reads. 1(g): whether handles are equal across games for every
  parryable kind (spec 04's owner line answers it in the logs). 1(g) is one of research 1's own stop conditions, so a
  later plan settles both before it builds anything, whatever lifts the research-6 stop.
- **Not pursued after the stop:** research 2 (the carrier; noted: the per-member read classifies types 3..0x78 by a
  byte table, which a carrier type must also pass), 3 (the apply and send points), 5 (riposte alignment, the hitch),
  8 (the link). Their answers could not lift the stop.
- **Deviations from the Changes section:** none of it was built. No `parry_claims` switch (184 and stamp
  `[defaults 2026-12-07v]` not added; this copy's table ends with spec 04's `parry_claim_watch`), no `fast_bytes`,
  `Resend` or `SeenClaims` in core, no capture, receiver, apply, net_trace carrier or check-source rows. Spec 02's
  `parry_claims`, `claim_receiver` and `apply_point` stay false, so `PARRY_APPLY` is never offered and spec 04's
  `carrier` always picks the side-channel word. No source file changed.
- **What would lift the stop** (a later plan, logs from normal play, nothing toggled): on the enemy's owner, per boss,
  the candidate exe-level states at each animation start (to find one set in the transition animations and clear in
  those spec 04's record marks `parryable`), and the latch / pending-id timeline around each own parry (when the latch
  clears after the consume, and whether the parried stagger's animation id is stable per enemy, so `already
  staggered` could be charted by animation from the logs). Spec 04's record already keeps the latch and the animation
  per frame for enemies near a player; the pending id (+0x34) is the read it lacks.
- **Review fixes (2026-12-07).** Research 1 split into answered (a)-(d), (f) and open (e), (g) above; the Status line
  opens with the stop; `solo_rules::parry_claim_watch_off_at_start`'s doc comment no longer counts `parry_claims` (it
  exists only if this spec is built); the stop's own listings (latch clear, consume, both event passes, the
  parried-reaction slot) were saved to play10/r05 and recheck PORT item 141's research 4 and 6: the stop stands.
  Not done here (left open): research 2, 3, 5, 8 and 1(e), 1(g) (they cannot lift the stop; a later plan redoes them
  against its own design), and the log lines that would lift it (new code needs its own plan).

**Merged into build 24 (2026-12-07):** Nothing to merge (stopped); no 184 and no stamp v, so the build ends at 183 with
`[defaults 2026-12-07u]`. The table's end (184 entries) and the final stamp `[defaults 2026-12-07u]` are pinned by the
combat batch's `parry_claim_watch_sits_after_smooth_enemy`; gates run on the merged tree (PORT item 141).
