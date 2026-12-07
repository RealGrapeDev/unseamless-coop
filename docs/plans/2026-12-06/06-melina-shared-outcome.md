# 06 - Melina and Torrent: the host's acceptance is shared whole, and probes for seeing and hearing her

Date: 2026-12-06. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: as in 01. Clock: the guest reads 13.26 s ahead (the host's 0x68 send at H 00:19:52.483, the guest's read at
G 00:20:05.748).

Source: the Melina judge (two investigators, one judge; static reads with peek and a call scan, output in the session
scratchpad) and the sweep's point 11.

Owner:
- "The guest melina cutscene worked properly, no black screen. However the guest could not see Melina on the ground
  talking to the Host, nor could the guest hear Melina talking."
- "The guest had their own Melina cutscene when they went into their world, causing them to get the other dialogue
  where melina mentions they have the ring already, like it does in NG+."

Owner's standing rule: shared progress (Melina's Torrent) for both.

## Goal

- Part B (built): when the host accepts Melina's offer, the guest's own save gets the whole accepted state (the
  meeting flags, the acceptance flags and the whistle) once, so at home the guest's grace never plays a first meeting
  again and never finds a whistle without the acceptance (the NG+ line).
- Part A (probes): the next run names the object that runs the grace talk, Melina's line ids, the spawn request's
  arguments and whether the guest has the talk object, so build 23 can let the guest see and hear her.

## What is true today

(b) The repeat meeting and the NG+ line (settled; three code paths)
1. 951 and 953 are event 950's own "done" flags (Emevd). They came on 0.29 s after the host's rest reset (H:22433,
   then H:22526-22528). `flag_sync.rs` `story_flag` (about line 355) shares an Emevd flag only when
   `settled_in_world()` (`LOAD_SETTLE` 10 s, about line 211), which `world_reset_now` restarts; `after_set` then falls
   through to `_ => return`, so they were never sent. Event 950 only ever passes right after a rest reset, so this
   happens every time.
2. 4680 and 4681 (Talk flags) were sent and applied on the guest (G:22040, G:22309), but only in its world view: in
   flag mode 1 groups 0-5 and 9 are per-world buffers, while groups 60, 400 and 710 are the guest's own save
   (quest_watch at G:2589). `keep_for_own_world` (about line 1119) excludes 3100-4999, so `home_write` never ran for
   them; they were dropped at F10.
3. The KIND_GIFT copy of lot 100000 (H:23354, G:22310) put the whistle, with 60100 and 710520, into the guest's own
   save. The `KIND_GIFT` arm of `apply` (about line 1554) calls `award_lot` with no duplicate test (`gate_award_lot`
   skips `items_both::award_is_double` while APPLYING).
- At home the guest's event 950 therefore passed on its first Gatefront rest (G:24827-24830, 951 off) and played its
  own first meeting; Melina's talk then found the whistle already owned and used the NG+ branch.

Secondary (confirmed): the grace conversation flags 4651-4653, 4698 and 9000-9021 are shared both ways as story
flags. When the guest sat at the grace mid-offer, its own talk turned them off and sent those offs to the host; only
LOCAL_HOLD kept the host's values (H:22945-22947). The host's learned `transient-flags.txt` already lists 9000, 9020,
9021, 4651 and 4652; the guest's differs (learned per PC).

Corrections (judge): 961-968 are events 961-968 ending (EMEVD sets an event's own id as a flag; PORT note near line
925): derived state, never to be written into the guest's save. Reusing talk_sync's `listen()` for the grace talk
cannot work: `listen()` is driven by the update hook, which never sees that object.

(a) Seeing and hearing Melina (medium confidence)
- Her body is a local dynamic character the grace talk spawns with talk command 128: `0x140E9F080` -> the
  controller's spawn step `0x140EA0390`, which places her at this game's own player and creates her through
  `0x140507F80`. Nothing networks this character. Only the host's game had her (H:22837: NpcParam 21800000, entity 0;
  never on the guest).
- Her lines run on the grace talk, which is not updated through TalkScript::Update `0x140EA2B10`: all three probe
  lines say "active talk scripts: none" (H:22669, 22671, 23092), and none of the host's grace sits shows a grace
  script. So talk_sync never reported a line and the guest heard nothing.
- Prime candidate (inferred by elimination): the talk object at WorldTalkMan +0x9350, updated by `0x140EA2140` (a
  single jmp into protected code); WorldTalkMan's update `0x140EB14D0` loads `[+0x9350]` at `0x140EB16A5` and calls
  it.
- Static: `0x140E9F080` and `0x140E9F120` are function starts (20- and 10-byte prologues); the executor cases
  `0x140EAB1EC` (argument count >= 9) and `0x140EAB398` (>= 3) call exactly these two; the spawn step calls
  `0x1403F0E20`, `0x1403EEB80`, `0x140E9F740`, `0x140404800` and `0x140507F80`.

## Decisions

