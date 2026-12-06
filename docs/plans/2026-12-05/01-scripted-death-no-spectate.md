# 01 - The scripted Grafted Scion death: the guest no longer spectates until a rest

Date: 2026-12-05. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live** (a session log), **static** (read in the code
or, read-only, in the game executable) or **inferred**.
Logs used: build 19 host `run/unseamless-coop/logs/unseamless_coop-1796496556-17296.log`, build 19 guest
`unseamless_coop-1796496769-23168.log` (the Partner folder of 2026-12-05 under `dist/session-logs/`), and the
build 16 logs of test 3 for comparison. The guest's clock runs about 0.3 s ahead of the host's.

Sources: the P1 judge's diagnosis and design (two investigators, one judge), corrected by a read-only static study
of the boss bar slots, the character lookup and the death flag (2026-12-05).

## Goal

- After the Grafted Scion's scripted loss, a guest who died in that fight comes back next to the host by itself,
  quietly (no YOU DIED), once the host's cutscene and fight are over. Nobody has to rest at a grace.
- A real boss phase change still keeps a dead player spectating until the boss dies or someone rests (owner rule
  of 2026-12-03).
- A quiet release never starts while this game's own cutscene plays.
- A dead player is never sent to the others as "alive" in a place or move message.
- A living player whose game is not holding a death never keeps the spectate camera override (it moves the
  door prompts to the followed character, see 04).

## What is true today

What happened in build 19 (live)
- Guest 18:55:09.82 "boss_rules: died with another player alive — holding the death sequence (no YOU DIED) in a
  boss fight". The host never died: its HP stopped at 1 (the guest's spectate HUD read HP 1 / 455 from
  18:55:43.89 to 18:55:58.93; the host log has no death line).
- Guest 18:56:03.57 "this player's map changed while held, inside the living player's boss fight (a phase
  change) — still spectating". The map-change release was refused by `in_fight`.
- Host 18:56:12.53 "follow_host: a cutscene moved this player without a load: block 0xa010000 -> 0x12000000 ...
  inside a boss fight (a phase change): the others are only told".
- Guest 18:56:13.01 "follow_host: that move was inside a boss fight — the dead keep spectating, nobody is warped".
  `on_moved` returned before `trip_started`, so the trip release could never fire.
- Host 18:56:50.57 "world reset — the host rested"; guest 18:56:51.79 "a living player rested at a grace — the
  death sequence runs (YOU DIED, the usual respawn; held 102 s)"; the guest reloaded at the host's place in
  0x12000000 at 18:56:59.92.
- Test 3 (build 16) failed the same way (held 68 s). There the guest's dead body stayed in m10_01_00_00 the whole
  time, so only the trip release could ever have freed it. The fix must not rely on the map-change path alone.
- Test 2 (build ae07bf3): the host reached 0 HP, the fight mark dropped, and the quiet map-change release fired
  while the guest's own cutscene still played (state 0x401). The map-change path has no cutscene check today.

Why the fight mark stayed on (static)
- `boss_rules::frame` keeps `FIGHT_ON` fresh while `boss_bar_shown()` is true (any of the 3 bar slots at
  CSFeMan `+0x5BF0 + slot*0x20`, handle at `+8`, not `u64::MAX`) or while a cutscene plays within 15 s of the last
  refresh. It drops it only when this player's HP reaches 0. `fight_on()` then stays true for 15 s more.
- static (2.7.2.0): a bar slot is set only by the event instruction "display boss health bar, on" (dispatcher
  call at `0x14056D9A7`, writer `0x1405F58B0`). One slot is emptied only by the same instruction with "off"
  (`0x14056D9B1` -> `0x1405ED570`). All three are emptied only by `0x14076EAE0`, reached from the multiplay
  map-event steps of a boss clear or a phantom leave (via `0x140592D90`) and from world setup (via `0x140593860`,
  most likely every load). The HUD loop `0x140771C10` never writes a slot's handle: a handle that no longer
  resolves only makes it draw an empty bar. So after the Scion's scripted loss, unless the Chapel's script hid the
  bar, the slot keeps the Scion's handle until the next load, and `boss_bar_shown()` stays true in the Stranded
  Graveyard.
- inferred (by elimination, no line logs the slots): this is why the host's spots still said `fight=1` from about
  18:56:26 (when the cutscene clause ran out) to the rest at 18:56:50. The guest's own block read m18 every
  second and the host's messages were fresh, so nothing else in `early_frame` kept the hold.
