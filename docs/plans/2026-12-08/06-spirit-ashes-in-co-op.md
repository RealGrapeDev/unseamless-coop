# 06 - Spirit Ashes work in co-op: the rebirth monuments open in a session, and spirit sharing never removes a player's own spirit

Date: 2026-12-08 (plan; decision 5 revised after the plan check). Game: ELDEN RING 2.7.2.0. Paths relative to the repo root. Nothing built or run. Evidence
labels as in 01. Logs and clock as in 01.

Source: the spirit_ashes judge (report 8; high confidence on the gate being a monument that never opens, medium that env
234 is the exact reason and on where the stateInfo-373 effect comes from), sweep A ("Report 8").

Owner: "The host and guest was also unable to use spirit summons. It was grayed out." Standing: in Seamless, Spirit
Ashes work in co-op; "Nothing should be blocked because it's multiplayer".

## Goal

- Near a rebirth monument both players can use the Spirit Calling Bell, host and guest, alone or in a session.
- Both see each other's spirits, and neither game ever deletes its own spirit or Torrent because of the other's.
- Every spirit that fights is on both games, so every enemy (a boss included) can see and hit it on the game that runs
  that enemy: no spirit fights unseen.

## What is true today

How the game greys the bell (static)
- The goods check `0x14068F310` marks goods types 7 and 8 usable only when BuddyMan's summon state (`0x1404B73D0`) is
  not -1; the summon request `0x1404B8690` and the use (`0x1403C0ABF`) ask the same state.
- With no spirit out, the state is -1 unless the main player holds a SpEffect whose row has stateInfo 373 (row u16 at
  +0x156; the only test is at `0x1404B7448`) AND BuddyMan +0x38 (the current stone) is set and is not +0x3C.
- +0x38 is written only by `0x1404B8130`, whose one caller is the talk command executor (`0x140EAAEB4` in
  `0x140EA87F0`). So only a stone's talk script can open the bell.

What the stone script sees (live)
- The stone's script is ESD 2000; every round it asks env 206, 207, 15, 234, 213, 214 and 60. Env 234 (`0x140EA7B20`) is
  "a multiplayer session is on" (the lobby state not 0, 2 or 5, or the member list not empty).
- Build 24: env 234 answered 1 on every line (host 120, guest 139); no session log since 2026-12-02 shows 0. The mod
  already answers the sibling questions env 52 and env 235 with "solo"; env 234 was missed.
- Env 214 (the stone's boss in range) turned to 1 at Margit on both games (H 08:16:03, G 08:15:24); no stone opened; no
  spirit create or delete line in any run. Build 24's `spirit_ashes` patches sit downstream (the item checks).
- The host's automatic session starts at load (07:54:33), so even a host playing alone had greyed ashes.

A second problem behind the first (static, our code)
- `spirit_share::guard_create` runs the delete read on whatever sits at an incoming handle, own spirits included.
  Handles are (set, entry) in a 6-entry set Torrent shares; a race or a late or missed create can delete the receiver's
  own spirit; both players' multi-spirit ashes can overflow the set.

## Decisions

1. **The monuments are told "not in multiplayer" (env 234 = 0)**, the rebirth monuments only, with any other script that
   asks logged (owner decision 5, default). Each game rewrites its own scripts, so host and guest both get their own
   stones. `gameplay.allow_summons` (host-enforced) stays the master toggle.
2. **The stateInfo-373 input:** if a stone is set by a stone ESD's command but 373 is still absent after 1 s in a session,
   the 373 test answers yes (never in solo; never if 373 arrives with the stone).
3. **Sharing never removes own characters:** an incoming create whose handle holds this game's own spirit, own Torrent,
   the main player, or anything not a copy filed under a different owner key is dropped (no delete read) and logged.
4. **Race-free picks:** in a session the host takes free entries ascending and a guest descending (5 down to 0), for -1
   requests on the WorldChrMan +0x10F90 set only.
5. **Overflow: the later summon takes the room left, nobody's spirit is hidden** (owner decision 5, revised by the plan
   check). Why not "own wins": a copy hidden on one game is a spirit that game's enemies can neither see nor target,
   while it still hits them from its owner's game; and because both games hold the same spirits (own + copies), a guest
   that hid the host's copies would also find its own creates dropped on the host for want of room, where the boss runs.
   So:
   - at this game's own summon request the mod deletes nothing; the game spawns the group's members into the free
     entries it finds and its own no-free exit handles the rest (research 2), so the later summoner gets as many spirits
     as there is room for (both games then hold the same set: own + copies are the same count on each);
   - the summon is never refused by us; with no free entry at all (only possible with a group of 6, or Torrent copies
     filling the set, research 3) the game's own no-free exit decides, and the line says so;
   - a partner's create that finds no room here (a Torrent copy only one game holds) is dropped (decision 3), logged, and
     this game sends `SPIRIT_ROOM` once an entry frees; the owner re-sends its live creates. Such a spirit is missing on
     one screen for that time only; research 8 says what the boss does meanwhile, and the line names it.
   - Fallback if research 2 shows the game fails the whole group (the item used, nothing spawned) when it does not fit:
     own wins as the first plan had it (just enough partner copies deleted, highest entry first, never a Torrent copy),
     but never on a game whose `boss_rules::fight_on()` is true and that runs a fight boss ("runs here", PORT research 5
     of item 137): there the summon goes ahead into the room left. The asymmetry this leaves outside boss fights is
     logged per spirit ("hidden here, fights on {who}'s game").
