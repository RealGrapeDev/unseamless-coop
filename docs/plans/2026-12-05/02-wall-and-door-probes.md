# 02 - Log-only probes for the white walls (P2) and the missing door prompt (P3)

Date: 2026-12-05. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs used: as in 01 (build 19 host and guest, build 16 test 3).

Sources: the P2 judge's Phase A (`draw_watch`), the P3 judge's probe (`door_watch` repair, `objact_watch`), the
logging blind spots both judges list, the static door research (2026-12-05, corrects the P3 probe), the static
wall research (2026-12-05, adds `wall_watch`), and the owner's answer about the walls (README).

Everything here only reads and logs. No probe changes what the game does. Each one has its own live switch,
default ON, and with the switch off its hooks call the original and return at once.

## Goal

One choreographed run (01's scene plus the door steps below) settles, from the logs alone:
- whether the white walls are the engine's multiplayer-only assets (`wall_watch`), and that no script draws them
  (`draw_watch` shows no line for them);
- for every door the guest tries: whether its game found the door, which character it tested, whether the press
  was refused and why, and whether the host's door use reached the guest's game (`objact_watch`, `door_watch`);
- what the Stranded Graveyard's scripts did on each game, without the blind spots that hid them in build 19
  (`script_watch`).

## Rules every probe follows (cheap, never a stall)

- No OS call per line. Pointer checks go through `door_watch::readable` (build 19: a 1-second cache of the regions
  Windows reported, 16 slots; live, the guest asked Windows 64 times in the whole session against 14204 cached
  answers). Fields of live game objects reached from a checked root are read with plain `peek`.
- No game function is called by a probe, except `flag_sync::read_flag` where named (the same call flag_sync makes
  every frame on the game thread).
- No lock held across a call into the game. Shared tables use `try_lock`; a busy lock logs nothing for that call.
- Formatting happens only for a line that will be written. Every probe has a per-session line cap, and a cap line
  says when it is reached.
- Hooks are byte-checked before install (`X_PROLOGUE` arrays, so `check-source.cjs` checks them); a mismatch
  logs `<probe>: <name> not hooked (the code differs at <addr>)` once and installs nothing for that site.
- Every hook body runs inside `catch_unwind`.

## Lining the two games up

Each game counts its own loads (`world_load::seq()`), so the numbers differ between the two logs. Two changes make
them line up:
- Every probe line carries `L{seq}` (this game's load number at that moment).
- `show_players` sends its "finished loading" word (`KIND_LOADED`) with `id = world_load::seq()` instead of 0.
  The receiver ignores the id today, so older builds are unaffected.
- A sync line on each game, written by `show_players` (no switch: two lines per load):
  - at this game's own load end: `probe sync: this game finished load L{seq} ({t:.1} s into the session)`;
  - when the partner's word arrives: `probe sync: L{seq} here; the partner finished its load L{id}` (`L?` when an
    older build sent 0).
- "Into the session" is the time since `boss_rules::in_session_now()` turned true on this game.

A scratch script (not in the repo) can then pair host `L4` with guest `L2`, and so on.

## Live switches

Appended at the END of `enum Live` after 01's two (the implementer takes the next free indices):

| name | index | default | description text |
| --- | --- | --- | --- |
| `draw_watch` | 106 | on | log only: every asset show/hide, asset effect, map part and ObjAct state the world's scripts run (bank 2005/2006/2012 handlers; draw_watch.rs) |
| `objact_watch` | 107 | on | log only: why an ObjAct door, lever or chest shows or refuses its prompt on this game, and whether the other game's door use arrived (finder 0x1405C1080, reach 0x1405B98B0, press 0x1405BBC20, uses 0x1405C04A0 / 0x1405C05D0; objact_watch.rs) |
| `door_watch` | 108 | on | log only: the script door and lever prompts (action-button regions): region edges, verdict changes and a per-load summary (door_watch.rs) |
| `wall_watch` | 109 | on | log only: the multiplayer-only wall assets: the asset manager's multiplay mode, per loaded block, and this player's multiplayer-forbidden flag (wall_watch.rs) |
| `script_watch` | 110 | on | log only: world conditions keyed by map block, every map's start-up scripts dumped in full, map-owner / character-type / multiplayer-state askers dumped, talk questions with a per-load budget (solo_rules.rs, door_watch.rs) |

`LIVE_FILE_STAMP` -> `"[defaults 2026-12-05b]"` (or the next free letter). Add `pub fn live_<name>() -> bool` for
each. `door_watch` had no switch until now: with it off, door_watch's hooks call the original and return (today it
always logs).

