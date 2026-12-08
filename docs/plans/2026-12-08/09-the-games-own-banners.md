# 09 - The game's own banners: LOST GRACE DISCOVERED for a near partner, GREAT ENEMY FELLED for everyone, our texts gone

Date: 2026-12-08 (plan; the near rule made the batch's one rule after the plan check). Game: ELDEN RING 2.7.2.0. Paths relative to the repo root. Nothing built or run. Evidence
labels as in 01. Logs and clock as in 01.

Source: the lost_grace_banner judge (ruling R2, high confidence) and the boss_banner judge (ruling R3, high confidence),
sweep A ("R2", "R3"). One spec: both use the same full-screen banner request, the same observe hook and the same
"slot idle" wait, in one new module.

Owner rulings:
- R2: "If the guest/host discovers a lost grace, if the host/guest is nearby to the grace I would also like the Lost
  grace discovered game text to appear with the sound that normally comes after it. The current discovered lost grace
  text should only appear if the host/guest is not near and wouldnt be able to hear the other player discovering it."
  (near: the same area chunk / map block as the grace, close to it)
- R3: "I also would like to get rid of the defeated great enemy text prompt that we have, since the games own one appears
  with the sound. The other player should not have to be nearby for the regular game prompt boss defeat to appear."

## Goal

- A partner near a grace another player discovers sees the game's LOST GRACE DISCOVERED banner (with its sound and place
  name), as if they had found it; a far partner gets our text "<who> discovered <place>" as today.
- Our "<who> defeated a great enemy" text is gone. Every player gets the game's felled banner at every boss kill, near
  or far, once.

## What is true today

Lost grace (static; live)
- The local touch handler `0x14059D4E0` sets the touch request, sends Lua event 0xFEF (4079) to every member as 0x0E
  (family 0x36), and schedules event 0xFF0 "OnEvent_BonfireFirstLvUp_TextEffect" 0.6 s later. That handler
  (`0x14059D5C0`) is the whole banner: `0x140595F50(_, 11)` -> `0x1407676A0`, which writes CSFeMan +0x3760
  (frontend_values.full_screen_message_request_id) = FeTextEffectParam row 11; then `0x14080EBB0` with the entity from
  [event+0x24] (the place-name popup).
- On the other game the 0xFEF goes to `0x14059D570`, which only sets the touch request (lobby Client only) and never runs
  the TextEffect; ConditionCheck (`0x1405AB070`) only lights the grace. Setting the flag never shows a banner.
- Build 24: `flag_sync::apply`'s GRACE arm sets the flag if off and shows our text only when `!already`. PORT item 23's
  "banner" was never built. Two defects: (a) the host near a guest's discovery gets only our text (76101 The First Step
  with the host about 2 m away in the grace's own tile 0x3c2a2400, 76111 Gatefront, 71002 Castleward Tunnel); (b) the guest
  near a host's discovery gets nothing: its game lit the grace silently about 16 ms after the 0x0E arrived (guest
  08:05:10.028 -> 76100 on at 10.044), so `already` was true (76100, 73103, 71001). Far cases (71801, 71190 lit by
  script) correctly got the text.
- `grace_map::on_grace_check` shows "Site of grace added to your own world" whenever the touch request matches, the
  remote 0xFEF included. The guest echoes the host's discoveries back as its own (the setter classifies a light caused by
  the partner's touch as Grace).

Boss felled (static; live)
- Our only boss text: `flag_sync::apply`'s KIND_BOSS arm (about lines 2031-2034) calls `boss_defeated()` then
  `notice("{who} defeated a great enemy")`, on every boss report from another player, even when this game just ran its
  own defeat script. Build 24 had three kills (Scion 10010800, the cave boss 31030800, Margit 10000850), both players in
  each fight; each game ran its own 2003[12] (type bytes 0x12, 0x12, 0x11) and sent 0xFD6 then 0xFD2 in one frame; our
  text followed 61-295 ms later on the host (07:56:29.335, 08:09:57.999, 08:29:16.652), and likewise on the guest.
