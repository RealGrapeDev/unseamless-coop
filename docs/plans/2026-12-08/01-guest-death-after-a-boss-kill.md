# 01 - A guest death after a boss kill always finishes: the death chain's stop byte and a respawn driver

Date: 2026-12-08 (plan, revised after the plan check; the session ran 2026-12-08 07:53-08:31 UTC). Game: ELDEN RING
2.7.2.0. All paths are relative to the repo root. Nothing in this spec was built or run. Evidence is labelled **live** (the logs), **static** (our code,
or the 2.7.2.0 exe read-only with `scripts/port/peek.cjs`, `scripts/port/check-source.cjs` or the PC's disassembler;
listings only in the session scratchpad) or **inferred**.

Logs: host `run/unseamless-coop/logs/unseamless_coop-1796716391-9884.log` (H); the guest's uploads
`dist/session-logs/2026-12-08-07-59-27_Partner_<id>/` (G1, 5 min 55 s) and `dist/session-logs/2026-12-08-08-32-10_Partner_<id>/`
(G2, 32 min 35 s). Times are on the shared clock (the host's); the guest's own log time reads about 0.6 s ahead.

Source: the scion_forced_death judge (report 1, high confidence), sweep A (spec 05 notes, "Other findings").

Owner: "Beating the Scion works, but since we are forced to die to continue, it never respawned the guest. And trying
to respawn them at a grace never worked. The host was forced to close the world and the guest had to restart their game
to continue."

## Goal

- A guest's own death after a boss kill in the same load always ends in a respawn: no stall at HP 0, no world close, no
  game restart. This covers the Scion's forced death and any later death in that load (a mob, a fall).
- If the game's own death chain ever stops again for any reason, the mod finishes it the game's way within seconds.
- Every own death writes one line that names each chain step and its time, so a stall names its step.

## What is true today

The stall (live, G1)
- The Scion kill at 07:56:29.76. On the guest, build 24's `boss_clear_stays` skipped `BlockClear_LeaveAction1`
  (07:56:40.73) and `BlockClear2_3` (07:56:44.77): the guest stayed in the same load as a phantom that had seen a boss
  clear.
- The forced death at 07:56:57.92: "not held: it moves on by itself" and "hold skipped (a guest's own story move)"
  (decision 6 of 2026-12-07b/03). The chain sent 4063 (57.92), 4090 (59.39) and 4042 (07:57:02.74), then nothing: no
  YOU DIED, no 0x1B step, no go-home.
- 07:57:30.57 WARN "death restart stuck ... last go-home none" (the watchdog only logs). Three "following the host's world
  reset" lines while still at HP 0 (the host's three rests); "the story's move was not sent: no load came". Session end
  07:58:38 with no go-home; menu exit 07:59:11.
- The event pump stayed alive throughout (the 4006/4200 tick events ran every frame).
- G2 loaded the guest dead at home; its go-home then ran normally (08:05: guest chain, 4042, go-home 3.26 s later,
  protocol-7 reload). At 08:08 and 08:19 the guest's game took the host chain and reloaded with protocol 7 (evidence that
  the host step works on a guest as a fallback).

Why it stopped (static)
- The guest death chain's steps at `0x1405A7800`, `0x1405A7950` and `0x1405A7A50` each read a byte at the death object's
  owner +0xC and return at once if it is not 0. The first read comes right after the 4042 send, before the death message
  and the timer to the 0x1B step. A second copy of the chain (`0x1405A3D94`..`0x1405A4007`) reads the same byte.
- The guest step `0x1405A9330` and the host chain do not read it (that is why the host was fine).
- The only writer of 1 to that +0xC in the Lua-event region is `BlockClear2`, on its phantom branch (the phantom test
  `0x140593B50` true and the cause not -27). The handler scheduled under the same two conditions is
  `BlockClear_LeaveAction1`, which ran on the guest at 07:56:40.73: so the byte was set (inferred from the single writer).
- In vanilla the phantom goes home at the clear plus 15 s and the reload rebuilds that state. Build 24 keeps the phantom
  in the same load, so the byte stays set until the next load.
- Earlier guest logs (12-03..12-08): this is the only `BlockClear2_3` skip followed by a guest death in the same load.

