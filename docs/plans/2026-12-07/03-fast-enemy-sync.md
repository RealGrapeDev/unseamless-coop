# 03 - Fast Enemy Sync (Design C): Each Game Sends the Positions of the Enemies It Runs Every Frame

Date: 2026-12-07. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence labels as in 01.

**Ships on** (owner ruling 1), **if its research 4 shows the enemy copies stay smooth at 60 records a second** (a
gate: else C is not built). No trial row, no A/B by the players, nothing to toggle. It acts in every session where
every game, this one included, has said in its hello (spec 02) that it can take it; a session with a build 23 game or
an unheard game keeps the game's own 83 ms. Its rollback is the switch file only, through a patch that ships the
default off; nobody edits the file.

Source: the combat judge (design C, rank 3), the static network researcher (the 0x04 sender and its timer), build 22
spec 04 (the chase and its two-frame floor), two critics, and static reads for this plan (`peek.cjs`; ilhook's own
source in the cargo registry).

Owner: "The guest claimed they had to parry earlier than normal ... the ping seemed more noticeable". Ruling 1: "I do
not want to go into the file or edit any switches manually or have my partner do that either. Please just include it
in the patch."

## Goal

- Every game sends the positions of the enemies it runs (message 0x04) every frame instead of every 83 ms, so the
  other games' copies of those enemies are on average about 40 ms fresher (at most about 83 ms).
