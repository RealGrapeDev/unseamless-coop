# 05 - Leaving and rejoining in place, the game side: the guest's join and the host's create never need a restart

Key: `rejoin_game`. Date: 2026-12-07. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live** (a log of test 8 or an older run), **static**
(read-only reading of the 2.7.2.0 executable, the installed `steam_api64.dll` or our code) or **inferred**.
Built after spec 01-04 and before spec 06 (06 builds on this spec's `last_join_end`).

Source: spec 01's "Planned fix" A2-A4, B and the guest-driver part of D; two independent static reports per question
(the guest's join, the host's create), and the checks made for this spec where they disagreed (listed under "Where the
reports disagreed"). Owner decisions 1 (the whole rejoin fix is built in this batch) and 2 (levers only inside our own
join or create, rebuild when needed, never a permanent block) apply.

Owner: "Is there a reason we are forced to restart to leave and rejoin or is there a way to fix this as well." Leaving
and rejoining must always work in place: after a lost connection, a quit and relaunch of either side, F10 then F9,
and new characters.

## Goal

- The guest's join never blocks for the rest of the process for a state the mod can rebuild. "Joining again needs a
  game restart" is never said again; the one state a restart cannot cure either (the join code's bytes differ) gets a
  version sentence.
- The host's create driver never stops for a state the mod can rebuild: every `Stopped(STOP_*)` but the bytes one
  becomes a repair, a wait or a backoff, and the host's world opens again by itself.
- Every join request ends quietly with a named reason, so spec 06's automatic retry can tell a retryable end from a
  final one. Nothing of a request is kept by the next one.

## What is true today (build 23 as built, A1 and C4 in)

### The guest's join (static + live)

- A1 (`veto_levers_own_calls`, built): the veto hook (`session_probe::log_veto_field`) runs its levers only for this
  mod's own join or create, on `OWN_CONTAINER`. Test 8's foreign call is now left to the game.
- **What the foreign call was (static, both reports agree):** `0x1423F82E0` (ManagerImplSteam vtable +0x8) is not a
  veto at all: it returns the server time as a date. With bit 2 of `[C+0x7C0]` clear it returns false; with it set it
  asks ISteamUtils for the server time and writes a 16-byte out value. It reads `+0x7C0` only and writes nothing on
  the container. Its only static caller is the thunk `0x1423F58A0`, called only by `0x1401CED80`, which seeds the
  game's unique-id counter once per process (`0x1401CED30` calls it only while the counter at `0x143D61F98` is 0) and
  passes the network-user manager's container (`[0x143D814A8]+0x78`), not the session manager's `[G+0x60]`. Three
  ManagerImplSteam containers exist (factory `0x140CAD070`): the block list's (`[0x143D806F0]+0x30`), the network-user
  manager's and the session manager's (`[G+0x60]`), each with its own `+0x708`, `+0x7C0` and registry.
- **So nothing nulled `[G+0x60]+0x708` in test 8 (inferred, strong):** G1's own call came on `...44a0` (its
  `[G+0x60]`); G2's and G3's foreign calls came on `...33a0` and `...3300`, other objects. Build 22 landed its holder
  on the network-user manager's container and latched; `[G+0x60]+0x708` was never written.
- **The holder's life (static, both reports agree):** only three places write `[C+0x708]`: the constructor (0), the
  establish handler `0x1423F67D0` (at `0x1423F6930`, without releasing an older value) and the cleanup `0x1423F6EE0`
  (at `0x1423F6F7C`, 0). The cleanup acts only when `[C+0x41]` is 1, which only the establish handler sets. Every
  guest snapshot reads `+0x41` 0 (live), so on a guest nothing releases the mod's holder unless the game's own
  establish runs there.
- **A release frees the mod's wrapper (static):** the holder's destructor `0x1423FB160` calls `0x1420426D0`, which
  terminates the socket manager (`0x14263E640`: clears its run flag, waits for the worker thread to end, frees its
  arrays, `0x142640CC0` tears its service down) and frees the wrapper and the socket manager through the owning-heap
  lookup `0x141EC9340`. `STANDUP_CONNECTION` then points at freed memory.
