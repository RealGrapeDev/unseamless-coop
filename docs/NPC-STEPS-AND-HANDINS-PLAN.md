# NPC states and quest hand-ins (plan, 2026-12-03; built the same day, not tested: see the end)

You asked: research and plan #1 (NPC states doubling up, risk B1) and #2 (quest hand-ins: "when the host gives items
to NPCs like that for a quest it could take them from the Guest if the guest is on the same step / also has the item
... if the guest doesn't have the item but the host does it won't let them continue unless the guest goes and grabs
the item or the guest leaves").

Already built today (not in this plan): #3, main-story flags go host to guest only (PORT item 85), and a bug the
hand-in research found: a hand-in was sent to the partner as a gift, so the partner GAINED the item the host handed
in. A hand-in is now logged and never copied.

Research notes (scratchpad, static): npc-state-groups.md, handin-items.md. Labels: STATIC = read in the 2.7.2.0
exe, SCRIPT = public decompile of the game's event scripts, DATA = community quest-flag data.

## What the research found

### How NPCs keep their state

- Each quest NPC has a block of 20 flags (3100-4999). Inside it are two groups where exactly one flag is on: the
  NPC's mood (normal, hostile, dead) and the quest step. Some NPCs also use map flags (8 and 10 digits) for where
  they stand and what they say. (SCRIPT, DATA)
- Every step change is done the same way: "turn the whole group off, then turn one on". The event scripts hold 117
  such groups; a script turned them into a number list (no script text copied). The DLC NPCs and map scripts are
  not in that decompile, so their groups must be learned while playing. (SCRIPT)
- The game's own co-op sync already sends NPC-block steps, offs included, to a guest in the host's world. It does
  NOT send talk-script changes or the NPCs' map flags. (STATIC)

### What goes wrong today

- **Map flags travel "on" only.** An NPC that moves from place A to place B: the other game gets "B on" but never
  "A off". Both on: the NPC shows in two places, in neither, or its quest stops. The guest's own world collects the
  same two-on, because offs are never written there either.
- **The same-step rule only logs.** Your rule says an NPC quest step is shared only when both players are at the
  same step. The code watches and logs it, but nothing enforces it: a talk-script change is shared both ways at
  once, whatever step the other player is at. The game's own sync also writes the host's step on the guest.
- **Half a step can arrive.** Our "changed here in the last 90 s" hold and the "flag set many times" filter judge
  each flag alone, so one half of a step can apply without the other.

### How a hand-in works in the game

- The NPC offers the hand-in only if the talk script's "player has N of item" check passes (the talk condition
  ComparePlayerInventoryNumber). It counts through `0x14024C1B0`, called from the talk code at one place (return
  `0x140EA5425`); 11 other callers (menus, shops, crafting) are separate. (STATIC)
- The hand-in itself is talk command 52, the same game call that gives items, with a negative amount
  (`0x1405EBC80(category, id, -n)`). We already hook that call. (STATIC)
- Which item belongs to which NPC: known for some (Rya's Necklace 8136, Academy Glintstone Key 8109/8174, Deathroot
  2090, Seedbed Curse 8193). The rest (Irina's Letter, Seluvis's Potion, Boc's needles, the grapes, ...) are not in
  the local data. (DATA)

## The plan

### Part 1: share a whole NPC step, all or nothing (#1)

1. **Catch the step, not the flags.** When a script turns a group off and then turns one flag in it on (same frame),
   that is one step: {group range, the flag that was on, the flag now on}. It is sent as one message instead of
   separate flags. Script batches are recognised by where the game's script code calls the setter (two known call
   sites, byte-checked). Map flags set one at a time are grouped the same way when an on and its siblings' offs
   happen in one frame.
2. **Learn groups while playing.** Every group seen is added to a file of learned groups (like the existing learned
   "transient" flags), seeded with the 117 known groups. That covers the DLC and the map scripts.
3. **Apply a step whole.** The other game clears the group exactly as the script did (only the flags that are on),
   then sets the new flag. If any flag of the group changed here in the last 90 s, or any is "transient", the whole
   step waits or is skipped, never half of it.