- The receiving game's chase of an enemy copy gets the same two-frame time base build 22 gave the other player, so 60
  updates a second do not make the copies jerk (the stutter build 21's fast_sync gave players).
- Expected (judge, inferred): a small gain; it does not move when a swing starts on the copy, so parry timing barely
  changes (spec 05 is the parry's fix). Whether it is felt comes from the players' words and the logs against build
  22's (0x04 every 83 ms, live).

## What Is True Today

- The 0x04 sender `0x1404E2CF0` (called from WorldChrMan's update through `0x1404DF940`) starts a pass over the
  character sets when the session manager's timer check `0x140CB1360` says due; the pass sends, for each character
  with its sync flag bit 0x2 set and run by this game (`0x1403F4350`), its handle and a packed position, rotation and a
  "standing on" value (12 or 28 bytes, writer `0x140CA9800`), at most [+0x13E0] characters per message, and continues
  over the next frames until the walk ends (static, the researchers; record writer not re-read by the judge).
  Placement only: no animation, no HP.
- The call is at `0x1404E2DDD` and returns to `0x1404E2DE2`, which tests the result and skips the pass when it is
  false (static, this plan).
- A "due" answer starts a new pass only when the pass flag byte +0x13DC is clear (it then zeroes the cursor +0x13D4
  and sets the flag); a pass already running continues and is **never restarted** by "due"; each call then sends at
  most [+0x13E0] characters before it stops for the frame (static, a critique's read, re-checked by this plan from its
  listing). So with n dirty enemies and a limit L, a given enemy is sent about every ceil(n / L) frames when n > L.
- +0x1CC is reset only by the session manager's own update `0x140CB7EB0`: if it is 0.067 or more it is zeroed, then
  the frame's dt is added. The 0x04 sender never writes it (static, a critique, re-checked by this plan). So forced
  "due" answers cannot move the player sync's fire times.
- `0x140CB1360` is a 19-byte leaf function with no function-table entry: it loads the session manager's +0x1CC (a
  float timer), compares it with the 0.067 constant at `0x142B9F820` (a rip-relative operand) and returns "greater or
  equal" (static, this plan; the judge verified the compare). Its only callers are the 0x04 sender and the player
  sync sender (PadManipulator, `0x1403D99F0`) (static, the researchers).
- Live: the host sent 0x04 every 83 ms (24-25 per 2 s window through the whole Margit fight: the 67 ms timer polled
  once a frame at 60 fps fires on the 5th frame), average 36 bytes a message (about 0.43 KB/s); the guest's own 0x04
  ran at about 12/s outside the fight (enemies its game ran).
- Build 22's `fast_sync` makes only the player sync 0x01 every frame (PlayerIns +0x705), and build 22's
  `smooth_partner` floors the chase time base (manipulator +0x148) at two frames, but only for other **players**
  (`partner_motion.rs` `on_chase`: the owner must be a player ChrSet entry) and only at update mode 0 (build 22 spec
  04, deviation 2) (static).
- ilhook (the version in Cargo.lock) relocates a rip-relative memory operand in the bytes it moves (static, this plan:
  its `x64/move_inst.rs`), so a hook at `0x140CB1360`'s entry is possible in principle.

## Decisions

- **Where**: a forwarding `Retn` hook on `0x140CB1360` that answers "due" (returns 1) without calling the game only when
  `[rsp]` is the 0x04 sender's return site `0x1404E2DE2` and `combat_caps::fast_enemy_ok()` holds this frame (a running
  pass is never restarted, research 2); every other call (the player sync's) goes to the original with its one
  argument. The timer field +0x1CC and the 0.067 constant are **never written** (the player sync reads the same timer).
- **Built only if the copies stay smooth (research 4 is a gate).** C is built only when research 4 shows how this
  game's enemy copies take 60 records a second without jerking: either they go through the player chase at a mode
  where the floor acts (then `smooth_enemy` is built and is the way), or another path whose use of 0x04 records (its
  time base) research shows smooth at 60 a second (then the floor is not built). If neither can be shown, C is not
  built: no hook, `FAST_ENEMY` is never offered, and the rest of build 24 is unaffected.
- **When it acts**: `fast_enemy_ok()` (spec 02): this game's own hello offers `FAST_ENEMY`, and every other roster
  member's fresh hello offers it too. A game offers `FAST_ENEMY` only when it can take 60 records a second smoothly:
  its timer hook is in, and its receiving side is the floor (`smooth_enemy` on and built) or the path research 4
  proved smooth. So a game whose floor was rolled back by a patch, a build 23 game or an unheard game in the roster
  turns it off for the session (README D2), with the reason logged; no game is ever sent 60 records a second that it
  cannot take smoothly.
- **Paused around loads**: no forced "due" while this game is in a load, or while a heard partner's load word says it
  is loading (net_watch's load words), and for 2 s after. Why: a loading game reads no session messages for seconds,
  so its queue would collect five times the records of today's rate; the long-load diagnosis of builds 21-22 sits
  exactly there and must not get new traffic (research 7 checks whether an unread queue grows). The game's own 83 ms
  sends go on as today. The fix batch's boss intros (its spec 02: no warp on the guest) and its "pull the host in"
  start (its spec 03: the host's first-encounter intro with its warp) are cutscenes and loads like any other: the
  pause covers each load and the 2 s after it; nothing else changes there.
- **Who sends**: every game, for the enemies it runs (the host for almost all; a guest for the field enemies its game
  runs): the rule is symmetric.
- **The receiving floor** (`smooth_enemy`, when research 4 makes it the way): `on_chase`'s owner filter also takes a
  character this game does not run that is not a player, at every update mode research 4 finds fight enemies in: mode
  0, and any higher mode unless research shows the chase there does not stutter at 60 a second without the floor
  (else the floor is extended to that mode, or C is not built). At 12 updates a second the floor never acts (the time
  since the last sample is about 83 ms, over two frames), so it needs no other gate.
- **No player-facing change of its own**: no toast, no overlay row. The 5 s line says whether it runs and why not.

## Research Before Code (read-only; PORT item 139)

1. **The hook site.** Confirm the 19 bytes of `0x140CB1360` (a load of +0x1CC, a compare with a rip-relative constant,
   set-on-above-or-equal, return), that no jump lands inside the first 15 bytes (whole-image scan, as build 22 spec 04
   did for `0x1403D6A02`), and that ilhook moves the compare with its rip-relative operand correctly. If either fails:
   a jmp-back hook right after the call (`0x1404E2DE2`) that sets the result byte before the test, if its stolen bytes
   (a register clear, the test, a short conditional jump) relocate correctly; else stop and report (C is not built,
   the hello never offers `FAST_ENEMY`, the rest of build 24 is unaffected).
2. **A pass already running: answered** (static, a critique, re-checked by this plan): a running pass is never
   restarted, so no entry hook on the sender is needed. Recorded in PORT item 139. Left for the live line: the value
   of [+0x13E0] and the characters per pass (research 6).
3. **Who resets +0x1CC: answered** (static, a critique, re-checked by this plan): only the session manager's update
   `0x140CB7EB0`; the 0x04 sender never writes it. Recorded in PORT item 139.
4. **The receiving side (a gate for C).** Do enemy copies move through the same manipulator chase (`0x1403D6940` /
   `0x1403D62B0`, time base +0x148) as remote players? Which manipulator class an enemy copy gets, and the update modes
   fight enemies can sit at (the omission +0xB4 that `partner_full_update` forces to 0 only for players).
   - Same chase: the floor (`smooth_enemy`) is built for mode 0; for each higher mode fight enemies can sit at,
     research shows either that the chase there does not stutter at 60 records a second without the floor (its time
     base is not the time since the last record), or how the floor is extended to it.
   - Another path: research shows how that path uses 0x04 records (its time base, its interpolation) and that 60
     records a second do not stutter it, the same way build 22's spec 04 showed it for the player chase. Then
     `smooth_enemy` is not built and the hello offers `FAST_ENEMY` on that proof.
   - **Stop** (C is not built, `FAST_ENEMY` is never offered, switches 181-182 are not added, the rest of build 24 is
     unaffected) if neither can be shown. This is no live test: P4's snaps only confirm what research showed.
5. **The record's dirty bit.** Whether the sync flag bit 0x2 is set every frame or only on a change; this sets the
   real send rate and the bandwidth (inferred today: 60 passes a second, about 2.2 KB/s per receiver at the live
   sizes).
6. **The sender's object for the 5 s line.** Where the 0x04 sender's object (rbx in `0x1404E2CF0`, with +0x13D4,
   +0x13DC, +0x13E0 and the set count +0x638) lives, so the 5 s line can read the per-call limit [+0x13E0] and count
   the characters per pass without a hook on the sender.
7. **A loading game's queue.** Whether a member's incoming queue for 0x04 keeps growing while its game loads (the read
   `0x140CB7820` is not called) or drops old records; this confirms the load pause (and its 2 s tail) is enough.

## Changes

### `crates/unseamless-core/src/combat.rs`

```rust
/// Whether the enemy sync timer check answers "due" for the 0x04 sender this frame (pure): every game can take it,
/// no load near, the call from the sender's site (a running pass is never restarted by the game itself, research 2).
pub fn enemy_sync_due(every_game_ok: bool, load_near: bool, from_sender: bool) -> bool
/// The expected gap, in frames, between two records of one enemy: ceil(n / limit), at least 1.
pub fn expected_gap_frames(dirty: u32, limit: u32) -> u32
```

### `crates/unseamless-coop/src/enemy_sync.rs` (new)

- `TIMER_OFFSET = 0x140CB1360 - base`, `TIMER_PROLOGUE` = its first 15 bytes (research 1);
  `SENDER_RETURN = 0x1404E2DE2 - base`. No hook on the sender's entry (research 2 answered).
- The `Retn` hook: reads rcx and `[rsp]`; `combat::enemy_sync_due(..)` -> return 1; else the original with rcx.
  `catch_unwind`: a panic calls the original. `RETN_ARITY` row: 1 argument.
- Installed at start (in `solo_rules::install`'s list, after `combat_watch`'s) when `fast_enemy_sync` is on in the
  switch file (a `fast_enemy_sync_off_at_start()` reader, as `sign_watch_off_at_start`); a prologue mismatch: not
  installed, one warn line, and this game's hello does not offer `FAST_ENEMY`. Its tick in
  `features/session_actions.rs` `module_ticks`, after `combat_caps`'s.
- A `net_watch::HookSlot` for the timer hook (after combat 01's), so its time is in the hook-timing lines and in the
  fix batch's spec 11 slow-frame line.
- Counters (game thread): due answers forced per second, passes started; the 5 s line while it acts, with the per-call
  limit [+0x13E0], the characters per pass and the expected gap (research 6); one line whenever it turns on or off.

### `crates/unseamless-coop/src/partner_motion.rs` (build 22's `on_chase`)

- With `smooth_enemy` on: the owner may also be a character that is not a player and that this game does not run
  (01's research 5 read), at load status 4, update mode 0 (and any higher mode research 4 extends the floor to, per
  the decision "The receiving floor"). The same floor (`smooth_partner_more` decides 2 or 3
  frames). Counters per enemy for P4: applies, floors, snaps to target (the CHASE_DONE counter's comparison, kept per
  owner for at most 8 combat-set enemies).

### `crates/unseamless-coop/src/net_watch.rs`

- A `pub(crate)` read of the partner-load state that `partner_loading_now` (private today) keeps, for the load
  pause; no other change (the fix batch's spec 11 owns the stats line and the hook-timing caps in this file).

### `crates/unseamless-coop/src/combat_caps.rs` (spec 02)

- The hello carries `FAST_ENEMY` when `fast_enemy_sync` is on, the timer hook is in, and this game takes 60 records a
  second smoothly (the floor on and built, or the path research 4 proved smooth); `ENEMY_FLOOR` when `smooth_enemy` is
  on and built (for the logs). `fast_enemy_ok()` as spec 02 defines it.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `FastEnemySync` (181) and `SmoothEnemy` (182); `LIVE_NAMES`:
  - `("fast_enemy_sync", "this game sends the positions of the enemies it runs every frame instead of every 83 ms,
    whenever every game in the session says it can take it, paused around loads (enemy_sync.rs)")`
  - `("smooth_enemy", "an enemy copy that gets an update every frame is chased with at least two frames as its time
    base, as the other player is (partner_motion.rs)")`
- `LIVE_ON`: `true`, `true`. Stamp `[defaults 2026-12-07t]`.

### `scripts/port/check-source.cjs`

- `TIMER_PROLOGUE` by name; the `Retn` hook's arity row.

### `docs/PORT-2.7.2.0.md`

- Item 139: the sender, the timer and its callers, the hook and why +0x1CC is never written, the research answers,
  the bandwidth measured.

## Live Switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `fast_enemy_sync` | 181 | on | behaviour | the timer is not hooked (at start); the hello does not offer `FAST_ENEMY`, so no game in the session runs it |
| `smooth_enemy` | 182 | on | behaviour | enemy copies chased as the game does it; when the floor is this build's way (research 4), the hello offers neither `ENEMY_FLOOR` nor `FAST_ENEMY`, so no game sends fast while this game is in the session (spec 02's rule). Not added if research 4 proves another smooth path |

Stamp `[defaults 2026-12-07t]`. Nobody toggles them (ruling 1); a rollback is a patch with the default off. At 12
updates a second the enemy floor never acts.

## Log Lines

- `enemy_sync: the timer check hooked at {site:#x} (enemy positions every frame whenever every game can take them)` /
  `log::warn!` `enemy_sync: the timer check reads differently at {site:#x} - not hooked (no fast enemy sync)`
- `enemy_sync: {on|off} ({every game can|paused: {this game|tag} loading|{spec 02's reason}})` (on a change)
- every 5 s while on: `enemy_sync: passes {n}/s (forced {f}/s), 0x04 sent {m}/s, {kb:.1} KB/s, limit {l} a call, {c}
  characters a pass (an enemy every {g} frames)`
- P4's 5 s enemy line gains: `; chase applies {a}/s, floors {fl}, snaps {s}`

## Failure Paths (what the players see)

- A build 23 or unheard game in the session, or the hook not in: exactly as build 23 (83 ms), logged with the reason.
- A load on either game: the game's own 83 ms for the load and 2 s after; then on again.
- A game that cannot take 60 records a second smoothly (its floor rolled back by a patch): it does not offer
  `FAST_ENEMY`, so C is off for the session, logged with the reason. Jerking copies are designed out by research 4
  (C is built only on its proof); if the players ever report them anyway, research 4 was wrong (see Disproven).
- More bandwidth than expected (many enemies): the 5 s line shows it; a patch if needed.
- A prologue mismatch after a game patch: no hook, one warn line, no fast enemy sync.

## Tests

`unseamless_core::combat::tests`
- `the_sender_is_due_only_when_every_game_can_from_its_own_site_and_no_load_is_near`
- `the_expected_gap_is_whole_frames_of_enemies_over_the_limit` (n <= L: 1 frame; n = L + 1: 2 frames)

`unseamless_core::motion::tests` (build 22's chase model)
- `an_enemy_copy_at_sixty_a_second_is_smooth_with_the_floor` (the model's numbers at 2-6 m/s)
- `the_floor_never_acts_at_twelve_a_second` (t = 0.083 untouched)

`solo_rules::live_default_tests`: `fast_enemy_sync_and_smooth_enemy_sit_after_combat_watch` (181 on, 182 on).

## One-Run Proof

Normal play, no test sheet (nothing toggled; field fights and whatever boss comes next):
- Both logs: `enemy_sync: on (every game can)` within seconds of the session's start and again after each load.
- P4 on the guest: the boss's and the field enemies' `0x04 every {p50} ms` about ceil(n / L) frames (about 17 ms when
  the host's 5 s line shows n <= L), against builds 22-23's 83 ms.
- P4: chase snaps of enemy copies no higher than build 22's partner chase gave; update mode 0 for the fight's enemies
  (else the floor did not act).
- P4's animation start lag about unchanged (the judge's prediction: C moves positions, not swing starts).
- The players' words: whether enemies on the guest moved smoothly, and how dodging felt against build 23.

Disproven (worth keeping) by: no measurable change in the 0x04 gaps (research 2 or 5 wrong), or jerking enemy copies
in the players' words with P4's snaps up: then a patch ships `fast_enemy_sync` off.

## PORT Item

- Item 139 (above).

## Not Doing / Still Unknown

Not doing
- No trial row, no A/B by the players, no toggle (ruling 1).
- No change to the player sync, the timer field or its constant (forced answers cannot move the player sync:
  research 3).
- No forced full update of enemy copies (`partner_full_update` stays players only) until P4 shows their update mode
  above 0 in fights.
- No running ahead of enemy copies (design D).

Still unknown
- How the copy smooths an enemy's position (research 4) and whether swing starts ride 0x46/0x47 (01's research 9).
- Whether the gain is felt at all: the judge expects little for parries (positions only); there is no in-session
  comparison, only builds 22-23's logs and the players' words.
- Whether a loading game's queue grows (research 7).

## Implementation Notes

Built 2026-12-07 in the par24/combat copy, NOT run in game (PORT item 139 holds the research answers). Where the code
disagreed with this spec, the code's facts won; each deviation:

1. **Research 4 found another path, not the player chase; the floor is still the way.** Enemy copies are moved by
   NetAIManipulator (`0x1403D3B10`), which applies the latest 0x04 record (`0x1403D4730`) with velocity = error / (1.1 x
   the time since the last record, +0x104) and the player chase's jump rules (over 2 s, t <= 0, the implied speed over
   the character's own cap +0xA0). That is the same time-since-last-record rule, so it jerks at 60 records a second
   without a floor. So `smooth_enemy` is built, but on a new jmp-back hook on that apply's entry (from its only call,
   return `0x1403D3D52`), not in `on_chase` (whose function enemy copies never reach). The time field is +0x104, not
   +0x148. `smooth_without_floor` stays false.
2. **Update modes.** The floor acts at modes 0 and 1 (`enemy_floored_at`). A mode N >= 2 updates every Nth frame with N
   frames of dt (ChrIns+0xB0), so its time base is already N frames. The manipulator getting that dt is inferred from the
   per-character steps. The 5 s line counts the applies at a slower mode.
3. **The owner filter.** No load-status test or "runs here" read (01's research 5 is not in this copy). The apply runs
   only for a character this game does not run (the update's own ChrIns+0x414 test), and this frame's other players are
   excluded.
4. **Snaps.** Counted at the move's snap test (`0x1403D4056`, rdi = the manipulator, flag +0x100), because a jump lands
   inside the apply's return site's first 14 bytes. They are counted as totals for every enemy copy in enemy_sync's 5 s
   line. Spec 01's P4 per-owner counters (at most 8 combat-set enemies) and "P4's 5 s enemy line" are not in this copy;
   the per-owner split is left for the merge with spec 01.
5. **The 0x04 counts** ("0x04 sent {m}/s, {kb} KB/s") come from net_trace's existing per-member send hook
   (`enemy_sync::on_send`, atomics only) and are counted for one receiver per window. The characters a pass = that
   receiver's records / passes started (the pass flag read at the timer hook, rbx = the sender's object, research 6). No
   hook on the sender.
6. **The arity row** is in `hook.rs` `RETN_ARITY` only (`enemy_sync: the enemy sync timer check`, 4 forwarded, 1
   passed). `check-source.cjs`'s `ARITY_TARGETS` counts stack arguments only, so a register-only leaf is not listed
   there. The port script gained two `CALL_SITES` rows instead: the sender's call of the timer check and the update's
   call of the apply.
7. **Switch numbers and stamp.** In this copy the table ended at `rejoin_retry` (157), so `fast_enemy_sync` is 158 and
   `smooth_enemy` 159 (the merge renumbers them to 181-182). The stamp is `[defaults 2026-12-07h]` (the task's), not
   `...07t`. The test is `fast_enemy_sync_and_smooth_enemy_sit_after_rejoin_retry` (adjacency to this copy's last
   switch), not `..._after_combat_watch`.
8. **The install order.** `enemy_sync::install` sits after net_trace's in `solo_rules::install` (combat_watch, spec 01,
   is not in this copy). Its tick sits after combat_caps' in `module_ticks`.
9. **The load pause** also counts this game's in-session load (in the lobby, protocol not 6) as its own load. The other
   player's load is read through a new read-only `net_watch::partner_loading_first()` (the lowest Steam id with a fresh
   load word), so `partner_loading_now`'s map is untouched.
10. **"off" words.** The on/off line uses spec 02's words (`combat_caps::fast_words()`, new). With this game's switch off
    but spec 02 not yet re-decided, the line says `off (this game cannot)`.
11. **Model tests.** `motion::model::run_with` with `Chase { slack, snap_speed, send_every }` models the enemy chase
    (`Chase::enemy`, slack `ENEMY_CHASE_SLACK` 1.1). There is one test more than the spec lists:
    `an_enemy_copy_with_a_low_speed_cap_is_still_smoother_than_at_twelve_a_second`. The character's cap is not charted
    per enemy, and with a cap near the speed both rates snap.

### Review fixes (2026-12-07, after the build; static and offline only, NOT run in game)

12. **Research 4's gate: met in a form this spec did not foresee (LEFT OPEN for the plan owner).** The implementer's
    report said "No stop rule applied". That is not quite right: research 4 allowed two outcomes (the player chase, or
    another path shown smooth at 60 a second without a floor), and what research found is a third: another path
    (NetAIManipulator) with the player chase's own time-since-last-record rule, smooth at 60 a second only with a floor.
    The build took that third branch without a plan check. Before the merge the plan owner either ratifies it as an
    amendment of research 4's gate ("another path with the same rule: the floor on that path") or applies the stop rule
    (no timer hook, `FAST_ENEMY` never offered, no switches). What the amendment covers: a jmp-back hook at the record
    apply's entry `0x1403D4730` that **writes** the time field +0x104 of an enemy copy's NetAIManipulator (modes 0 and
    1, only from the update's call `0x1403D3D52`, only raised to 2 or 3 frames, never lowered); a log-only hook at the
    move's snap test `0x1403D4056`; the timer hook. The open question the first cut left, the manipulator's slot +0x100
    (`0x1403D37E0`), was read for this review (static): it takes the latest record through the same take (which clears
    the record's "new" bit, so a record is applied by one of the two, never both), decodes the position and turn into
    +0xC0 / +0xD0, sets +0x1DC, and hands them to two ChrIns calls (inferred: a direct placement); it neither reads nor
    writes +0x104 nor the jump flag +0x100. So the floor cannot change what it does, and a copy placed that way gets
    each record as it comes (no time base to stutter). Who calls slot +0x100, and how often, is not known (a virtual
    call); the 5 s line's applies count only the update's path.
13. **The load pause holds through long loads** (review finding, safety). net_watch's load words expire after 30 s (its
    33 ms period hold); a guest load over 30 s (33-40 s are on record) would have got 60 enemy position messages a
    second for the rest of its load, into the pool its game does not read (research 7). Now `net_watch` keeps the same
    words in a second map (`HELD_LOADS`) that only the "finished loading" word or the goodbye clears (`held_loads()`,
    ages in ms; `forget_held_loads()` at enemy_sync's session end); enemy_sync's own safety expiry is
    `HELD_LOAD_MAX_MS` 120 s (a lost word costs at most 2 minutes of fast sync, never traffic into a loading game; one
    line `enemy_sync: {tag}'s load word is 120 s old with no finished word - counted as done`). A word from a player no
    longer in the roster does not hold it. `partner_loading_first` / `first_loading` are gone. Tests
    `enemy_sync::tests::the_pause_holds_through_long_loads_and_joins`,
    `net_watch::tests::held_load_words_keep_their_age_past_thirty_seconds`.
14. **A join load pauses it too** (review findings, safety and regress: a join load sends no load word, and a member
    that left and came back within 90 s still had a fresh hello). Two fixes: (a) the pause also holds while a roster
    member's game is not in the world as this game sees it (combat_caps' `in_world`, the same rule its hellos use:
    the copy drawn or fading, or here a minute; new `combat_caps::first_not_here()` and `roster_now()`, refreshed with
    the roster read once a second); the line says `off (paused: {tag} joining)`; (b) combat_caps forgets the hello of a
    member that left the roster (`left_roster`, core `Hellos::forget`), so one that comes back, perhaps on another
    build, is unheard until it says hello again. Tests `combat_caps::tests::a_member_that_left_is_forgotten_and_one_
    not_here_is_named`, `unseamless_core::combat::tests::a_forgotten_hello_is_unheard_until_said_again`.
15. **The 5 s line is written while off too** (review finding). In the world, every 5 s when 0x04 went out to the
    window's receiver or an enemy copy moved, marked `enemy_sync (off): ...` (the game's own 12 a second: the baseline
    the One-Run Proof compares against); while on it is unchanged. Written whenever either of this spec's hooks is in.
    Test `the_window_line_is_written_while_off_when_enemies_moved`.
16. **The slower modes' applies are bucketed apart** (review finding). The enemy chase part now reads `at 1/2/3+ frames
    {x}/{y}/{z}` for modes 0 and 1 (before the floor) and `at a slower update mode {s} (at 1/2/3+ frames {p}/{q}/{r})`,
    so a mode N >= 2 apply at one frame (note 2's inference wrong) shows on its own. Test `partner_motion::tests::the_
    enemy_chase_words_keep_the_slower_modes_apart`.
17. **The budgets fill again per load and per fight** (review finding; as the fix batch's spec 11). The on/off lines
    (200) and the 5 s lines (720) start again at each load of this game and at each boss fight start (seen at the 5 s
    window), at most every 30 s (`REFILL_EVERY_MS`, so a flapping load flag cannot lift the cap).

**Merged into build 24 (2026-12-07):** `fast_enemy_sync` 181 and `smooth_enemy` 182, stamp `[defaults 2026-12-07t]`; the
test is renamed `fast_enemy_sync_and_smooth_enemy_sit_after_combat_watch` (adjacency, pins 181-182).
`enemy_sync::install` runs after `combat_watch::install`. Finding 12 (research 4's gate met in an unforeseen form) is
still for the plan owner: the merge did not decide it. The table's end (184 entries) and the final stamp `[defaults
2026-12-07u]` are pinned by the combat batch's `parry_claim_watch_sits_after_smooth_enemy`; gates run on the merged tree
(PORT item 139).

**Cross review of build 24 (2026-12-07):** the 5 s window's "a boss fight started: refill the budgets" now reads the fix
batch's `boss_watch::fight_bosses()` (the fight kept through this player's own death in it), as the other combat lines
do, instead of boss_rules' `fight_on()`. Log budgets only; nothing sent or forced changes. Test
`claim_watch::tests::the_combat_lines_keep_the_fight_through_this_players_death`.

**Finding 12 decided (2026-12-08, plan author, after the merge):** ratified as an amendment of research 4's gate:
"another path with the same time-since-last-record rule: the floor on that path". The gate's purpose was that enemy
copies stay smooth at 60 records a second; research 4 showed NetAIManipulator applies records with the player chase's
own rule (velocity = error / (1.1 x t), t = +0x104), and the floor on that path only raises t to 2 or 3 frames at
update modes 0 and 1, never lowers it, and leaves the jump rules and slot +0x100 untouched (note 12). So `smooth_enemy`
and `fast_enemy_sync` stay as merged (181-182, on). If the players ever report jerking enemies, research 4 was wrong
(see Disproven).