- **A title return on a guest (static, checked for this spec):** the facade connect `0x140CAD600` (from connect-all
  `0x140CAE1B0`, which MoveMapStep's sign-in step reaches on every load from the title) returns at once with state 1
  or 2; with the "network allowed" byte `[G+0x68]` at 0 it stores state 9 and builds nothing; with it set it runs the
  establish handler. Which value `[G+0x68]` holds offline is not known. The establish handler's readiness gate passed
  live on the host after the mod's standup (H run 1 05:49:08: "readiness gate 0x1423f9140 = 1"), so on a guest it could
  either succeed (its new holder over ours, ours orphaned: "game-owned") or fail and bail into the cleanup with
  `+0x41` 1 (ours released: "released").
- **What still blocks for the process (code):**
  - `VETO_FIELD_READ` is still set by our own call even when `land_socket_holder` landed nothing (no standup yet, a
    null function or heap, an allocation that returned null); `holder_gate` then reads `NullAfterLever` and
    `wanted_step` step 5 pushes `JoinFx::Block`. `land_socket_holder` also writes a holder when the socket manager's
    init returned false.
  - `HolderGate::Unexpected` after the first Client blocks the process.
  - `lobby_stuck` is a driver field set by one refused reset and never cleared; it blocks the process.
  - `TransportStandupDriver::on_frame` sets `built` before its steps: a failed step leaves `STANDUP_CONNECTION` 0 for
    the process.
  - `!JOIN_OK` and every `Block` say CANNOT_JOIN, "Joining again needs a game restart.", also on request serial 1.

### The host's create (static + live)

- `later_create` stops with `STOP_CONTAINER` on anything but `ContainerState::Established`; `create_after_fire` stops
  with `STOP_NO_RESET` (a false create whose lobby did not read None after `reset_failed_attempt`) and
  `STOP_CREATES_FAILED` (three false creates); `Draining` stops with `STOP_NEVER_GONE` after 1800 frames;
  `create_step` stops with `STOP_SELF_ENDED` after three self-ended sessions. `host_view` shows every stop as
  `CannotOpen` ("Your world cannot be opened again in this game session. Restart the game."), and in that view the
  item and F9 only say the text (`item_action`), so even "cleared by Open World" stops never clear from it.
- **How the game reopens (static, both reports agree):** the container is built once per process and reused. A
  session's leave goes through the registry close and the reset `0x140CB69B0`; the next create builds a new session
  on the same container and holder (each session adds and drops one holder reference). Live: create #2 in both test 8
  host runs reused the holder (refs 1, `+0x41` 1, `+0x7C0` 0xce), once after a new character (H 05:56:18).
- **The container's own teardown ran live on the host:** `0x1423F8680` (vtable +0x70: unregisters the two Steam
  logon callbacks, clears `+0x7C0` bits 1-4, zeroes the identity; the holder and `+0x41` stay) at H 05:57:55 (run 1)
  and 06:02:26 (run 2), `+0x7C0` 0xe, 5 s and 14 s before each process's Steam shutdown. Its caller is an obfuscated
  vtable call (not pinned). A later create on that container would read "not established" and stop (predicted, not
  seen: both hosts quit).
- **A Steam logon loss cleans the host's container (static):** the logon poll (+0x78, `0x1423F8A80`) posts a
  "disconnected" event; the update task `0x140CB2B40` -> `0x140CAD840` runs the cleanup on it whatever the facade
  state (through `0x1423F5840` -> `0x1423F6560`). The cleanup closes every registry session (`0x1423F9DA0`), runs the
  teardown, releases the holder and zeroes `+0x708` and `+0x41`: the container is as at boot. A host that pulls its
  network is predicted to end at `NotBuilt` -> `STOP_CONTAINER`.
- Create #1 of every host run establishes from exactly that boot state: the veto hook (our own create) drives the
  establish handler (`drive_establish_handler`), whose builder makes the game's own holder (live, both host runs:
  "+0x40=1 +0x41=0 +0x708=0" before, "returned 1" after). Its writes of `+0x40`/`+0x41` were no-ops there.

### Where the reports disagreed, and which is right