- The game raises "FELLED" only from its own defeat script: 2003[12] maps the banner type and raises Lua 0xFD2; on that
  game `BlockClear2Start` -> `BlockClear2` -> `0x140595F50` -> `0x1407676A0`(CSMenuMan, id); then the event goes to every
  member as 0x0e, where `BlockClear2Start` returns at once (its byte-0 test). So a player whose game does not run the
  boss's block script (far away) gets nothing; today their only cue is our text, which R3 removes.

## Decisions

1. **One banner module, `game_banner.rs`:** one observe hook on `0x1407676A0` (record every request: id, time, caller,
   ours or not) and one request function for row 11 (grace) and the boss rows (1, 2, 3, 4, 6, 9, 0x16), called only when
   the request field reads -1 (idle) so nothing is overwritten.
2. **Grace near: the batch's one "nearby" rule** (owner decision 8; the plan check made it one rule with spec 04's R1):
   core `nearby::near` (spec 04's step 0) with the grace as the anchor: this player's block in the grace's chunk (the same
   map block, or an open-world tile that is the grace's tile or one of its eight neighbours) and within `nearby::NEAR_M`
   = 50 m of the BonfireWarpParam row's position, both in one frame (R-d); same chunk with an unreadable position = near.
   On top of it this spec's own conditions: the main player active, alive, not loading, not held as a spectator. Near ->
   the banner plus the place-name popup (decision 8: yes); far -> our text.
3. **Grace skips:** this game had its own touch or its own row-11 banner within +-3 s; the flag was on here before the
   partner's discovery (owner decision 8: no banner, no text, as in solo); already announced this session.
4. **No echo:** a grace lit by the partner's touch (a partner 4079 within 1.5 s, no own one) is not sent as Progress
   GRACE. "Site of grace added to your own world" is logged, not shown, when the touch request came from a partner's 0xFEF
   or the grace was announced within 5 s (owner decision 8); kept for the guest's own touch or rest.
5. **Our boss text is removed** (R3; no switch). The flag write and `boss_defeated()` stay. No coop_messages text for a
   boss on any path, fallbacks included.
6. **Boss far:** a peer's kill (from the 0x0e copy of 0xFD2, or the new kind 68) that this game did not banner itself
   (no game felled request within +-10 s) gets the game's banner with the peer's type once the player can see it: no
   load, no cutscene, no death screen, slot idle; held 2 s, extended up to 8 s while this game's fight is on; given up
   after 60 s; one per (entity, session). A dead or loading far player gets it late (owner decision 9: show late, up to
   60 s). With a third player, everyone not near gets it. Nothing else of BlockClear2 is copied (no music stop, no boss
   state, no 0xFD6, no reward, no departure).

## Research before code (read-only, results go in PORT item 151)

- R-a, the sound: trace the FE consumer (`0x1408CA425` / banner object `0x1408C91B0`) for a read of FeTextEffectParam
  se_id and a sound-play call. Plays se_id: nothing more is needed (also for the boss rows). Not: look at what else runs
  on the discoverer around the touch (the grace asset SFX in ConditionCheck's EventMan entry, an SE talk command in ESD
  1000) and replay that SE through the game's own SE-play function on the near path. Nothing found: ship the banner
  without the chime and log "no chime source".
- R-b, the name popup key: `0x140D283E0` (inside `0x14080EBB0`) looks up BonfireWarpParam by bonfire_entity_id. Another
  key: pass that key. None buildable safely: the banner alone (it still meets R2).
- R-c, the FE field: the SDK's `CSFeManImp.frontend_values.full_screen_message_request_id` sits at +0x3760 (as the store
  in `0x14076F6C0` implies), reads -1 when idle and is reset by the consumer (`0x1408CB0C3`). Otherwise read the address
  `0x14076F6C0` writes, with a shape check; neither confirmed: skip the pre-check and wait until no request was seen by
  the observe hook for 3 s.
- R-d, the radius frames: BonfireWarpParam position against block_position for one dungeon grace (71002, m10_00) and one
  open-world grace (76101), so the row's position goes into `nearby::in_one_frame` with the right block. Dungeon positions
  in another frame: convert by that frame's offset if research finds it, else the chunk test alone for that grace (same
  chunk = near), logged.