Owner decisions (judge's defaults)
1. A guest whose own save declined Melina at home gets the accepted state anyway (both then have Torrent; a whistle
   without the acceptance is what produced the NG+ line).
2. A guest-first acceptance does not write into the host's save (the main story goes host -> guest) until a plan for
   it exists. **Reversed by the owner on 2026-12-06** ("the guest accepting melinas offer themselves, should accept it
   for the host as well"): see "Owner decision 2 reversed (2026-12-06)" at the end (live switch
   `melina_share_guest_first`).
3. A guest who joins after the acceptance gets no catch-up (item 85).
4. If her body cannot be spawned safely on the guest: voice and subtitles without her body (build 23's choice).

From the judge's design, kept
- **One bundle, at the acceptance**, from the host only: `KIND_MELINA_DONE` (progress kind 35). A decline shares
  nothing. Sending 951/953 before 4681 could start a second offer on the guest's own grace talk (it reacted to these
  flags live at G:21932), so nothing goes before the acceptance.
- **The whistle before the flags**: never 951 without the whistle.
- **The bundle bypasses** LOAD_SETTLE, LOCAL_HOLD, `keep_for_own_world`'s 3100-4999 rule and npc_steps, for its
  listed ids only.
- **A pending bundle survives** a load, a map exit, a cutscene and a restart (a small file).
- **Grace conversation state is transient**: TRANSIENT_SEED gains 4651, 4652, 4653, 4655, 4656, 4698, 9000, 9001,
  9020, 9021 (never shared, never written home), so both games behave the same whatever they learned.
- **No KIND_GIFT copy doubles**: a received copy is skipped when the lot's own flag already reads on in the own save.
- Not shared: 961-968, 9001/9021, 60100/710520 (the award makes those).
- Part A is probes only, under the existing `melina_watch` (120).

Added by this plan
- All of B is under one switch, `melina_share`; off = build 21 (the KIND_GIFT copy, no bundle, the old seed).

## Research before code (read-only, results go in PORT item 112)

- Static questions for Part A (answers or "not settled" in the PORT item; none blocks Part B):
  - the meaning of command 128's nine arguments;
  - whether a talk start called from our tick on an idle +0x9350 instance plays voice and subtitles;
  - whether `0x140E9F740` reads its position and orientation inputs (rdx / r8) only at entry;
  - whether the guest has a +0x9350 object when it is not resting.
- Prologues for the three log-only hooks (`0x140E9F080`, `0x140E9F120`, `0x140E9CE20`), whole instructions with no
  relative operand.

## Changes

### `crates/unseamless-core/src/melina.rs` (new; `pub mod melina;`)

Pure.

```rust
pub const MELINA_LOT: u32 = 100_000;
pub const BUNDLE_IDS: [u32; 4] = [951, 953, 4680, 4681];
pub struct Bundle { pub name: String, pub ids: Vec<u32> }
pub fn encode(b: &Bundle) -> String            // "name|951,953,4680,4681"
pub fn decode(s: &str) -> Option<Bundle>       // ids only from BUNDLE_IDS; anything else -> None
pub enum Take { AlreadyAccepted, NeedWhistle, WaitWhistle, Write(Vec<u32>) }
pub fn receive(own_951: Option<bool>, own_4681: Option<bool>, whistle_flag: Option<bool>,
               whistle_given: bool, ids: &[u32], own: impl Fn(u32) -> Option<bool>) -> Take
```

`receive`: both 951 and 4681 on -> `AlreadyAccepted`; whistle flag 60100 off and not yet given -> `NeedWhistle`;
given but 60100 still not reading on -> `WaitWhistle`; else `Write(ids that read off here)`. Any `None` read ->
`WaitWhistle` (retry).

### `crates/unseamless-coop/src/flag_sync.rs`

Sender (host only, `melina_share` on)
- In `gate_award_lot`'s RET_TALK_GIVE_ITEM branch (about line 1140), when lot == 100000: send ONE `KIND_MELINA_DONE`
  instead of `KIND_GIFT`, id = the lot, text = `encode(name, the BUNDLE_IDS that read on here)`. Live, all four were
  on at the award.
- Log the share line.

Receiver (guest; a host logs and ignores a bundle from a guest)
- On `KIND_MELINA_DONE`: store it as pending (in memory and in `unseamless-coop/pending-melina.txt`, written with
  the mod's other state files).
- Each frame while pending and the flag manager, the home functions and MapItemMan are ready (not in a load, a map
  exit or a cutscene): `receive(...)`:
  - `AlreadyAccepted`: log, clear pending.
  - `NeedWhistle`: `award_lot(100000)` under APPLYING (never reported back), mark given, log.
  - `WaitWhistle`: nothing this frame (logged once).
  - `Write(ids)`: for each id `set_flag(id, true)` under APPLYING; when `world_type() != 0`, also `home_write(id,
    true)`. Log each result. Clear pending once every listed id reads on (world view and own save).
- At start, a pending file is applied in any world (at home a plain `set_flag`); cleared when all ids read on.
- The `KIND_GIFT` arm: with `melina_share` on, skip `award_lot` when `lot_flag(lot)` already reads on in the own save
  (`home_value`), log "already has it".
- `TRANSIENT_SEED` (about line 187, 58 entries today) += the ten grace conversation ids above, with `melina_share`
  on (the seed is chosen at session start: with the switch off at start, the old seed).

### `crates/unseamless-coop/src/talk_sync.rs`, `door_watch.rs`, `solo_rules.rs` (Part A probes, `melina_watch`)

1. A tick poll on the game thread, both games, 4 Hz, while in a session and either 9000 is on here or a Melina flag
   from the other game arrived in the last 60 s: read `[[0x144592C28]+0x9350]` and log on each change (at most 200):
   whether the object exists; its ESD id and block (talk_sync's +0x20 / +0x58); its instance (+0x28) and that
   instance's active, base talk and line fields (talk_sync's offsets); the instance's +0xA8 controller: its state and
   the spawned character's NpcParam and position.
2. Log-only jmp-back hooks at the starts of `0x140E9F080` (command 128: rcx, rdx, r8, r9, the stack arguments, and
   whether rcx equals the +0x9350 instance's +0xA8), `0x140E9F120` (command 129, dismiss) and `0x140E9CE20` (talk
   start: logged only when the instance is not a script the update hook saw). Prologues byte-checked; a mismatch =
   not installed plus one line. Single callers (judge).
3. Every line under `door_watch::take_line` caps.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `MelinaShare` (130); `LIVE_NAMES`:
  `("melina_share", "the host's acceptance of Melina's offer reaches the guest's own save whole (meeting and acceptance flags, the whistle once); grace conversation flags are never shared; a gift copy is not doubled (flag_sync.rs)")`;
  `LIVE_ON` one `true`; stamp `[defaults 2026-12-06e]`.
- `melina_watch`'s text gains "; the grace talk object, Melina's spawn and dismiss requests".

### `docs/PORT-2.7.2.0.md`

- Item 112: the three paths of (b) and the bundle; the grace talk object and the spawn path of (a) with the research
  answers.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `melina_share` | 130 | on | behaviour | build 21: the whistle as a KIND_GIFT copy, no bundle, the old transient seed, no double guard |
| `melina_share_guest_first` | 144 | on | behaviour | build 22: a guest-first acceptance stays the guest's own; a host ignores a guest's bundle (added 2026-12-06, "Owner decision 2 reversed"; stamp `[defaults 2026-12-06m]`) |

Stamp: `[defaults 2026-12-06e]`. Part A's probes are under `melina_watch` (120, on).

## Log lines

- Host: `flag_sync: Melina's Torrent accepted here — sharing [951, 953, 4680, 4681] and the whistle`
- Guest: `flag_sync: Melina's acceptance from {name} — the whistle {given | already here}`, then per id `flag_sync: Melina {id} on (world {ok|no}, own save {ok|no|not needed})`, then `flag_sync: Melina's acceptance complete` or `flag_sync: Melina's acceptance pending ({why}); kept for the next frame / start`
- `flag_sync: Melina's acceptance already in this save — nothing taken`
- `flag_sync: a gift copy of lot {lot} skipped — this save already has it (flag {f})`
- Host, receiving one from a guest: `flag_sync: a Melina bundle from a guest ignored (the story goes host -> guest)`
- Probes: `melina_watch: grace talk object {exists|none} — ESD {esd} block {b:#x}, instance {ti:#x} active {a} talk {t} line {l}, controller state {s}, spawned {npc} at {pos}`; `melina_watch: talk command 128 (spawn) rcx {..} rdx {..} r8 {..} r9 {..} stack {..} (controller of the grace talk: {yes|no})`; `melina_watch: talk command 129 (dismiss) ...`; `melina_watch: a talk started outside the update hook: instance {ti:#x} talk {t} line {l}`

## Failure paths (what the player sees)

- The bundle arrives while the guest is loading: kept, applied after the load.
- The guest leaves before it is applied: the file applies it at the next start, at home.
- The whistle award fails: no flags are written (never 951 without the whistle); the bundle stays pending and the
  guest still gets it at the next start.
- An old guest build: logs "unknown progress kind"; build 21's behaviour on that game.
- The host declines: nothing is shared; the guest's own Melina meeting stays available at home.

## Tests

`unseamless_core::melina::tests`
- `the_bundle_carries_the_ids_on_at_the_award`.
- `the_receiver_writes_only_ids_that_are_off`.
- `a_receiver_that_already_accepted_takes_nothing`.
- `no_flags_without_the_whistle_flag` (NeedWhistle, then WaitWhistle until 60100 reads on).
- `the_bundle_text_round_trips_and_rejects_other_ids`.

`flag_sync` tests
- `a_gift_copy_is_skipped_when_the_lot_flag_is_on` (pure helper).
- `the_transient_seed_holds_the_ten_grace_conversation_ids`.
- `a_host_ignores_a_guests_bundle` (pure role helper).

`solo_rules::live_default_tests`: `melina_share` at 130, on; stamp `[defaults 2026-12-06e]`.

## One-run proof

SEAMLESS-TEST-8 (the host sits first at Gatefront, as in test 7; the host accepts):
1. Host: the share line. Guest: the whistle line (`already here` or `given`) and one own-save line per id, then
   `complete`.
2. Part A: the guest's poll lines show whether it has the grace talk object; the host's command 128 line gives the
   spawn arguments; the host's poll gives Melina's line ids.
3. The guest leaves (F10), goes home and rests at Gatefront: its event 950 verdict reads "ends" (951 on) and no scene
   plays.

Disproven by: a guest own-save line with `no` for an id (the home write path refused it; the line says why), or a
first-meeting scene at home despite all ids on (then event 950 tests something else).

## PORT item

- Item 112 (above).

## Not doing / still unknown

Not doing
- No body or voice for Melina on the guest in this build (Part A is probes; the direction for build 23: the host
  reports the grace talk's spawn request, its lines and the dismiss; the guest plays the lines on its own +0x9350
  instance from the tick, unskippable and following the host's skips, and spawns her through its own controller
  `0x140E9F080` with the placement input pointed at the host's character as the guest draws it; dismissed on the
  host's command 129, its 9000 off, a load, a death or the session end; voice and subtitles only if the spawn or a
  talk start from the tick is not proven safe).
- No change to LOAD_SETTLE for other rest-triggered story events. It drops their Emevd flags the same way (the
  Roundtable invitation is the next one): a later item.

Still unknown
- Which object runs the grace talk (the +0x9350 object is inferred).
- What 953 means exactly (set with 951 by event 950; safe to copy because the host had it on at the acceptance).
- Which flags the guest's NG+-branch talk at home set (flags are not logged outside a session). No repair of the
  test-7 guest save seems needed: its own 950 ran, so 951/953 are on and it holds the whistle.
- Whether vanilla re-offers Torrent after 951 when the player declined (the design shares nothing on a decline).

## Implementation notes

Built 2026-12-06 in the parallel copy `re-output/par22/melina` (after specs 01-02). Nothing was run in a game.
Gates: see PORT item 112. Where this spec and the code or the executable disagreed, the facts below won:

1. **Switch number and stamp.** `melina_share` is appended right after `revive_players` (index 124 in this tree, 125
   entries), stamp `[defaults 2026-12-06b]`; the batch table's 130 and `e` are for the merge to assign. The table-end
   and stamp pins moved from `revive_players_sits_after_forward_priority` to `melina_share_sits_after_revive_players`
   (adjacent to `revive_players`). The PORT item is numbered 112 as in this spec and the README (the build script's
   number for it was not a number).
2. **The pending file names its character, one line per character** (`character<TAB>name|ids`), read again at each
   load while nothing is pending, so it is taken only by the character that received it (build 18's unnamed own-world
   queue landed on another character); other characters' lines are kept. Pure helpers in `unseamless_core::melina`.
3. **World-view writes are quiet** (`set_flag_quiet`: the shape of the game's own flag receive, nothing appended to the
   game's list of flags to send), so writing the bundle never sends a flag back to the host through the game's packet.
4. **A guest-first acceptance** (designed out, not left as a risk): with the switch on, a guest's own award of lot
   100000 in another's world sends no gift copy to the host (decision 2: a whistle without the flags is the NG+ line on
   the host), its 4680 / 4681 stay its own (951 / 953 already did, `guest_story_choice`), and the award keeps all four
   ids with its whistle in its own save through the same pending path (an acceptance follows the meeting).
5. **Grace conversation flags from another game are refused** (story or off) with the switch on, so a build 21 peer that
   still sends them cannot turn the host's offer off (test 7's H:22945-22947 was saved only by LOCAL_HOLD).
6. **The transient seed** is chosen when flag_sync first reads its learned list: the switch, and the switch file read
   once (`solo_rules::melina_share_off_at_start`, like `melina_watch_off_at_start`), so "off at start" keeps build 21's
   seed for the run even before the first switch poll.
7. **Retries.** A step that ends in a wait is looked at again after 2 s; a per-id line is written only when its result
   changes; the whistle is awarded once a run (the next start tries again if its flag never read on, as specified).
   The whistle flag is the lot's own `getItemFlagId` from the param tables, 60100 if unknown.
8. **Part A trigger widened.** With the grace conversation flags transient, the host's 4651 / 4653 no longer reach the
   guest, so the guest's poll would start only at the acceptance. Melina news therefore also comes from an event 950
   cutscene message on this game (`flag_sync::melina_flags_line`, both games), besides a Melina flag from the other game
   and the bundle.
9. **Controller state.** The controller's state is a virtual getter (vtable +0x50); the probe does not call it. It logs
   the request bytes (+0xB0 spawn asked, +0xB1 dismiss asked), the four ids (+0xB8..+0xC4) and the vtable rvas of the
   object, its instance and the controller, so the classes can be named statically after the run.
10. **Command 128's arguments.** The function takes rcx (the controller) and eight more (rdx, r8, r9, five stack slots:
    the 6th a byte, the 7th a float, the 8th a float in radians); the ESD command's "nine arguments" are its argument 0
    (not read by this case) and these eight. Command 129 takes rcx, edx and a float in xmm2. The answers to the four
    research questions are in PORT item 112 ((3): `0x140E9F740` keeps its input pointers and reads them near its end;
    (2) and (4): not settled statically, the poll answers them).