1. **Where the guest's holder is landed.** Report 1: in `call_join`, right before the join wrapper, read back, no call
   when it is still 0. Report 2: inside the veto hook, and clear bit 2 of `+0x7C0` for that call when the landing
   failed. **Report 1, for joins:** both reports list the same three `+0x708` writers, none on the join path, so the
   two places are equivalent, and `call_join` can skip the wrapper without writing `+0x7C0`. The veto-hook landing
   stays for our own creates (the host's first-create path), where report 2's bit-2 rule is the clean failure.
2. **When a released holder is rebuilt.** Report 1: at once. Report 2: after `session_gone`. **Report 2:** a release
   while a session still holds references leaves the old holder and its worker thread alive until that session drops
   them; `session_gone` (registry count 0 among others) is the game's own "every reference is gone".
3. **Whether bit 2 is cleared only inside the cleanup** (host report 2). **Not as stated:** the teardown ran live
   twice outside any create; whether it ran inside a cleanup is not known (build 22 had no cleanup hook; build 23's
   `rejoin_watch` line names it). The plan below repairs both states.
4. **How a torn-down container is repaired.** Host report 1: call +0x68 directly under the container's lock. Report 2:
   the game's cleanup, then the establish handler. **Report 2:** it is the game's own pair (the same as a Steam
   logon loss), needs no lock helpers, releases the old holder the game's way, and ends in the boot state create #1
   is proven from.
5. **A kept session after a cleanup** (host report 1's "zombie"). Report 2 read the registry close: the cleanup
   closes every session first. **Report 2**; a cheap guard is kept anyway (B6).
6. **Whether the guest's establish fails offline** (guest report 2: "the readiness gate fails"). **Not after the
   mod's standup:** the gate read 1 live on the host. Both outcomes are handled (A2).

## Decisions

From spec 01's planned fix, kept: A2-A4, B, D's guest-driver part. Owner decision 2: levers only inside our own join
or create, rebuild when needed, never a permanent block.

Added by this spec
1. **One block only, and it is not a restart:** the join wrapper's or the create wrapper's bytes differ (`!JOIN_OK`,
   `!CREATE_OK`), or a repair's entry bytes differ when a repair is needed (`!RESET_OK`, the cleanup's or the establish
   handler's prologue). A restart does not cure those either, so they say a version sentence.
2. **The guest lands in `call_join`;** the in-veto landing stays only for creates.
3. **A rebuilt socket layer is standup step 6 only** (socket manager + wrapper, game heap); steps 1-5 (the service,
   the connection manager, the connection creator `0x142644510` with its Steam P2P callbacks, the interface lookup)
   stay once per process: a second creator would register the callbacks twice.
4. **The host repairs with the game's own calls** (cleanup `0x1423F6EE0` called directly, never `0x1423F6560`, which
   posts another event; then create #1's lever path), only with `session_gone` and the holder's references at 1.
5. **Every join request ends with a reason** (`JoinEnd`) that spec 06 reads; nothing of a request survives it.

## Research before code (read-only, results go in PORT item 124)

1. The holder release the cleanup does: the decrement of `[holder+8]` and the call made at the last reference (vtable
   slot and its argument). Used only to release the mod's own orphaned holder (A2, `GameOwned`).
2. The cleanup with `+0x41` 1 and `[C+0x708]` 0: does it skip the release? Decides the host's `Broken` repair (B2).
3. Re-check the three `+0x708` writers (constructor, `0x1423F6930`, `0x1423F6F7C`) and that no inlined vtable +8 call
   on a container exists in the network code (both reports: none found by a byte scan).
4. The facade's fields on G: state `[G+0x58]`, network allowed `[G+0x68]` (host report 2), for one log line per load.
5. `SteamAPI_ISteamUser_BLoggedOn` in the installed `steam_api64.dll`: present (export table, read-only); its stub is
   shared with `SteamAPI_ISteamNetworkingMessages_ReceiveMessagesOnChannel` (folded identical thunks), so it is called
   only with the ISteamUser pointer steam.rs already resolves for `GetSteamID`.
- Output only in the session scratchpad. A research answer that breaks this design stops the spec and is reported.

## Changes

### `crates/unseamless-coop/src/session_probe.rs`

This spec owns, in this file: `log_veto_field`, `drive_establish_handler`, `land_socket_holder`, `holder_gate` and
`HolderGate`, `wanted_step`, `join_step`, `failed_attempt`, `gate_wait`, `SessionJoinDriver::on_frame_repeat` and
`call_join`, `SessionCreateDriver::on_frame_repeat` and `call_create`, `create_step`, `later_create`,
`create_after_fire`, the `STOP_*` constants, `TransportStandupDriver::on_frame` (the standup steps), the cleanup entry
hook's body (`log_container_cleanup`), and the new items below. It never touches `TransportStandupDriver::drive_p2p`
or `target_peer` (spec 06's). With `join_rebuild` / `host_repair` off, every function behaves as in build 23.

A2, the guest: what was landed, where (switch `join_rebuild`)
- `static LANDED: Mutex<Option<Landed>>` with `Landed { container, holder, wrapper }` replaces `HOLDER_LANDED` as the
  gate's input (`HOLDER_LANDED` stays written for switch off). `static SPARE: AtomicUsize`: a built, never-landed
  wrapper. `static STANDUP_CONFIG: Mutex<Option<[u8; 0x48]>>`: the socket manager's config `[0x58..0xA0]`, copied
  once right after step 6's constructor (read by `drive_establish_handler` in place of `[STANDUP_CONNECTION+8]`, so a
  freed wrapper is never read). `static CLEANED: Mutex<Vec<usize>>` (at most 8): holders the game's cleanup released.
- `build_socket_layer() -> bool` (new): standup step 6 only (the 0x150-byte socket manager, constructor
  `0x14263C0F0`, the 0x10-byte wrapper `0x142042660`, vtable `0x14327BF80`, from the game heap), publishes `SPARE` and
  `STANDUP_CONFIG`. Game thread, in game with a player. At most one try every 5 s; each failure one line (20 a
  session). An unlanded spare has no worker thread (the init that starts it runs at landing).
- `TransportStandupDriver::on_frame`: steps 1-5 as today, once; step 6 through `build_socket_layer`; `built` is set
  only when step 1 resolved the interface (so `drive_p2p` runs as today). A failed step 6 is retried by the join
  driver's preflight, not latched. A connection creator that returned false is never called again (its callbacks may
  be registered); each request then ends `JoinEnd::NoSocketLayer` and the log names the step.
- `land_socket_holder(container) -> Landing` (`Landed`, `AlreadySet`, `Failed(why)`): takes `SPARE` (swap to 0;
  `STANDUP_CONNECTION` for switch off); the holder is written to `+0x708` only if the socket manager's init returned
  true and its service `[sm+0x38]` reads non-zero; otherwise the wrapper is dropped (leaked, never reused: the sub-init
  `0x142640DF0` refuses a second init) and the slot stays 0. On success `LANDED` is recorded.
- `call_join` (preflight, before the bit-2 OR-in it already does): when `[G+0x60]+0x708` reads 0, `SPARE` empty ->
  `build_socket_layer()`; then `land_socket_holder([G+0x60])`; read `+0x708` back; 0 -> no wrapper call, return
  `JoinCall::NoHolder` (an `AttemptFailed`, retried 3 s later).
- `log_veto_field`, own calls only (A1 unchanged): `drive_establish_handler` and `land_socket_holder` run on every own
  call while `+0x708` reads 0 (both are no-ops when it is set). `VETO_FIELD_READ` keeps only its one-shot for the
  session-established drive and the bit-2/fabrication levers (dev settings, off in every release). On an own CREATE
  call whose `+0x708` still reads 0 after the levers: leave bit 2 of `+0x7C0` clear for this call (clear it if the
  host's `set_create_veto_bit` lever set it), so the method returns false and the game fails the create before its
  unchecked read; log it.
- `drive_establish_handler`: with `join_rebuild` on, seeds from `STANDUP_CONFIG`; writes `+0x40`/`+0x41` no more: it
  runs only when they read 1 / 0 (else one line and no call). Both host runs read exactly that.
- Cleanup entry hook (`log_container_cleanup`, build 23's `rejoin_watch` hook): installed when `rejoin_watch` OR
  `join_rebuild` is on at start (`solo_rules::join_rebuild_off_at_start`, read from the file as
  `rejoin_watch_off_at_start` does). Its body also records `[C+0x708]` into `CLEANED` when `+0x41` reads 1 (a store,
  no lever).
- `holder_gate(s, landed: Option<Landed>, cleaned: &[usize], g60) -> HolderGate` (pure):
  - `NotLanded`: holder 0, nothing of ours recorded on this container.
  - `Released`: holder 0 after our own landing on this container. Effect: forget `LANDED` without reading it; when
    `session_gone`, the preflight builds a spare and lands; then `NotLanded`.
  - `Ours { refs }`: holder == `LANDED.holder`, `[holder+0x10]` == `LANDED.wrapper`, vtable the holder's, refs >= 1.
  - `GameOwned { refs }`: a holder with the holder's vtable, refs >= 1, whose wrapper reads the wrapper vtable
    `0x14327BF80` and is not ours. The join uses it (as the host's creates do). Our old holder, if `LANDED` names
    another one: in `CLEANED` -> released by the game, forgotten; else orphaned (the establish handler wrote over it
    without a release) -> released the game's way (research 1) only if its vtable still reads the holder's and its
    refs read exactly 1; else left alone (leaked, never called) and logged. An orphan's socket manager otherwise keeps
    a second worker thread on the game's channel.
  - `Invalid`: anything else (wrong vtable, refs 0). No writer leaves this (static: the slot holds a holder or 0), so
    it is freed memory: after `session_gone` and 10 s, a spare is landed over it (`land_socket_holder` with an
    overwrite flag; the old value is never read or called) and logged as a warning.

A3: nothing blocks the process
- `JoinFx::Block` is removed with `join_rebuild` on; `JOINS_BLOCKED` is never set. `wanted_step` step 2 keeps only
  `!JOIN_OK`, which ends the request with `JoinEnd::Unsupported` and says `JoinSay::Unsupported` (below), on any
  serial. `JoinSay::CannotJoin` is not said with the switch on.
- Step 5 (the holder): `NotLanded`, `Ours`, `GameOwned` go on; `Released` and `Invalid` wait through `gate_wait`
  ("rebuilding the socket layer"); `JOIN_WAITS` after 3 s, as for every gate. A recovery not done 30 s after it began
  (`JOIN_RECOVER_MAX`) ends the request `JoinEnd::RecoveryTimedOut` with `JoinSay::JoinFailed`; nothing is latched.
- `lobby_stuck` moves into `Req` (`reset_since: Option<Instant>`): a lobby of 2 or 5 before an attempt retries
  `reset_failed_attempt` once a second (`JoinFx::TryReset` throttled), clears on a lobby None, and ends the request
  after 20 s (`JOIN_STUCK_MAX`) with `JoinEnd::LobbyStuck` and `JoinFailed`. The game's update task resets a failed
  lobby itself after its own poll (static: seven call sites of the reset in `0x140CB2B40`). `!RESET_OK` (the reset's
  bytes differ) with a lobby 2/5 is `JoinEnd::Unsupported`.
- `Unexpected` is replaced by `GameOwned` / `Invalid` above.

D, the guest driver's part: every end has a reason
- `enum JoinEnd { Joined, SessionEndedByGame, OwnLeave, TwoAttemptsFailed, NotJoinedAfterLink, RecoveryTimedOut,
  LobbyStuck, NoSocketLayer, Unsupported, SideChannelOff, Superseded, Cancelled }`, carried by `JoinFx::RequestEnded`
  and `JoinFx::SessionEnded` (by own leave: `OwnLeave`; else `SessionEndedByGame`).
- `pub(crate) fn last_join_end() -> Option<(u32, JoinEnd, Instant)>` (new; the serial, the reason, when): written by
  `on_frame_repeat` on every end. Spec 06's retry reads it; it decides nothing here.
- After an end the driver is `Idle` and holds nothing (the request's waits, resets and attempts lived in `Req`).

B, the host's create (switch `host_repair`)
1. `container_plan(s: &SessionSnapshot, f40: u8) -> Plan` (pure; read only after `session_gone` is Ok):
   - `Ready`: `ContainerState::Established`.
   - `Levers`: holder 0, `+0x41` 0, `+0x40` 1 (the boot state, or after the game's cleanup): fire the create as
     create #1 does; our own create's veto levers establish it (the lever path needs `drive_establish_handler` or
     `land_socket_holder` armed in this process, else `Wait("no lever armed for a new container")`).
   - `CleanThenLevers`: a holder with the holder's vtable, refs exactly 1, `+0x41` 1, bit 2 clear (the teardown ran
     alone): call the cleanup `0x1423F6EE0(C)` directly (it takes its lock; it acts with `+0x41` 1; with registry count
     0 its registry close has nothing to wait on), read again: it must be `Levers`.
   - `Broken`: holder set with a wrong vtable or refs 0, or holder 0 with `+0x41` 1: if research 2 says the cleanup
     skips a null holder, write `+0x708` 0 (a wrong-vtable holder is leaked, never called), then the cleanup, then
     `Levers`; if it does not, land a spare over the bad value first, then the cleanup (which releases that valid
     holder the game's way). Logged as a warning.
   - `Wait(why)`: refs above 1 (a session still holds it), `+0x40` 0, or Steam not signed in
     (`steam::logged_on()` false: the session-established step would post "disconnected" and the poll would clean up
     again).
2. `later_create`: in place of `Stopped(STOP_CONTAINER)`: `CreateDo::Repair(plan)` for `CleanThenLevers` / `Broken`,
   `Fire` (after the same 90-frame settle, every gate on every frame) for `Ready` and `Levers`, `Wait` otherwise. At
   most 3 repairs in 2 min, then a 60 s wait (logged); never `Stopped`. A repair checks its entry bytes first
   (`CONTAINER_CLEANUP_PROLOGUE`, `ESTABLISH_HANDLER_PROLOGUE`, both in build 23); bytes that differ ->
   `Stopped(STOP_REPAIR_BYTES)`.
3. On a repair or a `Levers` create: clear every static that may point into the old connection: `LIVE_SESSION`,
   `TYPE5_PEER_MEMBER`, `REGISTERED_PEER_CONNECTION`, `PEER_NATIVE_FSDP_CONNECTION`, `PENDING_PEER_REGISTRATION`,
   `STALLB_SESSION` (their features are off in every release; cleared anyway), and `LANDED` / `SPARE` if ours was
   released.
4. `create_after_fire`: a false create with no reset -> `Draining` (not `STOP_NO_RESET`); `!RESET_OK` with lobby 2/5 ->
   `Stopped(STOP_RESET_BYTES)`. Three or more false creates in a row -> `Idle` with `retry_after` 600, 1800, 3600
   frames (capped), "still opening" said once; before every third retry, if the container is `Ready` with `+0x41` 1,
   one `CleanThenLevers` (at most one per 2 min). Each false create logs which reading failed (lobby, holder, bit 2,
   registry ready, count against capacity).
5. `Draining` past `DRAIN_STOP_FRAMES` stays `Draining`: a line every 1800 frames naming the field; after 7200 frames
   (120 s, the longest transport timeout in the game's default descriptor) `reset(G,1)` once a minute only for lobby
   2, 5 or 7 with no create, join or leave request, handle 0 and players 0 (the leave `0x140CB1560` makes the same call
   when its registry leave returns 0); any other field waits for the game.
6. `STOP_SELF_ENDED` -> the same backoff as 4. `STOP_SKIPPED`: once the foreign session ends, the driver goes `Idle`
   with `fires` 1 (follows it as its own). A host whose lobby reads Host with holder 0 for 120 frames (the "zombie"
   guard, B6): one line, then `session_actions::leave_session_now("host alone")` (ends the game session, keeps the
   world open and the side channel); the drain and the repair follow.
7. `CreateState::Stopped` only for `STOP_WRAPPER`, `STOP_RESET_BYTES`, `STOP_REPAIR_BYTES`. Repairs, waits and
   backoffs read `Waiting` (the host view Opening).

### `crates/unseamless-coop/src/session_flow.rs`

This spec owns: the texts `CANNOT_JOIN` and `HOST_CANNOT_OPEN`, `guest_cannot_join`, `key_connect`'s host branch.
(Spec 06 owns `join_failed`, `driver_failed` and its new retry sentences.)
- `JOIN_UNSUPPORTED = "Joining is not available with this game version."`, `join_unsupported()`; `CANNOT_JOIN` and
  `guest_cannot_join` stay only for `join_rebuild` off.
- `HOST_CANNOT_OPEN` with `host_repair` on: "Opening your world is not available with this game version." (said once
  per process, as today).
- `key_connect`, host in `Opening` (a repair, a wait or a backoff): F9 calls `session_probe::host_reopened()` (the
  counters and the backoff start over; the next repair or create may run now). Closed and CannotOpen as today.

### `crates/unseamless-coop/src/steam.rs`

This spec owns only the new `pub(crate) fn logged_on() -> Option<bool>` (`SteamAPI_ISteamUser_BLoggedOn` with the
ISteamUser pointer `resolve_user_accessor` returns; `None` if Steam is not up). Everything else in steam.rs is spec
06's.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `JoinRebuild` (154) and `HostRepair` (155) to `enum Live`; `LIVE_NAMES`:
  `("join_rebuild", "the guest's join never blocks for the process: the socket holder is landed in our own join and read back, a holder the game released or replaced is rebuilt or used, a stuck lobby waits per request, and every request ends with a reason; only differing join bytes refuse, with a version sentence (session_probe.rs)")`,
  `("host_repair", "the host's create driver never stops for a state it can rebuild: a torn-down or cleaned network container is repaired with the game's own cleanup and the first create's levers, failed creates back off, a long drain waits; only differing bytes refuse (session_probe.rs)")`;
  `LIVE_ON` gains two `true`; `LIVE_FILE_STAMP` -> `"[defaults 2026-12-07f]"`; `live_join_rebuild()`,
  `live_host_repair()`, `join_rebuild_off_at_start()`.

### `crates/launcher/src/logsend.rs`

- Two summary flags from the staged log: `join rebuilt` (the `holder released`/`game-owned`/`invalid` lines) and
  `create repaired` (the repair line). Words only.

### `scripts/port/check-source.cjs`

- Nothing new unless research 1 or 2 adds an entry to call (then its `*_PROLOGUE`, as before).

### `docs/PORT-2.7.2.0.md`

- Item 124: the research answers, the foreign call's identity, the holder's writers and release, the facade gate, the
  repair's calls.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `join_rebuild` | 154 | on | behaviour | build 23's join: `VETO_FIELD_READ` and `HOLDER_LANDED` feed the holder gate, `Block` latches `JOINS_BLOCKED`, CANNOT_JOIN, the standup's one-shot `built`, the in-veto landing only |
| `host_repair` | 155 | on | behaviour | build 23's create driver: the six stops and HOST_CANNOT_OPEN's restart text |

Stamp: `[defaults 2026-12-07f]`. Both are read each frame except the cleanup hook's install (read at start).

## Log lines

- `session-probe: rejoin — holder {gate} on {c:#x} (landed {h:#x} wraps {w:#x}; cleaned by the game: {yes|no})` (on
  each change of the gate; 20 a session)
- `session-probe: rejoin — landed a socket holder in our own join on {c:#x}: {h:#x}, init {ok}, service {s:#x}` /
  `... landing failed ({why}); attempt {n} not called`
- `session-probe: rejoin — socket layer rebuilt (step 6): wrapper {w:#x}` / `... rebuild failed at {step} ({why})`
- `session-probe: rejoin — game-owned holder {h:#x} (refs {n}); our old holder {o:#x} {released by the game|released (refs 1)|left alone (refs {n})}`
- `session-probe: rejoin — invalid holder {h:#x} replaced after {s} s (old value never read)`
- `session-probe: rejoin — request #{serial} ended: {JoinEnd}` (replaces the reason-only line)
- `session-probe: rejoin — load: facade state {[G+0x58]} network allowed {[G+0x68]}` (once per load; research 4)
- `session-probe: rehost — container plan {plan} | {snapshot}` (on each change), `rehost — repair {kind}: cleanup {ok},
  then {snapshot}`, `rehost — repairs paused 60 s (3 in 2 min)`, `rehost — create #{n} failed ({reading}); next in {s} s`,
  `rehost — drain at {s} s: {field}` (every 30 s), `rehost — reset(G,1) after a 120 s drain (lobby {l})`,
  `rehost — container lost under a Host session; ending it (host alone)`
- `session-probe: veto — own create with no holder after the levers; bit 2 left clear (the create fails cleanly)`
- Caps: 20 a session per kind unless stated.

## Failure paths (what the player sees)

- Guest, a recovery that does not finish in 30 s, a lobby that stays stuck 20 s, no socket layer: "Could not join
  your partner's world. Try again." (JOIN_FAILED); the next F9 (or spec 06's retry) starts clean.
- Guest, the join code's bytes differ: "Joining is not available with this game version." on any press.
- Guest, any wait over 3 s: "Joining as soon as your own world has settled..." (JOIN_WAITS), once per request.
- Host, a repair, a wait or a backoff: the view stays Opening ("Your world's session ended. Opening it again..." on
  the way there, as today); after three failed creates "still opening" once in the log, nothing new on screen; F9
  retries at once.
- Host, bytes that differ: "Opening your world is not available with this game version." once per process.
- A repair call that faults: the hook firewall and crashdump as for every lever; the repair is not retried in that
  frame (the cap holds).

## Tests

`session_probe::tests`
- `a_foreign_veto_then_a_join_attempts` (A1 + A2: nothing latched, the preflight lands on `[G+0x60]`)
- `a_failed_landing_latches_nothing_and_skips_the_wrapper`, `the_landing_needs_init_and_a_service`
- `a_spare_is_landed_once_and_never_twice`
- `released_waits_for_the_old_session_then_rebuilds` (`Released` -> wait -> `NotLanded` -> `Attempt`)
- `a_game_owned_holder_is_used_and_our_orphan_released_only_at_one_ref`, `a_holder_the_game_cleaned_is_never_read`
- `an_invalid_holder_is_replaced_never_called`
- `a_stuck_lobby_waits_per_request_and_ends_after_20_s`
- `only_differing_join_bytes_refuse_with_the_version_sentence` (also on serial 1; no `CannotJoin` with the switch on)
- `every_request_end_has_a_reason` (each `JoinEnd` from its path)
- `the_switch_off_keeps_build_23s_join` (`Block`, `JOINS_BLOCKED`, CANNOT_JOIN)
- `container_plan_table` (Ready, Levers, CleanThenLevers, Broken, Wait for refs > 1, `+0x40` 0, not signed in)
- `a_torn_down_container_is_repaired_not_stopped`, `repairs_pause_after_three_in_two_minutes`
- `a_false_create_with_no_reset_drains`, `failed_creates_back_off_10_30_60_s`, `a_long_drain_never_stops`
- `the_drain_reset_only_for_an_empty_failed_or_leaving_lobby`
- `only_differing_bytes_stop_the_create_driver`, `a_host_session_with_no_holder_is_ended_host_alone`
- `the_switch_off_keeps_build_23s_stops`

`session_flow::tests`: `item_action_table` / `message_for_table` gain the version sentences;
`f9_in_opening_nudges_the_create_driver`.

`solo_rules::live_default_tests`: `join_rebuild_sits_after_send_auto_restart` (154, on), `host_repair` at 155, on;
stamp `[defaults 2026-12-07f]` (the table-end and stamp pins move to spec 06's test).

`logsend::tests`: the two flags present and absent.

## Test sheet rows (no file edits, no toggles; no restart; no "couldn't reach")

| row | what the testers do | what this spec must show |
| --- | --- | --- |
| 1 | the guest loads in, idles 3 min at home, then F9 | the foreign call left to the game; `landed a socket holder in our own join`; the join; no restart text |
| 2 | the guest quits to the desktop, relaunches, F9 within 30 s | a fresh process: `NotLanded` -> landed -> joined |
| 3 | the host quits to the desktop, relaunches, opens its world (the guest F9s once the world is open) | the host's create #1 as before; on the guest the old session gone, `Ours` holder (refs back to 1), the join |
| 4 | the guest presses F10, then F9 | `Ours` refs 1, `request #n ended: OwnLeave`, then the join in place |
| 5 | both quit to the title and make new characters; the host opens its prologue world; the new guest character joins it | the `load: facade state / network allowed` lines; on the host `container plan` (Ready, or CleanThenLevers after the teardown) and create #2; on the guest `Ours`, or `Released`/`GameOwned` and the rebuild, and the join |
| 6 | one side pulls its network cable for 30 s (once each side), plugs it back, and plays on | host side pulled: `Levers` after the game's cleanup (or `Wait: Steam not signed in` until it is back), create, the world Open again; guest side: the request ends `SessionEndedByGame`, then joins again (spec 06 retries) |

## One-run proof

SEAMLESS-TEST-9 rows 1-6 above. Proven by: no restart text and no `Stopped` line on either side in the whole run;
every guest request ends with a reason; at least one host `container plan` line other than Ready (rows 5 or 6), followed
by an Open world. Disproven by: the restart text, `rehost — stopped:` with a reason other than the bytes ones, a crash
in a repair or a landing, or two `socketmgr init returned 1` lines on one guest with no release between them.

## PORT item

- Item 124 (above).

## Still unknown (only a live run shows it; each case is handled)

- Whether the game's own connect runs on a guest's title return offline (`[G+0x68]`, research 4's line): decides
  whether `Released` or `GameOwned` ever happens on a guest. All three outcomes are designed for.
- Whether a game-built holder carries a guest's join (seen only on hosts).
- Whether a host's pulled cable really cleans its container (the logon poll's event depends on `[C+0xA8]`) or leaves
  it established: both are `Ready` / `Levers` above.
- What dispatches the lone teardown (+0x70) before a quit: the `container plan` line and build 23's cleanup line name
  the state it leaves.

## Implementation notes

Built 2026-12-07, NOT run in game (PORT item 124). Where this spec and the code disagreed, the code won; each case:

- The task text gave this spec's path with the folder doubled; the real path (`docs/plans/2026-12-07b/05-...`) was used.
- `JoinEnd::Blocked` was added: with `join_rebuild` off, build 23's block still ends requests and needs a reason too.
- `holder_gate(s, landed, container, wrapper_vt_ok)`: the caller reads the wrapper's vtable (only for a holder that is
  not ours), and the `CLEANED` lookup lives in `orphan_fate(old, cleaned, read)` (the read is a closure, never called for
  a cleaned holder). Build 23's gate is kept as `holder_gate_build_23`, and its `HolderGate` variants stay for the
  switch off. The gate is computed only while a request is wanted or not yet taken (`SessionJoinDriver::rebuild_holder`).
- `container_plan(s, f40, logged_on, levers_armed)`: two more inputs. `logged_on` is read only when the container is not
  established. `levers_armed` = (`drive_establish_handler` or `land_socket_holder` armed) and (`join_rebuild` on or the
  veto latch not set), because with the switch off the latch ends every later lever.
- `Broken` also covers a valid holder with one reference, `+0x41` 0 and bit 2 clear: the cleanup would never release
  it, so it is released the game's way and the slot is put to 0. Research 2 says the cleanup skips a null holder, so
  `Broken` writes the slot 0 and then runs the cleanup when `+0x41` reads 1. No spare is landed over a bad value.
- `create_after_fire_repair` is a separate function; build 23's `create_after_fire` is unchanged for the switch off. The
  plan and the repair cap live in the helpers `later_plan` and `repair_gate`.
- Timing is in frames, as the create driver counts: the repair window is 7200, the pause 3600, a drain line every 1800
  from 1800 on (build 23's single 600-frame line is kept), the drain reset after 7200 and at most every 3600, and the
  zombie guard 120. The backoff is 600 frames up to the third false create in a row, 1800 at the fourth and 3600 from
  the fifth. "Still opening" is logged when the run of false creates reaches 3.
- `drive_establish_handler`'s standalone readiness-gate probe runs once per process with either switch on (`GATE_PROBED`),
  since the drive now runs on every own call while the slot reads 0.
- The repair's entry bytes (`REPAIR_OK`: the cleanup and the establish handler) and the holder delete's bytes
  (`HOLDER_DELETE_OK`) are checked in `boot_check`, because the rejoin hooks move the first two entries' bytes later. A
  repair that is needed with differing bytes stops as `STOP_REPAIR_BYTES`.
- Research 1 adds an entry the mod calls: the holder delete `0x1423FB1C0` (`HOLDER_DELETE_OFFSET` / `_PROLOGUE`).
  check-source.cjs finds it with no script change and reported it as matching.
- With `join_rebuild` on, the standup skips its own step 6 and never publishes `STANDUP_CONNECTION`.
  `build_socket_layer` builds every spare, and `forget_landed` clears `STANDUP_CONNECTION` / `HOLDER_LANDED` when they
  point at a forgotten landing. `stepped` keeps steps 1-5 to once per process even if the switch changes mid-process.
- `LobbyStuck`, `RecoveryTimedOut` and `NoSocketLayer` end through `request_failed`, as `TwoAttemptsFailed` does. That
  also drops this generation's side channel (`LeaveQuiet`), so the next F9 starts clean.
- A `JoinCall::NoHolder` attempt fails as "no socket holder could be landed" (the 3 s retry, then the request ends).
- Extra log forms: `rejoin — landed a socket holder in our own create on ...` (the create's in-veto landing); an orphan
  `left alone (the release is not available)` when `release_holder` refuses; `invalid holder ... not replaced yet
  (...)`; the drain reset line ends `(lobby {l} -> {after})`; the repair line names the plan as its kind; `create #n
  preflight` names the plan.
- Test pins: the table-end and stamp pins were to move to spec 06's test, but spec 06 is not built. So
  `join_rebuild_sits_after_send_auto_restart` pins index 154 and 155, 156 entries and the stamp `f`.
  `send_auto_restart_ends_the_table` was renamed `send_auto_restart_follows_veto_levers_own_calls`; item 123's merge
  notes and spec 01 still use the old name (history, left as written).
- Mid-process switch flips: both switches are read each frame (the cleanup hook's install only at start). A flip
  degrades to the other side's behaviour. With `host_repair` turned on, a build 23 stop other than the bytes stops or
  the skip goes back to Idle. With `join_rebuild` turned off, `LANDED` is no longer read and build 23's gate uses
  `HOLDER_LANDED`.
- Research 3 is done (finished in the review, static, read-only, scratchpad only): no direct call or jump to the veto
  method `0x1423F82E0` in the image; its address is stored once (the `ManagerImplSteam` vtable slot +8); its bit-2 test
  of `[reg+0x7C0]` occurs once in the image (in the method itself), so no inlined copy exists; the one thunk that reaches
  it (`0x1423F58A0`) has one caller, `0x1401CED80` (the unique-id seeder). A call through a container's vtable from
  elsewhere cannot be told apart by bytes; build 23's `rejoin_watch` lines name it live (PORT item 124).

### Review fixes (Part B, 2026-12-07; static and unit tests only, NOT run in game)

Each finding of the review was checked against the code; all twelve were real (two pairs were the same defect seen
twice). Fixed:

- Budgeted reads on decision paths (two findings: the landing, the preflight, the veto guard): `checked` goes through
  door_watch's OS budget, and a refusal read as "not readable". `land_socket_holder`, `call_join`'s preflight, the veto
  hook's create landing and holderless guard, `note_cleaned`, `clear_connection_statics` and the repair's `+0x41` read
  now read plainly (the live container, as `snapshot` reads it every frame; the wrapper and the socket manager are our
  own allocations, read only after the spare is taken). `release_holder`, the orphan check and the holder gate's wrapper
  read ask the OS without the budget (the gate once per wrapper pointer, `WRAPPER_ASKED`).
- The holderless guard on an own create clears bit 2 whoever set it (`bit2_for_holderless_create`); a bit the game had
  set is put back when our create call returns (`BIT2_TAKEN`, `restore_taken_bit2` in `call_create`). Its line says
  when the bit was the game's.
- A released holder's address reused (two findings): `rebuild_holder` forgets `LANDED` when the game's cleanup
  released our holder and the slot holds a value again (`forget_released`); `land_socket_holder` takes its new holder
  out of `CLEANED`; `holder_action(gate, gone, invalid_for, freed)` writes over an `Invalid` slot only when it cannot be a
  live holder (not a pointer, a wrong vtable, no reference). An orphan is released only with the cleanup's entry hook in
  place (`cleanup_watched`, `orphan_fate(old, cleaned, watched, read)`) and while it still reads as ours: the holder's
  vtable, our wrapper at +0x10 and our socket manager in that wrapper (`Landed.socketmgr`, new field).
- `build_socket_layer`: only a failed build starts the gap, and the gap is 2 s (the spec said 5 s), shorter than the
  join's 3 s retry, so a request's second attempt can always build after the first one's landing failed
  (`build_allowed`).
- The zombie guard's per-frame reads (`[G+0x60]`, `+0x708`) are plain, as `snapshot`'s: no OS question per frame on a
  hosted session.
- The third-retry clean of a Ready container (two findings) needs `CreateInputs::clean_ok`: the holder's references at
  exactly 1, a lever armed and Steam not signed out (`logged_on` asked only when that clean is due); otherwise the
  create is retried on the intact container.
- `failed_reading`: a false create's own lobby 2 (the snapshot is taken before the reset) no longer hides the reading
  that failed; the line reads e.g. `holder 0; lobby 2`.
- `join_step`: with `join_rebuild` on, a request still wanted or joining that a newer one replaces ends `Superseded`
  (its `RequestEnded` comes before the newer one's `Taken`); with the switch off, as build 23.
- A `NoSocketLayer` end's line names the standup step that failed (`no_socket_step`, from `STANDUP_FAILED_AT`).

Tests added: `a_holderless_own_create_clears_bit_2_whoever_set_it`, `only_a_failed_socket_build_waits_and_less_than_a_retry`,
`no_socket_layer_names_the_step`, `a_released_holders_address_reused_by_the_game_is_game_owned`; cases added to
`failed_creates_back_off_10_30_60_s` (no clean without `clean_ok`), `a_false_create_with_no_reset_drains` (lobby 2 with
the holder 0 or bit 2 clear), `a_holder_the_game_cleaned_is_never_read` (unwatched), `an_invalid_holder_is_replaced_never_called`
(a live-looking holder is never written over) and `every_request_end_has_a_reason` (Superseded from Wanted and Joining).

Left open (needs a live run): the SEAMLESS-TEST-9 rows 1-6 and the one-run proof; whether bit 2 is ever set with the
slot at 0 on an own create (the guard's line says so when it happens). Spec 06's retry is the reader of
`last_join_end` (not part of this spec).