- R-e, the 0x0e payload: offsets +8 / +12 as arg1 (the entity) and arg2 (the internal type) in net_trace's send and read
  hooks (`0x140595510` / `0x140CA0360`); 4079's arg1 is the grace entity. If arg2 is not the type: send the type on kind
  68 only (from an observe-only entry hook on `BlockClear2Start`, recording +0x18 when byte 0 == 0). If arg1 is not the
  grace entity: match the single 4079 within 1.5 s by timing.
- R-f: nothing else hooks `0x1407676A0` (grep item_popup.rs, travel.rs); one exists -> add the recorder to it. Callers
  reaching `0x1407676A0` with the boss ids besides BlockClear2 and 2007[2]: if any, "own banner here" is narrowed to
  requests within 3 s of an own or peer 0xFD2 for the same entity.
- Stop rules: the observe hook cannot install -> "near" for a boss = fight on here or an own 0xFD2 out within 10 s, and
  for a grace = an own 4079 out within 3 s. `0x1407676A0`'s prologue fails -> the banner calls are off for the session
  (grace: our text; boss: nothing, never our text).

## Changes

### `crates/unseamless-coop/src/game_banner.rs` (new)

- The observe hook on `0x1407676A0` (prologue checked; always calls the original; a thread-local flag marks our own
  calls; records `LAST_REQ` and `LAST_OWN_ROW11`). `request(row)`: checks [`0x143D72840`] (CSMenuMan) and [`0x143D72910`]
  (CSFeMan) non-null and the slot idle, calls `0x1407676A0(rcx 0, edx row)` directly (not `0x140595F50`, whose null path
  calls an error routine), then for a grace `0x14080EBB0(bonfire_entity_id)`.

### `crates/unseamless-coop/src/net_trace.rs`

- In the always-installed send hook and `gate_read`: 0x0E family 0x36 id 4079 -> `flag_sync::note_touch(Own|Partner,
  arg1, now)`; id 0xFD2 -> `OWN_KILL` / `PEER_KILL {entity, type, at}`. `lua_event_at` reads all 16 bytes.

### `crates/unseamless-coop/src/flag_sync.rs`

- The Grace setter arm records `LIT_HERE[flag] = (time, OwnTouch|PartnerTouch|Other)`; a PartnerTouch light is not
  reported (decision 4).
- `apply`'s GRACE arm: `already` replaced by decision 3's skips and a pending list decided in `tick()` 0.5 s after
  receipt (cancelled by an own touch in that window), then near -> `game_banner::request(11)` (retried each frame up to
  5 s, then the text), far or failed -> today's `coop_messages::show`.
- `apply`'s KIND_BOSS arm: the `notice` call removed; logs "flag_sync: {who}'s boss flag {F} applied (the game's banner
  covers it)". The boss setter arm with an `OWN_KILL` under 2 s old sends kind 68 {id = boss flag, who = "type|entity|
  block"}; deduped with the 0x0e channel by entity within 60 s. Decision 6's decision runs in `tick()`.
- The dispatch arm for kind 68.

### `crates/unseamless-coop/src/grace_map.rs`

- `on_grace_check`: decision 4's log-only case.

### `crates/unseamless-core/src/banners.rs` (new, pure)

```rust
pub fn grace_banner(own_touch_within_3s: bool, own_row11_within_3s: bool, lit_before: bool, announced: bool,
                    near: Option<bool>) -> GraceShow                  // Banner | Text | Skip(why)
pub fn grace_near(near: unseamless_core::nearby::Near, alive: bool, active: bool, loading: bool, spectating: bool) -> bool
pub fn boss_banner(own_req_within_10s: bool, fight_on_here: bool, loading: bool, death_screen: bool, slot_idle: bool,
                   age: Duration, allowed_type: bool) -> BossShow     // Wait | Show | Drop(why)
```

### Also

