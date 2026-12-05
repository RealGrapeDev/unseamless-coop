# 01 — Repeatable sessions and the in-game items (host Open / Close World, guest Join / Leave World)

Date 2026-12-04. Game 2.7.2.0. Addresses are virtual addresses at the preferred base `0x140000000`.
`G` = CSSessionManager (`[0x143D81560]`), `C` = the network container `[G+0x60]`, `NS` = the session
registry `C+0x710`. Evidence labels: **live** (in a log), **static** (code / disassembly), **inferred**.
Every file, function, static and constant named under "Changes" was checked against the working tree of
2026-12-04, including its uncommitted changes in `door_watch.rs`, `flag_sync.rs`, `solo_feel.rs` and
`solo_rules.rs`.

## Goal

- The host's item opens and closes its world as often as wanted in one game process; the guest's item joins
  and leaves as often as wanted in one game process. F9 / F10 do the same as the items.
- Roles stay fixed by config (`[debug] auto_session = "host" | "join"`). The wrong item does nothing and says
  why on screen.
- Every state a player has to know is said on the game's own message line and shown in the item's name: open,
  closed, joining, joined, left, partner gone, cannot open.
- A guest that leaves, a closed game or a lost link never makes the host's world unusable: it stays open and
  the same guest can come in again without a restart.
- The first session of a process (Open at load, F9 join, F10 leave) makes the same game calls in the same
  order as build 16.

## What is true today

Blocks (static, code):
- `SessionCreateDriver.fired` is never cleared. The join driver stops for the process after its first Client
  (`WAS_CLIENT`) or after any F10 (`JOINING_STOPPED`), even an F10 with no session (live 12-04 guest).
- `LIVE_SESSION`, `steam::GAME_LOBBY_TO_PUBLISH`, `HOST_DEST_TO_PUBLISH` are never cleared. Live 12-04: a dead
  session's `usc_game` / `usc_dest` were published on a new lobby 66 s after the session ended.
- `install_stall_b_trace` hooks `0x1423FF8B0` (the DLNR3D session's `Fail(code)`) twice ("session-wait",
  "session-fail"). With ilhook 2.3.0 the second trampoline jumps to itself when both place (static): the
  first `Fail` call never returns. Both placed in 47 logs; the second failed in 16 (the latest guest). With
  one hook a join to a dead lobby ends in `None` in about 0.4 s (live 12-01, four times). The swallow lever
  never fired in any log.
- A leave asked for in lobby `TryToCreateSession` / `TryToJoinSession` is lost: `leave_session`
  (`0x140CB1560`) only sets the deferred byte `G+0x20`, and stay_connected's site B drops it (static).
- `auto_session` re-opens the host's password lobby in the frame of the leave; the list still shows the lobby
  just left, the attempt ends "already open" and waits 15 s (live 12-02, twice).
- Every toast is invisible (`overlay = false` in both shipped configs); only `coop_messages::show` reaches the
  screen (live, in a session only). The items were stamped, given and named (live) but never used in any log.
- `leave_session_now()` takes no argument and has five callers: the F10 edge (`session_actions`),
  `session_items::act` (twice), `ending::tick`, `solo_rules::host_alone_check`.
- Both drivers are structs owned by the feature list (`session_probe::probe_features`); nothing outside can
  reach their fields. Every hand-off in this spec is therefore a static.
- A reader that goes through a co-op module's own `BASE` is not safe before `solo_rules::install` ran its
  module installs: `flag_sync::read_flag` reads `0 + offset` when `gameplay.solo_rules` is off.
  `coop_messages::show` does the same once its `ARMED` test is removed.
- `stay_connected::install` returns before its byte check when `gameplay.stay_connected` is off, and
  `session_probe`'s leave tracer (`[debug.probes] session_probe`, RE runs only) hooks the same entry first.

The game (static unless marked):
- Host leave: `leave_session` writes lobby 7 and queues the leave by handle into `G+0x2C`; the update task
  `0x140CB2B40` polls it and runs the reset `0x140CB69B0` (lobby 0, registry close by handle, `G+8 = 0`). The
  registry update `0x1423FABA0` removes a session whose `+0x3D0 == 0` and `+0x3CC == 5`: swap with the last
  slot, count down, destructor, free through `[C+0x48]`.
- The registry array is the game's inline one (`NS+0x28`, 16 slots) once the registry init `0x1423FA1F0` ran;
  nothing frees `[NS+0x18]`. The holder `[C+0x708]` is written only by the container's constructor, the
  establish handler `0x1423F67D0` and the cleanup `0x1423F6EE0`; a session end does not touch it. Each
  session adds a reference through `[holder+8]` and drops it in its destructor.
- A new session's init helper `0x1423FEF10` calls the veto `0x1423F82E0` (bit 2 of `C+0x7C0`, then a Steam
  time call) and builds from `[C+0x708]` with no null check. A later create needs no lever while the
  container is established, and must never run with a null holder.
- Create inner `0x140CB4DA0` does not refuse lobby 7. Join inner `0x140CB52A0` returns true without acting in
  lobby 4 / 6 or during a ceremony (`0x1409FA6D0`), false in lobby 1 / 3, with `G+8 != 0` or `G+0x1A != 0`.
  A false wrapper return leaves lobby 5 (join) or 2 (create); nothing moves those back to 0.
- The game's own host-alone leave (update task `0x140CB3734`-`0x140CB37B0`, about 10 s after the last guest
  left) goes through `leave_session` and is suppressed by stay_connected (live 12-01, caller rva `0xcb37b5`).
- Live 12-01: 11 host logs show Host 2 -> 1 -> 2 players in the SAME game session; one guest process went
  Client twice (before instant join, host session still open). No process ever made two creates.
- Live 12-04: host F10 -> guest home in place 0.6-1.2 s later by the game's own end.
- The reset `0x140CB69B0(G, flag)` is what the update task itself calls with flag 1 after a failed create poll
  (`0x140CB2CFD`) and a failed join poll (`0x140CB2EE3`), and with flag 0 after a finished leave. A create or
  join that fails later than its wrapper call is brought back to lobby 0 that way; only the wrapper's own
  false return leaves lobby 2 / 5.
- `G+0x1C4` is -1.0 from the constructor (`0x140CAEA52`) and stays negative after it ran out.
- `0x1408122D0` returns the message queue's answer in `al`, and 0 when the menu manager does not exist.
- ilhook 2.3.0 writes `E9 rel32`, or `FF 25 00 00 00 00` and an 8-byte target, at a hooked entry (static, its
  source).
- Live, 24 host leave requests in the logs: the host's session object read `+0x3C8 == G+8` (1) and
  `+0x3CC == 2` each time.

## Decisions

### How three designs became one

1. **The host keeps its game session when its guest leaves** (items design) instead of ending it after 3 s
   and creating a new one (re-host design). Both end with the host alone in a session; keeping it is the live
   path and needs no create. A second create is needed only after Close World, F10, an ending, or a session
   the game ended by itself.
2. **Close World is a hard close**: the host's game session ends and the guest goes home by the game's own
   end (live). The items design's soft close is dropped: it left the host in a session while "closed" and
   depended on the guest's own leave, which has never run.
3. **The join target stays `usc_game`**, withdrawn when the host's session ends and tagged with the
   side-channel generation on the guest. The re-join design's ask / offer messages are dropped: with one hook
   on `Fail` a stale id costs one clean failed attempt (live).
4. **No stored player-state machine.** The player-facing state is a pure function of facts read each frame.
   Stored: `WORLD_CLOSED`, the join request, a held leave.
5. **One owner per fact.** `session_probe.rs`: both drivers, `SessionSnapshot`, `session_gone` (the one place
   that decides the old session is fully gone). `session_flow.rs` (new): role, `WORLD_CLOSED`, views,
   messages. `features/session_actions.rs`: the leave. `coop.rs`: side channel, generation, goodbye.
   `steam.rs`: lobby data.
6. A closed world stays closed until Open World / F9 or a game restart (no title-screen heuristic: the mod
   cannot tell the title from a long load).

### Critic of the host re-create design

- R1 re-fire gated on the side channel; "already open" race: **accepted**. The re-fire gate adds only
  `!world_closed()`. The host keeps one password lobby across guests; on Close `usc_pw` is blanked before the
  lobby is left, and a listed lobby is terminal for `HostChecking` only after 8 s.
- R2 re-fire at moments the first never had: **accepted**. Re-fires restart the settle on every ineligible
  frame and add a quiet gate (load, death, boss, cutscene, ceremony, ending request, riding); the ending hook
  closes the world whenever it sees a request on the host.
- R3 held leave dropped everything: **accepted**. Only the game call is held.
- R4 "torn down" branch: **accepted**. Levers stay first-call only; a container that is not established stops
  the driver with one line and an on-screen restart notice.
- R5 close decided by momentary state: **accepted**, decided by role.
- R6 holder proof: **accepted**. Vtable, count and wrapped object are read, required and printed.
- R7 `PASS_TIME_SEEN` cleared: **accepted**, only the queue is cleared.
- R8 `LEFT_BY_MOD` set early: **accepted**, set only where `leave_session` is really called.
- R9 switch coverage, rig string: **accepted**. `drive-create skipped` keeps its text and its stop.

### Critic of the guest re-join design

- J1 (blocker) the transport gate refused every first join: **accepted**. Three-state holder gate; request 1
  keeps build 16's gates plus the inner join's own tests; the rest is printed on request 1 and hard only
  after the first Client.