Nothing recovers an unheld death (static, our code)
- `boss_rules::death_watchdog` only logs. Every release path (the partner's rest, the host's H| move, the session end,
  the partner gone) acts only on a held death (`Early`). `follow_host` waits for a load.

## Decisions

1. **Clear the stop byte at the death start (root cause).** At this player's own death start, on a Client with
   `boss_clear_stays` on, a stop byte of exactly 1 is written back to 0 before the first step runs. This restores what
   the vanilla reload would have rebuilt. It needs no identity proof: it clears the byte this chain will read, through
   the chain's own object. The host is never written (its BlockClear2 branch never sets the byte); the host logs only.
2. **A respawn driver as the backstop.** If an own death that is not held gets no go-home and no load in time, the mod
   runs the game's own next step from where the chain stopped, once per death.
3. **Where the player lands stays as built:** `own_story_move` goes to its own story grace 18002020 (the Stranded
   Graveyard, where the host's story move went); otherwise the host's place (protocol-7 reload); out of a session the
   game's own trip home. Decision 6 of 2026-12-07b/03 becomes "moves on by itself; the driver moves it if the game's
   chain stops".
4. The player sees "Finishing your respawn..." only when the driver acts. A normal death shows nothing new.
5. **The driver never overtakes a running chain** (plan check concern 8): its immediate triggers (a host rest or world
   reset, the host's H| story move, the session end, the partner gone) act only after the chain's 4042 send plus 3.5 s
   (the normal 4042 -> 0x1B gap is 3.3 s), so the YOU DIED screen is never cut short; before 4042 only the 12 s trigger
   applies.
6. **The driver's stop-byte write follows research 2, as decision 1 does** (plan check): the driver sets the byte to 1
   (Client only) only when research 2 found no reader outside the death chains; otherwise it writes nothing and
   `gate_step`'s refusal of a second step for the same death and load alone stops a late game chain step.
7. **A death with no other player in its fight is not held** (spec 04 decision 9, R1): `gate_start`'s own-death branch
   and `run_step_from_here` take the "another player alive" and "others seen down" inputs from spec 04's step 0 rules
   (`wipe::counts_for_hold`, `wipe::down_or_out`), so a walker alone in a fight (the partner far, alive) gets that
   fight's wipe and its own respawn instead of spectating an absent partner. This spec owns the call sites; spec 04 owns
   the rules and the host's confirmation.

## Research before code (read-only, results go in PORT item 143)

1. The first step `0x14059FB20` passes its rcx (the death object) unchanged into both guest chains, and the step functor
   (`0x140597250` / `0x140594780`) calls each next step with the same object.
   - Stop rule / fallback: if not, decision 1 moves to a hook on the guest chain's first step `0x1405A76E0` (and the
     second chain's start), after a prologue check, instead of `0x14059FB20`.
2. Every other reader of the owner's +0xC in .text (the owner class's vtable cross references, its constructor and its
   reset).
   - Fallback: if a reader outside the death chains exists, clear the byte only for the death window (clear at the death
     start, set it back to 1 once the go-home or load came). If that cannot be made safe, decision 1 is not built and
     the driver (decision 2) ships alone.
3. Whether a map load rebuilds or zeroes the owner. This changes only probe P5's text, not the design.
4. `release_early`'s quiet path (`After::Quiet`, solo_rules `gate_go_home` / `dead_guest_stays`, respawn_target
   `before_death_reload`) works with no `Early` and no `Held`.
   - Fallback: the driver builds a synthetic `Early` and releases it at once through the same function.
5. Out of a session, a dead player's guest-step go-home is not skipped (`death_restart::go_home_skip` with alive false).
   - Fallback: out of a session the driver calls the host step first (G2 at 08:00:13 shows the host chain's go-home
     running "not in a session").
6. `check-source.cjs` on every hooked or called prologue: `0x14059FB20`, `0x1405A9330`, `0x1405A8590`, and
   `0x1405A76E0` if used.