- The stale lines: the `melina_share.rs` comment about "great enemy" and `TEST-1-FIX-PLAN.md`'s line.
- `solo_rules.rs`: append `GraceBannerNear` (203), `BossBannerFar` (204); `LIVE_ON` `true`; stamp
  `"[defaults 2026-12-08h]"`.
- `check-source.cjs`: the `0x1407676A0` and `0x14080EBB0` prologues, the two statics, `BlockClear2Start`'s byte-0 test.
  `docs/PORT-2.7.2.0.md`: item 151; item 23's "banner" corrected to "row 11, never built (until build 25)".

## Live switches and kinds

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `grace_banner_near` | 203 | on | behaviour | build 24's grace text rule (`!already`); the echo fix and the hidden notice stay off too |
| `boss_banner_far` | 204 | on | behaviour | no banner for a far player (and no text: R3) |

Stamp `[defaults 2026-12-08h]`. Progress kind 68 `KIND_BOSS_BANNER`. Mixed builds: a build 24 peer keeps sending
Progress GRACE and KIND_BOSS and the game's 0x0e; every decision here is the receiver's own, so a build 25 receiver works
with it; a build 24 receiver ignores kind 68 and still shows its own boss text until it updates.

## Log lines

- Boot, once: `grace_banner: FeTextEffectParam row 11 res_id {R} text_id {T} se_id {S} mix {M}` (answers the sound).
- `game_banner: request id {N} by the game (caller rva {X}: Lua TextEffect | talk command | EMEVD | other) | by us`;
  around our call `fe slot +0x3760 = {V} before / {V'} after 1 frame`; `shown after {N} frames` or `fell back to text
  after 5 s`.
- `grace_banner: flag {F} ({place}) from {W} source(here) {S} {near|far} dist {D} m chunk {same|neighbour|other} player
  block {B} grace block {G} {alive|loading|spectating} -> {banner|text|skip(own touch|lit before|announced)}`.
- `grace touch 0x0e {in|out} arg1 {E} (BonfireWarpParam row {yes|no})` (first of each per session); `grace {F} lit here
  source {S} (own touch {dt} / partner touch {dt})`.
- `net_trace: 0x0e {out|in} {peer}: family 0x36 id 4050 (0xfd2) arg1 {entity} arg2 {type}`.
- `boss_banner: {who}'s kill of entity {E} (type {T}, via 0x0e|kind68) -> near: own banner here (gap {X} s) | far: game
  banner requested here after {W} s (this player in block {B}, alive|dead) | waiting: load/death screen/slot busy |
  dropped after 60 s | refused type {T}`; `boss_banner: double banner {E}` when an own request comes after ours. Cap 50 a
  session.

## Failure paths (what the player sees)

- Grace: any failure (no row, CSFeMan null, a busy slot for 5 s, a panic) -> our text, as today. Never both.
- Boss: a missing or unknown type -> nothing shown, logged ("no banner type from {peer}"); never our text.

## Tests

`unseamless_core::banners::tests`: `grace_near_shows_the_banner`, `grace_far_shows_the_text`,
`own_touch_or_own_banner_skips`, `lit_before_skips`, `announced_once`, `boss_both_near_no_extra_banner`,
`boss_far_one_banner_with_the_peers_type`, `boss_both_channels_one_banner`, `boss_waits_through_a_load`,
`boss_own_banner_late_drops_ours`, `boss_unknown_type_refused`, `boss_slot_busy_waits`.
`flag_sync::tests::a_light_by_the_partners_touch_is_not_reported`, `no_boss_text_on_any_path`.
`solo_rules::live_default_tests`: 203-204 on, stamp `[defaults 2026-12-08h]`, end pinned at 204.

## Proof from normal play (no test sheet)

- The next grace one player finds with the other beside it: `-> banner` and `shown after N frames` on the near game, no
  text; the owner's report of the sound settles R-a. A far discovery: `-> text`.
- The next boss kill: no "defeated a great enemy" text anywhere; "near: own banner here" on both games when both fought;
  "far: game banner requested" when one was away.

## Still unknown