- J2 sequence gates drop a re-linked guest: **accepted**, core fix (new nonce resets that peer's gates).
- J3 unordered intents: **accepted**. One request object, no latch, generation captured, a new request
  clears a held leave.
- J4 offer nonce / age: **moot** (decision 3).
- J5 writing a count of 0 back to 1: **accepted**. Never written; 0 refuses for the process.
- J6 proof could not show a second Client alone: **accepted**. One build, one run.
- J7 held leave never replayed on a host: **accepted**. One replay in session_actions, both roles.
- J8 values cleared from the old driver's Drop: **accepted**, generation tag checked by the readers.
- J9 countdown gate passes on its expiry frame: **accepted and widened**. Checked here: `G+0x1C4` is armed
  only when the ended session's code is `0x81040007` (`0x140CB302C`), so it is not the trip-home timer. The
  gate is "home settled for 60 frames" on seven readings.
- J10 lobby 5 kept after a false return: **accepted**. The game's own reset is called once (guarded).

### Critic of the items design

- U1 (blocker) "not in gameplay 3 s -> quit": **accepted**, removed. QUIT is said only from the
  `SteamAPI_Shutdown` hook.
- U2 interim "Refused" in the create window: **moot**; an attempt in flight is the view Opening.
- U3 guest on a host goodbye undefined: **accepted**. A goodbye never starts a leave; it picks the text.
- U4 a queued CLOSING reaching the next guest: **moot** (goodbyes never enter `progress::OUTGOING`).
- U5 goodbye during Closing re-opens: **moot** (decision 4).
- U6 a session that ends by itself: **accepted**. The view falls to Opening and the driver makes a new one;
  `host_keeps_session` acts only while stay_connected is armed.
- U7 usability query unsafe at the title: **the query is dropped**. The item-used line and the stamp's row
  bytes settle it without a new game call.
- U8 acting on the lobby alone: **accepted**. Nobody ends a game session because of the side channel.
- U9 restart nag: **accepted**. F10 closes the world; the notice shows once.
- U10 rest baseline with a kept session: **accepted**.
- U11 process-wide BYE: **accepted**, generation-tagged.
- U12 role with `auto_session` off, ticks without modules, `show` gated on unrelated hooks: **accepted**.
- U13 proof lines that cannot appear: **accepted**, proof rewritten.

### Check against the code before implementation (2026-12-04)

- C1 **Hook registry narrowed.** Refusing every entry that begins with `E9` / `FF 25` could refuse a hook that
  works today: only 38 of the hooked entries can be read in the listings (none begins with a jump), the
  others lie inside mis-aligned listing lines. Refused now: an address this module already hooked, an `E9`
  whose target is outside the game image, and `FF 25 00 00 00 00` (ilhook's own form). A jump that stays
  inside the image is hooked as today.
- C2 **The leave entry is checked before any hook**, from `session_probe::install_hooks`, so the answer does
  not depend on `gameplay.stay_connected` or on which module hooked `0x140CB1560` first.
- C3 **Module readings need `solo_rules::modules_installed()`.** Without it the gates skip them.
- C4 **Hand-offs are statics**: join request and cancel, reopen, mod leave, both drivers' states.
- C5 `session_flow::host_cannot_open` and `session_flow::guest_session_ended` were called but never defined.
  Both calls are removed; the views read the drivers' states and the lobby themselves.
- C6 **Goodbye race.** The roster or lobby change is seen up to a few hundred ms before the goodbye (other
  thread, 100 ms polls). The "left / closed / lost" sentence waits up to 90 frames for it.
- C7 **"Open" needs the password lobby.** `host_view` takes `side_open`; a game session with no lobby a guest
  can find reads Opening.
- C8 **A drain that never ends** stopped nothing and said nothing (the item read "Opening" for ever). It now
  stops the driver after 1800 frames; the host reads the restart sentence.
- C9 **A request made while a game join is in flight adopts that join**, and any frame with lobby Client puts
  the join driver in `InSession`. Before, the new request sat in `Wanted` through the whole session and
  joined again by itself when it ended.
- C10 **Holder gate.** Decision J1 and step 5 disagreed. Exact now: a null holder after the first lever ran
  refuses always (the game would read through null); the other holder readings refuse only after the first
  Client and are printed before it.
- C11 `fires` counts wrapper calls, so a first create that returned false is retried under the re-fire gates
  (it looped on the first-fire path with no gap in the earlier text).
- C12 A lobby stuck at 2 / 5 that cannot be reset (`RESET_OK` false) stops the create driver or blocks joins,
  with the on-screen sentence, instead of waiting for ever.
- C13 With role None or the flow switched off, `session_items`' own sentences are also said on the message
  line (they were toasts only).
- C14 "The flow is active" is one function, `session_flow::active()`.
- C15 Switch-off paths are spelled out: the three readers fall back to the old statics; `leave()`'s blanking,
  the 8 s rule and the forwarded-log change are under `session_repeat`.
- C16 `InSession` keeps the side-channel generation (its `leave_quiet` needs it).
- C17 `coop_messages::show` checks `BASE != 0` before it reads code.
- C18 `live_host_session` requires `+0x3CC == 2`; the live value is now quoted, and a miss is logged once
  instead of publishing nothing in silence.
- C19 `self_ended` is cleared once a session stayed Host for a minute, so three unrelated ends hours apart do
  not stop the driver.
- C20 Proof step 11 accepts either sentence: whether Alt+F4 reaches `SteamAPI_Shutdown` is not known.

### Re-checked in the disassembly for this spec (static)

`Fail` entry = four whole instructions, 16 bytes, no relative operand; registry removal and free; unchecked
holder read at `0x1423FF057` and the reference add in `0x1423F71E0`; registry init to the inline array;
establish handler returns at once while `C+0x41` is 1; veto = bit 2 then a Steam call; holder constructor
`0x1423FB130` (vtable `0x1431FE7E0`, count 0, `+0x10` wrapped object); join inner guards; reset
`0x140CB69B0` (one argument used, `G`; its callers and their flag); the `0x81040007` condition on `G+0x1C4`;
the return of `0x1408122D0`.

## Changes

Rules that hold for every item below:
- Under `session_repeat` off, each changed function runs today's body; the switch is read every frame, and
  flipping it in the middle of a session is not supported (the owner never does).
- A reading that goes through a co-op module (`join_speed`, `boss_rules`, `cutscene_watch`, `pseudo_multi`,
  `ending`, `instant_leave`, `flag_sync`) is made only when `solo_rules::modules_installed()`; without the
  modules the gate that uses it is skipped (reads as "quiet" / "settled").
- New code in `session_probe.rs` uses its own `peek` (null-guarded volatile read) for every game field.

### 0. What stays the same on a first session

- Host: the same hooks at boot except the second hook on `0x1423FF8B0`. Create #1 runs today's code path
  verbatim (in game, active player, `drive_fire_solo`, 90-frame settle with today's `linked_since` handling,
  lobby None, the `NS+0x10` write, the wrapper call and its arguments, the levers in the veto hook, the log
  lines). Added before it: a byte compare done once at boot, and `!world_closed()` (false at boot). The
  published lobby id is the same field of the same object, found through the registry (live: that object
  reads `+0x3C8 == G+8`, `+0x3CC == 2`).
- Guest: F9 -> `coop::join` -> link -> the same registry init, bit OR, identity write, 8-byte blob and
  wrapper call; `join_type_fix` writes the same two values; instant join untouched. Changed only where
  nothing ever succeeded: no join with the host's SteamID after 30 s; 2 attempts per press instead of 6, 3 s
  apart instead of 20 s.
- F10 with a guest in: `allow_next_leave` -> `leave_session(G)` -> `coop::leave`, in that order.
- stay_connected, instant_join, instant_leave: no behaviour change.
- Changed on purpose, also on a first session:
  - the swallow lever is gone (`join_swallow_fail = true` is in the guest's shipped config; it never fired in
    any log, and with both hooks placed the first `Fail` call would not have returned);
  - a host that finds its password lobby still listed waits up to 8 s before it gives up (today: gives up at
    once, `auto_session` tries again 15 s later);
  - a first create whose wrapper returns false is tried again under the re-fire gates (today: never again);
  - a hook on an entry this module already hooked, or on an entry another hook jumps out of, is refused.

### 1. `solo_rules.rs`

- Append at the END of `enum Live` (after `GuestWorldDrawing`), of `LIVE_NAMES` and of `LIVE_ON`:
  `SessionRepeat`, `HostKeepsSession`, `SessionFlow` (all `true`), with the names and texts of "Live switches".
  Both array sizes: current + 3 (90 -> 93 if nothing else landed first). `LIVE_FILE_STAMP`: a new value,
  `"[defaults 2026-12-05a]"` unless another change took it. The texts must not contain "OFF"
  (`only_the_switches_that_say_they_start_off_are_off`).
- `host_alone_check`: the `ALONE_TICKS_TO_LEAVE` branch keeps `HAD_GUEST.store(false)`, then:
  `if live(Live::HostKeepsSession) && live(Live::SessionRepeat) && crate::stay_connected::armed()` log
  `solo_rules: the host is alone since its guest left — its world stays open (session kept)` and do not
  leave; otherwise today's log line and `leave_session_now("host alone")`. (Once per guest: `HAD_GUEST` is
  set again only by the next guest.)
- `world_resets`: new pure `fn rests_step(last: u32, now: u32) -> (u32, bool)`:
  `now == u32::MAX` -> `(u32::MAX, false)`; else `(now, last != u32::MAX && now != last)`.
  Host arm: `let (next, changed) = rests_step(RESTS_ANSWERED.load(), GUEST_RESTS_FROM_GUESTS.load())`,
  store `next`, and when `changed && live(RestResets) && world_reset(..)` count the reset as today. (New: a
  reading of `u32::MAX` puts the baseline back.) Client arm: the same with `RESETS_FOLLOWED` and
  `crate::steam::world_resets_from_host()`. The `_` arm is unchanged. No switch: without `session_repeat`
  neither reading ever returns to `u32::MAX`, so the result is today's.

### 2. `session_probe.rs`

**New statics** (all process-wide; the drivers' own fields cannot be reached from outside):
`IMAGE: AtomicUsize`, `IMAGE_SIZE: AtomicUsize`; `CREATE_OK`, `JOIN_OK`, `RESET_OK: AtomicBool` (false until
the boot check); `HOOKED: Mutex<Vec<usize>>`; `HOLDER_LANDED: AtomicUsize`; `LEFT_BY_MOD`, `HOST_REOPENED`,
`HAS_CREATE_DRIVER`, `HAS_JOIN_DRIVER: AtomicBool`; `CREATE_STATE`, `JOIN_STATE: AtomicU8`;
`JOIN_INTENT: Mutex<JoinIntent>` with `struct JoinIntent { serial: u32, gen: u64, cancelled: bool,
taken: bool }` (start value: serial 0, taken true); `EVER_CLIENT`, `JOINS_BLOCKED`, `HOME_SETTLED: AtomicBool`;
`CLIENT_SESSIONS: AtomicU32`. `probe_features` stores `HAS_CREATE_DRIVER` / `HAS_JOIN_DRIVER` when it pushes
the driver.

**Shared.**
- `struct SessionSnapshot` (game thread, never read through a session pointer):
  `lobby u32 G+0x0C`, `protocol u32 G+0x10`, `handle u32 G+0x08`, `create_req u32 G+0x24`,
  `join_req u32 G+0x28`, `leave_req u32 G+0x2C`, bytes `G+0x1A / 1C / 1D / 1E / 20 / 21`,
  `countdown f32 G+0x1C4`, `players = ([G+0x80] - [G+0x78]) / 0x100` (0 when either pointer is null or the
  difference is negative), registry `ready u32 NS+0x10`, `base usize NS+0x18`, `cap u32 NS+0x20`,
  `count u32 NS+0x24`, `inline = base == NS+0x28`, `holder usize C+0x708` and, when it is >= 0x10000,
  `holder_vt_ok = [holder] == IMAGE + 0x31FE7E0`, `holder_refs = u32 [holder+8]`,
  `holder_conn = usize [holder+0x10]` (else false / 0 / 0), `est = u8 C+0x41`, `status = u32 C+0x7C0`.
  `fn snapshot() -> Option<SessionSnapshot>`: `None` when the CSSessionManager singleton is absent, `C` is
  below 0x10000 or `IMAGE` is 0. `Display`, one line: `lobby {} protocol {} G+8 {:#x} req
  {:#x}/{:#x}/{:#x} flags {}/{}/{}/{}/{}/{} countdown {:.1} players {} | registry ready {} inline {} cap {}
  count {} | holder {:#x} vt_ok {} refs {} conn {:#x} | +0x41 {} +0x7c0 {:#x}`.
- Pure `fn session_gone(&SessionSnapshot) -> Result<(), &'static str>`, tested in this order, the error names
  the first field still set: `"lobby"` (not 0), `"protocol"`, `"G+8"`, `"create request"`, `"join request"`,
  `"leave request"`, `"deferred leave"` (`G+0x20`), `"players"`, `"registry count"`.
- Pure `fn container_state(&SessionSnapshot) -> Established | NotBuilt | Broken`: NotBuilt = holder 0;
  Established = holder >= 0x10000, vtable ok, refs >= 1, bit 2 (`0x4`) of status; anything else Broken.
- `fn session_by_handle(&SessionSnapshot) -> Option<usize>`: needs `ready != 0`, `count <= 16`,
  `base >= 0x10000`, `handle != 0`; walks `base[0..count]` for an entry >= 0x10000 whose vtable is
  `IMAGE + SESSION_STEAM_VTABLE_OFFSET` and whose `u32 +0x3C8 == handle`.
  `fn live_host_session(&SessionSnapshot) -> Option<(usize, u64)>`: only with lobby 3 (Host); the entry of
  `session_by_handle` with `u32 +0x3CC == 2`, and its `u64 +0x568` when `is_lobby_steam_id`.
  `publish_host_game_lobby` under `session_repeat`: `snapshot()` then `live_host_session` in place of
  `LIVE_SESSION`; the rest of the function is unchanged. When the lobby has been Host for 300 frames and
  nothing was found, log once per session `session-probe: host session not found in the registry (count {n},
  handle {h:#x}, states {list of +0x3CC})`.
- Hook registry in `place_jmp_back_hook`: before placing, read 6 bytes at `addr` and ask pure
  `fn hook_allowed(hooked: &[usize], addr: usize, head: [u8; 6], image: (usize, usize))
  -> Result<(), &'static str>` (`image` = base and size):
  `Err("already hooked")` when `addr` is in `hooked`; `Err("entry is a jump out of the game")` when `head[0]
  == 0xE9` and `addr + 5 + rel32` is outside `image.0 .. image.0 + image.1`, or when `head` is
  `FF 25 00 00 00 00`; else `Ok`. On `Err` log `session-probe: hook refused — {name} at {addr:#x}: {why}` and
  return the reason as the `Err` text (the callers' own failure lines stay). On a placed hook push `addr`.
  With `IMAGE_SIZE == 0` (header not read) only the "already hooked" test runs.
- `0x1423FF8B0`: ONE hook, named "session-wait", placed only when the entry reads
  `48 8B 41 18 48 8B 00 4C 8B 40 10 49 83 78 28 00` (new `SESSION_FAIL_PROLOGUE: [u8; 16]`, checked with
  `prologue_ok`; mismatch: its one warning, no hook, nothing else changes). The hook body calls
  `log_session_wait_handler`, then `log_session_fail`. `log_session_fail` keeps its log line and cap but no
  longer writes `rcx` (take `&*regs`). Delete: the `install_offset_hook("session-fail", ..)` line,
  `SWALLOW_FAIL`, `SWALLOW_SESSION`, `SWALLOW_COUNT`, `SWALLOW_MAX`, `Decoy`, `DECOY`, `decoy_session`,
  `NO_SESSION_ID`, the `rdx` swap in `log_leave_by_id` (its log line stays, without the SWALLOWED suffix).
  `[debug.probes] join_swallow_fail` still parses; when it is true `install_stall_b_trace` logs
  `session-probe: join_swallow_fail is retired (ignored)`. Not behind a switch.
- Boot check, first thing in `install_hooks` (before any hook of any module is placed on these entries):
  store `IMAGE` (`GetModuleHandleA(NULL)`) and `IMAGE_SIZE` (`u32` at `IMAGE + [IMAGE+0x3C] + 0x50`); then
  with `prologue_ok` (one warning each on mismatch): `CREATE_WRAPPER_PROLOGUE` at `0x140CB0210` ->
  `CREATE_OK`; `JOIN_WRAPPER_PROLOGUE` at `0x140CB1470` -> `JOIN_OK`; new `SESSION_RESET_PROLOGUE: [u8; 14] =
  40 53 48 83 EC 20 48 8B D9 48 89 6C 24 30` at `0x140CB69B0` (new `SESSION_RESET_OFFSET`) -> `RESET_OK`;
  and `crate::stay_connected::check_leave_entry(IMAGE)` (section 9). A driver whose wrapper is not ok never
  calls it, in the old body too; it logs once and (new body) stops as described below.
- `fn reset_failed_attempt(g: usize) -> bool`, under `session_repeat`: acts only with `RESET_OK`, lobby 2 or
  5, and `G+8`, the three requests and players all 0. Calls `0x140CB69B0` as
  `extern "win64" fn(usize, u8)` with `(g, 1)`, on the game thread, and logs
  `session-probe: reset after a failed attempt (lobby {before} -> {after})`. Returns whether the lobby reads
  0 afterwards. Every other case: no call, returns `lobby == 0`.
- `fn rearm_session_logs()`: put back to their start values (false / 0): `VMETHOD_TARGET_CAPTURED`,
  `GATE2_RET_CAPTURED`, `BUILDER_ENTRY_CAPTURED`, `LEAVE_REQUEST_LOGS`, `MEMBER_RESET_LOGS`, `PHASE_STEP_LOGS`,
  `STEP_LEAVE_LOGS`, `SESSION_FAIL_LOGS`, `WAIT_STATUS_LOGS`, `LAST_WAIT_STATUS = u64::MAX`,
  `CONNECT_INIT_LOGS`, `P2P_CB_LOGS`, `P2P_EVT_LOGS`, `TYPE5_VALIDATOR_LOGS`, `TYPE5_VALIDATOR_RESULT_LOGS`,
  `RELOAD_LOGS`, `JOIN_POLL_COUNT`, `JOIN_POLL_LAST = (0, u64::MAX)`, `HOST_DEST_COMPARED`. Log caps only;
  no lever latch (`VETO_FIELD_READ` stays).
- `TransportStandupDriver.accepted: bool` -> `accepted_for: u64` (0 = none): the three places that read or
  set `accepted` compare with / store the current target peer id, so the accept is made again only for
  another peer.
- `land_socket_holder`: after `slot.write_volatile(holder)` store `HOLDER_LANDED = holder`.
- `log_set_wait_reload_wait`, the `join_type_fix` block, under `session_repeat`: the condition becomes
  `fix != 0 && dl != 0 && this_game_joins()` (today it also needs `d84 == 0`); write `GameMan+0xD84 = fix`
  only when it differs, write `PlayerGameData+0xE5 = 1` only when it is not 1, and log both old values in
  today's two lines. On a first join both writes are today's.

**Host: `SessionCreateDriver`** (`session_repeat` off: today's body with `fired`).
- New fields: `phase: Idle | Up { host_frames: u32 } | Draining { since: u64, warned: bool } |
  Stopped(&'static str)`, `fires: u32` (wrapper calls made), `fails: u32`, `self_ended: u32`,
  `settle_from: Option<u64>`, `retry_after: u64`, `last_wait: &'static str`. `linked_since` stays for the
  first call.
- Top of `on_frame` (after `spawn_status`): if `HOST_REOPENED.swap(false)`: `fails = 0`, `self_ended = 0`,
  `retry_after = 0`, and `Stopped("three creates failed")` or `Stopped("three sessions in a row ended by
  themselves")` -> `Idle`. Bottom: store `CREATE_STATE`: `Idle` and `Draining` -> Waiting; `Up` with lobby 1
  -> InFlight; `Up` otherwise -> Up; `Stopped(_)` -> Stopped. (0 = NotHost, the value when no driver exists.)
- `Up`: lobby TryToCreateSession waits. Lobby Host: every 60 frames `publish_host_game_lobby`,
  `publish_host_dest` (as today); `host_frames += 1`, and at 3600 `self_ended = 0`. Any other lobby =
  `on_session_end()`: `LIVE_SESSION = 0`, `steam::host_session_ended()`, `HOST_DEST_COMPARED = false`,
  `by_mod = LEFT_BY_MOD.swap(false)`, `self_ended = if by_mod { 0 } else { self_ended + 1 }`, log;
  `self_ended >= 3` -> `Stopped("three sessions in a row ended by themselves")`, else
  `Draining { since: frame, warned: false }`.
- `Draining`: each frame `snapshot()` and `session_gone`. Ok: log, `rearm_session_logs()`,
  `settle_from = None`, `Idle`. Err (or no snapshot): never fire; at 600 frames log `still waiting` once; at
  1800 frames `Stopped("the old session never fully ended")`.
- `Idle`, `fires == 0`: today's path verbatim, with two tests added right after the active-player test:
  `!CREATE_OK` -> `Stopped("the create wrapper does not read as expected")`; `session_flow::world_closed()`
  -> `linked_since = None`, return. A lobby that is not None logs `drive-create skipped` and gives
  `Stopped("skipped")` as today.
- `Idle`, `fires > 0`: an eligible frame passes, in this order (the first failure is the reason): in game;
  active main player; `CREATE_OK`; `!world_closed()`; `fire_solo || coop::is_linked()`;
  `frame >= retry_after`; `snapshot()` is Some and `session_gone` Ok (reason `old session: {field}`);
  `create_quiet()` None; `container_state == Established` (anything else:
  `Stopped("the network container is not established")`, with the snapshot in the stop line). An ineligible
  frame clears `settle_from` and logs `create #{fires+1} waits: {reason}` when the reason differs from
  `last_wait`. The first eligible frame sets `settle_from` and logs today's `drive-create armed` line; after
  `LINK_SETTLE_FRAMES` (90) eligible frames in a row: fire.
- `fn create_quiet() -> Option<&'static str>` (first hit): `GameMan+0x10 != 0` "a load is requested";
  `join_speed::loading()` "a load is running"; `solo_rules::player_alive() != Some(true)` "the player is dead
  or not active"; `GameDataMan.boss_fight_active || boss_rules::held()` "a boss fight";
  `cutscene_watch::playing()` "a cutscene"; `pseudo_multi::ceremony_on()` "an NPC fight";
  `ending::requested()` "an ending is requested"; `instant_leave::riding()` "riding".
- Fire = today's block from the one-shot point to the end, with `fires += 1` in place of `fired = true`; a
  re-fire (`fires > 1` after the increment) logs the preflight line first. A `GetModuleHandle` failure counts
  as a false return. true -> `Up { host_frames: 0 }`, `fails = 0`. false -> `fails += 1`,
  `retry_after = frame + 600`; `!reset_failed_attempt(base)` -> `Stopped("a failed create cannot be reset")`;
  `fails >= 3` -> `Stopped("three creates failed")`; else `Idle`.
- Entering `Stopped(why)` logs `rehost — stopped: {why}` once ("skipped" keeps only its own line). Nothing
  else is called: `session_flow` reads `create_state()` and says it on screen.
- `pub(crate) fn note_mod_leave()` stores `LEFT_BY_MOD = true`. `pub(crate) fn host_reopened()` stores
  `HOST_REOPENED = true`. `pub(crate) fn create_state() -> CreateState` (`NotHost | Waiting | InFlight | Up |
  Stopped`) reads `CREATE_STATE`. `pub(crate) fn has_create_driver()`, `has_join_driver()`.

**Guest: `SessionJoinDriver`** (`session_repeat` off, or `drive_fire_solo` on a joiner (rig only): today's
body, with `JOINING_STOPPED`, `WAS_CLIENT`, `stop_joining()`; only the `JOIN_OK` test and the reader
`steam::game_lobby_from_host()` are added to it).
- New fields: `phase: Idle | Wanted(Req) | Joining(Req, u64 /*id*/, Instant) | InSession { serial: u32,
  gen: u64, id: u64, since: Instant }`, `settled_frames: u32`, `last_wait: String`;
  `Req { serial: u32, gen: u64, linked_at: Option<Instant>, attempt: u8, failed_at: Option<Instant>,
  cancelled: bool, gate_since: Option<Instant>, id_since: Option<Instant>, told_wait: bool, told_id: bool }`.
- `pub fn request_join(gen: u64) -> u32` (game thread, called by `coop::join`): lock `JOIN_INTENT`,
  `serial += 1`, store `gen`, `cancelled = false`, `taken = false`; call
  `crate::features::session_actions::clear_held_leave()`; return the serial.
  `pub fn cancel_join()`: `cancelled = true` when `serial != 0`. `pub(crate) fn join_state() -> JoinState`
  (`Idle | Wanted | Joining | Leaving | InSession`; Leaving = `Joining` with a cancelled request) and
  `pub(crate) fn home_settled() -> bool` read the statics; without a join driver they answer Idle / true
  (`!HAS_JOIN_DRIVER || HOME_SETTLED`).
- Every frame, in this order:
  1. `snapshot()`; None: return.
  2. Home settled: `settled_frames += 1` when all seven hold, else 0: `GameMan+0xBCA == 0`,
     `GameMan+0x10 == 0`, `!join_speed::loading()`, `instant_leave::idle()`, `G+0x1C == 0`, `G+0x1D == 0`,
     `countdown < 0.0`. `HOME_SETTLED = settled_frames >= 60`. (Also in the old body's place: computed before
     the body is chosen.)
  3. Lobby Client: `EVER_CLIENT = true`; when the phase is not `InSession`: `CLIENT_SESSIONS += 1`, phase
     `InSession { serial and gen of the current request (0 and coop::generation() when there is none), id of
     the join in flight (0 when none), since: now }`, and log the `Client, session #{k}` line (the bool is
     `session_by_handle`'s entry `+0x568 == id`).
  4. Intent: read a copy of `JOIN_INTENT`. `!taken`: set `taken`, log `join requested`, then by phase:
     `Idle` or `Wanted` -> `Wanted(new Req)`, `rearm_session_logs()`; `Joining(old, id, since)` ->
     `Joining(new Req with old.attempt, id, since)` (the join in flight is adopted); `InSession` -> its
     `serial` and `gen` take the new values. `cancelled` and its serial is the current request's: mark
     `req.cancelled`.
  5. The phase step below. 6. Store `JOIN_STATE`.
- `Wanted(req)`, in this order; a failing step logs `rejoin — waiting: {reason}` when the reason differs from
  `last_wait`, and returns:
  1. `req.cancelled` ("cancelled"), `coop::generation() != req.gen` ("a newer side-channel session"), or
     `!coop::session_flags().in_session` ("the side channel is off") -> `Idle`, log `request ended`.
  2. `JOINS_BLOCKED` or `!JOIN_OK` -> `Idle`, `session_flow::guest_cannot_join()`.
  3. In game, active player, `coop::is_linked()` (stamp `linked_at` the first time). 60 s after `linked_at`
     with the request still in `Wanted` -> end: `coop::leave_quiet()` if `coop::generation() == req.gen`,
     `session_flow::join_failed()`.
  4. Lobby 0, `G+8 == 0`, `G+0x1A == 0`, `!pseudo_multi::ceremony_on()`. A lobby of 2 or 5 here:
     `reset_failed_attempt`; if it cannot bring the lobby to 0 -> `JOINS_BLOCKED`, end,
     `guest_cannot_join()`.
  5. Holder. `holder == 0 && !VETO_FIELD_READ`: ok ("not landed yet": the first join lands it).
     `holder == 0 && VETO_FIELD_READ`: `JOINS_BLOCKED`, end, `guest_cannot_join()` (always: the game would
     read through null). Holder set: `ok = holder_vt_ok && holder_refs >= 1 && (HOLDER_LANDED == 0 ||
     (holder == HOLDER_LANDED && holder_conn == STANDUP_CONNECTION))`. `!ok && EVER_CLIENT`: `JOINS_BLOCKED`,
     end, `guest_cannot_join()`. `!ok && !EVER_CLIENT`: allowed, printed as `holder UNEXPECTED (...)` in the
     `clear to join` line. Refs >= 2 is printed and allowed. Nothing is ever written to the holder.
  6. Only when `EVER_CLIENT`: `session_gone` Ok (reason `old session: {field}`) and `HOME_SETTLED` (reason:
     the first of the seven readings that fails). While lobby is 0, protocol is not 0 and protocol <= 0x20,
     log once a second (10 lines per request) the four readings that defer the game's reset: table byte
     `u8 [IMAGE+0x2B9E870+protocol]`, `cutscene_watch::playing()`, `G+0x1E`, event bit
     `u8 [[IMAGE+0x3D6EED8]+8]+0x8A & 1` (each pointer null-guarded).
  7. `id = steam::game_lobby_from_host()` non-zero. While 0: stamp `id_since`; after 5 s call
     `session_flow::not_open_yet()` once per request.
  8. After a failed attempt: 3 s since `failed_at`.
  Steps 4 and 6 stamp `gate_since` while they fail; after 3 s `session_flow::join_waits()` once per request.
  Then log `clear to join` (every reading of steps 4-6, also on request 1) and run today's attempt block
  (from `self.attempts += 1` to the end of `on_frame`) with these differences only: `req.attempt += 1` in
  place of `self.attempts`; `JOIN_ATTEMPT` gets a process-wide count of wrapper calls; the log reads
  `drive-join attempt {req.attempt}/2`; the join data is always `id` (the host-SteamID fallback is gone).
- After the call: lobby TryToJoinSession or Client -> `Joining(req, id, now)`. Anything else = failed
  attempt (below).
- `Joining(req, id, since)`: lobby 4: wait; at 45 s one diagnostic line with the snapshot; nothing is forced.
  Lobby Client: step 3 above already moved the phase. Lobby 0 or 5: failed attempt. Any other lobby: wait.
- Failed attempt: `reset_failed_attempt`, log `attempt {k} failed (...)`. `req.cancelled` -> `Idle`, log
  `request ended: cancelled`. `req.attempt >= 2` -> end: `coop::leave_quiet()` if the generation still
  matches, `session_flow::join_failed()`. Else `Wanted(req)` with `failed_at = now`.
- `InSession`, lobby 0: log `session #{k} ended`, `Idle`, and `coop::leave_quiet()` when
  `coop::generation() == gen` (after an own leave the generation has moved on and nothing is called; after the
  host's close the side channel is dropped here, so the item reads Join and F9 works at once). "own leave" in
  the log = `session_flow::own_leave_within(10 s)`.

### 3. `session_flow.rs` (new; `mod session_flow;` in `lib.rs`)

Game thread except where a function says otherwise.
- `pub(crate) enum Role { Host, Guest, None }`; `pub fn role() -> Role` from the live config's
  `debug.auto_session` (`Host` / `Join` / `Off`).
- `pub fn active() -> bool`: `live(Live::SessionFlow) && solo_rules::modules_installed()` and, by role, Host:
  `session_probe::has_create_driver()`; Guest: `session_probe::has_join_driver()`; None: false. Where this
  spec says "the flow is active" it means this function. Not active: both items and F9 act as today.
- Statics: `WORLD_CLOSED: AtomicBool` (moved from `session_items`, whose `world_closed()` forwards);
  `pub(crate) static PLAYERS: AtomicU32`; `ENDED_AT`, `OWN_LEAVE: Mutex<Option<Instant>>`;
  `LAST_BYE: Mutex<Option<(u32, String, Instant)>>`; `PARTNER: Mutex<String>`; `HOST_VIEW`, `GUEST_VIEW:
  AtomicU8` (start values Opening and Home); `FAILED: Mutex<Vec<String>>`; the `say` queue;
  `END_PENDING: Mutex<Option<u64>>` (frame count of this module's own tick counter).
- `pub fn world_closed() -> bool`. `pub fn close_world(why: &str)` / `pub fn open_world(why: &str)`: store,
  and log `session_flow: world closed ({why})` / `world open ({why})` on the edge only (any thread: the
  ending hook calls `close_world`). `open_world` also calls `session_probe::host_reopened()` and
  `session_actions::clear_held_leave()`.
- `pub fn note_own_leave()` stamps `OWN_LEAVE`; `pub(crate) fn own_leave_within(d: Duration) -> bool`;
  `pub(crate) fn ended_within(d: Duration) -> bool` (reads `ENDED_AT`).
- `pub const KIND_SESSION: u8 = 40` (unused today; the highest kind in use is 31); codes `BYE_LEFT = 1`,
  `BYE_HOST_CLOSED = 2`, `BYE_QUIT = 3`.
- `pub fn tick_facts()`, called by `SessionActionsTick::on_frame` every frame right after
  `world_load::tick()`, modules or not (it only reads the session manager through `sdk`): store `PLAYERS`
  (roster size, 0 without a manager); stamp `ENDED_AT` on a frame whose lobby is neither Host nor Client
  when the frame before was one of them.
- `pub fn tick()`, called from `module_ticks` immediately before `session_items::tick()`. Log
  `session_flow: role {host|guest|none}` once. Then, when `active()`:
  1. Goodbyes: for each event of `progress::take_session()` store `LAST_BYE = (id, who, now)` and log
     `session_flow: goodbye from {peer tag}: {left|host closed|quit}`. A goodbye starts nothing.
  2. `PARTNER`: while the roster has another entry with a non-empty Steam name, store it.
  3. Views (below), stored in the two `AtomicU8`; a change logs `session_flow: {role} {from} -> {to}` and
     queues the sentence of `message_for`.
  4. `FAILED` drained into `say` (text rule below). 5. The `say` queue.
- Pure `fn host_view(closed, lobby, players, side_open, create_state) -> Closed | CannotOpen | Opening | Open |
  WithGuest`, first match: `closed` -> Closed; lobby Host and `players >= 2` -> WithGuest; lobby Host and
  `side_open` -> Open; `create_state == Stopped` -> CannotOpen; else Opening. `side_open` =
  `coop::lobby_open()` (section 7).
- Pure `fn guest_view(join_state, coop_in_session, linked, lobby, protocol, world_type, settled, ever_client)
  -> Home | Searching | Joining | InWorld | Returning`, first match: lobby Client and protocol 6 -> InWorld;
  lobby 4, lobby Client, or (`join_state` Wanted / Joining / Leaving and `linked`) -> Joining; `join_state`
  Wanted, or `coop_in_session && !linked` -> Searching; `ever_client` and (lobby != 0 or world type != 0 or
  `!settled`) -> Returning; else Home. Inputs: `session_probe::join_state()`, `coop::session_flags()`,
  `coop::is_linked()`, the snapshot's lobby / protocol, `GameMan+0xBCA`, `session_probe::home_settled()`,
  `EVER_CLIENT`.
- Pure `fn message_for(role, from, to, lobby_is_host: bool) -> Msg` (`Msg` = `None | Text(&'static str) |
  PartnerGone | SessionEnd`):
  - host -> Open from Closed / Opening / CannotOpen: "Your world is open. Waiting for your partner."
  - host WithGuest -> Open, or WithGuest -> Opening with `lobby_is_host`: `PartnerGone`.
  - host Open / WithGuest -> Opening without `lobby_is_host`: "Your world's session ended. Opening it
    again..."
  - host -> Closed: "Your world is closed."
  - host -> CannotOpen: "Your world cannot be opened again in this game session. Restart the game." (once
    per process).
  - guest Home / Returning -> Searching: "Looking for your partner's world..."; -> Joining from Home /
    Searching / Returning: "Found your partner. Joining their world..."; -> InWorld: "You joined {name}'s
    world."
  - guest InWorld -> anything but InWorld: `SessionEnd`.
  - guest Returning -> Home: "You are back in your own world."
  - everything else: `None`.
- `PartnerGone` and `SessionEnd` set `END_PENDING` in place of a sentence. Each tick with a pending end,
  pure `fn end_sentence(role, bye: Option<u32> /*code, at most 5 s old*/, own_leave: bool /*within 5 s*/,
  waited_frames: u64) -> Option<EndSentence>`:
  - host: bye `BYE_LEFT` or `BYE_QUIT` -> "{name} left your world. Your world stays open."; else after 90
    frames "{name} lost connection. Your world stays open."
  - guest: `own_leave` -> "You left {name}'s world."; bye `BYE_HOST_CLOSED` or `BYE_QUIT` -> "{name} closed
    their world."; else after 90 frames "The connection to {name}'s world was lost."
  The sentence is said once and the pending end cleared.
- Also said: on each change of `world_load::seq()` while the host view is Closed, at most once a minute:
  "Your world is closed. Use Co-op: Open World or press {connect key}."; a side-channel silence edge
  (`coop::session_status().phase` becomes / stops being `ContactLost`) with the game session up: "The co-op
  link to {name} is unstable." / "The co-op link is back." (message only).
- Calls from the drivers and from `session_actions` (each only queues a sentence): `not_open_yet()` "Your
  partner's world is not open yet. Waiting..."; `join_waits()` "Joining as soon as your own world has
  settled..."; `join_failed()` "Could not join your partner's world. Try again."; `guest_cannot_join()`
  "Joining again needs a game restart."; `leave_refused()` "Leaving is not available with this game
  version."; `pub fn driver_failed(why: &str)` (driver thread: only pushes into `FAILED`, cap 8), said as
  "No open world found. Ask your partner to open their world, then try again." when the text is the join
  search's ("No open world found with this password."), as the reason text otherwise.
- `pub fn say(text: String)`: a queue of at most 8 (the oldest is dropped with a log line); one message per
  2 s, only in gameplay with an active main player; `coop_messages::show` returning false is tried again
  every 30 frames for 10 s, then the text is logged as not shown and dropped. `{name}` = `PARTNER`, else the
  last goodbye's name, else "Your partner". `say` works with the flow not active too (section 5 uses it);
  its queue is emptied by `tick()`, so it needs the modules.
- `pub fn item_used(which: u8, why: &'static str)` (1 host item, 2 guest item) runs pure
  `fn item_action(role, which, view) -> OpenWorld | Join | Leave | Say(&'static str) | Nothing`:
  - host, host item: Closed -> OpenWorld; CannotOpen -> Say(the restart sentence); Opening / Open /
    WithGuest -> Leave.
  - guest, guest item: Home -> Join; Searching / Joining / InWorld -> Leave; Returning -> Say("Still
    returning to your own world. Try again in a moment.").
  - host, guest item: Say("Co-op: Join World is your partner's item. You host: use Co-op: Open World /
    Close World."). Guest, host item: Say("Only the host opens a world. Use Co-op: Join World."). Both log
    `session_flow: wrong item (...)` and do nothing else.
  Doing it: OpenWorld and Join first need `steam_ready::status() == Ready && playstate::in_gameplay()`, else
  say "Co-op is not ready yet. Try again in a moment." OpenWorld: `open_world(why)`, then
  `coop::host(&state::snapshot())` unless `coop::session_flags().in_session`. Join:
  `coop::join(&state::snapshot())`. Leave: `session_actions::leave_session_now(why)`.
- `pub fn key_connect()` (F9; `why` = "F9"): host -> the host item's action in Closed or CannotOpen, nothing
  otherwise; guest -> the guest item's action in Home or Returning, nothing otherwise.
- `pub fn item_name(which: u8) -> ItemName` from the stored views (any thread): host item on a host
  `HostOpen` "Co-op: Open World" (Closed, CannotOpen), `HostOpening` "Co-op: Opening World..." (Opening),
  `HostClose` "Co-op: Close World" (Open, WithGuest); guest item on a host `GuestNotYours` "Co-op: Join
  World (your partner's item)". Guest item on a guest `GuestJoin` "Co-op: Join World" (Home),
  `GuestReturning` "Co-op: Returning..." (Returning), `GuestLeave` "Co-op: Leave World" (others); host item on
  a guest `HostNotYours` "Co-op: Open World (the host's item)".

### 4. `features/session_actions.rs`

- `on_frame`, in this order: the held leave (below); `world_load::tick()`; `session_flow::tick_facts()`;
  the module ticks (when installed), with `session_flow::tick()` immediately before `session_items::tick()`;
  the F10 edge -> `leave_session_now("F10")`; the action queue as today.
- `static LEAVE_HELD: Mutex<Option<Instant>>`; `pub(crate) fn clear_held_leave()` (logs `held leave dropped:
  a new request` when one was held).
- `pub(crate) fn leave_session_now(why: &'static str)` ("F10", "item", "ending", "host alone"). The four
  other callers pass their word: `ending::tick` "ending", `solo_rules::host_alone_check` "host alone",
  `session_items::act` "item" (twice). `session_repeat` off: today's body. On:
  1. log `leave: {why} (role {role}, lobby {lobby:?})`.
  2. Role Host and `why != "host alone"`: `session_flow::close_world(why)`. Role Guest or None:
     `session_probe::cancel_join()`, `session_probe::stop_joining()` (read only by the old join body),
     `session_flow::note_own_leave()`.
  3. `leave_game_session()`.
  4. Unless "host alone": `coop::leave_with(code, flag_sync::own_name())`, code `BYE_HOST_CLOSED` for role
     Host, `BYE_LEFT` otherwise. A host-alone leave keeps the side channel and its lobby.
  Steps 2 and 4 run whatever step 3 answered.
- `fn leave_game_session() -> Called | Held | Leaving | NoSession | Refused`:
  `!stay_connected::leave_entry_ok()` -> Refused: log `leave: refused — the leave entry does not read as
  expected`, `session_flow::leave_refused()` (this test is made in the old body too, before its call).
  Lobby Host / Client: `session_probe::note_mod_leave()`, `stay_connected::allow_next_leave()`, today's
  `leave-session key: leaving the co-op session (lobby state ...)` line, the call -> Called. Lobby 1 / 4:
  `LEAVE_HELD = Some(now)`, log `leave held: lobby {lobby}`, none of the three -> Held. Lobby 7: Leaving.
  Else NoSession.
- The held leave, first thing in `on_frame`: lobby Host / Client -> take it, log `held leave issued after {n}
  frame(s)` and run the Host / Client branch of `leave_game_session()`; lobby 0 / 2 / 5 / 7, or 45 s old ->
  take it, log `held leave dropped: lobby {lobby}`; lobby 1 / 4: keep.

### 5. `session_items.rs`

- `tick`: `act(used)` when `!session_flow::active()`; otherwise `session_flow::item_used(used, "item")`.
- `act`: `WORLD_CLOSED.store(true / false)` become `session_flow::close_world("item")` /
  `open_world("item")`; the two leave calls pass "item". `fn toast(text)`: also
  `session_flow::say(text.to_string())` when `live(Live::SessionFlow)`.
- `text_for(.., Text::Name)`: when `session_flow::active()`, the string of `session_flow::item_name(which)`;
  four new fields in `Strings` for the four new names (`HostOpening`, `HostNotYours`, `GuestReturning`,
  `GuestNotYours`); the other four exist.
- `install`: before anything else compare `flag_sync::GIVE_ITEM_PROLOGUE` (make it `pub(crate)`) at
  `GIVE_OFFSET`; the result goes into new `GIVE_OK: AtomicBool`; a mismatch logs one line and does not stop
  the rest of `install`. (`session_items::install` runs before `flag_sync::install` in `solo_rules::install`,
  so the entry is still unhooked.) `give` returns without calling when `!GIVE_OK`, with one line per
  process.
- `stamp`: also log the stamped row's bytes at `+0x3C, 3E, 42, 43, 48, 49, 4A, 6C, 6F, 79, 80, 82, A0`.

### 6. `features/auto_session.rs`

- First thing in `on_frame`, before the `MAX_ATTEMPTS` test, when `session_flow::active()` and
  `function_key_code(connect_key)` is Some: read the key (`GetAsyncKeyState`), and on a press edge with
  `this_game_in_front()` call `session_flow::key_connect()`. `key_down` is updated every frame. Both roles.
- Also there, role Host: while `coop::session_flags().in_session && coop::is_linked()`: `attempts = 0`.
- Host, the rest: unchanged (`session_items::world_closed()` keeps its name and forwards).
- Join, flow active and a connect key set: the `join_wanted` / attempt block is skipped (the edge above is
  the only way a join starts). The prompt: `session_flow::say(format!("Press {key} to join your partner's
  world."))` once per `world_load::seq()` value while the guest view is Home and Steam is ready.
- Join, flow active and no connect key: the old block, only in view Home and with `RETRY_GAP` between
  attempts. Flow not active: the old block as it is.

### 7. `coop.rs`

- `pub fn generation() -> u64` (`SESSION_GEN`). `pub fn lobby_open() -> bool`: `SESSION` is `Hosting` or
  `Connected` and `IS_HOST`. `start_session` returns its generation; `join()` then calls
  `session_probe::request_join(gen)` under `session_repeat`.
- `static BYE: Mutex<Option<(u64, u32, String)>>`. `pub fn leave_with(code: u32, who: String)`: store
  `(SESSION_GEN before the bump, code, who)`, then today's `leave()`. `pub fn leave_quiet()`: clear `BYE`,
  then `leave()`. `shutdown_and_wait` stores `(generation, BYE_QUIT, String::new())` before its bump.
  `run_session`'s stale exit: take `BYE`; when its generation is this driver's and `linked` is true,
  `session.broadcast(session.peer_mut().progress(KIND_SESSION, code, who))` and log `coop: said goodbye
  (code {n})`; then return as today. `run_discovery`'s stale exits take a `BYE` of their generation and
  drop it.
- `fail_session` also calls `session_flow::driver_failed(&why)` (after its stale test).
- The host keeps its lobby: `run_session` takes `discovery: &mut LobbyDiscovery` and returns `Ended |
  PeerLeft`. `PeerLeft` only for a host under `session_repeat`: once a second, `discovery.peer_present(peer)`
  false on 3 checks in a row AND `session_flow::PLAYERS < 2`. Missing from the lobby but still in the game
  session: log `coop: the partner left our lobby but is still in the game session; link kept` once per
  absence, link kept. `run_discovery` wraps its discovery loop and the session in one loop: on `PeerLeft`
  (and not stale) `SESSION = Hosting`, `PHASE = Linking`, the waiting banner, log `coop: our partner left the
  lobby; back to waiting (lobby kept)`, then the discovery loop again with no setup deadline
  (`deadline = None`, `hosting_since = Some(now)`, `nudged = true`). `Ended` returns; the lobby is left only
  when `run_discovery` returns (the `Drop`).
- Forwarded logs, under `session_repeat`: `begin_attempt` no longer clears `FORWARDED_LOGS` nor calls
  `clear_current_run_forwarded_logs()`; a process-wide `LINKS: AtomicU32` counts `run_session` entries, and
  from the second on the run id passed to `stage_forwarded_logs` is `"<run>-L<n>"`.
- In the session loop, log `coop: peer re-linked with a new nonce; sequence gates reset` once per change of
  `session.peer().relinks()`.

### 8. `steam.rs`

- `pub fn host_session_ended()` (game thread): `GAME_LOBBY_TO_PUBLISH = 0`, `HOST_DEST_TO_PUBLISH = None`,
  `PASS_TIME_FROM_GUESTS` cleared. `PASS_TIME_SEEN` untouched.
- `LobbyDiscovery::start` takes the generation (new field `generation: u64`); `run_discovery` passes its
  own.
- `exchange_game_lobby` under `session_repeat`:
  - Hosting: pure `fn game_lobby_publish(to_publish: u64, last: u64) -> Option<String>`: equal -> None;
    `to_publish == 0` -> "0"; else its hex. A published "0" logs `coop: withdrew the game's session lobby
    (usc_game=0)` and sets `game_lobby_last = 0`. `usc_dest`: when `HOST_DEST_TO_PUBLISH` is None and
    `dest_last` is not empty, publish "" and clear `dest_last`. In the rest-count scan, `!seen` stores
    `u32::MAX` into `GUEST_RESTS_FROM_GUESTS`.
  - Joined: every exchange store `(generation, id, dest, resets)` into new
    `FROM_HOST: Mutex<(u64, u64, Option<String>, u32)>` (start value `(0, 0, None, u32::MAX)`); "0" or "" as
    `usc_game` is id 0 (log `coop: the host has no game session right now (usc_game=0)` on the change from
    non-zero), "" as `usc_dest` is None, an unparsable `usc_reset` is `u32::MAX`. The old three statics are
    not written.
  - Readers `pub fn game_lobby_from_host() -> u64`, `host_dest_from_host() -> Option<String>`,
    `world_resets_from_host() -> u32`: under `session_repeat` they answer from `FROM_HOST` when its
    generation equals `coop::generation()`, else 0 / None / `u32::MAX`; with the switch off they read the
    old statics. Every reader moves to them: `session_probe.rs` `host_dest()` and both join bodies,
    `solo_rules.rs` `world_resets`, `boss_rules.rs` `partner_rests`.
- `fn peer_present(&self, peer: u64) -> bool`: `Role::Hosting { lobby }`: the member scan of
  `poll_host_members` for that id; any other role: true.
- `leave()`, `Role::Hosting`, under `session_repeat`: `set_lobby_data` `usc_pw` "", `usc_game` "0",
  `usc_dest` "" before `leave_lobby`.
- `handle_list`, `Role::HostChecking` with a match, under `session_repeat`: new field
  `host_match_since: Option<Instant>` (stamped at the first match, cleared when a list comes back empty);
  pure `fn host_exists_verdict(first_seen: Instant, now: Instant) -> Wait | Fail` (Fail at 8 s). Wait: log
  `coop: a lobby with this password is still listed; checking again` once per discovery and return None
  (the role stays `HostChecking`, `maybe_request_list` lists again on its 2 s pace). Fail: today's failure.

### 9. Smaller files

- `progress.rs`: `static SESSION_RECEIVED: Mutex<Vec<ProgressEvent>>` (cap 32); `deliver` moves events of
  kind `session_flow::KIND_SESSION` there in place of `RECEIVED`; `pub fn take_session() -> Vec<ProgressEvent>`.
  Goodbyes never pass through `OUTGOING`.
- `coop_messages.rs`: `pub fn show(text: &str) -> bool`: needs `BASE != 0`, `SHOW_PROLOGUE` and
  `MENU_STRING_PROLOGUE` (not `ARMED`); the show call is typed `-> u8` and the result is `!= 0`; logs
  `coop_messages: shown (queued={bool}): {text}`; on a failed test logs `coop_messages: not shown ({why}):
  {text}` at warn level and returns false. `drop_it`: `hide = (session || (live(Live::SessionFlow) &&
  session_flow::ended_within(10 s))) && live_hide_coop_messages()`.
- `stay_connected.rs`: `static LEAVE_ENTRY_OK: AtomicBool`; `pub(crate) fn check_leave_entry(image: usize)
  -> bool` compares `LEAVE_SESSION_PROLOGUE` at `image + LEAVE_SESSION_OFFSET` (through `charted_bytes_ok`,
  its warning on mismatch) and stores the result; called once from `session_probe::install_hooks`'s boot
  check, which runs before every hook on that entry and whatever `gameplay.stay_connected` says.
  `pub(crate) fn leave_entry_ok() -> bool`. `install` is unchanged.
- `instant_leave.rs`: `pub(crate) fn idle() -> bool` (`STAGE` holds None); `pub(crate) fn riding() -> bool`
  (the ride read `blocked` makes: `main_player()`, then the three pointers and the `i32 +0x50 != 0`).
- `ending.rs`: `pub(crate) fn requested() -> bool`: `solo_rules::modules_installed() &&
  request_on().is_some()`. `gate_check`, first thing inside its closure, under `session_repeat`: when
  `session_flow::role()` is Host and `request_on()` is Some, `session_flow::close_world("ending")` (also
  with no session: the hook then goes on as today). `tick` calls `leave_session_now("ending")`.
- `unseamless-core/src/peer.rs`, `Hello` arm, before the insert: when `peer_nonces` holds a different nonce
  for `from`, `forget(from)` on `action_gate`, `log_gate` and `progress_gate` and `relinks += 1` (new field
  `relinks: u64`); `pub fn relinks(&self) -> u64`. Unconditional (the core has no live switches).
- `docs/PORT-2.7.2.0.md`: one new item with the static findings above.

### 10. Order in a frame, and threads

Game thread, FrameBegin, in the order the features are built (`app.rs` `build_features`):
1. `StayConnectedTick` arms.
2. `SessionActionsTick`: the held leave; `world_load::tick`; `session_flow::tick_facts`; module ticks
   (`solo_rules::tick` with the host-alone rule; `session_flow::tick`: goodbyes, views, sentences;
   `session_items::tick`: item use); the F10 edge.
3. The create or join driver (sees a leave or a request of step 2 in the same frame).
4. `auto_session` (F9; sees `WORLD_CLOSED` of step 2: no same-frame re-host).

Nothing depends on that order being kept: every hand-off is a static written before the call that needs
it, so another order only moves a reaction to the next frame.

Other threads:
- The co-op driver thread (`run_discovery` / `run_session`) reads `SESSION_GEN`, `BYE`,
  `session_flow::PLAYERS` and the `_TO_PUBLISH` statics; writes `FROM_HOST`, `GUEST_RESTS_FROM_GUESTS`,
  `progress`'s queues and `session_flow::FAILED`. It calls no game function.
- The game's session code (the hooks on `Fail`, the veto method and the reload steps) writes only atomics
  and `HOLDER_LANDED`. `rearm_session_logs` may run while one of them fires: every value is an atomic or
  `JOIN_POLL_LAST`'s mutex, and a lost log line is the worst case.
- The text getters read the two view bytes. `ending`'s hook calls `close_world` (an atomic and a log line).
- Game functions are called only on the game thread: the two wrappers and the reset from the drivers'
  `on_frame`, `leave_session` from `SessionActionsTick::on_frame`, the message queue from `say`.

## Live switches

Default on, appended in this order:
- `session_repeat`: "the host's game session is made again and a guest joins again in the same game process
  once the old session is fully gone; a leave during a join is held; the published session lobby is
  withdrawn when the session ends (session_probe.rs)"
- `host_keeps_session`: "the host's game session stays up when its last guest leaves (needs stay_connected),
  so the same guest comes back without a new session (solo_rules.rs)"
- `session_flow`: "the session items follow the configured role, F9 / F10 match them, and every state is said
  on the game's message line (session_flow.rs)"

Not behind a switch (bug fixes): one hook on `0x1423FF8B0` and the removed swallow lever, the hook registry,
the boot byte checks (wrappers, reset, leave entry, give), the peer nonce reset, `show`'s return value and
gating, `rests_step`.

## Log lines

Host, prefix `session-probe: rehost — `:
- `session #{n} ended (lobby {lobby}, by the mod: {bool})`
- `still waiting: {field} | {snapshot}`
- `old session fully gone {f} frame(s) after its end | {snapshot}`
- `create #{n} waits: {reason}`
- `create #{n} preflight: container established | {snapshot}`
- `stopped: {why}` (with `| {snapshot}` for the container reason)

Guest, prefix `session-probe: rejoin — `:
- `join requested #{serial} (side-channel generation {gen})`, with ` — adopts the join in flight` when it did
- `waiting: {reason}`
- `clear to join #{serial} | {snapshot} | world {w} instant_leave {idle|busy} | holder {not landed yet | ok
  refs={n} wraps standup | UNEXPECTED vt_ok={b} refs={n} landed={b} conn={b}}`
- `Client, session #{k} of this process (joined lobby equals the published lobby: {bool})`
- `attempt {k} failed ({why}; join-poll status {status:#x}; lobby now {lobby})`
- `session #{k} ended ({own leave | ended by the game}) after {s} s | {snapshot}`
- `protocol reset deferred: table[{p}]={a} cutscene={b} [G+0x1E]={c} event bit={d}`
- `still joining after 45 s | {snapshot}`
- `request #{serial} ended: {why}`
- `joins blocked: {why} | {snapshot}`

Others:
- `session-probe: hook refused — {name} at {addr:#x}: {already hooked | entry is a jump out of the game}`
- `session-probe: join_swallow_fail is retired (ignored)`
- `session-probe: reset after a failed attempt (lobby {before} -> {after})`
- `session-probe: host session not found in the registry (count {n}, handle {h:#x}, states {..})`
- byte mismatches: `prologue_ok`'s existing line (`session-probe: {name} at {addr:#x} reads .., expected ..`)
  with the names `create wrapper`, `join wrapper`, `session reset`, `session Fail`; `stay-connected:`'s
  existing line for the leave entry; `session_items: the direct item give at {addr:#x} does not read as
  expected; the items are not given`
- `leave: {why} (role {role}, lobby {lobby})`; `leave: refused — the leave entry does not read as expected`;
  `leave held: lobby {lobby}`; `held leave issued after {n} frame(s)`; `held leave dropped: lobby {lobby}`;
  `held leave dropped: a new request`
- `session_flow: role {host|guest|none}`; `session_flow: {role} {from} -> {to}`; `session_flow: world closed
  ({why})`; `session_flow: world open ({why})`; `session_flow: wrong item ({role} used the {other} item)`;
  `session_flow: goodbye from {tag}: {left|host closed|quit}`; `session_flow: not shown after 10 s: {text}`;
  `session_flow: message dropped (queue full): {text}`
- `coop: said goodbye (code {n})`; `coop: withdrew the game's session lobby (usc_game=0)`; `coop: the host
  has no game session right now (usc_game=0)`; `coop: our partner left the lobby; back to waiting (lobby
  kept)`; `coop: the partner left our lobby but is still in the game session; link kept`; `coop: peer
  re-linked with a new nonce; sequence gates reset`; `coop: a lobby with this password is still listed;
  checking again`
- `solo_rules: the host is alone since its guest left — its world stays open (session kept)`
- `coop_messages: shown (queued={bool}): {text}`; `coop_messages: not shown ({why}): {text}`
- unchanged and still relied on: `drive-create armed`, `drive-create skipped`, `drive-create returned`,
  `drive-join attempt`, `drive-join returned`, `leave-session key: leaving the co-op session`,
  `host game session lobby read`, `gate-trace hooked session-wait`.

## Tests

Pure, host-run:
- `session_probe`: `session_gone_names_the_first_field_still_set` (each field alone; lobby 7, 2, 5 never
  pass); `container_state_needs_holder_vtable_count_and_bit`; `create_phase_table` (the first fire ignores
  the re-fire gates; a first create that returned false waits 600 frames and then needs them; Up + Host
  stays; Up + lobby 7 -> Draining; Draining with count 1 stays and stops at 1800 frames; gone -> Idle; a
  closed world never fires; three failures stop; reopening clears the counters; a minute as Host clears
  `self_ended`); `join_gate_first_request_keeps_only_the_build_16_tests`;
  `join_gate_after_a_session_needs_gone_and_settled`; `holder_gate_three_states` (null before the first
  lever passes; null after it blocks; foreign or count 0: printed before the first Client, blocking after
  it; count 2 passes); `join_phase_table` (request -> join; cancel then request; request then cancel; a
  request while Joining adopts the join; lobby Client in any phase -> InSession; a leave while Joining ends
  the request; failed attempt -> 3 s -> attempt 2 -> end; an older generation ends the request without
  leaving the newer link); `a_second_hook_or_a_jump_out_of_the_image_is_refused` (a jump inside the image
  is allowed; `FF 25` with a non-zero displacement is allowed).
- `session_flow`: `host_view_table` (Host without the password lobby reads Opening); `guest_view_table` (a
  fresh guest is Home, never Returning; every row of the first-match order); `item_action_table` (a wrong
  item gives a sentence and nothing else); `message_for_table`; `end_sentence_waits_for_the_goodbye` (left /
  closed / own leave at once; lost only after 90 frames).
- `steam`: `game_lobby_publish_withdraws_with_zero`; `from_host_is_read_only_in_its_generation`;
  `a_listed_lobby_fails_the_host_only_after_8_s`.
- `solo_rules`: `a_guest_back_with_a_lower_rest_count_resets_nothing` (`rests_step`: 2 -> MAX -> 0 gives no
  reset; 2 -> 3 gives one); table lengths, the three names last, all on.
- `progress`: `session_messages_have_their_own_queue`.
- `unseamless-core peer`: `a_relinked_peer_with_a_new_nonce_gets_fresh_sequence_gates` (progress to seq 50, new
  nonce, seq 1 accepted; the same nonce re-asserted resets nothing).

The phase tables need the drivers' decisions as pure functions over plain inputs (`fn create_step(phase,
inputs) -> (phase, CreateDo)`, `fn join_step(phase, inputs) -> (phase, JoinDo)`); `on_frame` reads the game,
calls them and carries out the answer.

## One-run proof

One session, both logs. Every item step has a key that does the same (guest F9 / F10, host F9 / F10), so a
missing `goods ... used` line does not end the run; it names the item hook as the fault.

1. Boot both. Exactly one `gate-trace hooked session-wait`; no `session-fail` line; `join_swallow_fail is
   retired` on the guest; no `hook refused` line and no `reads ..., expected ...` line for the create
   wrapper, join wrapper, session reset, session Fail or leave entry. Settles: the double hook is gone, the
   two guard patterns derived from the listing are right, and no working hook was refused.
2. Guest presses F9. Guest: `join requested #1`, `clear to join #1 | ... count 0 ... | holder not landed
   yet`, `drive-join attempt 1/2`, `lobby=Client`, `instant_join: in the host's world`. Host: `host game
   session lobby read` (and no `host session not found in the registry`). Settles: the first join is
   unchanged; the registry walk finds the host's session; prints the fresh value of every reading that is a
   hard gate later.
3. Guest uses Co-op: Leave World. Guest: `session_items: goods ... used ... (local true`, `leave: item (role
   guest`, `session #1 ended (own leave)`, `instant_leave: home in place`, then `instant_leave: the game's
   trip home ... skipped` or `... did not come ...`; screen "You left {name}'s world.", then "You are back
   in your own world." Host: `session_flow: goodbye from ...: left`, screen "{name} left your world. Your
   world stays open.", `solo_rules: the host is alone ... (session kept)`, about 10 s later one
   `stay-connected: suppressed ... caller=0x...cb37b5`, `coop: our partner left the lobby; back to waiting
   (lobby kept)`, and NO `rehost — session` line. Settles: the item works; the guest's own leave with the
   in-place switch; whether the game queues its trip home after an own leave.
4. A minute later the guest uses Co-op: Join World. Guest: `join requested #2`, `clear to join #2 | lobby 0
   protocol 0 ... count 0 ... | world 0 instant_leave idle | holder ok refs=1 wraps standup`, `Client,
   session #2 of this process (...: true)`, a second `instant_join: in the host's world`. Host: `players=2`
   with no second `drive-create` line. Settles: the guest's registry slot was removed, the holder was kept
   and its count came back (another `refs` value names the count convention), a second join and a second
   instant join in one process, the kept host session. `waiting: old session: registry count`, `holder
   UNEXPECTED` or `joins blocked` disproves the static reading and names it.
5. Host uses Co-op: Close World. Host: `leave: item (role host, lobby Host)`, `session_flow: world closed
   (item)`, `rehost — session #1 ended (lobby OnLeaveSession, by the mod: true)`, `rehost — old session
   fully gone F frame(s) ... inline true cap 16 count 0 ... vt_ok true refs 1 ...`, no `auto-session:
   opening world` line; screen "Your world is closed." Guest: the passive end lines of 12-04,
   `session_flow: goodbye from ...: host closed`; screen "{name} closed their world." Settles: the host's
   count returns to 0 and after how many frames; the inline array; the holder kept on the host.
6. Guest presses F9. Screen "No open world found..." about 20 s later; no `drive-join attempt`. Settles: no
   join to a dead lobby.
7. Host uses Co-op: Open World. Host: `session_flow: world open (item)`, no "already open" failure,
   `drive-create armed`, `rehost — create #2 preflight: container established`, `fabricate-slot-array —
   already sized`, six `ADD-MEMBER REACHED`, NO second `drive-establish — calling`, `drive-create returned
   true`, `lobby=Host`; screen "Your world is open. Waiting for your partner." Settles: a second create in
   one process. A `rehost — stopped:` or `create #2 waits:` line names the reading that held it.
8. Guest presses F9. Host: `coop: published the game's session lobby` after the link. Guest: `Client, session
   #3`. Settles: a join into the second session with the new id.
9. Each player uses the other item once: `session_flow: wrong item (...)`, the sentence, no `coop:` or
   `leave:` line after it.
10. Guest presses F10, F9, and F10 again as soon as "Found your partner. Joining their world..." shows. The
    guest must end in its own world: `leave held` then `held leave issued`, or a plain `leave: F10` in lobby
    Client. Settles: a leave during a join never ends inside the host's world.
11. Guest joins, then closes its game with Alt+F4. Host: roster 2 -> 1; lobby stays Host; screen "{name}
    lost connection. Your world stays open.", or "{name} left your world. Your world stays open." after a
    `session_flow: goodbye from ...: quit` line. Settles: a closed game, and whether Alt+F4 still says
    goodbye.
12. Host presses F10, then Quit Game. `leave: F10`; exactly one `teardown-handler` line in the whole host
    log, at exit.

Both players note whether they read the messages shown with no session ("Your world is closed.", "You are
back in your own world.", "Looking for your partner's world..."); each has a `coop_messages: shown
(queued=...)` line. Settles: the message line outside a session. If they are not seen, the item names still
carry every state; a second surface is then a separate piece of work.

## Not doing / still unknown

- Not doing: rebuilding the container after the game's own cleanup (a Steam outage): the driver stops and the
  host is told to restart. Not doing: role swap at run time, more than one guest, the overlay menu actions.
- The guard bytes for `0x1423FF8B0` and `0x140CB69B0` were derived from the instruction listing, not read
  from the executable (`mov rbx, rcx` in the second has two encodings; `48 8B D9` is assumed). Confirm both
  with the port tool before coding the constants; a mismatch only disables that hook / call, and proof step
  1 shows it.
- Never run in a game: a second create in one process; a guest's own leave with the in-place switch; a
  second join after it; the items themselves. Steps 3, 4 and 7 settle each.
- Whether the game queues its trip home after a guest's OWN leave. If not, a re-join waits until
  instant_leave gives up (up to 30 s); the time of `clear to join #2` shows it. Shortening that wait needs
  the answer first.
- The return convention of the reference drop `0x141EBD760` (outside the listings). `refs=` in steps 4 and 5
  settles it; the gates never write the count.
- The held leave's window (lobby 4 lasts about 10 frames) cannot be hit on purpose; it is covered by its
  table test, and step 10 only proves the outcome.
- A host alone in a kept session for more than 35 s after a guest left is in no log (before its first guest
  it is the normal state). Step 3 to step 4 lasts a minute for that reason.
- Which reading held the guest at "lobby None, protocol Ingame" for 25.7 s on 12-03. The join waits and the
  `protocol reset deferred` lines name it if it happens again.
- Per-guest latches in flag_sync, boss_rules, items_both and grace_map on a host whose lobby state no longer
  changes between guests were only sampled. The second guest join must repeat the first one's module lines
  (`has joined your Unseamless session`, `host claimed N block(s)`).
- Whether the game's message line shows a queued message with no session (the closing paragraph of the
  proof), and whether Alt+F4 reaches `SteamAPI_Shutdown` (step 11).
- Whether an ending / next-journey request flag (20-24, 30) can stay on after the game's own check took it.
  While one is on, the host's world closes again as soon as it is opened, and `create #n waits: an ending is
  requested` names it.

## Implementation notes

Added 2026-12-04, when the spec was implemented (built, NOT run in game; PORT item 91).

- Guard bytes: `SESSION_FAIL_PROLOGUE` (16 bytes at `0x1423FF8B0`) and `SESSION_RESET_PROLOGUE` (14 bytes at
  `0x140CB69B0`, `mov rbx, rcx` is `48 8B D9`) were confirmed with `scripts/port/peek.cjs` against the 2.7.2.0
  executable; `check-source.cjs` lists both as `matches`, names `0x1431FE7E0` as the RTTI vtable of
  `SocketManagerHolder@DLNR3D`, and reports no failure.
- Numbers taken: Live arrays 91 -> 94 (the hooks spec had taken one), `LIVE_FILE_STAMP` `[defaults 2026-12-04e]`
  (the next letter of the stamp in the tree, not `2026-12-05a`), `KIND_SESSION` 40, PORT item 91.
- The hooks spec (04) was implemented first and had already made the one `session-wait` hook, its guard and the
  read-only `log_session_fail`, and removed the decoy and its counters. Left for this spec and done here:
  `SWALLOW_FAIL`, `NO_SESSION_ID`, the `rdx` swap, the `retired` line. The guard's warning keeps 04's name
  (`session-probe: session-wait at ... reads ...`), not `session Fail`.
- `gen` is a reserved word in this edition: `JoinIntent`, `Req` and `InSession` name the field `generation`.
- The two step functions: `create_step(CreateCore, &CreateInputs) -> (CreateCore, CreateDo)` with
  `create_after_fire` for the wrapper's answer, and `join_step(JoinPhase, &JoinInputs) -> (JoinPhase, Vec<JoinFx>)`
  with `join_after_call`. `CreateCore` holds the phase and its counters (`fires` is counted before the call).
  `on_frame_repeat` carries the answers out in order. `HOLDER` readings go through `holder_gate`.
- `guest_view` takes one `GuestFacts` value (eight arguments trip clippy); `message_for` takes the two views as
  their `u8`; `end_sentence` returns the sentence (`Option<&'static str>`). Sentences carry `{name}`; with no
  name known it reads "Your partner" at the start of a sentence and "your partner" inside one (`fill_name`).
- A lobby state of 2 / 5 in front of a wanted join: the reset runs as that frame's effect; when it cannot clear
  the state, the block (`joins blocked`) follows on the next frame.
- `Up` with no session manager reading waits; it is not taken for a session end.
- A host waiting again in a lobby it **kept** goes on with the lobby data exchange (`run_discovery`), so a game
  session that ended or was made again while nobody was linked is withdrawn or published before the next guest
  reads it. Before the first link of a lobby nothing is exchanged, as before.
- The one-shot body (switch off) stores a create state too: after its one create ended it reads `Stopped`, so
  `session_flow` says the restart sentence instead of "Opening" for ever.
- `LEAVE_HELD` keeps the frame beside the moment (for `held leave issued after {n} frame(s)`). A goodbye is taken
  only by the driver of its own generation. `tick()` with the flow not active drops goodbyes and driver failures.
- Small additions: `say` does not queue the sentence that is already last in its queue; a guest's pending end
  sentence is dropped when its view reads InWorld again before it was said; the closed-world reminder leaves out
  "or press {key}" when no connect key is set; `coop: withdrew ... (usc_game=0)` ends with ` (ok={bool})`;
  `session_flow::guest_is_home()` for `auto_session`.

### Review fixes (2026-12-04, built, NOT run in game)

Where the code now differs from the text above:

- **A reload inside the host's world is not an end.** `guest_view` reads InWorld for lobby Client with protocol 6
  or 7, and for lobby Client whenever the view of the frame before was InWorld (`GuestFacts.was_in_world`). A
  guest's death, trip or follow-through-a-load there keeps lobby Client with protocol 7 for the whole load; the
  text above made that "Joining", then "connection lost" 90 ticks later and a second "You joined". A pending end
  is also never concluded as "lost" while the guest's lobby reads Client (`end_waited`).
- **Returning is a latch, not `EVER_CLIENT && !settled`.** `session_flow::RETURNING` is set on the frame a game
  session ends (`tick_facts`) and cleared the first time lobby None, world type 0 and a settled home are read
  together (`still_returning`). Before, every load of the guest's own world after its first session read
  Home -> Returning -> Home ("You are back in your own world." after each loading screen, and the item refused
  to join meanwhile). `session_probe::ever_client()` is gone; the join driver's own gates are unchanged.
- **"The co-op link is back."** is said only when the side channel reads `Connected` again (`link_sentence`); a
  silence that ends because the link ended (the host back to waiting in its kept lobby) says nothing there.
- **A stop that replaces a stop is logged** (`stop_entered`: any change into `Stopped(why)`, "skipped" excepted),
  e.g. Open World undoing "three creates failed" and the container gate stopping on the same frame.
- **`Stopped("skipped")` still publishes** the lobby id and the host's place every 60 frames while the lobby is
  Host, as the body of before did after a skip.
- **A switch flip in the middle of a process carries the one-session latch.** With `session_repeat` turned off,
  the one-shot bodies count what the repeat bodies did (`one_shot_create_done`: a create call or a stop;
  `one_shot_join_done`: a join call or a Client session) and make no further create / join. Turned on, a create
  of the one-shot body counts as call #1 (`carried_from_one_shot`) and its `WAS_CLIENT` as `EVER_CLIENT`.
- **PeerLeft is a compare-and-swap** (`coop::back_to_waiting`): `Connected` / `Hosting` -> `Hosting`, link phase
  `Linked` / `Lost` -> `Linking`; a value `leave()` or a newer session wrote in between is kept. The older store
  at `LobbyResult::Hosting` (first Open World path) is as it was.
- **The leave key closes the world only while the flow is active** (`leave_closes_world`). With `session_flow`
  off and `session_repeat` on, a host's F10 ends the session and `auto_session` opens the world again, as
  before this spec; the item and an ending still close it, and `auto_session` then logs once
  `auto-session: the world is closed and session_flow is not active — not opening it; ...`.
- Proof step 1: the guard warning for `0x1423FF8B0` is named `session-wait` (the hooks spec), not `session Fail`.

### Second-look fixes (2026-12-05, built, NOT run in game)

Where the code now differs from the text above:

- **PeerLeft also needs a silent link** (`coop::absence`). Three checks without the partner in the lobby and
  `PLAYERS < 2` end the link only when no frame came from the partner on the side channel for 3 s
  (`ABSENT_SILENCE`; each side sends a ping and its hello once a second). A partner that left stops sending in the
  same moment it leaves the lobby, so the "back to waiting" line comes about as fast as before. A link that still
  answers is kept and logged once per absence: `coop: the partner is not in our lobby's member list but its link
  still answers; link kept`. Build 17 never ended a link on lobby membership; a guest that had linked and was
  still on its way into the game session would have lost the side channel for the whole session over one wrong
  reading of Steam's member list. Not known: whether Steam ever gives such a reading.
- **A held leave is issued one frame after the session is first read up** (`held_leave_for(.., seen_up)`,
  `Held::Seen`). `leave_session` writes lobby OnLeave at once for Host / Client (its entry bytes), and
  `held_leave_tick` is the first code of the mod in a frame: issued on the first frame, the join driver never saw
  lobby Client (no `rejoin — Client, session #k`, `EVER_CLIENT` unset, the join logged as `attempt 1 failed`),
  `tick_facts` stamped no end and no "Returning", and the guest's view went Joining -> Home with the lobby still
  leaving. Now that first frame only marks the leave; `held leave issued after {n} frame(s)` counts one frame
  more. A guest that pressed the leave key during "Joining their world..." now reads Returning, then "You are
  back in your own world.", and the connect key says "Still returning" until then.
- **A join request that was linked ends 60 s after its first link, linked still or not** (`wanted_step`: the
  `JOIN_LINKED_MAX` test comes before the three early gates once `linked_at` is set). A link that went silent
  reads "not linked" for good (a guest's side channel never ends by itself on a silent host), so the request sat
  in Wanted for ever, the view read Searching, and the connect key did nothing until a leave. Same log line as
  before: `rejoin — request #n ended: not joined 60 s after the link`, then "Could not join your partner's
  world. Try again.".