Stop rule for the spec: none for decision 2 (it uses calls build 24 already makes in `release_early`); decision 1 and the
driver's byte write (decision 6) stop only as research 2 says (the driver itself ships either way). Decision 7 has no
research of its own: it uses reads build 24 already makes (the place message, the copy's block).

## Changes

### `crates/unseamless-core/src/death_restart.rs`

```rust
pub enum DriveWhy { StalledAfter4042, NoStepIn12s, HostRested, HostStoryMove, SessionEnded, PartnerGone }
pub fn gate_clear(client: bool, stays_on: bool, byte: Option<u8>) -> GateClear      // Clear | Leave(why)
pub fn driver_due(d: &OwnDeathTrace, now: Duration, held: bool, cutscene_quiet_1s: bool, loading: bool,
                  trigger: Option<DriveWhy>) -> Option<DriveWhy>
pub fn next_fallback(tried: &[Step]) -> Option<Step>      // GuestStep -> HostStep -> StayReload -> None
```

- `OwnDeathTrace`: death start, the 4063 / 4090 / 4042 / 0x1B send times, the go-home, the load, the driver's tries.
- Due when: an own death in this load, HP at the floor or below, not held (no `Early`, no `Held`), no go-home or load
  for this death, no cutscene (and 1 s after one), not loading, and one of: (a) 5 s after 4042 with no 0x1B (normal
  3.3 s); (b) 12 s after the death began (normal about 8.3 s); (c) on a host rest or world reset, the host's H| story
  move, the session end, or the partner gone, but only once the chain's 4042 was sent at least 3.5 s ago (decision 5;
  before that, (b) alone; a (c) event seen earlier is remembered and acts at 4042 + 3.5 s).

### `crates/unseamless-coop/src/boss_rules.rs`

- `gate_start` (the existing hook on `0x14059FB20`): on this player's own death start (`note.own`, HP at the floor or
  below) read owner = [rcx] and byte = [owner + 0xC] with checked reads. `gate_clear` decides; on Clear write 0 before
  the original runs. Unreadable owner, or a byte not 0 or 1: leave it, log it, rely on the driver. Host: log only.