- The sound (R-a; the boot line and the owner's report settle it). How the FE treats a request while another full-screen
  banner animates. The radius (`nearby::NEAR_M` 50 m, shared with spec 04; live near cases were about 2, 6.5 and 22 m). Whether vanilla banners a
  script-lit grace (the design skips only on this game's own row-11 request either way).
- No far boss kill has been recorded; the far case is static only. Whether a dead or spectating player in the arena gets
  its own banner (the design watches the actual request, so either answer works).

## Implementation notes

Build 25 (copy par25/game_banners), built, NOT run in game. Research R-a..R-f
answered statically; see PORT item 151. No stop rule applied.

- Step 0 was not in the base: `unseamless-core::nearby` (NEAR_M, TILE_M, Why,
  Near, open_world, same_chunk, in_one_frame, near) is built here with spec
  04's signatures; the hooks use the existing `hook_closure_jmp_back` API, not
  step 0's wrappers.
- Switches: GraceBannerNear and BossBannerFar sit at the end of the Live enum
  as indices 185 and 186 (this copy's table ends at 184), stamp
  "[defaults 2026-12-08a]" (the spec named 202/203 and stamp h: other specs'
  switches are not in this copy; the merge renumbers).
- `boss_banner` takes an extra `cutscene` flag (wait while a cutscene plays).
- R-f: the request hook counts a felled row as this game's own boss banner
  only within 3 s of an own or peer kill event of the same boss entity (the
  review's fix; other callers pass row 1 etc.); a
  third caller class "Lua BlockClear2" is named in the request log.
- `net_trace::lua_event_args_at` reads bytes 8..16 next to `lua_event_at`
  instead of widening it.
- Kind 68 is sent from `game_banner::tick`, pairing the own boss flag and the
  own kill event in either order (OWN_KILL_FRESH 2 s).
- check-source.cjs: its generic scan pairs every X_PROLOGUE with X_OFFSET and
  checks the three new prologues; the review added the static-read section
  (see Review below).
- Log lines name peers by peer_tag, never by name.

Review (2026-12-08, same copy; static and unit tests only, nothing run):
- Fixed: `lit_before` excused any light within 15 s, so a script light on both
  games (each reported to the other) gave an unearned banner or text; now only
  the partner's touch light is "not lit before" (decision 3). Test
  `a_script_light_on_both_games_shows_nothing`.
- Fixed: R-f's narrowing now matches the boss entity, as this spec says
  (`KILL_EVENTS` + `banners::kill_gap`); first built with one global "last kill
  event", so another boss's kill could make a request count as the far boss's
  own banner. Test `another_bosss_kill_does_not_make_a_request_this_bosss_banner`.
- Fixed: grace retries into a busy slot re-check alive/active/loading/
  spectating (`banners::grace_showable`); failing -> our text, as on the 5 s
  timeout. Test `a_retry_after_a_load_or_death_is_not_shown`.
- Fixed: the slot watch runs before the frame's requests (the "after 1 frame"
  value was read 0 frames later; "shown after N frames" was one too high).
- Fixed: the boot params line is said once the table is readable, with
  "row 11: no row" when absent (it was never written and the lookup repeated
  every frame in that case).
- Fixed (this spec's "Also" for check-source): the three statics are tied to
  the code that reads them: read and call landmarks checked at install (calls
  off otherwise) and by check-source.cjs (`staticReads`). Test
  `game_banner::tests::the_static_reads_decode`.
- Still open (live run): R-a's sound, R-d's frame, the front end's handling of
  a request during another banner, the 50 m radius, a far kill.

## Build 25 merge

- Build 25 merge (2026-12-08): final switches 203 `grace_banner_near` and 204 `boss_banner_far` (one above the plan's
  first table: spec 08 added a third switch), stamp `[defaults 2026-12-08h]`, PORT item 151; progress kind 68.
  Combination fixes: one core `nearby` file, spec 04's (its `NearWhy` = this copy's `Why`; `banners` tests import it as
  `Why`); this copy's non-finite-distance guard moved into it. The observe hook goes through `hook::place_jmp_back`,
  the byte check through `patch::code_matches`.