11. **The talk start hook** (`TALK_START_HOOK_PROLOGUE`, 24 bytes at `0x140E9CE20`, its own name) is installed after
    talk_sync's own byte check of the same entry (the hook rewrites those bytes); the poll runs from the session tick
    (`talk_sync::tick`, timed). A spawned character is read only when its first word is a vtable inside the game image
    and every pointer on the way was checked readable (`door_watch::Known<7>`, once per pointer and load).
12. `door_watch.rs` is not changed: its `take_line`, `cap_open`, `readable`, `readable_cached` and `Known` are used.
13. Mixed builds as specified: a build 21 guest logs kind 35 as unknown and gets no whistle copy from a build 22 host.

### Review fixes (2026-12-06, after two reviews; static, NOT run in game)

Each finding was checked against the code first. Fixed (with unit tests where testable), also in PORT item 112:

14. **The gift copy follows the bundle** (regression finding: a guest with `melina_share` off, or a build 21 guest, got
    no whistle at all, where build 21 gave a copy). The host now sends the bundle and then build 21's `KIND_GIFT` copy.
    The progress gate (`peer.rs` `progress_gate`) accepts a sender's frames only in rising sequence, so a guest that takes
    the bundle has it before the copy: `gift_already_here(lot, from)` skips a copy of lot 100000 from the same sender
    within 60 s of a bundle taken from it (`gift_follows_bundle`), and the bundle's own step gives the whistle first. A
    bundle that does not decode is not marked, so its copy gives the whistle (build 21). A guest with the switch off
    logs "not taken ... the gift copy that follows gives the whistle as in build 21" and its gift arm awards it (no
    double guard there, as build 21). This replaces deviation 13: a build 21 guest gets build 21's whistle copy.
    Test `the_gift_copy_after_a_taken_bundle_is_skipped`.