6. **Stone flags stay local:** Talk-class flags set while a stone ESD's command runs are not shared (the
   `note_grace_talk_esd` precedent); BuddyGenerator (kind 1, Other) stays unshared.

## Research before code (read-only, results go in PORT item 148)

1. `0x140493780` runs on the +0x10F90 set for the buddy spawn (`0x1404BBEB0`), the Torrent spawn and the create read
   (`0x1404B7D80`); nothing (NetChrSync, BuddyMan lookups) assumes own entries start at 0.
   - If not: drop decision 4, keep 3 and 5 (a collision becomes a dropped, logged copy; the owner's spirit still fights).
2. The no-free exit of the -1 path (`0x14049396C`): per member (the group spawns what fits, the rest quietly skipped:
   decision 5 as written) or for the whole group (nothing spawns, the item is still used: decision 5's fallback)? For the
   fallback only: is the delete read (`0x1404B7080`) safe at `0x1404B8690`'s entry (no lock held, no re-entry into the
   set)?
   - Not safe: yield from the frame tick on the first frame BuddyMan +0x20 >= 0 (the request the use animation writes),
     before the update spawns.
3. Where the spawn reads the ash's group count (a BuddyParam or goods row). Fallback: assume 5 and log the real count of
   new own handles after each summon.
4. Whether `0x1404B8130` is ever passed 0 or -1 ("left the stone"): does +0x38 track the area or only latch?
   - Only latches: decision 2 also needs env 214 = 1 on that stone's script, or the player inside the stone's
     BuddyStoneParam activateRange.
5. `0x14068F310`'s other verdict slots for goods types 7/8 once the state is not -1. Another session gate: patch it
   beside the existing `spirit_ashes` patches; otherwise the probes name it.
6. The executor gives the running script's ESD id (grace_gift's hook on `0x140EA87F0` already tells grace gives apart).
   Fallback: talk_sync's 250 ms active-script window, as for Melina flags.
7. Env 234's landmark (unique, at `0x140EA766B`) and the 373 test's landmark (unique, at `0x1404B743C`) recorded in
   check-source either way.