- The comment above `FIGHT_ON` assumes the Scion kills the world owner. Live, it did not (HP 1), in test 3 and in
  build 19.

The boss's map (static)
- The slot's u64 at `+8` is the boss's FieldInsHandle: the low dword is the selector (`0xFFFFFFFF` = empty; top
  nibble 1 = a character), the high dword is the map block whose character set holds the boss. The game's own
  lookup `0x140508CD0(WorldChrMan, &handle)` is keyed on exactly that block (helper `0x1401D2F70` reads it; area
  byte `block >> 24` picks the area's set at `WorldChrMan+0x10DC8`). So the high dword names the boss's map without
  any dereference, even when the boss no longer resolves. Expected for the Scion: `0x0A010000`.
- A high dword of 0 or `0xFFFFFFFF` means a character in a global set (horse handles in this run read
  `0xffffffff...`). Such a boss has no map block.
- `ChrIns+0x30` (`block_id`, read by horse_watch) follows the main player across a no-load move (the guest's
  presence lines read m18 after the cutscene). Who writes it for enemies is not settled. It is not used for the
  rule, only logged next to the handle's block.
- The lookup is safe per frame on the game thread: no lock, no allocation, no write in the code read; the game
  calls it from 266 sites, its own HUD loop 3 times a frame for these very slots, and horse_watch already calls it
  every frame in sessions (live, no fault). It needs a non-null WorldChrMan (the block path reads
  `WorldChrMan+0x10ED8` without a null check) and a pointer to a local copy of the handle. horse_watch's 9-byte
  guard (`LOOKUP_PROLOGUE`) also pins the callee `0x140508BF0` through its rel32.

The dead guest sent as alive (live + static)
- `follow_host::live_place()` and `grace_watch::own_spot()` treat a player as alive when `death_flag` (ChrIns
  `+0x1C5` bit 7) is clear. Live: the held guest logged "a cutscene moved this player ... — the others follow" at
  18:56:13.44, which `live_place` only allows with the flag clear, at 0 HP. The host took it as a living move
  (18:56:13.33) and started a trip for it.
- static: the bit is set only by the kill helpers `0x1403EE730` (which also sets HP 0) and `0x1403F91D0` (debug
  kill-all). It is cleared with HP unchanged by the per-character death handler `0x1403F8550` while a
  per-character state bit is on, and cleared with HP refilled by every revive or place path (ChrIns vtable slots
  180/181, `0x1403FCC60`). The mod's hold writes nothing there. The judges' first reading ("the hold leaves the
  flag clear") does not hold; game code cleared it, most likely `0x1403F8550`.
- The right test for this game's own player is HP (`solo_rules::player_alive()`, data module HP > 0 and max HP > 0),
  plus "not held and not just released by the mod". The remote-character form `max_hp <= 0 || hp > 0` would call
  an unwired own data module (max HP 0) alive, so it is not used here.

The camera override (static, from the door research; see 04)
- `0x140509040` ("who is the player" for the door prompt finder) returns `[[0x143D6D228]+0xB8]` when it is set,
  else this game's own player. `[0x143D6D228]` is `WorldChrManDbg` (RTTI); `+0xB8` is the camera override the mod
  writes as `cam_override_chr_ins` in `boss_rules::spectate`, `spectate_early` and `features/spectate.rs`. The
  same getter feeds the camera update `0x1403B11D0` (via `0x140B01800`).
- So while the override is set, the guest's door finder tests and ranks doors around the PARTNER's character,
  and the guest's own body never gets a door prompt. boss_rules clears it on every release (live: build 19 set
  18:55:13.83, cleared 18:56:51.79; test 3 set 00:11:31, cleared 00:12:35). Nothing clears a value left behind by
  any other path.

## Decisions

From the judge's design, kept
- A living player's boss fight counts only while a bar's boss is in this player's map, or for 15 s after a
  cutscene that began during the fight.
- A dead, held player that hears of a move inside a fight waits for that player's fight to end (trip), up to
  60 s, then today's releases apply.
- A quiet release waits for this game's own cutscene to end, on both release paths.
- A player at 0 HP is never "alive" for places and moves.
- Every new log line is written whether the switch is on or off, so off is a pure probe of today's behaviour.

Changed by the static study
1. **The boss's map comes from the slot handle's high dword**, not from `ChrIns.block_id`. It needs no
   dereference and is known even when the boss no longer resolves.
2. **Compare the area byte only** (`block >> 24`), not `mAA_BB`. The Scion case differs in the area byte
   (`0x0A` vs `0x12`). Multi-block areas (m11, m12, the DLC maps) then never read as "elsewhere" by mistake, so the
   rule keeps the fight in more cases (the safe side). Open-world tiles of one area share the byte already.
3. **A global-set boss** (handle block 0 or `0xFFFFFFFF`) counts when it resolves, as today.
4. **`LAST_FIGHT` uses the same filtered test** when the switch is on. With the raw test the stale Scion slot made
   every later death in the Stranded Graveyard read "in a boss fight" until the next load (`fight_recent()` gates
   the late hold and labels the early hold).
5. **The dead test** is `player_alive() == Some(true) && !held() && !released_from_hold()`, not the remote form.
6. **The 15 s cutscene window stays 15 s.** No known base-game phase change moves the players into another area
   block (Radagon to the Elden Beast is believed to stay in m19; low confidence, general game knowledge). The
   slot and fight lines confirm it on the first boss with phases. 20 s was offered at no real cost; not taken
   (it delays the scripted-loss guest by 5 s more).
7. **New, from the door research:** a camera guard. When this game's player is alive (HP > 0), no death is held
   and no release is pending, the camera override must be null; a value found there is cleared and logged. Its
   own switch, because it is a write in a new situation.

## Changes

Source files use CRLF and are not rustfmt-clean: match the surrounding style. A byte array for a hook or call
site is named `X_PROLOGUE` next to `X_OFFSET`, so `scripts/port/check-source.cjs` checks it.

### `crates/unseamless-coop/src/solo_rules.rs` (switches)

- Append at the END of `enum Live`, after `PadPictureProbe` (index 103): `FightNeedsBossHere` (104),
  `SpectateCameraGuard` (105). The implementer takes the next free indices if another spec landed first.
- Append to `LIVE_NAMES`:
  - `("fight_needs_boss_here", "a living player's boss fight counts only while a boss bar's boss is in its own area or for 15 s after a fight cutscene; a dead player held through a move inside a fight respawns next to that player quietly once its fight is over, never during its own cutscene; a player at 0 HP never sends its place as alive (boss_rules.rs, follow_host.rs, grace_watch.rs)")`
  - `("spectate_camera_guard", "a living player that is not held as a spectator never keeps the spectate camera override; one left behind is cleared (door prompts follow the overridden character) (boss_rules.rs)")`
- Append `const { AtomicBool::new(true) }` twice to `LIVE_ON`. Both arrays grow by 2.
- `LIVE_FILE_STAMP` from `"[defaults 2026-12-04i]"` to `"[defaults 2026-12-05a]"` (or the next free letter).
- Add `pub fn live_fight_needs_boss_here() -> bool` and `pub fn live_spectate_camera_guard() -> bool` next to
  `live_pad_picture_probe`.

### `crates/unseamless-coop/src/horse_watch.rs` (the shared lookup)

- Add `pub(crate) fn chr_by_handle(handle: u64) -> Option<usize>` built on the existing `LOOKUP_OFFSET` /
  `LOOKUP_PROLOGUE`:
  - the prologue is checked once (a `OnceLock<bool>`); a mismatch returns `None` for good and sets a public
    `lookup_ok() == false`;
  - returns `None` if the image base is unknown, `WorldChrMan` is null, or this game's main player is not active
    (a load);
  - copies `handle` to a local and passes a pointer to that local, never a pointer into CSFeMan;
  - returns the ChrIns address or `None` for 0.
- horse_watch's own frame calls it instead of its inline transmute. Same reads, same order.

### `crates/unseamless-coop/src/boss_rules.rs`

New pure functions (unit-tested):

```rust
/// What one boss bar slot means for this living player's fight.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bar { Empty, Counts, Elsewhere, Gone }

/// handle: the slot's u64 at +8; resolves: the game's lookup found the character (None: the lookup could not run);
/// own: this player's block. A bar counts only for a character that exists, in this player's area (global-set
/// characters, block 0 or u32::MAX, have no area and count when they exist).
fn bar_state(handle: u64, resolves: Option<bool>, own: Option<u32>) -> Bar
```

- selector (low dword) `0xFFFFFFFF` -> `Empty`.
- `resolves == None` (lookup unusable) -> `Counts` (today's raw test).
- block (high dword) 0 or `u32::MAX` -> `Counts` if it resolves, else `Gone`.
- `own` known and `own >> 24 != block >> 24` -> `Elsewhere` (resolved or not).
- else `Counts` if it resolves, else `Gone`.

```rust
/// FIGHT_ON's next value (today's match arms, extracted unchanged).
fn next_fight(prev: Option<Instant>, now: Instant, alive: Option<bool>, bar: bool, playing: bool) -> Option<Instant>
```

`fn boss_bar_here() -> bool`
- In a session only; outside one it returns `boss_bar_shown()` (the fight bit is only sent in sessions).
- For each slot: read the handle at `fe + BOSS_BARS + slot*0x20 + 8`; `resolves = lookup_ok().then(|| chr_by_handle(h).is_some())`;
  `bar_state(h, resolves, own_block())`.
- True when any slot is `Counts`.
- Remembers each slot's last `(handle, state)` and writes the slot line on a change (below).

`frame()`
- `let bar = if live_fight_needs_boss_here() { boss_bar_here() } else { boss_bar_shown() };` used for BOTH
  `LAST_FIGHT` and `FIGHT_ON` (the latter through `next_fight`).
- `boss_bar_here()` runs every frame in a session even with the switch off, so its slot lines are written either
  way (a pure probe). With the switch off its result is not used.
- After `FIGHT_ON` is updated, compare `fight_on()` with the last frame's value and log the edge (below).
- Then `early_frame()`, then the new `camera_guard()`, then the existing `HELD` part.

`early_frame()`
- The map-change quiet release (the `moved_since ... && place_known && !in_fight` branch) also needs
  `!crate::cutscene_watch::playing()` when `live_fight_needs_boss_here()`. The trip release already has it.
- While a death is held, every 5 s (at most 60 lines per hold), the held-state line (below). This line alone
  would have settled the 18:56:26-18:56:51 window.

`pub(crate) fn alive_for_places() -> bool`
- `crate::solo_rules::player_alive() == Some(true) && !held() && !released_from_hold()`.

`fn camera_guard()` (game thread, inside `frame`)
- Only with `live_spectate_camera_guard()`, `player_alive() == Some(true)`, `EARLY` and `HELD` both `None` (taken
  with `lock()`, not `try_lock()`: a busy lock must never read as "not held"), and `AFTER == After::Idle`.
- Read `WorldChrManDbg.cam_override_chr_ins` through `sdk::with_instance`. If it is set: write `None`
  (`with_instance_mut`), call `reset_camera(false)`, log the guard line (at most 20 per game).
- `features/spectate.rs` (spectate on death, off by default) writes the same field only while its player is dead;
  the guard only acts while HP > 0, so the two do not fight. If that feature is on and its death detection lags,
  the guard line will show it.

### `crates/unseamless-coop/src/follow_host.rs`

`on_moved`, the `spot.fight` branch, when `live_fight_needs_boss_here()`:
- `if live_respawn_near_living() { trip_started(from, spot.block) }`, then `respawn_target::record(from, spot)`;
- log the waiting line (below);
- return before `PENDING` (a living guest is still never warped during a fight).
Switch off: today's branch.

`arrived`
- Add `&& !(live_fight_needs_boss_here() && spot.fight)` to the whole condition, so `ARRIVE_ANYWAY` also waits.
  A later spot with `fight=0` (in the target block, or moved from the place before) then arrives.

`trip_state`, on expiry (`TRIP_WAIT`, 60 s)
- If the traveller's newest spot still says `fight`, log the expiry line with that reason instead of the
  generic one. Then `None` as today (the usual releases apply).

`live_place`
- With the switch on, `alive_for_places()` replaces `!death_flag()` (the `is_active()` test stays). Off: today.

### `crates/unseamless-coop/src/grace_watch.rs`

- `own_spot`: with the switch on, `alive = boss_rules::alive_for_places()` instead of `!death_flag()`. Off: today.
- Line 340 (the go-home skip's own alive test) is not changed in this spec.

### `crates/unseamless-coop/src/respawn_target.rs`

- `on_spot`: remember each sender's last `(block, alive, fight)`; log a change (below), at most 200 lines per
  game. Written with the switch on or off.

### `docs/PORT-2.7.2.0.md`

- One new item (the next free number): the bar slot writers and the HUD loop (addresses and words), the handle's
  high dword as the boss's map, the lookup's preconditions, the death flag's writers, the camera override at
  `WorldChrManDbg+0xB8` and its use by `0x140509040`.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `fight_needs_boss_here` | 104 | on | behaviour | the raw bar test for both fight marks, the fight branch in `on_moved` returns, no fight test in `arrived`, no cutscene test on the map-change path, `death_flag` alone for places. The new lines are still written. |
| `spectate_camera_guard` | 105 | on | behaviour | nothing clears a camera override left on a living player |

Stamp: `[defaults 2026-12-05a]`.

## Log lines

New, all `log::info!`:
- `boss_rules: boss bar slot {s}: handle {h:#x} (its map {block:#x}) -> {character {addr:#x}, ChrIns block {b:#x} | not found | lookup unusable}, this player in {own:#x} — {counts | its boss is in another area | its boss is gone | empty} for the fight` (on a change of `(handle, state)`; at most 100 per game).
- `boss_rules: fight on ({a boss bar of this area | a cutscene in the fight})`
- `boss_rules: fight off ({no boss bar of this area for 15 s | this player died})`
- `boss_rules: held {n} s — own block {a:#x} -> {b:#x} (moved {yes|no}), a living player's place here {yes|no}, that player in a fight {yes|no}, trip {None|Waiting|Arrived}, cutscene playing {yes|no}` (every 5 s while held, at most 60 per hold).
- `boss_rules: the character lookup does not read as expected — boss bars count as before` (once, when `lookup_ok()` is false).
- `boss_rules: cleared a stale camera override (it followed {ptr:#x}); this player is alive and not held` (at most 20).
- `follow_host: that move was inside a boss fight — a dead player waits until that player's fight is over (up to 60 s); nobody is warped`
- `follow_host: the traveller was still in a boss fight after 60 s — the usual release applies`
- `respawn_target: another player's place: block {b:#x} alive {bool} fight {bool}` (on a change per sender, at most 200).

Unchanged and still expected: `boss_rules: a living player travelled or was moved on — ... quiet respawn ...`,
`respawn_target: the guest's death reload goes to the host's place: block ...`.

## Failure paths (what the player sees)

- Lookup guard mismatch: the raw bar test, i.e. today's behaviour: the guest spectates until a rest. One line.
- The Scion's slot resolves to a character in area 0x12, or its block is 0 / `u32::MAX` and it resolves: the
  fight stays on, the trip waits 60 s, then today's rest release. The slot line and the expiry line show it.
- The host's fight drops but its spots stop arriving: the trip waits 60 s, then today's releases.
- The guest's own cutscene still plays: the release waits until it ends.
- A real phase change into another area whose new bar takes more than 15 s after the cutscene to appear: the
  fight drops for a moment and a dead guest would respawn quietly mid-fight. A bet (Decision 6); the fight-off
  line and the slot lines would show it.
- An older host build: no fight drop; the guest waits 60 s, then today's behaviour. The build warning names it.
- Camera guard on a frame where a hold is about to start: it never runs then (it needs HP > 0, and a hold starts
  only at HP 0).

## Tests

`boss_rules::tests`
- `a_boss_counts_only_in_this_players_area` (`bar_state`):
  - handle `0x0A010000_1xxxxxxx`, resolves, own `0x12000000` -> `Elsewhere`;
  - the same, not resolving -> `Elsewhere`;
  - own `0x0A010000`, resolves -> `Counts`; not resolving -> `Gone`;
  - own `0x0B000000` vs boss `0x0B050000` (same area, other block) -> `Counts`;
  - open world `0x3C2A2400` vs `0x3C2B2400` -> `Counts`;
  - selector `0xFFFFFFFF` -> `Empty`; `u64::MAX` -> `Empty`;
  - block `0xFFFFFFFF` resolves -> `Counts`, not -> `Gone`; block 0 the same;
  - `resolves == None` -> `Counts`; `own == None`, resolves -> `Counts`.
- `a_fight_ends_15_s_after_its_cutscene_without_a_boss_here` (`next_fight`):
  - the Scion timeline: playing until t0, no bar after -> `Some` while `t - last <= 15 s`, then the value stops
    being refreshed (and `fight_on` reads false 15 s after t0);
  - a phase change: a bar here again at t0 + 10 s -> refreshed;
  - death -> `None`.
- `a_living_player_is_alive_for_places_only_with_hp` (pure helper taking `(player_alive, held, released)`).

`follow_host::tests`
- `a_trip_inside_a_fight_arrives_once_the_fight_is_over`: a fight spot in the target block is not an arrival; a
  later non-fight spot is; `ARRIVE_ANYWAY` with fight is not. (The switch is read through a parameter of a pure
  `arrived_with(switch, ...)` so the test does not touch the global.)

`solo_rules::live_default_tests`
- `the_new_switches_sit_at_their_own_names`: `LIVE_NAMES[Live::FightNeedsBossHere as usize].0 == "fight_needs_boss_here"`, same for `spectate_camera_guard`.
- `only_the_switches_that_say_they_start_off_are_off` passes unchanged.

## One-run proof

Before any game run: `node scripts/port/check-source.cjs "<eldenring.exe>"` exits 0 and lists `LOOKUP_PROLOGUE`
as `matches`.

Scene: the Chapel of Anticipation, two new characters. The guest dies first to the Grafted Scion. The host does
NOT rest for 60 s after reaching the Stranded Graveyard. Both note the clock when the guest reappears.

Host log, in order:
1. `follow_host: a cutscene moved this player without a load: block 0xa010000 -> 0x12000000 ... inside a boss fight`;
2. `boss_rules: boss bar slot 0: handle ... (its map 0xa010000) -> ... this player in 0x12000000 — its boss is in another area` (or `... is gone`);
3. `boss_rules: fight off (no boss bar of this area for 15 s)` about 15 s after the host's last `cutscene: manager state 0x0`.

Guest log, in this order, all before any host `world reset — the host rested`:
1. `follow_host: that move was inside a boss fight — a dead player waits until that player's fight is over`;
2. `respawn_target: another player's place: block 0x12000000 alive true fight false`;
3. `boss_rules: a living player travelled or was moved on — ... quiet respawn, no YOU DIED ...`;
4. `respawn_target: the guest's death reload goes to the host's place: block 0x12000000`;
5. the session change protocol WaitReentryToMap -> Ingame.

Also: no `a cutscene moved this player ... the others follow` line from the dead guest, and no host `another
player was moved without a load` line for it. No `cleared a stale camera override` line is expected; one would
mean a path left the override set (and would explain a missing door prompt there).

Disproven by: a host slot line that resolves in area 0x12, no `fight off` line, or the guest's `held {n} s` lines
showing `that player in a fight yes` past 60 s. Each names the blocker.

The same run's later deaths (if any) in the Stranded Graveyard log `died with another player alive — holding the
death sequence (no YOU DIED)` without "in a boss fight" (Decision 4).

## Not doing / still unknown

Not doing
- No list of boss or map ids. The rule is general (the bar's boss in this player's area).
- No message to the waiting guest (owner: the host's script moves are quiet for the guest).
- No change to which deaths count (the guest's Scion death keeps its death debuff and leaves its runes; owner
  decision in the README).
- No change to `grace_watch` line 340 or to `features/spectate.rs`.

Still unknown (each has its line above)
- The Scion's slot in m18: its handle, whether it resolves, and which block. The slot line answers it.
- Whether the Chapel's script hides the bar at the scripted loss (then the cause is something else, and the held
  lines name it).
- Whether any boss phase change moves the players into another area without a load, and how soon the new phase's
  bar appears after the cutscene (only the event scripts know; not readable here).
- Why the dead guest's body was carried to m18 in build 19 but stayed in m10_01 in test 3.
- Why the world owner's HP floors at 1 in the Scion fight (test 2 reached 0). The fix does not depend on it.
- Which game path cleared the held guest's death flag (most likely `0x1403F8550` under its state bit). The fix no
  longer reads the flag for this.

## Implementation notes

Built 2026-12-05 (NOT run in a game). Switches at indices 104 and 105 as planned, stamp `[defaults 2026-12-05a]`.
Snapshot of `crates/` and `scripts/` before the change: the implementer's scratchpad `impl/snap5-spectate/`.
Where the code's facts differed from the spec, or something was added:

1. **The lookup during a load.** `chr_by_handle` returns `None` both for "not found" and for "cannot run" (a load:
   the main player not active). So that a load never reads as "its boss is gone", `horse_watch::lookup_ready()`
   was added. `bar_state` takes a `Lookup` (`Found`, `Missing`, `Later`, `Unusable`) instead of `Option<bool>`;
   see note 10 for how `Later` is handled (review fix).
2. **horse_watch keeps its own guards.** Its frame now uses the shared call on a copy of the handle (`lookup_in`)
   and `lookup_ok()` (checked once instead of every frame), but not `chr_by_handle`'s main-player-active test, so
   what it logs during loads is unchanged. Before, it passed a pointer into PlayerGameData +0x950; now it reads that
   u64 first and passes a local copy.
3. **Added: a traveller that is down ends the trip** (switch on). The fight branch of `on_moved` now starts a trip,
   and while a trip waits `partner_missing_since` is reset each frame. A wipe right after a real phase change's move
   would then have held "every other player is down" back for the whole 60 s (today: 3 s). `trip_state` ends the
   trip when the traveller's place received after the trip began says `alive 0` (respawn_target sends that only at
   0 HP). Line: `follow_host: the traveller is down — the usual release applies`. Test
   `a_traveller_down_after_its_trip_ends_the_wait`.
4. **Line texts.** An empty slot's line says `no character` (the lookup is skipped for it). With the switch off the
   fight lines say `a boss bar` / `no boss bar for 15 s` (the raw test is in use then). The fight on/off lines are
   capped at 200 per game (the spec named no cap). The expiry line `the traveller was still in a boss fight after
   60 s` is chosen by the traveller's newest place whatever the switch says.
5. **The held-state line's "a living player's place here"** is `respawn_target::spot_in_block(own block)`, the
   guest release's own test (fresh within 3 s, not in a fight).
6. **The camera guard** takes `EARLY`, `HELD` and `AFTER` one after the other with `lock()` and drops each before the
   next (no new lock order).
7. **Extra pure helpers** so every decision is unit-tested: `fight_fresh`, `quiet_move_release`, `camera_guard_acts`,
   `alive_for_places_with` (boss_rules), `arrived_with`, `traveller_down` (follow_host). Tests:
   `boss_rules::tests` (5), `follow_host::tests::a_trip_inside_a_fight_arrives_once_the_fight_is_over`,
   `a_traveller_down_after_its_trip_ends_the_wait`, `solo_rules::live_default_tests::the_new_switches_sit_at_their_own_names`
   (by adjacency to `pad_picture_probe`).
8. **The alive test is read before the player is borrowed** in `live_place` and `own_spot` (`alive_for_places` itself
   borrows WorldChrMan through `player_alive`).
9. PORT item: docs/PORT-2.7.2.0.md item 97.
10. **Review fix (2026-12-05): a load no longer counts a stale slot of another area.** As first built, every frame
    with the lookup not ready (every load) passed "the lookup could not run" to `bar_state`, which returned `Counts`
    before the area compare. A stale slot from another area (the Scion's, high dword `0x0A010000`, with the host in
    the Stranded Graveyard `0x12000000`) then counted on load frames, and with the switch on refreshed `LAST_FIGHT`
    on each of them: a death within 15 s after a rest or travel would read "in a boss fight" and could be held,
    which Decision 4 rules out. Now the area compare comes first and needs no lookup: a slot whose block is a real
    map (not 0 or `u32::MAX`) in another area than this player's is `Elsewhere` whatever the lookup says, during a
    load included. `Lookup::Later` (a load) counts only slots of this area, global-set slots, or any slot while this
    player's block is unknown (never `Gone`). `Lookup::Unusable` (the guard did not match, all run) keeps the raw
    test for every slot, as the spec's bullet for `resolves == None` says. While the lookup is `Later` no slot line
    is written and the slots' last values are kept, so loads do not use the 100-line budget; the line text "lookup
    unusable" now means only the failed guard. Test
    `boss_rules::tests::a_load_keeps_a_stale_slot_of_another_area_out_of_the_fight`; the area test
    `a_boss_counts_only_in_this_players_area` moved to the new type. Not live-tested: whether this player's block
    (`current_block_id`) is still readable during a load is unknown; when it is not, a load keeps today's raw test.
