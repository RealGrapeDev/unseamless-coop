# 05 - After a lost boss fight: no stale boss bar on the guest, the host held while the guest fights, and the host's grace prompt named and cleared

Date: 2026-12-07 (plan; the session ran 2026-12-08 01:40-02:26 UTC; revised 2026-12-07 after the plan check, the
grace prompt upgraded from probe-only to research-then-fix). Game: ELDEN RING 2.7.2.0. All paths are relative to the
repo root. Nothing in this spec was built or run. Evidence labels as in 01.

Logs: H, G1, G4 as in 01; build 22's host and guest logs of 12-07 00:34 for the same Margit wipe. Each PC's own clock.

Source: the margit_grace judge (report 4; medium confidence: the guest's bar is understood, the host's prompt gate is
not), sweep A finding F6 (the host's second Godrick death not held; the guest's "death restart stuck" near-miss), sweep
B findings B4, B5 and B8 (the grace-list repair took 0 of 95 times), plan check concerns 1, 2, 3 and 10. These edit the
same boss_rules functions (`gate_start`, `partner_alive`, `early_frame`, `spectate_early`, `death_watchdog`, the
load-end frame) and the grace code in solo_rules and leave_watch, so they are one spec.

Owner: "After being defeated by Margit, I was unable to rest at the grace, the prompt never appeared. Opening the map
and teleporting to the grace allowed me to rest and the prompt reappeared. The guest experienced still having a boss
bar until I was able to rest at the grace."

## Goal

- After a wipe (every player down in a boss fight), no one keeps a boss bar: the fight ends on both games, as in
  vanilla, and the boss is at full health on the next attempt.
- A host who dies in a boss fight while the guest is alive and fighting is held (spectating), as build 23 already does
  when its copy of the guest reads alive; a stale or rebuilt copy no longer drops the hold, nor lets it go 3 s later,
  nor leaves the camera without a target.
- The host's missing grace prompt after a death restart in a session is named statically and cleared the way the game
  clears it; if research cannot name it, the probe lines name it in normal play and map travel stays the workaround.
- The grace-list repair's 95 failures are explained by its own lines.

## What is true today

The guest's bar (live, understood)
- A guest's stay-in-session reload (protocol 7) keeps its flag copy of the host's world: Margit's fight-start flag
  10002860 was still on through it.
- At the guest's world_load #6 (G 02:00:52.99) bar slot 0 was empty; its events restarted 2.7 s later (G 02:00:55.73)
  and Margit's own event showed the bar again at G 02:00:55.747. The guest's game even net-synced 10002860 to the host
  (H 02:00:54.68, "NetSynced"); the host's script turned it off at H 02:00:55.01.
- The host's "the guests reset theirs" notice is sent only after the host's load, its cutscene and 1 s; the guest
  followed it at G 02:00:58.37 and cleared 10002860 there (its 56-flag cap left 118 others on).
- A flag clear does not take a bar down: slots empty only through the event's bar-off, a boss clear / phantom leave /
  world setup, or a load. So the bar stayed until the guest's next load (G 02:01:09.12, the follow of the host's map
  travel).
- In vanilla this state cannot exist: HostDead sends the phantom home. Here HostDead is NOPed and the guest stays.
- The Godrick 02:19 wipe (the host died first, the guest last) brought no bar back; why is unknown.

The host's prompt (live; the gate is unknown)
- The pattern: the host's own death restart in a session after a lost fight, respawning at the grace (GameMan +0xB68 =
  1000098x): L6 (Margit, b68 10000982) and L12 (Godrick, not a wipe, b68 10000987). Cleared by a map-travel load. In
  build 22 (12-07 00:34, the same Margit wipe and grace) it cleared only when the session ended: the host stood at the
  grace from 00:35:25 to 00:35:48, pressed F10 at 00:35:59 and rested at 00:36:10 with no load in between.
- The grace's data was fine: the bonfire item read usable (+0x11 = 1, +0x12 = 3) at H 02:00:58.45; in L12 the grace
  script asked env 37 and got 1 (H 02:20:44.87). The host stood 0.5 m from where it later rested (the "33 m" of one
  investigator was the load's placeholder position).
- So the gate is at or after the button (env 56), or in the talk script's state. Unobserved: the talk-question log hit
  its session cap at H 02:00:53.73 (1500 lines).
- Env 56 = 0 while idle is normal (it precedes every working rest tonight).
- The mod has no grace gate tied to a fight (judge). Candidates (judge): the player's button gate `0x1403F2D30` (its
  inputs include the death mark); the global disables (ActionButtonMan +0x85, dist-view +0xF9, EventMan +0xC5); a talk
  script state left by the death restart; host-side state that vanilla clears when HostDead ends the session (fits
  "cleared at session end" in build 22 and "cleared by a load" tonight).