- `death_watchdog` grows into the driver (renamed `death_driver`): it keeps `OwnDeathTrace` per own death (the chain
  sends come from net_trace's existing family-0x36 0x0e-out point; the go-home from `solo_rules::last_go_home`). When
  `driver_due` says so, once per death:
  - get (this, proxy) from `death_event()`;
  - Client: call the guest step `0x1405A9330` with r8 = 0; host or no session: the host step `0x1405A8590`;
  - set `After::Quiet { load }`; on a Client only (the host is never written, decision 1) and only when research 2 found
    no reader outside the death chains (decision 6), set the stop byte to 1 so a late game chain stops by its own check
    (decision 1 clears it at the next death); otherwise leave it and rely on `gate_step`'s refusal;
  - `gate_step` refuses a second guest or host step for the same death and load.
  - Each fallback after 5 s with no go-home or load (`next_fallback`): the other step (on a Client the host step), then
    solo_rules' stay-in-host's-world reload called directly, then an error line.
- `release_early`'s quiet path is factored out as `run_step_from_here(why)` and used by both.
- Decision 7: `gate_start`'s own-death branch builds `wipe::PlaceView` from respawn_target's newest place (alive, fresh
  within `PLACE_FRESH`, its fight bit, the same area as this fight) and the copy's chunk test (core `nearby::same_chunk`
  of the partner copy's block against this fight's block), then asks `wipe::counts_for_hold(walker_rule(), ...)` where build 24 asked `partner_alive().is_some()` / `place_says_alive()`, and `wipe::down_or_out(...)` where it
  asked `others_seen_down() || place_says_dead()`. `run_step_from_here`'s "every other player down or gone" uses the same
  two. Both functions come from spec 04's step 0, built before this spec. `walker_rule()` is a new one-line
  `boss_rules` function returning `true` here (switch 193 does not exist yet in this spec's copy); spec 04 changes its
  body to `solo_rules::live_intro_by_walker()` when it appends 193. With `intro_by_walker` (193) off both return
  build 24's answers. The hold-check line of spec 04 is written here.
- `coop_messages::show("Finishing your respawn...")` only when the driver acts.

### `crates/unseamless-coop/src/boss_clear.rs`

- Probe P2 at the guest's `LeaveAction1` / `BlockClear2_3` skips (log only), probe P5 on the first frame after a load
  that followed a phantom clear.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `DeathGateClear` (185) and `DeathRestartDriver` (186); `LIVE_ON` both `true`; `LIVE_FILE_STAMP` ->
  `"[defaults 2026-12-08a]"`.

### `scripts/port/check-source.cjs`, `docs/PORT-2.7.2.0.md`

- The prologues of research 6; the three stop-byte reads as landmarks. Item 143 (the stop byte, its writer, the driver).
  Plan 2026-12-07b/03 decision 6 and 2026-12-07b/02 get a note: keeping a phantom after a boss clear leaves the stop
  byte set.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `death_gate_clear` | 185 | on | behaviour | the stop byte is left as the game set it (build 24); P1 still logs it |
| `death_restart_driver` | 186 | on | behaviour | the watchdog only logs (build 24); P3 still logs the chain |

Stamp `[defaults 2026-12-08a]`. No wire change.

## Log lines

- P1, every own death start: `boss_rules: death chain gate - object {o:#x} owner {w:#x} byte {b} (lobby {l}, phantom
  clear this load yes|no, {s} s after it) - cleared|left ({why})`.
- P2, at the guest's LeaveAction1 / BlockClear2_3 skips: `boss_clear: block-clear object {rcx:#x} byte+0xC {b}; death
  owner {w:#x} - same object yes|no` (settles the object identity at every guest boss clear, no death needed).
- P3, once per own death at its go-home, load or driver: `boss_rules: own death chain - 4063 +{t}, 4090 +{t}, 4042
  +{t}, 0x1B +{t}|none, go-home {rva}|none +{t}, driver no|{why}`.
- P4, the driver: `boss_rules: death restart driven ({why}), stop byte {b}, {guest|host} step from here`, then `go-home
  came in {t} s` or `none after 5 s - trying {next}`.
- P5: `boss_clear: after load L{n} the death owner byte reads {b}`.
- P6, when a (c) trigger waits for 4042: `boss_rules: driver trigger {why} noted at +{t} s - waits for the chain (4042
  {sent +{t}|not yet})`; the driver's byte write: `stop byte set to 1|left ({why: research 2 reader})`.

## Failure paths (what the player sees)

- The byte cannot be read: nothing written; the driver finishes the death after 5-12 s with "Finishing your respawn...".
- Every driver step fails: an error line; the player stays dead as in build 24 (the host's F10/F9 or a restart still
  ends it). P3 and P4 name where it stopped.
- A build 24 peer: no effect (it only sees an ordinary guest reload).

## Tests

`unseamless_core::death_restart::tests`: `the_stop_byte_is_cleared_only_on_a_client_with_stays_on`,
`a_byte_other_than_0_or_1_is_left`, `the_driver_is_due_after_4042_with_no_0x1b`, `the_driver_is_due_12_s_after_the_death`,
`a_host_rest_or_session_end_drives_only_after_4042_and_3_5_s`, `a_trigger_before_4042_waits`,
`never_while_held_in_a_cutscene_or_loading`, `once_per_death`,
`fallback_order_guest_host_stay`. `solo_rules::live_default_tests`: 185-186 on, stamp `[defaults 2026-12-08a]`, end
pinned at 186.

## Proof from normal play (no test sheet)

- The next boss kill with a phantom guest: P2 at the skip (byte 1, same object yes) and, at the guest's next death in
  that load, P1 "cleared" and P3 with a go-home in about 8 s.
- Any death: P3 lists every step. A stall shows P4 and the player back on their feet within seconds.

## Still unknown

- That BlockClear2's object is the death object's owner (P2 answers it at the next boss kill).
- Whether a load resets the byte (P5).
- Any reader of the byte outside the Lua-event region (research 2; it also decides the driver's write, decision 6).
- The wider case (a guest dying to a mob after a boss kill in the same load) is inferred, not seen.

## Implementation notes

Built 2026-12-08 in the parallel copy `re-output/par25/scion_forced_death` (built, NOT run in game; PORT item 143 holds
the research answers). Where the code and this spec differ, the code's facts won:

- **Research 1 held**: the existing hook on `0x14059FB20` is the place; no hook on `0x1405A76E0`. **Research 2 could not
  prove "no other reader"** (the owner's class is reached through the Lua event registry and was not named), so its
  fallback is built: the byte is cleared at the death start and set back to 1 once that death's go-home ran or this
  player is up again, in the same load, while this player's character is there and the byte still reads 0
  (`death_restart::restore_due`). Decision 6 follows: the driver writes no byte of its own and its step does not end the
  window; `gate_step` refuses a game step after ours for the same death. Research 3 is left to
  P5. Research 4 and 5 held (no synthetic `Early`, no host-step-first out of a session beyond the lobby rule).
- **Step 0 is not in this copy's base** (no `wipe::counts_for_hold`, `wipe::down_or_out`, `PlaceView`, `nearby`, nor
  spec 07's `hook::place_*` wrappers). Decision 7's call sites go through two boss_rules functions,
  `counts_for_hold_here(walker_rule(), by_copy, by_place)` and `down_or_out_here(walker_rule(), seen_down)`, which return
  build 24's answers here; the merge replaces their bodies with the step 0 calls (the `PlaceView` from
  `respawn_target::newest_place`, the copy's chunk through `nearby::same_chunk`). `walker_rule()` returns `true` as
  planned. The hold-check line is written once per own death sequence with the inputs this tree has (copy, place,
  rule). No new hook was needed, so no wrapper is used.
- **The "0x1B" step** is the death step's entry as `gate_step` sees it (the guest step `0x1405A9330` or the host step):
  G2's normal guest chain shows no network send between 4042 and the go-home, so there is no send to time.
- **The clock** of `OwnDeathTrace` restarts while the death is held (a held death's chain starts only at its release),
  so trigger (b) counts 12 s from the release, not from 0 HP.
- **At the HP floor** (a world owner held at 1 HP, the scripted losses) only trigger (a) drives (a chain seen stalling
  after 4042); (b) and (c) need HP 0, so a scripted loss's own story is never cut into.
- `next_fallback` takes the lobby (`client`): a Client runs guest step -> host step -> stay-in-session reload; a host or
  a game out of a session runs the host step only (the phantom step's go-home would leave a session). The
  stay-in-session reload is the hooked go-home wrapper called with the death's proxy
  (`solo_rules::stay_reload_from_here`: `dead_guest_stays`, then the wrapper's own load); `dead_guest_stays` alone
  does not load.
- The go-home is counted by a new `solo_rules::go_home_runs` (runs, not skips); the chain sends come from
  `net_trace::on_lua_event`'s out path (one call into `boss_rules::note_chain_send`); the host's "H|" move from one line
  in `follow_host::on_moved`.
- `death_watchdog` is kept (its warn line unchanged) and called from the new `death_driver`.
- P1 is written at the first call of an own death sequence that runs the game's chain (a held death: its first forwarded
  call after a normal release; a quiet release calls the phantom step directly, which never reads the byte). P2 also
  names the handler (`BlockClear2_3` or `LeaveAction1`); P3 also says whether a load came.
- `scripts/port/check-source.cjs` needed no edit: it finds `STOP_READ_A/B/C_PROLOGUE` (the three reads, landmarks) and
  the existing step prologues from the sources and reads them as matching.
- Switches: `death_gate_clear` and `death_restart_driver` appended after `crit_every_enemy` (positional 185, 186 in this
  copy, as the table says), stamp `[defaults 2026-12-08a]`; `crit_every_enemy`'s test no longer pins the table's end.

### Review fixes (2026-12-08, after the implementer's build; static and unit tests only, not run in game)

The review's findings were checked against the code; every real one is fixed (PORT item 143, "Review fixes"):

- **A busy lock is not a hold.** `death_driver` used `held_known().unwrap_or(true)`, and the held branch wiped the
  trace: one frame of the save hook or the HUD thread holding `EARLY` lost the 4042 time, the remembered trigger and P3's
  steps. Now a busy lock skips that frame with everything kept; only a known hold restarts the clock.
- **A known hold's restart also re-takes the (c) bases** (the partner's rests, the host's moves, the session), so the
  rest or move that released the hold is not a trigger for the chain it starts.
- **A running chain is never overtaken** (decision 5). `driver_due` used to let (b) at 12 s and (c) act after the game's
  own step had entered. The host step's go-home comes later from its functor (`0x1405A8590` builds one on `0x1405A8720`
  through `0x140597250`; the go-home is in `0x1405A89A0`), so a driver host step there would have asked for a second
  warp. Now: once the step ran, only a go-home still missing `DRIVE_AFTER_STEP` (8 s) after it drives
  (`DriveWhy::NoGoHomeAfterStep`); with 4042 sent and no step, (c) at 4042 + 4.5 s, else (a) at 4042 + 5 s; with no
  4042, (b) at 12 s only once the chain's sends are `SENDS_QUIET` (5 s) quiet (a slow chain still sending is running).
  `TRIGGER_AFTER_4042` went from 3.5 s to 4.5 s: 3.5 s left only 0.15-0.25 s over the normal 3.26-3.35 s gap, and the
  game's game-time timer can lose that to a few slow frames. The test
  `a_host_rest_or_session_end_drives_only_after_4042_and_3_5_s` is renamed `..._4_5_s`; new tests
  `a_running_step_is_never_overtaken` and `a_slow_chain_that_still_sends_is_not_cut_into`.
- **The step refusal is per death, and only after a real step.** `DRIVEN_LOAD` (per load, stored before the driver knew
  whether anything ran) is replaced by `OUR_STEP_RAN`: set in `gate_step` when one of our calls (the driver's or
  `release_early`'s quiet call, both through `run_step_from_here`, which now marks them) is forwarded to the game's step;
  cleared at each own death's start and end. A step is timed or refused only while this player's HP is at the floor or
  below (never another player's death), and nothing is refused with `death_restart_driver` off.
  `refuse_step(ours_ran, ours, own_death_on)`.
- **The driver's step no longer sets the stop byte back** (decision 6's "otherwise"; the implementer's summary said so,
  the code did not). The restore waits for the go-home, the player up again or a load, and writes only while this
  player's character is there (`own_hp` readable), never during a reload's teardown before the load sequence moves
  (`restore_due` gained `player_active`).
- **Left open (the merge):** decision 7's two call sites still return build 24's answers until spec 04's step 0 is
  merged; `the_death_driver_helpers` pins the stubs and must change with them, and the hold-check line takes spec 04's
  format then. A walker alone in a fight with the partner far and alive is still held in this copy alone.
- **Left open (normal play):** the host step's step-to-go-home time (P3's `0x1B` and go-home times), plus the items in
  "Still unknown".

## Build 25 merge

- Build 25 merge (2026-12-08): final switches 185 `death_gate_clear` and 186 `death_restart_driver`, stamp
  `[defaults 2026-12-08a]`, PORT item 143. Decision 7 is wired to spec 04's step 0 rules: `walker_rule()` reads 193
  `intro_by_walker`; `counts_for_hold_here` asks `wipe::counts_for_hold` (a `PlaceView` of the newest place message,
  the partner copy's chunk by `nearby::same_chunk`), `gate_start`'s wipe check asks `wipe::down_or_out` with "others
  out", the driver's "every partner gone" keeps its `gone_since` timing; with 193 off both give build 24's answers. The
  hold-check line takes spec 04's format. `the_death_driver_helpers` tests both rules. `frame()` calls the driver
  (`death_driver`) and spec 04's `absent_fight_notice`. Static and unit tests only; NOT run in game.

## Cross review of build 25 (2026-12-08; static and unit tests only, NOT run in game)

- Decision 7's wiring applied spec 04's "alive AND in this fight" to every own death. A living partner outside a boss
  fight sends its place with the fight bit off, so an open-world death next to it was not held (build 24 held it and
  spectated the partner), and the driver read the partner as gone. Fixed: `rule_here()` = core
  `wipe::walker_rule_applies(walker_rule(), fight_recent())` at `gate_start` (the hold, "others out", the wipe check) and
  in the death driver; any other death keeps build 24's copy-or-place answer. The hold-check line says
  "walker rule on, no fight: build 24" then. Tests `wipe::tests::the_walker_rule_applies_only_in_a_fight` and the new
  rows of `boss_rules::tests::the_death_driver_helpers`.
- 3+ players: `place_view()` took the newest place of any sender, so a held third player's dead place every second could
  make a living fighter not count (the death not held, a false wipe noted). It now folds every sender's newest place
  (`respawn_target::places_now`, core `wipe::fold_places`: a sender that counts wins, then a living one out of the
  fight, then a dead one), as `fresh_place_alive` since spec 13's review. Test
  `wipe::tests::a_living_fighters_place_outweighs_a_held_ones_dead_place`. Two players: unchanged.
- PORT item 143.