15. **A pending bundle belongs to its character in memory too** (finding: `PENDING` was applied to whichever character
    was loaded). `Pending.owner` is set from the character name (read without `own_name`'s "Your partner" stand-in) when
    it is kept or read from the file. On a ready frame: another character -> dropped from memory, its file line left,
    this character's own line read; no name when kept -> the current character adopts it and its file line; done ->
    the owner's line is removed. Test `a_pending_bundle_is_taken_only_by_its_own_character`.
16. **An own-save "no" says why** (finding: the spec's disproof needs the reason). The per-id line reads `own save no —
    {why}`, in the home write path's order: not a flag the home setter writes / live switch world_changes is off / the
    game's home setter or getter is missing / the home setter's write does not read back; a changed reason is a changed
    result (a new line). Test `an_own_save_refusal_says_why`.
17. **The command lines never compare with a stale controller** (finding: `GRACE_CTRL` was never cleared, and froze at the
    poll's line cap). The hooks read the grace talk's instance and controller at the call through memory the OS
    reported readable in the last second only (`readable_cached`: no OS question inside the game's talk code); if that
    does not read, the poll's reading is used only from the same load and younger than 1 s ("yes, as polled" / "no, as
    polled"); else "unknown". The poll forgets its reading when it stops, and keeps reading after its own 200-line cap
    while any command kind still logs. Test `a_command_line_never_uses_a_stale_reading`.
18. **The poll keeps to a budget of OS questions** (safety finding: up to 7 OS questions, 6 to 10 ms each, in one frame
    after a load or a spawn). `talk_sync::GraceLinks` (as `door_watch::Known`, plus a budget): a known pointer or a
    region cached in the last second costs nothing; otherwise at most `GRACE_ASKS_PER_POLL` = 1 OS question a poll; past
    it the chain is put off to the next poll (250 ms later; nothing stored or logged for that poll) and never recorded
    as refused. Test `the_grace_poll_keeps_to_its_os_budget`. `door_watch.rs` is still unchanged.
19. A guest's own award of the lot in its own world now logs that its own save has it (it was dropped silently; nothing
    needs keeping there and nothing goes to the host, decision 2).

Rejected
- "Index 124 / stamp `[defaults 2026-12-06b]` instead of 130 / `e`": not a defect of this copy. The parallel build's
  instructions require appending after `revive_players` with stamp `b`; the merge assigns the final index and letter
  and moves the adjacency pin (`melina_share_sits_after_revive_players`) with it.

Left open
- **Deviation 4 needs the owner's (or the judge's) yes before the merge**: a guest's own acceptance of Melina's offer in
  another's world keeps all four ids and the whistle in its own save. The reasoning: its own talk gave it the whistle,
  and a whistle without 4681 is exactly the NG+ line at home; nothing reaches the host's save (decision 2). If the owner
  says no, the Client arm of `melina_share::on_award` keeps only the "no gift copy" and the 4680 / 4681 "stay its own"
  parts (remove its `keep_pending`).
- Everything else needs SEAMLESS-TEST-8: the bundle on a real guest (own-save lines, the gift copy skipped line), the
  grace talk poll and the command lines (research questions 2 and 4), and the poll's cost (the `door_watch: memory
  checks` lines).

### Merge into the repo (2026-12-06)

Merged with specs 03-13 in spec order (static: built and unit-tested, NOT run in game). Final live switch indices:
`melina_share` 131; stamp letter `e` (the file carries only the batch's last stamp, `[defaults 2026-12-06m]`, 145
entries). PORT item 112. Switch test: `melina_share_sits_after_debuff_messages` (renamed from
`..._after_revive_players`; adjacency to spec 05's `debuff_messages`; its end and stamp pins removed); the table's end
(145 entries) and the stamp `[defaults 2026-12-06m]` are pinned only by spec 06's
`melina_share_guest_first_sits_after_os_check_budget`. This copy's docs/PORT-2.7.2.0.md carried a duplicated block after item
112's review fixes: item 107's last two bullets, all of item 108 and an older copy of item 112 (whose "Mixed builds"
bullet the review fixes replaced). The merge removed the duplicates and kept the older copy's "Next run
(SEAMLESS-TEST-8)" bullet at the end of item 112 (the newer text had none of its own). The open decision on
`keep_pending` (finding 4) is unchanged. talk_sync.rs is shared with spec 07: the grace talk poll stays in `tick()`,
outside 07's `step()`.


### Cross review of the merged build (2026-12-06)

Static: built and unit-tested, NOT run in game. The cross review of the merged build 22 reported the same three
interactions with spec 13's `os_check_budget` eight times (merge, interaction and safety lenses). All three are real:
with the switch on, `door_watch::readable` answers "no" for a question the shared budget refused (another probe asked
the OS within 0.5 s), and these callers kept that "no" or wrote a one-shot line with it. Spec 13's own review had fixed
the same pattern in its callers; these were built apart and not converted at the merge.

- The grace talk poll (`GraceLinks`, talk_sync.rs) kept a budget refusal as `(ptr, false)` for the whole load, against
  this spec's review fix (e) ("put off, never recorded as refused"): every later poll of that load read the empty view.
  Fix: the poll asks through `door_watch::readable_now`; `GraceLinks::check` takes a three-way asker and returns None
  (put off to the next poll, nothing kept) when it gives no answer, as when the poll's own budget is spent. Only a real
  "no" from the OS is kept. `readable_now` rather than `readable_always`: the poll asks up to once per poll at 4 Hz,
  which alone is more than the switch's "twice a second". Test
  `a_question_the_shared_budget_refused_is_asked_on_the_next_poll`; `the_grace_poll_keeps_to_its_os_budget` uses the
  three-way asker. Details of the other two callers: 13-session-side-fixes.md, "Cross review of the merged build".
- Left open (live): whether the shared budget delays the chain much at Gatefront (it now waits a poll instead of giving
  up). The next run's `door_watch: memory checks so far` lines count each asker's skipped questions.

### Build 22 review fix (2026-12-06, static, NOT run in game)

- Found: `melina::receive` answered AlreadyAccepted from 951 and 4681 alone. 4681 is not the acceptance: build 21's host
  set it by Talk about 10 s before 4680, the whistle flag and the award (one frame), and build 20's host had 951 and 4681
  on after a talk that never gave the whistle (a decline). Such a guest took nothing, and the gift copy right behind the
  bundle was skipped (`gift_follows_bundle`), so it ended with no whistle (build 21 gave it one).
- Now AlreadyAccepted needs the whistle's flag too (and is not answered once this mod gave the whistle for the
  bundle); without it the whistle is given (NeedWhistle), then the ids still off (4680) are written. The gift copy
  skip stays as it is: the bundle step now gives the whistle in that case, and the lot-flag check still stops a second.
- Test `met_and_4681_without_the_whistle_still_takes_the_whistle`; `a_receiver_that_already_accepted_takes_nothing`
  now waits when the whistle flag cannot be read. PORT item 112.

### Owner decision 2 reversed (2026-12-06)

Built 2026-12-06 in the repo (static: built and unit-tested, NOT run in a game).

**The rule.** Owner, word for word: "the guest accepting melinas offer themselves, should accept it for the host as
well." With the standing rules: shared progress (Melina's Torrent) for both; "if it happens to the host, it happens to
the guest"; nothing blocked because it is multiplayer. Decision 2 above ("a guest-first acceptance does not write into
the host's save") no longer holds with the new live switch `melina_share_guest_first` on (index 144, default on, stamp
`[defaults 2026-12-06m]`, 145 entries; it needs `melina_share` on too). Off = build 22 as it was: a guest-first
acceptance stays the guest's own, a host ignores a guest's bundle. Deviation 4 ("Left open" above: the guest keeps all
four ids and its whistle in its own save) is settled by the same words: the guest keeps the whole accepted state as
before.

**Can a guest's own grace talk award lot 100000 in the host's world?** Not seen live. Build 21's host log shows the
guest's own grace talk running Melina's conversation in the host's world: the guest's talk turned 4651 / 4653 off and
sent those offs while the guest sat mid-offer (H:22945-22947), when the host's conversation flags were in its world view
(shared as story flags in build 21). Event 950 itself cannot pass on a guest in another's world ("is this my world" is 0
there, docs/plans/2026-12-05b/05-melina-torrent-probes.md). Build 22 refuses the grace conversation flags from another game, so whether a guest's talk still
reaches the offer, and its award, in the host's world is not settled statically (the grace talk's offer branch is not
decoded). The path is built anyway; the award hook (`0x140564170`, caller rva `0xEAA689`, the talk's give-item command)
is the same one the host's acceptance uses, so if the guest's talk awards the lot this path runs.

**The 951 / 953 exception.** PORT item 85 sends the main story's flags (0-999) host -> guest only. The owner's rule
above is an approved exception for the bundle's listed ids only (951, 953 inside a kind 35 bundle). As story flags (kind
8 / 9) they still never reach the host (`host_refuses_story`), and 951 / 953 set on a guest in another's world still stay
its own (`guest_story_choice`); the code says so at both functions.

Design (pure decisions in `unseamless_core::melina`, the game side in `flag_sync/melina_share.rs`):
1. **Sending (guest).** `award_step(lot, role, away, share, guest_first, ours)`: a guest's own talk award of lot 100000
   in another's world is `GuestKeeps { send }`: the pending path keeps all four ids and the whistle in its own save as
   before and, with the switch, ONE `KIND_MELINA_DONE` (35) goes to the host (`who` = `name|951,953,4680,4681`, `id` =
   the lot). Never a gift copy (a whistle without the flags is the NG+ line on the host). An award this mod made (the
   whistle of a bundle or a copy it is taking) is `Ignore` (`ours`), and the award hook returns before `on_award` while
   `APPLYING` is set anyway: a guest's take never sends, so nothing echoes. 4680 / 4681 still stay its own as flags
   (`keeps_own`), and 951 / 953 too: they reach the host only inside the bundle.
2. **The host taking it.** `takes_bundle(role, share, guest_first)`: the host takes a guest's bundle only with both
   switches. It is kept pending as on a guest (memory with its owner, and `pending-melina.txt` under the host's character
   name: survives a load, a map exit, a cutscene and a restart) and taken by the same steps on a ready frame (nothing
   loading, no cutscene, no map exit, the managers there): `receive` -> AlreadyAccepted (951, 4681 AND the whistle's
   flag on: nothing happens), NeedWhistle (`award_lot(100000)` under `APPLYING`), WaitWhistle, Write (each id that reads
   off, `set_flag_quiet`: its own world, so its own save; nothing goes on the game's list of flags to send). A host that
   declined earlier or never met Melina gets the whole accepted state anyway (as decision 1 for a guest).
3. **Its own grace conversation (design point 4).** In its own world with the switch on, a take waits while any of the
   ten grace conversation flags (`GRACE_TALK_IDS`) reads on or cannot be read (`talk_open`, `talk_holds`), at most
   `TALK_WAIT_MAX` = 180 s (a wait is looked at again every 2 s). Build 21's host log (live): for Melina's offer at
   Gatefront 9000 read on from the sit to the conversation's end (H:22407-23728, 38.5 s; the award 28.4 s after the
   sit); 4651 / 4653 from the scene's end until 10 s / 4.7 s after the award; every grace conversation flag that came on
   in that session went off again (a quick rest: 9000 for about 3 s). So a bundle that arrives while the host sits at
   a grace waits for the host's own talk: if that talk ends in the host's own acceptance, the take then answers
   AlreadyAccepted and nothing more happens; if it ends without one, the take writes the whole state after it, and the
   host's next sitting finds 951 on (event 950 ends at once, no meeting), 4680 / 4681 and the whistle (no offer). The
   grace conversation flags stay never shared (the transient seed and `refuses_grace_talk`, unchanged).
4. **Never a second whistle.** `talk_award_is_double`: in this game's own world (the host, and since the review any
   game at home: a former guest's pending line taken there), with both switches, the grace talk's award of lot 100000
   (caller rva `0xEAA689`, read at the hook's entry) is skipped (the hook returns 0 before the original, as
   `items_both::award_is_double` does for a guest) once the whistle lot's flag reads on in its own save. It matters only
   when a take went ahead after `TALK_WAIT_MAX` with the talk still open; a guest in another's world has the items_both
   guard already.
5. **The race (design point 3).** Both accept at about the same time, or the two bundles cross: each game's whistle
   comes from its own talk; the host's take of the guest's bundle answers AlreadyAccepted (no whistle, nothing passed
   on); the guest takes the host's bundle (AlreadyAccepted or the ids still off) and skips the host's gift copy (it
   follows a bundle taken from the same sender, or the lot's flag reads on in its own save). One bundle each way at
   most; no flag lost (each side writes the ids still off).
6. **Other guests (passed on through the host).** `finish(role, share, guest_first, from_guest, took).pass_on` (was
   `passes_on`, review fix): when the host's take of a GUEST's bundle (`from_guest`) is done and gave its save the
   acceptance (`gives_acceptance`: the whistle, 951 or 4681 written), the host sends its own host-first path to every
   guest: one bundle of the ids on there, then build 21's gift copy (`pass_on`). Why through the host and not directly: the side
   channel is one link to one partner (`SteamP2PTransport` accepts frames from the configured partner only, a guest's
   partner is the host), so a guest's message never reaches another guest; the host is the one game that tells every
   guest, and for every other guest this is the host-first rule unchanged (the host's save got the acceptance now, the
   guests present get it now; no catch-up for a later guest, item 85's rule). In this build's two-player sessions the
   only receiver is the accepting guest: its bundle step answers AlreadyAccepted and the copy is skipped (both shown by
   test); a guest's take never sends, so it stops there. A take that found the acceptance already there passes nothing
   on.
7. **Mixed builds and switches (design point 5).** A build 21 host logs kind 35 as unknown; a build 22 host with
   `melina_share` or `melina_share_guest_first` off logs "a Melina bundle from a guest ignored (... live switch
   melina_share_guest_first is off)" (with `melina_share` off: "a Melina bundle from {who} (a guest) not taken (live
   switch melina_share is off)"); in every
   case the guest keeps its own acceptance as before. Whether the host took it is not knowable on the guest beyond one
   sign: a bundle from that host after the send is its answer (taken and passed on, or its own acceptance at about the
   same time), logged once; until then the send is kept and sent again at each new link to the same host, at most 5
   times (review fix, below; this replaced build 22's first `ANSWER_WINDOW` of 600 s). The guest's send line says a
   build 21 host or one with a switch off does not take it. A build 21 guest sends no bundle (its acceptance still reaches a build 22 host only as
   build 21's gift copy, as before); a build 22 guest with the switch off sends none.
8. **What the host sees.** `finish(..).host_notice` (was `own_world_notice`, review fix): when the take of a guest's
   bundle is done and gave the save the acceptance, the host gets one on-screen message through `coop_messages::show`
   (`notice`), "{guest} accepted Melina's offer — Torrent's whistle is yours too", also when the guest has left by then
   or after a restart (the origin is kept in the pending file line). Shown always, like "discovered a site of grace" and "defeated a great
   enemy", not quiet like an item copy (`quiet_items`: the game's own popup announces a copy): the host never saw this
   acceptance happen, and its save's story changed. The guest's item notice at the whistle stays as in build 22, at home
   too (`whistle_item_notice`).

Log lines (new; at most 20 of the guest-first kind per session, one cap line; the step lines keep their 80 cap):
- Guest: `flag_sync: this guest accepted Melina's offer in another's world — kept whole in its own save and sent to the
  host [951, 953, 4680, 4681] with the whistle (live switch melina_share_guest_first; a build 21 host, or one with
  melina_share or melina_share_guest_first off, does not take it) — from {the talk's award | the talk set 4680 | the
  talk's award, skipped (this save has the whistle already)}`; later, if the host answers: `flag_sync: the host's save
  has Melina's acceptance now (this guest sent its own) — nothing more to send`; at a new link with no answer yet:
  `flag_sync: this guest's acceptance of Melina's offer sent to the host again (send {n} of 5; no bundle came back from
  this host yet)`, and after the fifth: `... was sent to the host 5 times with no bundle back — not sent again (...)`.
- Host: `flag_sync: Melina's acceptance from {name} (a guest) received — [..] and the whistle, kept until taken into this
  host's own save`; `flag_sync: Melina's acceptance pending (this game's own grace conversation is open; taken once it
  closes); kept for the next frame / start`; past the longest wait `flag_sync: Melina's acceptance: this game's own grace
  conversation has read open for 180 s; taken now (...)`; the step lines as on a guest (`the whistle given`, `Melina {id}
  on (world ok, own save not needed)`, `complete`); `flag_sync: {name}'s acceptance of Melina's offer is in this host's
  own save — passed on to the guests: [..], then the whistle's gift copy`; `flag_sync: the grace talk's award of lot
  100000 skipped — this save already has the whistle (flag {f})`; and the on-screen message (coop_messages logs it).

Failure paths (what the player sees):
- The host is loading, in a cutscene or leaving the map when the bundle arrives: kept, taken after it.
- The host sits at a grace (its own talk open): taken when the talk closes (at most 180 s); if its own talk accepts
  meanwhile, nothing more.
- The guest leaves before the host took it: the host takes it anyway (it is pending there) and shows its message; nothing
  is passed on outside a session.
- The host quits or crashes first: its pending file line (marked as a guest's) is taken at its next start, by the same
  character only, with the host's message; a later session's guests then get it through the pass-on (the host's save
  got it at that moment: the host-first rule, not a catch-up).
- The host quits, crashes or re-links before the bundle reached it (review fix): the guest's send is kept in
  `pending-melina-out.txt` and sent again at the next link to the same host (not to another host), at most 5 sends.
- The whistle award fails on the host: no flag is written (never 951 without the whistle); pending until it reads.
- A build 21 host, or a switch off on the host: nothing in the host's save (as build 22); the guest's own save has it.
- The host already accepted: nothing happens on the host, nothing passed on.

Tests (static, `cargo test`): `unseamless_core::melina::tests`:
`a_guest_first_acceptance_is_sent_once_and_never_from_our_own_award`,
`the_host_takes_a_guests_bundle_only_with_both_switches`, `the_take_waits_while_the_own_grace_talk_is_open`,
`the_own_worlds_talk_cannot_give_a_second_whistle` (was `the_hosts_talk_...`),
`only_a_guests_acceptance_taken_by_the_host_is_shown_and_passed_on` (was `only_a_hosts_real_take_is_passed_on`), the
review fixes' tests below, and a small model of two or three
games running these rules: `a_guest_first_acceptance_reaches_the_host_and_the_other_guests_once` (the host gets one
whistle and all four ids, passes on once, the accepting guest skips the bundle and the gift copy that come back, another
guest takes them once, nothing echoes), `a_host_that_declined_takes_the_whole_state`,
`crossing_acceptances_give_one_whistle_each`, `a_bundle_arriving_during_the_hosts_own_offer_waits_for_it` (also: past
the longest wait, the talk's later award is skipped). `flag_sync::melina_share::melina_share_tests`:
`a_host_ignores_a_guests_bundle` (now: unless the switch is on), `the_guest_first_lines_read_as_documented`,
`the_accepting_guest_skips_the_pass_ons_copy`, `only_the_talks_own_4680_is_an_acceptance_trigger`. `solo_rules::live_default_tests::melina_share_guest_first_sits_after_
os_check_budget` (index 144, the table's end, 145 entries, stamp `[defaults 2026-12-06m]`; the end and stamp pins moved
there from `grace_gift_and_os_budget_sit_after_leave_watch`, which keeps its adjacency pins).

One-run proof (needs a guest whose own grace talk reaches Melina's offer in the host's world; the host has not accepted;
nobody edits the live switch file; docs/SEAMLESS-TEST-8.md optional steps 22-24, taken in the same session only if Melina offers the guest Torrent
before the host accepts):
1. Guest: one send line (one only, whichever trigger came first). Host: the received line, a pending line while it
   sits at a grace (if it does), `the whistle given`, one `Melina {id} on` line per id, `complete`, the passed-on line
   and the on-screen message. Guest: the answer line and `a gift copy of lot 100000 skipped` (or the bundle's copy
   line), no second whistle line, no resend line.
2. The host rests at Gatefront: event 950's verdict "ends" (951 on), no scene, no offer; one whistle in its inventory;
   Torrent can be summoned.
3. If the guest's grace talk never offers Melina in the host's world, no send line appears: the path is dormant (not
   disproven) and the run says so.

Disproven by: a host `Melina {id} on` line with `no`, a second whistle on either game, a meeting scene or an offer at the
host's next Gatefront rest with every id on, or a send line from a game that was taking a bundle (an echo).

Not run in a game. PORT item 112 has the bullet.

#### Review fixes to the guest-first path (2026-12-06, static, NOT run in game)

A review of the built path (spec, save and safety lenses) reported nine findings. Each was checked in the code.

1. **Fixed: a guest whose own save already has the whistle sent nothing.** It accepted, or took a host's bundle, with
   another host; in a new host's world its talk's award of lot 100000 is skipped by `items_both::award_is_double` before
   the original, so the award hook's share never ran, and the new host never got the acceptance. Now there are three
   triggers on a guest in another's world, with both switches: the talk's award (`on_award`), the same award skipped by
   `items_both` (`award_skipped`, called from `gate_award_lot`'s guard for lot 100000 only, the caller read at entry
   inside `catch_unwind`), and the talk's own 4680 (`keeps_own(.., talk)`, `is_accept_trigger`: 4680 on, set by a talk
   script; build 21's host log has 4680 coming on by Talk in the award's frame, while 4681 came 10 s earlier and also
   on a decline, so 4681 is not a trigger). Each keeps the whole state pending in its own save and asks
   `melina::guest_sends`, which sends one bundle per acceptance (no second send within `SEND_ONCE` 60 s, none while a
   send to the same host waits for its answer). Tests `the_send_triggers_give_one_bundle`,
   `a_guest_who_already_has_the_whistle_still_accepts_for_the_host` (model: the host ends accepted, one whistle each),
   `only_the_talks_own_4680_is_an_acceptance_trigger`. Left open (live): whether the talk offers again at all when the
   guest owns the whistle, or takes its NG+ line with neither 4680 nor an award; then nothing on the guest can tell
   that it accepted, and nothing is sent.
2. **Fixed (finding 2, 6 and 8: host-only behaviour chosen by role, not by origin).** A pending bundle now carries its
   origin: `from_guest`, set only when this game took a guest's bundle as the host, and kept in the pending file line as
   a third field `guest` (`file_entry`, `parse_file_entry`, `entry_for`; a line without it reads as build 22's; an older
   build 22 game reads a marked line as one that does not read and leaves it). The host's message, the suppressed item
   notice and the pass-on follow the origin (`finish`, `whistle_item_notice`), not "own world and not a guest": a guest's
   own acceptance or a host's bundle finished at home (alone, or while hosting a later session) shows its build 22 item
   notice, never the host's message (and never its own name in it), and is never passed on; a stale line from the
   character's time as a guest is never passed on to a later guest. A guest's bundle the host took is still shown and
   passed on after a restart (rejected part of finding 6): the host's save gets the acceptance at that moment, and the
   guests present then get it by the host-first rule; item 85's "no catch-up" is about a guest who joins after the host's
   save changed, which this is not. Tests `a_pending_line_keeps_its_origin`,
   `only_a_guests_acceptance_taken_by_the_host_is_shown_and_passed_on`,
   `a_guests_line_finished_at_home_is_neither_shown_nor_passed_on`.
3. **Fixed: the guest's send was fire-and-forget.** A send is kept (`melina::Outgoing`: the host's tag, the bundle, the
   sends so far) in memory and in `pending-melina-out.txt` (next to `pending-melina.txt`, one line per guest character).
   The host is named by `host_tag`, a salted FNV-1a hash of its id: the file never holds a Steam ID, and the tag only
   tells "the same host" from another. Each new side-channel link (`note_link`, one atomic read a frame) marks it; once
   the guest is in that host's world it is sent again (`resend_step`: the same host only, never another), at most
   `SEND_TRIES_MAX` = 5 sends in all, then dropped with one line. Any bundle from that host clears it (`answers`: the
   pass-on, or the host's own crossing acceptance). A host that already had the acceptance answers nothing (it sends no
   second bundle per acceptance), so it sees the resend at most four more times, one per new link, each answered
   "already in this save". Test `an_unanswered_send_is_kept_for_the_same_host`.
4. **Fixed: the tick's wiring was untested.** The conversation wait is now one pure step, `talk_wait(own_world,
   guest_first, open, since, now) -> (since, TalkWait)` (time from the first open read, reset by a closed read, go ahead
   at 180 s), and the end of a take is `finish`. The model runs `talk_wait` with its own clock:
   `past_the_longest_wait_the_take_goes_ahead_and_the_talk_gives_no_second_whistle` drives the host past 180 s with the
   talk still open, then the talk's award (skipped, one whistle); `the_talk_wait_counts_from_its_first_open_read`.
5. **Fixed: the award guard was the host's only.** `talk_award_is_double` now takes "own world" instead of the host's
   role, so a pending line taken at home past the conversation wait (a former guest alone at a grace with the offer box
   open more than 180 s) cannot get a second whistle from the talk either. The conversation wait itself stays on for
   every take in this game's own world with the switch on (rejected part of finding 2: a home take waiting for its own
   grace conversation is the same protection, and finding 5 showed the gap without it); with the switch off nothing
   changes. Test `the_own_worlds_talk_cannot_give_a_second_whistle`.
6. **Fixed: a second bundle reset the pending take, and "already accepted" dropped ids still off.** `keep_pending` now
   merges a bundle for the character whose bundle is pending (`merge`: the ids of both, from a guest if either, the
   guest's name for the host's message), keeping the whistle given, the results and the wait. `receive` answers
   AlreadyAccepted only when every listed id reads on too; 951, 4681 and the whistle with 4680 (or 953) still off writes
   the ids still off (that was also a build 22 gap after a restart, which forgets `whistle_given`). Such a write
   completes an acceptance that was there: `gives_acceptance` is false for 953 / 4680 alone, so no message and no
   pass-on. These two fixes are under `melina_share` alone (they close build 22 gaps of the host-first path too), not
   under the new switch. Tests `already_accepted_needs_every_listed_id`, `a_second_bundle_merges_into_the_pending_one`,
   `a_pass_on_reaching_an_unfinished_take_still_writes_the_rest`; `a_receiver_that_already_accepted_takes_nothing` now
   reads all four on.
7. **Fixed (docs): the batch's other specs and PORT items said the switch file carries stamp `l` with 144 entries.**
   They now say `[defaults 2026-12-06m]`, 145 entries, and name this spec's test as the one that pins the end and the
   stamp.

New log lines of these fixes (all under the guest-first cap of 20): the send line names its trigger; the resend and
give-up lines; "the sent acceptance is not kept for a resend (the host's link or this character's name did not
read)"; "the outgoing Melina file could not be updated (..)". Nothing here was run in a game.
