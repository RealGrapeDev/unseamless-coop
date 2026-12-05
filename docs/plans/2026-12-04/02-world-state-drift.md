# 02 — World state drifting apart between the two games and the guest's own save

Status: spec, not built. Evidence labels: **live** = the two build-16 logs of 2026-12-04
(`dist/session-logs/2026-12-04-00-16-59_Host_*`, `2026-12-04-00-17-08_Partner_*`), **static** = the code under
`crates/unseamless-coop/src/` or the 2.7.2.0 image read by the author of this spec, **inferred** = a conclusion
from the two. All code paths below are under `crates/unseamless-coop/src/`.

Checked 2026-12-04 against the working tree (the uncommitted changes in `door_watch.rs`, `flag_sync.rs`,
`solo_feel.rs` and `solo_rules.rs` included): every file, function, static, constant and line named below exists
there as described, and the setter, the getter, the home setter, the list filter, the two networked event-set
sites, the 0x1A receiver's call and the award's flag call were read again in the image. What the check changed
is listed at the end of "Decisions".

## Goal

- What a guest sees and does in the host's world ends up in its own save: flags the two games already agree on
  are written home instead of being dropped, and flags the game's own network sync carried are no longer
  skipped.
- A guest's map pickup sets its item flag in its own save at the moment of the pickup. "You already have this
  item" follows the character's own save, never a file keyed by character name.
- Key-item and shop flags of one player no longer leak into the other player's save as "map flags".
- After the host rests, the guest's copy of the host's temporary map flags matches the host's again, so the
  guest's restarted scripts stop re-sending stale ones.
- Nothing is written into any save from a file, and no flag is applied late over what a game's own scripts set.

## What is true today

1. **The 90 s arm only logs.** `flag_sync.rs` `apply()`: `KIND_OBJECT | KIND_STORY | KIND_WORLD if
   changed_here_lately(e.id)` logs and does nothing else (no set, no `home_write`, no retry); `KIND_STORY_OFF if
   changed_here_lately(e.id) => {}` is silent (static). Live: 16 drops (10 guest, 6 host); in all 16 the receiver
   already read the same state. 4 of the guest's 10 (1706, 10012502, 10012805, 18000510) never got an
   `own world:` line: its own save does not have them.
2. **Flags the game synced once are skipped for the whole run.** `world_flags_tick`: `if game_syncs(id) {
   continue }` sits before both the send and the `home_write`; `net_synced` is per id for the run. `after_set`
   returns for `Class::NetSynced` (static). The same id is set by networked and plain script sites (live: 3626
   off from return `0x56D3FC`, on from `0x56D19A`), so "the game shares it" is not a property of an id.
3. **Packet 0x1A is not host-only** (static, and live). An event script's networked set (call at `0x14056D25D`,
   return `0x56D262`; batch form return `0x56D3FC`) calls the hooked setter and then the sender `0x140CA03D0`
   every time, also when the flag did not change. The sender's class test lets class 0 go out from any game. The
   receiver `0x1405D3720` applies through the setter with its 5th argument 0 (return `0x5D3876`). Live: the guest
   sent 0x1A and the host logged `flag: 10012805 on [NetSynced]`. PORT item 23 ("host-only") is wrong.
4. **The setter** `0x1405D3410(flagman, &id, state, &tag, log, _)` (static, re-read for this spec): returns for
   id 0; on an off-to-on change asks a table at `[0x143D87D18]` and may call `0x140E43E60`; writes the bit
   (`0x1405FAEF0`); only when the 5th argument is non-zero appends `{id, state}` to the list at `flagman+0xC0`
   (count at `+0xD0`), whether or not the bit changed; never calls the 0x1A sender; does not read its 6th
   argument. The list's filter `0x1405CC240` passes an id only when its thousands digit is 2, 3 or 5 **and** the
   id is 10,000–59,999 or ≥ 100,000; it rejects everything under 10,000 and 60,000–99,999. The home setter
   `0x1405D3600` always ends in the normal setter with 5th argument 1.
5. **The getter** `0x1405FA700` (static): group = id / `[flagman+0x1C]` (1000) for every id, map-block ids
   included; lower-bound search in the tree at `flagman+0x38` (key `+0x20`); node type `+0x28`: 1 = block index
   `+0x30` into the save's own array `[flagman+0x28]`, 2 = buffer pointer `+0x30`; bit `0x80 >> (i % 8)`. So
   `quest_watch::node(fm, id / 1000)` is valid for any id.
6. **A guest's map pickup sets no flag** (static: `0x140562080` skips it for a Client in another's world; live:
   flags `[60310, 60220]` picked up at world type 1 with no flag line, both off at home 90 s later).
   `items_both::gate_pickup` then calls `keep_for_home` -> `home_write`, and `home_writable` refuses
   60,000–89,999 before any log line. Group 60 is `own save #10` in the guest's mode-1 group map (live), so a
   plain setter call there reaches the own save. At home `already_taken` is true from the ledger alone and
   `gate_pickup` returns 0: refused for ever.
7. **The ledger is keyed by character name only** (`items_both.rs` `ledger_file`, `with_ledger`; static). Live:
   the first own-world load of the last session logged `0 treasure flag(s) added ... (2 in all)`: a ledger of an
   earlier character with the same throwaway name.
8. **The item-lot award sets its flag on any game** (static: after the give, `0x140564170` calls the setter with
   state on and 5th argument 1, return `0x564488`, with no world-type test at that site). No log has a
   `[Loot] ... world 1` line yet (live: 0 in all logs).