4. **Your same-step rule, enforced.** For NPC blocks 3100-4999: a step applies only if the other player's current
   step in that group is the one the sender left (both at the same step). Otherwise it is logged ("a different
   step") and nothing changes. The guest's own step is read from its own world with the game's home-world getter
   (built today for world changes), so the host's copy in the session cannot fool it. The game's own sync of NPC
   blocks gets the same check, so it cannot overwrite a "different step" decision.
5. **The guest's own world gets the step too**, offs included, through the same immediate write as world changes.

### Part 2: hand-ins together (#2), your version

1. **Each game knows the other's hand-in items.** Each game sends its counts of the hand-in items (a short list of
   numbers) when the session starts and whenever one changes.
2. **The NPC asks "do you have it?"** On the game whose player is talking: if the item is a hand-in item, the NPC's
   step is the same for both players, and the partner has fewer, the check answers with the smaller count (0 when
   the partner has none). So the hand-in option does not appear, and a notice says "<partner> doesn't have <item>
   yet". If the steps differ, or there is no partner, the game's own answer stands: that player goes ahead alone.
3. **The hand-in happens.** The talker's game sends "handed in <item> x n at <NPC> step <s>". The other game takes
   the same number from its own player, through the same game call, only if it is at that step and holds the item.
   The quest step then moves on both through Part 1.
4. **Mirrored:** a guest handing in in the host's world works the same way.
5. **The item list:** seeded with the known ids and learned from every hand-in seen (solo play too), so the list
   grows by itself. Until an item is in the list, its hand-in behaves as it does today minus the gift bug.

### Choices made without asking (say if you want them different)

- Items stacked in numbers (Deathroot, Seedbed Curse, grapes): the check answers the smaller of the two counts, and
  the same number is taken from both.
- Prayerbooks and scrolls given to merchants (they unlock a shop, no quest step): each player's own, no waiting
  for the partner.
- The storage-box version of the item check is not touched (no talk script was seen using it; it is logged).

## Risks, and what the plan does about them

- **A range that only clears** (a reset, not a group): never treated as a step; only "off then one on" is a step.
- **Overlapping groups** (two NPCs' families share ids): the exact range the script cleared is mirrored, never a
  wider one from the table.
- **The call-site register reads** depend on this game version: byte-checked like every other hook; if they do not
  match, the step capture is off and today's behaviour stays (logged).
- **"Doesn't have it" checks** used by talk scripts for other reasons (an NPC re-offering an item you lack): only
  items in the hand-in list, and only NPCs at the same step, are touched.
- **The item check runs every frame** while talking: a hash lookup and a cached count, no network, no waiting.
- **Untested parts:** both call sites for script batches are static readings; the first test logs every step
  captured and every hand-in check answered, before anything is changed in a way you would notice.

## How a test would show it

1. A quest NPC both players are at the same step with (for example Boc or Rya): the host advances it. Both games log
   one step; the guest's NPC moves too; no NPC in two places.
2. One player ahead with an NPC: the other's game logs "a different step" and its NPC stays where it was.
3. A hand-in (Rya's Necklace): with the item on both, the host hands it in and the guest's copy goes. With the item
   on the host only, the option does not appear for the host and the notice shows.

## What was built (2026-12-03, not tested; docs/PORT-2.7.2.0.md item 88)

Both parts, as planned, behind two new live switches that are on: `npc_steps` (crates/unseamless-coop/src/flag_sync/
npc_steps.rs) and `handins_together` (flag_sync/handins.rs). Differences from the plan text, decided while building:

- **The game's own sync of NPC blocks is not blocked.** It only writes the guest's view of the host's world (which must
  match the host's) and never the guest's own world. The "different step" decision is about the guest's own world,
  which only our same-step-checked write reaches.
- **Map flags in a step still wait 20 s** before they are sent, as single map flags did (setup bursts are not progress).
- **"Same step" for a hand-in** compares the NPC's whole 18-flag block; for a step, only the step's own group. A
  hand-in whose NPC differs in another flag of the block (for example a "talked once" flag) goes alone.
- **A lone NPC flag outside any known group** is still shared as before (there is no group to check it against).
- **Learned groups and hand-in items** are kept in `npc-groups.txt` and `handin-items.txt` next to the logs; a hand-in
  item one game learned is announced to the others with its counts.