8. A spirit missing on one game (decision 5's rare drop): whether that game's enemy AI picks targets only among the
   characters it holds (the target search's character sets), and whether a hit whose attacker handle this game cannot
   resolve is applied (the 0x15 / 0x0F receive path, PORT item 137's hit table). Both answers only change the line's
   text ("unseen and harmless" or "unseen, its hits land"); the design avoids the case either way.

Stop rule: decision 1 has a fallback (below); decisions 2-6 each stand alone with the fallbacks above. Nothing stops the
spec.

## Changes

### `crates/unseamless-coop/src/features/summons.rs`

- Every frame publishes `stones_open = allow_summons && live(spirit_stones)` to an AtomicBool; its stale docs rewritten.
- The stone-set hook (jmp-back at `0x1404B8130`'s entry): records the stone entity, the time and the executing ESD id.
- The 373 hook (jmp-back right after the 373 test, `0x1404B744D`): when al == 0 sets al = 1 only under decision 2. The
  hook only raises a flag; the frame tick logs once per stone per load.
- The own summon request (jmp-back at `0x1404B8690`'s entry, game thread): decision 5 (logs the room; deletes only in
  the fallback, never on a game that runs a fight boss).

### `crates/unseamless-coop/src/solo_rules.rs`

- `log_talk_env`: after the original and the `session` early return, before the ScriptWatch and kind==1 returns: question
  234, answer not 0, `stones_open`, and the ESD id (env +0x10) a stone ESD -> write 0 into the i32 result (the env 19
  precedent). Stone ESDs: seeded with 2000, learned from any script that asks env 206, 207 or 214. Count: lines #1-5,
  then every 10,000th.
- Fallback if a stone ESD is ever missed: the global patch at the env 234 landmark (offset 3, the call replaced by
  "answer 0"), like env 52 and env 235, behind the same switch.
- Append `SpiritStones` (198), `SpiritSlots` (199); `LIVE_ON` `true`; stamp `"[defaults 2026-12-08f]"`.

### `crates/unseamless-coop/src/spirit_share.rs`

- `guard_create`: decision 3. The pick hook (jmp-back at `0x1404937DD`): decision 4 (explicit-handle copies untouched;
  the net slot is not used: it is 255 on everyone). `SPIRIT_ROOM` send (an entry freed after a dropped create) and
  receive (re-send through the existing record and re-send path).

### `crates/unseamless-coop/src/flag_sync.rs`

- Decision 6's local class; the dispatch arm for kind 67.

### `crates/unseamless-core/src/spirits.rs` (new, pure)

```rust
pub fn is_stone_esd(id: u32, learned: &[u32]) -> bool; pub fn learns_stone(question: u32) -> bool   // 206, 207, 214
pub fn rewrite_234(session: bool, answer: i32, open: bool, stone: bool) -> Option<i32>
pub fn answer_373(open: bool, session: bool, stone_set_by_esd: bool, absent_for: Duration) -> bool   // 1 s
pub fn pick_order(host: bool) -> Order; pub fn drop_create(entry: EntryKind) -> bool
pub fn overflow(free: usize, group: usize, whole_group_fails: bool, runs_fight_boss: bool) -> Overflow  // RoomLeft | Yield(n)
pub fn copies_to_yield(n: usize, copies: &[u8]) -> Vec<u8>   // the fallback only: highest entry first, never Torrent
```

### `scripts/port/check-source.cjs`, `docs/PORT-2.7.2.0.md`

- The hooks' prologues, the two landmarks. Item 148; item 75's "the summon reads no session" completed; item 77 and 87
  corrected ("spirit ashes handled" was never true in game).

## Live switches and kinds

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `spirit_stones` | 198 | on | behaviour | the monuments see the session (build 24: ashes greyed in every session) |
| `spirit_slots` | 199 | on | behaviour | build 24's spirit sharing (any create at a handle deletes what sits there) |

Stamp `[defaults 2026-12-08f]`. Progress kind 67 `KIND_SPIRIT_ROOM`. Mixed builds: decisions 1-2 are local only; a
build 24 peer still runs build 24's `guard_create` and could delete its own spirit at our create's handle (the
descending guest pick makes it rare; `build_info` already warns of different builds); it ignores kind 67.

## Log lines

About 200 a session.
- `summons: stone {e} set by talk ESD {id} (command 122) - was {old}` / `summons: stone cleared`.
- The bell state on change: BuddyMan +0x20/+0x24, +0x38, +0x3C, +0xB4, +0xB5, +0xE4; `stateInfo 373: yes [{ids}] | no`;
  the state `0x1404B73D0` returns for the quick-slot ash; the session role.
- At params-ready, once: `summons: SpEffect rows with stateInfo 373: {ids}`.
- `summons: talk ESD {id} block {b} asks env 234 (multiplayer) - answered {v}, left vanilla` once per ESD id.
- `summons: stone {e} set but stateInfo 373 missing in a session - answered yes`.
- `summons: own summon request goods {id} -> {result}, free entries {n}, own {k}, copies {c}`.
- At create read: the copy's NpcParam, team and owner key; 1 s later its distance to the owner's player copy and whether
  it moves; `create for {h} dropped: entry holds this game's own {spirit|horse}` / `... no room here ({who}'s spirit
  fights unseen here: {harmless|its hits land} by research 8)`; `own summon {goods}: group {g}, room {r} -> {room left:
  {k} spawned|fallback: {n} copies yielded|fallback refused: this game runs the fight boss}`; `spirit room sent` /
  `spirit room: re-sent {n} creates`.
- Each own spirit removal: the delete-send caller rva and whether a member joined or left in the last 2 s.

## Failure paths (what the player sees)

- The stone does not open even with env 234 = 0: the bell stays grey; the bell-state line names the missing input (373,
  +0x38, or another verdict slot).
- A later summon gets fewer spirits than its group when the set is full (the room left); nobody's spirit disappears.
- A partner's spirit is not shown here (a rare dropped create, or the fallback's yield): it still fights on its own game
  and comes back here when an entry frees.

## Tests

`unseamless_core::spirits::tests`: `stone_esds_are_learned_from_206_207_214`, `rewrite_only_234_on_a_stone_in_a_session`,
`answer_373_after_1_s_only`, `a_guest_picks_descending`, `own_spirit_or_horse_is_never_deleted_by_a_create`,
`overflow_takes_the_room_left`, `the_fallback_never_yields_on_the_fight_boss_game`, `yield_count_never_touches_torrent`; `flag_sync::tests::stone_flags_stay_local`.
`solo_rules::live_default_tests`: 198-199 on, stamp `[defaults 2026-12-08f]`, end pinned at 199.

## Proof from normal play (no test sheet)

The next boss with a rebirth monument: the stone-set line, the bell state "not -1", and an own summon request line on
each game that summons; the partner's create read on the other game; no "dropped: own" line unless both summoned at once.

## Still unknown

- ESD 2000's branch logic (that env 234 = 0 leads to talk command 122 is inferred; the talk data was not unpacked).
- Which SpEffect carries stateInfo 373 and who applies it (the params line answers part).
- Other gates past the state (research 5); whether vanilla dismisses own spirits when a member joins; how spirit copies
  behave on the receiver (AI, leader, the Mimic Tear's look); the largest group size (research 3); what Seamless does.
- Research 2's answer (per member or whole group) picks decision 5 or its fallback; the summon line says which ran.

## Implementation notes

Built 2026-12-08 in the parallel copy `re-output/par25/spirit_ashes`, NOT run in game. PORT item 148 holds the research
answers. Where the code's facts differed from the plan:

- **Research 1 broke decision 4's premise.** Spirits never use the 6-entry +0x10F90 set (that is Torrent's and the map
  spawns'). The own spawn uses BuddyMan's own set at index (slot + 2) x 10 + a rolling counter, each player searching only
  its own 10 entries; a copy is created at its owner's explicit handle. The slot is `SessionManager+0x230` for a guest,
  which read 255 in every build 24 session, and 6 or more refuses the spawn: a guest's spirits could never spawn even
  with the bell open. Built instead (switch `spirit_slots`): a hook right after the spawn's slot call (`0x1404BB585`, not
  `0x1404937DD`) gives a guest its own slot 1-5 (rank among the guests by Steam id; the host keeps the game's 0). The
  descending pick is not built (it would only move Torrent's entries).
- **Decision 5:** research 2 says the no-free exit is per member, and with a block of 10 per player no summon can take
  another player's room, so "the later summon takes the room left" holds with nothing hidden and nothing yielded. The
  fallback (`copies_to_yield`, `overflow`) and the `pick_order` function are not built; the request hook only logs.
  `SPIRIT_ROOM` (kind 67) is built for the one remaining drop (a slot collision while a third player joins).
- **Research 4:** the stone only latches, so decision 2 also needs the monument's fresh env 214 = 1 (within 2 s) and is
  never applied once 373 was seen with that stone (`answer_373` takes `near` and `seen_373`).
- **Research 3** took its fallback (the real count of new own spirits is logged after each request); research 8 was not
  needed (see PORT 148).
- **Hooks:** all jmp-back (no `Retn` rows): the stone setter's entry (19 bytes checked), after the 373 test (a 32-byte
  guard from `0x1404B743C` covers the 14 moved bytes, plus the landmark resolved at install and compared), the summon
  request's entry (15 bytes, log only: its one caller's return site is a jump target, so the result is read from
  BuddyMan +0x24 3 s later), after the slot call (20 bytes). spirit_share's delete send is now hooked (log only), its
  guard grown from 11 to 14 bytes. This base has no step-0 `hook::place_*` wrappers; the hooks use ilhook directly as
  spirit_share does (the merge's spec 07 switch applies to them).
- **Probes not built as written:** the copy's NpcParam id and its distance to the owner 1 s after the create (no shared
  reader for an arbitrary character's position here); built instead: the copy still there 1 s later, its team (+0x6C)
  and filed owner (+0x218). The bell-state line asks the summon state for any goods (-1), not the quick-slot ash.
- **Switches:** positional 185 `spirit_stones` and 186 `spirit_slots` in this copy, stamp `[defaults 2026-12-08a]`;
  the merge gives 198-199 and stamp f. The pinning test is
  `solo_rules::live_default_tests::spirit_stones_and_spirit_slots_sit_after_parry_claims`. Spec test
  `a_guest_picks_descending` became `a_guest_takes_its_own_block`; `the_fallback_never_yields_on_the_fight_boss_game`,
  `overflow_takes_the_room_left` and `yield_count_never_touches_torrent` are not written (nothing yields).

### After the review (2026-12-08, static; PORT item 148 "Review of build 25")

Plan change, recorded here before it stays in code: **decision 4 is replaced** by "each player's own spirits spawn in its
own 10-entry block; the host gives each guest its slot". The host keeps a sticky slot per guest (lowest free 1-5 for a
new guest, a freed slot cools 10 s) and sends it as progress kind 69 `KIND_SPIRIT_SLOT` (id = the guest's Steam id
folded, who = the slot; at each change and every 5 s). A guest uses the host's word; only with an older host (no word
after 10 s as a client) does it rank itself by Steam id, once the member list has been the same 5 s. Switch
`spirit_slots` covers it; off = build 24. Kind 69 is the next free kind after the plan's 62-68 (the merge may renumber).

Findings checked and their outcome:
- **Near answer was the last script asked (fixed).** Several monuments' scripts ask env 214 in one round with different
  answers (build 24 host log, 07:54:33 and 07:57:05-25). Decision 2 now uses "a monument answered near (214 = 1) within
  2 s" (`NEAR_AT`); the last-writer flag is gone.
- **Guest slot by rank could differ between games (fixed).** Host-given slots as above;
  `spirits::assign_slots` / `choose_guest_slot`, test `a_host_given_slot_stays_and_a_freed_one_cools`. A slot change
  while own spirits are out is logged.
- **Research 8 skipped while a drop path remains (line fixed, research left open).** The drop line names the owner
  handle and says "research 8 not done: whether its hits land on this game's enemies is unknown". Research 8 needs the
  enemy target search and the hit receive path traced; open in PORT 148.
- **Room word re-sent everyone's creates; WAITING never cleared (fixed).** Kind 67 carries the waiting handle folded;
  only the game holding that create record sends it again, only that create. WAITING and the room words are cleared at a
  load and at the session's end.
- **Bell probe called game functions every frame, also in loads (fixed).** Asked only with no load of this game, an
  active main player and a set, readable SpEffect module (both calls), and only when a cheap BuddyMan field changed or
  every 2 s while a stone is set.
- **A leaver's spirit copies stay (fixed on the receiver).** An owner that leaves cannot send deletes once the lobby is
  gone, so each copy is watched: once its owner's character was seen resolving here and then stays gone (5 s after a
  member left, else 30 s; `spirits::ghost_due`, test `a_copy_whose_owner_left_is_a_ghost`) the copy is deleted through
  the delete read and logged. The owner logs the session's end with spirits out. A build 24 receiver cannot do this
  (mixed builds: its ghost stays until its next load, as in build 24).
- **Shared log budget (fixed).** Build 25 lines have their own 400; the delete-send line skips this module's own teardown
  send and is off with `spirit_slots` off.

Part A (not-done items without a game run): the 1 s copy check now logs the copy's NpcParam and its distance to its
owner's character. Still not built: "whether it moves" (a second sample), the bell line for the quick-slot ash (it asks
for any goods), the summon request's direct result, decision 5's fallback (not needed by research 2), the env 234
global patch (fallback only). Nothing run in game.

## Build 25 merge

- Build 25 merge (2026-12-08): final switches 198 `spirit_stones` and 199 `spirit_slots`, stamp
  `[defaults 2026-12-08f]`, PORT item 148; progress kinds 67 and 69 (no other spec claims them; 68 is spec 09's).
  Combination fix: the four summons hooks and spirit_share's delete-send hook go through `hook::place_jmp_back`.

## Cross review of build 25 (2026-12-08; static and unit tests only, NOT run in game)

- The bell probe's 2 s re-ask while a stone is set called `door_watch::readable_always` each time (the region cache
  keeps an answer 1 s, the call is outside the OS budgets), so a latched stone meant an unbudgeted OS query every 2 s
  for the rest of the load. The module is now checked once per (player, module, load) (`Summons::bell_module`,
  `bell_module_known`); the game calls stay at 2 s. Test `summons::tests::the_bell_checks_its_module_once_per_load`.
- PORT item 148.