9. **Personal flags are sent as map flags.** `after_set`'s arm `Class::Emevd if !transient && settled_in_world()
   && live_world_flags()` has no id test (static). Live: host `flag: 710000 on [Emevd]`, 20 s later guest
   `applied map block flag 710000`; also 710920, 710820. Group 710 is the guest's own save. The host turned
   710000 off 2 minutes later; an off of a "map" flag under 10,000,000 is never shared.
10. **Momentary map flags exist outside the temp digits.** Live, host: 10000516 (off after 11.9 s), 10000515
    (17.4 s), 18000511 (13.0 s), 10009350 (6.1 s), 1041359950 (10.0 / 14.1 / 18.6 s), none of them in
    `TRANSIENT_SEED`. This is why `WORLD_SETTLE` is 20 s.
11. **A world reset or load on the world's owner clears temp map flags without the setter.** Live, host: after
    each of its three resets (00:12:03.09, 00:13:10.85, 00:13:24.98) 18005012, 1042375005 (thousands digit 5),
    1042362217, 1043352200 (digit 2) are logged `on` as state changes again at +0.19 s (and at +0.73 s after the
    first and third), and once more after a load at 00:13:35. The clearing code is not located (static: the
    reset `0x1405F48C0` only calls manager functions; none touches the flag manager directly).
12. **A guest's followed reset does not clear its copy** (inferred from live): the guest has two lines only for
    10012805 (NetSynced on, the 90 s drop); 0.3 s after its first followed reset the host logged `flag: 10012805
    on [NetSynced]` — the guest's restarted script made a networked set with no change on the guest. End state:
    on in both games, although the host's reset had cleared it. The guest follows 1.3–2.2 s after the host's
    reset (live, clocks aligned by 31.36 s); the host's own re-sets reach the guest before that.
13. **Dead code**: `write_home_queue` always returns 0, so `HOME_WRITTEN_IN_LOAD` is never set and the "Your
    world caught up" notice cannot show.
14. **What the setter hook does under `APPLYING`** (static, `gate_set_flag`): `set_flag_to`, `award_lot`,
    `give_item` and `home_write` set `APPLYING` around their game call. Under it the hook takes no `before`
    sample, so `after_set`, `note_local_change`, `handins::flag_on`, `npc_steps::see_call` and
    `solo_feel::pickup_taken` do not run. The tail after the original (`grace_map::mirror`, the era queue, the
    item-flag branch with `items_both::note_taken`) runs for every call that is not `HOME_WRITING`, `APPLYING`
    or not. The hook's local `ret` is the original's return value; the caller's return rva is read from
    `[r.rsp]` (as `after_set` does).
15. **Threads** (static): `flag_sync::tick`, `solo_rules::tick`, the pickup hook, the rest-wait hook and the
    group-rebuild hook run on the game thread. The setter hook runs on whatever thread calls the setter. The
    co-op driver thread only moves `progress::report`'s queue out and `take_received`'s queue in
    (`coop.rs`, `session.broadcast`): a progress message goes to **every** linked game, not to one.
16. **Return-site constants** (static): `RET_NET_RECEIVED` (4 sites) and `RET_ITEM_PICKUP` are compared without a
    byte check today; `npc_steps::install` byte-checks `RET_BATCH_NET` (`0x56D3FC`) as "the 5 bytes before it
    are a direct call to the setter". All seven sites this spec relies on are such direct calls.
17. **No pickup save in another's world** (static, `solo_feel::pending_save`): a guest's pickup asks for no
    save; its own-save writes reach the disk with the game's next own save.
18. **`flag_sync.rs` has no `use std::time`**: it writes `std::time::Duration` / `std::time::Instant` in full.
    `npc_steps.rs` and `handins.rs` see the parent's private items through `use super::*`.

## Decisions

Critic problems, in the critic's order. Each was checked against the code and, where it is about the game, the
image.

1. **[blocker] The home repair writes one character's treasure flags into another character's save — ACCEPTED,
   real.** `ledger_file` is name-only; the six ledgers on the owner's PC hold 3–9 flags, inside the design's
   import window; the live log shows a ledger carried over to a new character of the same name (item 7 above).
   The design's `import_owed`, the `.owed.txt` file, `repair_owed` and the journey rename are **removed**. No
   file content is ever written into a save. Instead the own save is the test: `already_taken` and
   `award_is_double` read `flag_sync::home_value` and use the ledger only when that read is impossible. A flag
   the ledger has but the own save reads off is picked up normally once, and the game (at home) or the new
   pickup-time write (as a guest) sets the flag. NG+ needs no guard: the own save is what the game reset.
   The critic's rule was tightened in one place: for a guest, "read off at home" is not enough for flags whose
   own-save write was not confirmed in this run; an in-memory set covers them for the run (never written to
   disk, never used at home).
2. **[blocker] `reset_temp_flags` clears temp flags the host has already set again — ACCEPTED, real.** Verified
   live: host reset 00:12:03.09, `1042362217 on` (networked site) at 03.28 and 03.83, guest follow at host time
   04.58; no later re-send. Changed as the critic asked, plus one step more: (a) every setter call with state on
   for a temp id is recorded, changed or not, with whether it came from the other game; (b) at a followed reset
   only ids with no "on" from the other game in the last `RESET_LAG` are cleared; (c) **every** seen temp id that
   was on — cleared or kept — is then confirmed with the host, and the guest takes the host's value both ways
   (set back, or cleared late), unless this game's own code touched the id since the reset. Asking about the
   kept ids too closes the reverse case the critic's text leaves open (the host set a flag just before its reset
   and did not set it again). `RESET_LAG` is 3 s, not 5: the live lags are 1.3–2.2 s, and a shorter window keeps
   fewer flags that are wrong.
3. **[important] The retry is a late blind write when this game's own scripts made the difference — ACCEPTED,
   real.** "Sender still on, both quiet" cannot tell "missed" from "set differently on purpose"; PORT item 70 is
   exactly that case. A new per-id record `by_script` (last change made by this game's own code) decides: when
   this game's own scripts changed the flag in the last 90 s and it differs, the incoming flag is **never**
   applied, now or later (`LeftOwn`, one log line). Only a difference whose only local writer in 90 s was the
   game's own sync is asked about. Because that case is "our scripts are not driving", the ask goes out 3 s
   after the message instead of 92 s, and applies only if the sender still has the state and `by_script` is still
   quiet.
4. **[important] The telling half of `leave_flush` can never run — ACCEPTED on the facts, and the flush is
   REMOVED rather than patched.** Verified: `switch_home` runs only with world type 1 and the session gone for
   two frames; `leave_session_now` calls `coop::leave()` in the same call and the driver returns at its next
   `stale` test before draining. The critic's patch (flush at the top of `leave_session_now`, one last drain in
   the driver, skip temp ids, log ages) still writes flags younger than 20 s. The host log shows five non-seed
   map flags with thousands digit 0 and 9 going off 6–19 s after turning on (item 10), so no age under
   `WORLD_SETTLE` separates progress from a momentary flag, and a momentary flag written at the end can never be
   turned off again (map offs are not shared, and the world it was read from is gone). A flag that is not
   carried leaves a world one step behind; a momentary flag stuck on can break a script. So: nothing younger
   than 20 s is sent or written when a session ends; the flags concerned are named in one log line; the settle
   queue is no longer emptied silently. `instant_leave.rs`, `coop.rs` and `features/session_actions.rs` are not
   touched by this spec.
5. **[important] The persistence proof gives a false verdict both ways — ACCEPTED, real.** The proof file keeps
   the last state per id, leaves temp ids out, is stamped with run id and character name, is compared only at
   the first own-world load of a later process (in the load, before the map's scripts), and a run that came
   home before it ended is marked so its result is labelled as proving nothing.
6. **[minor] Crossed asks swap the states; no rule for silence — ACCEPTED.** With decision 3 a crossed ask needs
   both games to have sent a message about a flag that neither one's scripts changed in 90 s, which the senders'
   own rules exclude; the tie-break is built anyway (an ASK for an id this game also holds from the asker: the
   host drops its own entry, so only the guest can apply and the host's state stands). An unanswered ask counts
   as a try after 5 s; three tries, then one outcome line. The critic's "later of the two holds + 92 s" is not
   needed: nothing waits on a hold any more.
7. **[minor] The world write of a pickup uses the synced list — ACCEPTED, and widened.** Every pickup write uses
   the new quiet setter call (5th argument 0). The critic's fix does not cover the second leak found while
   checking it: the home setter `0x1405D3600` always calls the setter with 5th argument 1, so `home_write` of a
   treasure flag whose id passes the list's filter would reach the host and mark the host's copy taken. For such
   an id the pickup is written in this world's copy only, quietly, not written home, and remembered for the run.
   Whether any item flag has such an id is static data: one start-up log line counts them.
8. **[minor] One sample after the call cannot say where the clear happens — ACCEPTED.** Both games watch their
   seen temp ids for 60 frames after every reset and log each change with its offset and whether a setter call
   explains it. `instant_join::rest` calls the same function, so the host's reset at a guest's instant join and
   the guest's reset at home are sampled too.

The design's own claims that the critic did not confirm, re-checked:

- "A flag first written by 0x1A reaches the own save through the host's message, which now lands in the agree
  arm": true for flags the host's own rules share (settled, not transient). Flags the host sets inside its 10 s
  load window are still not shared and not written home; that is the existing "setup is not progress" rule.
- "No loop from removing the `game_syncs` skip": true. Only `after_set`'s `Class::Emevd` arm fills `settling`;
  NetSynced receipts return earlier and the module's own writes run under `APPLYING`, which skips `after_set`.
- "`set_flag_quiet` cannot reach the other game": true (item 4).
- "The own-save group is known at the moment of the write": true (item 5); the plan reads the node type.
- "No new hook, no new game function": true for this spec too. `set_flag_quiet` is the hooked setter with the
  argument shape the game's own 0x1A receiver uses.
- The setter-hook tail (`gate_set_flag`, after the original) calls `items_both::note_taken` for **every**
  item-flag "on", including receipts from the game's own sync. That would put a flag the other player took into
  this character's ledger. Not in the design; fixed here under `pickup_flags`.
- The tag of an event-script call (`kind` 2) holds the event instance pointer at `+8` (static: the tag
  constructor at `0x1405D9510` stores kind 2 and its second argument; at both networked sites that argument is
  the event object whose id the same code reads at `+0x30`). `door_watch::event_of` turns it into the event id.
  Its vtable test reads the pointer, so the caller checks `door_watch::readable` first; anything else logs
  `event ?`.

Corrections made by the pre-implementation check (2026-12-04), each against the code:

- **The reset sample could not tell "cleared by the reset" from "was off already".** `after_world_reset` only
  read after the call. Added `before_world_reset()` (called just before the game call); the line now counts the
  flags that read on before and off after.
- **The reset watch would have logged this module's own quiet clears as "without the setter".** The watch's
  baseline is now taken after the clears, and `temp_write` keeps it in step with later quiet writes.
- **The clear list was cut to the watch's 256 ids.** The followed reset now reads every seen temp id; ids past
  `TEMP_ASK_MAX` (newest first) are left untouched, as today, never cleared without a confirm.
- **The seen list never emptied.** It is filled only in a session and dropped when the session is over, so a
  long solo run cannot fill it and a new host's world starts clean.
- **Return rvas had no guard.** `install` byte-checks all seven call sites the new code compares against; a
  mismatch logs one line and that part runs today's code.
- **`event_of` on an unchecked pointer** could fault inside the setter hook (a fault is not a panic): tag kind
  and `door_watch::readable` are tested first.
- **Locks.** The setter hook takes the `TEMP` lock, and `set_flag_*` re-enters that hook on the same thread, so
  every function that writes a flag must have released `TEMP` first. Stated as a rule under "Changes".
- **The proof's "went home" marker** covered a whole run, so a run that went home and then played a second
  session was labelled as proving nothing. The marker now ends a part of a run: flags written before it are
  dropped from the expectation, flags written after it are checked.
- **Counters and names** left open (the held counts did not add up, the proof statics had no names, the
  constants were not Rust) are fixed below.
- **Stated, not changed:** `award_is_double` now follows the own save as well. A guest whose own save already
  has a reward's flag (taken at home before the ledger existed) is no longer given that reward a second time by
  the host world's script. This is rule 1 ("nobody ends up with two or none"); the ledger alone missed it.

## Changes

Coordination with the other specs of this plan: `Live` entries are appended after whatever is last when this
lands (today `GuestWorldDrawing`, 90 entries); the counts below assume 90. Progress kinds 7 and 32+ are free
today (31 is the highest in use); spec 01 claims 40, so this spec uses **44–47**. If a number is taken at
implementation time, take the next free block of four. Spec 01 also edits `solo_rules::world_resets` (how the
Client arm reads the host's reset count): this spec only changes the `world_reset(..)` calls inside it. If spec
01's "the host keeps its session" lands, a host that stays in lobby state Host after its guest left sees no
session edge; `session_over()` then runs when it really leaves, which is harmless (asks end with "no answer").

Style: CRLF line endings, not rustfmt-clean, match the surrounding code. `flag_sync.rs` writes
`std::time::Duration` and `std::time::Instant` in full; keep that (no new `use`). Every new body that runs
inside a hook is wrapped in `catch_unwind` like its neighbours. Every "first N" log cap is its own
`static .._LOGS: AtomicU32` counted with `fetch_add`, like `HELD_BACK`.

Locks and threads (a rule for every function below):

- No lock is held across a game call. `set_flag_to` / `set_flag_quiet` / `home_write` re-enter `gate_set_flag`
  on the same thread, and that hook locks `TEMP` (std `Mutex`, not re-entrant): a function that holds `TEMP`
  while it writes a flag deadlocks the game thread. `HELD`, `RESET_ASK`, `RESET_WATCH` and `RESET_BEFORE`
  follow the same discipline. The pattern everywhere: lock, copy out what is needed, unlock, call the game
  (`flag_value`, `home_value`, the setters), lock again to store the result.
- A poisoned or unavailable lock means "skip this step" (`if let Ok(..)`), never a panic.
- Inside `gate_set_flag` the new code takes only `TEMP`, for a map update, and calls nothing while holding it.
- All new state is written on the game thread except `TEMP` (any thread, under its lock) and the atomics.

### `solo_rules.rs`

- `enum Live`: append `HeldFlags, NetFlagsHome, PickupFlags, MapFlagsOnly, ResetTempFlags`.
- `LIVE_NAMES` and `LIVE_ON`: 90 -> 95 (or the current size + 5), five more `const { AtomicBool::new(true) },`
  lines; texts in "Live switches" below (none may contain the upper-case word `OFF`, which
  `only_the_switches_that_say_they_start_off_are_off` keys on).
- `LIVE_FILE_STAMP`: today `"[defaults 2026-12-04c]"`; set it to `"[defaults 2026-12-04d]"`, or, when another
  spec of this plan landed first, to the next value never used (`"[defaults 2026-12-05a]"`, `..b`, ...). One
  bump per landing is enough.
- `fn world_reset(base: usize, why: &str, followed: bool) -> bool`. Order inside, after the byte check passed:
  `crate::flag_sync::world_reset_now()` (as today), the log line (as today),
  `crate::flag_sync::before_world_reset()`, the game call, `crate::flag_sync::after_world_reset(followed)`,
  `true`. When the byte check fails nothing new is called. Call sites: `"the host rested"` (inside
  `gate_rest_wait`) and `"a guest rested"` pass `false`; `"following the host's world reset"` passes `true`.

### `instant_join.rs`

- `rest()`: `crate::flag_sync::before_world_reset()` just before the `unsafe` block that calls the reset;
  after the existing `crate::flag_sync::world_reset_now()`, `crate::flag_sync::after_world_reset(false)`.
  (`rest` returns early when `base == 0 || !READY`: neither is called then.)

### `grace_map.rs`

- Add `pub(crate) fn is_overlaid(group: u32) -> bool { overlaid(group).is_some() }`.

### `door_watch.rs`

- `fn event_of` becomes `pub(crate)`.

### `flag_sync.rs`

#### New constants and statics

```rust
const KIND_FLAG_ASK: u8 = 44;   // id = flag, who = asker's name
const KIND_FLAG_IS: u8 = 45;    // id = flag, who = "0|name" or "1|name"
const KIND_TEMP_ASK: u8 = 46;   // id = number of ids, who = "name|id,id,..."   (at most TEMP_CHUNK ids)
const KIND_TEMP_IS: u8 = 47;    // id = number of ids, who = "name|id+,id-,..." (+ = on at the answerer)