The host death that was not held (live, sweep A F6 / B5)
- Godrick deaths 1 (H 02:19:03) and 3 (H 02:22:31) were held. Death 2 (H 02:20:27) got YOU DIED and a grace respawn
  8.3 s later while the guest was alive and fighting (its "alive, fight true" place message arrived 0.2 s later).
- The only silent skip in `boss_rules::gate_start` is `partner_alive().is_none()`, which reads the guest's copy in the
  host's game (entry status 4, no death flag, HP > 0). After the 02:19 wipe the host's own load (#11, H 02:19:22)
  rebuilt the guest's copy; at 02:20:27 that copy did not pass `partner_alive()` (which test failed is not logged).
- Static (our code): `early_frame` counts `partner_alive()` None toward `PARTNER_GONE` (3 s) and then releases with
  "every other player is down or gone"; `spectate_early` points the camera only at `partner_alive()`'s copy.

The stuck line (live, sweep A F6 / B4)
- G4: the guest died at G 02:19:11.8 after the host; at G 02:19:21.84 `[WARN] boss_rules: death restart stuck`; its
  go-home ran 0.6 s later through "everyone is down", just after the host's own load began. A near-miss, not a hang.

The grace-list repair (live, sweep B8)
- `solo_rules: grace N ... read lit but was missing from this game's grace list - the game's own touch was requested`,
  then 3 s later `... repair did not take`, every time: host 51 of 51, guest G1 20/20, G2 7/7, G4 17/17, after nearly
  every load. Normal rests followed many of them, so it does not cause the missing prompt (judge), but its check or its
  repair is wrong everywhere.

## Decisions

From the judge, kept (as revised by the plan check)
1. A wipe is known before the guest's reload. `WIPE_OWED = {fight map blocks, boss handles}` is set on a guest by: its
   own "every other player is down or gone - the death sequence runs" in a fight (`release_early`), its own
   `gate_start` finding no other player alive while a fight is on, or the host's "death reset pending" notice (kind 51)
   **only while this guest's own player is dead or held** (decision 9).
2. With `WIPE_OWED`, the guest clears every seen temp map flag of those blocks that reads on, with no 56 cap, before its
   reload call (fallback: at its world_load end, before its event start).
3. **The load-end guard acts only on `WIPE_OWED`** (plan check concern 3, resolved): at each guest load end, armed 15 s,
   a bar slot that fills while `WIPE_OWED` is set ends boss_rules' fight and takes the bar down through the game's own
   bar-off. The second arm of the first draft ("the host's last place alive and not in a fight") is dropped as a
   behaviour: a guest that walks in first within 15 s of its load end (spec 03; Godrick's and Margit's fogs are close
   to a respawn grace) gets its own bar from its own start event before the host's fight is on and before a place
   message says so, and that arm would have ended a real fight. It stays a log line only, settled: when a bar fills
   without `WIPE_OWED`, the guard logs the host's place then and again 5 s later (in a fight or not), so a stale bar
   the wipe rule missed is still named, and nothing is written.
4. `follow_reset` clears every on temp flag of the fight's block (not just the newest 56); the 56 stays an ask limit.
5. A guest death while the host lives clears nothing (that reload rejoins a live fight, as in vanilla).
6. A wipe is only "every player down" (owner decision 11).

Added by the plan
7. **The hold reads the other player's place too** (sweep F6; plan check concerns 1 and 10, resolved). A new
   `alive_by_copy_or_place()` (a distinct name: `others_alive()` and `other_player_dead()` already exist) =
   `partner_alive().is_some() || (live_hold_by_place() && respawn_target::fresh_place_alive(2 s, this_fight_map) ==
   Some(true))`. It is used by all three places that decide a held death:
   - `gate_start`: holds when it is true (build 23: only `partner_alive()`);
   - `early_frame`: `partner_missing_since` starts only when it is false, so a hold begun on the place message is not
     let go 3 s later by `PARTNER_GONE` while fresh place messages keep saying alive; the release "every other player is
     down or gone" needs both the copy and the place to say so (a place older than 2 s or saying dead counts as gone);
   - `spectate_early`: the camera target is `partner_alive()`'s copy; when that is None and the place says alive, the
     camera target is that peer's copy in this game's player set at entry status 4 even if it reads dead or stale (it is
     the character the guest's live positions move, so the camera follows the guest); with no copy at all, the death
     camera stays (no YOU DIED, the hold goes on) with one line, and spectating begins the first frame a copy is there.
   The hold's other releases (HOLD_MAX, the boss defeated, a rest, the session end) are unchanged.
8. **The stuck line waits longer when everyone is down**: the watchdog's limit is 20 s (not 10 s) while every other
   player reads down; the line text is unchanged.
9. **The host's death notice only for a wipe; a living guest ignores it** (plan check concern 2, resolved). The host
   sends kind 51 `KIND_DEATH_RESET` from `gate_go_home` only when its death restart follows a wipe: its own hold was
   released by "every other player is down or gone", or its `gate_start` found no other player alive (by copy or place)
   while a fight was on. A field death or an unheld boss death with the guest alive sends nothing new (the post-load
   "guests reset theirs" stays as in build 23). On the guest, `on_death_reset_pending` sets `WIPE_OWED` only when this
   guest's player is dead, held or in its own death restart; a living guest logs "ignored (this player is alive)" and
   owes nothing, so its next reload clears nothing and its guard never takes a live bar down.
10. **The grace-list repair logs what it read** (probe only, no change to the repair).

Changed by this revision (the grace prompt: research-then-fix; owner decision 10 revised)
11. **Name the gate statically, then clear it the way the game does** (`grace_gate_clear`, host and guest). Research
    R8-R11 (below) reads the inputs of the grace prompt and diffs what a map-travel load and a session end reset against
    what a death restart in a session resets. If they name one gate (a single input that reads closed after a death
    restart in a session and is reset by the travel load or the session end) **and** the game's own clearer for it (the
    function, or the single store, that path runs), the build runs that clearer once after each own death restart load
    in a session, when the gate reads closed, the player is alive within 10 m of a grace, no fight is on, no cutscene
    plays and no menu is open: the same clear the travel load would have made, without the load. Owner decision 10 (no
    automatic travel) stands: this is not a travel, and map travel stays the workaround if the fix is not built.
12. Stop rule for 11: no single gate named, or a clearer that does more than reset that gate (sends anything, ends or
    changes the session, reloads, moves the player, writes a save) -> `grace_gate_clear` is not built (reserved switch,
    "reserved: not built" text), the probe ships as written, the reason goes in PORT item 130.

## Research before code (read-only, results go in PORT item 130)

1. The guest's flag store across a protocol-7 reload: a temp flag cleared in the go-home hook, just before the reload
   call, stays cleared into the load (live: 10002860 stayed on from before the reload until G 02:00:58.37). If not,
   name the hook point between the guest's world_load end and its event start.
2. The game's bar-off: the event instruction handler that hides a boss bar and empties a CSFeMan +0x5BF0 slot; its
   prologue; that it can be called on the game thread outside an event. Not found -> the guard logs only.
3. `flag_sync::follow_reset` and `TEMP_ASK_MAX`: the 56 is only an ask limit; the HOST_DEATH_LOAD / host_death_resets
   message path.
4. The host gate inputs for the probe: getters for the ActionButtonMan +0x85, dist-view +0xF9 and EventMan +0xC5
   disable bytes; the player button gate `0x1403F2D30`'s inputs (read, never called, as leave_watch does), the death
   mark bit, GameDataMan boss_fight_active (as instant_leave.rs reads it).
5. What the HostDead (event 4000) Lua handler does on the host's own game now that its send at `0x1405A0353` is NOPed,
   and whether it clears anything the action button depends on.
6. From the logs: Godrick's fight flags (10002805, 10002810) on the guest at its 02:19 reload, and the order of the two
   loads (why no bar came back there).
7. The grace-list repair's read: which list it reads (`grace_repair_before`/`after`) and whether that list is the one the
   grace menu uses; one read-only comparison against the warp list the map menu shows.
8. R8, the prompt's chain: from the grace's action-button entry (the ActionButtonMan entry the grace registers, its
   +0x11/+0x12 state) through `0x1403F2D30` and the talk script's env 56 to the prompt draw: every input, which object
   holds it, and which of them a death restart can leave set.
9. R9, the death restart in a session: the go-home path with return rva `0x5a8cdd` and the death load: every store it
   makes to the inputs of R8 (set, never cleared), compared with the single-player death restart (vanilla also
   restarts a solo player at a grace and the prompt works there: whatever differs in a session is the lead, most
   likely state HostDead's handler or the session's multiplayer branch would have cleared).
10. R10, the clearers: what the map-travel load (the map menu's travel through the warp core `0x1405F8E70` that
    solo_rules and travel.rs already hook and call; `0x1405F8DD0` is the EMEVD WarpPlayer entry that also ends in it;
    or the follow's load) and the
    session end (instant_leave's teardown) reset among R8's inputs: the function or the store for each. The candidate gate is an
    input in R9's "left set" list that one of these resets.
11. R11, safety of that clearer: called on the game thread outside a load or menu, it touches only that input (no
    send, no session change, no load, no position, no save). Prologue or landmark for check-source.

## Changes

### `crates/unseamless-coop/src/boss_rules.rs`

- New `WIPE_OWED: Mutex<Option<WipeOwed>>` (blocks, boss handles, set time, why); set on a guest by decision 1's three
  sources (the notice only per decision 9); on the host its own "wipe here" (decision 9's two sources) is kept in the
  same record for `gate_go_home`. Cleared at the next load end + 15 s, or at session end.
- `pub(crate) fn wipe_owed() -> Option<WipeOwed>`, `pub(crate) fn wiped_here() -> bool` (the host's own wipe, read by
  solo_rules' `gate_go_home`).
- The load-end guard in `frame` (armed 15 s at each own load end on a guest in a session): a filled bar slot with
  `WIPE_OWED` -> end the fight (`log_fight_edge` off) and call the bar-off (research 2); not available -> one line,
  nothing written. A filled slot without `WIPE_OWED` -> the log-only line now and its 5 s follow-up (decision 3).
- `alive_by_copy_or_place()` (decision 7), used by `gate_start`, `early_frame`'s missing counter and release, and
  `spectate_early`'s target (with the copy-at-status-4 fallback and the no-copy line).
- `gate_start`: each early exit writes one reason line (first 10 a session per reason): not armed, not in a session, no
  fight, no other player alive (with the copy's state and the place message's age and verdict), scripted-loss map,
  already held, switch off.
- `on_death_reset_pending(blocks)`: decision 9's guest rule.
- `death_watchdog`: passes "every other player down" to the core watchdog (below).

### `crates/unseamless-core/src/death_restart.rs`

- `stuck_due(..)` (the watchdog's verdict) takes `others_down: bool`; the limit is 20 s when true, `STUCK_AFTER` (10 s)
  otherwise.

### `crates/unseamless-core/src/wipe.rs` (new, pure)

```rust
pub enum WipeWhy { AllDownHere, HeldReleased, HostNotice }
pub fn owe_on_notice(this_dead: bool, this_held: bool, own_restart: bool) -> bool   // a living guest owes nothing
pub fn host_sends_notice(host: bool, in_session: bool, death_restart: bool, wiped_here: bool) -> bool
pub fn guard_acts(bar_filled: bool, wipe_owed: bool, armed: bool) -> bool           // the WIPE_OWED arm only
pub fn other_alive(copy_alive: bool, switch: bool, place: Option<(bool, Duration, bool)>) -> bool
                                                    // place = (alive, age, in this fight's map); fresh = within 2 s
pub enum Cam { Copy, CopyByPlace, DeathCam }
pub fn camera(copy_alive: bool, copy_present: bool, place_alive: bool) -> Cam
```

### `crates/unseamless-coop/src/respawn_target.rs`

- `pub(crate) fn fresh_place_alive(max_age: Duration, map: u32) -> Option<bool>`: the newest KIND_SPOT from a session
  member, if younger than `max_age` and in `map`'s block: its alive bit. Read only; the sender is unchanged.

### `crates/unseamless-coop/src/solo_rules.rs`

- `gate_go_home`: when `death_restart && host && in_session && boss_rules::wiped_here()`, send progress kind 51
  `KIND_DEATH_RESET` (id = the fight's first block, who = all its blocks) before `ori` (decision 9). Added, not
  replacing: the post-load "guests reset theirs" stays.
- The dead-guest reload path (`dead_guest_stays` true, "reloading at its respawn point in the host's world"): when
  `boss_rules::wipe_owed()` is set, call `flag_sync::wipe_reset(blocks)` before the reload call (switch
  `wipe_reset_first`; research 1's fallback moves the call to world_load's end hook).
- `grace_repair_before` / `grace_repair_after`: the "missing" line names the list read (its count and the first 8
  entities) and the "did not take" line the level and list count read back (research 7). No behaviour change.
- Append `WipeResetFirst` (165), `GraceGateWatch` (166), `HoldByPlace` (167), `GraceGateClear` (168) to `enum Live`;
  `LIVE_NAMES`:
  - `("wipe_reset_first", "after a wipe (everyone down in a boss fight) a guest clears the fight's temp flags before its reload and a stale bar is taken down at its load end, so no one keeps a boss bar (boss_rules.rs, flag_sync.rs, solo_rules.rs)")`
  - `("grace_gate_watch", "probe: after every own load in a session, the grace prompt's inputs near a grace (talk answers, button gate, disables, bars, death mark) for 90 s (leave_watch.rs)")`
  - `("hold_by_place", "a death in a boss fight is held, kept held and spectated when the other player's fresh place message says alive in this fight, even when this game's copy of it reads dead or stale (boss_rules.rs, respawn_target.rs)")`
  - `("grace_gate_clear", "after a death restart in a session, the grace prompt's gate that a travel load would reset is cleared the game's own way, without the load (leave_watch.rs)")` (or the reserved text if research stops it)
  `LIVE_ON` four `true`; `LIVE_FILE_STAMP` -> `"[defaults 2026-12-07l]"`.

### `crates/unseamless-coop/src/flag_sync.rs`

- New `pub(crate) fn wipe_reset(blocks: &[u32]) -> usize`: every temp flag of those blocks in the seen-temp set that
  reads on is cleared with the quiet setter (no 56 cap); returns the count.
- `follow_reset`: clears every on temp flag of the fight's block; the other blocks keep the newest-56 rule; asks to the
  host keep `TEMP_ASK_MAX`.
- The progress dispatch gains the arm `KIND_DEATH_RESET => boss_rules::on_death_reset_pending(..)` (append-only table,
  see the README).

### `crates/unseamless-coop/src/leave_watch.rs`

- `should_arm` / `arm`: also in a session, at every own load end (arm kinds `DeathLoad` when this game's last go-home
  was a death restart, `TravelLoad`, `Load`) and once at session end (`SessionEnd`); 90 s each; its own budget of 300
  lines a session, outside `TALK_LOG_MAX` (switch `grace_gate_watch`).
- The gate line (below) for graces within 10 m, on change; reads only (research 4, R8).
- The interact press: from input.rs's capture (as boss_clear_watch uses), a press within 3 m of a grace with no env 56 =
  1 within 0.5 s gives one line.
- The clear (switch `grace_gate_clear`, decision 11; built only past decision 12): in a `DeathLoad` arm, once per load,
  after the load and any cutscene have been over 1 s, when R8's named gate reads closed and the conditions of decision
  11 hold: the game's clearer (R10), byte-checked at install; then the gate line again 0.5 s later.

### `scripts/port/check-source.cjs`

- The bar-off handler's prologue (research 2), the disable-byte getters' landmarks (research 4), the gate clearer's
  prologue or store landmark (R11, if built).

### `docs/PORT-2.7.2.0.md`

- Item 130: the research answers, the wipe rule and its notice, the hold's place fallback and camera, the prompt's chain,
  the gate and its clearer (or why none was named).

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `wipe_reset_first` | 165 | on | behaviour | build 23 (the guest's reset only after the host's notice, 56-capped; no guard) |
| `grace_gate_watch` | 166 | on | probe | leave_watch as build 23 (never in a session) |
| `hold_by_place` | 167 | on | behaviour | the hold reads only this game's copy of the other player (build 23); the skip-reason lines are written anyway |
| `grace_gate_clear` | 168 | on | behaviour (research-gated) | no clear (build 23: map travel clears the prompt); the gate lines are written anyway |

Stamp: `[defaults 2026-12-07l]` (all four). Progress kind 51 `KIND_DEATH_RESET` (sent only after a wipe).

## Log lines

- `boss_rules: wipe owed - blocks [{..}] bosses [{..}] ({why: all down here|held death released|host's notice})`
- `boss_rules: death reset pending received - ignored (this player is alive)` / `... - wipe owed (this player {dead|held|
  restarting})` (guest); `solo_rules: death reset pending sent (blocks {..}; a wipe here)` (host)
- `flag_sync: wipe reset before the reload - {n} flags of blocks [{..}] cleared (no cap)` / `... not stuck ({why})`
- `flag_sync: following a world reset - ... {k} of the remaining in the fight's block`
- `boss_rules: bar slot {i} filled {ms} ms after load end ({ms} after events started): boss {h} block {b}; wipe owed
  {w}; host place alive {a} fight {f}` and, without a wipe owed, `boss_rules: ... 5 s later: host place alive {a} fight
  {f} - left as is`
- `boss_rules: stale bar after a wipe - fight ended, bar taken down by the game's bar-off` / `... bar-off not available
  ({why})`
- `boss_rules: hold skipped ({reason}; copy {none|dead|stale}, place message {age} ms ago says {alive|dead|none})` (first
  10 per reason)
- `boss_rules: held by the other player's place (copy {none|dead|stale}, place alive {age} ms ago)`
- `boss_rules: spectating the partner by its place (copy {p} reads {dead|stale})` / `boss_rules: spectate waits for the
  partner's copy (place alive {age} ms ago; no copy here) - death camera kept`
- `grace_gate: L{n} ({death restart|travel|other|session end}) grace {e} script {ptr}: env19 {} env26 {} env37 {} env38
  {} env56 {}; env+0x21 {} +0x22 {}; button gate {open|closed (why)}; disables ABM+0x85 {} view+0xF9 {} EventMan+0xC5
  {}; boss_fight_active {}; bars {} {} {}; death mark {}; named gate {open|closed|not named}`
- `grace_gate: interact pressed {d} m from grace {e}; no env 56 = 1 within 0.5 s`
- `grace_gate: {gate} closed after the death restart - cleared the game's way ({clearer}); 0.5 s later {open|closed}` /
  `grace_gate_clear: reserved, not built ({why})` (once at install)
- `solo_rules: grace {e} ... missing from this game's grace list (list {n}: {first 8})` / `... repair did not take
  (level {l}, list {n})`

## Failure paths (what the player sees)

- Research 1 says the pre-reload clear does not survive and the load-end point is not reachable: the clear logs "not
  stuck" and the guard (decision 3) is the only cure; without the bar-off the bar stays as in build 23 (until the next
  load) and the line says so.
- A fresh place message says alive but the guest is really down: the next place messages say dead (or stop), and the
  hold's existing release (every other player down or gone, HOLD_MAX) lets the host go 2-3 s later, as today.
- No copy to watch while held by the place: the host sees its own death camera (no YOU DIED) until the copy is there.
- A guest that walks in first right after a load: its bar stays (no wipe owed); only the log-only line is written.
- The gate is not named (or the clearer is unsafe): the host's prompt stays missing after such a death; the owner
  travels by the map as tonight (owner decision 10); the lines name the gate.

## Tests

`unseamless_core::death_restart::tests`: `the_watchdog_waits_20_s_when_everyone_is_down`.

`unseamless_core::wipe::tests`
- `wipe_owed_only_when_every_other_player_is_down`; `a_guest_death_with_the_host_alive_owes_nothing`;
- `a_living_guest_ignores_the_hosts_notice`; `the_host_sends_the_notice_only_after_a_wipe`;
- `guard_acts_only_on_a_filled_slot_with_a_wipe_owed` (a peaceful host's place alone never acts);
- `the_place_message_keeps_the_hold` (copy none + fresh alive place -> held and not released after 3 s; stale or dead
  place -> released);
- `camera_falls_back_to_the_copy_by_place_then_the_death_cam`.

`boss_rules::tests`: `one_reason_line_per_reason`.

`flag_sync::tests`: `wipe_reset_has_no_cap`, `follow_reset_clears_the_whole_fight_block`.

`leave_watch::tests`: `arms_at_each_load_end_in_a_session`, `own_budget_outside_the_talk_cap`,
`the_clear_runs_once_per_death_load_only_when_closed_and_quiet` (if built).

`solo_rules::live_default_tests`: 165-168 on, stamp `[defaults 2026-12-07l]`, end pinned at 168.

## Proof from normal play (no test sheet)

- Any wipe (both die to a boss): the guest's `wipe owed` and `wipe reset before the reload` lines, then no `bar slot
  filled` line (or the guard's `stale bar ... taken down`); the owner sees no bar on the guest after it reloads.
- Any host death outside a wipe while the guest lives: no `death reset pending sent`, or the guest's `ignored (this
  player is alive)`.
- Any host death in a fight while the guest fights on: a hold line (by the copy or by the place), never a silent skip,
  no release 3 s later while the place says alive; the host spectates (or the `spectate waits` line names why not).
- Any death restart at a grace in a session: with the fix built, the `cleared the game's way ... open` line and a rest
  with no map travel; without it, the `grace_gate` lines name which input is closed and the interact-press line shows
  the owner tried.
- After every load: the repair lines name the list they read.

## Still unknown

- The host's prompt gate, until R8-R11 or the probe name it; what the NOPed HostDead handler leaves undone on the host.
- Why the Godrick 02:19 wipe brought no bar back (death order or load timing; research 6).
- Whether the buffered 0x0e events 4006/4200 the guest reads at its load end play any part.
- Why the grace-list repair never takes (research 7 and its lines).
- Which test of `partner_alive()` failed at H 02:20:27 (the new skip line names the copy's state).

## Implementation notes

Built 2026-12-07 in a parallel copy; NOT run in game. Research answers: docs/PORT-2.7.2.0.md item 130.

- Switch numbers follow the tree, not this spec: the copy's table ended at `rejoin_retry` 157, so `wipe_reset_first`
  158, `grace_gate_watch` 159, `hold_by_place` 160, `grace_gate_clear` 161, stamp `[defaults 2026-12-07h]`; the end
  test is `wipe_and_grace_switches_end_the_table` (adjacency + end pin), and `rejoin_retry_ends_the_table` keeps only
  its own index.
- Stop rule 12 applied because R9-R11 were NOT done (not because they found nothing): R9's stores and R10's resets were
  not traced input by input, and R8's "which inputs can a death restart leave set" is open. `grace_gate_clear` is
  reserved (text "reserved: not built in build 24 (see PORT item 130)", on, one install line); no clear and no
  `the_clear_runs_once_per_death_load_only_when_closed_and_quiet` test. R5 is partial (the review pass traced the NOPed
  call: a packet to the guests plus, when the manager's +0x73 is set, a local 0x0E record; whether the host reads that
  record back is not traced). R7's comparison with the map menu's warp list was not done.
- `gate_start` has no "no fight" exit in the code (any death in a session with another player alive is held, build 23),
  so none was added. The reason lines cover switch off, not armed, a guest's own story move, not in a session, no other
  player alive and the scripted-loss map; an existing hold and the release path (After::Normal / Quiet) are not skips
  and write none. One line per reason per own-death sequence (the first step is polled every frame), 10 a session.
- The place test compares areas (`block >> 24`, as boss_rules' bars do), not the exact block, and the place counts only
  while a fight is recent (the switch's text: a death in a boss fight); a field death keeps build 23's copy-only rule.
  "This fight's map" is the fight's bar handles' block, else this player's own block.
- Added read-only helpers outside the spec's list: `respawn_target::newest_place` (the lines' age and alive),
  `draw_watch::events_started` (the guard line's "after events started", from draw_watch's first watched instruction
  after the load; "events not started as far as draw_watch saw" otherwise), `solo_rules::last_load_kind` with a
  `TRAVEL_LOAD` mark in `gate_warp_core` (leave_watch's arm kinds), and the talk hook (`log_talk_env`) passes env 19,
  26, 37, 38, 56 to `leave_watch::on_gate_talk` while a gate arm runs.
- Research 1's fallback runs in boss_rules' frame at the first own load end after the wipe (not world_load's hook): it
  re-clears only the ids cleared before the reload that read on again and that the other game did not set since; a
  wipe owed only after the reload began (the notice came during the load) is reset there, keeping what the other game
  set since the wipe.
- Kind 51's `who` is the blocks in hex with no sender name (a build 23 peer's unknown-kind warn prints it).
- The guard ends the fight by dropping `FIGHT_ON` / `LAST_FIGHT` with its own line (not `log_fight_edge`, whose text
  would read "no boss bar for 15 s"), sends the place on the next tick, calls only the bar-off `0x1405ED570` (not the
  EMEVD case's following `0x1405ED350`, whose role is unknown), at most 3 times a load.
- `follow_reset`'s fight blocks are the wipe's and the last fight's bar bosses' blocks; the 3 s keep rule applies to
  them too. The clears use flag_sync's quiet temp write (the reset watch does not log them).
- Temp flags belong to a block by number: legacy `AABB####`, open world `10XXZZ####`; other areas match nothing.
- The gate line leaves out the player's distance (it would change every report).

Review fixes (2026-12-07, after the implementer's pass; NOT run in game; PORT item 130 "Review fixes"):

- A wipe noted by this game itself ("all down here") needs the others SEEN down (every other copy at entry status 4
  reading dead, or a fresh place saying dead); a missing or rebuilding copy with no fresh place is unknown, one "no
  wipe noted" line a load (`wipe::wipe_here`'s `down_seen`; test `a_missing_copy_is_not_a_wipe`).
- Deviation from decision 1, for decision 5: a guest ACTS on a wipe (the reset before its reload, the load-end check,
  the guard, a followed reset's whole block) only once the host's kind 51 notice confirmed it (`WipeOwed.confirmed`,
  `wipe::guest_acts`, `boss_rules::wipe_to_act_on`). Its own "all down here" / "held death released" are noted and
  logged, and the reload line says "not done (... not confirmed by the host's notice yet)". A notice up to 10 s after
  the guest's own death-restart load ended still counts (`NOTICE_AFTER_RESTART`; the host died first and went home
  after the guest's reload); the load-end check then runs on the frame it is confirmed, and fills the guard saw before
  the confirmation are judged again by their own fill time. A build 23 host sends no notice: such a guest acts on
  nothing (build 23).
- The guard acts only on the wiped fight's bar (one of its bosses or a boss of its blocks), filled within 5 s of the
  load's events starting (`wipe::GUARD_STALE`; 8 s after the load end when draw_watch saw no start), and not while the
  host's place since the load end says it fights. A guest back through the fog keeps its bar (test
  `the_guard_leaves_a_real_retry_alone`). Each fill line ends with the guard's verdict.
- Bar-off not available: nothing is written (fight state untouched), one line.
- `reset_fight_blocks` is only a confirmed wipe's blocks while owed; `FIGHT_BOSSES` (never cleared) is no longer used.
- Deviation from decision 7 (safety): the camera never follows a copy that reads dead; the death camera stays with one
  line naming the copy it would have followed, until a copy reads alive. Not charted whether the game clears
  WorldChrManDbg +0xB8 before freeing a remote PlayerIns.
- Line caps of this spec are per session (reset at each session's start); "not armed" reads "the death sequence's
  first step is not hooked".
- The interact press is the game's own Event Action through the player's bindings (`travel::use_button_down`, now
  `pub(crate)`; default E / pad Y). The gate line adds the button player (camera override or this player) and says
  "nearest-candidate check not read" (the region system's per-category candidate is not read yet; test
  `the_gate_line_names_the_button_player`).
- Not changed: the switch numbers and stamp (158-161, `[defaults 2026-12-07h]`) follow this copy as the task asks; the
  merge renumbers them to 165-168 / `[defaults 2026-12-07l]` and moves the end pin.

**Merged into build 24 (2026-12-07):** `wipe_reset_first` 165, `grace_gate_watch` 166, `hold_by_place` 167,
`grace_gate_clear` 168 (reserved), stamp `[defaults 2026-12-07l]`; `wipe_and_grace_switches_end_the_table` pins
adjacency to `guest_in_battle` and 168. Progress kind 51 is distinct from every other kind in the build (48-61). The
table's end (184 entries) and the final stamp `[defaults 2026-12-07u]` are pinned by the combat batch's
`parry_claim_watch_sits_after_smooth_enemy`; gates run on the merged tree (PORT item 130).

**Cross review of build 24 (2026-12-07):** the gate lines' budget is per arm now (spec 11's per-load rule):
`GATE_ARM_LINES` 80 an arm (one own load end, or the session's end; the arm's `armed` line included, its `arm is
over` line outside it so every arm still ends visibly), one cap line `grace_gate: 80 lines in this arm; no more until
the next arm (its end line still comes)`, under a session safety cap `GATE_SESSION_LINES` 2000 (was 300 a session in
all) and the run's 3000. Every load spends its 2 lines even far from a grace, so the 300 ran out after a few dozen
grace-side loads and the late wipes of a long session (the host's missing prompt after a death restart, the case this
probe exists for) were lost. Test `leave_watch::tests::own_budget_outside_the_talk_cap` (per arm, the 22nd full arm
still logs, the session cap holds).