## Probe A: `draw_watch` (new `crates/unseamless-coop/src/draw_watch.rs`)

Why it is still built after the owner's answer: the white walls are most likely not script-drawn (03). This probe
confirms that (no line for the wall's entities on either game) and logs every ObjAct state change the scripts make
(2005[5]/[6]/[14]), which P3 needs, and any imp seal or boss fog question.

Install from `solo_rules.rs` next to `crate::door_watch::install(base)` (line ~249), door_watch's `install_one`
pattern (check, `hook_closure_retn`, `forget`):

| site | address | prologue (16 bytes, checked with peek.cjs on 2026-12-05) |
| --- | --- | --- |
| bank 2005 handler | `0x140572360` | `48 8B C4 55 56 57 41 54 41 55 41 56 41 57 48 8D` |
| bank 2006 handler | `0x140574F80` | `48 89 5C 24 10 55 56 57 48 8B EC 48 83 EC 30 49` |
| bank 2012 handler | `0x140571510` | `48 89 74 24 20 57 48 83 EC 20 49 8B 80 D0 00 00` |

Body, before calling the original (read only):
1. `ev = r8`. `event_of(ev)` (the `CSEmkEventIns` vtable check door_watch uses) gives (id, slot); block =
   `peek::<u32>(ev + 0x7C)` (the field `log_map_owner` already reads).
2. `ins = [ev+0xD0]`; `readable(ins, 0x18)`; bank `[ins]`, index `[ins+4]`, length `[ins+8]`, offset `[ins+0x10]`.
3. Arguments: `p = [ev+0xD8]`. If 0: `data = [[ev+0xC8]+8]`, `k = [data+0x78]`; `k == u64::MAX` -> no line;
   else `p = data + k + offset`. This is the handler's own choice (`0x140574F80`, resolver `0x140CE3A30`), so a
   shared common script's parameters arrive resolved. `readable(p, min(len,16))`, read as u32 values.
4. Filter `watched(bank, idx)` (pure): 2005 index 1, 2, 3 (destroy, restore, enable), 5, 6, 14 (ObjAct states);
   2006 index 1-6 (effects); 2012 index 1 (map part).
5. Dedupe key `(gen, bank, idx, id, slot, block, args)` in a `Mutex<HashSet>` with `try_lock`. Cap
   `DRAW_LOG_MAX = 4000` lines per game; one `draw_watch: log cap reached` line.
6. Line: `draw_watch: L{seq} g{gen} {bank}[{idx}] event {id} slot {slot} block {block:#x} args {a0},{a1},... (world type {GameMan+0xBCA}, lobby {lobby:?}, own chr type {t})`. Own chr type: the own party entry's `+0x98` read that session_probe uses.

Generations: `pub fn new_generation(why: &str)` bumps `GEN`, clears the dedupe set, logs
`draw_watch: L{seq} generation {n} ({why})`. Called on a change of `world_load::seq()` (checked in the hook), from
flag_sync's after-world-reset hook (`flag_sync.rs` ~2566), and at the guest's death reload (solo_rules' "the guest
died — reloading ..." site).

Cost: these handlers run only when a script executes one of those instructions (tens to a few hundred per load).
One `HashSet` insert per call; formatting only for a new key.

Tests (pure): `args_address(d8, data, data78, off)` (d8 wins; `u64::MAX` gives None; else the sum);
`watched()` accepts 2005[3], 2005[6], 2006[4], 2012[1] and refuses 2005[4], 2003[66]; a new generation re-allows a
key; the 2006[4] argument bytes `66 06 12 01 65 00 00 00 9a 4c 0c 00` format to the exact u32 values.

## Probe B: `objact_watch` (new `crates/unseamless-coop/src/objact_watch.rs`)

What the static research changed from the judge's design:
- There is no network branch in the entry update: `[0x143D7C908]` is `CSWorldNvmManager`, and `0x140C3AFE0` sets
  navmesh flags for AI pathing. No hook there, no "network branch" wording.
- `0x140509040`'s "debug getter" is `WorldChrManDbg+0xB8`, the mod's spectate camera override. The finder line
  reports it as `camera override none | own | other {ptr}`.
- The press check reads only the ObjActParam key requirement (a goods item in this game's inventory, or a
  SpEffect). A refusal there shows a failure message, so it can never cause "no prompt".
- A door use from the other game is dropped silently when the receiving game has no matching sub-manager (receiver
  loop `0x1405C4840`): a new hook logs each use that arrives.

Install next to draw_watch. Prologues checked with peek.cjs on 2026-12-05 (none contains a relative instruction in
its first 16 bytes):

| hook | address | kind | prologue |
| --- | --- | --- | --- |
| H1 finder `(man)` | `0x1405C1080` | retn (call the original, then read) | `48 8B C4 55 41 54 41 55 41 56 41 57 48 8D 68 A1` |
| H2 reach `(entry, actor)` | `0x1405B98B0` | retn | `40 55 56 57 41 56 41 57 48 81 EC 30 01 00 00 48` |
| H3 press `(entry, actor)` | `0x1405BBC20` | retn (result in al) | `48 89 5C 24 08 48 89 6C 24 18 48 89 74 24 20 57` |
| H5a local use `(man, idx, user)` | `0x1405C04A0` | jmp-back (read only) | `4C 89 44 24 18 56 57 48 83 EC 58 48 63 F2` (14 bytes) |
| H5b remote use `(sub-manager, idx, user, kind)` | `0x1405C05D0` | jmp-back (read only) | `4C 89 44 24 18 55 53 56 57 41 54 41 56 41 57 48` |

The judge's own instruction holds: never call `0x140509040` (obfuscated) or any other game function, except
`flag_sync::read_flag` for the door flag in entry lines.

Shared reads
- This game's player `P = [WorldChrMan 0x143D6D018 + 0x1E508]`. Camera override `O = [[0x143D6D228]+0xB8]`
  (`none` if 0, `own` if `O == P`, else `other {O:#x}`).
- Chr type, HP > 0, position, block: the reads session_probe and presence-probe already use.
- Entry fields (the game's own debug names, static): `+4` MyListIdx, `+8` KickEventID, `+0x48` ObjHandle, `+0x50`
  TriggerState (0 watch, 1 request, 2 reserve, 3 execute, 4 stopped), `+0x80` Kick, `+0x81` Change, `+0x82`
  SendNet, `+0x90` ObjActParam, `+0x98` state object. Param: `+0x28` ActionButtonParam id, `+4` failure message,
  `+0x21` / `+0x22` requirement types, `+0x8` bypass flag. Door state object: flag id at `+0x10`.
- The entry array `[man+0x78]`, count `[man+0x80]` (at most 2048), stride `0xE0`; one `readable(array,
  count*0xE0)` per walk.
- To confirm statically before building: that the finder's `rcx` is the same object whose `+0x10` is the
  sub-manager's enable byte (the update `0x1405C0C50` checks it before calling the finder). If not confirmed, leave
  `enable` out of the line.

H1, after the original
- Tuple: candidate `man+0x85` (u8), ABP id `man+0x8C`, `man+0x88`, `man+0x90`, enable `man+0x10`, press `man+0x84`,
  menu gate `[CSMenuMan 0x143D72840]+0x1C`, idle word `[[[P+0x190]+0x88]+0x10]+0x68`, override (as above).
- On a change of the tuple: `objact_watch: L{seq} finder: candidate {0|1} abp {id} | enable {e} menu gate {v:#x} idle word {w} camera override {none|own|other ..} (session {lobby:?}, chr type {ct}, hp>0 {a}, spectating {s}, block {b:#x}, pos (..))`. Cap 400 per session.
- Every 0.5 s (not every frame): walk the entries and log each whose state changed:
  `objact_watch: L{seq} entry {i} handle {h:#x} kick event {k} state {old_name}->{new_name} abp {id} door flag {f} = {on|off|?} kick {..} change {..} send {..}`. Cap 600 per session.
- Once per load: `objact_watch: L{seq}: {n} entries, states watch {a} request {b} reserve {c} execute {d} stopped {e}`.

H2, after the original
- Result (al). Per entry handle (a fixed 256-slot table with `try_lock`), log only when the answer changes:
  `objact_watch: L{seq} entry {h:#x} in reach {yes|no} (actor is this game's own player {yes|no}, state {name}, abp {id})`. Cap 400.

H3, after the original (rare: one call per press)
- `objact_watch: L{seq} press entry {h:#x} -> {allowed|refused} (requirement {t1}/{t2}, bypass {b}, failure msg {m}, door flag {on|off}, actor own {yes|no}, chr type {ct})`. Cap 200.
- A refusal means a missing key item or SpEffect, not multiplayer.

H5, read only
- H5a (this game uses a door): `objact_watch: L{seq} use here: entry index {idx} (sent to the others)`.
- H5b (the other game's use arrived and matched a loaded door): `objact_watch: L{seq} use from the other game applied: entry index {idx} kind {kind}`.
- Each use line carries a running count; at a load end both games log `objact_watch: L{seq} uses: {n} here, {m} from the other game`. A host use with no guest "applied" line around the same moment means the guest's game dropped it (the door was not loaded there). Cap 200 each.

H4 (second step, only if static work finds it cheap): at the candidate registration `0x1405C1D30` ->
`0x140A673D0` -> `0x140A64680`, the ActionButtonParam invalid / greyout result for the candidate's ABP id. Not in
the first build unless the row can be read without a call.

flag_sync (one line, under `objact_watch`)
- Where a peer's ObjAct flag (`KIND_OBJECT`) is applied (`flag_sync.rs` ~1437): when no local `[Object]` set of the
  same id was seen in the last 10 s, `flag_sync: object flag {id} applied without this game's own door use arriving (the door here may stay shut, and a later press would turn the flag off on both games)`. Cap 100.

Cost: H1 and the walk run per sub-manager update (a tuple compare per frame, a walk every 0.5 s). H2 runs per
entry tested (a table lookup). H3 and H5 are rare.

Tests (pure): `a_state_change_is_logged_once`, `the_entry_walk_stops_at_the_count_cap`,
`an_unchanged_finder_tuple_writes_nothing`, `state_names_follow_the_games_table` (0-4 and an unknown value),
`the_override_reads_none_own_or_other`.

## Probe C: `door_watch` repair (`crates/unseamless-coop/src/door_watch.rs`)

The P3 judge's design A, unchanged in substance. Today a key's 8 lines (`KEY_LOG_MAX`) are used up by flips
between "not reached" and "not in it", and the counts reset only when the session state flips, so a guest that
reaches a door late is never logged (live: 0 "player in it" and 0 "verdict 1" lines on both games in build 19 and
test 3).

- Per key `(id, slot, abp, entity)` keep `{in_region, verdict, asked, reached, in_frames, verdict1_frames, epoch,
  in_since, lines}`. Region 0 ("not reached") and 1 ("not in it") fold into "out"; that flip is no longer a change.
- `epoch` = `world_load::seq()` plus a bump on every `boss_rules::spectating()` edge. On an epoch change: write the
  summary, clear the per-key `lines` and counters.
- Lines, per key at most 32 per epoch, 1500 per session (apart from the old `LOG_MAX` 3000):
  - `door_watch: L{seq} in region: event {id} slot {slot} button {abp} entity {entity}: verdict {v} (session {lobby:?}, chr type {ct}, hp>0 {a}, spectating {yes|no}, block {b:#x}, pos (..))`
  - `door_watch: L{seq} left region: event ... after {s:.1} s; verdict 1 seen {yes|no}`
  - `door_watch: L{seq} verdict {0->1|1->0}: event ...` (written whatever the cap)
  - `door_watch: L{seq} summary: {k} keys asked; {id}/{entity}: asked {a} reached {r} in {i} v1 {v}; ...` (up to 40 entries, `reached == 0` first)
- Remove the global `KEY_QUIET` line. `dump_event` stays (script_watch extends it).
- Chr type, HP, position from `[WorldChrMan+0x1E508]`, through `readable()`.
- A failed read prints `chr type ?` / `pos ?`. The hook still calls the original first.

Tests (pure `fn edge(prev: KeyState, region: u8, verdict: u8) -> Option<Edge>`):
`a_flip_between_not_reached_and_not_in_it_is_no_change`, `entering_the_region_is_logged_even_after_the_cap`,
`a_verdict_change_is_always_logged`, `a_new_load_starts_the_counts_over`.

## Probe D: `wall_watch` (new `crates/unseamless-coop/src/wall_watch.rs`)

This is the probe 03's fix is proven by. Static (2.7.2.0, wall research): the geometry manager `CSWorldGeomManImp`
(instance pointer at `0x143D70C38`) recomputes a multiplay mode byte at `+0x194` every update (`0x1406D8560`);
each block copies it to `+0x18E`; an asset whose geometry param row has `isCreateMultiPlayOnly` carries `1` at
`+0x19C` and is enabled only while its block's mode is 1.

Per frame, from `features/session_actions.rs` `module_ticks` (game thread):
- `m = [[base+0x3D70C38]]+0x194` (one byte; skip if the manager pointer is below `0x10000`).
- On a change of `m`: `wall_watch: L{seq} multiplay mode {old} -> {new} (players {count}, lobby {lobby:?}, protocol {p}, live switch no_multiplay_walls {on|off})`. Cap 200.
- The local player's `+0x1CA` bit `0x04` (the multiplayer-forbidden-region flag set by `0x1403FBF00`): on a change,
  `wall_watch: L{seq} this player's multiplayer-forbidden flag {0|1} at block {b:#x} pos (..)`. Cap 200. Its effect is
  unread; the line shows whether crossing an old boundary sets it.

On every change of `m` to 1, and once per load end (at most once per 2 s):
- Walk the manager's block map (an MSVC map whose head node is at `manager+0x20`; in-order walk through left
  `+0`, parent `+8`, right `+0x10`, is-nil byte `+0x19`; the value at `node+0x28` is the block). At most 64 blocks.
- Per block: mode `+0x18E`; asset pointers in `[+0x3B0, +0x3B8)` (at most 4096, one `readable` per array); count
  assets with `+0x19C == 1` and list up to 8 of their geometry ids (`+0x28 % 1_000_000`, printed as `AEG{nnn}_{nnn}`).
- Line per block with at least one such asset: `wall_watch: L{seq} block {key} mode {b}: {n} multiplayer-only asset(s): AEG..., AEG...`. Cap 300 per session.
- To confirm statically before building: the node's key field (the block id) and the value offset. If the key is
  not confirmed, print the block object's address instead of `{key}`. If the walk cannot be confirmed at all, ship
  the mode line and the flag line alone.

Cost: one byte read per frame; the walk only on a mode change or a load end.

Tests (pure): `a_mode_change_is_logged_once`, `the_block_walk_stops_at_64_blocks_and_4096_assets` (over a fake
memory map), `a_geometry_id_prints_as_an_aeg_name` (`99_500` -> `AEG099_500`).

## Probe E: `script_watch` (the blind spots)

Each item below changes only what is logged. With `script_watch` off, today's logging stands.

1. **Condition lines per map block** (`solo_rules.rs log_condition`). The key gains the asking event's block:
   `key = (kind, id<<32 ^ slot<<16 ^ operands ^ (block as u64) << 40)` with `block = peek::<u32>(event+0x7C)` when
   `event_of` succeeds; the line prints `block {b:#x}`. The m18 copies of shared common scripts then get their own
   lines (build 19's m18 load added about 100 lines, well inside `CONDITION_LOG_MAX` 8000).
2. **Every map's start-up scripts in full** (`door_watch.rs dump_event`). For ids 0 and 50, `DUMPED` is keyed by
   `(id, block)` and the instruction count limit is 600 (`DUMP_MAX` stays the number of dumps). Other ids keep 80.
   Shared common scripts (id >= 90000000) are dumped once per id, as today. Build 19 cut m18's event 0 at
   instruction 79 and never dumped it on the host.
3. **Map-owner, character-type and multiplayer-state askers** are dumped too: `dump_world_script` is called from
   `log_map_owner`, `gate_chr_type` and `gate_multiplay_state` (90005680, 9005811, 9005813 were never dumped).
4. **Talk questions with a per-load budget** (`log_talk_env`). Build 19 used the whole 1500-line budget by
   18:56:28 (host) and 18:56:27 (guest), 1373 / 1488 of them env 15 at about 120 lines/s, so nothing from the
   Stranded Graveyard was logged. New rule: a `(script, env, answer)` is logged only the first time it is seen in a
   load (a small `HashSet` cleared when `world_load::seq()` changes); at most 300 talk lines per load; one cap line
   per load. `TALK_LOG_MAX` stays the session ceiling.

Dumps go through `readable()` (cached); a dump is one `readable` per range, not per instruction (build 19's fix).

Tests: `the_condition_key_differs_by_block` (pure key fn), `a_start_up_script_is_dumped_once_per_block`
(pure keying fn), `a_talk_answer_is_logged_once_per_load` (pure dedupe struct).

## What each line will settle (decision table)

| line seen | means | next step |
| --- | --- | --- |
| `wall_watch: multiplay mode 0 -> 1` at the guest's arrival on both games, then `block ...: n multiplayer-only asset(s)` naming the doorway | the walls are the engine's multiplayer-only assets (03's premise) | 03's fix; its mode line stays 0 |
| no `draw_watch` line for the wall's asset ids on either game | the walls are not script-drawn | Phase B of the P2 judge (wall parity) is not built |
| `objact_watch: entry ... in reach yes (actor ... own yes)` and a `press ... refused` line | a key requirement (item or SpEffect) | not multiplayer; tell the owner |
| `finder inputs: ... camera override other` while alive (hp>0 true) | a stale spectate override (01's guard should have cleared it) | 01 |
| `finder inputs: menu gate != 0` or a non-zero idle word while the guest stands at the door (a value is logged once it held 1 s, note 14) | a stale menu or state | find where it is set (04, D3) |
| a host `use here` with no guest `use from the other game applied`, then the flag_sync "applied without" line at the door the guest stands at | the door's use was dropped on the guest (not loaded there) | 04, D4 |
| `door_watch: in region ... verdict 0` with `reached > 0`, guest only | an EMEVD script condition | 04, D5 |
| no `objact_watch` entry at all for the door on the guest | the door's ObjAct group or asset is not loaded there | 04, D3 / D4 |

## Test choreography (the next run)

Both PCs note the clock at each step. With 01 built:
1. Chapel of Anticipation: the host stays at its spawn. The guest walks to the exit door first, stands 5 s,
   presses the button.
2. The guest dies first to the Grafted Scion; the host does not rest for 60 s in the Stranded Graveyard (01's
   proof). Both say whether a white wall shows, and when.
3. In m18 with the guest alive: the guest goes to the first door before the host, then to one lever
   (90005620 / 18001570 or 90005570 / 18001640).
4. The host goes up the lift alone and opens the Limgrave exit while the guest waits below (the test-3 case). The
   guest then comes up and presses the exit door (this also shows whether a press on a raw-synced door turns its
   flag off on both games).
5. The host repeats step 1 at another door as the baseline.
6. Both walk through the doorway where a white wall stood (03's proof).

## One-run proof

- Boot, both games: `draw_watch: ... hooked` x3, `objact_watch: ... hooked` x5, `door_watch` hooked as today,
  no `not hooked (the code differs ...)` line. `node scripts/port/check-source.cjs "<eldenring.exe>"` lists every
  new `*_PROLOGUE` as `matches` before the run.
- Both games: a `probe sync` line at each load end and at each partner load; the L numbers pair up.
- Both games: the decision table rows above, one per step of the choreography.
- Cost: no `net: this game's frame took` line inside a probe's burst that build 19 did not have; the memory-check
  line (`door_watch: memory checks so far: ...`) still shows over 99 % cached answers.
- Disproven by: a probe line during a frame stall, or a cap line before step 4 (then the caps are too low).

## Not doing / still unknown

Not doing
- No behaviour change for doors or walls here (03 and 04).
- No call of `0x140509040`, of the asset handle resolver `0x1405E6030` or of the ActionButtonParam lookup from a
  probe.
- The asset's door-state field (`+0xBC`) is not read: reaching the asset needs the handle resolver.

Still unknown
- Whether the finder's `rcx` carries the enable byte at `+0x10` (confirm before building).
- The block map's node layout in `CSWorldGeomManImp` (key and value offsets; confirm before building).
- Whether the guest ever stands at a closed, loaded, unused door with no prompt (the run's steps 1, 3 and 4).
- The ActionButtonParam invalid / greyout flags of these doors (regulation data).

## Implementation notes

Built 2026-12-05 (build 20 batch). Nothing of it was run in a game; the gates (tests, both clippy runs, the
release build, `check-source.cjs`) passed. Where the code's facts and the spec differed, the code won:

1. Switches: `draw_watch` 106, `objact_watch` 107, `door_watch` 108, `wall_watch` 109, `script_watch` 110, all on;
   `LIVE_FILE_STAMP` `[defaults 2026-12-05b]` (01 had taken `a`). Test `the_probe_switches_sit_at_their_own_names`
   checks adjacency after `spectate_camera_guard`.
2. Static checks before building (read-only, dumpbin): the update `0x1405C0C50` tests `man+0x10` and calls the finder
   with the same `man` only when it is set, so the finder line keeps `enable` but it can only read 1. The block map:
   head `[manager+0x20]`, links and is-nil byte as written; the node's `+0x28` is the block (handed to the toggle
   `0x1406A7170`); the u32 at `+0x20` is the sort key (the lookup `0x1406D0B30`, same caller `0x1406D44F0`, same
   manager). That this key is the map block id is inferred, so the line reads `block key {k:#x} (block object
   {addr:#x})`. The asset's `+0x28` geometry id holds (the builder works on the asset's `+0x18` part). The bank
   handlers take four register arguments (the dispatcher `0x140569040` sets no stack argument).
3. `script_watch` condition key: a third key field (the block) instead of `^ (block as u64) << 40`. A shift by 40
   keeps only the block's low 24 bits, and m18's `0x12000000` would shift to 0 (the same key as m10's
   `0x0A000000`). The block and `L{seq}` are printed inside the parentheses (`(... ; block 0x12000000 L4)`), so the
   line keeps build 19's shape for the scratch parsers.
4. Talk lines under `script_watch` skip the condition change map (a per-load seen set decides) and still count in
   `TALK_LOG_MAX` and `CONDITION_LOG_MAX`; the cap line is `solo_rules: talk questions: 300 lines in load L{n}; ...`.
5. Script dumps: a header line `door_watch: event {id} dump for map block {b:#x} (L{n}): {k} of {total}
   instructions` before a start-up script's dump; the instruction lines are unchanged. The argument bytes of a dump
   are checked as one range when they lie within 64 KiB (`argument_span`), else per instruction (cached).
6. door_watch: region and edge lines have their own session cap 1500 (`LOG_MAX`); verdict lines are written whatever
   the per-key cap, under a session ceiling of 3000 (`VERDICT_LOG_MAX`, the old `LOG_MAX`) so a verdict that flips
   every frame cannot fill the log. An epoch change clears every key's state (the region state too). A key seen for
   the first time out of the region with verdict 0 writes nothing; a first verdict 1 writes `verdict 0->1`. The verdict
   line also names the region value. The script of a key is dumped the first time the key is seen (deduplicated by
   the dump table, as before). Its two hooks log `door_watch: {name} not hooked (the code differs at ..)` now.
7. objact_watch: the finder line also prints `+0x88`, `+0x90` and the press byte `+0x84`; sub-managers are tracked by
   address (at most 32). A sub-manager's first entry walk only keeps the states (logging every entry of a new
   sub-manager would use the cap at once); the per-load summary is per sub-manager (cap 100). The reach table starts
   over at every load. A press line is written once per press: the same entry and answer again within 2 s is the
   same press. The use count line is written by `objact_watch::tick` at each load end and reads `uses: {n} here, {m}
   from the other game since the last load ({N} / {M} this session)`. H4 is not built.
8. flag_sync's "applied without" line also prints the flag's value here and `L{seq}`. The `[Object]` sets are noted
   in `after_set`, which runs in a session with `flag_sync` on. The order of the game's replay and our message is not
   guaranteed: read the line together with the guest's `use from the other game applied` line.
9. wall_watch: `players` counts the characters in this game (`show_players::others_here() + 1`), not the game's own
   count (that needs a call of `0x14067B5D0`). `live switch no_multiplay_walls` prints `not built yet` until 03 is
   built: 03 must change `wall_watch::walls_switch_text` to read its switch. A walk also writes one line with the
   number of loaded blocks and their modes. The first frame writes `multiplay mode none -> {m}`.
10. draw_watch: logs in every lobby state (the host's own load before the guest joins is the baseline). The
    generation line is written only with the switch on. A load is noticed in the hook (the first watched instruction
    of the new load); `flag_sync::after_world_reset` starts a generation before its own armed check.
11. Lining up: the sync line at this game's load end is written in a session at protocol 6 (the condition of the
    send), whatever `show_players`; the partner line is written whenever the word arrives. `instant_join`'s "finished
    loading" word carries the load number too.
12. The player fields of the lines (`who_line`): HP, block and position from the SDK's main player while it is active
    (`?` otherwise), the chr type from `PlayerGameData +0x98` behind `readable`.
13. Line endings kept (new files CRLF; `solo_rules.rs` keeps its one stray CR); no new dependency; `Cargo.lock`
    unchanged.
14. Review fixes (three reviewers, 2026-12-05; each finding checked in the code first). Nothing of this ran in a game.
    - Cap lines. Before, most caps stopped with no line, and draw_watch's cap line could never be written (its hook
      stopped calling `note` once `LOGS` reached 4000). Shared `door_watch::take_line` / `cap_open` / `cap_step`: a
      capped kind writes `{what}: line cap reached ({max} lines); nothing more of this kind is logged this session`
      once, at the first line over its cap (so it always means a line was lost); a hook's gate stays open until then.
      Used by draw_watch; objact_watch's finder, finder inputs, entry states, sub-manager summaries, reach answers,
      presses, uses here, uses from the other game and load-end lines; wall_watch's mode, forbidden flag and block
      walks; door_watch's region edges, verdict changes and summaries (new cap 300); flag_sync's "applied without"
      line. Test `a_capped_kind_says_its_cap_once`.
    - No memory question per frame. `readable`'s answers last 1 s and a hit does not renew them, so the per-frame
      `readable` calls (wall_watch: the exe static, the manager, the player; the finder: `CSMenuMan` and the state
      chain; the 0.5 s entry walk) asked the OS about each of those regions once a second (6 to 17 ms each). Now the
      exe's statics are plain peeks (the image is always mapped), the SDK's active player is peeked, and every pointer
      behind them is checked once per load and pointer (`door_watch::Known`; a refusal is kept too, so a bad pointer
      is not asked about each frame). Test `a_known_pointer_asks_once_per_load`. `readable`'s own rule is unchanged
      (a hit renewing the answer would let a region the game gave back be read for ever).
    - Finder inputs. The menu gate, the state word and the camera override left the per-sub-manager tuple: they are
      read once a frame by `objact_watch::tick` and logged as `objact_watch: L{seq} finder inputs (held 1 s): menu
      gate .. idle word .. camera override .. (who)` only once a value has held 1 s and differs from the last one
      logged (`Settle`). They flip with every action in a fight, which per sub-manager would have used the 400 finder
      lines before step 3; a stale value (the case the rows are for) holds and is written. The finder line now
      compares only the sub-manager's own fields and prints the latest inputs as context. Test
      `the_finder_inputs_are_logged_once_they_hold`.
    - Reach answers. A handle counts as "not in reach" until a test says it is, so only real edges are written (not
      every tested entry's first "no" after each load), and the table holds only the handles in reach (at most 256;
      out-of-reach entries cost no slot, so a busy load never crowds out the door). The spec's fixed hash slots were
      not used: two handles sharing a slot would have re-logged "yes" every frame. The load-end line counts the reach
      tests and "in reach" answers since the last load, so "tested, never in reach" still shows. Test
      `a_reach_answer_is_logged_on_a_real_change_only`.
    - Entry states. Kept per (load, array, count): a new load, a rebuilt or regrown array, or a sub-manager freed and
      another allocated at its address starts them over (the next walk only keeps them) and asks about the array
      once; the same array again asks nobody. Test `a_new_load_or_array_starts_the_states_over`. The finder tuple is
      not cleared at a load: an identical tuple writes nothing, and the per-load summary shows the sub-manager.
    - Load-end use line. Written at every load end, also `0 here, 0 from the other game` (row 6 rests on the guest's
      zero); it now also reads `reach tests since the last load {t}, {y} in reach`. The first frame writes nothing.
    - door_watch epochs. `door_watch::tick` (every frame, session_actions) counts spectate edges and writes an ended
      epoch's summary at once, not at the next door test; a spectate on/off between two tests is a new epoch. Test
      `an_ended_epoch_is_summarised_once`.
    - wall_watch's walk. Spread over frames, with a budget: each walk keeps its own page checks (`PageCheck`): a page
      found readable (or not) in the walk asks nobody again, an address in `readable`'s last-second regions asks
      nobody (`door_watch::readable_cached`), else the OS is asked at most once a frame (the block is read again from
      its start next frame) and 32 times a walk (then reads are refused and the summary says `cut short`); a frame
      spends at most 1 ms, a walk at most 300 frames. Asset fields are checked per page, not per asset. A mode change
      to 1 waits for `WALK_GAP` like a load end (it is kept waiting, not dropped); a walk runs only while the player is
      active and is dropped, with a line, when a load begins or the manager changes. The summary line also prints the
      frames and OS questions the walk took. Tests `the_walks_page_checks_keep_to_their_budget`,
      `a_walk_asks_once_per_frame_and_resumes`, `walks_start_at_most_every_gap`.
    - Still open: the last epoch's door summary when the game is closed (no shutdown hook here); H4 (the
      ActionButtonParam row needs a call); `wall_watch::walls_switch_text` until 03 is built; the probes' real cost and
      every line's meaning need the choreographed run (the memory-check line and `net: this game's frame took` are
      the cost evidence).
15. Second review fix (2026-12-05, build 20; NOT run in a game). Seven capped kinds outside the probe modules still
    stopped with no line; each now counts through `door_watch::take_line` and writes its one cap line:
    `respawn_target: places` (another player's place, 200), `boss_rules: boss bar slots` (100), `boss_rules: fight
    edges` (200), `boss_rules: camera guard` (20), `net: expired load words` (the "30 s old" line, 20) and
    `door_watch: memory checks` (40). The script-dump set (`DUMP_MAX` 600 keys, shared by script_watch's start-up
    dumps and every map-owner, character-type and multiplay-state asker) writes `door_watch: script dumps: line cap
    reached` once, at the first new key past it (`dump_admit`; test `the_script_dump_cap_is_said_once`). The session
    talk cap (`TALK_LOG_MAX` 1500, both the condition path and `log_talk_line`) also counts through `take_line` as
    `solo_rules: talk questions (whole session)`, so the per-load line "no more talk lines until the next load" is
    followed by a session cap line once the session's budget is gone (the per-load `TalkBudget` is unchanged). Log
    text only: no new switch, no hooked or called game address.