const HELD_ASK_AFTER: std::time::Duration = std::time::Duration::from_secs(3);
const HELD_ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
const HELD_TRIES: u8 = 3;
const HELD_MAX: usize = 64;
const RESET_LAG: std::time::Duration = std::time::Duration::from_secs(3);
const RESET_ANSWER_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
const RESET_TRIES: u8 = 2;          // asks in all (the first one included)
const TEMP_CHUNK: usize = 14;       // ids per message
const TEMP_ASK_MAX: usize = 56;     // ids cleared / asked about per reset (4 messages)
const TEMP_MAX: usize = 4096;       // seen temp ids per session
const RESET_WATCH_FRAMES: u32 = 60;
const RESET_WATCH_IDS: usize = 256;
const RESET_WATCH_LINES: u32 = 40;
const PROOF_MAX_LINES: usize = 5000;
/// Return rvas of the event scripts' networked sets (single, batch): the game sends packet 0x1A after each.
const RET_EMEVD_NET: [usize; 2] = [0x56_D262, 0x56_D3FC];
```

`TEMP_CHUNK` 14: a `who` is cut at 256 bytes (`MAX_PROGRESS_NAME`); 14 ids x 12 bytes + a name of at most 48
bytes + 1 = 217. (`0x56_D3FC` is also `npc_steps::RET_BATCH_NET`; the two constants stay separate.)

Below, `Instant` and `Duration` stand for `std::time::Instant` and `std::time::Duration`.

- `LocalChanges` gains `by_script: HashMap<u32, Instant>`. `note_local_change(id, net_synced)`: when
  `!net_synced`, also `by_script.insert(id, now)`. New `fn own_scripts_lately(id: u32) -> Option<Duration>`:
  the elapsed time of `by_script[id]` when it is under `LOCAL_HOLD`, else `None`. ("Scripts" here is every
  caller that is not the game's network receive: event and talk scripts, ObjActs, the game's own code.)
  `scripts_changed_lately` (used by npc_steps) is not changed.
- `struct HeldFlag { id: u32, want: bool, kind: u8, from: u64, who: String, due: Instant, tries: u8 }`,
  `static HELD: Mutex<Vec<HeldFlag>>` (one entry per id: a new arrival for an id replaces the entry, whoever
  sent it; past `HELD_MAX` the oldest entry is removed and counted as "dropped at the end"),
  `static HELD_COUNTS: [AtomicU32; 8]`: 0 agreed, 1 left own, 2 asked, 3 applied, 4 moved on, 5 no answer,
  6 settled without an answer (agreed by itself, this game's scripts set it since, or unreadable), 7 dropped at
  the end. Every `Ask` entry ends in exactly one of 3–7.
- `struct TempFlag { on_at: Instant, other_on_at: Option<Instant>, touched_at: Option<Instant>, touched_rva:
  usize }`, `static TEMP: Mutex<Option<HashMap<u32, TempFlag>>>` (filled only in a session, at most `TEMP_MAX`
  ids; a full map takes no new ids and logs once per session `flag_sync: more than 4096 temp map flags seen
  — new ones are not followed at a world reset`; emptied by `session_over()`),
  `static TEMP_FULL_LOGGED: AtomicBool`.
- `struct ResetWatch { at: Instant, frames: u32, lines: u32, changes: u32, last: Vec<(u32, Option<bool>)>,
  sampled: Instant }`, `static RESET_WATCH: Mutex<Option<ResetWatch>>`.
- `static RESET_BEFORE: Mutex<Option<Vec<(u32, Option<bool>)>>>` (the sample `before_world_reset` took).
- `struct ResetAsk { at: Instant, asked_at: Instant, tries: u8, pending: Vec<u32> }`,
  `static RESET_ASK: Mutex<Option<ResetAsk>>` (a newer followed reset replaces it).
- `static PICKUP_WRITING: AtomicBool`, `static WAS_IN_SESSION: AtomicBool`, `static OUT_TICKS: AtomicU32`.
- `static RET_SITES_OK: AtomicBool`, `static RESEND_SITES_OK: AtomicBool` (both false until `install` checked).
- `static PROOF_CHECKED: Mutex<Option<HashSet<String>>>` (character names whose proof was checked in this
  process), `static PROOF_DIRTY: Mutex<Option<HashSet<String>>>` (names with a proof line appended since their
  last marker).
- `fn switch_on(which: crate::solo_rules::Live) -> bool { crate::solo_rules::live(which) }` and
  `use crate::solo_rules::Live;` at the top of `flag_sync.rs` (npc_steps gets both through `use super::*`; the
  name `switch_on` avoids its and handins' own `fn live()`).

#### `install`: the call-site guard (new `fn check_return_sites(base: usize)`)

Called from `install` inside the existing `if ok { .. }` (the setter hook is in), before `install_home_write`.
`calls(rva)` is the test `npc_steps::install` already uses: the byte at `base + rva - 5` is `0xE8` and
`(base + rva).wrapping_add_signed(peek::<i32>(base + rva - 4) as isize) == base + SET_FLAG_OFFSET`. No other game
byte is stored.

- `RET_SITES_OK` = `calls` holds for all four `RET_NET_RECEIVED` and for `RET_ITEM_PICKUP`. If not:
  `log::warn!("flag_sync: the setter's network-receive / item-award call sites moved; item flags are noted as
  before")`, and the two new branches of the item-flag tail are not taken (today's branch runs).
- `RESEND_SITES_OK` = `calls` holds for both `RET_EMEVD_NET`. If not: `log::warn!("flag_sync: the event
  scripts' networked flag set calls moved; re-sends are not logged")`, and the re-send line never logs.
- Both true: `log::info!("flag_sync: the setter's 7 call sites read as expected (network receive x4, item
  award, networked event set x2)")`.

`other_on_at` (below) needs no flag: with moved sites the rvas never match, every seen temp flag that is on is
cleared at a followed reset and the host's answer sets back the ones it has on.

#### New pure functions (all with unit tests, see "Tests")

```rust
enum Held { Agrees, LeftOwn, Ask, Unread }
fn held_verdict(local: Option<bool>, incoming: bool, own_scripts_lately: bool) -> Held
//  local None -> Unread; local == incoming -> Agrees; own_scripts_lately -> LeftOwn; else Ask

enum Answer { Agree, LeftOwn, MovedOn, Apply, Unread }
fn ask_verdict(want: bool, answer: bool, local: Option<bool>, own_scripts_lately: bool) -> Answer
//  local None -> Unread; local == want -> Agree; own_scripts_lately -> LeftOwn; answer != want -> MovedOn; else Apply

fn crossed_ask(this_is_host: bool, holds_same_id_from_asker: bool) -> bool   // true = drop this game's own entry
//  this_is_host && holds_same_id_from_asker

fn encode_is(on: bool, name: &str) -> String            // "1|name" / "0|name"
fn decode_is(who: &str) -> Option<(bool, &str)>         // split_once('|'); state must be "0" or "1"

fn settled_actions(still_on: bool, in_session: bool, guest_world: bool) -> (bool, bool)
//  (send, home) = (still_on && in_session, still_on && guest_world); no "the game synced it" input

enum Share { Story, World, No }
fn emevd_share(id: u32, story_ok: bool, transient: bool, settled: bool, world_on: bool, map_only: bool) -> Share
//  !transient && story_ok -> Story; !transient && settled && world_on && (id >= 10_000_000 || !map_only) -> World; else No

fn refuses_misfiled(kind: u8, id: u32, personal: bool, per_player: bool) -> Option<&'static str>
//  the first rule that matches; any other kind -> None
//  KIND_WORLD && id < 10_000_000            -> Some("not a map flag")
//  STORY | STORY_OFF | WORLD && personal    -> Some("an item flag group that is each player's own")
//  STORY | STORY_OFF | WORLD && per_player  -> Some("a per-player shop flag")

fn still_settling(age: Duration) -> bool                 // age < WORLD_SETTLE; world_flags_tick's due filter is !still_settling(age)

fn reset_cleared(id: u32) -> bool        // id >= 10_000_000 && matches!((id / 1000) % 10, 2 | 5)
fn volatile_synced(id: u32) -> bool      // ((10_000..60_000).contains(&id) || id >= 100_000) && matches!((id / 1000) % 10, 2 | 3 | 5)
fn reset_keeps(since_other_on: Option<Duration>) -> bool // Some(d) if d < RESET_LAG

enum Fix { Nothing, On, Off }
fn after_answer(host_on: bool, here: Option<bool>, touched_since_reset: bool) -> Fix
//  touched -> Nothing; here None -> Nothing; host_on && here == Some(false) -> On; !host_on && here == Some(true) -> Off

fn encode_ids(name: &str, ids: &[u32]) -> String                 // "name|id,id"
fn decode_ids(who: &str) -> Option<(&str, Vec<u32>)>             // rsplit_once('|'); at most TEMP_CHUNK ids; an empty list is valid
fn encode_states(name: &str, states: &[(u32, bool)]) -> String   // "name|id+,id-"
fn decode_states(who: &str) -> Option<(&str, Vec<(u32, bool)>)>

enum Pickup { Nothing, Own, WorldAndHome }
fn pickup_plan(world_type: u8, id: u32, node_kind: Option<u32>, overlaid: bool) -> Pickup
//  world_type == 0 || id == 0 -> Nothing; node_kind == Some(1) || overlaid -> Own; else WorldAndHome

fn reset_call_cleared(before: &[(u32, Option<bool>)], after: &[(u32, Option<bool>)]) -> (usize, Vec<u32>)
//  same ids in the same order; (how many read Some(true) before, the ids that read Some(true) before and Some(false) after)

struct ProofRun { run: String, went_home: bool, flags: Vec<(u32, bool)> }
fn proof_expect(text: &str, this_run: &str, name: &str) -> Vec<ProofRun>
//  lines of `name` whose run is not `this_run`, grouped by run in file order. Inside a run, in file order: a flag
//  line sets the id's state (the last one wins) and went_home = false; a marker line empties the run's flags
//  and sets went_home = true. So went_home == true means "the run's last word was going home" (flags empty).
fn proof_keep(text: &str, this_run: &str, name: &str) -> String
//  the file without every line of `name` from another run (flag and marker lines); lines of this run and of
//  other names stay, in order; lines that do not parse are dropped; at most the last PROOF_MAX_LINES lines
```

A proof line parses as `run|id|state|name` with `splitn(4, '|')`: `id` a `u32`, `state` one of `0`, `1`, `h`
(`h` only with id 0); the name is the rest of the line and may contain `|`.

#### `set_flag_to` / new `set_flag_quiet`

Split the body into `fn set_flag_raw(id: u32, on: bool, log: u8) -> bool` (today's body, `APPLYING` set around
the call as today, `log` passed as the 5th argument, 6th stays 0). `set_flag_to(id, on)` =
`set_flag_raw(id, on, 1)`. New `fn set_flag_quiet(id: u32, on: bool) -> bool` = `set_flag_raw(id, on, 0)`: the
bit is written, nothing is appended to the list at `flagman+0xC0`, nothing is sent; this is the argument shape
of the game's own 0x1A receiver. Failure path unchanged (flag manager missing or not `ARMED`: returns false,
writes nothing). Because `APPLYING` is set, the hook runs no `after_set` for these writes (item 14): they are
never reported back and never count as a local change.

#### `gate_set_flag` (setter hook, `0x1405D3410`, existing 15-byte guard, hook kind unchanged)

Nothing changes before `call_original`. Right after it, read once (the existing code already reads all three
after the original): `id = peek::<u32>(r.rdx as usize)`, `on = r.r8 as u8 != 0`, `caller` = the return rva
(`peek::<usize>(r.rsp as usize).wrapping_sub(base)`, 0 when `r.rsp == 0`), `applying =
APPLYING.load(..)`, `home = HOME_WRITING.load(..)`. (`ret` in this function is the original's return value; do
not reuse the name.) The additions, in this order, each in its own `catch_unwind`:

1. **Temp record** (new `fn temp_note(id: u32, on: bool, caller: usize, applying: bool)`). Condition, cheapest
   test first: `reset_cleared(id) && ARMED && !home && in_session()`. Under the `TEMP` lock only:
   - `on`: take the entry, or create it when the map holds fewer than `TEMP_MAX` ids (a full map: the once-only
     line, return); `on_at = now`; when `RET_NET_RECEIVED.contains(&caller)`, or `applying` and not
     `PICKUP_WRITING` (this module applying the other game's message or the host's answer), `other_on_at =
     Some(now)`;
   - any state, the entry exists, `!applying`: `touched_at = Some(now)`, `touched_rva = caller`. (This
     module's own quiet clears and set-backs are `applying`, so they never count as "touched".)
2. **Re-send line.** When `RESEND_SITES_OK`, `before` is `Some((id, Some(old)))`, `on == old`,
   `RET_EMEVD_NET.contains(&caller)`, `in_session()` and `!settled_in_world()` (the 10 s after a load, a reset
   or a mode switch): log, first 40 per run, `flag: {id} {on|off} again [networked, no change] event {e} — the
   game re-sends it`. `e`: with `tag = r.r9 as usize`, when `peek::<u8>(tag) == 2`, `ev = peek::<usize>(tag +
   8)` and `crate::door_watch::readable(ev, 0x38)`, the id from `crate::door_watch::event_of(ev)`; in every
   other case `?`. (`before` is `None` under `APPLYING`, so this module's own writes never log here.)
3. **The item-flag tail** (the existing `if id != 0 && with_tables(|t| t.loot.contains(&id)) == Some(true)`
   block inside the `r.r8 as u8 != 0` closure). `grace_map::mirror` and the grace / era lines above it are not
   touched. In every case the block does nothing while `PICKUP_WRITING` is set (`pickup_kept` does its own
   bookkeeping, and must not have a carried id written home behind its back). Otherwise, with
   `switch_on(Live::PickupFlags) && RET_SITES_OK`, the block becomes:
   - `RET_NET_RECEIVED.contains(&caller)`: no `note_taken`, no home write; log, first 20,
     `flag_sync: item flag {id} on from the game's own sync — not this character's pickup, not noted`;
   - otherwise `note_taken(id)`, then `home_write(id, true)` when
     `(caller == RET_ITEM_PICKUP && world_type() != 0) || (keep_for_own_world(id) && in_session())`. The first
     half is new: the flag of a lot the game itself awarded to this guest goes home whatever its id range
     (`home_write` still refuses 60,000–89,999, which are the own save already; the award's own setter call
     already used 5th argument 1, so this adds nothing to what the game's list carries).
   With the switch off or `RET_SITES_OK` false the block is today's code, unchanged.

#### `after_set`

Only the `sync_kind` match changes (the "off" half above it already tests `id >= 10_000_000` for map flags):

- The arm `Class::Emevd if !transient && settled_in_world() && crate::solo_rules::live_world_flags()` gets the
  guard `Class::Emevd if matches!(emevd_share(id, false, transient, settled_in_world(),
  crate::solo_rules::live_world_flags(), switch_on(Live::MapFlagsOnly)), Share::World)`; its body is unchanged
  (the story arm above it is unchanged and already took the story case, so `story_ok` is passed as false).
- A new arm directly after it, before `_ => return`: `Class::Emevd if id < 10_000_000 && !transient &&
  settled_in_world() && crate::solo_rules::live_world_flags() && switch_on(Live::MapFlagsOnly) => { log, first
  20, "flag_sync: flag {id} on stays this player's own (not a map flag, not a shared story flag)"; return }`.
  It is reached only by flags the story arm refused: per-player shop flags, personal groups, or any flag under
  8 digits while `story_flags` is switched off.

#### `world_flags_tick` (replaces the body)

```
if !in_session() { return }                       // entries wait; session_over() names and drops them
                                                  // (today they are removed here unsent, without a line)
due = the ids of `settling` with age >= WORLD_SETTLE, removed from `settling`, minus transient ones
if due is empty or !live_world_flags() { return }
net_home = switch_on(Live::NetFlagsHome)
for id in due:
    step = npc_steps::settled(id)
    if !net_home && game_syncs(id) { continue }   // today's skip, only with the switch off
    (send, home) = settled_actions(flag_value(id) == Some(true), true, world_type() != 0)
    if let Some(step) = step { if send { npc_steps::send_settled(step) } ; continue }
    if send { progress::report(KIND_WORLD, id, own_name()) }
    if home { home_write(id, true) }
```

#### `apply`

The existing first two tests stay first (not in a session: return; `host_refuses_story`). Then:

1. Between the `host_refuses_story` block and `match e.kind`: when `switch_on(Live::MapFlagsOnly)` and
   `refuses_misfiled(e.kind, e.id, crate::solo_feel::personal_flag(e.id), per_player)` is `Some(why)`: log,
   first 40, `flag_sync: {kind} flag {id} from {who} refused — {why}`, return.
   `per_player` = `with_tables(|t| t.per_player.contains(&e.id)).unwrap_or(false)`.
2. A new match arm directly before the arm `KIND_OBJECT | KIND_STORY | KIND_WORLD if
   changed_here_lately(e.id)` (so after the `GRACE` arm):
   `KIND_OBJECT | KIND_STORY | KIND_WORLD | KIND_STORY_OFF if switch_on(Live::HeldFlags) &&
   changed_here_lately(e.id) => held_arrival(e)`. The two existing 90 s arms (that one, and `KIND_STORY_OFF if
   changed_here_lately(e.id) => {}`) stay where they are and are reached only with the switch off.
   `KIND_BOSS` and `KIND_DEATH` are never held, as today.
3. Four new arms before the final `other =>` arm: `KIND_FLAG_ASK => held_asked(e, lobby)`, `KIND_FLAG_IS =>
   held_answered(e)`, `KIND_TEMP_ASK => temp_asked(e, lobby)`, `KIND_TEMP_IS => temp_answered(e, lobby)`.
   Answering (`held_asked`, `temp_asked`) reads flags only and does not look at this game's switches; taking
   an answer needs the entry that only a switched-on game creates.

`kind_name` gains `KIND_STORY_OFF => "story/quest off"`.

In the lines below `{on|off}` is the state the sender shared (`want`) unless the line says "here", `{who}` is
the sender's character name (`e.who`; never `e.from`, which is a peer id and is not logged), and `{kind}` is
`kind_name(e.kind)`.

**The home step** (new `fn held_home(id: u32, want: bool) -> &'static str`, used by every "agrees" outcome):
on a host (`world_type() == 0`) returns `""`. On a guest: `!keep_for_own_world(id)` -> `"not kept"`;
`home_value(id) == Some(want)` -> `"unchanged"`; else `home_write(id, want)` -> `"written"` when it returned
true, `"NOT taken"` when false. This is the rule the normal apply arm uses (`keep_for_own_world`), so NPC quest
blocks 3,100–4,999 and ending requests are never written home here either.

**`held_arrival(e)`**: `want = e.kind != KIND_STORY_OFF`; `held_verdict(flag_value(e.id), want,
own_scripts_lately(e.id).is_some())`:

- `Agrees`: nothing is written in this world; `held_home`. Log (first 200): `flag_sync: {kind} flag {id} from
  {who} already {on|off} here — own world {written|unchanged|not kept|NOT taken}`; on a host the line ends
  after `here`. Count 0 (agreed).
- `LeftOwn`: nothing is written anywhere. Log (first 100): `flag_sync: {kind} flag {id} from {who}
  left {on|off} here — this game's own scripts set it {n} s ago` (`{on|off}` = this game's state, `n` from
  `own_scripts_lately`). Count 1 (left own).
- `Ask`: replace or push `HeldFlag { id, want, kind: e.kind, from: e.from, who: e.who.clone(), due: now +
  HELD_ASK_AFTER, tries: 0 }`. Log (first 200): `flag_sync: held {kind} flag {id} from {who} (here {on|off},
  last changed by the game's own sync) — asking {who} in 3 s`. Count 2 (asked).
- `Unread`: log (first 20) `flag_sync: {kind} flag {id} from {who} not readable here — nothing done`.

**`held_tick(lobby)`** (per frame; returns at once unless `lobby` is Host or Client — entries of an ended
session are dropped by `session_over()`): take the entries with `due <= now` out of `HELD` (lock released),
then for each, the first rule that matches:

- `flag_value(id) == Some(want)` -> `held_home`, line `flag_sync: held flag {id}: already {on|off}
  here now — own world {..}` (host: ends after `now`), count 6;
- `own_scripts_lately(id).is_some()` -> line `flag_sync: held flag {id}: this game's own scripts set it since
  — left {on|off}` (this game's state), count 6;
- `tries == HELD_TRIES` -> line `flag_sync: held flag {id}: no answer from {who} after 3 asks — left {on|off}
  here` (this game's state, `?` when unreadable), count 5;
- else `progress::report(KIND_FLAG_ASK, id, own_name())`, `tries += 1`, `due = now + HELD_ANSWER_WAIT`, and
  the entry goes back into `HELD` (unless a newer arrival for the id took its place meanwhile).

So an unanswered entry lives 3 s + 3 x 5 s = 18 s.

**`held_asked(e, lobby)`**: if `crossed_ask(lobby == Some(LobbyState::Host), HELD has an entry with id == e.id
&& from == e.from)`: remove this game's entry, line `flag_sync: held flag {id}: both games asked — the host's
state stands`, count 6. Then, when `flag_value(e.id)` is `Some(v)`: `progress::report(KIND_FLAG_IS, e.id,
encode_is(v, &own_name()))`. Nothing is written. Unreadable: no answer (the asker runs out of tries). Because
messages go to every game, a third game also answers an ask that was not about its flag; the asker ignores
that answer (next paragraph).

**`held_answered(e)`**: take the entry with `id == e.id && from == e.from && tries > 0` out of `HELD`; none ->
ignore the message (an answer from a game that was not asked, or a late one). `decode_is` fails -> put the
entry back, ignore. `ask_verdict(want, answer, flag_value(id), own_scripts_lately(id).is_some())`, the entry
stays removed in every case, one line each:

- `Apply`: `set_flag_to(id, want)`, `LAST_APPLIED[from] = now`, `home_write(id, want)` if
  `keep_for_own_world(id)`; `flag_sync: held flag {id}: {who} still has it {on|off} — applied now`. Count 3.
- `MovedOn`: `flag_sync: held flag {id}: {who} no longer has it {on|off} — nothing to do` (both read the
  same). Count 4.
- `Agree`: `held_home`; `flag_sync: held flag {id}: already {on|off} here now — own world {..}`. Count 6.
- `LeftOwn`: the line of `held_tick`'s second rule. Count 6.
- `Unread`: `flag_sync: held flag {id}: not readable here — nothing done`. Count 6.

#### `session_over()` (new; from `tick()` on the session edge)

`tick()` computes `now_in = matches!(lobby, Some(LobbyState::Host | LobbyState::Client))` from the `lobby` it
already reads. `now_in`: `WAS_IN_SESSION = true`, `OUT_TICKS = 0`. Not `now_in` while `WAS_IN_SESSION`:
`OUT_TICKS += 1`; at 2, `WAS_IN_SESSION = false` and `session_over()` (two frames, so one unreadable frame does
not end it; `lobby` `None` counts as not in a session):

1. Take every entry of `Learned.settling` (through `with_learned`) and of npc_steps' `settling` (new
   `npc_steps::drop_settling() -> Vec<(u32, Duration)>`), ids merged, the older age kept. When there are any:
   `flag_sync: session over — {n} map flag(s) still settling are not carried: [{id} ({age} s, {on|off|?} now),
   ..]` (first 32 ids, `n` counts all). Nothing is sent or written.
2. Empty `HELD` (each entry counts 7) and log, always (all zeros included: the line shows the code ran),
   `flag_sync: session over — held flags: {a} agreed, {l} left to this game's scripts, {w} asked ({p} applied, {m} moved on, {g} no
   answer, {s} settled without an answer, {d} dropped at the end)`; reset the counters to 0.
3. `RESET_ASK = None`, `RESET_BEFORE = None`, `TEMP = None`, `TEMP_FULL_LOGGED = false`. A running
   `RESET_WATCH` is left to finish (it only logs). `LOCAL_CHANGES` is not touched.

#### World resets: `before_world_reset()`, `after_world_reset(followed: bool)` (new, both `pub(crate)`), `reset_tick(lobby)`, the two message handlers

Both functions run on the game thread, in the same call as the game's reset (solo_rules `world_reset`,
instant_join `rest`), and return at once when not `ARMED`. "Seen ids, newest first" below is: the keys of
`TEMP` sorted by `on_at` descending, then by id ascending, copied out under the lock.

**`before_world_reset()`**: `ids` = the first `RESET_WATCH_IDS` seen ids, newest first; `RESET_BEFORE =
Some(ids with their flag_value)`. An empty `TEMP` stores an empty list.

**`after_world_reset(followed)`**, in this order:

1. `before = RESET_BEFORE.take()` (missing: the same ids, each with `None`); `after` = the same ids with their
   `flag_value` now. `(was_on, cleared) = reset_call_cleared(&before, &after)`. When `was_on > 0`:
   `flag_sync: world reset — {c} of {w} seen temp map flags that read on before it read off right after it
   {cleared:?}` (first 16 ids; `c` = `cleared.len()`, `w` = `was_on`). This is the line that says whether the
   reset call itself clears them, on a host and on a guest.
2. Only when `followed && lobby() == Some(LobbyState::Client) && world_type() != 0 &&
   switch_on(Live::ResetTempFlags)`:
   - `on_now` = **every** seen id (not only the first 256), newest first, whose `flag_value` is `Some(true)`,
     with its `other_on_at`; all read and copied before any write;
   - `asked` = the first `TEMP_ASK_MAX` of `on_now`. The rest are **left untouched** (not cleared, not asked:
     today's behaviour) and, when there are any, logged: `flag_sync: following a world reset — {n} more temp
     map flag(s) are on here and left as they are (over the limit of 56)`;
   - `kept` = those of `asked` with `reset_keeps(other_on_at.map(|t| t.elapsed()))`; `cleared` = the rest of
     `asked`, each `set_flag_quiet(id, false)`;
   - `flag_sync: following a world reset — cleared {cleared:?}, kept (set again by the host in the last 3 s)
     {kept:?}; asking the host about {n}` (`n` = `asked.len()`; logged also when `asked` is empty, then
     nothing more happens in this step);
   - `RESET_ASK = Some(ResetAsk { at: now, asked_at: now, tries: 1, pending: asked })` and one
     `progress::report(KIND_TEMP_ASK, chunk.len() as u32, encode_ids(&own_name(), chunk))` per chunk of
     `TEMP_CHUNK`.
   The clears run inside the same call as the reset, before the game restarts any script (live: the host's first
   script write came 0.19 s after its reset). `at` is taken after the clears.
3. `RESET_WATCH = Some(ResetWatch { at: now, frames: RESET_WATCH_FRAMES, lines: 0, changes: 0, last: the ids of
   step 1 with their flag_value read again now (after step 2's clears), sampled: now })`. An empty id list
   starts no watch. A new reset replaces a running watch.

**`temp_write(id: u32, on: bool)`** (new; used by `temp_answered`): `set_flag_quiet(id, on)`, then, when a
watch is running and holds the id, its `last` value becomes `Some(on)` (so the watch does not log this
module's own write as a change "without the setter").

**`temp_asked(e, lobby)`**: only when `lobby == Some(LobbyState::Host)`. `decode_ids(&e.who)` (failure: ignore);
ids that are not `reset_cleared` are dropped; `states` = `(id, flag_value(id) == Some(true))`;
`progress::report(KIND_TEMP_IS, states.len() as u32, encode_states(&own_name(), &states))`;
`flag_sync: {who} asked about {n} temp map flag(s) after a world reset — {k} on here` (`{who}` = the decoded
name). Nothing is written. The host answers with what it reads at that moment: its own scripts ran 0.2–0.7 s
after its reset, the ask arrives 1.3–2.2 s after it (live).

**`temp_answered(e, lobby)`**: only when `lobby == Some(LobbyState::Client)` and `RESET_ASK` is set (only a
host answers, so no sender check is needed; with two guests each takes the host's answer to either ask, which
is the host's state all the same). `decode_states(&e.who)` (failure: ignore). Copy `RESET_ASK.at` and take the
answered ids that are in `pending` out of it (lock released). For each `(id, host_on)` of those: `touched` =
`TEMP[id].touched_at` is `Some(t)` with `t > at`; `after_answer(host_on, flag_value(id), touched)`: `On` ->
`temp_write(id, true)`, `Off` -> `temp_write(id, false)`. One line per message: `flag_sync: after the world
reset {who} has {on:?} on — set back {set:?}, cleared {cl:?}, left as this game set them since {left:?}`, or,
when the three lists are empty, `flag_sync: after the world reset {who} has {on:?} on — nothing to change`.
`pending` empty -> `RESET_ASK = None`.

**`reset_tick(lobby)`** (per frame):

- watch (in or out of a session): copy the watch out; for each `(id, last)`: `v = flag_value(id)`; when `v !=
  last`: `changes += 1` and, while `lines < RESET_WATCH_LINES`, if `TEMP[id].touched_at` is `Some(t)` with `t >
  sampled` -> `flag_sync: temp flag {id} {on|off} +{ms} ms after the reset by rva {rva:#x}` (`rva` =
  `touched_rva`), else `flag_sync: temp flag {id} {on|off} without the setter +{ms} ms after the reset`
  (`ms` = `at.elapsed()`); `last = v`. Then `sampled = now`, `frames -= 1`; at 0: `flag_sync: reset watch over
  — {c} temp flag change(s) in 60 frames` and the watch is dropped; else it is stored back, unless a newer
  watch replaced it meanwhile (compare `at`).
- ask timeout: when `lobby != Some(LobbyState::Client)`, `RESET_ASK = None`. Else, with `pending` not empty and
  `asked_at.elapsed() >= RESET_ANSWER_WAIT`: `tries < RESET_TRIES` -> send the pending ids again (same
  chunks), `tries += 1`, `asked_at = now`, line `flag_sync: no answer about {pending:?} after a world reset —
  asked again`; else `flag_sync: no answer about {pending:?} after a world reset — left as they are` and
  `RESET_ASK = None` (the flags stay at their provisional state: cleared, or kept).

#### Pickups: `pickup_kept(id: u32) -> bool` (new, `pub(crate)`; replaces `keep_for_home` in items_both)

```
if !switch_on(Live::PickupFlags) { keep_for_home(id); return true }     // today's path
if world_type() == 0 || id == 0 { return true }                         // the game set it
fm   = peek::<usize>(base + FLAG_MAN_OFFSET)
kind = if fm >= 0x10000 && peek::<u32>(fm + 0x1C) == 1000
           { crate::quest_watch::node(fm, id / 1000).map(|n| peek::<u32>(n + 0x28)) } else { None }
plan = pickup_plan(world_type(), id, kind, crate::grace_map::is_overlaid(id / 1000))
wrote = flag_value(id) != Some(true)
if wrote { PICKUP_WRITING = true; set_flag_quiet(id, true); PICKUP_WRITING = false }
carried = volatile_synced(id)
if plan == WorldAndHome && !carried { home_write(id, true) }
own = home_value(id)
if plan == Own && wrote && own == Some(true) { proof_note(id, true) }  // home_write notes its own writes
log (first 500); return own == Some(true)
```

Called on the game thread only (the pickup hook after the original, items_both's `give_copy` from its tick).
`PICKUP_WRITING` is a plain store before and after the one call; nothing between them can unwind.

- `Own` (the group is this character's own save in another's world: node type 1 — the grace groups 60–89,
  groups 6–8 and solo_feel's personal groups there — or a grace_map overlay whose writes `grace_map::mirror`
  copies into the own block): the quiet setter call is the whole write.
  `flag_sync: pickup flag {id} set in this character's own save (group {g} kind {k}; own save reads {on|off|?})`.
- `WorldAndHome` (a per-world buffer, or an unreadable node): the quiet write marks it in this world's copy,
  `home_write` puts it in the own save. `flag_sync: pickup flag {id} set in this world's copy and written home
  (group {g} kind {k}; own save reads {on|off|?})`.
- `WorldAndHome` with `carried`: `flag_sync: pickup flag {id} set in this world's copy only — its id is one the
  game's own flag list carries to the other game, so it is not written home; refused again in this run only`.
  Nothing is appended to this line.
- The first two lines get ` — NOT confirmed; refused again in this run only` appended when `own != Some(true)`.
  `{g}` = `id / 1000`, `{k}` = the node type or `?`.

`with_tables`, where the tables are built (after the existing `tables ready` line): `flag_sync: {n} of {m} item
flags have ids the game's own flag list carries (e.g. {first 6:?})`, `m` = `built.loot.len()`, `n` = how many
of `built.loot` are `volatile_synced`, the examples the 6 lowest ids.

`keep_for_home` stays (used with the switch off).

#### The proof file, `home_write`, `gate_group_rebuild`, `own_world_tick`

- File `home-written.txt` beside the logs (new `fn proof_file()`: `active_log_dir()?.parent()?.join(..)`, as
  `transient_file` does), lines `{run}|{id}|{0|1}|{name}` and the marker `{run}|0|h|{name}`; `run` =
  `crate::logger::active_run_id()` or `unknown-run`, with any `|` in it replaced by `_`; newlines in the name
  become spaces; the name is the rest of the line. The file holds flag ids and character names only, is never
  read to write a flag, and is not a log (it is not uploaded).
- `fn proof_note(id: u32, on: bool)`: `name = own_name()`; `"Your partner"` -> return; append the flag line
  (create + append, errors ignored, as `note_remembrance` does); insert the name into `PROOF_DIRTY`.
- `home_write`: after a write that read back (`ok`), when `!reset_cleared(id)`: `proof_note(id, on)`. (The
  early return for "already that state" notes nothing.) `pickup_kept`'s `Own` case notes its write itself
  (above).
- `write_home_queue(when, _)` becomes `fn retire_old_queue(when: &str)` (no return value; same rename and log
  lines). `HOME_WRITTEN_IN_LOAD` and the "Your world caught up" notice are removed.
- `gate_group_rebuild` (hook `0x1405D0610`, existing 18-byte guard, hook kind unchanged): after the original,
  when `caller == RET_GROUP_REBUILD_OWN && world_type() == 0`, inside the existing `catch_unwind`:
  `if crate::solo_rules::live_world_changes() { retire_old_queue("in the load, before the map's scripts") }`,
  then `proof_check("in the load")`.
- `own_world_tick`: after its existing `if !home || HOME_LOAD.swap(..) == load { return }` (so once per load
  at home): `retire_old_queue("after the load")`; `proof_check("after the load, its scripts may have run")`;
  then, when `PROOF_DIRTY` holds `own_name()`: remove it and append the marker line for that name.
- `proof_check(when)`: `name = own_name()`; unknown name (`"Your partner"`) or a name already in
  `PROOF_CHECKED` -> return (the tick call is the fallback for a hook that fired before the name was readable);
  else insert it. Read the file (missing: return). For each `ProofRun` of `proof_expect(&text, &this_run,
  &name)`:
  - `went_home`: `flag_sync: first load of a new run ({when}) — run {R} went home before it ended; its co-op
    writes say nothing about a save made in another's world`;
  - else, with `k` = how many flags read `flag_value(id) == Some(state)`, `m` = `flags.len()`: `flag_sync:
    first load of a new run ({when}) — {k} of {m} flags written from co-op in run {R} still read as written`
    + ` (missing {ids:?})` (first 32) when `k < m`.
  Then, when there was at least one `ProofRun`, write `proof_keep(&text, &this_run, &name)` back (errors
  ignored). Lines are appended with one `writeln!` each (from the game thread, or from the setter hook's thread
  through `home_write`); the rewrite happens only here, in a load or on the first frame at home, when no co-op
  write is being made. No lock is needed; the worst case of a race is one lost proof line.
- Install log text: `flag group rebuild hooked at {site:#x} (the old queue is set aside and the co-op writes are
  checked in the load)`; the "moved" warning: `...moved; both happen after the load only`.

#### Comments to correct in this file

Module header lines 16–20 ("Logged only: EMEVD flags ...", "Never synced: loot pickups, flags the game itself
synced, clears": event-script flags are shared as story or map flags; clears are shared as story offs, grace
offs and inside steps; the game's own sync is not host-only); the comment before the item-flag tail (lines
696–698, "own world's queue"); `keep_for_own_world`'s doc ("They are queued now"); `tick()`'s doc ("and the
own-world queue"); `own_world_tick`'s doc ("and show the notice"); `LocalChanges::net_synced`'s doc ("so this
module does not" is true only with `net_flags_home` off).

### `flag_sync/npc_steps.rs`

- `pub(super) fn drop_settling() -> Vec<(u32, std::time::Duration)>`: through `with_buf`, takes every entry of
  `Buf.settling` (`std::mem::take`), returns id and `elapsed()`; empty when the lock fails. (Its own 120 s
  `retain` in `npc_steps::tick` stays.)
- `apply`, directly after the decode-and-`sane` `let .. else` (before the `!live()` test): when
  `switch_on(Live::MapFlagsOnly)` and any of `step.ids()` is a `crate::solo_feel::personal_flag(id)` or in
  `with_tables(|t| t.per_player.contains(&id)).unwrap_or(false)`: log (through `STEP_LOGS`' cap like its
  neighbours) `flag_sync: step {desc} from {who} refused — a flag of it is each player's own` (`{desc}` =
  `step.describe()`), return. A new build never sends such a step (its story and map arms exclude these
  flags); this is for an older peer.

### `items_both.rs`

- `static UNCONFIRMED: Mutex<Option<(String, HashSet<u32>)>>` (character name, flags; replaced when the name
  changes; memory only).
- New pure function:

```rust
fn taken_verdict(world_type: u8, here: Option<bool>, home: Option<bool>, unconfirmed: bool, ledger: bool) -> bool
//  world_type == 0: here == Some(true) || (here.is_none() && ledger)
//  else:            match home { Some(true) => true, Some(false) => unconfirmed, None => ledger }
```

- New helpers: `fn in_ledger(flag: u32) -> bool` = `with_ledger(|l| l.flags.contains(&flag)).unwrap_or(false)`;
  `fn unconfirmed(flag: u32) -> bool` (true when `UNCONFIRMED` holds `own_name()` and the flag);
  `fn remember_unconfirmed(flag: u32)` (replaces the pair when the name differs, then inserts);
  `fn pickup_flags_on() -> bool` = `crate::solo_rules::live(crate::solo_rules::Live::PickupFlags)`.
- `already_taken(flag)`: with `pickup_flags_on()`, `taken_verdict(crate::flag_sync::this_world_type(),
  crate::flag_sync::read_flag(flag), crate::flag_sync::home_value(flag), unconfirmed(flag), in_ledger(flag))`,
  each argument evaluated on its own (no ledger lock across the two game reads); with the switch off, today's
  expression (`in_ledger(flag) || (world type 0 && read_flag(flag) == Some(true))`).
- `award_is_double(lot)`: `double` = `already_taken(flag)` with the switch on, `in_ledger(flag)` (today's
  expression) with it off. Its Client / world-type test and log line are unchanged. It runs only for a guest in
  another's world, so `taken_verdict` takes its second branch: the own save decides.
- `gate_pickup` (hook `0x14055CD10`, existing 17-byte guard, hook kind unchanged):
  - the refusal test before the original is unchanged in shape (`unique.iter().all(|f| already_taken(*f))`),
    and so is its "You already have this item" message (`flag_sync::show_notice`, the game's own message
    line);
  - when the pickup goes ahead, `pickup_flags_on()`, and a flag of `unique` is `in_ledger` while
    `already_taken` is false: log, first 50, `items_both: flag {f} is in this name's ledger but this
    character's own save reads off — taken normally`;
  - after the original, per flag: `note_taken(f)`; `if !crate::flag_sync::pickup_kept(f) {
    remember_unconfirmed(f) }` (replaces `keep_for_home`). The `KIND_TREASURE` report and the "picked up a
    treasure" line after it are unchanged.
- `give_copy`: after `give_lot` and `note_taken`: the same `pickup_kept` / `remember_unconfirmed` pair replaces
  `keep_for_home`.
- `seed()`: the second log line becomes `items_both: own world loaded — {k} flag(s) of this name's ledger read
  off in this character's own save (picked up normally if found again): {off:?}` (first 32). Nothing is written.
- Header comment line 11 and the ledger paragraph: the ledger is a fallback for an unreadable own save; flags go
  to the own save at once, there is no queue.

### Other comments and docs

- `quest_watch.rs` line 1 ("log only" is no longer true: it drives solo_feel's personal groups, grace_map's
  rebuild counter and the settle window).
- `solo_feel.rs` near line 496: the traversed flag reaches the host by the game's packet 0x1A at once; flag_sync
  follows 20 s later.
- `docs/PORT-2.7.2.0.md`: item 23 corrected (0x1A class 0 goes out from any game; no pending file; event-script
  flags are shared), and a new item for this spec. `docs/WORLD-CHANGES-PLAN.md` (no queue file, no "caught up"
  notice), `docs/SEAMLESS-PLAN.md` ("60xxx pickups": set in the own save at pickup), `docs/NEXT-SESSION.md`
  (the one-run proof below).

### Frame order

`session_actions::module_ticks` (game thread, every frame): `solo_rules::tick` first — every 30th frame its
`world_resets` may run a guest's followed reset: `world_reset_now`, `before_world_reset`, the game call,
`after_world_reset(true)` with the quiet clears and the ask — then `flag_sync::tick`, whose body becomes:

```
npc_steps::tick(); handins::tick();
events = progress::take_received(); lobby = lobby();
session edge (session_over on the second tick out of a session)
for e in events { apply(&e, lobby) }       // held_arrival, the four new kinds
held_tick(lobby); reset_tick(lobby);
own_world_tick(lobby); era_tick(); track_load(); world_flags_tick();
```

Across threads: the setter hook (any thread) only fills `TEMP` and reads atomics; everything that decides or
writes runs in the lines above. A message reported in frame N leaves with the driver's next pass and is
re-sent on its next 4 maintain ticks (`PROGRESS_RESENDS`), so an ask or an answer survives one lost packet
before the 5 s timers matter. An answer that arrives after `session_over()` is dropped by `apply`'s own
"not in a session" return.

The host's own rest: `gate_rest_wait` (the rest-wait hook, game thread) -> `world_reset(.., false)`: the sample
before, the game call, the sample after and the watch; no flag is written.

### Failure paths

- Setter, getter, home setter or home getter moved: as today (`ARMED` false or `home_functions()` None, one
  warning). `flag_value` None makes every new verdict `Unread` / `Nothing`; `home_value` None makes
  `taken_verdict` fall back to the ledger, which is today's behaviour.
- A peer on an older build: kinds 44–47 log `unknown progress kind` there and are ignored. This game's asks run
  out of tries and end with their "no answer" line; nothing is written.
- A lost or late answer: the held flag is left as it is; a followed reset's flags stay at their provisional
  state (cleared, or kept when the host set them in the last 3 s).
- `pickup_kept` not confirmed: the flag is refused again in this run while in another's world; nothing is
  written at home; the log line names it.
- A call site of the setter moved (`check_return_sites`): one warning; the item-flag tail runs today's code
  and / or the re-send line is off. Nothing else depends on those rvas being right (a wrong `other_on_at` only
  means "cleared, then set back by the host's answer").
- The flag manager's group size is not 1000, or a group's node is not found: `pickup_plan` gets `None` and
  takes the `WorldAndHome` path (a quiet write here plus the game's own home setter), which is right for every
  node type.
- `TEMP` full: one line; flags first seen after that are not cleared at a followed reset (today's behaviour).
- More than 56 seen temp flags on at a followed reset: the newest 56 are handled, the rest are left as today
  and counted in one line.
- The world reset did not run (its guard failed, or `instant_join` is not ready): neither `before_world_reset`
  nor `after_world_reset` is called; a stale `RESET_BEFORE` cannot be used later because `after_world_reset`
  takes it and `session_over()` drops it.
- The proof file cannot be read or written: no proof line, nothing else changes.
- A lock cannot be taken: that step is skipped for the frame.
- Any panic inside the new code: caught by the existing `catch_unwind` of `tick()` / the hook bodies
  (`after_world_reset` is called inside `gate_rest_wait`'s and `solo_rules::tick`'s `catch_unwind`s, and from
  `instant_join::tick`'s; `pickup_kept` inside `gate_pickup`'s).

## Live switches

All default **on**; with one off, that part runs today's code. Appended in this order.

| name | description text |
|---|---|
| `held_flags` | `a flag another game shares while this game changed it in the last 90 s is no longer dropped: when both games read the same, a guest's own world gets it; when they differ only because of the game's own sync, the sender is asked for its state 3 s later; a flag this game's own scripts set differently is left alone (flag_sync.rs, docs/plans/2026-12-04/02-world-state-drift.md)` |
| `net_flags_home` | `a map flag this game's own script sets is shared and written into a guest's own world after 20 s also when the game's own sync carried that flag earlier in the run (flag_sync.rs)` |
| `pickup_flags` | `a guest's map pickup and item copy set their item flag in its own save at once; 'already have it' follows the character's own save, the name-keyed ledger only when the save cannot be read; item flags written by the game's own sync are not counted as taken (flag_sync.rs, items_both.rs)` |
| `map_flags_only` | `an event-script flag under 8 digits that is not a shared story flag (key items, shop stock) is never sent as a map flag, and one that arrives is refused (flag_sync.rs)` |
| `reset_temp_flags` | `a guest that follows the host's world reset turns its stale temporary map flags (thousands digit 2 or 5) off without sending anything, then takes the host's values for them (flag_sync.rs)` |

No switch: the session-over lines and clean-up, the seen-temp-flag record, the reset sample and watch lines,
the re-send line, the call-site guard, the proof file, answering another game's ask. They log, read, or drop
what could not be acted on anyway; none of them writes a flag.

Each entry is a `("name", "description text")` tuple appended to `LIVE_NAMES` in the order above, with
`Live::HeldFlags .. Live::ResetTempFlags` appended to the enum in the same order.

## Log lines

Exact patterns (`{..}` = value). Everything is `log::info!` except the two `moved` lines of the call-site guard
(`log::warn!`). Nothing here is shown to players: no new on-screen message is needed, and none uses
`crate::notify`. The one player-facing text on these paths, "You already have this item", is unchanged and goes
through `flag_sync::show_notice` -> `coop_messages::show` (the game's own message line). No line prints a peer
id: `{who}` is always a character name.

```
flag_sync: {kind} flag {id} from {who} already {on|off} here — own world {written|unchanged|not kept|NOT taken}
flag_sync: {kind} flag {id} from {who} already {on|off} here
flag_sync: {kind} flag {id} from {who} left {on|off} here — this game's own scripts set it {n} s ago
flag_sync: held {kind} flag {id} from {who} (here {on|off}, last changed by the game's own sync) — asking {who} in 3 s
flag_sync: held flag {id}: {who} still has it {on|off} — applied now
flag_sync: held flag {id}: {who} no longer has it {on|off} — nothing to do
flag_sync: held flag {id}: already {on|off} here now — own world {..}
flag_sync: held flag {id}: this game's own scripts set it since — left {on|off}
flag_sync: held flag {id}: no answer from {who} after 3 asks — left {on|off} here
flag_sync: held flag {id}: both games asked — the host's state stands
flag_sync: {kind} flag {id} from {who} not readable here — nothing done
flag_sync: session over — held flags: {a} agreed, {l} left to this game's scripts, {w} asked ({p} applied, {m} moved on, {g} no answer, {s} settled without an answer, {d} dropped at the end)
flag_sync: session over — {n} map flag(s) still settling are not carried: [{id} ({age} s, {on|off|?} now), ..]
flag_sync: flag {id} on stays this player's own (not a map flag, not a shared story flag)
flag_sync: {kind} flag {id} from {who} refused — {not a map flag|an item flag group that is each player's own|a per-player shop flag}
flag_sync: step {desc} from {who} refused — a flag of it is each player's own
flag_sync: world reset — {c} of {w} seen temp map flags that read on before it read off right after it [..]
flag_sync: temp flag {id} {on|off} without the setter +{ms} ms after the reset
flag_sync: temp flag {id} {on|off} +{ms} ms after the reset by rva {rva}
flag_sync: reset watch over — {c} temp flag change(s) in 60 frames
flag_sync: following a world reset — {n} more temp map flag(s) are on here and left as they are (over the limit of 56)
flag_sync: following a world reset — cleared [..], kept (set again by the host in the last 3 s) [..]; asking the host about {n}
flag_sync: more than 4096 temp map flags seen — new ones are not followed at a world reset
flag_sync: {who} asked about {n} temp map flag(s) after a world reset — {k} on here
flag_sync: after the world reset {who} has [..] on — set back [..], cleared [..], left as this game set them since [..]
flag_sync: after the world reset {who} has [..] on — nothing to change
flag_sync: no answer about [..] after a world reset — asked again
flag_sync: no answer about [..] after a world reset — left as they are
flag: {id} {on|off} again [networked, no change] event {e} — the game re-sends it
flag_sync: pickup flag {id} set in this character's own save (group {g} kind {k}; own save reads {on|off|?})
flag_sync: pickup flag {id} set in this world's copy and written home (group {g} kind {k}; own save reads {on|off|?})
        (each of the two lines above may end with: — NOT confirmed; refused again in this run only)
flag_sync: pickup flag {id} set in this world's copy only — its id is one the game's own flag list carries to the other game, so it is not written home; refused again in this run only
flag_sync: item flag {id} on from the game's own sync — not this character's pickup, not noted
flag_sync: {n} of {m} item flags have ids the game's own flag list carries (e.g. [..])
flag_sync: first load of a new run ({when}) — {k} of {m} flags written from co-op in run {R} still read as written[ (missing [..])]
flag_sync: first load of a new run ({when}) — run {R} went home before it ended; its co-op writes say nothing about a save made in another's world
flag_sync: the setter's 7 call sites read as expected (network receive x4, item award, networked event set x2)
flag_sync: the setter's network-receive / item-award call sites moved; item flags are noted as before
flag_sync: the event scripts' networked flag set calls moved; re-sends are not logged
items_both: flag {f} is in this name's ledger but this character's own save reads off — taken normally
items_both: own world loaded — {k} flag(s) of this name's ledger read off in this character's own save (picked up normally if found again): [..]
```

Unchanged lines the proof reads: `flag: {id} on [NetSynced] ...`, `flag_sync: own world: flag {id} {on|off}
{written|NOT taken}`, `flag_sync: applied {kind} flag {id} from {who}`, `items_both: picked up a treasure (flags
[..], world type {t})...`, `solo_rules: world reset — {why}`.

## Tests

`flag_sync.rs`, new `#[cfg(test)] mod drift_tests`:

- `a_held_flag_that_agrees_goes_home_and_only_a_sync_difference_is_asked` — `held_verdict`: `(Some(true), true,
  _)` Agrees; `(Some(false), true, false)` Ask; `(None, ..)` Unread.
- `a_flag_this_games_scripts_set_differently_is_never_applied_late` — `held_verdict(Some(false), true, true)` is
  LeftOwn; `ask_verdict(true, true, Some(false), true)` is LeftOwn (the door case of PORT item 70).
- `an_answer_is_applied_only_when_the_sender_still_has_it` — `ask_verdict`: Apply, MovedOn, Agree, Unread.
- `crossed_asks_end_with_the_hosts_state` — `crossed_ask(true, true)` drops; the three other inputs do not.
- `the_flag_answer_reads_back` — `encode_is` / `decode_is`, a name containing `|`, bad input is None.
- `a_settled_map_flag_is_sent_and_kept_whatever_the_games_sync_did` — `settled_actions`: `(true, true, true)` =
  `(true, true)`; `(true, true, false)` = `(true, false)`; `(false, ..)` = `(false, false)`.
- `an_event_flag_under_eight_digits_is_never_a_map_flag` — `emevd_share`: 710000 and 1706 are No with the
  switch, World without; 10012805 is World; a story-ok flag is Story. `refuses_misfiled`: `(KIND_WORLD, 710000,
  ..)`, `(KIND_STORY, 710000, true, false)`, `(KIND_STORY_OFF, x, false, true)` refuse; `(KIND_WORLD,
  1042362217, false, false)`, `(KIND_BOSS, 710000, true, true)` do not.
- `a_flag_younger_than_the_settle_time_is_not_carried` — `still_settling`: 3 s, 19.9 s true; 20 s false.
- `only_temp_map_flags_follow_a_reset` — `reset_cleared`: 10012805, 18005012, 1042362217, 1042375005 yes;
  10010801, 1042373700, 1042367060, 60220, 2500 no.
- `the_games_list_filter_reads_as_the_games` — `volatile_synced`: 10012805, 1042362217, 1042373700, 12000,
  402000 yes; 1042367060, 10007452, 60220, 99000, 520040, 9000 no.
- `a_temp_flag_the_host_set_again_is_kept_and_every_one_takes_the_hosts_answer` — `reset_keeps`: `Some(1 s)`
  yes, `Some(4 s)` and `None` no. `after_answer`: `(true, Some(false), false)` On; `(false, Some(true), false)`
  Off; equal values Nothing; `touched` Nothing; `None` Nothing.
- `the_temp_flag_lists_read_back_and_fit_one_message` — 14 ten-digit ids and a 48-byte name encode to at most
  256 bytes both ways and decode to the same lists; an empty list decodes; a 15th id is refused.
- `a_guests_pickup_flag_goes_to_its_own_save` — `pickup_plan`: `(1, 60220, Some(1), false)` Own; `(1, 71100,
  Some(2), true)` Own; `(1, 1042367060, Some(2), false)` and `(1, 1042367060, None, false)` WorldAndHome;
  world type 0 and id 0 Nothing.
- `a_reset_sample_counts_only_flags_that_were_on_before` — `reset_call_cleared`: on -> off is counted and
  listed; off -> off, on -> on, `None` before or after are not; `was_on` counts every `Some(true)` before.
- `the_proof_keeps_the_last_state_per_flag_and_marks_a_run_that_went_home` — `proof_expect` / `proof_keep`: on
  then off of one id gives off; another character's and this run's lines are left in the file; a run whose last
  line is the marker has `went_home` and no flags; flags written after a marker are checked alone with
  `went_home` false; a name containing `|` reads back; a line that does not parse is dropped by `proof_keep`
  and ignored by `proof_expect`; `proof_keep` returns at most `PROOF_MAX_LINES` lines, the newest.

`items_both.rs`, new `#[cfg(test)] mod tests`:

- `taken_follows_the_own_save_and_the_ledger_only_when_unreadable` — at home: flag on true; flag off with a
  ledger entry false; unreadable follows the ledger. As a guest: home on true; home off with a ledger entry
  false; home off and unconfirmed true; home unreadable follows the ledger.

`solo_rules.rs`: the existing `only_the_switches_that_say_they_start_off_are_off` must still pass unchanged.
New, in `live_default_tests`: `the_drift_switches_sit_at_their_own_names` — `LIVE_NAMES[Live::HeldFlags as
usize].0 == "held_flags"`, and the same for `NetFlagsHome` / `"net_flags_home"`, `PickupFlags` /
`"pickup_flags"`, `MapFlagsOnly` / `"map_flags_only"`, `ResetTempFlags` / `"reset_temp_flags"`; each of the
five reads on in `LIVE_ON`.

## One-run proof

One session, host and guest on this build, plus one restart of the guest's game. Steps:

1. Guest joins. Both play two minutes near each other; the host opens a door or uses a lever.
2. The guest picks up one map item in the host's world (any treasure on the ground).
3. The host rests at a grace; wait 10 s; the host rests once more (the second rest is the one that is sure to
   have temp flags on before it: the host's scripts set them again 0.2 s after the first).
4. At least one minute after step 2, the guest quits **while still in the host's world** (system menu Quit Game,
   else Alt+F4), starts the game again and loads the same character.

What settles each point:

| Point | Proved by | Disproved by |
|---|---|---|
| Agreeing flags go home (a) | Guest: `map block flag N from <host> already on here — own world written` for an N whose first guest line is `flag: N on [NetSynced]`, with `own world: flag N on written` on the line before it | `own world: flag N on NOT taken`, or no `already on here` line in a session that has NetSynced flags of 8+ digits with thousands digit 0 |
| Net-synced flags are shared again (b) | Host: `flag: N on [NetSynced]`, later `flag: N on [Emevd]` for the same N, and 20 s after that the guest's `already on here` or `applied map block flag N` | neither guest line follows |
| Held ask | If any flag differed: `held ... asking`, then exactly one `held flag N: ...` outcome line within 18 s. Always, on both games when the session ends: the `session over — held flags:` counts line, with `asked` = the sum of the five counts in its brackets | a `held ... asking` line with no outcome line, or counts that do not add up |
| Pickup flag in the own save (c) | Guest: `picked up a treasure (flags [F..], world type 1)` then, per flag, `pickup flag F set in this character's own save (... own save reads on)` or `... set in this world's copy and written home (... own save reads on)` | `reads off`, `reads ?` or `NOT confirmed` |
| Item flags the game's list carries | Either log at start-up: `{n} of {m} item flags have ids the game's own flag list carries`. n = 0 closes the question | n > 0: those ids are named; their pickups are kept out of the own-world write by design |
| A save made in another's world keeps own-save writes | Guest, second process: `first load of a new run (in the load) — K of K flags written from co-op in run R still read as written` | `K of M` with `missing [..]`. The line `run R went home before it ended` instead means step 4 was done wrong, not a result. `(after the load, its scripts may have run)` in place of `(in the load)` means the hook ran before the name was readable: the count still holds unless `missing` lists flags a home script clears |
| Personal flags stay home (d) | Host: `flag 71xxxx on stays this player's own`; guest has no `applied map block flag 7xxxxx` | such an applied line on a new build (an old peer shows `refused — not a map flag`) |
| Where the owner's reset clears temp flags (f) | Host after `world reset — the host rested`: `world reset — C of W seen temp map flags that read on before it read off right after it` with C > 0 (the call itself clears), or C = 0 followed by `temp flag N off without the setter +X ms` lines (cleared in the frames after); then `on +Y ms by rva R` lines for the host's scripts | C = 0 and no `off without the setter` line although W > 0: the host's reset does not clear them in the call or the next 60 frames (item 11 is then wrong about resets). No `world reset — C of W` line at all means no temp flag was on: rest again after a fight |
| A followed reset does not clear the guest's copy by itself (item 12) | Guest after `world reset — following the host's world reset`: `world reset — 0 of W ...` with W > 0 | C > 0 on the guest: the game clears there too, and `cleared [..]` is then empty by itself |
| The call-site guard | Both games at start-up: `the setter's 7 call sites read as expected` | either `moved` line |
| The guest's stale temp flags are cleared and confirmed (f) | Guest after `world reset — following the host's world reset`: `following a world reset — cleared [..], kept [..]`, then `after the world reset <host> has [..] on — ...`; host: `<guest> asked about n temp map flag(s)`; host has no `flag: N on [NetSynced]` for a cleared N in the next 5 s | guest: `flag: N on again [networked, no change] event E` for an N that was on the guest (the event id names the script), or host: `flag: N on [NetSynced]` right after the guest's follow |
| Nothing young is carried at the end (e) | Either game: `session over — n map flag(s) still settling are not carried: [..]` when there were any | an `own world: flag N on written` or `applied map block flag N` for a listed N after that line |
| Old ledger entries do not block or write | Guest at home: `own world loaded — k flag(s) of this name's ledger read off ...`; picking one up logs `... taken normally` and the game's own flag line | "You already have this item" at home for an item on the ground |

## Not doing / still unknown

Not doing:

- **No write of any flag younger than 20 s when a session ends**, and no last drain in the side-channel driver.
  A change made in the last 20 s before a leave is not carried to the other world or the own save; the log
  names it. Reason: decision 4.
- **No block on packet 0x1A.** It is the only immediate path of `guest_boss_fog_first`, and refusing a re-send
  would leave host off / guest on. The stale copy is cleared instead.
- **No file is ever written into a save**: no import of old ledger flags, no owed file, no journey stamp.
  The two pickups lost in build 16 (60220, 60310) can be picked up once more by that character.
- **No late apply over this game's own scripts**, by any path.
- **No repair of 710000 / 710920 / 710820** that build 16 turned on in the last session's guest character:
  their meaning is unknown, so the mod cannot know the right value.
- **A treasure taken as a guest shows again after a load in the same host world** when its flag lives in a
  per-world buffer (those are rebuilt empty at every load); it is refused with "You already have this item"
  from the own save. Hiding it would need a write before the map's items spawn in a join-world load; not
  researched.
- Transient flags are still learned for good; no un-learn.
- **No save request after a guest's pickup.** `solo_feel::pending_save` stays as it is (no save in another's
  world); the own-save write reaches the disk with the game's next own save. The proof row "A save made in
  another's world" says whether that is enough.
- **No test of the pickup's result.** As today, the flag is noted and set after the game's pickup call
  whatever it returned (today: the ledger; now: the own save). What the call returns when the item cannot be
  held was not read.
- **No ask to one game only.** The side channel broadcasts; with three or more players every game answers an
  ask and the asker keeps the answer of the game it asked.

Still unknown (each has its log line above, or is out of reach):

- Which game code clears the temp map flag groups on the world's owner at a reset and at a load, and whether it
  is every flag with thousands digit 2 or 5. Only four flags are proved live. The watch lines answer the timing;
  the confirm step with the host covers a wrong guess about which ids are cleared.
- Whether thousands digit 3 is also cleared. No digit-3 flag was re-logged after a reset; `reset_cleared` leaves
  them alone.
- Which guest script re-sent 10012805 after the followed reset. The `[networked, no change] event E` line names
  it if it happens again.
- Temp flags that reached the guest in the join snapshot or a block snapshot (packets 0x10 / 0x43) never pass
  the setter, so they are not in the seen list and are not cleared at the first followed reset. If one is
  re-sent, the re-send line shows it, and that setter call puts it in the seen list for the next reset.
  **Open decision for the owner / the next spec:** this can be closed on the guest alone by reading the temp
  groups' bits straight from the flag manager's group tree at a followed reset (memory reads only, the walk
  `quest_watch::node` already does for one group) and asking the host about those ids too, without clearing
  them first. It was left out here because it widens the set of flags touched on the strength of four flags
  proved live; the re-send line of this build says in one run whether it is needed.
- Whether the game's save made in another's world writes the own flag array. Static reading says yes (the save
  writes the own array only, together with the inventory); the `first load of a new run` line settles it.
- Whether the group-rebuild hook runs, with the character name readable, at the first load of a process. If
  not, the check runs on the first frame at home and its line says `after the load, its scripts may have run`.
- Whether an item-lot award on a guest shows a `[Loot] ... world 1` flag line (static: it must; no log has one).
- What the table at `[0x143D87D18]` does on a flag's first "on" (called by the setter for every caller, so the
  quiet call changes nothing there).

## Implementation notes

Added 2026-12-04, when the spec was implemented (built, NOT run in game; PORT item 92).

- Call sites: all seven return sites (`0x5D3876`, `0xC9CC0A`, `0xC9CD1D`, `0x5CEBEF`, `0x564488`, `0x56D262`,
  `0x56D3FC`) were confirmed with `scripts/port/peek.cjs` against the 2.7.2.0 executable as direct calls to the
  setter `0x1405D3410`. No guard array was added: `check_return_sites` computes the call target at run time, as
  the spec says. `check-source.cjs` reports no failure.
- Numbers taken: Live arrays 94 -> 99 (the hooks and session specs had taken four), `LIVE_FILE_STAMP`
  `[defaults 2026-12-04f]`, `Progress` kinds 44-47 as planned (40 is the highest in the tree), PORT item 92.
- The session spec's test `the_session_switches_are_last_and_on` asserted that its three switches are the last of
  the lists. New switches must go at the end, so the test became `the_session_switches_sit_together_and_on` (the
  three under their own names, next to each other, on); nothing else of it changed.
- `HeldFlag` has no `kind` field: no outcome line prints the kind, and a field that is never read fails the
  `-D warnings` build.
- Held counts: a new arrival that takes over an existing entry for its id is not counted as "asked" a second
  time (one entry, one outcome), so `asked` stays the sum of the five outcome counts. The outcome lines have a
  cap of 1000 per run (the spec gave them none).
- `temp_note` takes `home` as a fifth argument (the hook has read it already); the re-send line is its own
  function `resend_line`. `after_world_reset`'s followed part is `follow_reset`. A type alias `FlagSample` names
  the `(id, value)` lists (clippy's type-complexity limit).
- `reset_tick` takes the running watch out of its slot for the frame and puts it back only if the slot is still
  empty (the same effect as "copy out, store back unless a newer watch replaced it").
- `temp_answered`'s `left as this game set them since [..]` lists the touched ids whose value here differs from
  the host's; a touched id that agrees is not listed. A message none of whose ids is pending logs nothing (the
  other guest's answer, or a repeat).
- `apply` reads the personal / per-player tables only for the three kinds `refuses_misfiled` can refuse.
- The session-over line prints each age with one decimal (`12.3 s`).
- A proof line with id 0 and state `0` / `1`, or with an empty run, does not parse.
- PORT item 23 was corrected by a dated sub-item under it (the original text is kept, with a pointer), not by
  rewriting it.

Review fixes (2026-12-04, after three reviews of the build; built and unit-tested, NOT run in game):

- **The "this world's copy only" pickup line could say the opposite of what happened.** On the item-copy path the
  game's award sets the lot flag from its own site and the setter hook's tail writes it home whatever its id, so for
  an id the game's flag list carries `pickup_kept` logged "not written home; refused again in this run only" while
  the own save read on. The line is now chosen by `kept_from_home(carried, own)`: only when the own save does not
  read the flag on; otherwise the "this world's copy and written home (... own save reads on)" line. No behaviour
  change.
- **An award the game made on a guest was not remembered when its home write was not taken.** The setter hook's
  tail (`caller == RET_ITEM_PICKUP` in another's world) now calls `items_both::remember_unconfirmed` (made
  `pub(crate)`) when `home_write` returned false and the own save does not read the flag on, as
  `pickup_kept`'s callers do. A copy of the same lot that arrives later in the run is skipped.
- **With the older switch `world_changes` off, "already have it" ignored the only memory there was.**
  `home_write` returns at once then, the own save never gets a per-world flag, and `Some(false) => unconfirmed`
  let a second award or (after a restart) a second pickup through; before this spec the ledger refused both. New
  `flag_sync::home_writes_off(id)` (`home_writable(id)` and the switch off) and
  `items_both::not_in_own_save_yet(unconfirmed, ledger, home_writes_off)`: for such a flag a guest's ledger entry
  counts as "taken, not in the own save". `taken_verdict` is unchanged. The grace groups 60,000-89,999 are the
  own save already and keep following it. The default configuration is not affected. The pickup lines' ending
  reads "refused again as a guest by this name's ledger (own-world writes are switched off)" in that configuration.
- New tests: `a_carried_pickup_flag_is_called_copy_only_just_when_the_own_save_does_not_have_it` (flag_sync),
  `the_ledger_still_decides_for_a_guest_whose_home_writes_are_switched_off` (items_both).

Second look (2026-12-05, built, NOT run in game):

- **`temp_write` is not a pickup.** The setter hook's item-flag tail now stands back while `temp_write` sets a
  temp flag to the host's value (`TEMP_WRITING`, read with `PICKUP_WRITING` in `own_quiet_write`). Without it an
  item-lot flag with a temp id (thousands digit 2 or 5, 8 digits or more) that the host answered "on" would have
  been noted in this character's ledger and written home. No such item flag is known; the start-up line `N of M
  item flags have ids the game's own flag list carries` says whether one can exist (N = 0: none). The temp
  record still counts the write as an "on" from the other game.
- **Failure paths, corrected text.** "A peer on an older build ... nothing is written" holds for the held flags.
  A followed reset's quiet clears are made before the ask, so with a host that never answers (a build without
  kinds 46 / 47) they stay, as the next line of that list says ("cleared, or kept"). Only the guest's copy of the
  host's world is concerned, no save. Left as decided; open for the owner: clear only when the host's build is
  known to answer, or set the cleared flags back when no answer came.
- **Open, not changed: temp ids in the own-save writes.** `held_home`, the settled-flag step and the held
  "applied now" write a temp id (digit 2 or 5) home like any other map flag, by the `keep_for_own_world` rule
  this spec chose (10012502 and 10012805 are two of its four examples). The normal apply arm did the same before
  this spec. Whether such a flag stays on in the own world is the first unknown above: an in-place return runs
  the owner's reset at home before the own world's scripts start (`instant_leave` -> `instant_join::rest`), a
  return through a load loads; no log line reads those flags afterwards (the proof file leaves temp ids out, and
  the seen list is empty by then). Needed before changing anything: one run that reads, at home after each kind
  of return, a temp id that got `own world: flag N on written` in the session.

Temp-flag read back (2026-12-05, a log-only probe for the point above; built and unit-tested, NOT run in game):

- `home_write` remembers the temp ids (thousands digit 2 or 5) it turned on in the own save (`HOME_TEMP`, at most
  64 ids, kept past the session's end) and `home_temp_read` reads them at home with `home_value`: once right after
  the world reset of a return in place (`after_world_reset`, out of a session in the own world), and once on the
  first frame in game after the first load at home (`own_world_tick`, only if `join_speed::loads()` grew since the
  last frame in another's world); the list is dropped after the load's read.
- Lines: `flag_sync: temp flags written home last session, read at home after <an in-place return|a load>: on [..]
  off [..]`, with ` unread [..]` if a read failed and ` (+N more not kept)` past 64. If a session begins at home
  first: `..., never read at home (a new session began): [..]`, or `..., not read at home after a load (a new
  session began): [..]` when only the in-place read was made.
- Log only: no flag write, no hook, no switch, no message; the one game call is the flag read. A rest at home is
  not an occasion (outside a session nothing in the mod sees a rest's reset). The decision is the pure function
  `home_temp_step` (test `temp_flags_written_home_are_read_after_each_kind_of_return_and_dropped_after_the_load`).
