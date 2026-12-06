# Port to ELDEN RING 2.7.2.0

The project was charted on game version **2.6.2.0**. This fork moves it to **2.7.2.0** (app
version 1.17.2) and builds it on Windows. This is the record: what changed, how each game address
was carried over, what backs it, and what is still open.

Last updated: **2026-11-30**.

## Status

| What | State | How we know |
|---|---|---|
| Every game address the code uses is a 2.7.2.0 address | Done | `scripts/port/check-source.cjs` against the 2.7.2.0 executable: 0 failures |
| Byte guards (`*_PROLOGUE`, 15) | All match | same check: the bytes charted on 2.6.2.0 are at the new addresses |
| Boot-patch patterns (`pelite::pattern!`, 7) | Each matches exactly once | same check |
| Builds on Windows (MSVC), whole workspace, release | Done | `cargo build --release`, `cargo clippy --release -- -D warnings`: clean |
| Unit tests | Pass | `cargo test --workspace`: 459 core + 3 |
| Standalone launcher (`unseamless_launcher.exe`) | Built; its `--check` passes | finds the game through Steam, accepts 2.7.2.0; **has never started the game** |
| Runs in the game on 2.7.2.0 | **Yes, solo** (one crash on quit, not reproduced in 3 more runs) | live runs 2026-11-30 (below) |
| Struct field offsets in `session_probe.rs` | **Assumed unchanged** | indirect evidence only, see "What is assumed" |
| Design docs (`docs/*.md`) | Still quote 2.6.2.0 addresses | use [PORT-2.7.2.0-ADDRESSES.md](PORT-2.7.2.0-ADDRESSES.md) to translate |
| Upstream's experimental session drivers (`[debug.probes] drive_*`, their gate traces) | **Crash the game on 2.7.2.0 at the title screen** (session test 1, below) | off unless asked for by name |

### First live start (2026-11-30, solo, overlay off)

Through `run\unseamless_launcher.exe`. Two launcher bugs found and fixed on the way: the graphics
imports had to be delay-loaded (error 127, a third-party `DXGI.dll` in the game folder answers for
the system one), and a module-listing double-check wrongly failed a good load. Then:

- the mod loaded, read its config, redirected the saves (`ER0000.sl2 -> ER0000.uco`), applied both
  boot patches on 2.7.2.0 (intro skip, offline multiplayer), found Steam (networking, matchmaking)
  and registered all 16 features; the only warning was the game displacing the crash filter;
- the owner created a new character: it was saved to `ER0000.uco`; all 10 existing save files
  stayed byte-identical, and the game folder listing was identical before and after;
- **on quitting, the game crashed** with heap corruption in `ntdll.dll` (`0xc0000374`, offset
  `0x112fc5`), after the save was written. That crash signature had not occurred on this PC in the
  previous 30 days. The crash dump (`scripts/win/minidump-stack.cjs`) shows the game's own
  shutdown code taking a lock (`0x141ed9770`, its EnterCriticalSection wrapper) when ntdll found the
  heap already damaged; no mod code on that stack.

Three more runs the same day (each: into the world, walk, quit to desktop): run 2 with every
feature that changes game data off (`[debug] disabled_features`, both boot patches off), run 3 with
the boot patches and the session/world features back on, run 4 with **everything on, as in run
1**, plus `[debug] heap_check` (`crates/unseamless-coop/src/heapcheck.rs`: `HeapValidate` on the
process heap before and after feature ticks; ~9000 validations, average 1 ms). **None crashed**, and
in run 4 the heap stayed clean throughout. So the run-1 crash did not reproduce with identical
settings; what was different in run 1 is that it was the very first start (character creation, a
new `ER0000.uco`). Status: not reproduced, cause unknown. If it comes back, switch `heap_check` on
for that run; the crash dump reader works on any new dump in `%LOCALAPPDATA%\CrashDumps`.

### Session test 1 (2026-11-30, host side, build 3 settings)

The owner's game with `[debug] auto_session = "host"` crashed **at the title screen, 14 s after
start** (frame ~69, before any session): an access violation reading `0xffffffffffffffff` in game
code (`eldenring.exe+0x1f64f4d`); the stack scan holds several frames in the game's network library
(`+0x2655xxx..+0x26axxxx`). The launcher posted the logs to the log channel.

The only difference from runs 1-4: upstream's `rung3_role` took `auto_session` as the role of its
experimental session drivers, so `auto_session` alone also armed the create driver and installed
~28 gate-trace hooks on the game's session and P2P code (several mid-function, many without a byte
guard). Upstream used them on its rig with a shared seed; they were never part of a normal start.
The friend's `auto_session = "join"` would have armed the same hooks. Most likely cause (not
proven by a second run): one of those hooks on 2.7.2.0. Fix: `rung3_role` arms a driver only when
`drive_create` / `drive_join` / `symmetric_peer` ask for one (tests
`auto_session_alone_arms_no_experimental_driver`, `a_requested_driver_takes_its_role_from_auto_session`);
`auto_session` now only opens or joins the side-channel lobby. Bringing the drivers back needs their
mid-function hooks re-checked on 2.7.2.0 first.

**Correction after session test 2:** the friend's game ran build 3 (the same hooks, join role) for
4 minutes without crashing, and its join driver even fired. So the hooks are not proven to be the
cause of the host's title-screen crash. The hooks and patches the crashed host installed are a strict
subset of the friend's (32 the same; the friend had 2 more join hooks), and the create driver itself
never fired (it needs a world). So that crash is unexplained, like the two first-start crashes; with
the drivers off the host started cleanly, which one run does not prove either way.

### Session test 2 (2026-11-30, the owner + a friend, two PCs, ~4 min)

Host: build 4 settings (no experimental drivers). Friend: build 3 (its launcher checked for updates
35 s after build 4 was pushed, before GitHub served it). Logs arrived by themselves in the log
channel (`scripts/win/fetch-logs.cjs`); the friend's log also reached the host over the link.

- **Connection: works on a real host/joiner pair.** Host opened at 23:29:05.9; the friend's join
  (attempt 1) found the lobby, both had the side channel up at 23:29:09.9-10.7 and were **linked
  with matching versions** 0.8 s later. Snapshots every 30 s read `linked` on both until the host
  quit (the friend's last sends then failed with EResult 35, peer gone). Host lobby created in 0.75 s,
  friend joined it in 0.50 s.
- **The game's own session (the in-world step): vetoed.** The friend's build-3 join driver called
  the game's join wrapper with the host as target: `create-gate4` was reached (rejects 1-3 passed),
  then the Arxan-encoded vmethod at `[[session_obj+0x58]+8]` returned 0, the container's `+0x7c0`
  bit 2 was 0, and `lobby_state` went to `FailedToJoinSesion`. This is upstream's documented create
  veto (docs/SESSION-DRIVE.md), now seen on 2.7.2.0 with a real host on the other end. No crash.
- **Exits:** host closed normally after 3 min 41 s, friend after 3 min 54 s.
- **The first-start crash again:** the friend's very first start (build 2, nothing co-op set) ended
  after 89 s with `0xc0000374` (heap corruption; Windows wrote a dump on their PC), the same code as
  the owner's run 1, also a first start. Every later start on both PCs was clean. Not explained.
- **A run with no log:** the friend's build-3 start at 23:27:12 has no exit line in the launcher log
  and its mod log was never sent (the launcher window was closed, or the game was ended, before it
  finished); 81 s later they started again.

### Local two-player rig (2026-11-30/12-01, one PC)

The owner's second Steam account runs in a Sandboxie-Plus box (`UcoP2`, tools folder, see the
owner's TOOLS.md); `scripts/win/stage-run-p2.ps1` stages `run-p2\` (the same build, `auto_session =
"join"`, run\'s password, logs written through the box) and its `Start P2.cmd` starts the launcher in
the box with the new `--second-copy` flag. Two games run side by side; the boxed one is the second
account with its own saves. Three runs:

1. The boxed game's mod gave up on Steam after 30 s; the game itself had Steam (its save path held
   the second account's ID). Fix 1: the SteamID wait is 5 min (`steam.rs` `QUERY_MAX_ATTEMPTS`,
   `SELF_ID_TIMEOUT`).
2. Still nothing for 5 min with the game in the world: the cached flat accessor
   `SteamAPI_SteamUser_v021()` returns null inside the box. Fix 2: on null, the uncached
   `SteamInternal_FindOrCreateUserInterface(SteamAPI_GetHSteamUser(), "SteamUser021")`.
   This run also showed what the game does to its save files (all now redirected, see below).
3. The direct lookup answered at once ("user handle 1"); the two games found each other and were
   **linked with matching versions** 1 s after the joiner's attempt, and stayed linked ~5 min. Both
   closed cleanly.

**Save redirect (fix, `saves.rs` `PATH_EXPORTS`):** upstream redirected `CreateFileW` only. The game
also imports nine more path-taking `kernel32` exports, and on every save it calls
`DeleteFileW(ER0000.sl2.bak)` and `CopyFileW(ER0000.sl2 -> ER0000.sl2.bak)`. Unredirected, those hit
the **vanilla** files: each co-op save deleted the vanilla backup and copied the vanilla save over it
(which is why byte-identical checks of the vanilla files kept passing), and the co-op save never had
its own backup. All ten exports are redirected now; the vanilla and Seamless saves (8 files) stayed
byte-identical through runs 2 and 3, and `ER0000.uco.bak` now exists.

**Heap corruption at quit (0xc0000374), now 4 times:** the owner's run 1, the friend's first start,
and the boxed game in local runs 1 and 2 (both with the mod's Steam down; run 2 was not a first
start, so "first start" is not the cause). Run 3 (Steam up, `heap_check` on in the box: ~68,000
validations, clean to the end) closed cleanly. Cause unknown; `heap_check` can change timing, so one
clean run proves little.

### Join experiment (2026-12-01, local rig, `apply-experiment.ps1 -Name join`)

Host = upstream's host-session recipe with a REAL joiner (`symmetric_peer` off); joiner =
`drive_join` + `join_set_established_bit`, without the blob-gate bypass and the forced connection
poll (both now separate switches, `[debug.probes] join_keep_blob_gate` / `join_keep_poll`; default
off = upstream's bundle). Settings: `scripts/win/experiments/join-*.toml`.

Static check first (scratch tools, not in the repo): all 69 code addresses are a function start the
map pins, an exact instruction boundary (the 13 mid-function sites, decoded from their .pdata start),
or a function start the game calls / points to / `lea`s (the 12 without an unwind entry).

1. **Host crashed** (0xc0000005, in our DLL) as the driven establish ran: two diagnostic reads used
   absolute addresses (`0x1_4485_9ef0`, `+8`), i.e. the preferred base, but the game is
   ASLR-relocated. The cell itself is unchanged on 2.7.2.0. Fixed (`DLNW3D_SINGLETON_OFFSET`, `_READY_`
   on the image base), and `check-source.cjs` now fails on any absolute game address used as a pointer.
2. **Host: `lobby=Host protocol=Ingame players=1`** (frame 1605, start area 6100000, warp pending), with
   the native member graph (6 ADD-MEMBER) and `drive_add_peer` re-posting the joiner every second.
   **Joiner: the join was accepted** — readiness gate passed (bit 2 set), `join-conn-entry` →
   `join-blob-parse` with the 8-byte host blob ("connection WAS created"), `[G+0x28]=1`,
   `TryToJoinSession`, session state `+0x3cc` 1 → 4, the state-4 phase chain to
   **CLIENT-CONNECT-INIT** (`0x142405e30`). ~28 frames later `TryToJoinSession -> None`, no
   leave/teardown hook firing. Game P2P carried pings both ways throughout; the host's roster stayed
   1, no phantom. Both closed cleanly; vanilla saves byte-identical.
   Open: why the joiner drops after the connect init (upstream's note: "wall is downstream: the Steam
   vtable[0x40] call or its target"). The join drive is one-shot per process.
3. **Retrying join + poll trace** (`join_attempts = 8`, `join_force_poll_after = 4`; the `join-poll`
   hook on the joiner's connection-status poll, landmark `JOIN_POLL_SITE` +11). Host reached
   `Host/Ingame players=1` again. Every joiner attempt: join accepted, `TryToJoinSession`, connect init.
   - Attempts 1-3 (natural): the polled status reads `0x8103000200000000` for ~25-30 frames (tolerated:
     "connecting"), then `0x8114000200000002` (the same code the session-wait step logged in try 2),
     and the game resets the join to `None` that frame. Identical all three times.
   - Attempts 4-6 (status forced to 0): **`lobby=Client protocol=WaitInitData`** (the joiner as a
     real game-session client, player[0] host=false), then exactly 30 s later back to `None`; no crash.
   - The host's game **does send** real DLNW3D packets to the joiner (`GAME-SENDP2P` to the joiner,
     14 bytes); the **joiner's game never sends any** (0 `GAME-SENDP2P`), its worker drains find no
     connection entries, the peer-register lever stays armed (no remote endpoint is ever captured),
     and the host's admit path never fires. Our own channel-0 pings cross both ways throughout.
   - So the wall is the joiner's game-level transport connect: it fails locally with
     `0x8114000200000002` before anything leaves the joiner. Not the peer id: the joiner's stood-up
     SteamConnection holds the host's (`+0x128`). Next: chart what the connect init's Steam
     `vtable[0x40]` call needs on a joiner (static analysis), and what status `0x8114/0002` means.

**Static analysis of that wall (2026-12-01, 2.7.2.0; scratch tools only, nothing in the repo):**

- "CLIENT-CONNECT-INIT" `0x142405e30` is not a connect: it fetches `SteamUser021` through a SteamAPI
  context and calls `[vtable+0x40]` = `ISteamUser::StopVoiceRecording` (its sibling calls `+0x38`,
  `StartVoiceRecording`), on `session+0x5a8` = a `VoiceChatSteam@DLNR3D`. Upstream's "wall is the Steam
  vtable[0x40] call" was a misreading.
- The joiner's poll (`0x140cb2d41..`) asks `[*(G+0x60)+0x670]`'s `vtable[+8]` for the status of
  request handle `[G+0x28]`: `0x8103000200000000` = pending (wait), 0 = done (Client), anything else
  resets the join.
- **The game's session is a Steam lobby.** The session code (`SessionSteam`, `0x1424015f0..`) calls
  `SteamMatchMaking009`: `CreateLobby` (method 13, `0x142402a20`, type 2 = public), `JoinLobby` (14,
  `0x142403090`), `LeaveLobby`, member count/index, `GetLobbyOwner`, `SetLobbyOwner`.
- **The join data is the host's lobby id.** The join step `0x142403090` requires exactly 8 bytes of
  join data (else `0x8104020100000000`), stores them at `SessionSteam+0x568` and calls
  `JoinLobby(id)`; the next step `0x142403120` reports a failed call as `0x81140002_00000000 |
  ESteamAPICallFailure` — ours was **2 = InvalidHandle**: `JoinLobby` refuses a non-lobby id. The
  driver had been passing the host's player SteamID. The host side matches: `CreateLobby`'s completion
  (`0x142402a70`, `LobbyCreated_t`, callback 513) stores `m_ulSteamIDLobby` at the same `+0x568`.
- Fix (try 4 settings): the host reads its session's lobby id (`LIVE_SESSION` after its vtable is
  checked against `SessionSteam@DLNR3D` = `0x1431ff7a8`, only while `Host`, only a lobby-type SteamID)
  and publishes it as `usc_game` on our password lobby (`steam::LobbyDiscovery::exchange_game_lobby`,
  once a second from the session loop); the joiner reads it and joins with it (waiting up to 30 s,
  then the old SteamID fallback). Poll not forced.

4. **Lobby-id join (2026-12-01, local rig).** The host read its session lobby id (vtable check passed,
   a lobby-type id), published it (`usc_game`, ok), the joiner read it 0.1 s later and joined with it:
   - **Host `players=2`**: `player[1]` = the joiner, `host=false local=false cid=2 join_wait=true`,
     added by the game's own roster path (`host-roster-add`, count 1 -> 2) — upstream's best result,
     now with a real joiner and no forcing.
   - The joiner's game **sends** now: its packets reach the host's admit path (`host-admit` from the
     joiner, 1035 and 150 bytes), which never happened before. The admit's member lookup runs through
     the stood-up socket manager: `[mgr+0x48]=S`, `S+0x168` = the stub `0x142401eb0` (always
     not-found), `resolve_cb` rva `0x263d7c0` (the charted real resolver is `0x263dcb0`). Admission
     fails there.
   - The joiner's request stays pending ~15 s (893 polls), then `0x8104010200000000`; it resets and
     leaves; the host drops to `players=1`, `OnLeaveSession`, `None` 25 s later (no leave/teardown
     hook of ours fired). The one-shot create driver does not re-host, so attempts 2-3 joined a lobby
     that no longer existed (InvalidHandle again). Both closed cleanly; vanilla saves byte-identical.
   - Next: the admit path resolves members through the socket manager **we** stand up
     (`stand_up_transport`/`land_socket_holder`), whose owner is not the real session. With a real
     lobby join, try letting the game build its own transport (those levers off on the joiner first),
     or wire `S` to the live `SessionSteam`'s member lookup.
   - Correction (static, same day): the admit's socket manager is **the game's own** (not ours), and
     its `[mgr+0x40]` resolver `0x14263d7c0` is a thunk to the charted `0x14263dcb0`, which calls a
     per-socket lookup **field** `[S+0x168]`. The session's socket setup `0x142401fe0` creates its
     socket with that field set to `0x142401eb0` (`mov eax,1; ret`) on purpose: the session socket
     rejects unknown senders by design; members connect through the game's own member flow.

5. **`join2`** (2026-12-01; `apply-experiment.ps1 -Name join2`: the `join` recipe without the
   symmetric-era levers `drive_add_peer`, `register_peer_connection`, `send_type5`). Host still
   reached `Host/Ingame` (those levers are not needed for that). With the lobby-id join:
   - **The game's own handshake ran both ways**: type-5 (auth ticket) delivered to both games' validators
     (`TYPE5-VALIDATOR FIRED`, our hand-made sender off), **`BeginAuthSession` = 0 (OK)** on the joiner
     for both member connections; host `players=2` (`join_wait=true`); the host's session socket kept a
     connection entry (`entries=1`). Some joiner packets still reached the host's admit (1065 B).
   - 25 s later a P2P connect/session event (`p2p-evt-d550`, `tag1-connstatus` handler) reached the
     host's session, and the host **left by the game's own decision**: `0x140cb5470` calls
     `leave_session 0x140cb1560` when `0x140A4E710([[0x143d61ee0]+0xb0])` returns false (preceded by
     the `0x14060BFA0`/`0x1406FB0C0` checks). Roster 2 -> 1, `OnLeaveSession`, `None`.
   - The joiner's request failed 0.5 s later with `0x8104010200000000`, produced in `0x142400490`: once
     every member connection is ready (`m+0x151` and `m+0x68 == 2`) the joiner looks up the host's member
     (from the lobby owner) and fails when it is gone — a consequence of the host leaving.
   - Both closed cleanly; vanilla saves byte-identical.
   - Next: keep the host in the session past that check (upstream's `stay_connected` gate on the leave
     primitive, which this experiment had off because the leave tracer shares its site), and trace why
     the host's connection to the joiner does not complete within 25 s (the joiner packets that still
     fall to admit; the connection-table entry's key vs the joiner's id).

6. **`join3`** (`join2` + `stay_connected` on the host, `session_probe` off there; the joiner traces its
   connection table). Five join attempts against a host that stayed `Host` the whole run:
   - Every attempt: type-5 validated both ways (`BeginAuthSession` OK), host `players=2`
     (`join_wait=true`); ~30 s later the roster drops the joiner and the host's leave
     (`0x140cb58a2`) is **suppressed** — the host stays, the outcome does not change.
   - The joiner's connection table: on attempt 1 one entry keyed to **itself**; on later attempts two
     (the host's and its own), the host's dropped after ~14 s, its own kept.
   - Every attempt ends `0x8104010200000000` even with the host present: `0x142400490` takes
     `[container+0x7f8]` (`0x1423feed0`) and looks for the member with that id (`0x1423ffd30`); the
     joiner's drive-join log shows **`+0x7f8 identity=0 (EMPTY)`** (the direct bit-2 OR does not set
     it), so no member matches. In the session code `+0x7f8` is only ever reset to 0 (`0x1423f6060`,
     `0x1423f6d30`, `0x1423f6e80`), so the value it should hold is not settled statically.
   - The joiner crashed (0xc0000005, null write at `eldenring.exe+0xc91c82`) 4 s before the host was
     closed, during attempt 5 (possibly the owner closing it first). Host exit 0; vanilla saves
     byte-identical.
   - Next (`join4`): `[debug.probes] join_write_identity` writes the host's SteamID into `+0x7f8` on
     odd attempts and our own on even ones.

7. **`join4`** (identity written). **The joiner's join completed its Steam side for the first time:**
   - Host's id in `+0x7f8` (attempts 1, 3): polled status **0 (connected)** on its own after ~0.4 s,
     `lobby=Client protocol=JoinCheck players=2` — but the joiner's roster marked the HOST's id
     `local=true`, and it tore down within 0.5 s.
   - **Own id** (attempt 2): status 0, **`lobby=Client protocol=JoinCheck players=2`, `player[0]` =
     the host (`host=true local=false`), `player[1]` = us (`local=true`), `start_area_id=6100000`**
     (the host's). So `+0x7f8` is the local player's own SteamID. The host rostered the joiner too.
   - Then the **joiner itself** called `leave_session` from `0x140cb58a2` — the same
     multiplayer-can-continue check (`0x140cb5470` -> `0x140A4E710`) the host's `stay_connected`
     suppresses (most likely the offline state: neither game is signed in to the game's servers). The
     host dropped the joiner 0.35 s after rostering it.
   - Both closed cleanly (exit 0); vanilla saves byte-identical.
   - `join_write_identity` now writes our own id every attempt. Next (`join5`): `stay_connected` on the
     joiner too (`session_probe` off there, so the gate owns the `leave_session` site).

8. **`join5`** (`stay_connected` on both; own id in `+0x7f8`). Two attempts, both alike:
   - Joiner: status 0 (connected) -> `Client/JoinCheck players=2` (host remote, us local) ->
     **`WaitInitData`** -> **`WaitReloadWait`** (`start_area_id=6100000`, the host's) -> `None` ~16
     frames later. The host sent it real game packets of 979/500/86/40/101 bytes just before (the init
     data). Each side's leave was suppressed.
   - Both rosters drop the other in the same frame (host 2 -> 1; joiner 2 -> 1 at WaitReloadWait). On
     the host a real P2P event (`p2p-evt-d550`) and the connection-status handler (`tag1-connstatus`)
     ran just before.
   - `0x140cb5470` (the leave decider) is a reaction, not the cause: its leave block runs when the
     roster count `([G+0x80]-[G+0x78])>>8` is at or below a limit, i.e. after a member dropped; then
     it asks `0x140A4E710([SosDb+0xb0])` (SosDb = the sign database `0x143d61ee0`, upstream's
     COOP-FLOW-FINDINGS) and leaves.
   - `warp_possible=false` on both throughout. The host runs `suppress_leave` (its online-availability
     gate `0x140de5b80` forced true, "whether the driven host sticks + warps in"); the joiner never had
     it. Next (`join6`): `suppress_leave` on the joiner too.
   - Both exited 0; vanilla saves byte-identical.

9. **`join6`** (`suppress_leave` on the joiner too; the gate is forced on both). No change: the joiner
   goes `Client/JoinCheck players=2` -> `WaitInitData` -> (its own leave suppressed, roster 2 -> 1) ->
   `WaitReloadWait` -> `None`; the host drops the joiner 0.2 s **after** the joiner dropped it.
   - So the drop starts on the joiner, in its leave decider `0x140cb5470` at `WaitInitData`. Ahead of
     the (suppressed) `leave_session` call that block calls `0x14058EFB0` on a global when the session
     is `Client` (`[session+0xc] == 6`) or `[session+0x1c0] > 0` — the likely member teardown that
     `stay_connected` does not cover. The block is entered when the roster count
     `([G+0x80]-[G+0x78])>>8` is not above `ebx` and `0x14067B050` is false and `0x14067B290` is true.
   - **Where it stands:** the game's own lobby join, handshake, auth and init-data now run between two
     real games; the joiner reaches `WaitReloadWait` (about to reload into the host's world) and
     tears itself down there. Next: chart `0x140cb5470`'s entry conditions (`ebx`, `0x14067B050`,
     `0x14067B290`) and `0x14058EFB0`, and keep the joiner out of that block through the reload.

10. **The teardown chain, traced (2026-12-01; static + two runs with a `member-left` hook on
    `0x140cb71e0` and the caller added to the phase-step trace):**
    - `0x140cb5470` is the CSSessionManager **player-left handler** (takes a roster-entry message; `ebx
      = 1`: when one player or fewer remain it leaves). It is reached from the update task's roster
      loop (`0x140cb336e`, entries flagged `+0xEC`) and from the **member-left handler `0x140cb71e0(G,
      &id, code)`** (ignores our own id; removes now, or flags `+0xEC` when deferral applies:
      `0x140A9E4C0`, a per-protocol-state table, or a global's `+0x8a` bit).
    - `member-left` fires from the update task's event dispatch (`0x140cb318f`, code = event `+8`).
      Joiner: **itself** at `JoinCheck`, then **the host** at `WaitInitData`/`WaitReloadWait`, both with
      `0x8104000500000000`; host: the joiner with `0x8000200900000000` (produced in `0x14264a9b5`).
    - `0x8104000500000000` is produced by `SessionSteam` step **`0x142400e90`**, which disconnects
      **every** member with that code. It is the last step of the network session's **leave chain**:
      `0x142400f70` (`Session::Leave()`, vtable slot `+0xa0` of `Session@DLNR3D`/`SessionSteam@DLNR3D`;
      upstream's "phase-fcfc0") -> `0x142400d80` (stop voice, "phase-fcdd0") -> `0x142400db0` (wait for
      voice to stop or time out: vt `+0x108`/`+0x120`) -> `0x142400e90`. Upstream's "state-4 connect chain
      ... connect-init `0x142405e30`" is this leave chain (`0x142405e30` = `StopVoiceRecording`).
    - On the joiner `Session::Leave()` runs **as a step of its own network session** right at
      `JoinCheck` (caller = the step runner `0x142403cb0`, which calls the current step through
      `[[[task+0x18]]+0x10]+8`). No code loads `0x142400f70` by address, so the step pointer is aimed
      into the vtable (`+8` landing on slot `+0xa0`). The packet pump's type-8 case calls the
      **member's** `+0xa0` (`SessionMemberSteam`: `ret 0`), not this.
    - Next: find what sets the joiner's session step to `Leave()` at `JoinCheck` (the step setter
      `0x142403C10` and its callers that pass a vtable-relative pointer), i.e. why the joiner's network
      session decides to leave as soon as the CSSessionManager join completes.

11. **Why the joiner's session left, and the fix (2026-12-01; static + three runs: join6 with
    step-set/step-push hooks, join7 with `Fail` + leave-request hooks, join8 with the fix):**
    - The step pointer is a **vcall thunk**: `0x1423fe9b0` = `mov rax,[rcx]; jmp [rax+0xa0]` (no
      unwind entry, so function scans miss it). Two functions set it as the next step: `0x1424003b0`
      (after the session's `Fail(code)` method, vtable `+0x118` = `0x1423ff8b0`; sets `[session+0x3cc] =
      4`) and `0x142400e00` (a queued leave task; sets `[session+0x3cc] = 3`).
    - join7: `Fail` never fired. The leave comes from **`0x1423ff380(session, code)`**, which queues
      the `0x142400e00` task with a reason (`0x1423ff320` is its twin for the network manager's
      `LeaveSession(id)` virtual `0x1423fa4a0`, which also never fired). Every attempt, as the join
      starts (`TryToJoinSession`, session state 1), the session's vtable `+0xe0` update queues it with
      **`0x8102000400000000`**; the task runs at `JoinCheck`.
    - The condition (`0x1424036d2`): `[container+0xa8]` set, `[container+0x7c0]` bit **0x8** clear,
      and no leave already queued (`[session+0x560]`). Bit 0x8 = **signed in to Steam**: the real
      session-established handler `0x1423f8820` sets it after `ISteamUser::BLoggedOn()` (vtable `+8` of
      the interface behind `0x143B4FA70`) and fails with the same code otherwise; `0x1423f8a80` follows
      Steam's server connect/disconnect events. The join lever (`join_set_established_bit`) ORs only
      bit 2 by hand (calling the handler crashed in 2026-07), so bit 0x8 was never set.
    - **Fix (join8, `join_set_online_bit`):** the lever sets bits 2 and 0x8. Result: **no leave
      request, no teardown**. The joiner sits at `Client/WaitReloadWait` with `players=2` and the host at
      `Host/Ingame` with `players=2`, both stable for minutes (first time). Nothing changes on screen.
    - Still open: the reload into the host's world never starts. At `WaitInitData` the update task
      (`0x140cb40df` ff.) calls `0x140cb5c50` and the game's reload request `0x140A052E0([global
      0x143D61EE0]+0xa8)`; game code then sets `WaitReloadWait` (`0x140cb29f0`, from `0x140a45390`,
      `0x1409fecf0`, `0x140ca4000`), and the map load is what moves it on (`0x140af6f90` moves
      `WaitReload` (4) to `WaitReload2` (5) via `0x140cb2960`). Next: what `WaitReloadWait` waits for
      before the load starts (the host's data, a fade, or a gate the mod's settings close).
    - Side notes: the `Fail` hook at `0x1423ff8b0` placed once and then failed to place ("Disassemble")
      in two later builds; the leave hooks at `0x1423ff380`/`0x1423ff320`/`0x1423fa4a0` place fine.
      When the owner closed both games (~4 min into the held session) both crashed the same way:
      `eldenring.exe+0xc91c82` writing to 0, called from the socket layer at `0x142646xxx`-`0x142648c2f`
      (the transport the mod stands up), exit `0xc0000005`. The same crash was seen once before on a
      forced close. Saves unchanged.

12. **What `WaitReloadWait` waits for (2026-12-01; static + two join8 runs with log-only reload hooks):**
    - Protocol 3 is set by `0x140cb29f0(G, dl)`, here from the per-frame client check `0x140ca4000`
      (`0xca428b`, called by the update task at `0xcb3396`) with `dl = 1`: lobby 6 + protocol 2 + init data
      received (`0x140C9B7E0([sub+0x18])`). If the game step (`0x14067A280`) is `0xE` it goes through the
      **quick-match controller** instead: `[[0x143D61EE0]+0xb0]` holds `CSQuickMatchingCtrl` (its state
      table is built by `0x1400a1270`: STEP_None, SearchRegister, GuestInviteWait, GuestWaitSession,
      GuestReadyWait, GuestMoveMap, GuestInGame, HostWaitSesstion, HostInvite, HostReadyWait,
      HostReadyWaitBlockList `0x140a48ca0`, HostMoveMap, HostInGame, Unregister). The co-op join does not
      use it: `0x140a45390`/`0x140a48ca0` never ran.
    - With `dl = 1`, `0x140cb29f0` calls `0x14058E010` on the object at `[0x143D6EED8]` (a reload/restart
      object of the same family as the death restart `0x140595bf0`/`0x140595760`) and `0x140A05310` on the
      reload controller `[[0x143D61EE0]+0xa8]` (clears its `+0xe0` request). The reload request
      `0x140A052E0` never fired (the update task's own `WaitInitData` branch never ran: `0x140ca4000` moved
      the protocol first).
    - The map move that should follow is armed by `0x1409fc780` (callers `0x140596470` from the reload
      object's `0x14058e530(obj, reason)` switch, `0x1405f2c40` from `0x14065bc30`, and `0x1409fecd2`); it
      never armed on the joiner, and `0x1409fecf0`/`0x1409fc150` stayed at state 0.
    - Next run: hook `0x14058E010`, `0x14058e400` (called by the update task at `0xcb2ef4`),
      `0x14058e530` (the reason) and `0x140596470`, to see where the reload object stops.
    - One joiner start crashed at the title (`eldenring.exe+0x1f64f4d`, a read of `-1` in a tree walk,
      before any session) with the reload hooks in; the restart with the same build did not. Not
      explained.

13. **The client join, mapped end to end (2026-12-01; static analysis of 2.7.2.0 by three parallel
    reads, the key points re-checked by hand).** The scans before this one missed the leaf setters
    (no unwind entry): `0x140CB29E0` sets protocol 4, `0x140CB2950` sets 6, `0x140CB16A0` sets 0.

    | Step | Setter | Called from | Needs |
    |---|---|---|---|
    | 0 -> 1 JoinCheck | `0x140cb5dea` (also lobby 6) | `0x140cb5db0` | the join starts |
    | 1 -> 2 WaitInitData | `0x140cb40c8` | update task `0x140cb2b40` | every member's `+0xEB` cleared by a type-0 reply (`0x140c9fb60`); type-1 or the `+0x198` timer = fail |
    | 2 -> 3 WaitReloadWait | `0x140cb29f0(G, dl=1)` | `0x140ca4000` (per frame) | lobby 6, protocol 2, init data received (packet 0x10, `0x140c9b7e0`); quick-match branch when `GameMan+0xd88 == 0xE` |
    | **3 -> 4 WaitReload** | **`0x140CB29E0`** | `0x1405F83A0` (tail jumps) | **the script chain below** |
    | 4 -> 5 WaitReload2 | `0x140cb2960` | `MoveMapStep::STEP_CreateDrawPlan` `0x140af6f90` | the map load; the joiner sends packet 0x0A to the host here |
    | 5 -> 6 Ingame | `0x140CB2950` | `MoveMapStep::STEP_TexStabilizeWait` `0x140afae50` | load finished |

    - **3 -> 4 is local, not a message from the host.** `0x140cb29f0(dl=1)` calls `0x14058E010` on the
      script event manager `[0x143D6EED8]` (needs its Lua state `[+8]`). It turns the **join type**
      `i32 [GameMan+0xd84]` (GameMan = `[0x143D709A8]`) into a script event name: -1
      `OnBeJoinStart_White`, -2 `_Black`, -3 `_ForceJoin`, ... (about 20, down to
      `_ForceJoinDmyMultiForceJoin_SessionGuest`), any value > 0 `OnBeJoinStart_ForceSummon`, and **0
      raises nothing**. `OnBeJoinStart_White` (`0x14059C800`) needs the local player alive and queues
      `SummonReloadStart` (event 4059; it fires once a menu check `0x14080E820` clears);
      `SummonReloadStart` (`0x1405A1710`) calls `0x1405F83A0`, which sets protocol 4 (or 7 on a
      re-entry).
    - **The driven join leaves the join type 0.** An unmodded join goes through `CS::JoinSessionJob` /
      `BreakInJoinSessionJob` (`0x140A242A0`), which fills a join-info struct and calls `0x1406FBB50` ->
      `0x1406FC820` (writes GameMan: `+0xd84` join type via `0x14067BE90`, `+0xd88`/`+0xd89`, the reload
      destination `+0xac8` map, `+0xacc..+0xad4` position, `+0xae0` angle, `+0xaf0 = 0`, `+0xaf4 = -1`,
      `+0xaf8`, `+0xafc`) and then the session join `0x140CB1470`. The mod calls the session join directly.
    - After 4 the load takes over: `InGameStep::STEP_MoveMap_Update` (`0x140AEDEF0`) uses the destination
      (`+0xac8`, `+0xaf4`); `0x14067E560`/`0x14067E6E0` load the character from the init data.
    - Messages during a join (host -> joiner, all sent once from roster-add `0x140CB5FE0`): 0x07 roster,
      0x10 init data, 0x11, 0x40, 0x1E, 0x0C; joiner -> host 0x0A at WaitReload2. Before Ingame only the
      types in the table at `0x140CB10D0` pass. None of them gates 3 -> 4.
    - Correction to item 12: `0x140A052E0` is an abort/return request (called from the join-failure
      reset), not the forward reload.
    - `OnBeJoinStart_White` registers a `CSLuaEventConditionSummonMessageClose` (type 0x3A, id 4059): the
      `SummonReloadStart` event fires when that summon message closes. If the message never shows or
      closes, the chain stops there. `STEP_MoveMap_Update` loads `GameMan+0xAC8` at protocol 4 and skips
      the load when it is -1. Names: `[0x143D61EE0]` = CSNetManImp, `[0x143D6EED8]+8` =
      CSLuaEventScriptImitation, `[GameMan+0xD90]` = `CS::PartyMemberInfo` (its warp machine at
      `+0x174`, `0x1409fc780`, serves `Lua_Warp`, not a normal join).
    - **Plan (join9):** on the joiner at `WaitReloadWait`, (a) write the host's place (published by the
      host as `usc_dest`: block + Havok position) into GameMan's destination fields, then (b) set the join
      type to -1 (white phantom) when it is 0, right before `0x14058E010` reads it. Log every step of
      the chain: `0x14058E010`, `OnBeJoinStart_White`, `SummonReloadStart`, `0x1405F83A0`, the protocol.

14. **join9 result (2026-12-01, local rig): the joiner starts loading the host's world.** At
    `WaitReloadWait` the joiner's join type was 0 and its destination map -1, as mapped. With the host's
    place (`usc_dest` = block `0x3c0a0902` + Havok position) and type -1 written: `OnBeJoinStart_White`
    ran at once, the game showed "being summoned as a cooperator", `SummonReloadStart` ran ~5.7 s later
    (the summon message closed), and the protocol went to **`WaitReload`** (first time). The loading
    screen then stayed up with the game responsive (protocol 4, both rosters `players=2`). The load is
    the `MoveMapStep` machine (table built by `0x1400a40c0`): BeginInit, MsbLoad, MsbLoadWait,
    WorldResWait, CurrentLodBlockWait, LeaveSessionWait, SignIn, SignInWaitAndLogIn (waits on
    `0x140CADC40` unless `0x14067B490`), WaitChrTypeSyncReady_forInvadeNpcWorld, then CreateDrawPlan
    (4 -> 5), InitAnim, ..., TexStabilizeWait (5 -> 6), HorseWait, MoveMap, Cleanup, Finish. Next run
    logs which step it waits in. Closing both games still crashes at `+0xc91c82`.

15. **The first full join (2026-12-01, local rig, join9 build with step logging).**
    - With the host character's block + Havok position as the destination (`0x3c0a0902` =
      m60_10_09_02, (-4.3, 2.7, -0.3)) the joiner's load passed BeginInit, MsbLoad and MsbLoadWait and
      then sat in **`STEP_WorldResWait`** (thousands of calls): its streaming loader never finished
      around that place.
    - Next run the host published nothing (its `GameMan+0x14` read 0/-1, which the new code skips), so
      the destination stayed `-1`. The joiner then went **`WaitReload` -> `WaitReload2` -> `Ingame`**
      (players=2 on both sides; the first complete join). It landed in block `m255_255_255_255` at
      (0, -11.9, 0), **fell through the map and died** ~5 s later. On screen (owner): "being summoned",
      then the game dropped to the **main menu**; pressing Continue loaded in with the cooperator
      banner ("summoned to defeat ..."), the character fell through the floor, died, and "returning to
      your world" followed; the game then sent the phantom home
      (leave `0x8104000600000000`, rosters 2 -> 1) and the join driver joined again.
    - So everything up to the in-world spawn works; the open problem is the **destination format**
      (what the join info's map id and position are, and how to build them from the host's state).
      A static read of that is under way.

16. **The joiner is summoned into the host's world (2026-12-01, local rig).**
    - Destination format (static read): the join info carries a **level-00 block id** (`0xAARRCCLL`;
      open-world tiles `m60_XX_YY_00`) and a **position local to that block** (`BlockPosition`: x/z within
      the tile, y absolute) plus yaw. `ChrIns.block_id` is a level-02 tile in the open world
      (`m60_10_09_02`) and the physics position is Havok space: both wrong for this. The game keeps the
      right pair on the player every frame: `PlayerIns.current_block_id` (+0x6D0) and
      `PlayerIns.block_position` (+0x6C0..+0x6CC, refreshed by `0x14065B1B0` via `0x14061F570`). The
      start-point choice `0x140AFE740` (run from `STEP_WorldResWait`) turns them into a Havok position with
      `0x14061F420` and writes `GameMan+0xAA0`. In the game library the GameMan fields are
      `load_target_block_id` (+0xAC8), `multiplay_join_block_pos` (+0xACC), orientation (+0xAE0),
      `ceremony_entry_point_entity_id` (+0xAF0, must be 0), `target_ceremony` (+0xAF4 = -1),
      `entryfilelist_id` (+0xAF8, -1 here).
    - The host now publishes `current_block_id:block_position:yaw` (`usc_dest`); the joiner writes all
      of those fields at `WaitReloadWait` (y + 0.5 m). Run: host place `0x3c2a2400` (m60_42_36_00) at
      (-12.3, 90.7, -48.1). The joiner went `WaitReloadWait` -> `WaitReload` (summon message closed after
      5.8 s) -> `WaitReload2` (5.5 s later) -> **`Ingame`** (4 s later), **standing in the host's world**
      ~6 m from the host (owner: "I was successfully summoned"). The earlier retry where the joiner died
      while being summoned was a leftover from the previous test's fall (death counted at load).
    - Owner: the joiner shows the white-phantom outline and the summon messages ("being summoned",
      "summoned to defeat ..."); Seamless Co-op shows neither. **Goal:** partners join without summon
      banners and look like normal characters. Both come from the join type (-1 = the summon-sign
      flavour) and the character type the game gives the joiner; try the session-guest join types (e.g.
      `OnBeJoinStart_ForceJoinDmyMultiForceJoin_SessionGuest`) and the character type once characters
      appear and the connection holds.
    - Owner: "once the second player was summoned the boss disappeared" (which game not yet known; if the
      host's, its world did switch into a multiplayer state for the join).
    - **Open: neither game shows the other player.** Both presence probes count 0 phantoms; the host's
      roster entry for the joiner had `join_wait=true` and `cid=-1` at join time. Right after `Ingame` the
      joiner's game asked to leave (`leave_session` from `0x140b79f58`, no unwind entry); stay_connected
      held the session. Next: map statically how a joining phantom's character is created on both games
      (which messages carry the character data, what clears `join_wait` and assigns the character id, and
      what that leave request is), then one instrumented run.

17. **How each game creates the other player's character (2026-12-01, static analysis of 2.7.2.0).**
    The same code runs on host and joiner; the summon sign, join type and GameMan fields are not part of it.
    - **Data first.** A game builds another player's PlayerIns only once it has that player's packets
      **0x08** (base data, receiver `0x140CA5B30`), **0x0B** (chr type, `0x140C9E970`) and **0x0C**
      (equipment, `0x140C9BEC0`). `GameDataMan` (`[0x143D64FB8]`) keeps a byte per game-data slot at
      `[+0x20][idx]`: bit 1 at roster-add (`0x140257C60`), 2 / 8 / 4 for the three packets; 0xF = ready.
    - **Creator.** `TestNetStep::STEP_Update` (`0x140B08780`) -> `0x140B09670` -> `0x140CB1AC0` (protocol 6/7;
      the first roster entry with join_wait +0xEA = 1, game-data index +0xD0 != -1 and state 0xF; clears
      join_wait **before** creating, so a failed create is not retried) -> `0x140B091A0` -> `0x140508070`
      (a free `player_chr_set` slot, chr type from PlayerGameData+0x98, party member `0x1409FB060`). The step
      runs it only if `CSSessionManager+0x8 != 0` (set when the session create/join async op completes) or
      PartyMemberInfo `+0x174` in {1, 2} or `+0x1A2 != 0`.
    - **Sending.** `0x140CA1B40(member)` sends 0x18, 0x0B, 0x08, 0x0C, 0x0D, 0x29 once per member
      (`+0xEF`), only with a valid local character id `[[GameDataMan+8]+8]` (1..0x270D), the main
      PlayerIns present and `ChrIns+0x58` vf+0x10 == 1. The **host** assigns the joiner's cid at roster-add
      (`0x1404C8BC0`, lobby 3) and sends it in **0x07**; the joiner accepts 0x07 (`0x140C9E4C0`) **only at
      protocol 1 or 2** (cid 1..9997, horse-handle area check) and writes PlayerGameData+8 / +0x950.
    - **Order in an unmodded summon.** Joiner at WaitReload2 sends **0x0A** ("send me your character") to
      every join_wait member; the host answers 0x0A (`0x140C9EF40`) with `0x140CA1B40` at protocol 6 (else
      queued). The joiner sends its own character once, at `MoveMapStep::STEP_HorseWait` (`0x140AF82E0`,
      `0x140CB2420` -> `0x140CA1DD0`). Then `TestNetStep` builds the PlayerIns on both sides.
    - Packets read before Ingame (table `0x140CB10D0`): 3 7 8 9 A B C 10 11 1E 21 23 35 36 37 3A 42 43 48 49
      4A 4D 52 54 55 58 59 5A 5B 5C 5E 64 65 69 6A 6B 6D 6F 71 72 73 75 76 77 78; nothing is read while the
      lobby state is 0, 2, 5 or 7.
    - Suspects, most likely first: the joiner's own cid never set (0x07 missed or rejected), so it never
      sends its character; one of the three packets missing on one side; `TestNetStep`'s gate
      (`G+0x8`); the create failing; the leave request right after Ingame pausing reads. The next run logs,
      ~1/s on change on both games: lobby, protocol, `G+0x8`, local cid, PIM `+0x174`/`+0x1A2`, and per roster
      entry its index, cid, join_wait, sent/got flags and data state; plus hooks on `0x140CA1B40`,
      `0x140CA1DB4` (sent), `0x140CA1DD0` and `0x140B091A0`.

18. **Both players see each other (2026-12-01, local rig, join10).**
    - The spawn status showed, on both games, the other player's data state stuck at **0xD**: the
      character type (0x0B) and equipment (0x0C) arrived, the base data (0x08) was rejected. The 0x08
      check (`0x140CA5220`) rejects a sender whose id (`[packet+4]`) equals this game's own
      (`0x140A1D500([0x143D74F28])`, compared at `0x140CA52B2`). On the rig that id is **0 on both
      games** (offline mode), so this is not a copied-save artefact (as first guessed): two real players
      in offline mode would hit it too. `rig_same_character_ok` (hook at `0x140CA52B2`: on equal ids,
      hand the check a different local id) is the stopgap; it needs a proper always-on fix.
    - The host's socket manager was seeded with the wrong layout by `drive_establish_handler` (a straight
      0x48-byte copy; the handler maps desc `[0x00..0x18]`, `[0x18..0x2c]`, `[0x2c..0x38]`, byte `0x3c` to
      settings `0x58`, `0x78`, `0x90`, `0x9c`). Fixed; the joiner had timed the host out ~25 s after the
      last traffic in every earlier run.
    - Result: both data states 0xF, join_wait cleared on both, `TestNetStep` created the remote
      PlayerIns on both games (presence probe `SPAWNED`, `phantoms=1 remote=1`), **both players see each
      other** (owner), still connected minutes later. Movement smoothness can't be judged on one PC
      (both games run slowly); test it with a second person.
    - A status readout of the socket settings through a wrong pointer chain crashed the joiner in our
      DLL once (`unseamless_coop.dll+0x1d1db`); removed.

19. **Leave key (2026-12-01).** `gameplay.leave_session_key` (default `F10`; only the game window in
    front reacts) lets the game's own `leave_session` (`0x140CB1560`) through stay_connected once
    (`allow_next_leave`), calls it on the game thread, drops the side channel and stops the join driver.
    Run: the guest pressed it -> `OnLeaveSession` -> `None` within a second, back in its own world; the
    host saw the member leave (`0x8000200900000000`) and despawned the guest's character. **But ~5 s later
    the host's own game ran the return-home routine** (`0x1405F8E70` via `0x140596450` from `0x14059E5A7`,
    the shared go-home script action) and went to the **main menu**. That is the game's reaction on a
    host after a phantom leaves (any leave, not just the key); being read with the deaths/returns-home map.
    - Quitting: the guest (side channel already closed by the key) used Return to Desktop and exited cleanly
      (0x0). The host was closed with the window's X button (owner) with the side channel still open and crashed during
      shutdown in `steam_api64.dll+0x1873` (a read of an address in no loaded module; no game or mod frame
      on the stack). Likely: the side channel's Steam callbacks still registered at `SteamAPI_Shutdown`.
      To do: close the side channel (as the key does) when the game quits. The side channel registers no
      Steam callbacks (it polls), so the likelier cause is its own driver thread calling Steam after the
      game unloaded the Steam client. **Fix (built, not yet run):** `steam::install_shutdown_hook` hooks
      `SteamAPI_Shutdown` and first runs `coop::shutdown_and_wait` (ends the side channel, waits up to 3 s
      for its driver threads, counted by `spawn_driver`).
20. **Playing like solo: map and first set (2026-12-01, static analysis of 2.7.2.0 by two parallel
    reads; first set built as `gameplay.solo_rules`, experiment join11).**
    - **Why the host went to the main menu.** `CSLuaEventManImp::OnLeavePlayer` (`0x14058E880`) reads the
      leaving player's `PlayerGameData.multiplay_role` (+0xE5); role 0 (Host) means "the session host
      left", so it saves and queues `OnLeave_Limit` (event 4046, `0x14059E5F0` -> shared go-home action
      `0x14059E490` -> `0x140596450` -> `0x1405F8E70`). The driven join never set the joiner's role (an
      unmodded summon is WhiteSummon = 1). Fix: the joiner sets its own role 1 with the join type.
    - **The go-home routine** `0x1405F8E70` (warp_requested, chr type reset, and `leave_session` via
      `0x1409F9F10` unless protocol 7) is reached through the wrapper `0x140596450` from BlockClear2_3
      (`0x140598BD8`, boss killed: "duty fulfilled"), HostDead_1 (`0x14059A66E`), the shared action
      `0x14059E490` (OnLeave_Limit, kick-outs, ClientLeaveAroundHost, OnLeaveMagic, P2P timeout),
      Failed_BossAreaMission_LeaveMap, the death restart (`CSDeathRestartEvent` `0x14059FB20`) and more.
      **Protocol 7** (`0x140CB2A60(G, 1)`) is the game's reload-but-stay-in-session mode: no leave, and
      `STEP_CreateDrawPlan` re-arms join_wait so characters are rebuilt after the load.
    - **Restrictions.** PlayerIns slot 25 (`0x140661030`) applies **SpEffect 4271** every frame in
      multiplay; its stateInfo 278 makes `CanWarp` (`0x1407C6040`) refuse travel (message from
      `0x1407A1820`). A grace's talk script asks env **52** (`0x140EA5794` -> `0x1409FA750`: multiplay?).
      Torrent's whistle (goods 130) is gated by EquipParamGoods +0x48 bits (`enable_multi` 0x10,
      `enable_white` 0x04) in `0x14068F310` / `0x140D3D090`. The area tether (`0x140CBB110`) is off while
      the mod holds `disable_multiplay_restriction` (+0x104) every frame.
    - **First set (built):** the role fix; patch `0x1406612F6` `74`->`EB` (SpEffect 4271 always removed);
      patch `0x140EA579C` call -> `xor eax,eax` + nops (env 52 = no multiplay); a `Retn` hook on
      `0x140596450` that skips the go-home while the local player is alive and the lobby is Host/Client.
      Later: deaths via protocol 7 (guest: `0x1405A9330`; host: before the kick `0x1405A89A0`), the
      guest's `HostDead` (`0x14059A430`), Torrent (param bits), travel together (the guest's warp leaves
      at `0x1405F8EFD`), proxy+0x88 bits and imitation+0xC after skipped chains (softlock risk), the
      main-menu flag setter `0x14080EF40` for logging.
    - Risks noted: a grace rest respawns enemies and saves on both games; a host warp with a guest present
      reloads only the host (desync); SpEffect 4271's full param content is unread.
    - **join11 live (2026-12-01):** the role fix took (the joiner's PlayerGameData+0xE5 was 0, now 1);
      both patches applied; the go-home skip hook refused to stack on the session probe's read-only
      tracer of the same wrapper (fixed: that tracer is off when `solo_rules` is on). The **host can rest
      at a grace** (was blocked) but sees a **7-10 s black screen** before the grace menu; the **guest
      cannot rest** at a grace; the guest shows a **red glow** in both games (its character type; to log
      and to set to a normal type); the **NPC that sits at that grace disappeared** (many NPCs, and
      probably the earlier vanished boss, are hidden by the world's event scripts while multiplay is on:
      to find where those scripts ask "multiplayer?" and answer no in a mod session). On the host the
      guest's character stays `ReadyForActivation`, never `Active` (both still see each other).
    - **Third gameplay run (2026-12-01):** all switches on (talk client check off, rest wait 10 s ->
      1.5 s, Torrent's whistle flags were multi=0 white=0 -> 1/1, role re-set to 1 after the reload).
      Host: rests at a grace with no stall; sees the grace NPC and the Tree Sentinel at session start, but
      **after a rest both disappear**. Guest: **no grace prompt at all**, and **never sees the NPC or the
      Tree Sentinel** (a vanilla phantom can fight the Tree Sentinel, so the MultiplayState override may
      be what hides it on the guest). A static read of the remaining world-script conditions
      (ClientTypeCount, IsMyWorld, MyMapOwner) and the guest's grace availability is under way.
    - Guest pressed F10: while leaving (the session ended, so the MultiplayState override switched off
      on the guest) **the NPC and the Tree Sentinel appeared on the guest** (the NPC as a ghost, i.e. an
      NPC of another's world), then the trip home started. So **on the guest the override itself hides
      them** (Client + "solo" answers send its scripts down a hiding path). Next: override on the host
      only; log the guest's conditions.
    - A log-only mid-function hook at `0x140CA1DB4` crashed the guest (ILLEGAL_INSTRUCTION at `+0xca1dbe`,
      ~1 s after Ingame): eight branches of `0x140CA1B40` jump to `0x140CA1DBB`, inside the bytes the hook
      stole. Removed. **Rule: a mid-function hook needs a check that no branch targets its stolen bytes**
      (the base-data hook at `0x140CA52B2` was checked: none).
    - **Torrent** (owner): the host has not had Melina's offer yet and wants it only once the guest gets
      Torrent too: the first shared-progress test case (host's event -> guest gets the same event flag
      and the whistle item).
    - Owner: "white debug balls over my head". Those are upstream's overhead nameplate dots
      (`native_nameplates`, the game's `CSEzDraw`). **Now off by default** (`[nameplates] enabled = false`).

21. **Second set: conditions, graces, deaths, leaving (2026-12-01, static analysis of 2.7.2.0 by three
    read-only passes; NOT live-tested, one batched run next; owner: batch fixes, no small runs).**
    - Fourth run: with the host pressing F10, the guest **saw the NPC and the Tree Sentinel (already in
      sync with the host's) the moment it stopped being a Client**. The guest's join driver then drove a
      second join to the gone host; the swallowed `Fail`s kept that dead session's step running and the
      guest hung. Fix: once a game has been a Client, a session that ends stops the join driver
      (`WAS_CLIENT`) and failures are no longer swallowed.
    - **World conditions.** Every EcTest's test is `test(this, scratch, r8 = CSEmkEventIns)`, verdict in
      bit 0 of `[this+0x18]`. The asking event (vtable `0x142A62D40`): `+0x30` id, `+0x34` slot, `+0x7C`
      block. MultiplayState states 5/6 are invasion / invasion pending (not party/ceremony).
      ClientTypeCount (`0x14057A750`: `+0x28` type, `+0x29` comparison, `+0x2A` count) counts with
      `0x1409FA050` (coop chr types 1/17/19 in the party table; the local player too when a Client), its
      only caller; it exists only as immediate EMEVD checks, run when events start, so a rest's event
      restart saw one coop client and hid the NPC and the boss again. IsMyWorld: test `0x14057F9B0` and an
      inlined immediate builder `0x14057F7B0` (al = verdict). IsMyMapOwner `0x14057F5A0` (looks the
      event's block up in the session's owned-block set).
    - Changes: guest answers Client (state 1) false, nothing else; the coop count reads 0 in a session;
      a condition log on MultiplayState, ClientTypeCount, IsMyWorld (+ immediate), IsMyMapOwner (each
      event/operands verdict logged on change, up to 3000 lines).
    - **Graces.** The prompt is the grace talk script's; it asks the button (env 56) only after its
      conditions, among them env 37 "usable" (`0x1401C9BC0` -> lookup `0x1401CAAD0`). The bonfire
      database `[[0x143D61EE0]+0x88]` keeps Local `+0x08` / Remote `+0x20` lists chosen by world type
      (`0x14067AB20` reads GameMan+0xBCA); a Remote guest's list was empty (packet 0x11 never sent), so
      every grace read unusable. Fix: the lookup, the map-load insert and the glow read call
      `xor eax,eax` instead (the guest's own save's graces); `check_condition`'s first-lighting skip for
      lobby 6 (`cmp [rax+0Ch],6` at `0x1405AB0F5`) compares with 0xFF. Expected side effect: a guest's
      rest respawns its own copy of the enemies (out of sync with the host until a load).
    - **Deaths.** The death watcher `0x14059FB20` (Lua id 10000) sorts by chr type and lobby. Host with
      others: Lua event 4000 HostDead via `0x140592E90` at `0x1405A0353` (guests: results screen, then
      HostDead_1 sends them home), packet 0x1D (text only), then the restart kick `0x1405A89A0`. Guest:
      `0x1405A76E0` -> ... -> phantom go-home `0x1405A9330` (respawn target `0x595BF0`, the go-home wrapper
      `0x140596450` -> `0x1405F8E70`). `0x1405F8E70` leaves the session only when protocol != 7 and
      world type != 0. The game's own stay-in-host's-world reload `0x1405F3950`: `0x140CB2A60(G, 0)`
      (protocol 7), `0x140CA0FD0(_, 1)` (packet 0x65: warping), target, `0x1405F8E70`; after the load
      protocol 7 sends packet 0x77 / gets 0x78 and goes back to 6. Changes: a dead guest in an Ingame
      session makes those two calls in the go-home hook first (reloads at its own respawn point in the
      host's world); the HostDead send at `0x1405A0353` is `nop`ed (the host restarts at its grace and
      never leaves: its world type is 0). Not done: the guest following the host after a host death, the
      phantom's rune drop (`0x1405961D0` only runs for host chr types).
    - **Leaving.** The host, alone ~3 s after its guest left, ends the session itself (the leave key's
      path). The phantom look stays off in any session lobby state (the glow came back during a leave).
    - **Fifth run (2026-12-01, this set):** all patches applied on both games; join to Ingame; the host
      ended its session by itself ~3 s after the guest's F10 (works). Guest: still no grace prompt (its
      grace level query now reads its own list: 0x79f -> 1; the prompt has another gate) and still no
      NPC / Tree Sentinel. Host: NPC and boss gone after a rest, back the moment the guest left. Condition
      log: the guest never asks MultiplayState 1 here; as a Client it asks **2 and 3 -> true** (events
      711, 930, 936, 1704, 1705, 1720 slots, 1770, 1790, 1042362652..., 90005881) and they flip to false
      while leaving (when the NPC appears). No ClientTypeCount calls at all on either game.
      **Next:** guest answers 2/3 false too (not 4); hook the ChrType test `0x14057A420` (prologue
      `48 89 5C 24 08 57 48 83 EC 20 0F BE 51 2C`; type `[this+0x2C]` i8, count via `0x1405E2260(&[this+0x28],
      type)`, comparison `[this+0x30]` (0 ==, 1 !=, 2 >, 3 <, 4 >=, 5 <=) against f32 `[this+0x34]`, ratio flag
      `[this+0x38]`, verdict bit 0 of `[this+0x18]`): in a session, for a coop type (the game's table
      `0x143B1EC00`, 20 bytes per type, byte +9 set: types 1, 17, 19) recompute the verdict with count 0,
      and log it — the likely hider on the host after a rest and on the guest. Then map the grace
      prompt's remaining gate (env 235 "other players", the action button area env 56).
    - **Sixth set (2026-12-01, built, NOT live-tested):** the guest answers MultiplayState 2/3 false
      (4 vanilla); the ChrType test reads "no co-op phantoms" in a session (coop types from the game's
      table); talk env 235 (`0x1409FA7D0` call at `0x140EA7699`) -> 0; a talk-question log on the
      dispatcher `0x140EA3B90(rcx = script env, rdx = result: [rdx] i32, [rdx+8] type, r8 = question:
      vtable +8 = id 0..0xEF, byte index table 0x140EA7A14, jump table 0x140EA7860)`, per (script,
      question) on change in a session — to find the grace script's failing question if the prompt is
      still missing (the fifth run's guest never asked env 37).
    - **Sixth run:** all of it applied; the guest still saw no NPC / boss, while **on the host the boss
      attacked the guest**; while the guest left (F10) it saw them and **the boss's hits landed**. Guest
      talk log: the grace script asks env 38, 52, 37, 56, 19; **env 37 (usable) read 0**. Host ended its
      session alone (works again).
    - **Seventh set (built, NOT live-tested):** (a) grace usable: `check_condition` `0x1405AB070` writes
      usable = none of `+0x3C` (0 here), `+0x3D` (asset unresolved), `+0x3E` (enemy near) via
      `0x1401CA490(&this+0x20, usable, level [this+0x30])`; for a Client the flags are logged and the item
      written usable after it. (b) **Characters on a guest** (static map): ChrSetEntry `+8` status, `+9`
      target (0 unload, 2 inactive, 4 active; status 4 = the normal active state, so the players' 4 is
      fine); `0x1403F8800` lowers a target 4 to 2 in a session (`0x140CB0FC0`: lobby 3, or 6 with a
      Remote world) unless `ChrIns+0x1C8` bit 0x10, authority (`0x1403F4060`) or NetChrSetSync ready
      (`[[WCM+0x1E5E0]+0x10+set*8]+0x18` u32 per entry, bit0 ready, bit1 authority; set by `0x1404DB980`
      on packet 0x17). The handshake: wanted lists (0x16) go to each character's block owner
      (`0x140509150` -> `0x140CB08F0`, owner map `MOM = [SM+0x30]` head `+0x8` size `+0x10`, nodes `+0x20`
      block, `+0x28` owner id; own set `+0x20`/`+0x28`), the owner replies 0x17; no owner = nothing sent.
      A guest learns owners only from packet 0x36 (read only in lobby 6, `0x140C97A40`), sent once by
      the host's AddMember `0x140CB5FE0` -> `0x140C96A20(MOM, &steam_id)`. Change: the host calls
      `0x140C96A20` again for each guest ~25 s and ~45 s after it appears; both games log the owner map
      size. Leaving works because the gate opens and `0x1404E3120` marks everything ready + authority
      (a desync; do not force `0x140CB0FC0`). Guest-only alternative: `0x140C96BB0(MOM, &block, &host_id)`.
      (c) A census of all map characters by (status, update type) on change (presence probe).
    - **Seventh run:** guest still no NPC / boss / grace. Census (the SDK's "update type" byte is the
      TARGET): host ~58 at 4/4, guest ~580-650 at 0/0 (ChrIns present) and 2-11 at 4/4. Owner maps
      filled the same on both (22-23); **own blocks 0 on both**. The grace check never ran for the host
      world's graces on the guest (its graces in its own world reported "asset unresolved"). **Guest death
      stayed in the session** (protocol 7 -> reload at its respawn point -> Ingame), but afterwards the
      host showed the guest's character at status 2 / target 2 (invisible) for good.
    - **Eighth set (built, NOT live-tested):** static map: the only writer of the target is
      `0x140400CF0` (from `0x140510BF0`): 0 at `0x140401278` (a gate failed), 4 / 2 for players at
      `0x14040143D` / `0x14040144F`; the reason mask (set = passed) goes to `ChrIns+0x1B0`, copied to
      `+0x1B4`. In a session (`0x140CB0FC0`: Host, or Client in a Remote world) the near/weather bits
      (`ChrIns+0x1CC` bits 0/1) are not recomputed locally (jump at `0x140400DC9`); the game with
      authority (`0x140509950` -> own set) refreshes them and sends packet 0x03. Own set empty -> nobody
      does. `0x140C96BB0(MOM, &block, &owner)` sets the owner (owner must be a member, map < 0x80) and,
      if the owner is this game's id (`0x140256000([0x143D814A8], &out)`), adds the block to the own set
      (`MOM+0x18`, head `+0x20`, size `+0x28`). Change: the host claims every block of its owner map with
      its own id, then resends the owner table. Census adds the held characters' reason masks and every
      player entry's status/target/mask. Fallback if needed: `0x140400DC9` `75 4A` -> `90 90` (landmark
      `84 C0 75 4A 48 8B CE E8`) recomputes the bits locally in a session. The guest's character invisible
      on the host after its respawn: player branch target 2 = a gate failed, likely the death fade's
      transparency (`ChrCtrl+0xC8 -> +0x24` bit0, `+0x238 * +0x240 * +0x248 <= 0`); the mask will say.
    - **Eighth run:** the host's claim never ran (no log: it returned early, most likely the game's
      own id read 0). Masks confirm the cause: the guest's held copies read `0x6b3` = the host's `0x7b3`
      **without 0x100 (near a player)**. Owner: the host's NPC and boss also do not show until the guest
      joins (the host in lobby Host alone has the same no-local-recompute gate). Players: host 0x416,
      guest's character on the host 0x496.
    - **Ninth set (built, NOT live-tested):** the claim falls back to the Steam id (and logs why it
      cannot claim); the near/weather recompute patch `0x140400DC9` `75 4A` -> `90 90` on both games.
    - **Ninth run: first real progress on the guest.** The guest's census went to the host's (58 at 4/4,
      the same masks, near-a-player set): **the guest saw the grace NPC and could use the grace**; not the
      Tree Sentinel. But the host lost its NPC, boss and grace: the claim ran with the Steam id (the game's
      own id `0x140256000` reads 0: the rig's games run offline), every block's owner became the Steam id
      (not this game's id), own blocks stayed 0, and the host no longer counted as its own blocks' owner.
    - **Tenth set (built, NOT live-tested):** the claim is off (the owner-table resend stays); the guest
      skips the host-sync wait for isHostSyncChr characters (`0x1403F3720`: `cmp [SM+0xC],6; jne` at
      `0x1403F37AD` -> `jmp`, landmark `83 78 0C 06 75 26 E8`), for the Tree Sentinel.
    - **Tenth run:** host has its NPC, boss and grace again; the guest none (no claim: its copies did not
      load). So the guest needs the blocks' owner named by the Steam id (ninth run) and the host needs to
      recognise that id as its own.
    - **Eleventh set (built, NOT live-tested):** `0x140256000` (this game's session id, 14 callers) answers
      the Steam id in a session when it read 0 (the rig's games run offline); the claim is back on.
      **Live switches** (`unseamless-coop/live-switches.txt` next to `logs/`, `name = on|off`, read every
      ~2 s, written with the defaults when missing): near_bits, host_sync, claim_blocks, own_id_steam,
      guest_grace_usable, guest_players_solo, no_coop_phantoms, coop_count_zero, resend_owners (all on),
      so one launch can compare variants without a relaunch.
    - **Eleventh run: MILESTONE (ae07bf3).** Own id = Steam id; the host's own blocks filled by the game
      itself (23 at load, claim added 1). **The guest sees the grace NPC and the Tree Sentinel and can use
      the grace; the host keeps its NPC, boss and grace.** Neither game's rest respawns the world.
    - **Twelfth set (built, NOT live-tested):** rest respawn map (static): sit = talk command c1_42
      (`0x140EA967D`, Lua `BonfireLoopAnimBegin` imitation `0x14059AC90`; respawn arg -> `0x140610510(ctrl,
      1)` = `+0xEC`); pass time c1_135 (`0x1406103F0`, ApplyTime resets only with `+C4`); EzState message
      20 -> `OnEvent_BonfireRespawn` (`0x14059D620`, pending slot `[0x143D61EC8]`, latched to
      `[0x143D61ED0]` by `0x1401C9C90`) -> the grace's condition counts down and calls the world reset
      **`0x1405F48C0`** (no arguments) then `0x140610510(ctrl, 0)`. In a session the request never came
      (cause not found statically). Change (live switch `rest_resets`): in the wait step `0x1406102B0` with
      `+0xEC` = 1 the host calls `0x1405F48C0` itself and clears the wait; a guest clears the wait and
      bumps its rest count (member data `usc_rest`); the host resets when a guest's count grows and
      publishes its reset count (`usc_reset`); a guest calls `0x1405F48C0` when the host's count grows.
      Also a live switch (off) `force_players_active`: `ChrIns+0x53A` bit 4 on remote players at target 2.
    - **Twelfth run:** a rest (host or guest) respawned the enemies for both (guest rest -> host reset
      -> guest follows, ~4 s). Going to a new grace did not discover it for the other player.

23. **Shared progress (2026-12-01; owner's rules; built, NOT live-tested).** Static map: every flag
    change goes through `0x1405D3410(flagman [0x143D6F4D8], &id, state, &tag, log, 0)` (88 callers;
    save load / game init bypass it); tag kind 1 = C string, 2 = EMEVD, 3 = talk ESD, 6 = ObjAct;
    getter `0x1405FA700(flagman, id)`; the game's own sync `0x1405D3540` (packet 0x1A; "host-only class"
    was wrong, see the correction below) and its receivers (returns `0x1405D3876`, `0x140C9CC0A`, `0x140C9CD1D`, `0x1405CEBEF`). Graces:
    `check_condition` sets BonfireWarpParam `eventflagId` (+0x04, matched by `bonfireEntityId` +0x08)
    unless lobby 6; name `0x140D13990([0x143D84588], textId1 +0x30)`; banner `0x1407676A0(_, 11)`. Chest
    open state = its ObjAct flag (kind 6), loot = ItemLotParam `getItemFlagId` (+0x80, set at pickup,
    return `0x140564488`): two different flags. NPC gifts: talk command 104 -> `0x140564170(MapItemMan
    [0x143D6EAE0], lot, 4, 2)` (return `0x140EAA689`); EMEVD awards return `0x14056DFED`. Map-block (10
    digit) flags on a Remote guest go to a per-world set (`flagman+0x78` world type).
    - Owner's rules: SYNC both ways graces (notice), chests' open state (loot stays), doors, levers,
      lifts, imp seals, summoning pools, NPC deaths and hostility, story and quest steps, NPC gifts (a
      copy); PER PLAYER loot, map fragments, merchant stock, seeds/tears, respec; boss rewards: each
      gets a remembrance copy and the runes; a player dead in the fight spectates until the boss dies
      or the other touches a grace, then gets the boss runes in their death runes; endings follow the
      host; a late guest catches up.
    - Built (`flag_sync.rs`, live switch `flag_sync`): a hook on the setter classifies each flag set
      in a session (graces / bosses / loot from the params; ObjAct by tag; deaths by the caller
      `0x1403FD09A`; the game's own synced flags skipped) and sends graces, ObjAct states, boss kills
      and deaths as `ModMessage::Progress` (new side-channel message, re-asserted on 4 maintain ticks,
      deduped by seq); NPC gifts by the award hook. The receiver sets the flag with the game's setter
      (grace: notice "<who> discovered <grace>" + the banner; gift: the same item lot). A guest keeps the
      10-digit flags from the host's world in `unseamless-coop/pending-world-flags.txt` and writes them
      ~5 s after it is back home. EMEVD and talk-script flags (story / quest steps) are logged
      (`flag: ...`) for the next step, not yet synced.
    - **Corrected 2026-12-04 (item 92).** Packet 0x1A is not host-only: an event script's networked set calls
      the setter and then the sender `0x140CA03D0` every time, also when the flag did not change, and the
      sender's class test lets class 0 go out from any game (static; live: a guest sent it and the host logged
      the flag as `[NetSynced]`). There is no pending file any more: a guest's flags are written into its own
      save at once (item 84) and an older build's file is only set aside. Event-script flags are shared (story
      / quest flags under 8 digits, map-block flags once they stayed on for 20 s); talk-script flags since
      run 33.

24. **Co-op messages and the partner meter (2026-12-01; built, NOT live-tested).** Static map: every
    multiplayer message goes into CSFeMan's (`[0x143D72910]`) summon-message queue (`+0x62B0`,
    `CS::SummonMsgData`) through `0x14076F640(feman, prio, force, MenuString*, flag)` or
    `0x14076F5C0(feman, MenuString*, flag)`; text from the NetworkMessage FMG (category 31; DLC 364/464),
    mostly NetworkMsgParam rows gated by `0x1405F9180(row, role)` (1 = skip). Rows (by their tags, not
    read): 201 guest arrival / objective (host name + target), 200/202/203 the host's "<joiner> has
    arrived" family, 104 likely "being summoned", 230-234 deaths, 240-303 leaves. Our own text:
    `0x140676BA0(MenuString* out, const u16* text)` + `0x1408122D0(prio, force, &ms, 0)` (the queue keeps
    the text pointer). Built (`coop_messages.rs`, live switch `hide_coop_messages`): both queue entries
    log every message (text + caller) and drop it in any session lobby state; the host queues "<steam
    name> has joined your Unseamless session" for each new guest. `partner_motion.rs`: every 5 s while
    the partner moves, frames/s, position updates/s, holds, step mean/spread/max (log only; judge with
    a second PC).
    - **Thirteenth run (2026-12-01, this batch):** the guest's "Being summoned to another world as a
      cooperator..." and both "summoned as a cooperator" messages were hidden; the host showed "<guest>
      has joined your Unseamless session". **Grace sharing worked:** the guest discovered Gatefront
      (flag 76111, tag "CS::CSLuaEventConditionBonfire::ConditionCheck", world 1) and the host showed
      "<guest> discovered Gatefront" on screen. **Open (owner):** after the host fast-travelled to that
      grace it no longer saw the guest (the host's warp moved it away; the guest stayed: no travel
      together yet, and the guest's character on the host was not re-shown). Motion meter: windows
      with exactly 32.00 / 32.98 m single steps are most likely a block-origin shift in the Havok
      position (ignore steps over ~10 m); otherwise ~27-57 frames/s with 3-57 position updates/s and
      holds of up to ~3 s on the slower (sandboxed) game. Stopped here at the owner's request.
    - Owner: the 32 m jumps are the map moving its coordinate origin back to zero to keep the numbers
      small; the meter now skips steps over 10 m and counts them as origin shifts.

25. **Travelling separately (2026-12-01; built, NOT live-tested).** Owner: "Each player should be able to
    travel to graces on their own while still staying in the hosts world." The host's warps never left
    the session (its own world). The guest's warp core `0x1405F8E70` (load request `0x14067C1A0(1)`, then
    `0x1409F9F10` leave unless protocol 7 or own world `0x14067B290`) now first makes the game's own
    stay-in-the-host's-world calls (`0x140CB2A60(G, 0)`, `0x140CA0FD0(_, 1)`) for a guest in protocol 6
    (live switch `guest_travel`); every warp logs its caller. Not done: travel together (the trigger is
    the owner's choice), and whether the host sees the guest again once they meet after travelling apart.
    - **Travel together (built, lints clean, NOT built into a tested run):** `travel.rs` (live switch
      `follow_travel`). After a living player's trip, once it has been back in the world ~2 s, its game
      reports the place (`current_block_id` + `block_position` + yaw) as `Progress` kind 6; the partner
      sees "<name> travelled — press E / Y to follow" for 4 s; E (this game in front) or an XInput pad's Y
      warps it there: a guest `0x140CB2A60(G, 0)` + `0x140CA0FD0(_, 1)` first, then `0x14067BED0(&slot,
      &block)`, `0x14067BE20(&pos, &rot)` (16-byte aligned vectors) and the warp core. Cargo feature
      `Win32_UI_Input_XboxController` added (no new crate). Owner wants the game's own Use binding
      instead of E / Y: a static pass on the game's Use action was started and stopped at the owner's
      request (not mapped yet).
    - **The game's own Use button (2026-12-01; built, NOT live-tested).** No static pass was needed:
      the pinned SDK's `FD4PadManager` (found by its DLRF singleton name) gives the in-game pad
      (`CSInGamePad_UserInput1`), and `poll_digital_input(UserInputKey::EventAction)` reads the
      Event Action input through the player's own key assignment, keyboard and controller alike; the
      game ignores input while its window is in the background, so the two games on the rig don't
      answer each other's prompt. E / an XInput pad's Y stay only as a fallback when the pad manager
      can't be read (logged once). A Use button already held when the prompt appears must be let go
      first. The prompt text still says "E / Y" (the defaults). Release build clean; core tests 463.
      Not launched. Pressing Use near a grace or an NPC while the prompt is up also does the game's
      own action there.

26. **Run 33 (2026-12-02, DLL 5034ff51; live, two games on the rig).** Passed: the host's "<name> has
    joined your Unseamless session"; every vanilla summon message hidden on both games; both games'
    shared-progress tables loaded. Owner: "After the host teleported, the host couldnt see the guest
    anymore. the guest still could see the host. The guest also didn't recieve any prompt after the
    host teleported to a site of grace to follow."
    - **No trip report, no guest travel:** solo_rules' warp-core gate never installed ("reads [ff, 25,
      ...] ... not hooked"): session_probe's log-only `return-home` trace had hooked `0x1405F8E70`
      first (it installs earlier). So no run since that trace was added had the guest-travel gate or
      the trip report. Fix: the trace is installed only without solo_rules (solo_rules logs the
      callers itself).
    - **The guest gone from the host after the host's trip — why:** the host's reload despawned the
      guest's PlayerIns, but the host still held all of the guest's data (member entry: game data index
      0, data state 0xF, join_wait 0, unchanged through the reload). The game builds a remote player's
      character in one place, `TestNetStep` `0x140CB1AC0` (protocol 6/7): the first member entry with
      join_wait (+0xEA) set, a game data index (+0xD0) not -1 and that data ready (`0x140256980`) is
      taken, its join_wait cleared (host's entry: also `G+0x160`), and its caller creates the PlayerIns
      (`0x140B091A0`). join_wait is set once, on join; vanilla never reloads a world with another
      player in it, so nothing sets it again. (Sending is not the problem: `0x140CB2420(G)` ->
      `0x140CA1DD0` -> `0x140CA1B40` sends this game's character once per member, +0xEF.)
    - **Fix:** `rebuild_players.rs` (live switch `rebuild_players`): with this game's player active in
      protocol 6, a member (not local, game data index set, not already join_wait) with no character in
      the player set for ~2 s gets join_wait set again, so the game's own TestNetStep builds it from the
      data it holds. A member is present when a remote PlayerIns has its character id (PlayerGameData
      `character_event_id` = member +0xD4) or Steam id (`session_manager_player_entry` = member +0x10).
      At most once per member per 10 s. Nothing is sent over the network. (A first version re-sent the
      guest's character over the network; replaced at the owner's request: "can we look into why the
      player isnt showing up?") Probably also the old "guest invisible on the host after the guest's
      respawn". Build a446cbf7; NOT live-tested.
    - **Guest black screen at Melina (not explained yet).** The host rested at 13:10 (world reset sent
      to the guest; host talk flags 4698/9000/9020 at 13:08-13:09, the whistle 4651-4653 / loot 9800 at
      13:18). The guest followed the reset at 13:10.6, stayed in place on a black screen and its game
      left the session itself at 13:25.3 (~15 s later; no leave key). Leading idea: the guest's own
      world (told "solo" by solo_rules) starts its own first-Melina event on the rest, which can't run
      in the host's world. Next: story/quest flag sync (Melina met, the whistle copy), and keep the
      guest's own story events from starting in the host's world.
    - **Choppiness (meter, the guest watching the host):** 23-35 frames/s, but the host's position
      changed only 2-14 times a second (holds up to 60-166 frames, the long ones during the host's
      reload). Two games on one PC; still to be judged on a second PC before smoothing.
    - **Owner's new rules (2026-12-02):** dialogue syncs — any NPC dialogue that plays is played for
      the guest too so they hear it; if the host skips dialogue it skips for the guest. Cutscenes: if
      the host skips one it skips for the guest; only the host can skip cutscenes.
    - Owner: "There are cutscenes in the game that move the player, so make sure that the host rebuilds
      the guest after these moments too." rebuild_players does not depend on the cause: whenever this
      game's player is in the world (protocol 6) and a member's character is missing ~2 s, it is rebuilt
      (grace trips, death respawns, a cutscene's warp, the guest's own reloads).

27. **Every flag family (2026-12-02; owner: "Check all of the flags and if they are syncable or sharable
    lets make them sharable"; built, lint clean, NOT live-tested).** Survey of every flag the run 32-33
    logs saw turn on in a session (grouped by number band and setter; only two runs near the start of
    the game, so a sample): see the table below. Rules now in `flag_sync.rs`:

    | Family | How it is found | Shared? |
    | --- | --- | --- |
    | Graces | BonfireWarpParam `eventflagId` | both ways, with the notice |
    | Chests, doors, levers | ObjAct tag (kind 6) | both ways; the loot stays per player |
    | Bosses | GameAreaParam `defeatBossFlagId` | both ways |
    | NPC deaths | ChrIns death caller | both ways |
    | NPC gifts | talk give-item -> `0x140564170` | the other gets the same lot |
    | Story / quest steps | talk-script flags (kind 3, any length); event-script flags under 10 digits | **new:** both ways, turned on AND off (an NPC's quest state moving on clears the old state) |
    | Map block world state | event-script flags of 10 digits | **new:** both ways once on for 20 s; a guest also keeps it for its own world |
    | Loot pickups (incl. map fragments, Golden Seeds, Sacred Tears, Bell Bearings found) | ItemLotParam `getItemFlagId`, the pickup caller | never (per player) |
    | Merchant stock, Bell Bearings given to the Twin Maiden Husks | ShopLineupParam (+ _Recipe) `eventFlag_forStock` / `_forRelease` | never (per player), even when a talk script sets them |
    | Map points (62xxx), time of day (2200), map-move / system (2000, 2030), DLC ownership (6951) | set by game code (C-string tag) | never |
    | Flags the game syncs itself | net receive callers | left to the game |

    Guards: **temporary state** is never shared — 58 flags the logs saw turn on twice in one session
    (`TRANSIENT_SEED`; mostly map-block flags ending in 37xx, 2290-2340, 5000-5005, plus 3626, 4160, 4320),
    and any flag that turns on a second time in a run from then on (appended to
    `unseamless-coop/transient-flags.txt`, read at the next start). **Load bursts:** event-script flags set
    in the first 10 s after this game's player came (back) into the world are not shared (area setup
    from the game's own save; a save that is behind would push old quest states onto the other player).
    Live switches `story_flags`, `world_flags` (and `flag_sync` for all of it). Open: a late-joining
    guest catching up on the host's flags; sharing at the moment of joining.
    - **Melina's whistle (static analysis):** not an item lot. The direct give `0x1405EBC80(category, id,
      quantity)` has five callers: talk command 52 (return rva `0xEA9CF5`; the ESD item type converted
      by `0x140EA31A0`), EMEVD 2003:43 (`0x56E09B`) and 2003:24 (`0x56DF6B`), and two unknown
      (`0xC98E88`, `0xC98FA7`). Flags 961-968 were events 961-968 ending (EMEVD marks its own id as a
      flag), 9800 the random-flag command `0x1405F6E20`. Now: the direct give is hooked; a talk-command
      give is copied to the other players (`Progress` kind 13, the same category/id/quantity through the
      same function; live switch `npc_item_gifts`); event-script gives are logged only (each game runs
      those scripts itself).

28. **NPC dialogue for both players (2026-12-02; built, lint clean, NOT live-tested).** Owner: dialogue
    that plays is heard by the guest, the host's skips skip for the guest; "If the guest talks to any NPC,
    the host should also be able to hear"; "Only one person should be able to talk / interact with the
    NPC at any given time", except "if one person starts killing the NPC while he other is talking to
    it, interrupting the dialogue and causing him to go hostile". Static analysis (read-only): a
    conversation runs only in the talker's game; each NPC's `TalkScript` (talk ESD id +0x20, map block
    +0x58) owns a `CSNpcTalkIns` at +0x28 (+0x04 base talk id, +0x08 line, +0x2D active, +0x2F
    unskippable, +0x50 fixed time, +0x54 elapsed, +0x58 duration); `TalkScript::Update` `0x140EA2B10`
    runs per frame near the player; `0x140E9CE20(ti, id, a2, flag, unskippable, style)` starts a talk
    (voice from the NPC, subtitle) without the "heard" flags; `0x140E9D380(ti)` ends it; the line driver
    moves on when elapsed reaches the duration or the player skips (WorldTalkMan `[0x144592C28]`+0x92C0).
    Env 56 starts a conversation (talk area + press). `talk_sync.rs` (live switch `talk_sync`), a
    register-preserving hook before `TalkScript::Update`: the talker reports each (base, line) change
    and the end (`Progress` 11/12, keyed by talk ESD id + block); the listener starts the same talk on
    its own instance, unskippable, and moves it on until it is at the talker's line (so the talker's skips
    skip there too), and ends it; a listener in its own conversation with that NPC is left alone; lines
    both games already play (ambient) are not followed. One talker: solo_rules' talk-question hook answers
    env 56 with 0 (without running it: no prompt, no press) while the other player talks to that NPC;
    attacks are not talk questions, so hitting the NPC still breaks the conversation through the game.

29. **Cutscenes (2026-12-02; static analysis + logging; NOT live-tested).** Vanilla already plays the
    host's cutscenes on the guests and lets only the host skip: EMEVD bank 2002 (`0x140573960`) on the
    host (lobby 3) plays and sends packet 0x68 (`0x140CA39A0`); on a guest (lobby 6) the event waits for
    0x68 (no timeout; one stored slot `[0x143D6EC60]+0xE0`), and a 0x68 for no waiting event plays the id
    directly (`0x1405F4CD0`); with more than one member a request is unskippable locally and host-synced;
    the skip key (`0x140A9E5D0`) only counts on the host (packet 0x39), the end is sent (0x66). Run 33's
    guest leave came from the network library's per-connection deadline (`0x1423FF640`, connection
    +0x558), not the cutscene code. `cutscene_watch.rs` (live switch `cutscene_watch`): logs plays, the
    host's 0x68 sends, skip requests and the cutscene manager's state (`[[0x143D75AE8]+8]+0x14C`, bit 0
    playing); a CSFade plate black for 8 s while no cutscene plays and this game's player is in the world
    (in a session) is faded back in (once per 30 s). Next run: see where the guest's Melina scene stops.

30. **Connection and choppiness evidence (2026-12-02; log only; NOT live-tested).** Owner: "I also wanna
    go more in depth on the connection logs", "Is the data being sent every frame? Because it really does
    feel visually like its updated in 30fps". Static analysis of 2.7.2.0 (read-only): the network
    session's per-frame update `0x1423FF640(session, now)` walks its connections (`[+0x4F0..+0x4F8)`):
    one with +0x150 set refreshes the session's last-alive time (+0x550); one whose state +0x68 is 0
    while the session state +0x3CC is 2 (and +0x60 bit 1 clear) leaves through `0x1423FF380(session,
    0x8104000600000000)` — run 33's guest leave code. A connection's events come from a queue
    (`0x142404790`); deadlines from a timer scheduler (`0x142403CB0`). The socket worker `0x142644B70`
    reads each game packet (`ReadP2PPacket`, channel 30), finds the connection by sender (+0x138) and
    hands it to `0x142647D60` -> `0x142646810(conn + 0x20, data, len)`; it also runs a 1 s per-connection
    step (`0x142647DB0`). Vanilla does not send positions every frame: run 33's guest saw the host's
    character move on ~14 of its 26 frames a second while running, with 2 s holds; whether the packets
    themselves are uneven is what the new logs answer. `net_watch.rs` (live switch `net_watch`):
    - per player every 2 s (in a session): game packets and bytes in/out per second, the longest gap
      each way, seconds since the last packet, Steam's P2P state of the game's link
      (`GetP2PSessionState`: active, connecting, error, relayed, queued; never the address);
    - a gap over 1 s logged when the next packet comes; frames over 250 ms with the session and
      cutscene state; at every session leave request, each link's last packet times and Steam state;
    - once: NetworkParam's timeouts (host_time_out_time, guest/host_player_no_time_out_time,
      terminate_timeout_time; one may be run 33's ~15 s);
    - the side channel's Steam link every 2 s (coop.rs; `GetSessionConnectionInfo`: state, ping,
      quality both ends, rates, pending bytes, queue time).
    Receive hook at `0x142646810` (14 clean bytes); sends counted in session_probe's existing hook on
    `0x142644AD0`. Build 55029825.

31. **Runes and boss fights (2026-12-02; built, lint clean, NOT live-tested).** Owner's corrections:
    "Using rune items are player separate"; no late-join catch-up ("If the guest is in the world while
    the host does it, then the guest will get the flags"). Static analysis (read-only):
    - Runes: PlayerGameData +0x6C count, +0x70 memory (u64), +0x94 an unpaid boss reward (f32). Base add
      `0x14025E0E0(pgd, delta)`; player add `0x140652B40(PlayerIns, amount, apply_rate)` (local player
      only; kills return at `0x652D16` / `0x652D2B` from `0x140652BB0`, called by every death's
      `ChrIns::DropRunes` `0x1403FE030` with no check of the killer; bosses: the defeat event stores the
      reward in +0x94, `0x1405EBB90` pays it through the add; rune items return at `0x65CE9E`). The
      lost-runes pickup (`0x1405B1060`) and selling bypass the add. **Vanilla credits every game's own
      player for every death it simulates**, so kill and boss runes are not forwarded (that would double
      them); a live run confirms it with the new rune logs.
    - Boss fights: the cross-game "fight on" signal is CSFeMan `[0x143D72910]` +0x5BF0 boss bars (a
      guest's GameDataMan never marks a fight). Death: the host's chain reaches `0x1405A8590`, a guest's
      `0x1405A9330`; no built-in spectating; `WorldChrManDbg.cam_override_chr_ins` (SDK) moves the
      camera; ChrCam `[[0x143D6D018]+0x1ECF0]` +0x7C type 7 = death camera. Rewards: EMEVD AwardItemLot
      (`0x140564170`, return `0x56DFED`) has no host/guest check; which game awards is in the event data.
    - `boss_rules.rs` (live switches `boss_rules`, `boss_spectate`): a death within 15 s of a boss bar
      with the partner alive holds the death step; while held the camera follows the partner; released
      (the step called with the current death event `[[0x143D6EED8]+0x18]+0x58` / proxy `+0x8`) on a
      boss defeat (own flag or the partner's), the partner's rest, the partner down/gone 3 s, the
      session's end, or 15 min; kill and boss runes gained while held go into the lost runes
      (BloodstainData `rune_count`); every rune gain is logged with its cause.
    - Remembrance (flag_sync, `boss_rules`; owner: "Instead of detecting the boss defeat, shouldn't we
      detect the flag that gives the remembrance?"): the flag tables list every reward lot holding a
      remembrance (ItemLotParam_map/_enemy rows with a goods item whose EquipParamGoods `goodsType` is 3,
      per the community param docs; the start-up log prints how many and a few, to confirm) by its
      `getItemFlagId`. When that flag turns on here (the lot was given), `Progress` 15 tells the other
      games; each gives its own player the same lot unless its copy of that flag is already set (a guest
      in the host's world with a 10-digit flag uses `unseamless-coop/remembrances.txt` instead, since
      those flags live in the host's world there). (A first version used a 20 s window after a boss
      defeat; replaced.) Boss defeats still count for the spectator release. Build cbaa6c57.
    - `runes.rs` logs every change of the rune count / memory in a session.

32. **Update omission (2026-12-02; built, NOT live-tested).** The SDK documents per-character update
    omission: ChrIns `omission_mode` (0 every frame; 1/5/20/30 = reduced update levels; -2 none) and
    `ChrInsFlags1c4` (+0x1C4) bit 1 `force_update` ("reset every frame"); WorldChrManDbg holds the
    budgets (LVL5 / LVL30 distance levels). A partner updated at a reduced level would look like 30 fps
    or worse whatever the network does. partner_motion now logs the partner's mode per window, and
    (live switch `partner_full_update`, on) sets `force_update` on every other player's character each
    frame. Build ec31e773.
    - **The send rate and the apply (static analysis; owner: "can we look into the game code ... If it's
      truly a low rate like 14 per second can we manually adjust that ourselves with the mod?"):** the
      local player's PadManipulator (vtable `0x142A30798`, `0x1403D99F0`) sends its sync message when
      `0x140CB1360(CSSessionManager)` says the session's 67 ms timer is due (+0x1CC >= 0.067 at
      `0x142B9F820`; `0x140CB7EB0` resets it to 0 and drops the remainder, so ceil(0.067 / dt) frames:
      12/s at 60 fps, 13/s at 26 fps) or when PlayerIns+0x705 is set (read and cleared at `0x1403D9A84`);
      no movement threshold, no param. The receiver's NetworkManipulator (vtable `0x142A301C8`, update
      `0x1403D5AA0`) keeps the newest message, sets a target and a velocity error / (1.05 x the time since
      the last message), and chases it over about one interval (`0x1403D6720`); it snaps when the gap is
      over 2 s or the implied speed over 20 m/s (run 33's 2 s holds). The chase runs inside the
      character's update, so update omission decides how often it moves: `CalcOmissionLevel`
      `0x140510120` gives a remote player 0 while the near budget lasts, then 2 (every other frame), 5 or
      30 (the SDK enum lacks 2 and -1); `omission_mode_override` +0xB8 = 0 is honoured by every path (the
      game resets it to -2, so it is written each frame); `force_update` is cleared mid-frame.
    - **Now:** `partner_full_update` also writes `omission_mode_override` = 0 on every other player each
      frame; new live switch `fast_sync` (on) sets this game's PlayerIns+0x705 every 2nd frame in a
      session (~30 sync messages/s at 60 fps, 2.5x the traffic; message size and reliability not
      charted). The run's net_watch packet rates show the cost. Build a54f8da2.

33. **Run 34 (2026-12-02, DLL a54f8da2; live).** Passed: every hook installed on both games (the warp
    core too, fixed); 25 remembrance lots found (goodsType 3 confirmed; flags 6 digits: 510010...);
    story/quest flags applied and cleared both ways, map-block flags after 20 s; network healthy (~25
    game packets/s each way, gaps <= ~100 ms, direct, nothing queued; side channel ping 0, quality
    1.0); NetworkParam timeouts host 30 s, guest player 55 s, host player 45 s, terminate 30 (not run
    33's ~15 s drop); the partner at update mode 0 every window (omission no longer skips it). The host
    (60 fps) saw the running guest move on 42-52 of 60 frames; the guest's game ran ~30 fps and sent ~15
    syncs/s (timer every 3rd frame + fast_sync every 2nd), the ceiling being the sender's frame rate.
    Owner: the follow prompt came only after the host arrived; E did nothing; the guest vanished from
    the host after the host's trip and came back after a rest with a nameplate but no model; movement
    "smoother, but still looked 30fps" (host 60 fps, guest ~30 fps).
    - **E did nothing:** the press registered (29:36) but `follow` refused: its entry-byte check failed on
      the warp core, which now carries solo_rules' own hook. Fix: a hook's jump (`FF 25` / `E9`) counts.
    - **Prompt timing:** a trip is now announced when it starts (`Progress` 16, from the warp-core hook);
      accepting it follows as soon as the arrival is reported; the arrival prompt still shows if the
      first was missed. Prompt text in the game's style: `<?kgStartAction?>  Follow <name>` (the game's
      own key-guide tag for Use; live switch `prompt_icons`, off = plain text).
    - **The invisible rebuilt guest (static analysis):** the remote-player creator clears a co-op
      phantom's draw flag (ChrIns+0x1C5 bit 3; `0x140B09268`..) and the arriving player's own game turns
      it on when its world finishes loading (InGameStart -> event 4069 OnEnableDraw, handler `0x14059D220`;
      4064 clears the spawn invincibility, bit 4). A rebuild repeats only the creation. Fix
      (rebuild_players): for 3 s after a rebuilt member's character appears, this game sets its draw flag
      and clears its invincibility, unless that player is in the session's in-area warp fade list.
    - `fast_sync` now every frame (every 2nd frame added nothing at ~30 fps).
    - The black-screen rescue fired during the guest's join load (26:40): it now acts only in normal play
      (protocol 6, this game's player in the world, no cutscene) and restarts its clock otherwise; 10 s.
    - 8-digit flags (3201xxxx...: dungeon map-block flags) were shared as story; story is now 7 digits or
      fewer, 8+ digits follow the map-block rule (on only, after 20 s; kept for a guest's own world).
    - **A guest's last grace (owner: "The guests last grace they sat at should also match if they sat at
      a grace in the hosts world"; static analysis):** the saved respawn point is GameMan +0xB60 (a
      grace's bonfireEntityId + 1000; +0xB5F a flag; +0xB6C the same id, unsaved), set on a rest by talk
      command 101 (`0x1405F57E0` -> `0x14067BF60` = `+0xB60 = id; +0xB5F = flag`, `0x14067BA30` =
      `+0xB6C = id`; fast travel uses flag 1). No guest/world check on that path (the grace's talk script
      may skip it for a client). Leaving the session and a save reload use home slot 0 (+0xB00 block,
      +0xB04 position, +0xB28 flag; the save header keeps slot 0's block while Remote), so those still
      return a guest to its pre-join spot (not changed yet: risky save fields; to decide after a live
      look). `grace_watch.rs`: logs those fields on change in a session (both games); after a guest's
      rest in the host's world (solo_rules' rest hook) it finds the grace (BonfireWarpParam rows of the
      player's map block, nearest within 25 m) and, if +0xB60 is not it 2 s later, writes it as fast
      travel does (live switch `guest_last_grace`). Build 02bf6062.
    - **Where a guest comes back (owner: "The guest should spawn where they ended in the host world"):**
      the game records home slot 0 at the world switch (`0x140AFEED0`: the player's block / position /
      rotation from its replay recorder PlayerIns+0x5C8 through `0x140656630` / `0x1406566A0` /
      `0x1406565B0`; setters `0x14067C0A0` block +0xB00, `0x14067C100` position +0xB04, `0x14067C030`
      rotation +0xB10, `0x14067C070` +0xB20 = `[GameMan+0xBF0]`, `0x14067C0D0` +0xB24 = 0; slot index in
      cl). grace_watch now does the same for slot 0 once a second while this game is a guest in the host's
      world (lobby Client, protocol 6, its player alive with a replay recorder, not held as a spectator),
      so leaving the session and a save reload put it where it ended (live switch `guest_end_place`).
      Build abec990a.

34. **Correct moments instead of timers (2026-12-02; owner: "We should be finding the correct moments to
    update / fix any values we set rather than spamming them"; the newer fork code only, as chosen; built,
    NOT live-tested).** A shared `world_load.rs` marks the moment this game finished loading (its player
    became active again: `seq`). Changes:
    - Home slot 0 (where a guest comes back): recorded just before its save (the save entry `0x14067CC40`,
      log-free jmp-back hook) and just before its trip home (the warp-core hook: a guest's warp that is
      not "staying" = client in protocol 7, or 6 with guest travel). No timer.
    - partner_full_update: the update-rate override (+0xB8 = 0) and force_update (+0x1C4 bit 1) are
      written on entry to `CalcOmissionLevel` (`0x140510120`), the moment the game reads them.
    - fast_sync: PlayerIns+0x705 set on entry to the player's sync send (`0x1403D99F0`), which reads it.
    - rebuild_players: a missing member is rebuilt the moment this game finishes a load (its reload is what
      removed it); a character that went away without a load here gets 5 s for the game's own re-entry;
      a failed rebuild is retried after 10 s; the rebuilt character is shown once, on the first frame it
      exists.
    - boss spectating: the camera override is written only when its target changes.
    - A guest's last grace: written at the rest itself (the rest-wait step), not 2 s later; a log-only hook
      on the rest's own setter (`0x1405F57E0`) shows whether the game sets it for a guest.
    - Flags kept for a guest's own world: written the moment its own world finished loading (was ~5 s).
    - The rest respawn wait: shortened in the rest-wait step that reads it (was re-written every 30 frames).
    - The guest's multiplay role: set again the moment its reload (which resets it) is done.
    - The host's block-owner table: the guest asks for it (`Progress` 17) the moment it finished loading
      into the host's world (it can read packet 0x36 only then); the host sends it then, and to every guest
      when it claims new blocks; claims run only when the owner map changed (was: every 30 frames, and the
      table repeated ~25 s / ~45 s after a guest appeared).
    - Left as they are (they already write only on a change): the talk scripts' client check (session
      start/end), the whistle's param flags (session start/end), the rest counters; the black-screen rescue
      is a timed safety net by design. Build dbe8ed3d.
    - The join driver no longer waits a fixed 90-frame settle before joining (~3 s at 30 fps); it joins
      once linked and the host game's session lobby id is known (the create driver keeps its settle).

35. **Upstream features: when they should write (2026-12-02; static analysis, NOT changed — owner asked
    to investigate).**
    | Feature | Now | What resets it | Correct moment |
    | --- | --- | --- | --- |
    | session_limit | CSSessionManager+0x25C compared each frame | only its constructor `0x140CAE8B0` (once at boot); read by the session builder `0x140CB4F00` | once when the singleton is live, and on a config change |
    | seamless (tether) | warp data +0x104 each frame | only its constructor `0x140CB9500` (zeroes +0x104/+0x105); the tether step `0x140CBB110` only reads it (the "re-initialised per session" comment is wrong) | once, and on a config change |
    | world_time | request_time each frame | WorldAreaTimeImp::Update `0x140644EC0` applies a target, resets it to -1, and **on a host sends packet 0x53 to every guest each time** (a per-frame network flood while locked) | hook Update (entry `48 89 5C 24 10 48 89 6C 24 20 56 57 41 56 48 83 EC 50`, clean): replace a pending target / set it once when the clock differs |
    | crit_coop | clears CSChrActionFlagModule+0x40 bit 3 each frame | `0x140406140` zeroes the word every frame; TAE event 0 sets it again | every frame is right (or the damage-side reader, unconfirmed `0x140398EBD`) |
    | scaling | rows on config change, party-size change, every 10 s | regulation re-apply (CSRegulationStep STEP_Applay `0x140E0DD90`, entry `40 53 48 83 EC 20 80 B9 D9 00 00 00 00 48 8B D9`, clean; `0x140E0B850` not clean) | when params load, on config change, after a re-apply; no party trigger, no timer |
    | death_debuffs | rows as scaling; applied effects checked every 30 frames | each load rebuilds the player (effects dropped) | on each `world_load` bump, at death and at a grace |
    | spectate (upstream, off) | ChrCam +0x7C / +0x1128 each frame | ChrCam update `0x1403B11D0` rewrites them each frame while the followed character is dead | WorldChrManDbg.cam_override_chr_ins on change (as boss_rules), or hook `0x1403B11D0` (entry `4C 8B DC 55 56 57 41 54 41 55 41 56 49 8D 6B A1`, clean) and swap the followed character |
    | boot_volume | GameSettings+0x20 each frame for 60 s | the settings copy `0x14025C780` at the options load | hook it (entry `40 53 48 83 EC 20 0F B6 02 48 8B DA 88 01`, clean), write once after it, disarm |
    | native_nameplates (off) | immediate-mode debug draws each frame | — | every frame is right (drawing) |

    **Applied (2026-12-02, owner: "Yes, apply them"; built b029f38c, NOT live-tested):** world_time hooks
    `0x140644EC0` (a pending target other than the lock becomes the lock; the lock is requested once when
    the clock is off it; the per-frame write only as a fallback); session_limit and seamless act once and
    again only when the setting or the manager / warp data changes; death_debuffs' self-heal runs once per
    finished load (`world_load`), not every 30 frames; scaling re-stamps on a config change and after a
    regulation re-apply (hook on STEP_Applay `0x140E0DD90`), no timer or party trigger; boot_volume writes
    once right after the saved-options settings copy (`0x14025C780`, retn hook), then disarms (the 60 s
    window only as a fallback); upstream spectate follows the partner through
    `WorldChrManDbg.cam_override_chr_ins`, written only when the chosen partner changes (leaving the death
    camera once at the start). crit_coop and native_nameplates unchanged (every frame is right).

36. **The guest's loading screen after the summon (2026-12-02; owner: "the loading screen for the guest
    after they get summoned takes very long"; static analysis + run 34's timeline).** Run 34: summon
    connected 26:40.2, Ingame 26:51.1, fade-in done ~26:52. No network wait and no fixed minimum gates it:
    WaitReload is the host's map load (MoveMapStep BeginInit..CreateDrawPlan, 26:40.95-26:47.14, disk/CPU
    bound, 300-760 ms frames on the rig); WaitReload2 (26:47.14-26:51.12) is local stabilisation —
    InitAnim, FixedGridInitPos, EscapeDeathLoop, three HitStabilizeWait, TexStabilizeWait `0x140AFAE50`,
    which sets Ingame (`0x140CB2950`) only when collision around the player (`0x14061CAE0`), every
    map-resource entry (`0x14066E620`) and several managers (`0x140622270`, incl. `0x140647CF0`) are ready.
    The host's data had arrived 2.5 s earlier (the host answers the joiner's 0x0A at once with
    `0x140CA1B40`; TestNetStep builds the host on the first protocol-6 frame). The session timers
    (67 ms / 1 / 3 / 5 s) pace the characters' net sync, not the load. Caps only: MoveMapStep+0x2A4 = 30.0
    (constructor `0x140AF4306`), after which TexStabilizeWait skips `0x140647CF0` in a Remote world; two
    30 s handshake timeouts (`0x143B41C38` / `C40`; skipped on a join; a protocol-7 guest reload could wait
    on 0x55 if the host never answers). A guest cannot join without first being in its own world.
    `join_speed.rs`: logs each step advance (`0x140AFB570`, `[rcx+0x48]`) with its time; live switch
    `quick_tex_wait` (OFF: the 30 s cap -> 1 s, patch at the constructor's immediate; textures may pop in;
    to try after the step log shows the split); live switch `quick_world_sync` (on: the 3 s / 5 s timers
    made due the moment a guest reaches Ingame). With the join driver's settle removed (item 34) the join
    fires as soon as the guest is in its world and linked. Build d9a06460.

37. **Run 35 (2026-12-02, DLL d9a06460; live).** Owner: "The guest sees two hosts right now." The guest's
    game built the host for the join (create-remote-player 24:28.330, TestNetStep cleared join_wait);
    rebuild_players ran on the join's load-done moment (24:28.345), before the new character was in the
    player set (24:28.357, first frame at status 0, which its check ignored), and set join_wait again: a
    second host. Fix (rebuild_players): a finished load counts only when this game was already in the world
    in this session (the join is the game's own build); characters at any status count as present; while
    an unidentifiable character (being built) is in the set, nothing is rebuilt and the load stays pending.
    Build 23f21163 (not in the running games).
    - **Run 35's load steps (join_speed log)** and the step table (`0x143D778F0`; the logged index is the
      finished step minus one): the join spent ~3.0 s in **CurrentLodBlockWait** (`0x140AF70D0`: advances
      when `0x140625F50(loader, dt)` says up to 3 LOD block lists are loaded; 0.6 s in the guest's own load)
      and ~3.0 s in **HitStabilizeWait** (collision, 2.7 s in its own load too: ordinary, never skipped —
      item 15). No 3.0 constant, timer or packet wait was found behind either (static); the LOD streaming
      being slow in a Remote world is untraced. The join itself fired the frame the guest's own load
      finished (the settle removal worked). Now: the step log names the finished step; live switch
      `quick_lod_wait` (OFF; `74 17` -> `90 90` at `0x140AF7130`, landmark `E8 20 EE B2 FF 84 C0 74 17`,
      unique) skips the block wait on every load of that game while on (try it on the guest only).
    - **Other players' characters left invisible (owner: "Could you check if there are any other moments
      in the game this could happen"; static analysis):** the creator's hide rule (types 1/17/19 and the
      +0xA group) is undone only by the arriving player's own 4069 OnEnableDraw (once per load) or by
      packet 0x60 / its fade-list timer (in-area warps). Missed by: any re-creation (rebuild, world reset,
      the other player's reload), a late creation after the 4069, and a character created mid in-area warp
      (hidden by the creator, never in the fade list). Not player-owned: EMEVD/Lua set-draw (each game
      only for its own entities), CSDisplayGhost. Fades: a tint fade-out on a staying member would stay
      (inferred, not seen). Not mapped: a late game's view of the other's spirit ash (likely absent, not
      hidden) and of active invisibility SpEffects (not in the data packets). `show_players.rs` (live
      switch `show_players`): each game reports the moment it finished a load in a session (`Progress`
      18); a character of a player whose game said so, hidden here and not in the in-area warp fade list,
      is shown once (its creation or that word, whichever is later), spawn invincibility cleared with it;
      when that character goes away, the word is dropped until the player's next load.
    - Owner: "I want the loading to be as fast as if there wasnt a multiplayer layer." Solo load ~6.8 s,
      the load into the host's world ~9.5 s; the gap is CurrentLodBlockWait (a pass is tracing why).
    - **Torrent (owner: getting on Torrent "instantly kicks me off" — the host; static analysis):** the
      native ride code (ride module update `0x140475CE0`, mount check `0x140474940`, mount start
      `0x1404751C0` / `0x140478A50`, dismount `0x140475720`, unride `0x1404758A0`, RideCheck task
      `0x14050FB90`) has no multiplayer checks; mounting is driven by the behaviour script (HKS act
      dispatcher `0x14040D190`: 3000 ride request .. 3005 unride). Its env dispatcher `0x140410DE0` reads
      multiplayer state only in env 365 (`0x1409FA850([GameMan+0xD90])`: the session's player list
      non-empty — true on a host with a guest) and env 316 (`0x1409FA6D0`, a client). Fix (live switch
      `ride_in_session`, on): env 365's call at `0x140412025` (`E8 26 88 5E 00`, landmark `E8 AE 95 26 00 48
      8B C8 E8 26 88 5E 00 0F B6 F8`, unique) -> `30 C0 0F 1F 00` (reads false); `0x1409FA850`'s other
      caller (`0x140A5FB82`, a menu reason code) untouched. Risk: other behaviour-script logic using env 365
      acts solo too. The guest may need env 316 as well (riskier; not done; the guest has not ridden yet).
    - **Torrent invisible to a game that loads in while the other is mounted (static):** a mount is sent once
      (type-3 packet from the ride node's vtable +0x48 `0x140478BF0`; then only transitions 4/5/6); the
      receiver `0x140478580` pairs at once or stores a pending pair restored by `0x1404752F0`. A game loading
      later never gets type 3. Fix to build after a live check of the argument order: the rider re-sends
      type 3 (idempotent: the receiver skips states 1/3) when the other game reports it finished loading.
      For now show_players logs this player's ride node and state at that moment. Build c6a945a3.
    - **Why map blocks load slower in the host's world (static; the throttle's share is inferred):** a
      block counts as loaded at block-res +0x2D set and state +0x35 == 10 (`0x14066E6E0`); state 7
      (`0x140616E80`) moves on only when `0x140CB0D50(&block)` is true — always outside lobby 3/6 and in a
      guest's own world, otherwise only when the block's tracker node (`[SM+0x38]`) +0x28 == 1, which needs
      +0x38 and +0x39 from packet 0x43 (the host's block state: FieldArea data, characters, NetChrSync,
      geometry/object state, two event-flag sets). +0x39 comes only from the host's answer to the guest's
      0x35 claim (`0x140C97A40`). The guest's claim queue `0x140C97EA0` (MOM+0x50, 256 x 32 B; count
      +0x2054; timer +0x2080 lowered by `[0x143B41C20]` = 4 x dt, +1.0 per claim) sends at most 4/s and 1 per
      frame; the host answers at once. Skipping the gate would activate blocks with the guest's own state
      (wrong chests/doors/enemies): not done. Fix: live switch `fast_block_claims` (on): the per-claim
      `addss xmm0,xmm7` at `0x140C98057` (landmark `F6 43 04 01 74 1B F3 0F 10 87 80 20 00 00 F3 0F 58 C7`,
      unique) -> `0F 1F 40 00`: every queued claim goes out at once (bursts of 8-byte 0x35s; the host replies
      2-3 0x43s per block). The step log now shows the queued claims (count, timer) at each step. Prefetching
      at the summon is not possible (0x43s for blocks without a tracker node are dropped). Build 2b1f22b8.

38. **Run 36 (2026-12-02, DLL 2b1f22b8; live).** Owner: the guest "loaded in faster and only sees one
    host now. The host saw the guest after the teleport as well"; Torrent ridable for the host, "but torrent
    was invisible for the guest, even without teleporting", "It was just invisible when I got on torrent in
    front of the guest"; "teleporting to each grace also has the same long delay ... the main annoyance is
    the host waiting for the guest". Step logs, a grace trip: the host warp -> in 5.0 s (Finish 0.72, WorldRes
    0.85, LOD 0.62, Hit 1.3, Tex 0.37, Horse 0.38); the guest 6.5 s (Finish 1.22, WorldRes 0.84, **LOD 0.64**
    — was 3.0 s at run 35's join, fast_block_claims worked —, Hit 2.3, Tex 0.2, Horse 0.58): the guest's
    load is now close to a solo one (the rest is streaming; the guest runs at ~30 fps on the rig). Each
    load in the host's world does re-request every block's state from the host (it must: the tracker nodes
    are dropped on a reload; caching them would risk a stale world); unthrottled it costs about a round
    trip. The real wait: the guest's follow began only once the host had arrived (+~2 s settle): host warp
    54:13.6, guest warp 54:20.1 — the loads ran one after the other.
    - **Follow at the trip's start (built, NOT live-tested):** WarpNextStage_Bonfire (`0x140596470`) sets
      GameMan +0x14 (target block, `0x14067BED0`), +0xB68 (`0x14067BB20`), +0x3C (`0x14067BEB0`), +0xB60 /
      +0xB5F (`0x14067BF60`), +0xB6C (`0x14067BA30`) and the clock +0x20/+0x28 (`0x14067BE50`), then the
      warp core (return rva `0x596686`). The warp-core hook now sends those values (and +0xB5E / +0xB64)
      with the trip's start (`Progress` 16, "name|G|..."); accepting the prompt writes the same values
      (not the clock; +0xCB0, the explicit-position flag, cleared) and calls the warp core at once (a guest
      takes the stay-in-session steps first), so both games load in parallel; no arrival prompt after
      that. Other warps keep the follow-on-arrival. Build 450e1346.
    - Owner: "Following should not wait for their arrival ... Following should instantly send them to the
      grace". travel.rs rewritten: every trip of a living player (any warp, not only a grace) sends its
      whole GameMan warp target at the warp-core hook — +0x14 (through the block setter on the follower),
      +0x3C, +0xB5E, +0xB5F, +0xB60, +0xB64, +0xB68, +0xB6C, +0xC90..+0xCAC (explicit position / rotation)
      and +0xCB0 (their flag) — as `Progress` 16 "name|T|<17 hex values>"; pressing Use within 4 s writes
      them and warps at once; the follow-on-arrival (kind 6, the 2 s settle, the second prompt) is gone.
      The progress text cap (MAX_PROGRESS_NAME) is 256 (was 64: the grace target would have been cut,
      dropping the earlier version back to waiting). The guest's in-world loads vs its own solo load (run 36,
      the same sandboxed game): WorldRes 0.84-0.91 vs 0.94 s, LOD 0.64-0.67 vs 0.68, Hit 1.9-2.3 vs 3.9, Tex
      0.2-0.4 vs 0.45, Horse 0.56-0.58 vs 0.81 — the multiplayer layer no longer adds load time (the block
      state is still re-requested on every load, overlapped now). Not traced: the 1.2-1.6 s "Finish" before
      a guest's trip (the host's is ~0.7 s). Build e30b6861.
    - **Another player's Torrent (built, NOT live-tested; `horse_watch.rs`).** Static analysis: every
      player's horse exists on every game ahead of time (PlayerGameData +0x950 its handle; the remote-player
      creator makes the remote player's at `0x140B09413`, parked in backread, ChrIns +0x20 = 1). Only the
      summon `0x14065ACB0` brings a horse out, and the PlayerIns update `0x140661030` runs it for this game's
      own main player only. A rider's mount packet (0x12) finds the remote horse still parked and stores a
      pending pair (rider `[chr+0x18]+0x84` = 5, horse 6): on the other game the horse never appears, so the
      rider floats. The module logs each remote player's horse on change (found, backread, +0x1C4/+0x1C5/
      +0x1C8, both pending states, both games' handles). Live switch `remote_horse_summon` (starts OFF; two
      arguments are inferred): at the frame a remote rider's mount turns pending with its horse parked, this
      game runs the game's own summon for that rider (`0x14065ED90(player,&pos,&rot,horse)` then
      `0x14065ACB0(player,&pos,&rot,1,0)`). To try it: `remote_horse_summon = on` in the guest's
      live-switches.txt while the host mounts in view. Build 0fe71f25.
    - **The guest's "Finish" (traced statically, timing built).** From Cleanup's advance to the next BeginInit's:
      MoveMapStep Finish `0x140AF71F0` (needs two frames, `[+0xB0]` > 1; waits for its child step at
      +0x108/+0x110 and for CSRemo `0x140A9E460` idle; at protocol 4 a guest also records home slot 0
      `0x140AFEED0` and runs `0x1405CF270`; the rapid-reentry helper `0x1402A6970` runs in a Local world only),
      then InGameStep (table `0x1400A3710`): MoveMap_Finish `0x140AED820` (waits for `[0x144590748]+0x40`
      = 0, also Cleanup's gate: a pending count, likely the old map's release), RequestWait `0x140AEE3E0`
      (sound volume, no wait), LoadlistInit / LoadlistWait `0x140AEDE30` (load-list reads +0xB3610, CSSoundImp
      +0x3A4/+0x3A5), MoveMap_Init `0x140AED8F0` (the next MoveMapStep). No session timer, no reply to a
      packet, no fixed fade. So it is frames (the guest runs ~30 fps, loading frames longer) plus waits on
      the old map's release and the load list. `join_speed` now logs one "Finish split" line per load:
      when RequestWait, LoadlistWait, MoveMap_Init, the home record and `0x1405CF270` are first entered (ms,
      frame, calls), the frame count, and when the pending count last read non-zero. Levers once that names
      the slow stage: Finish's second frame (`jle` at `0x140AF727A`, ~33 ms); the others are unknown-risk.
      Build 687cbb80.
39. **Run 37 (2026-12-02, DLL 687cbb80; live).** Owner: "I got on torrent in front of the guest, still
    invisible. The load time for the guest was VERY long after teleporting to a grace this time as well."
    - **Follow at the trip's start: works.** The guest started a trip at 29.94; the host's prompt came at once
      and it followed at 30.88 — both loads ran side by side.
    - **Torrent:** the guest's log showed exactly the chain predicted from the code: the host's horse found
      on the guest but parked (backread 1); at the mount, rider pending 5 / horse pending 6, the horse still
      parked. Checking the summon call against the game's own (`0x14066112F..0x14066115D`): the last two
      arguments are r9 = 0 and the stack byte = 1 (the earlier build had them the other way round), and the
      game summons only when the prep call `0x14065ED90` returns true. Fixed, and `remote_horse_summon` now
      starts ON (both games).
    - **The slow load:** the guest's TexStabilizeWait took 15.3 s (normally 0.2-0.4 s; every other step as
      usual). The host had arrived and sent its character at 35.1 s; the guest's copy of the host stayed
      Unloaded until the guest's step ended (50.69), then initialized at once (50.74). So the step held on
      one of its own checks, not on the host. Not the 30 s cap (+0x2A4 counts down only inside the step).
      The step's checks are listed in join_speed.rs; an entry hook now makes the same queries once more and
      logs which are false whenever that set changes. The Finish split (item 38) measured too: the guest's
      Finish is 12 frames like the host's, but its first 9 take ~1.1 s against the host's ~0.4 s (the
      MoveMapStep Finish + MoveMap_Finish part; the home record and `0x1405CF270` run only on the join).
      Build b959d4fa.
    - **Network trace (owner: "Let's add logs to everything the networking part can run").** The game's
      session messages are typed (one byte, below 0x7C) and all pass two functions of CSSessionManager: every
      send helper (to all `0x140CB2450`, to the members in the world `0x140CB2500`, ...) sends to one member
      with `0x140CB2130(manager, member, type, data, len)`, and every handler's poll (`0x140CB1EE0`,
      `0x140CB1F70`, `0x140CB2018`) reads one member's queue with `0x140CB7820(manager, member, type, buffer,
      size, in_world_only) -> length`. `net_trace.rs` hooks both (log only; the read is wrapped and forwards
      all six arguments). Every 2 s in a session: per player and type, messages and bytes each way, our side
      channel's frames included. While a load is near — this game loading (each step), a trip starting here or
      elsewhere, another game finishing a load, a session change — every message is logged with its type,
      length, first 8 bytes and the session state (up to 40,000 lines a session). With the existing raw-packet
      counts, link state and frame stalls (net_watch) and the load steps (join_speed). Build a0106aa0.
40. **Run 38 (2026-12-02, DLL a0106aa0; live).** Owner: "Torrent is still invisible. Check the logs for grace
    load. It was very bad again."
    - **The slow load, found (net_trace + the Tex checks).** The host started a trip (37:58.99), the guest
      followed 1.1 s later. The guest's TexStabilizeWait held 15.2 s on checks c4 (`0x1406D2310`) and c6
      (`0x140647CF0`), which cleared within 22 ms of each other — the same 15.2-15.3 s as run 37, so a
      timeout. Every block claim had its 0x43 by 02.77, and the host's 0x37 block data ended at 10.2 s; after
      that only 3 s pings until the wait ran out. The host had sent its arrival, 0x0d `[02 00 00 00 ff ff ff
      ff]` and 0x1f, at its own TexStabilizeWait (03.23); the guest read them only at 21.63, the moment it
      was back in protocol 6. Static: the per-member read `0x140CB7820` lets a session outside protocol 6 (or
      a member still join-waiting) read only the types `0x140CB10D0` allows, a byte table at `0x140CB110C`
      (index type - 3, 0 = allowed): 0x65 "warping" is allowed, 0x0d and 0x1f are not. So when both games
      load at once, the guest knows the host is warping, reloads (protocol 7), and cannot read the host's
      arrival until its own load is over; its load waits on the host's character (still "warping") until
      the timeout. Run 36's trips were one after the other (the host had arrived, and its 0x0d had been
      read, before the guest left): 0.2-0.4 s. Fix: live switch `reentry_reads_arrivals` (on) makes 0x0d and
      0x1f readable there (two table bytes, landmark `45 32 C0 83 C2 FD 83 FA 75 77 21`, +0x46 / +0x58).
    - **Torrent:** the summon ran this time ("summoned at (4.7, 7.2, 6.4)"); the horse left backread and the
      pending mount completed, but it stayed invisible. The place looks wrong (the players are at ~(15, 110,
      108)). The summon now logs both vectors the prep returned and the rider's position, and the horse is
      looked at again 0.5, 2 and 5 s later (position, active, draw flag, block, backread). Build e41d9f4e.
41. **Run 39 (2026-12-02, DLL e41d9f4e; live).** Owner: "Torrent was invisible when I mounted, but after about
    5 seconds it showed up." The summon placed the horse right beside its rider (place (3.8, 7.2, 5.5), rider
    (3.8, 6.8, 5.5), the same block), drawn but not active for 5.5 s; it went active (and the pending mount
    completed) at 49.66, right after this game's periodic wanted-characters list (0x16, sent at ~49.3; the
    previous one ~6 s before, the session's ~5 s timer +0x1D8). So the delay was waiting for the next list
    to name the new horse. Fix: the moment a summon succeeds, the session's 3 s / 5 s sync timers are made
    due (`join_speed::sync_now`, the same write `quick_world_sync` makes at a guest's arrival), once.
    Build 8dafd934.
42. **Run 39, more (2026-12-02).** Owner: "NPC's like Ranni at church of Elleh and merchants like Kale still had
    the ghost npc look like they were a visiter. The load times still at times were very long."
    - **Loads:** with `reentry_reads_arrivals` on, the guest read the host's 0x0d / 0x1f during its reload
      (23.66, 25.13, 29.03) and still waited 15.4 s (host trip 53:19.9, the guest followed 1.5 s later); its
      two trips alone took Tex 1.9 s and under 0.9 s. net_trace, the host's sends vs the guest's reads: the
      host's character sync — 0x01 (1107), 0x04, 0x24, 0x46, 0x1a, 0x31, 0x34, 0x29, 0x18, 0x0e, 0x26 ... —
      was all held unread until the wait ran out (protocol 7 reads only the table's types); 0x43 / 0x37 /
      0x5e / 0x0d / 0x1f were read during it. A join's session moves to protocol 6 during TexStabilizeWait
      (~0.3 s there); a trip's reload stays in 7 until after HorseWait. When the host is steady nothing new
      has to come; when it reloaded too, its characters are new and their sync cannot be read. Fix: live
      switch `reentry_reads_all` (on, join_speed.rs): when a protocol-7 load reaches TexStabilizeWait the
      read table (0x76 bytes) reads all-allowed, and its bytes go back the moment the session leaves
      protocol 7 (or after 60 s).
    - **NPC ghost look:** `0x1403F0C20` past its two explicit looks takes the character's param row
      (`0x1403F1440`: NpcParam `[chr+0x20C]`, or `[chr+0x54C]`), which holds four look ids (+0x4, +0x4C, +0x50,
      +0x54), at an index from the character's network state (vtable +0x168 -> `0x14025FB90` /
      `0x14025FB70`): a map NPC on a session member's game can take a phantom look. Live switch
      `npc_solo_look` (on): an ordinary map character (chr type Local) in a session gets index 0, its
      single-player look; players, NPC summons / invaders (other chr types) and the explicit looks are left
      alone; each change is logged (first 40). Build ed31fcfe.
43. **Run 40 (2026-12-02, DLL ed31fcfe; live).** Owner: "Check the logs for the grace loads. Ranni also was still
    ghost like from the guest view."
    - **Loads, the real cause.** With every type readable (`reentry_reads_all` opened at 04:03:07.17), the
      guest's trip beside the host's still held 15.3 s — and read almost nothing meanwhile (0x1a, 0x37, 0x5f,
      0x6f, 0x2e, 0x53: its character handlers do not poll while it loads), so messages were never it. The
      check left at the end, c6 `0x140647CF0([0x143D70410])`, waits for CSWorldSceneDrawParamManagerImp
      (`[0x143D765E8]`, `0x140ABB0F0`: every lighting-parameter blend finished). c4 is CSWorldGeomManImp
      (`0x1406D2310`), c2 WorldHitManImp. The area's lighting change `0x14064B400` (called from
      `0x140648FAD`) is instant (`0x140648570`) when the session has at most one member or this game is the
      Host (`cmp dword [CSSessionManager+0xC],3` at `0x14064B5A1`), and otherwise blended over 15 s
      (`[0x143B3ABEC]`, `0x140ABB2E0(manager, id, 15.0)`): only a guest blends, and a guest whose load
      changes the lighting waits the whole blend. That is the 15.2-15.4 s of runs 37-40 (the trips that
      changed area lighting). Fix: live switch `guest_instant_lighting` (on): the `je` at `0x14064B5A5` ->
      `jmp` (landmark `83 79 0C 03 74 05 40 32 FF EB 03 40 B7 01`), a guest switches lighting as the host and
      single player do. `reentry_reads_all` and `reentry_reads_arrivals` are not needed for this; kept as
      switches.
    - **Ranni:** no "single-player look" line: her look does not come through the row index (her chr type is
      not Local, or one of the explicit looks gives it). Every non-player character in a session is now
      logged once per NpcParam id (up to 200) with its chr type, look, the two explicit looks, flag +0x539 and
      its row's four looks. Build ff3f041e.
44. **The instant join (2026-12-02, built, NOT run).** Owner: "Research on the near instant join please", then
    "Build the prototype" and "No, we don't need to have the falback, let's work on the making the first load
    into the world be near instant". Research and the full recipe: docs/INWORLD-JOIN-RESEARCH.md. Module
    `instant_join.rs` (live switch `instant_join`, on): at InGameStep's update `0x140AFBEB0`, a guest at
    protocol 4 in its own world does the join's world setup and session steps itself, hands its loaded blocks
    to the host, and both games then do a world reset (a rest without the grace). Build 67a954df.
    - **Run 42 (DLL 11f43f7c; live): it works.** Join start to in the host's world 6.1 ms, blocks handed over and
      ready in 0.2 s, both world resets done ~0.35 s after the join started; the same character states as a
      normal join; no errors (docs/INWORLD-JOIN-RESEARCH.md, "Run 42"). The NPC look log fired only for one
      character with no NpcParam (chr type 5): `0x1403F0C20` is not called for map NPCs at all, so Ranni's
      ghost look on the guest comes from somewhere else (not traced yet).
    - **Run 42, grace trips after the instant join.** The guest's trip with the host following: Tex 1.8 s. The host's
      trip with the guest following 1.1 s later: the guest's Tex 15.4 s again on c6 — the `guest_instant_lighting`
      patch (`0x14064B5A5`) only steers the immediate path; the two blend starts (`0x14064B943`, `0x14064BAC5`)
      pick 15 s from other flags (bl; dil reloaded from `[[0x143D70268]+0x682]`). Fix: a hook on the blend start
      itself, `0x140ABB2E0(manager, id, seconds)` (its only callers are those two): on a session's Client (switch
      `guest_instant_lighting`) the blend becomes 0.01 s (not 0: the blend may divide by it); every call is
      logged with its id, time and caller (first 200). Build c6c5e158.
45. **Root cause of the guest's 15 s load wait (static, 2026-12-02; owner: "Let's try to get ahold of the initial
    problem at first before writing the fix").** Not time of day: the host's **area-lighting sync, packet 0x52**.
    - The host's own trip load makes a one-shot lighting request at HitStabilizeWaitPostPost (`0x140AF8070` ->
      `0x140622790` -> `0x140647FB0` -> `0x140648660` / `0x140648570`, instant). `0x140648570` stores it and sends
      0x52 to the members (`0x140CA0F70`): 4 bytes, the area word and the lighting id — the instant byte is not
      sent. (A client's own requests are refused there: lobby 6.)
    - 0x52 is in the per-member read table's allowed set, so a guest reads it even while reloading. It has two
      readers: in MsbLoadWait (`0x14061FB00`, from `0x140AFAD26`) it drains every queued 0x52 and applies the last
      through `0x140648800`, which forces instant (`mov byte [rbp-50h],1`) — the vanilla load path; in the world,
      the area-lighting controller update (`0x140648E80` -> `0x14064BBF0`, a client in a Remote world) rebuilds the
      request with the instant byte 0 — an in-world change, blended.
    - TexStabilizeWait calls that controller update itself (`0x140AFAECC` -> `0x140624710` -> `0x14062485C`), so a
      0x52 that arrived after the guest's MsbLoadWait is taken on the wait's first frame with instant 0: site 1
      (`0x14064B943`) blends the draw params over 15 s (`[0x143B3ABEC]`) and `0x1406D3750(geom, id, 0)` starts the
      geometry crossfade (`0x1406A72C0` per block; `0x1406B2270`: state 3, +0x240 counts to 15 s, instant only
      with +0x235 / +0x236). The geometry checks (c4 `0x1406D2310`, c6's `0x1406D23A0`) need every block idle, so
      the load waits the whole 15 s. Run 43: the change at 39.0566, the wait's first frame.
    - Only overlapping trips: a 0x52 reaching the guest in the world just blends there; one reaching it before its
      MsbLoadWait is drained instantly; only one between MsbLoadWait and Ingame lands in the wait. Vanilla never
      reloads a guest while it stays in a session, so the case does not exist there.
    - The earlier patches were wrong targets: `0x14064B5A5` (guest_instant_lighting) sends a client's pending
      request into `0x140648570`, which refuses lobby 6 and drops it — harmful when it fires, irrelevant to the trip;
      the 0.01 s override at `0x140ABB2E0` only shortened the draw-param blend, not the geometry's.
    - The intent-preserving fix (not built yet): a request taken while this client's own load is running is made
      instant, as the load path `0x140648800` does; in-world changes keep their 15 s blend.
46. **Where a guest's loading screen goes (static, 2026-12-02; owner: "I want to eliminate as much time we can for
    the guest in the loading screen").** Full notes in the session scratchpad (load-anatomy.md).
    - The step machine runs several steps in one frame when a step sets +0x50 (executor `0x140AF6300`, up to
      0x80); BeginInit..EscapeDeathLoop and Cleanup chain, the stabilize waits, TexStabilizeWait and HorseWait
      cost a frame each at least, Finish at least two. No loading-screen frame cap and no minimum display timer
      in the gates. The rig's guest runs ~30 fps because two games share one PC: the ~25 frame-paced frames of a
      load cost ~0.8 s there, ~0.4 s on its own PC.
    - **Fixed time:** the map-exit fade-out 0.5 s (`0x140AFBEB0`, state +0x12A; `[0x1432A3BE0]` at `0x140AFC52D` /
      `0x140AFC9DD`, immediate at `0x140AFC5E3`) and its 0.5 s sound fade (`0x140AFC6DD` / `0x140AFC727`), both
      waited on in states 5/6; the fade-in 0.5 s after the load (`0x140AF9A2C`; probably not blocking input).
    - **Frame-count minimum:** Cleanup and MoveMap_Finish wait for CSDelayDeleteStep (`[0x144590748]`: a 10+1 slot
      ring shifting one slot a frame, `0x140E7C8D9`) to empty: ~10 frames (the "RequestWait at frame 9-12").
    - **Real work:** WorldResWait (the target block, `0x140625ED0`), CurrentLodBlockWait (the tile and up to 2 LOD
      parents), HitStabilizeWait (world update `0x14061CAE0`: `0x140711270`, `0x140732280`, geom `0x1406D0CF0`,
      WCM+0x1E530 — the longest guest stage, 1.25-2.7 s), HorseWait (world ready again plus, at protocol 7, the
      others' PlayerIns existing / ready and the 0x55 exchange; its horse check is dead in retail, `0x140E66030`).
    - **Guest-only:** the block-claim budget (`0x140C97EA0`, 4 / s at `[0x143B41C20]`) — already removed by
      `fast_block_claims` (run 36: CurrentLodBlockWait 3.0 -> 0.64 s); and the 0x52 lighting change of item 45.
    - Levers by guest seconds: the 0x52 fix (15 s on overlapping trips); fade-out 0.5 -> ~0.1 s (0.4 s, cosmetic);
      CurrentLodBlockWait skip (`quick_lod_wait`, ~0.6 s, distant pop-in); the delete-ring waits (~0.3 s at 30 fps,
      a memory peak); HitStabilizeWait / HorseWait only after measuring which condition is late (skipping collision
      risks falling through the floor).
47. **The guest-load set (2026-12-02, built, NOT run; owner: "Build that set", "I'm not gonna enable/disable any
    tests myself, make sure what we need is on for testing").**
    - **0x52 fix** (switch `guest_instant_lighting`, on; join_speed.rs): a hook at the area-lighting update's entry
      `0x14064B400`: on a session's Client while its own load runs (from BeginInit's advance to HorseWait's end),
      the queued (+0..+8) and pending (+0xC..+0x14) lighting requests get their instant byte set, as the load path
      `0x140648800` does — draw params and geometry switch at once; in the world they still blend. The wrong
      `0x14064B5A5` patch and the 0.01 s override at `0x140ABB2E0` are removed; that hook only logs now.
    - **Short fades** (switch `short_fades`, on): the map exit's fade-out (`0x140AFC52D`, `0x140AFC9DD`, the
      immediate at `0x140AFC5E3`), its sound fade (`0x140AFC6DD`, `0x140AFC727`) and the fade-in after a load
      (`0x140AF9A2C`) take 0.1 s: the five loads point at a 0.1 constant (`0x1429FB2C0`), the immediate is 0.1.
    - **Old map's release** (switch `quick_old_map_release`, on for testing): Cleanup (`0x140AF6F67`) and
      MoveMap_Finish (`0x140AED8B1`) no longer wait for CSDelayDeleteStep's ring to empty (~10 frames).
    - `quick_lod_wait` (CurrentLodBlockWait) is on for testing too.
    - **Measuring (log only):** HitStabilizeWait's four checks (`0x140711270`, `0x140732280`, `0x1406D0CF0`,
      WCM+0x1E530) and HorseWait's protocol / other players' character states, logged on change while each runs;
      the map exit's state (+0x12A) durations; every lighting change with "loading" true/false. Build 9e7cc32d.
48. **Connect key (2026-12-02; owner: "can we add f9 for a connect button instead of automatically connecting").**
    `gameplay.connect_key` (default "F9"): with `[debug] auto_session = "join"` the guest no longer joins by itself
    every 15 s; it shows "Press F9 to join the co-op session" once it is ready (Steam up, in the game, not in a
    session) and joins on a press in its own game window; a failed join waits for the next press. Empty = the
    old automatic join. The host still opens its world by itself. Build ffc4822b.
49. **Run 44 (2026-12-02, DLL ffc4822b; live): the host crashed in its first load** (an access violation at
    `eldenring.exe+0x70EDD3`, backtrace `0x14070C87C`, `0x14071163F` — inside `0x140711270`) 18 s after starting,
    in HitStabilizeWait: item 47's measuring logs called that readiness query (and two others) from this game's
    frame task every frame while the step ran; they are not safe outside the step's own call. Those calls are
    removed; HitStabilizeWait's log now reads only WCM+0x1E530. (TexStabilizeWait's queries are made inside the
    step's own call, at its entry, and have run since run 38 without trouble.) Build f6b3b314.
50. **Run 46 (DLL f6b3b314; live): both games crashed together** (05:51:11 / 05:51:12, an access violation reading
    0x68 at `eldenring.exe+0xBA946C`, the same in both) 1.4-1.6 s after a load's Cleanup, in the next step (Finish),
    which is the window `quick_old_map_release` changes (the load goes on while CSDelayDeleteStep still deletes the
    old map). That switch now starts OFF.
51. **Run 47 (DLL d3c531de; live): the guest crashed at the same address** (`eldenring.exe+0xBA946C`) 1.7 s into its
    trip home after F10, with `quick_old_map_release` already off — so that was not run 46's cause. `0x140BA9420`
    is the destructor of `CSGrassResourceState<CSGrassRenderClusterModel::Buffers>` (vtable `0x142B81C30`): it frees
    a vector through an allocator whose vtable reads null. The load analysis had warned that `quick_lod_wait` lets
    a load finish before the skipped LOD tiles' activation (`0x14066E910`); all three crashes were on the load after
    one with that skip on (on since run 44). `quick_lod_wait` now starts OFF again (both skips off).
52. **Cleanup (2026-12-02, no run needed).** `reentry_reads_arrivals` (items 40-41) and `reentry_reads_all` (item 42)
    came from a hypothesis item 45 disproved (the 15 s wait was the 0x52 lighting change taken mid-load, not unread
    messages); both change what a reloading game reads, so both now start OFF. Off by default now:
    force_players_active, quick_tex_wait, quick_lod_wait, reentry_reads_arrivals, reentry_reads_all,
    quick_old_map_release. Build 9d77dd1e.
53. **Torrent when one game loads in beside a rider (static, built, NOT run).** The mount is sent once, when it starts
    (CSRideNode vtable `0x142A3F458` +0x48 = `0x140478BF0(horse node, rider node)`: packet 0x12 type 3 to every
    member, from the ride manager's flush `0x1404EEFD7` only); nothing re-sends it, and a loading game has no other
    sign of the mount (ride node state +0x50: rider 3, horse 4; the pending pair). Fix: when another game says it
    finished loading (progress 18), the rider's game sends its mount again, at 0, 1.5 and 4 s (horse_watch
    `resend_mount_soon`): rider node state 3, the horse by the node's partner lookup `0x1404F0A60`, its node state 4,
    naming this player, the vtable slot checked; the receiver skips a mount it already shows. The loading game then
    runs the summon path of run 39. horse_watch's summon now waits for the rider to be active (+0x1C8 bit 0x10) and
    needs the horse alive (HP > 0: a dead horse would take the flask-revive path, `0x140659D10`), once per pending
    mount. (For the guest's own riding, env 316's read is at `0x140412DDE`; not patched.) Build 6f578f2a.
54. **Graces and the guest's own save (static, built, NOT run).** The flag store divides an id by 1000 into a group
    (getter `0x1405FA700`, writer `0x1405FAEF0`); flag world mode 1 (`0x1405D20C0` -> `0x1405D1AF0` / `0x1405D24E0`)
    sends groups 60..99 (ids 60,000-99,999, every grace flag 71xxx / 73xxx / 76xxx) and the map-block flags to the
    per-world buffers at flagman+0x158, which mode 0 drops at home. flag_sync queued only ids >= 10,000,000 for the
    guest's own world, so no grace found in a session reached the guest's save. `keep_for_own_world` now also queues
    60,000-99,999, on the guest's own reports and on the host's graces / world flags it applies. Build c6d404ed.
    **Corrected by item 65:** mode 1 sets groups 60..89 back to the guest's own save; only 90..99 are per-world.
55. **Boss runes while spectating (static, built, NOT run).** A held death's rune drop (`0x1405961D0` -> bloodstain
    builder `0x1405FD3C0`) runs in the host's respawn kick (`0x1405A8D2F`), after boss_rules releases the death step
    `0x1405A8590`; boss_rules had added runes earned while held to the existing bloodstain — the previous death's —
    which that drop then replaced. They are now credited to the rune count as usual, so the drop takes them into the
    new lost runes (owner: "Boss runes go into the dead player's lost runes"). A guest never drops runes: a white
    phantom is not in the drop's chr-type mask 0xCC1E003C (`0x1405A938B`), so a guest keeps them. (Whether a guest
    should drop runes at all is the owner's call; not changed.)
56. **NPC ghost look, the real mechanism (static; logs built).** The run-40 log keyed on `[chr+0x20C]` (the role-param
    override, -1 on nearly everyone), so it wrote one line; NpcParam is `[chr+0x60]`, chr type `+0x68`, the event
    entity `+0x1E8`. Every character reaches `0x1403F0C20` (EnemyIns vtable +0xE8 -> the look update `0x1403F8210`
    -> +0x4D0 at `0x1403F83DA`). Its second input, the effects module `[[chr+0x190]+0xB8]` +0x44, is set each frame
    by `0x140488910` from the character's active SpEffects: an SpEffectVfxParam row with phantomParamOverwriteType 2
    (`0x140488DBC`) gives a PhantomParam look; `npc_solo_look` bails out exactly then. For chr type 0 nothing reads
    the world type, so the guest-only look must be per-character data — most likely an SpEffect a guest-side NPC
    event or talk script applies (the fork answers some multiplay states as "not", state 4 stays false). The look log
    is now keyed by (NpcParam, entity), logs on each look change with every active SpEffect id, +0x540, the effects
    look, alpha and fade; the event/talk SpEffect apply `0x1405E2E80` is logged with its caller. One run on both
    games names the SpEffect; then the fix is to skip that SpEffect on the guest for chr-type-0 NPCs at
    `0x1405E2E80`, or to return the row look in `gate_phantom_look`.
57. **Guest loading, part 2 (static).** HorseWait's 0x55 barrier never runs on the fork's trips or respawns (SM+0x1C1
    is written only by `0x140CB2A60`, always with dl = 0), so HorseWait (0.4-1.1 s) waits for the world update
    `0x14061CAE0` to see what TexStabilizeWait's snapshot restore re-created (characters, assets, geometry). New live
    switch `quick_horse_wait` (on): once HorseWait has run 300 ms, its readiness store at `0x140AF8342` (`movzx
    edi,al` -> `mov dil,1`, landmark `89 F0 00 00 00 E8 9E 47 B2 FF 0F B6 F8`) reads ready; the bytes go back as soon
    as the step ends (a cap, not a skip). HorseWait's log adds the readiness counters (WCM+0x1E528/30/31, WorldHitMan
    +0x15240.., WorldMapMan +0x19F84..). Other levers (not built): a smaller collision box during loads
    (`0x143B3B960/964`, 40 x 0.5 m), uncapped loading frames (CSFlipper's no-wait byte `0x140E86A20`, little gain on
    a shared PC), an in-map death respawn (FadeWarp, research). The guest's death respawn takes the same load as a
    trip. Build 9e4199a1.
58. **Two world-risk fixes (static, built, NOT run).**
    - **SendAllPhantomsHome silencing cutscenes:** EMEVD 2009[11] -> Lua event 4113 -> ReportHostLeaveArea
      `0x14059F290` sets member +0xEE = 1 on every member on the host; only the cutscene send `0x140CA39A0` reads it
      (and then skips that member), and nothing clears it but member setup — after one such story event the guest
      would never get the host's cutscenes (0x68) again. A return hook clears the marks right after the handler; the
      go-home it queues is already skipped.
    - **Follow offers:** open 30 s (was 4 s), shown again every 10 s, dropped once this game's own player leaves
      the world (its own warp or load), so a Use press during a warp both games make natively starts nothing.
    Build be0e6c08. The full risk register is docs/PLAYTHROUGH-RISKS.md.
59. **Pseudo-multiplayer in a session (static; logs and the return trip built, NOT run).** Owner's rule 6: the signs
    appear, the guest sees only the host's, and using one takes both into the fight. The start `0x1409FC780(PMI =
    [GameMan+0xD90], req, out)` refuses a sign (req[0] == 0) for a session host (lobby 3) or guest (6); the team path
    (req[0] != 0: join types -29 host / -30 guest, packet 0x74 `0x140CA11D0`, read by the guest in `0x1409FEBA0`,
    whose area whitelist `0x1409FEC4E` takes only m20_01 on normal maps) keeps the session (SummonReloadStart
    `0x1405F83A0`: protocol 7). World type 2 is a session guest inside a ceremony (MoveMapStep ctor), not "the pseudo
    world". The end `0x140599950` (FinishDmyMulti) -> ForceJoinSuccess_1 `0x140599D50` tail-jumps to the go-home
    wrapper, which the fork skips for a living session player: both would be stranded. Built (`pseudo_multi.rs`):
    the go-home skip lets the return run while PMI +0x174 (state), +0x178 (NPC host entity) or +0x1A2 (returning) is
    non-zero; log-only hooks on the start (request fields, lobby, result), the end, the team-join read, the NPC host
    registration `0x1409F9990` and the load's cleanup `0x1409FC150`. Next, from that log: steer the host's sign onto
    the team path, open the guest's whitelist, hide the guest's own signs. Notes: scratchpad `pseudo-multi.md`.
60. **Endings and NG+ in a session (static, built, NOT run).** `MoveMapStep::_CheckEndingRequest` `0x140AFB7E0` runs
    every frame, reads the ending requests (flags 20-24) and the next-journey request (30), acts only when
    `[CSSessionManager+8]` is 0 and clears all six either way: in the fork's kept session the host's ending, credits
    and NG+ were lost. After a request: TitleStep GameStepWait `0x140B0E9B0` -> EndingStep (movie, NextLapQuestion
    `0x140AE6C70`, byte `0x143D76A50`) -> next lap `0x140B10350` (bulk flag reset `0x1405D2BF0` keeping 6000-6999 and
    60000-69999, GDM+0x120 + 1) or continue `0x140B10220`. Built (`ending.rs`): on the host in a session the check is
    skipped while a request is on (the flag stays), the guests get progress kind 20, the session is left 5 s later
    (again after 30 s if it did not take), then the game's own check runs the credits / next journey. A guest that was
    in the host's world keeps the request (`pending-ending.txt`, per character) and sets it once home, out of the
    session, settled 8 s and with GDM+0x139 (the host's NG level swapped in) clear: its own game runs the same ending
    and its own "next journey?" answer, or NG+. flag_sync never shares 20-24 / 30. Not built: matching the host's
    post-credits answer; dropping the queued world flags on the guest's NextLap. Notes: scratchpad `ending-ngplus.md`.
61. **A guest's lost runes (static, built, NOT run).** Owner's rule 4. The guest death step `0x1405A9330` drops runes
    (`0x1405961D0` -> bloodstain builder `0x1405FD3C0`: BloodstainData `[GDM+0x48]` block / position / runes, the
    glow object; nothing is sent to the others) for chr type 0 / 8, or a co-op table type whose mask passes; a white
    phantom fails the table test at `0x1405A9379` first (the mask `0x1405A938B` named in item 55 was the wrong gate).
    The builder places the stain at the home record (GameMan+0xB00, where the guest was in its own world) unless this
    is its own world (`0x1405FD44B`), and every load's InGameStart `0x140595320` hides a stain for every type but 0
    (`0x14059537B`). Live switch `guest_rune_drop`, 5 byte patches: the `je` -> the drop; the death screen's line
    (`0x1405A44CC`); the stain where the player died; a load keeps it for types 0 and 1 (`cmp 1` / `jbe`). The
    pickup `0x1405B1060` has no world check. Side effect: a stain left unrecovered at home also shows in the host's
    world at the same map spot. Notes: scratchpad `guest-runes.md`.
62. **Unique items to both players (static, built, NOT run).** Owner's rule 1. Every lot roll reads the player's chr
    type (PlayerGameData+0x98 via `0x14025F590`) and, for a co-op type, gives only rows with ItemLotParam
    `canExecByFriendlyGhost` (+0x95 bit 0) (`0x140D3F660`): a white-phantom guest got nothing from boss rewards, NPC
    gifts or the fork's own copies. Built: (a) every lot award on a guest in another's world rolls as a single player
    (the type reads 0 for the call, restored after it); (b) `items_both.rs` hooks the map pickup `0x14055CD10(MapItemMan,
    handle)` (nodes by `0x1405645D0`, deepest child +0x10, siblings +0x18, `getItemFlagId` +0x28; a guest's pickup
    sets no flag, `0x140562080`): a unique treasure (a flagged map lot that is not only crafting materials, base lot =
    the lowest row holding the flag) is reported (progress 21) and the other player gets the same lot; (c) event-script
    rewards (EMEVD 2003:4, return `0x14056DFED`; not remembrances) are reported (22) and copied the same way; (d) a
    per-character ledger (`unseamless-coop/ledger/<name>.txt`): every lot flag the character's game sets (solo too),
    its copies, and at each own-world load every treasure flag already on; a copy or pickup of something already
    taken is skipped, a guest's own award of a lot it already has is skipped, and on a guest every lot flag set goes to
    its own world's queue. Copies wait for the player to be in the world, one per 0.6 s. Live switch `items_both`.
    Not built: an exclusion list for quest hand-in items (P15). Notes: scratchpad `items-both.md`.
63. **Going home: the spot or the last grace (static, built, NOT run).** Owner's rule 5. The trip home's target
    `0x140595BF0(proxy)` reads home slot 0 (+0xB28 -> block +0xB00), slot 1, then the last grace (+0xB60, +0xB5F) and
    copies the block to the load; the warp-core hook wrote slot 0 after that, so the spot was converted against the
    old block (off by 256 m steps in the open world). Fixed: a hook at the target's entry decides first. Reachable =
    the nearest grace of the spot's map block (within 150 m, 400 m on open-world tiles) is lit in the character's own
    world (a snapshot taken at every own-world load and every ~10 s there, plus the session's queued graces); then
    slot 0 is written there. Otherwise the last grace if lit at home, else the own world's last grace, written as fast
    travel writes it, with the slot flags cleared, so the game takes its own grace branch. A save in the host's world
    writes slot 0 only for a reachable spot. The game itself has no reachability check. Notes: scratchpad
    `home-spawn.md`.
64. **Quests at the same step (static; log built).** Owner's rule 3. Each quest NPC keeps a 20-flag block in 3100-4999
    (disposition X0..X4, phase X5..; every move: the whole phase range off, then one on); vanilla packet 0x1A already
    writes the host's step changes into a guest's flags (receiver `0x1405D3720`, return `0x1405D3876`), whatever the
    guest's step. Where a guest's groups 0-9 live in flag mode 1 (its own save or the host's per-world copy) decides
    the design; `quest_watch.rs` logs the group map (flagman+0x38) at every mode switch `0x1405D20C0`. Then: a
    per-NPC step compare, sharing a step only when both were at the old step, and gating 0x1A for NPC block flags.
    Notes: scratchpad `quests-same-step.md`.
65. **Graces per player (static, built, NOT run).** Owner's rule 10. The map's pins (`CS::WorldMapWarpPinData::IsOpen`
    `0x14088D210`, built by `0x140886A50` from every BonfireWarpParam row) read the grace's `eventflagId` through the
    getter; CSNetBonfireDb only feeds the talk queries. In flag mode 1, `0x1405D1AF0` first points groups 60..99 at the
    +0x158 buffers, then a second loop (`0x1405D1C20..0x1405D1D1C`) points 60..89 back to the own save: every grace,
    map piece (62xxx) and 82001 stays the guest's own, so the host's graces flag_sync applies already reached the guest's
    save, and nothing in 60..89 needs the own-world queue (`keep_for_own_world` now 90,000-99,999 and block flags). The
    host never sends graces: packet 0x10 (AddMember -> `0x1405CF7B0`, group list `0x142A72070`) carries groups 0, 1, 3,
    4, 5, 9, 90..99, and the flag broadcast's receiver filter `0x1405CC240` drops 60,000-99,999. Built (`grace_map.rs`,
    switch `grace_map`): the host sends its lit graces (one 1000-bit set per grace group, progress 23) whenever a guest
    has loaded in; on the guest in mode 1 each grace group is pointed (`0x1405FAE70(flagman, group, buffer)`, the game's
    kind-2 setter) at a buffer of ours holding its own bits OR the host's, after every mode switch (counted by
    quest_watch's hook) and host update; each write the game makes to an overlaid group is mirrored into the own save
    block (the kind-1 index read from the group's node first); a rest or touch (`[0x143D61ED0]` / `[0x143D61EB0]` ==
    the condition's entity, in solo_rules' `0x1405AB070` hook) at a grace lit only in the host's world sets its own bit.
    At home mode 0 points the groups back at the save by itself. GUESS to check live: a save made in the host's world
    writes the main block array, not the overlay. Notes: scratchpad `graces-map.md`.
66. **Story flags a guest sees set in the host's world reach its own world (built, NOT run).** Item 65 showed which
    groups are per-world on a guest in mode 1: 0-5999 (except the NPC quest blocks 3100-4999, rule 3) and 9000-9999
    point at the host's data, so a story flag set or applied there would be gone at home. `keep_for_own_world` now
    queues them too (ending requests 20-24/30 excluded: ending.rs owns those); the queue takes `-id` lines for a flag
    turned off, and the trip home applies the last state of each id in order (`set_flag_to`).
67. **The host's death reset (built, NOT run; risk P10).** A host that died and came back through a load reset its world
    (enemies back); `host_death_resets` sees "alive after a death, then a load" and publishes a world reset, so its
    guests follow as after a rest.
68. **Session items (static, built, NOT run).** Owner's rule 11: an in-game item to open and close the host's world,
    and one to join and leave. The goods getter `0x140D3CCA0` binary-searches the param file's own lookup table (no
    cache), so no new id can be added without rebuilding the file: two cut, unobtainable goods rows are reused (host
    8189, else 8192 / 8860; guest 8156, else 8181 / 8861; names Paramdex, "cut" wiki.gg). Each is a copy of row 100
    (Tarnished's Furled Finger) with goodsType 0 (CanUseItem `0x14068F310` refuses 1/2/5/11/16; 7/8 take the sign path
    in `0x1403C0930`), refCategory 0 and no ref id (the runner `0x1403C05C0` does a bullet for 1, a SpEffect for 2, and
    nothing else for any other category, then the common done step `0x1403C0E70`), every character type, enable_multi,
    is_use_multi_play_preparation (CanUseItem refuses without it while the session manager's +0x10 is 1/2 or +0xC is
    1/4), never consumed, sold, dropped, stored or shared. Stamped in memory; checked every 2 s and stamped again when
    a regulation re-apply put the row back. Text: the goods name / info / caption getters (`0x140D13430`,
    `0x140D134B0`, `0x140D133B0`, `0x140D13260`, `wchar_t*(MsgRepositoryImp*, id)`, no relative instruction in 15
    bytes) answer our ids ("Co-op: Open World" / "Close World" while in a session; "Co-op: Join World" / "Leave
    World"). Use: the TAE item event 65 handler `0x14042CAD0` calls PlayerIns vt+0x2C8 = `0x140654590(chr, &item)`
    only once the behaviour succeeded (its one call site 0x14042CE76); the local player's (`[WorldChrMan+0x1E508]`)
    use queues the action for the game-thread tick: host item open (`coop::host`) / close (`leave_session_now`, and
    auto_session's host start waits until the item opens it again), guest item join (`coop::join`) / leave. Give:
    `0x1405EBC80(0x40000000, id, 1)` (it keeps only the category's top nibble) when the inventory find
    `0x14024C560(PlayerGameData+0x2B0+0x158, &item)` returns -1; both players get both items. Without the mod the
    save shows the cut items, unusable. Switch `session_items`. Notes: scratchpad `session-items.md`.

## What changed in the project

- **Addresses.** 591 address mentions in 7 Rust files (constants, log text, comments) were
  rewritten from 2.6.2.0 to 2.7.2.0 by `scripts/port/translate.cjs`. It was run once; the stamp
  file `scripts/port/TRANSLATED-2.7.2.0` stops a second run (an old address can equal another
  address's new value, so a second pass would corrupt the sources).
- **Two byte sequences with a data displacement inside** were updated by hand:
  `LEAVE_SESSION_PROLOGUE` (stay_connected.rs) and the `IsEnableOnlineMode` pattern (app.rs). In
  both, only the 4 displacement bytes differ from 2.6.2.0.
- **Game library.** `eldenring` / `fromsoftware-shared` moved from `8c67a84` (2.6.2.0) to
  `57023153` (2026-10-24), the revision with the 2.7.2.0 address tables and struct layouts.
  `Cargo.lock` was updated for that library's dependency subtree only. No code change was needed:
  the mod compiles against it as is.
- **Windows build.** Default target `x86_64-pc-windows-msvc` with a static C/C++ runtime
  (`.cargo/config.toml`); the toolchain is pinned to `1.98.1` (`rust-toolchain.toml`); the two
  `build.rs` files keep the MinGW link recipe for `x86_64-pc-windows-gnu` only.
- **Tools.** `scripts/port/` (Node, no dependencies), described below.
- **Standalone launcher** (`crates/launcher/src/standalone.rs`, built as `unseamless_launcher.exe`).
  The drop-in install copies `dinput8.dll` into the game folder and replaces the game's
  `start_protected_game.exe`; with our DLL left there, every other way of starting the game is
  closed by the DLL's own launch guard. The standalone launcher changes nothing in the game folder:
  it sits next to `unseamless_coop.dll`, finds the game through Steam (or `--game <path>`), refuses
  any version but 2.7.2.0 and a second running copy, starts `eldenring.exe` suspended with the
  launch marker and Steam app id, loads the DLL with a remote `LoadLibraryW`, and only then lets
  the game run. The mod anchors its config and logs to the DLL's folder, so they stay out of the
  game folder too. `--check` does everything up to the start and starts nothing.
- **Default save extension is `uco`, not `co2`** (`DEFAULT_SAVE_EXTENSION`, unseamless-core). A
  default, missing or malformed config used to mean `co2`, which is Seamless Co-op's own save file;
  on a PC with Seamless that is the player's real co-op character. See docs/COOP-SAVES.md.
- **Local test folder.** `scripts/win/stage-run.ps1` stages `run\` (git-ignored) from the release
  build, writes a first-run config if none exists, checks it with the mod's parser
  (`cargo run -p unseamless-core --example check_config -- <file>`) and runs the launcher's
  `--check`. It starts nothing.

One 2.6.2.0 address was not carried over: `0x143d855c8`, named in two comments only (tagged there).
Short names such as `d560`, `fcdd0` or `84a0` in hook labels and constant names are the docs'
nicknames from the 2.6.2.0 addresses; they were left as names.

## How the addresses were carried over

No 2.6.2.0 executable was available, so nothing was compared byte for byte across versions.
The map was built from the 2.7.2.0 executable alone, plus what the project already knew.

1. **Function starts must land on function starts.** Between two builds, code that did not change
   only moves, and neighbours move by the same amount. The 2.7.2.0 function table (`.pdata`) lists
   every function start. `map-addresses.cjs` walks the 826 addresses the code and docs name, in
   order, and picks for each the shift that keeps the most charted function starts on real
   function starts while changing as rarely as possible. The game library's own address tables
   for both versions are fixed points along the way.
2. **Calls between charted functions.** Small leaf functions have no `.pdata` entry. So the
   functions step 1 is sure about are read in the new build, and a charted address that one of
   them calls at the predicted place counts as evidence too. This settled the one tricky stretch
   (`0x14203f240..0x14203f850`): the pump still calls the holder API there, which still jumps to
   the dequeue function, exactly as the docs describe.
3. **Vtables by class name.** Old vtable addresses that land together on new RTTI vtables are
   fixed points for read-only data. Every vtable the code uses landed on the class the docs name
   (`SteamConnection@DLNW3D`, `FsdpConnection@DLNW3D`, `SessionMemberSteam@DLNR3D`, ...).
4. **Data by the code that touches it.** Data has no table to line up against. Each data address
   the code uses was read out of a function the map had already pinned
   (`scripts/port/anchors-2.7.2.0.json` says which, per address). Import slots were matched by
   import name.
5. **The byte guards.** The `*_PROLOGUE` arrays in the source are bytes captured from 2.6.2.0. All
   15 are at the mapped addresses in 2.7.2.0. This is the one direct, byte-level check across the
   two versions, and it covers all three code blocks the mod hooks.

## What the map found

Code moved in blocks (old address range, shift):

| 2.6.2.0 range | Shift | What lives there |
|---|---|---|
| `0x140c901af..0x140cadd40` | +0x2d50 | CSSessionManager methods up to the create wrapper |
| `0x140cae640..0x140cc54d0` | +0x2e30 | join wrapper, `leave_session`, `update_step`, host transition, roster add |
| `0x140d77bec..0x14203f1f0` | +0x3560 | host validity gate, allocator, heap creator, endpoint set, wrapper init |
| `0x14203f240..0x14203f850` | +0x35a0 | holder API, endpoint receive |
| `0x1423f18a0..0x14269c210` | +0x3fb0 | all DLNR3D session and DLNW3D transport code |

Read-only data: DLNR3D vtables +0x5560, DLNW3D vtables +0x5580. Data shifts differ per region
(+0x7070 to +0x7130; the import table +0x8000), which is why each one was pinned separately.

What changed in the game next to our code:

- **About 0xe0 bytes of new code among CSSessionManager's small accessors**, between old
  `0x140cadd40` and `0x140cae640`. None of our addresses is inside it. Worth a look when a session
  misbehaves: something in the session manager's interface grew in 2.7.
- **One new 0x40-byte function in the holder-API cluster**, between old `0x14203f1f0` and
  `0x14203f240`.
- **No insertion or removal anywhere in `0x1423f18a0..0x14269c210`**, as far as 409 charted
  addresses spread over that range can tell: the session and transport code only moved.

Full table: [PORT-2.7.2.0-ADDRESSES.md](PORT-2.7.2.0-ADDRESSES.md) (826 addresses; 774 carried
over, 52 doc-only addresses not).

## What is assumed

`session_probe.rs` reads and writes about 100 struct fields by raw offset (`member+0x130`,
`container+0x708`, `session+0x3cc`, ...). They were **not re-derived**. The grounds for leaving them:

- the whole session/transport code range moved as one block with nothing inserted or removed;
- the vtables of every DLNR3D/DLNW3D class kept their size and spacing;
- the byte guards, which include field offsets, match;
- a spot-check found the documented offsets still present in the functions that use them
  (`+0x7c0` in the veto method, `+0x130/+0x148/+0x152` in the pump, `+0x708` in the establish
  handler, `+0x138` in the registrar, `+0x78`/`0x140` in the connection creator).

That is good evidence, not proof. Outside the session code the mod has no raw offsets: everything
else goes through the game library's typed fields, which are the 2.7.2.0 layouts at this revision.

## Re-running the checks

```
node scripts/port/check-source.cjs "<path>\ELDEN RING\Game\eldenring.exe"
```

Reads the sources as they are and checks every guard, pattern, address constant and import slot
against that executable. Exit code 1 on any failure. **Run it after every game update.** The game
file is only read.

To rebuild the map itself (needs the game library's two `rva_ww.rs` tables, taken from cargo's
local git copy into `re-output/`, which is git-ignored):

```
node scripts/port/map-addresses.cjs <exe> re-output/sdk-rva-ww-2.6.2.0.rs re-output/sdk-rva-ww-2.7.2.0.rs --docs --anchors scripts/port/anchors-2.7.2.0.json --out re-output/address-map.json
node scripts/port/verify-map.cjs <exe> re-output/address-map.json --out re-output/address-verify.json
node scripts/port/make-table.cjs re-output/address-verify.json docs/PORT-2.7.2.0-ADDRESSES.md
```

`map-addresses.cjs` reads old addresses from the sources, so on the translated tree it would treat
2.7.2.0 addresses as old ones. Rebuild the map from the commit before the translation.

Other tools: `peek.cjs` (a few bytes, and the calls in them, at an address), `fn-refs.cjs` (what a
function calls and references), `probe-shift.cjs` / `shift-candidates.cjs` (settle one address by
hand), `inventory.cjs`, `lock-coverage.cjs`, `sdk-usage.cjs`.

Clean-room: these tools print addresses, class names and verdicts. Do not paste bytes or
disassembly from them into the repo.

## Building on Windows

```
cargo build --release
cargo clippy --release -- -D warnings
cargo test --workspace
```

Output: `target/x86_64-pc-windows-msvc/release/unseamless_coop.dll` (installed as `dinput8.dll`)
and `start_protected_game.exe`. The DLL imports system DLLs only (static runtime).

- The toolchain is pinned in `rust-toolchain.toml`. Do not change it back to `stable`: with a
  floating channel, any cargo or rustup command run in this folder can make rustup update the
  whole toolchain for every project on the machine.
- `cargo fmt --check` reports differences in files this port did not touch; upstream does not
  enforce rustfmt, and nothing was reformatted here.
- Building from Linux as upstream did still works with `--target x86_64-pc-windows-gnu`.

## The game library's licence

The revisions of `fromsoftware-rs` that know 2.7.2.0 are all after **2026-10-12**, when its licence
became "MIT NON-AI" / "Apache-2.0 NON-AI": the usual grant, plus a ban on using the code to train
machine-learning models or putting it in a training dataset. The last revision under the plain
licences (`acc9da0`, 2026-09-21) knows 2.7.1.0 only.

Using the library as a dependency of this mod is within the grant. **Owner's decision
(2026-11-30): keep using it as a dependency.** The working rule that goes with it: do not copy the
library's source into this repo, its docs or any chat (it is fetched by cargo, never vendored). A
distributed build must carry the library's licence notice.

**The notice is carried (2026-12-04, built, not yet published).** `unseamless_release pack` builds
`THIRD-PARTY-NOTICES.txt` (`crates/launcher/src/notices.rs`) and puts it in every release and every
friend folder: the library's two NON-AI licence texts, taken from the checkout of the pinned
revision in the cargo cache (only directory names and licence files are read there), and the
licence texts of everything else that is linked into the two shipped files. The file is never
committed, so nothing of the library enters the repo; `pack` writes nothing when either of the
library's two texts, or any other licence source, cannot be found. The first release that carries
the file is the first one published from this change (build 18, published 2026-12-05; item 93
below).

## Not done

- **No in-game run.** Solo first: boot, co-op saves, then the overlay and the read-only probes.
  The first start is through the standalone launcher from `run\`, with the overlay off, and only
  with the owner's go-ahead. Back up `%APPDATA%\EldenRing` before it and compare afterwards.
- **The standalone launcher's way of loading is unproven on this game.** The DLL is loaded by a
  remote thread while the game's main thread is still suspended, instead of as the `dinput8.dll`
  import. Start-up patches run at about the same point either way, but only a real start settles
  it. Antivirus software may also object to an unsigned program that loads a DLL into another
  process.
- **Other mods in the game folder load too.** The owner's game folder holds a third-party
  `DXGI.dll` and `version.dll`; they load on every start from that folder. Our DLL imports
  `dxgi.dll` directly, and the overlay hooks the same graphics calls.
- **The 52 doc-only addresses** in the table's last section.
- **The design docs** were not rewritten to 2.7.2.0.
- **The in-world join** (docs/STATE.md): untouched by this port.

69. **First two-PC run (2026-12-02, builds 9/10, host this PC, guest the friend's PC, both logs read).** The F9 join
    worked (guest Client at 19:48:00 guest time = 19:47:41 host time; clocks 18.6 s apart). Three faults:
    - **Host invisible on the guest.** The guest's settings lacked `rig_same_character_ok` (left out of the friend
      settings as rig-only), so its game threw the host's base data (0x08) away: both games run offline, so the
      sender id and the own id both read 0 (item 18). The guest's spawn status kept the host at join_wait 1,
      got_08 0, data state 0xD. Fix (build 11): equal ids of 0 are always accepted (offline), switch or not.
    - **The guest could not rest.** Its grace script asked env 19 ("client?", `[talkEnv+0x21]`) at Ingame
      (00.40), 0.14 s before the half-second tick switched the talk client check off (00.54); the flag is only
      ever set, so it read "client" for the rest of the session and never reached env 37/38. Fix: the check is
      switched every frame, and env 19 answers 0 for a guest in a session (`guest_grace_usable`).
    - **The guest left 17 s after joining**, 0.85 s after the host's rest reset its world: `0x1423FF640` (per
      member, each session update) asks a joiner's leave with the timeout code 0x81040006 when the host's member
      (`+0x150`, set by `0x142402160`) has connection state `[+0x68]` 0, which only `0x142404A30` writes (the
      member constructor `0x1424041C0` and its Reset virtual `0x142404410`; the Steam member's `0x142406CF0` gets
      there after `0x142406D30`, CancelAuthTicket + EndAuthSession). Traffic was flowing (last packet 0.01 s
      before). Both games had begun Steam's ticket check at the join, 17.3 s before. Three older guest logs
      (forwarded, host invisible: phantoms=0) left the same way after 21 s and 70 s; rig runs with both players
      visible kept sessions for minutes with rests. Not settled; build 11 logs `MEMBER-RESET` (the member, its
      host flag, identity, auth flag and caller trail) to name what resets it.
    - Both PCs closed normally this time (no 0xc0000374 heap crash on exit).

70. **Second two-PC run (2026-12-02, build 11, both logs read).** The host was seen, the guest rested, no 17 s
    leave (about 3 min together). The owner's report and what the logs show:
    - **Doors would not open on either game.** The host opened the door (18000510/18000511/18001510 at 20:03:53);
      about 20 s later flag_sync applied the guest's stale copies back on both games ("applied map block flag
      18001510 from test 2"). The game already shares these flags itself (`NetSynced`). Fix (build 12): world
      flags the game syncs are never shared by `world_flags_tick`; a door, story or world flag this game changed
      in the last 90 s is not overwritten by another's ("not applied — this game changed it in the last 90 s");
      a door/lever flag is shared only once this player has settled (10 s), since an instant join (no load) runs
      the world's start-up events, which set every door's start state.
    - **An instant join counted the world's start-up as progress.** At each join the host applied ~151
      "story/quest" flags from the guest (NPC quest 4139-4933 and more) and ~65 map flags 20 s later. The settle
      clock (`ACTIVE_SINCE`, `LOAD_SETTLE` 10 s) only restarted on a load; an instant join has none. Fix:
      `flag_sync::world_reset_now()` at the flag world-mode switch (`quest_watch`), at the instant join and at
      each followed world reset.
    - **F10 home killed the guest** (both runs with flag writes; a rig run with no home write did not die):
      "wrote 72 of 159 world flags" at 20:06:58.75 during the home load, death #1 at 59.22. Of the 159, only 9
      came from the host (9801-9806, 18000022, 18000510, 18001510, 18005029, 18005031); the rest were the
      guest's own start-up burst in the host's world. Fix: nothing is queued for home before the player has
      settled; the home write now names every flag it writes ("back home — written: ...") in case it recurs.
    - **F9 to in the world ~5 s** (5.4 s in the run before). F9 29.97 (guest time), partner found 30.73, linked
      31.44, join driven 31.45; both games sent their first 14-byte DLNW3D packet at the same moment (guest
      31.68, host 13.03 = 31.63), resent it 3 s later, and both handshakes moved at 36.11, then connected 36.51.
      Steam reported the session request to the host's game 0.16 s after the guest's first packet. Whether the
      4.5 s is Steam setting up the legacy P2P link or the host's game holding the accept is not settled; build
      12 logs `game-p2p link: N ms after our link — session ... active ... connecting ... relay ...` on both
      games (GetP2PSessionState, a query) before changing the handshake.
    - **The guest played the summon motion after every trip together** (grace travel followed). Static analysis
      (a research pass over 2.7.2.0): every load ends in the Lua handler InGameStart (`0x14059A690`, called from
      HorseWait via `0x1405E5980` -> `0x14058F050`). For the local player's chr type 1/17/19 (and red types, 13)
      it starts "SummonMotion_wait" (0.3 s, `0x1405A1540`): OnEnableDraw (event 4069, the phantom is hidden
      until then), then the RoleParam arrival animation through SynchroAnim_4014 (seen by every player), unless
      the script object's byte +0x16 is set (`0x1405A15B4`: `cmp byte [rsi+16h],0; jne`). The constructor
      `0x140597D00` copies +0x16 from GameMan+0xBF4 (getter `0x14067AFD0`) and clears it (setter `0x14067BB50`,
      cl 0); the game sets it itself before cutscene warps (`0x1405FEA70`) and event warps (`0x1405F3B90`). The
      join type +0xD84 and +0xAC4 (no rest refill) play no part. Fix (build 12, `join_speed::skip_arrival`):
      while this game is a session's Client and its own load runs, GameMan+0xBF4 is set to 1 (the setter's bytes
      checked first); out of the session an unused mark is put back. Log: `join_speed: this guest's load took
      the no-arrival-motion mark (step N)`. Untested in game; if the motion remains, the fallback is `75 16` ->
      `EB 16` at `0x1405A15B8` for the guest only.

71. **The door with no prompt (2026-12-02, owner: the door at the end of the Stranded Graveyard, after the lift,
    into Limgrave; no "Open" prompt on either game; not tried alone).** Static analysis of the EMEVD action-button
    condition `CS::EcTestActionButtonRegion` (RTTI `0x143C8C168`, vtable `0x142A5FEA8`, test `0x140577F90(cond, _,
    CSEmkEventIns*)`; condition +0x28 ActionButtonParam id, +0x2C entity, +0x18 bit 0 verdict, +0x19 group):
    - The test first walks the earlier conditions of its group (`0x140584DF0` -> `0x140583360` -> `0x140583050`):
      in an AND group one false earlier condition, in an OR group one true one, ends it with nothing registered,
      so no prompt.
    - Then the player (entity 20000) and the target (asset `0x1405E5FD0`, else character); none found -> false.
    - Then the region system `0x140A67800(sys [0x143D75558], player, target, abp id, key)` (only caller; geometry
      by row+0 shape, ride override row+0x40, nearest candidate per category row+1).
    - Then the button manager `0x140A674B0` -> `0x140A64680(man [0x143D75498], abp id)`: riding / crouching
      (row+0x33 bits), the HUD state, global disables (ActionButtonMan+0x85, CSDistViewManager+0xF9, EventMan
      +0xC8 -> +0xC5), **invalidFlag** row+0x38 (flag on -> no prompt), greyoutFlag row+0x3C; `0x140A65870`
      registers the prompt.
    - Nothing in this path reads the session, the world owner or the chr type. So the cause is the door event's own
      earlier conditions, an invalidFlag that is on, or the door object not found on that game. Candidates from
      the logs: the guest's start-up burst put ~216 flags into the host's world at the join (item 70), including
      map flags of this map (18001510, 18002410-18002415, 18002640-18002663); one of them may be the button's
      invalidFlag, and if so the host's save keeps it after the session.
    - Build 13 (`door_watch.rs`, read only) logs per (event, slot, button, entity) whether the region was reached
      and the verdict ("not reached" = an earlier condition or a missing entity), and once per event its EMEVD
      instructions (`[event+0xA0]+8` data, `[event+0xA8]` header; instruction i at data + `[data+0x28]` + offset +
      i*0x20; raw arguments at data + `[data+0x78]`). The host's talk questions no longer use up the condition log
      (number answers skipped, 1500 lines of their own); in the last run it was full 85 s in.

72. **The follow offer as the game's own Yes/No dialog (2026-12-02, owner: "PlayerName fast-traveled to <grace
    name>. / Would you like to follow? / Use Key", centred line by line, the key at the foot as the game shows
    its own; the summon-message box showed no icon for `<?kgStartAction?>`).** Static analysis of 2.7.2.0:
    - EMEVD bank 2007 (`0x140571820`, table `0x1405722D4`): 2007[1] DisplayGenericDialog (case `0x14057188B`) and
      2007[10] DisplayGenericDialogAndSetEventFlags (case `0x140571A90`; 2007[2] is DisplayBanner) both open the
      dialog through `0x1408107B0(out16, msg id, prompt type, options)`, which queues it on the popup menu
      `[[0x143D72840]+0x80]` (null-safe). Prompt 0 = Yes / No (GR_Dialogues 3 / 4), 1 = OK / Cancel; options 1,
      2, or 6 (none).
    - The text is EventTextForMap `msg id` (> 0), through `0x140D12F50(MsgRepository [0x143D84588], id)` (only
      reference: `0x14076128F`, the menu's text lookup), copied when the dialog is built; `<?...?>` tags are
      expanded on this path.
    - The answer is the i32 at popup+0x1A0 (-1 none, 1 = first button, 2 = second, 0 = closed; reset to -1 only
      when the widget is built); a dialog is up while `[[popup+8]+0x104]` or `[[popup+8]+0x340]` is non-zero
      (`0x1407EEA50`); `0x1407EE9B0(popup)` closes it. Closing on distance or on being hit is the event script's
      watcher (`0x14057BB60`), not the dialog's.
    - Build 13 (travel.rs): the text lookup answers message id 0x7FFFFF01 with "<name> fast-traveled to <grace>.\n
      Would you like to follow?" (the grace from the trip's respawn id +0xB60 and block +0x14 in BonfireWarpParam,
      its text_id1 through the place-name lookup); on an offer the game thread resets the answer to -1, opens the
      dialog (Yes / No, 2 options) and, once it has been seen and closes, follows on Yes. It is closed when the
      offer runs out (30 s) or this player leaves the world. If a dialog is already up, or the game does not
      show it within 2 s, the message box and the Use button are used ("... Press Use to follow"). The game stops
      the player while the dialog is open. Live switch `prompt_icons` now picks the dialog. Untested in game.

73. **Partner stutter (2026-12-02 two-PC session; owner: "definitely smoother, but there was some stutters /
    choppiness"). Log analysis of both games (host 20:02-20:07):**
    - Both games ran a steady 60 fps (median 16.7 ms, 99th percentile 24-25 ms where frames could be timed); no
      frame of 250 ms or more outside loads and world resets.
    - **Main cause, both games:** the game's DLNW3D socket worker (`0x142644B70`, channel 30) ticks at ~30 Hz
      (host 33.54 ms, guest 33.80 ms per tick, from the worker-drain counter). Every arrival gap is a multiple of
      ~33.5 ms; the per-frame player syncs (`fast_sync`, 60 a second) go out two per packet and are read in pairs.
      The 0.26 ms rate difference slides the two ticks past each other every ~4.3 s, and around that moment
      alternate packets miss the read: runs of 67 ms holes, then four syncs at once (24 of 32 host 2 s windows had
      one). Folding the 67 ms holes by period peaks at 4.1 s (host) and 4.65 s (guest).
    - **Our logging, mostly the host:** each log line cost ~80-100 us on the game thread (the release logger wrote
      every record to the file directly). Inside `net_trace` detail windows the guest's bursts of 486 type-0x02
      messages made ~70 lines a frame for ~8 frames: 21-22 ms frames every 3 s. Reset and load frames carried
      450-850 lines.
    - Also: world resets on rests (the game's own resends, 140-220 ms hitches), a one-off network hole at host
      20:03:49 (~200-235 ms both ways, the side channel's reliable data pending ~6 s), the follow loads.
    - Build 13: release logs are written by a writer thread (`logger.rs` `ThreadedLog`; a record is one channel
      send); `net_trace` never traces types 0x01, 0x02, 0x04, 0x1a, 0x24, 0x31 line by line (still counted);
      `net_watch` logs per 2 s window "this game had N frame(s) of 25 ms or more ..., the longest N ms".
    - **The network thread's period (static analysis, build 13 `net_watch::quick_net_tick`):** the
      `NWMTSocketManager` thread (`DLNW3D::MTInternalThreadSteamSocketManager`, vtable `0x14327C238`, created at
      `0x14263EA8C`; run `0x14263EC90` = `while (on) tick()`) ticks in `0x14263F180`: the game thread's queued
      sends (lock-free queue +0xC0; type 6 drain, type 7 drain + flush), then `0x14263C900`: `Sleep([mgr+0x6C])`
      ms (`imul ecx,[rcx+6Ch],3E8h` at `0x14263C917`, then `0x141EDA300` -> `0x141F0DFF0`, no sleep for <= 0),
      then every socket's receive drain `0x142644B70` and the reliable layer (FsdpConnectionManager). `[mgr+0x6C]`
      = 33 from the caller's immediate at `0x140CAD682` (constructor default `0x142640B71`), copied in by Init.
      Timeouts are absolute QPC deadlines. The game thread's pump `0x142404790` has no rate gate of its own.
      Build 13 meant to set `[mgr+0x6C]` to 8 ms, but its walk asked for the bring-up state `[sub+0x10]` == 1,
      which only the game's own bring-up sets: the period never changed (no `net: network thread` line in any
      log). Since item 90 the chain is the session's own singleton only: `[[0x143D81560]+0x60]` (the container the
      drivers use) -> `+0x708` -> `+0x10` the wrapper (vtable `0x14327BF80` checked) -> `+8` the thread's manager
      (vtable `0x14327C238` checked), and 8 ms is held only while the session is settled (lobby Host or Client,
      protocol 6, two or more players, this game not loading, no instant join running, the other players'
      characters in this game) and has been for 10 s, counted again from every world reset; a join and this
      game's loads keep 33 (on a host a guest's join runs until the world reset the host runs for it, or 15 s
      after the roster grew). Only the game's 33 or our 8 is changed; switch `quick_net_tick` off puts 33 back.
      Log: `net: the session's network thread (0x...) now sleeps 8 ms per tick (was 33 ms): ...`. Untested in
      game: both games need it.

74. **One-PC rig run on build 13 (2026-12-02, host test1 + the boxed second account).**
    - The door at the end of the Stranded Graveyard opens for the host alone: the missing prompt is co-op state, not
      the save. `door_watch` in a session is the next reading.
    - F9 linked but never joined: `stage-run-p2.ps1` wrote a bare config (every join lever off; the friend's copy
      runs the join11 joiner settings). It now builds run-p2's config from `scripts/win/experiments/join11-client.toml`
      plus the local keys.
    - **A taken pickup lay on the host's ground again:** the Stranded Graveyard corpse (lots 18000080/81, Tarnished's
      Furled Finger flag 60220 + Finger Severer flag 60310). The host took it in a session at 20:05:54 (flags set via
      `MapItemManImpl::_PacketReceive_NotifyRemove`, world 0, group 60 = own save per quest_watch) and still holds both
      items; at 21:28:27 the pickup was there again and `items_both` refused it from the ledger ("You already have this
      item"). No logged change turned the flags off, but `after_set` logs only in a session; the game quit to the
      title 40 s after the pickup. Local build (DLL 1eb3b828, not published) logs every item-lot flag change outside
      a session (`flag_sync: item flag N on/off outside a session — ... caller rva`) and, at each own-world load, the
      ledger's treasure flags that are off (`items_both: own world loaded — N treasure flag(s) this character took
      are off`). Test: the host takes a new pickup in a session, quits, reloads alone.

75. **Single-player feel in a session (2026-12-03, owner: "Fix all the problems the survey found", with the answers
    in docs/SEAMLESS-PLAN.md).** New module `solo_feel.rs`; every change has its own live switch, all on.
    - `solo_flasks`: the flask setup's two multiplayer checks (`0x140AFDB94`, `0x140AFDDAD`) answer "solo", so a
      guest keeps its full charges after a join, a death reload or a re-entry.
    - `cutscenes_kept`: the host's two "skip cutscenes" marks on a guest (`0x140598899` boss kill, `0x14059DED9`
      guest death) are not written.
    - `no_distance_limit`: the "too far from the host" warning and countdown (`0x1405AF2CE`) never start.
    - `full_runes`: the rune multiplier jumps past the co-op rate (`0x140653CB4`, the multiplier starts at 1.0), a
      guest's kill (`0x140652C34`) and boss (`0x140595B61`) runes take the solo path.
    - `own_progress`: the nearest-grace search and grace level (`0x1401CA0BB`, `0x1401C9A93`), Stakes of Marika
      (`0x1406094BC`, `0x14060994E`), visited regions (`0x14062BE87`), the world map's markers and place list
      (`0x1408881CB`, `0x1409C369D`) and the safe-ground position (`0x1404E61F8`) read the guest's own world.
    - `solo_items_spells`: the player count in the spell and item checks (`0x140690A50`, `0x14068F3C0`) reads 0;
      the area restriction getter (`0x1406F38A0`) answers "no restriction" (three patches; the fourth, on the
      `+0x2F` getter, never applied and was removed: item 90).
    - `guest_solo_state`: no phantom level-correction effect (`0x1404ABCBB`), behaviour scripts read "not a guest"
      (`0x140412DE6`); `gate_multiplay_state` answers "single player" on the guest (states 5/6 too).
    - `home_keeps_state`: at the load's draw plan (`0x140AFD940`) in the own world with `GameMan+0xB29` set (back
      from another's world), B29 = 0 and B59 = 1: the game neither restores the home record (empty after our
      instant join: the 0 HP death at home) nor refills; HP, FP, flasks and items stay as they were on leaving.
    - `door_fog_own_world`: events 90005501, 90005881, 90005883 get "own world" on a guest (the door's action, the
      fog walls); their instructions are logged once (door_watch).
    - `personal_flags`: after each flag world mode switch into another's world (modes 1, 3) on a guest, groups
      400/700/710/720 point at its own save again (`0x1405FADF0(flagman, group, own index)`, the index noted in
      mode 0, else 40 + group/10); those flags are no longer shared as story flags either way.
    - `guest_pass_time`: a guest's set-time request (`0x140644750`, dropped by the game on a guest) goes to the host
      in the lobby data (`usc_time` = "seq:h:m:s"); the host's game sets the time and syncs it to everyone.
    - `pickup_saves`: 0.5 s after an item-lot flag turns on in the own world, the save request without the 60 s
      limit (`0x14067B720(0)`). Every save written is logged (`0x14067CC40`).
    - `quiet_kept_session`: while stay-connected holds the session, the room-closed and bad-link message calls
      (`0x140CB37A8`, `0x140CB37DD`) do nothing; put back when it is disarmed.
    - `spirit_ashes`: the summon reads no session. A guest's item check refuses goods not marked for white
      phantoms (`0x14069003C`, the cmove dropped) and, belt and braces, the multiplayer gate (`0x14068F8AE`). In
      multiplay the spirit's leader is the session host (`0x1409FA7E0` at `0x1404C2A81`, `0x1404C37ED`,
      `0x1404C397D`, `0x1404C3B27`); answered "solo", it follows its own player. Outside the Colosseum a spirit is
      created only in its owner's game (create/delete packets and NetChrSync only under the arena check
      `0x1404B77F0`): the other player does not see it. Not changed: Furlcalling dismissing spirits on a host.
    - `spirit_sharing` (owner: "Try the spirit sharing idea too"): five callers of the arena check answer "yes":
      NetChrSync authority (`0x1404BC5AD`), create 0x4E sent (`0x1404BC6B4`), delete 0x4F sent on removal
      (`0x1404BBBF5`), 0x4E/0x4F read (`0x14050E48E`), dismissed when the owner dies (`0x1404B9694`). The check and its
      other nine callers (arena SpEffects, teams, arena spawn spot, AI targets) are unchanged. Packets go to every
      member, so both games send and read. The receiver spawns the copy with the normal spawn under the owner's id
      (none if the owner is not loaded); an owner that leaves is cleaned up by the game's per-owner check
      (`0x1404B94B0`). Known gap: a travel or death reload of the owner sends no delete (ghost until the owner stops
      resolving). Logs: every create sent / read and delete read (`0x140CA1030`, `0x1404B7D80`, `0x1404B7080`), and
      the net slot (`SessionManager+0x230`) at each session state change (a shared slot would collide handles).
    - Not changed (owner kept or not yet understood): enemy scaling, the guest's boss-fight record
      (`0x140255B05` / `0x14025875C`, readers unknown), event flag 2004[66], the co-op banners. Untested in game.

76. **Instant leave, Experiment A (2026-12-03, owner: "couldnt we run the same grace reload on leave like we do on
    the join?", "Yes, add it"; plan docs/INSTANT-LEAVE-PLAN.md).** New module `instant_leave.rs`, switch
    `instant_leave` (on). From instant_join's hook at InGameStep's update (game thread): two frames after the session
    is gone (SessionManager +0x0C and +0x10 both 0) in a Remote world (GameMan+0xBCA = 1), with no load requested
    (GameMan+0x10), no map exit (InGameStep+0x12A), no MoveMapStep load, the player alive, not riding, no boss fight
    or ceremony, the spot reachable in its own world (grace_watch) and the home type stash `[[0x143D75410]+4]` = 0:
    - the MoveMapStep constructor's Local branch: world type 0 (`0x14067C1B0`), roles 0 (`0x14067BCF0`,
      `0x14067BD90`), PlayerGameData+0xE5 = 0, phantom container off (`0x140247780(PGD+0x2B0)`), flag world mode 0
      (`0x1405D20C0`, `0x1405D0920`, `0x1405D0610`, `0x1405CEC10`), own NG+ (`0x140257DE0`), session goods out
      (`0x140257940`, `0x140257A50`);
    - the home character type: `0x1405F5A50(0)` (as the go-home's thunk), `0x140AFE540()`, then the live character
      (`0x1403F62F0(player, type)`, the type clamped as `0x14025F590` does);
    - the arrival marks cleared (`0x14067AB30`, `0x14067C150(0,0)`, `0x14067C150(1,0)`);
    - on a later frame instant_join's world reset (`0x1405F48C0`, as a rest at a grace) and world_load::bump (flags
      kept for home, the ledger, rebuilds act as after a load);
    - the Lua "OnLeave_Limit" (`0x14059E490`, the trip home ~5 s after the leave) is skipped once within 30 s.
    Events (static): a rest destroys End-on-rest instances, drains the pending list and restarts Restart-on-rest
    ones (`0x140589C30`, inside the world reset); Default events restart only with their block's unload + load
    (`0x140588290` / `0x140587D60`, common.emevd `0x140588730` / `0x140588200`). Of the 134 common events that end
    when they start outside the own world, 120 are Restart (back with the world reset at world type 0); 14 are Default
    (0, 50, 700-703, 900, 910, 945, 1400, 1401, 3040, 4612, 9930). After an instant join with no load since, those were
    started in the own world and are alive; after a load in the host's world common event 0 ended early (grace and
    tutorial items, respawn and warp handlers, NPC quest managers). Owner: the leave should work like the join (same
    place, nothing new to load), not only straight after a join. So when join_speed's load count differs from the
    instant join's (or there was none), a frame after the world reset the own events start again as at a load (switch
    `leave_events`): every loaded block's events unloaded and loaded (`0x140588290` / `0x140587D60(EvSys, &block)`,
    the pair open-world streaming runs in play) and the common events (`0x140588730` / `0x140588200(EvSys)`, EvSys
    `[0x143D6EC60]`), only with `0x14067A2E0()` false. Risk (static, medium-low for the common pair): one-shot effects
    of start-up events (weather, time) run again.
    Snapshots (static): the restorers (characters `0x14050D490`, assets `0x1406D5480` / `0x1406D5620`, area
    `0x140626C00`) run only inside the load and are not safe live; kept, the next load would put the own world back as
    at the join. Discarded right after the switch (world type 0), as the game's own Lua go-home `0x1405A89A0` does:
    `0x140592DA0()` and `0x1406799F0(0)`; slots 0/1 logged before and after (`0x14067B0F0` / `0x14067B190` /
    `0x14067B1D0`), with the event hold `0x14067A2E0()`. Left as the world reset leaves them until the next load:
    doors, lifts and breakables opened in the host's world. Untested in game.

77. **Shared spirits without ghosts (2026-12-03, owner: "Look into the known gap", "Add the gap fixes once the
    research is in").** New module `spirit_share.rs`, switch `spirit_cleanup` (on). Static analysis: every load
    tears the whole WorldChrMan down (`0x14050C560`, from the FieldArea destructor), freeing BuddyMan and its spirits
    without the per-spirit removal `0x1404BBB80` (its only callers are in BuddyMan's update), so no delete 0x4F left
    on a travel, warp, death reload or quit. The receiver removes copies only when no PlayerIns carries the owner's
    key (`0x1404B94B0`); a member's "warping" packet 0x65 does not touch BuddyMan. Worse, the receiver's spawn at a
    handle already taken returns the existing character (`0x1404932F0`), so a re-used handle re-initialised a ghost
    and filed it twice (a freed entry after one delete). Fixes:
    - the owner's spirit handles are noted every frame (BuddyMan `[WCM+0x1E538]+0x78`: a map from owner key
      `[[player+0x580]+8]` to a list of ChrIns, handle at ChrIns+8); at the teardown's entry a delete
      (`0x140CA1110(_, &handle)`) is sent for each, only with a session manager that has members;
    - at the create read (`0x1404B7D80(BuddyMan, packet)`): a character already at the packet's handle
      (`0x140508CD0(WCM, &handle)`) is deleted first (`0x1404B7080`, spirits only); if the handle still names a
      character, the create is dropped;
    - the creates this game sent (`0x140CA1030(_, &record)`, 0x48 bytes) are kept by handle; 3 s after another
      member's "finished a load" notice (show_players) the ones whose spirit is still alive are sent again.
    Untested in game.

78. **Seamless test 1 fixes (2026-12-03, two PCs, build 14; plan docs/TEST-1-FIX-PLAN.md, owner: "Yes build it").**
    - **Guest crash (ours):** `spirit_share::own_handles` read `[WCM+0x1E538]` before checking WCM; during the guest's
      death reload WCM is null and `0 + 0x1E538` passed the "below 0x10000" guard (crash at `unseamless_coop.dll+0x95691`).
      New `patch::field(obj, offset)` checks the object first; used there and in join_speed's readiness log.
    - **Per-player pickups** (switch `own_pickups`): map treasures are no longer copied to the other players (owner:
      "the guest picks it up, and the host can also pick it up"); the ledger still refuses a second copy for one
      character. **Quiet copies** (switch `quiet_items`): event rewards, NPC gifts and remembrances arrive with only the
      game's own item popup (no "you got yours / a copy" message).
    - **Death hold at the first step** (switch `death_hold`, boss_rules.rs). Static analysis: a death is noticed by
      the event watcher for event 4006 on entity 10000 (registered by `0x1405A9410`, once = 0), which calls the death
      sequence's first step `0x14059FB20(this, proxy, args)` on every poll while the player is dead; that step asks
      for the banner (`0x140595F50` -> `0x1407676A0` -> CSFeMan+0x3760) and starts the chain. Skipping it holds
      everything (no banner, no on-death event, no fade, no load); the death animation and the camera are not part of
      it. Owner: "id like the player death animation to play out for them still", "the you died shouldnt show for the
      new host game moves script. it should only show when someone touches a grace, or when the boss is defeated."
      Any death in a session while another player lives is held; spectating starts 4 s later. Normal release (the
      first step runs: YOU DIED, the usual respawn): a living player rests, the boss is defeated, every other player
      is down or gone, the session ends, 15 min. Quiet release (the late step `0x1405A9330` / `0x1405A8590` from
      here, the first step skipped until the load; no banner): this player's map block changed while held, i.e. the
      host's world moved on by script (test 1: the Grafted Scion's loss carried the dead guest to m18 and it stayed
      held). If the first step's watcher stops calling it after a normal release, it is run once from here (2 s).
      Without the first-step hook (prologue mismatch) the late boss hold (boss_rules, 2026-12-02) stays in use.
    - **Spectator HUD** (switch `spectate_hud`, spectate_hud.rs). Static analysis: the HUD update `0x140772F00` calls
      the gauge fill `0x140773DB0(hud, xmm1, r8)` (only caller), which copies the local player's gauges into the HUD
      copy (i32 +0x84, +0x88, +0x8C, +0x90 HP parts, +0x98 / +0xA4 FP, +0xAC / +0xB8 stamina); the view reads it right
      after. A post-hook overwrites them while spectating. The values come from the watched player's own game
      (progress kind 24, eight numbers, every 250 ms while another player in the session is dead); without a fresh
      message the watched character's data module here (`[[chr+0x190]]` +0x138...) is used. Equipment icons (filled by
      the same function from EquipGameData) are a later step.
    - Not changed: the host's quit crash `0xc0000374` (5th time; the dump shows the fail-fast in the game's own heap
      code on the main thread, our DLL not on that stack); the guest's fall at the Chapel after its crash (no log).
    Untested in game.

79. **Test 2 fixes (2026-12-03, two PCs, build 15; plan docs/TEST-2-FIX-PLAN.md, owner: "Build the fixes").**
    - **The host held the guest's death:** the death sequence's first step `0x14059FB20` also runs on the host when a
      guest dies. The hold now starts only when this game's own player is dead (HP 0); other calls go to the game.
      Other players' characters never get the death flag in this game (the host "spectated" the guest at HP 0), so
      "alive" is death flag off and HP above 0 (spectating, "everyone else down", the HUD's sender).
    - **Spectator HUD** (`spectate_hud`): a dead player's game asks (progress kind 26, once a second while dead); a
      game asked within 2 s sends its gauges (kind 24). Without a fresh message only HP comes from the watched
      character (this game holds no FP/stamina for other players: maximum 1); FP/stamina keep the last message's. The
      quick slots and equipment are built each frame from the player's own EquipGameData and inventory (`0x140775E40`
      per slot, inventory lookups), not plain ids: not overwritten; this build logs what this game holds for the
      watched player (equipment param ids, spells, quick slot indexes) once per target.
    - **A dead guest's reload goes to the host** (`reload_at_host`, respawn_target.rs). Static analysis: the guest's
      death step `0x1405A9330` sets slot 0's flag (`0x140595F30(proxy, 0)`, +0xB28) and the return target
      `0x140595BF0` takes the load's block from slot 0 (+0xB00, 0xFFFFFFFF after our instant join: test 2 loaded the
      save's own spot, the Chapel); the start position resolver `0x140AFE740` reads the slot of the world type
      (`0x14067B4E0` / `0x14067AA60` with world type 1: +0xB58, +0xB54, +0xB30, +0xB40). At the return target for that
      caller (grace_watch's hook, return rva 0x5A93C5), slots 0 and 1 get a living player's last safe spot (its replay
      recorder; progress kind 25, sent once a second while asked or another player is dead) and +0xB58 = 1; everyone
      dead: the host's last grace (+0xB60/+0xB5F/+0xB6C, slot flags cleared). A held guest's map move (quiet release)
      waits until a living player's spot in the new block has arrived.
    - **Doors** (`more_doors_own_world`): 90005620/90005621 (the Chapel doors 10001570/10001575), 90005632 (10001681),
      90005510, 90005512, 90005570 asked "is this my world" on the guest after the join and got no (alone: yes): no
      prompt. They get the single-player answer on a guest. door_watch's per-door counts start over when the session
      state changes.
    Untested in game.

80. **What moves the host moves the guest (2026-12-03, no test; plan docs/FOLLOW-HOST-PLAN.md, owner: "if it happens
    to the host, it happens to the guest ... can this be a broader fix rather than a targeted one").**
    - **Warps** (`follow_host_warps`, travel.rs): the warp-core hook already sent every living player's trip. A fast
      travel is the warp core called from WarpNextStage_Bonfire (`0x140596470`, return rva 0x596686, the only rva
      seen for trips in the logs so far) and keeps the follow prompt ("T"). Any other warp of the living host is sent
      as "A"; a living guest takes it 1.5 s later once no cutscene of its own plays, unless it loaded by itself
      meanwhile. A dead player is never offered a trip.
    - **Moves with no load** (`follow_host_moves`, follow_host.rs, progress kind 27): test 2's Scion loss played
      cutscenes 10010000 and 60430000 back to back with no load and no warp; the host stood in m18. Each game keeps its
      player's live place (`PlayerIns.current_block_id` + `block_position`, level-00 block, refreshed every frame by
      `0x14065B1B0`) while no cutscene plays and compares it 1.5 s after one ends with no load: over 40 m or another
      map (open-world tiles compared on one 256 m grid) is a move, sent "H|"/"G|" + the place. A living guest of a
      moved host that is still elsewhere once its own cutscene ended warps there through the home slots (both slots,
      +0xB28/+0xB58 = 1, +0xB5E/+0xB68 cleared, +0x14 through `0x14067BED0`, the stay-in-the-host's-world steps, the
      warp core): the resolver `0x140AFE740` reads the slot of the world type. Static only for a living player.
    - **Held deaths and trips** (`respawn_near_living`, boss_rules + follow_host): a trip or move drops the traveller's
      last place (respawn_target), the hold does not count it as gone for up to 60 s, and once its place in the new
      map arrives (the target block, any other map, or 15 s on) the dead player is released quietly (no YOU DIED).
      Kind 25 places use the live place when the replay recorder still reads another map.
    - **The host's death respawn** (same switch): at the return target for the host's death kick (`0x1405A89A0`,
      return rva 0x5A8CD5), after a held death and with no other player dead, both home slots get a living player's
      place (at most 3 s old) and both flags are set: the return target takes slot 0's block instead of the grace
      branch, and the resolver the own world's slot 0.
    Untested in game.

81. **Boss phases, the spectator's items, the quit crash (2026-12-03, no test; owner: "Yes build both", and on boss
    phases: "If the guest is dead while that happens, would our current rule make the guest alive again").**
    - **Boss phases:** boss_rules `fight_on()`: set while a boss bar shows (CSFeMan +0x5BF0) and through a cutscene that
      began within 15 s of it, dropped when this player dies (a lost fight: the Scion). Sent as a 10th field of every
      place (kinds 25, 27; 9 fields still read as "no fight"). A move inside a fight does not release a held death (the
      map-change release and follow_host's arrival) and does not warp a living guest.
    - **Spectator items** (`spectate_items`, spectate_items.rs, progress kind 28): each game sends its right/left
      weapon param ids (ChrAsm by arm style), selected spell (EquipMagicData) and quick item (the HUD's own builder
      `0x1407C6530(0x1407C6F70(), desc, selected + 0x16)`: id +0x4C, count +0x54, destroyed by `0x140245AB0`) once a
      second with its gauges. In the gauge post-hook while spectating, each slot gets a descriptor from
      `0x140848B70(desc, &id, count, &0)` (spell: id & 0xFFFFFFF | 0x40000000) or the empty `0x14076F470`, formatted by
      `0x140775E40(hud + slot, [hud + select], 1, desc, FP, PGD)` and destroyed: quick +0x2C0/+0x4E68, spell
      +0xD0/+0x4E69, right +0x4B0/+0x4E6A, left +0x600/+0x4E6D; +0x141 cleared; the "next" icons (+0x408, +0x458,
      +0x218, +0x268) hidden. No message: weapons from the watched character's ChrAsm (packet 0x0C keeps it), the rest
      empty. Another player's spells, quick items and pouch never reach this game (no packet writes them).
    - **No flicker** (owner: "Look into the flicker case and make sure can't happen"; replaces the post-hook format
      above): the formatter `0x140775E40` has 8 callers, all in the HUD step (each slot with an item / empty), and keeps
      no state (it rewrites the slot and returns at `0x14077607B`). spectate_hud's hook now runs the step inside
      `spectate_items::around_hud_step`: the four descriptors are built before the step; a jmp-back hook at the
      formatter's entry (19 stolen bytes: pushes and `sub rsp,0x80`), only on that thread inside that step and only for
      rcx = hud + one of the four slots, puts our descriptor in r9, 1 in r8 and the watched FP in the fifth argument
      (entry rsp+0x28). Each slot is formatted once per frame; the descriptors are destroyed after the step (Drop). The
      +0x141 and "next" bytes are still written after the step (plain bytes; the HUD's readers run later in the same
      frame on the same thread). What is shown is kept per watched character (`Shown`): the game picked for a
      character stays picked while it sends (a weapon switch reaching the message and the game's copy at different
      times never swaps it), a late message or missed read keeps the last items, the FP is kept. Items are sent at once
      when they change (at most 4 a second). boss_rules `spectating()` keeps its last answer when its lock is busy.
      Tests the_watched_players_game_stays_picked_through_a_weapon_switch, a_slot_never_falls_back_once_items_were_shown.
    - **Only on change** (owner: "why not once when they die, and whenever the host switches the item it should
      update"): the HUD step has no "changed?" check (its only early exits are a missing player), so the slots are
      rewritten from this player's own items every frame; the per-frame hand-off stays, as a pointer swap. Everything
      else is per change. Sender: the formatter hook, outside spectating, reads the game's own descriptor of each slot
      (+0x4C id, +0x54 count; weapons come from builder `0x140848EC0`, the spell from `0x140848B70` with
      id | 0x40000000) and sends the four pairs (kind 28, now 8 numbers) once when a watch begins and then only when
      one changes; no HUD capture for 2 s: the equipment read once a second. The side channel is Steam reliable
      (ordered; the peer also re-sends each progress 4 times, deduplicated), so nothing is repeated while unchanged.
      Spectator: the four descriptors are built once per change of items or watched character and kept (destroyed on
      a change or when spectating ends); a frame with no new message touches no lock. Gauges: sent when changed (at
      most every 0.25 s) and at least once a second (HP/FP/stamina change constantly in a fight; FRESH 1.5 s).
    - **Quit crash** (`quit_no_crash`, solo_feel.rs): five host dumps (Nov 30 to Dec 2): the main thread after WinMain,
      in the runtime's finalizer pass, the file-device manager finalizer `0x141F4CE50` (registered at `0x141F4D542`)
      -> `0x141F4A370` destroying its still-owned devices (`DLEncryptedBinderLightFileDevice`), one of them from a game
      heap already destroyed: the free reaches the CRT with garbage (0xc0000374). The owned-device loop's `jne` at
      `0x141F4A3A8` (landmark `48 83 EB 40 80 7B 38 01 75 2F 4C 8B 73 30 4D 85 F6`, unique) becomes `jmp`: those devices
      are left to the process end. Root cause (which archive stays mounted) not found: the dumps hold no heap memory.
    Untested in game.
82. **Following the host: a guest's own script warp, facing after a move (2026-12-03, no test; owner: "Work on 4 and
    5. In the future if you are aware of the risks, do further research on it and make it unrisky and seamless").**
    - **A guest's own script warp:** EMEVD WarpPlayer (case `0x14056DDB2`, call `0x14056DE04` -> `0x1405F8DD0` ->
      warp core `0x1405F8E70`) has no multiplayer check, so a guest's copy of a script can warp it too. The side
      channel is ordered, so every flag the host set before its warp is applied on the guest before the trip arrives.
      flag_sync `since_flag_from(from)` (LAST_APPLIED per sender): a trip within SCRIPT_LINK 15 s of a flag from the
      host waits AUTO_DELAY_SCRIPTED 5 s instead of 1.5 s (travel `follow_wait`); the guest's own load or move in that
      time still cancels the follow. `second_load_check`: a warp of this game into the map it followed the host to,
      within SECOND_LOAD_WINDOW 60 s, is logged as "a second load". Not stopped in the warp function (a new untested
      change for a case the research says does not happen). Test a_trip_right_after_the_hosts_flags_waits_for_this_
      games_own_script.
    - **Facing after a move:** follow_host's moved spot paired the live position with the recorder's facing (possibly
      from before a move in the same tile). Now the live y angle (`0x1403EEBF0`, PlayerIns +0x6CC) in the recorder's own
      (0, y, 0) form (`0x1404E5730`).
    - Plan for rule 2's world changes (Erdtree, Ashen Capital, Sealing Tree): docs/WORLD-CHANGES-PLAN.md (not built).
    Untested in game.
83. **World changes done together (2026-12-03, no test; plan docs/WORLD-CHANGES-PLAN.md, owner: "Yes build it he
    plan"; live switch `world_changes`, on).** Static, from common.emevd: 901/902 burn the Erdtree (110, warp to Farum
    Azula), 900 turns Leyndell to ash after 9116 (300, 301, 302 off, 71100-71110 off, 118, warp to m11_05), the Sealing
    Tree sets 20010196 then 330 (Enir-Ilim); all run only in the player's own world. The host can do them with a guest
    there: the "not in multiplayer" test (`0x1405806A0`) already reads single player on the host.
    - **Host-only grace map:** in another's world a guest's map pin test `CS::WorldMapWarpPinData::IsOpen` (`0x14088D210`,
      vtable `0x142ADD398` +0x68, rcx = pin, row [pin+0x240], eventflagId [row+4]; 13-byte retn hook) answers closed for
      a grace lit only in its own world (not in the host's last bits, not lit there this session). No flag data
      changes (a save made there cannot lose the guest's own graces).
    - **Grace-offs:** a grace an event script (tag kind 2) turns off in the world owner's game, settled, is sent (kind
      29); a guest turns it off (overlay buffer, mirrored into its own save), clears it from the host's bits and queues
      `-id`.
    - **Eras:** a grace lit on a guest in another's world is queued; the home write lights a queued grace only if its
      map's era matches that world (m13_00: 110, m11_05: 300, m20_01: 330, 71100-71110: 300 off), else it writes it off
      and logs "era graces held back". grace_watch's lit-at-home reads the queue first, then its snapshot (which now
      keeps 110/300/330), with the same era test.
    - **Home write in the load:** a retn hook on the group-index rebuild `0x1405D0610` (18-byte prologue; callers only
      `0x140AF490B` own world and `0x140AF49DF` join, in MoveMapStep `0x140AF40A0`) writes the queue when it returns to
      `0x140AF4910`, after `0x1405D20C0(fm, 0)` and `0x1405D0920`; the map's event scripts start later, so 900 ends at
      118, 901 at 110. The after-load write stays for what the store did not take. instant_leave refuses while a
      world-change flag (110, 111, 112, 118, 300, 301, 330, 9116, 20010196, 1054539200/201/205/206) is queued.
    - **Per-character queue:** lines `name|id` / `name|-id`; other characters' lines stay; unnamed (older) lines go to
      whoever comes home first.
    - **Trip home:** its own last grace only if still lit at home; else the lit grace nearest to it in the same area
      (Leyndell and Ashen Leyndell share coordinates).
    Tests each_world_era_map_needs_its_own_change, the_queue_belongs_to_its_character_and_the_last_state_wins,
    a_waiting_world_change_refuses_the_leave_in_place. Untested in game.
84. **World changes applied when they happen, no backup file (2026-12-03, no test; owner: "It should apply them to the
    guest world when it happens like the host", "Yes build it. I ideally would not like a crash backup").** Replaces
    item 83's queue. A guest writes each own-world flag (story steps, map-block states, item flags, quest flags off,
    remembrances) into its own world when it changes. This uses the game's home-world setter `0x1405D3600(flagman,
    &id, state, &tag)` (21-byte prologue): `0x1405D5380` own? / `0x1405D5690` point at the own block (main array
    `[flagman+0x28]` index from `0x1405D4B90` / `0x1405D4CC0`, or the `+0x188` tile buffer, asserting on a missing
    tile) / normal setter `0x1405D3410` / `0x1405D5890` point back. Each write is read back with `0x1405D2660(flagman,
    &id)` (19-byte prologue).
    - Grace groups 60-89 are excluded: the setter would point grace_map's overlay away.
    - Era graces are checked on the next frame with the home getter's 110/300/330. One that does not match is cleared
      in the own save only through the overlay (`grace_map::set_own`, which overlays a group if needed), and lit again
      if a later world change brings its era.
    - Lit-at-home reads the own bits (`grace_map::own_value`).
    - instant_leave refuses after a world-change flag was written this session (in memory).
    - `pending-world-flags.txt` is no longer written; an old one is drained in the next home load.
    Test only_the_other_worlds_flags_are_written_home_and_world_changes_are_known. Untested in game; the autosave
    carrying the own array is inferred.
85. **Main-story flags host -> guest only (2026-12-03, no test; risk P4; owner: "For #3, do your fix"; live switch
    `story_choices`, on).** Group 0 (ids 0-999: the Frenzied Flame 108/109, Melina 111/112, Ranni 114, the world
    changes 110/300/330, the ending requests) is the main story's own state. A guest that sets one in the host's world
    (a choice it made there) no longer reports it: it is written into its own world only (`home_write`, same gates as
    any own-world change). A host ignores KIND_STORY / KIND_STORY_OFF under 1000 from a guest (an older build). The
    host's own changes still reach a guest that is there at that moment (no late-join catch-up, owner's rule). The NPC
    quests' choices (Ranni's ring, Dung Eater, Volcano Manor) sit in the NPC blocks 3100-4999, already held by the
    same-step rule. Test a_host_never_takes_a_main_story_flag_from_a_guest.
86. **Review of the untested builds, fixes (2026-12-03, no test; owner: "Complete #6").** A read-only review of
    builds 16-18 found 11 problems; fixed:
    - **Live switch defaults were two places off their names** (since this build's new switches): instant_join,
      ride_in_session, hide_coop_messages and guest_rune_drop would have started off, quick_old_map_release (the
      crash suspect), force_players_active, quick_tex_wait and reentry_reads_arrivals on. The defaults are now written
      by name. Test only_the_switches_that_say_they_start_off_are_off.
    - **Grafted Scion** (test 2's log: the loss cutscene came only after the hold let go): the world owner's death in
      a scripted loss (map m10_01_00_00) is never held. A held player there waits 60 s, not 3 s, for the host's
      scripted move, then respawns beside it.
    - **A held death's "map changed" release:**
      - open-world tiles of one grid are one map;
      - the release waits inside the living player's boss fight on the host too.
    - **A grace lit in the host's world during the session** (the host's, or another guest's) joins grace_map's copy
      of the host's graces, so the map offers it even when the guest had it already.
    - **instant_leave:**
      - a Done stage expires (30 s or a load);
      - STAGE is unlocked around the world reset and the event restart.
    - **spectate_items:** a new watch forgets the last items sent.
    - **follow_host:** a trip's arrival compares places on the open-world grid. Its moves split by switch: the held
      death's follow needs `respawn_near_living`, the living guest's warp `follow_host_moves`.
    - **boss_rules:** the first step's "ran" mark is set only by this game's own death.
    - **grace_watch's nearest lit grace:** only graces in one coordinate frame (open-world tiles on one grid, Leyndell
      with Ashen Leyndell, every other map alone). Test graces_are_compared_only_in_a_shared_coordinate_frame.
    - **A hand-in was copied as a gift** (talk command 52 with a negative amount: the partner gained the handed-in
      item; found by the hand-in research). Only gifts are copied now.
87. **Nothing blocked because it's multiplayer (2026-12-03, no test; owner: "No item should be blocked ... make sure
    nothing will be blocked because it's multiplayer"; static, scratchpad mp-blocks.md).**
    - **Already handled:** SpEffect 4271, the MultiplayState conditions, the items' multiplayer / phantom / player-count
      / area checks, flasks, phantom level, Torrent, spirit ashes and Mimic Tear, Physick, the grace menu, warps,
      Memory of Grace.
    - **Built** (four new live switches, on):
      - `guest_great_runes`: the Great Rune apply's "host-like player" test (call at `0x1404A73EA`) answers yes. The
        death handler's test (`0x14068F0A8`) does too, so a death ends the rune as in solo.
      - `guest_item_events`: events 920, 922 (Pureblood Knight's Medal) and 930 (lift medallions) get the solo
        answer to "is this my world" on a guest (solo_feel's own-world event list).
      - `guest_drops`: the item-lot filter `0x140D3F660(row, &chr type)` is asked for type 0 on a guest in another's
        world, so its enemy drops and treasure rolls roll as at home (each game its own).
      - `guest_spells`: every MagicParam row with `enable_live` gets `enable_white`, in memory, once the params load.
      - Log only: CSPlayerMenuCtrl +0x68 (`0x1407C2700`), which entry it greys out is unknown; each caller and
        answer in a session is logged once.
    - **Not built:**
      - NPC summon signs (`0x1409FC780`, lobby 3/6): that is pseudo-multiplayer with two players (item 59, owner's
        rule 6), a feature of its own.
      - Online-only items (Furlcalling Finger Remedy, Finger Severer, cipher rings) do nothing offline, alone too.
    - **Phantom rules (#5):** nothing else limits the guest. Still seen, judged harmless:
      - SpEffect 106 skipped at a guest's load (meaning unknown);
      - enemy HP scaling (owner: "Scale for COOP");
      - own-world bookkeeping events (1460-1462, 1750, 1752, 3050/3051, 6800, 6901, 6906) skip on the guest and run
        at home.
    - **Risks:**
      - a guest's treasure rolls now show map treasure to it; unique items stay deduplicated by items_both's ledger;
      - the medal's and the lifts' warps move only the guest (like its own trip).

88. **NPC steps and hand-ins together (2026-12-03, no test; owner: "Yes please" to docs/NPC-STEPS-AND-HANDINS-PLAN.md;
    static, scratchpad npc-state-groups.md, handin-items.md).** Two new live switches, on.
    - **`npc_steps`** (flag_sync/npc_steps.rs): a step = a group turned off, then one flag of it on.
      - Caught three ways: the event scripts' batch setter (its two calls into the setter, return `0x14056D339` with the
        last id in r12d and `0x14056D3FC` with it in r13d; the calls and the loop compares are byte-checked, else
        only the other two ways); offs of one NPC block (20 flags) or of 100 map / story flags in the same or the last
        frame as the "on"; a lone "on" in a known NPC group whose other flags are all off (the step from "none").
      - Offs wait up to two frames for their "on"; offs no step takes are shared as before (story flags), map-block
        offs only inside a step. A map-block step waits for its flag's 20 s settle, like the flag did.
      - Sent as one message (kind 14: "name|mode|lo|hi|old,..."). Applied whole: NPC blocks 3100-4999 only at the
        same step (the flags on in the group equal the ones the sender left), others cleared the way the script
        cleared them, then set. Held when this game's scripts changed a flag of it in the last 90 s (the game's own
        network sync does not count: it writes a host's NPC step on a guest just before our message).
      - A guest's own world: the same, read and written with the home getter / setter (an NPC block only at the same
        step in its own world).
      - 117 known groups (numbers only) plus groups learned from live batches (`npc-groups.txt`).
    - **`handins_together`** (flag_sync/handins.rs): the inventory count `0x14024C1B0` is hooked (prologue checked, and
      the talk condition's call at `0x140EA5420` must still call it); only the talk call (return `0x140EA5425`) is
      changed.
      - Each game sends its count of each hand-in item and its step at the item's NPC (the block's flags 0-17 in its
        own world) every 6 s and on a change (kind 30).
      - The talk check sees the smallest count of the games at the same step (fresh within 20 s); a notice when that
        is 0.
      - A hand-in (talk command 52, quantity < 0) is sent (kind 31); every game at the step the talker was at takes the
        same number, at most what it holds, with the game's own give and a negative quantity.
      - Items: Rya's Necklace, the Academy Glintstone Keys, Deathroot, the Seedbed Curse, plus every hand-in seen
        (solo too: its NPC is the next talk flag of an NPC block within 2 s; `handin-items.txt`), plus the ones
        another game announces.
    - **Risks:**
      - the batch registers and the "same frame" grouping are static readings: the first test logs every step and
        every hand-in check;
      - a step's NPC flags that differ only in a flag outside the group (a "talked once" flag) still count as the same
        step for steps, but not for hand-ins (the whole 18-flag block is compared there): such a hand-in goes alone;
      - lone NPC flags outside a known group are shared as before (no same-step rule).
89. **Test 3 fixes: doors, levers and graces for the guest in every area (2026-12-04, no test; owner: "I do not want
    to run into this issue in future areas of the game. Look into the underlying problem and fix it please").**
    Findings and design: docs/TEST-3-FIX-PLAN.md; sheet docs/SEAMLESS-TEST-4.md.
    - The old own-world queue `pending-world-flags.txt` (builds before 12-03, lines without a character name) put 26
      flags into a brand-new guest character (a door open on the guest only). It is now renamed
      `pending-world-flags.retired.txt` on sight and never written into a character.
    - **`guest_interactions`** (solo_feel `interactive_event`, solo_rules `log_map_owner`): on a guest, any event
      script with an action button in an area (3[24]), an ObjAct use (5[2]) or an ObjAct state (2005[5]/[6]/[14]),
      and no boss authority instruction (2009[6], 2004[28]), answers "my own world" and "may update this map" as in
      solo. Read from the script's instructions once per event id (`door_watch::instruction_ids`), so it covers
      every area.
    - **`grace_list_repair`** (solo_rules, around `check_condition` `0x1405AB070`): a grace that reads lit (the host's
      overlay) but is at level 0 in this game's own list (`0x1401C9B50`) gets the game's own lighting path for one
      call (touch request `0x143D61EB0` set to it, then restored), once per grace per load, era-checked on a guest.
    - **`guest_boss_fog_first`** (solo_feel `boss_fog_own_world`; owner: "Guests should also be able to go through boss
      fog walls first"): on a guest, the boss fog script 9005800 answers "own world" to its 3[26] conditions and to
      the gotos before the walk (instructions 15, 22; `door_watch::current_index` reads `[event+0xD0]`, the 1003
      handler's r15 = r8 = the event). After the walk (43) the true answer skips the boss room entry and the network
      authority; the guest sets the networked "traversed" flag X12 like a summon, the boss starts and the host follows
      through its own prompt (its entry takes the authority). Shape-checked once; argument meanings from the Souls
      Modding wiki's commented 9005800.
    - **`guest_world_drawing`** (solo_feel `drawing_event`): on a guest, a script that only reads the world and only
      shows or hides assets and effects (the white walls that keep a summon in the host's area, e.g. 90005621)
      answers "own world". Every script that asks "is this my world" is dumped once per id on both games
      (`DUMP_MAX` 600) to find the Stranded Graveyard wall's script.
    - **Risks:** the interaction rule is a static reading of which instructions mean "the player's own hands"; the
      first test logs every script it answers for. Not done: flag_sync's 90-second rule and door-script resets,
      per-character files keyed by name.

90. **Hook collisions, the patch that never applied, silent no-ops (2026-12-04, built, NOT run in game; spec
    docs/plans/2026-12-04/04-hooks-and-patches.md, from the build-16 host and guest logs).**
    - **Two hooks on the session's `Fail(code)` `0x1423FF8B0`.** `session_probe` installed a "wait handler" tracer
      and a fail tracer on the same address, neither byte-checked. The second install decodes the first hook's jump
      as code: it either fails (the build-16 guest: `failed to hook session-fail: Disassemble`) or rebuilds the
      jump so that it lands in its own trampoline, and the first call of `Fail` never returns (the build-16 host
      ran in that state). Now one hook, label `session-wait`, guarded by `SESSION_FAIL_PROLOGUE` (the 16 bytes a
      hook moves), log-only (`on_fail_call`: the session and a new code, then the SESSION-FAIL line). The swallow
      of `Fail` (the stand-in session, its counters, the 600 cap) is removed: no log ever showed it running, and
      the join-check step `0x142402A70` would have re-run every frame under it. `join_swallow_fail` keeps only the
      leave-by-id swap at `0x1423FA4A0`.
    - **One hook in the helper `0x1423FEF10`.** The hook at `0x1423FEF74` overlapped the one at `0x1423FEF7C` and
      worked only in one install order. It is gone; the verdict hook is guarded by the whole 18-byte window it
      moves (`GATE4_VMETHOD_PROLOGUE`, both rel32 values recomputed in a unit test) and reads the live vmethod
      target itself from the session the helper keeps in `rdi` (`vmethod_target`: `[[session+0x58]]`, slot +8).
    - **Shared sites, one owner each.** `0x1409FC780` / `0x1409FC150` (session_probe's `move-arm` / `move-run`,
      pseudo_multi's ceremony start / cleanup): with `gameplay.solo_rules` on pseudo_multi hooks them and passes
      each call to `session_probe::on_move_arm` / `on_move_run` (only once the stall-B trace is installed); with
      it off session_probe hooks them after a check with pseudo_multi's two guards. The save entry `0x14067CC40`:
      grace_watch's hook also calls `solo_feel::save_entry` (the save log); solo_feel's own hook is gone.
    - **`suppress_leave` checks before it writes.** The three bytes at the host-validity gate `0x140DE5B80` go in
      only over `HOST_VALIDITY_GATE_PROLOGUE`; a mismatch logs `host-validity gate NOT forced ...` and writes
      nothing.
    - **The `+0x2F` area getter patch is removed, not repaired.** Its landmark began inside the 8-byte address in
      the padding at `0x1406F38A8`, which the loader relocates: it matched in the file and never in a running game
      (`check-source.cjs`: `retired 'areas: +0x2F getter': one match at 0x1406f38ac, fixed bytes on a relocated
      address: yes`). Static: the getter `0x1406F38B0` has one caller, the predicate `0x1409FAB60`, which is true
      for two or more players anyway (`[PMI+0x20]`, the roster count written at `0x1409FE006`); alone it would
      only change whether goods 150 may be used (`0x14068F4B4`) and a `PlayerGameData+0xDF` cancel / refund path
      (`0x140C98C00`, `0x1409FAC10`). A boot line records the padding in a running game:
      `solo_feel: the address in the padding at 0x1406f38a8 reads ... relocated: yes|no`.
    - **Relocation rule for landmarks and guards.** `scripts/port/pe.cjs` reads the base relocation table
      (`relocs()`, `relocatedAt()`; 455004 slots in 2.7.2.0); `check-source.cjs` fails a `*_PROLOGUE` byte or a
      fixed pattern byte that lies on bytes +2..+5 of a relocated address, and prints `relocations` and `retired`.
      Every guard and pattern of this build passes.
    - **`quick_net_tick` takes effect for the first time, and only in a settled session** (net_watch.rs; item 73
      has the chain and the rule). `net_manager` walks the session's own singleton without the bring-up state;
      the walk is silent before Host / Client, and names the missing link once (`net: ... not reachable: the
      chain stops at <link> (...)`). The settle clock restarts at every world reset this mod runs
      (`instant_join::rest` -> `net_watch::world_reset_seen`). When the session ends while the period is 8, a
      manager inside the game image gets 33 back (vtable and value checked); one outside the image is never
      touched after its session. `show_players::others_here` and `instant_join::busy` feed the rule. A line after
      60 s with two players and no 8 ms names the reason.
      Review fixes of the same day: on a host a guest's join counts as running from the roster's growth to the
      world reset the host runs for it (`joins_open`; given up after `NET_JOIN_WAIT` = the guest's block wait
      + 5 s, with a line), because the block wait is as long as the settle time; the put-back line says which
      case held (`put_back_case`: 33 written / not in the image / another vtable / `already sleeps N ms`, the
      game wrote its own value back first) and says `the session's chain is no longer reachable` when the walk
      fails while the lobby stands; the `now sleeps` lines and the session's other lines each have 40 lines per
      10 minutes (`Lines`) instead of one cap of 40 per process, which about 20 loads would have used up.
    - **Owner table at an instant join.** An instant join runs no load, so the load-time ask never ran for it.
      `solo_rules::owners_after_instant_join` (from `instant_join::frame`, before the world reset) logs the
      guest's owner counts and asks the host (`Progress` 17 with id 1) only when the table is missing or has
      blocks with no owner; the host logs the reason `the guest's instant join found no usable owner table`. Live
      switch **`ask_owners_at_join`** (on). No new game call: the answer is the existing byte-checked
      `0x140C96A20`.
    - Switches: `ask_owners_at_join` (new, on), `quick_net_tick` (existing, new text); defaults stamp
      `2026-12-04d`. Nothing here is shown to a player: every new line is a log line.
    - **Not done / unknown:** how 8 ms feels in play; whether the other player's character is always in this
      game's player set while both stand in the world (the settled rule needs it); whether the guest's thread
      manager is the same static object in every session; the hook registry (the session spec adds it).
91. **Repeatable sessions and the session items (2026-12-04, built, NOT run in game; spec
    docs/plans/2026-12-04/01-session-reopen-and-items.md).** Until now one game start gave one session: the host's
    create driver fired once, the guest's join driver stopped after its first Client or after any F10, and a second
    try did nothing, silently. `G` = CSSessionManager (`[0x143D81560]`), `C` = the network container `[G+0x60]`,
    `NS` = the session registry `C+0x710`.
    - **Static findings (2.7.2.0) the build rests on.** A host's leave: `leave_session` `0x140CB1560` writes lobby
      state 7 and queues the leave by handle into `G+0x2C`; the update task `0x140CB2B40` polls it and runs the
      reset `0x140CB69B0` (lobby 0, the registry closed by handle, `G+8 = 0`). The registry update `0x1423FABA0`
      removes a session whose `+0x3D0 == 0` and `+0x3CC == 5`: swapped with the last slot, count down, destructor,
      freed through `[C+0x48]`. The registry array is the game's inline one (`NS+0x28`, 16 slots) once the registry
      init `0x1423FA1F0` ran. The holder `[C+0x708]` (constructor `0x1423FB130`, vtable `0x1431FE7E0` =
      `SocketManagerHolder@DLNR3D` by RTTI, a count at `+8`, the wrapped connection at `+0x10`) is written only by
      the container's constructor, the establish handler `0x1423F67D0` and the cleanup `0x1423F6EE0`; a session end
      does not touch it, each session adds a reference and drops it in its destructor. A new session's init helper
      `0x1423FEF10` calls the veto `0x1423F82E0` (bit 2 of `C+0x7C0`, then a Steam call) and builds from
      `[C+0x708]` with no null check: a later create needs no lever while the container is established, and must
      never run with a null holder. The create inner `0x140CB4DA0` does not refuse lobby 7; the join inner
      `0x140CB52A0` answers true without acting in lobby 4 / 6 or during a ceremony, false in lobby 1 / 3 or with
      `G+8` or `G+0x1A` set. A false wrapper return leaves lobby 5 (join) or 2 (create) and nothing moves those
      back to 0; the reset `0x140CB69B0(G, flag)` is what the update task itself calls with flag 1 after a failed
      create poll (`0x140CB2CFD`) or join poll (`0x140CB2EE3`). `G+0x1C4` is -1.0 from the constructor
      (`0x140CAEA52`) and is armed only for the end code `0x81040007` (`0x140CB302C`). The message call
      `0x1408122D0` returns the queue's answer in `al`, and 0 when the menu manager does not exist. Live, 24 host
      leave requests: the host's session object read `+0x3C8 == G+8` and `+0x3CC == 2` each time.
    - **Boot check and hook registry (`session_probe.rs`, no switch).** First thing in `install_hooks`, before any
      hook of any module: the image base and size, then the entries the mod calls by address are compared:
      create wrapper `0x140CB0210`, join wrapper `0x140CB1470`, the reset `0x140CB69B0`
      (`SESSION_RESET_PROLOGUE`, read off the executable with `peek.cjs`), and the leave entry `0x140CB1560`
      (`stay_connected::check_leave_entry`, so the answer no longer depends on `gameplay.stay_connected` or on who
      hooked the entry first). A driver never calls an entry that did not read as charted. `place_jmp_back_hook`
      refuses an address this module already hooked, a relative jump out of the game image and the hook library's
      own absolute jump (`hook refused — <name> at <addr>: already hooked | entry is a jump out of the game`);
      no address it is given today is given twice (every install call of the file was listed and compared), so
      nothing that worked is refused. What was left of `join_swallow_fail` (the
      leave-by-id swap at `0x1423FA4A0`) is gone: the key still parses and logs `join_swallow_fail is retired
      (ignored)`.
    - **Host: the create driver makes a session again (`session_repeat`).** `create_step` is a pure function over
      a frame's readings; `on_frame_repeat` carries its answer out. Create #1 runs the path of before (in game,
      active player, link or solo start, 90-frame settle, lobby None, the same call block), plus the wrapper's
      byte check and "the world is not closed". After a session ended the driver drains until `session_gone`
      holds (lobby, protocol, `G+8`, the three requests, the deferred leave byte, players and the registry count
      all 0; warned at 600 frames, stopped at 1800), then a later create needs every gate for 90 frames in a row:
      not closed, linked or solo, the old session gone, no load / death / boss / cutscene / NPC fight / ending
      request / riding (`create_quiet`), and the container established (holder with the right vtable, a count of
      1 or more, bit 2 of `C+0x7C0`); anything else stops it (`rehost — stopped: ...`), as do three creates that
      returned false or three sessions in a row that ended by themselves (both cleared by Open World). A create
      whose wrapper returned false is reset with the game's own `0x140CB69B0(G, 1)` (only with nothing of a
      session left) and tried again 600 frames later. The published lobby id is found through the registry (the
      entry whose handle is `G+8`, state 2), and withdrawn when the session ends (`usc_game=0`, an empty
      `usc_dest`).
    - **Host keeps its session and its lobby (`host_keeps_session`).** With stay_connected armed, a host alone
      after its guest left is no longer ended after 3 s (`solo_rules: the host is alone ... (session kept)`): the
      same guest walks back in with no new create. The side channel keeps its password lobby too: `run_session`
      returns `PeerLeft` when the partner is gone from the lobby (three checks, a second apart) and from the game
      session, and `run_discovery` waits for the next partner in the same lobby. `rests_step` makes "no guest's
      rest count" a new baseline, so the next guest's lower count resets nothing.
    - **Guest: a join per request (`session_repeat`).** `coop::join` makes a request (`request_join`, tagged with
      the side-channel generation); `join_step` is the pure decision. Request 1 keeps the gates of before plus the
      inner join's own tests (lobby 0, `G+8`, `G+0x1A`, no ceremony); after the first Client a join also needs
      `session_gone` and this game settled at home for 60 frames (world type, no load, the in-place return idle,
      `G+0x1C`, `G+0x1D`, the countdown). The holder gate: null before the first lever passes (the first join
      lands it), null after it blocks always, another reading is printed before the first Client and blocks after
      it; nothing is ever written to the holder or its count. Two attempts per request, 3 s apart, always with the
      host game's lobby id (the host-SteamID fallback after 30 s is gone); a failed attempt is reset as on the
      host. A request made while a join is in flight adopts it; any frame with lobby Client puts the driver in
      `InSession`; what the host published is believed only in the generation that read it (`steam::FROM_HOST`).
      `join_type_fix` no longer needs the join type to read 0 and writes each of its two values only when it
      differs.
    - **The leave (`features/session_actions.rs`).** `leave_session_now(why)` ("F10", "item", "ending", "host
      alone"): a host's leave closes its world (not "host alone"), a guest's cancels its request; the game call is
      made in lobby Host / Client, **held** in lobby 1 / 4 (where `leave_session` only sets the deferred byte that
      stay_connected's site B drops) and issued once the session is up, and refused when the leave entry did not
      read as charted. The partner is told why by one goodbye on the side channel (`Progress` kind 40: left / host
      closed / quit), sent by the driver thread on its way out; a goodbye never starts anything, it only picks a
      sentence. A re-linked peer with a new nonce gets fresh sequence gates (`unseamless-core` `peer.rs`).
    - **What the player sees (`session_flow.rs`, `session_flow`).** The role is the config's (`auto_session`); the
      view is a pure function of facts read each frame (host: Closed / CannotOpen / Opening / Open / WithGuest;
      guest: Home / Searching / Joining / InWorld / Returning) plus one stored fact, the closed world. Each change
      is logged (`session_flow: host Opening -> Open`) and said on the game's message line through
      `coop_messages::show`, which now needs only its own two byte checks, returns whether the queue took the
      message and is tried again for 10 s. The items' names follow the view; the wrong item says why it does
      nothing; the connect key does what the own item does while out of a session (the host opens a closed world,
      the guest joins). A closed world stays closed until Open World / the connect key or a restart; an ending
      request on the host closes it. A host that finds its password lobby still listed waits up to 8 s before it
      gives up, and blanks `usc_pw` before it leaves a lobby. The direct item give `0x1405EBC80` is compared
      before flag_sync hooks it (`session_items: the direct item give ... does not read as expected; the items are
      not given`), and the stamped rows' use bytes are logged.
    - Switches (new, on): `session_repeat`, `host_keeps_session`, `session_flow`; defaults stamp `2026-12-04e`.
      With `session_repeat` off each changed function runs the body of before. Not behind a switch: the boot byte
      checks, the hook registry, the retired swallow, the nonce reset, `show`'s answer, `rests_step`.
    - **Second look (2026-12-05, built, NOT run in game).** (a) A host ends a link only when the partner is
      gone from the lobby (three checks), out of the game session **and** silent on the side channel for 3 s
      (`coop::absence`); a link that still answers is kept (`coop: the partner is not in our lobby's member
      list but its link still answers; link kept`). Build 17 never ended a link on lobby membership. (b) A held
      leave is issued one frame after the session is first read up (`held_leave_for(.., seen_up)`):
      `leave_session` writes lobby OnLeave at once for Host / Client and ran before every other module, so the
      join driver never saw that Client session (no session counted, the join logged as a failed attempt, none
      of the gates of a later join) and no end was stamped. (c) A join request that was linked ends 60 s
      after its first link also when the link went silent since (`wanted_step`); it waited for ever, in a view
      where the connect key does nothing.
    - **Not done / unknown (the spec's one-run proof settles each):** a second create and a second join in one
      process have never run in a game, nor has an item been used in any log; whether the guest's registry slot
      and the holder's count come back as the static reading says (`clear to join #2 | ... count 0 ... holder ok
      refs=1`); whether the game queues its trip home after a guest's own leave; whether the message line shows a
      message with no session; whether Alt+F4 still reaches `SteamAPI_Shutdown` (the "quit" goodbye). Not built:
      rebuilding the container after the game's own cleanup (the driver stops and the host is told to restart),
      a role swap at run time, more than one guest.
92. **World state drifting apart between the two games and the guest's own save (2026-12-04, built, NOT run in
    game; spec docs/plans/2026-12-04/02-world-state-drift.md).** The two build-16 logs of 2026-12-04 showed
    flags dropped that both games agreed on, flags skipped for a whole run because the game's own sync had
    carried them once, a guest's map pickups setting no flag anywhere but a name-keyed ledger, the host's
    key-item flags landing in the guest's save as "map flags", and a guest's stale temp map flags re-sent to the
    host after a followed world reset. No new hook and no new game function: everything is in `flag_sync.rs`
    (and `flag_sync/npc_steps.rs`, `items_both.rs`), on the setter hook `0x1405D3410` that was there.
    - **Static findings (2.7.2.0) the build rests on.** The setter `0x1405D3410(flagman, &id, state, &tag, log,
      _)` writes the bit and, only with a non-zero 5th argument, appends `{id, state}` to the flag manager's list
      of changes to send (`+0xC0`, count `+0xD0`), changed or not; it never calls the 0x1A sender itself. That
      list's filter `0x1405CC240` passes an id whose thousands digit is 2, 3 or 5 and that is 10,000-59,999 or at
      least 100,000. The game's own 0x1A receiver `0x1405D3720` applies through the setter with 5th argument 0
      (return `0x1405D3876`); the home setter `0x1405D3600` always ends in the setter with 5th argument 1. An
      event script's networked set (call at `0x14056D25D`, return `0x14056D262`; batch form return `0x14056D3FC`)
      calls the setter and then the sender `0x140CA03D0`, changed or not. The getter `0x1405FA700` divides every
      id by 1000 into a group and finds its node in the tree at `flagman+0x38` (type `+0x28`: 1 = a block of the
      save's own array, 2 = a per-world buffer). A guest's map pickup sets no flag (`0x140562080` skips it); the
      item-lot award `0x140564170` sets its flag on any game (return `0x140564488`).
    - **The call-site guard (no switch).** `check_return_sites` (install, after the setter hook): the seven
      return sites the new code compares against (network receive `0x5D3876`, `0xC9CC0A`, `0xC9CD1D`, `0x5CEBEF`;
      item award `0x564488`; networked event set `0x56D262`, `0x56D3FC`) must each read as "the 5 bytes before
      it are a direct call to the setter" (confirmed against the executable with `peek.cjs`; no game byte is
      stored). A mismatch logs one line and that part runs the code of before.
    - **Held flags (`held_flags`).** A flag another game shares while this game changed it in the last 90 s is
      no longer dropped. Both read the same: a guest's own world gets it (`already on here — own world
      written`). This game's own scripts set it differently in those 90 s (new record `by_script`): never
      applied, now or later. It differs only because of the game's own sync: the sender is asked 3 s later
      (`Progress` kinds 44 ask / 45 answer; three asks 5 s apart) and the flag is applied only if the sender still
      has that state and this game's scripts are still quiet. A crossed ask ends with the host's state. The
      session's end logs the counts.
    - **Flags the game synced once (`net_flags_home`).** `world_flags_tick` no longer skips an id for the rest
      of the run because the game's own sync wrote it once: a settled map flag is sent, and written into a
      guest's own world, whatever the sync did.
    - **Pickups (`pickup_flags`).** `pickup_kept` (items_both's pickup hook and item copy): a guest's pickup
      sets its item flag with a quiet setter call (5th argument 0: nothing reaches the other game) — the whole
      write where the group is the guest's own save in another's world (node type 1, or a grace_map overlay),
      else this world's copy plus the home setter; an id the game's flag list carries is kept out of the home
      write (one start-up line counts such item flags). `already_taken` and `award_is_double` follow the
      character's own save; the ledger (keyed by character name only: a new character with an old name inherited
      an old ledger) decides only when the save cannot be read; a pickup whose own-save write was not confirmed
      is refused again for the run, in memory only. Item flags written by the game's own sync are no longer
      noted as taken; the flag of a lot the game awards to a guest goes home whatever its id range. Nothing is
      ever written into a save from a file.
      Review fixes (same day): an award whose home write was not taken is remembered for the run by the setter
      hook too (`items_both::remember_unconfirmed`), so a copy arriving later is not given on top of it; with
      the older switch `world_changes` off the own save can never get a per-world flag
      (`flag_sync::home_writes_off`), so for those flags the ledger still decides for a guest, as before this
      item; the "this world's copy only" pickup line is used only when the own save does not read the flag on
      (an item copy's award of a carried id is written home by the setter hook).
    - **Personal flags (`map_flags_only`).** An event-script flag under 8 digits that is not a shared story flag
      is never sent as a map flag; one that arrives (an older peer) is refused, as is a step holding a personal
      or per-player shop flag.
    - **A followed world reset (`reset_temp_flags`).** Every setter call for a temp map flag (map id, thousands
      digit 2 or 5) in a session is recorded. A guest that follows the host's reset turns the ones that are on
      off quietly, in the same call as the reset, except those the other game set on in the last 3 s; then it
      asks the host about all of them (kinds 46 / 47, 14 ids per message, at most 56 per reset, two asks) and
      takes the host's value both ways unless its own code touched the flag since. `solo_rules::world_reset`
      takes `followed`; `instant_join::rest` calls the same two functions.
    - **Not behind a switch (they log, read, or drop what could not be acted on):** the session's end no longer
      empties the settle queue silently (`session over — N map flag(s) still settling are not carried`; nothing
      younger than 20 s is sent or written at a leave); the reset sample (`world reset — C of W seen temp map
      flags ...`) and a 60-frame watch on both games; the re-send line (`flag: N on again [networked, no
      change] event E`); the proof file `home-written.txt` (every own-save write made from co-op, checked at the
      first own-world load of a later process: `first load of a new run (in the load) — K of M flags ... still
      read as written`; never read to write a flag); answering another game's ask. `write_home_queue` became
      `retire_old_queue`; the "Your world caught up" notice, which could never show, is gone.
    - Switches (new, on): `held_flags`, `net_flags_home`, `pickup_flags`, `map_flags_only`, `reset_temp_flags`;
      defaults stamp `2026-12-04f`. With one off, that part runs the code of before.
    - **Second look (2026-12-05, built, NOT run in game).** The setter hook's item-flag tail stands back while
      `temp_write` sets a temp flag to the host's value (`TEMP_WRITING`): the host's state is not this
      character's pickup (no item-lot flag with a temp id is known; the start-up line `N of M item flags have
      ids the game's own flag list carries` says whether one can exist). Left as the spec decided, and open:
      a temp id (thousands digit 2 or 5) is written into a guest's own save like any other map flag (it was
      before this item too, by the normal apply arm); and a followed reset's quiet clears stay when the host
      never answers (a host on a build without kinds 46 / 47), in the guest's copy of the host's world only.
      Both wait for what a run shows about which flags the owner's reset and load clear.
    - **Temp-flag read back (2026-12-05, a log-only probe; built and unit-tested, NOT run in game).** For the
      first of those: `home_write` remembers the temp ids it turned on in the own save (at most 64, kept past the
      session's end) and they are read at home, once right after the world reset of a return in place and once
      after the first load at home (then dropped): `flag_sync: temp flags written home last session, read at home
      after <an in-place return|a load>: on [..] off [..]` (` unread [..]`, ` (+N more not kept)`); a session that
      begins at home first logs `..., never read at home (a new session began): [..]` (or `not read at home after
      a load`). No write, hook, switch or message; a rest at home is not seen and is not an occasion.
    - **Not done / unknown (the spec's one-run proof settles each):** none of it has run in a game. Which game
      code clears the temp map flags on the world's owner, and whether digit 3 is cleared too; whether a save
      made in another's world keeps own-save writes; whether the group-rebuild hook has the character name at
      the first load; temp flags that reached a guest in a join or block snapshot never pass the setter and are
      not in the seen list (the re-send line says whether that matters). Not built: any write at a session's
      end, a block on packet 0x1A, an import of old ledger entries, a save request after a guest's pickup.
93. **Build identity, the mismatch warning, the licence notices, and a publish that also updates `run\`
    (2026-12-04, built, NOT run in game and NOT published; spec
    docs/plans/2026-12-04/05-build-identity-licence-publish.md).** The host log and the guest log of
    2026-12-04 both read `build_id = b743c18` while the two games ran different DLL files; a friend's folder
    carried no licence text; "Publish build" left `run\` on whatever was staged last.
    - **Identity.** `crates/unseamless-coop/build.rs` now re-runs on every build input (the mod's and the
      core's `src`, the assets, the manifests, `Cargo.lock`, the toolchain and cargo config files; `.git/HEAD`,
      its log, `packed-refs` and the branch ref, never the index) and bakes `UNSEAMLESS_BUILD_ID =
      <sha7>[-dirty]-<src8>` (`src8`: FNV-1a 64 over those files, folded to 32 bits; `-dirty` from `git status`
      scoped to the same paths) and `UNSEAMLESS_RELEASE` (the number `publish.ps1` passes in
      `UNSEAMLESS_RELEASE_SERIAL`, else `dev`). `build_info::init` (new `build_info.rs`, called right after
      the logger) hashes the DLL file that is loaded and logs one line, never the path:
      `build: USC-STAMP release=<N|dev> id=<id>; dll_sha256=<16 hex> size=<bytes>`. The diag report gets
      `release` and `dll_sha256`. `unseamless_release pack` reads the stamp out of the built DLL (`stamp_of`)
      and refuses a DLL whose release is not the serial it signs; the label is `build <N> (<id>)`, or
      `build <N>: <text>` with `--label` (no git call any more).
    - **Mismatch warning.** Each game publishes the token `1|<release>|<id>|<dll 16 hex>` on the co-op lobby
      under `usc_build`: the host as lobby data at creation (next to `usc_ver`, repeated once a second until
      `SetLobbyData` answers true, also while it waits for a guest), a guest as its member data (re-written
      until it reads back: 10 ticks, then every 30 s). `LobbyDiscovery::exchange_build` (own 1 s timer, called
      from `run_session` linked or not, separate from `exchange_game_lobby`) reads the partner's. "An older
      build" is decided only with a control key from the same path present for 5 readings (`usc_rest` on the
      host's side, `usc_ver` on the guest's); otherwise the partner's build is unknown and nothing is shown.
      `unseamless_core::build_check` (pure, 19 tests) holds the token, `observe`, `verdict` (same DLL id =
      same build; an unknown id falls back to release and id), the texts (ASCII, at most 60 characters, the
      older number first, numbers dropped when they do not fit) and `Delivery`. `coop.rs` judges every change
      of the reading (`coop: builds match ...` / `coop: BUILD MISMATCH - ...`), names the mismatch as the
      likely cause when the handshake times out, and sets the overlay banner `coop-build`. `build_info::tick`
      (game thread, in `module_ticks` after `coop_messages::tick`) shows the text through
      `coop_messages::show`: twice (again after 20 s in a game session, or after 45 s), retried every 2 s
      while the game's queue refuses it (30 tries), the same text not armed again within 60 s, a report from
      an older session generation ignored, cleared by a later "builds match". Wire `VERSION`, `Hello` and
      `PROTOCOL_VERSION` are untouched; a session is never refused.
    - **What the partner's PC cannot drive (review fix, 2026-12-04).** The token is the other PC's to set once
      a second, so two limits do not depend on it: a session follows at most 12 changes of the partner's
      reading (`build_check::count_change`, `CHANGES_MAX`; then one warn line
      `coop: the partner's build reading changed 12 times in this session; it is not followed any further`
      and the reading stays what it was), and any two notices' first tries are at least 10 s apart
      (`Delivery`, `ARM_GAP_MS`: counted from a notice's first hand-over to the game's queue, whatever the
      texts are and whether a "builds match" came in between; a text that replaces a waiting one takes over
      its moment). Every `show` leaves its text with the game for good, which is why the tries are what is
      limited.
    - **No new game function.** The only game calls are the two `coop_messages::show` already byte-checks
      before every call (`0x1408122D0`, `0x140676BA0`); `coop_messages::can_show()` is that same test for a
      caller that would otherwise retry, and `any_session` became `pub(crate) in_any_session`. `show` already
      returned the queue's answer (item 91).
    - **Licence notices.** See "The game library's licence" above: `notices.rs` walks the lock's dependency
      closure of the two shipped packages, takes every licence-named file of each package's folder in the cargo
      cache (identical texts printed once), the pinned checkout's licence files, MinHook (in `hudhook`), Dear
      ImGui (in `imgui-sys`), the menu font, a paragraph for the Rust standard library, and the MIT text for
      the packages that ship no file (each must offer MIT). A package missing from the cache is an error unless
      it is on `NEVER_BUILT_HERE` and no compiled library of it lies in `target/`. Output is LF-only with no
      date, serial or path. On this PC today: 133 components, 9 skipped, about 318 KB (an ignored test,
      `the_real_tree_builds_its_notices`, prints these). The file is the third entry of the release
      description; launchers friends already have install any listed file.
    - **Settings.** `update::merge_settings` is the loop that was in `apply_settings` (a key that holds a
      table, `debug.probes`, replaces the whole table; the comments said "merged key by key"). `pack` now
      requires `dist/friend-settings.toml` and refuses (`check_friend_config`) settings without a
      `[set.debug.probes]` table, a plain `session.password`, a merged config whose `debug.auto_session` is
      not `join`, or one with a session-creating probe set true.
    - **Publishing.** `scripts/win/stage-run.ps1` takes `-From`, `-Manifest`, `-Label`: with a manifest it
      copies every listed file and requires each file in `run\` to have the listed SHA-256; `check_config`
      runs `--offline`. `scripts/win/publish.ps1`: guards first, the serial before the build, the build with
      `UNSEAMLESS_RELEASE_SERIAL` set (removed again before the tests), `run\`'s build files and update state
      saved to `%TEMP%`, `run\` staged from `dist\release-<N>` before the push, `.gitattributes` `* -text` on
      the updates branch and a blob-by-blob comparison with the signed files before the push, `run\` put back
      (only what differs, then verified) when anything fails before the push is confirmed, the state of `run\`
      printed after the push, in the cache-lag exit and at the end, and a friend check that compares every
      listed file, gives the launcher 3 minutes, and is skipped (not failed) when the game is running.
      The guard stops at once for a running game; a launcher without a game is waited for, up to 90 s (it
      outlives its game by some seconds while it sends that session's logs, with no window to close), and
      only then counts as still open.
    - **`scripts/rig.sh package` (upstream's bundle path, not used by this fork's publishing; not run).** It
      no longer works the build id out again from git (that gave `<sha7>[-dirty]` with a whole-tree dirty
      flag, which is not what the DLL prints any more): `dll_build_id` reads the id out of the built DLL's
      stamp for the zip name and MANIFEST, and the `touch build.rs` before the build is gone.
    - Switch (new, on): `build_warning` (gates only the on-screen notice; every log line is written either
      way); defaults stamp `2026-12-04g`. Identity, the lobby exchange, the notices file and the publish
      changes are not behind a switch.
    - **Second look (2026-12-05; neither script was run).** `publish.ps1` puts `run\` back in its `finally`
      block whenever the push was not confirmed, so also when the script is stopped with Ctrl+C between the
      staging and the push (no `catch` block runs then, and `run\` stayed on a build that is not published,
      without a word). A confirmed push writes `dist\last-published.txt`; `stage-run.ps1`'s note reads that
      file, not `dist\last-serial.txt`, which also counts a build that was signed but not published (the note
      then named that build and gave the command that stages it). Parse-checked; step 7 and the note's
      function were run on made-up folders outside the repo.
    - **Not done / unknown (the spec's one-run proof settles each):** nothing here has run in a game and no
      publish was made with it, so the scripts' new paths (staging from a manifest, the blob comparison, the
      put-back, the timed friend check) have only been parse-checked, and `Read-ManifestFiles` run on made-up
      files. Whether the stamp literal survives the release build whole was checked on a local release build
      (`release=dev`), not on a published one. Whether a message the queue accepted is always drawn, how fast
      Steam delivers member data to the host, and whether a guest's own member data reads back at once are
      open; the design does not depend on the last two. Two builds with different wire versions were not
      produced.
94. **Steam IDs and the Windows user name in logs that leave the PC (2026-12-04, built, NOT run in game and
    NOT published; spec docs/plans/2026-12-04/03-log-privacy.md).** Every run log, every line forwarded to the
    host and every `launcher.log` went out unchanged (the launcher zips and posts them): raw Steam IDs in
    decimal, hex and byte dumps, user folder names in paths, a guest's Steam persona name. The tag
    (`peer-xxxxxxxx`) was the low half of an unkeyed hash and could be run backwards to the id. The two
    shipped files held the builder's profile path (cargo registry source paths, also as UTF-16 in C++ asserts).
    No game function is hooked or called by this work: there is no address and no guard to check. The only
    game-memory reads it touches are three existing byte dumps, which may read up to 7 bytes more of the same
    message, never past the message's own length.
    - **The rules (`unseamless-core/src/scrub.rs`, new).** Byte-wise on whole lines, in this order: the value
      after a key that ends in `password` / `passwd` / `webhook` / `token` / `secret` and an `=` becomes
      `<redacted>`; the tail of a `/api/webhooks/` link likewise; a secret literal (the lobby token) becomes
      `<lobby-token>`; this PC's own profile folders become `%APPDATA%` / `%LOCALAPPDATA%` / `%USERPROFILE%`;
      the folder under a drive's or a share's `Users`, and under `/home`, `/var/home`, `/run/media`, `/media`
      (also behind a drive letter), becomes `<user>` (`Public`, `Default`, `Default User`, `All Users` stay);
      a 17-digit decimal run, a word of 15 or 16 hex digits with or without `0x`, and a byte list in either
      byte order that is a Steam ID becomes the player's tag (in a byte list the account bytes become `..`
      and the tag follows); an old-shape tag becomes the new tag of the same player. An id is recognised by
      its range (`value >> 32 == 0x0110_0001`), not by a decimal prefix. Idempotent. A line over 64 KiB is
      replaced by a placeholder, never cut.
    - **Containment.** Every sink calls only `scrub::contained_line_bytes` / `contained_text`: a panic inside
      the rules costs that one line (`<line dropped by the privacy scrub: N bytes>`), is counted
      (`scrub_panics`), and the DLL's panic hook stays silent while a thread is inside the rules
      (`scrub::in_scrub`), so nothing re-enters the sink. `scrub::objection` is an independent, broader check
      of a finished line (`id-digits`, `id-hex`, `id-bytes`, `old-tag`, `user-folder`).
    - **The tag.** `diagnostics::peer_tag` is now `peer-k` + 8 hex: the first four bytes of
      `SHA-256(key || fnv_low32(id))`. The key is `crypto::peer_tag_key(password)` (its own domain; a third
      value derived from the co-op password), set once by `privacy::init` before the logger is up, so both
      PCs of a session print the same tag and nobody without the password can turn one back. An old tag and
      its raw id map to the same new tag (`tag_from_low32`). A password that is too short, or a tag made
      before start-up, gives a random key for the run. `kf=` (4 hex, `crypto::key_fingerprint`, or `random`)
      is printed in the run header (`privacy     = keyed-1 kf=..., user folders masked`), the start line, the
      diag section and the forwarded-file header, all from `diagnostics::tag_key_fingerprint`.
    - **The sinks.** `logger.rs`: `ScrubWrite` joins the fragments simplelog writes into whole lines and
      scrubs each; the release writer thread, its direct fallback and the debug-assertions writer are all
      built on it. The logging thread now does one allocation and one channel send per record (it was one
      per fragment) and never scrubs. `forward.rs` scrubs each record before it is sent
      (`privacy::forward_text`); the host scrubs again on arrival (`LogBundle::add`, always on, counted per
      peer; `forwarded_artifacts` no longer re-scrubs the whole bundle on every change) and logs
      `forwarded logs: <n> record(s), privacy rewrites on arrival: <n>`. The overlay's export goes through
      `privacy::text`. New `privacy.rs`: the key, this PC's scrubber, the counters, `word` (a 64-bit value
      as its tag when it is an id, else hex) and the rule for new code (a statement that prints a player id
      uses `peer_tag`, `privacy::word` or `scrub::hex_head`; a bare 32-bit account id is never printed).
    - **Statements.** `steam.rs` (own id as its tag; the implausible-id error without the value; the lobby
      probe's verdict without the lobby id), `saves.rs` (the redirect line through `privacy::path`),
      `net_trace.rs` and three `session_probe.rs` dumps (`scrub::hex_head`: ids masked, with look-ahead reads
      of `min(len, shown + 7)`; the fixed 0x20-byte object dump reads nothing more), the other
      `session_probe.rs` register and field prints (`privacy::word`, tags only for ADD-PEER, conn-table and
      peer-register FAILED, `0` / `nonzero` for the base-data sender id), `diag.rs` (`own_tag` in place of
      `own_id`, new section `log privacy`), `coop_messages.rs` (`show_logged_as`: the join announcement shows
      the persona name on screen and logs the tag), `config.rs` and the launcher's `update.rs` /
      `release.rs` (a TOML error is printed through `scrub::toml_error`: line, column and the message
      without anything quoted; a release setting with a secret-named key logs `<redacted>`).
    - **The launcher.** `launcher.log` lines are scrubbed as they are written (no key there: an id becomes
      `<steam-id>`). `logsend.rs` never zips an original: `stage` copies this session's part of
      `launcher.log` (from the second-last `launcher start`, at most 400 lines) and each
      `logs/*-<game pid>.log` through the scrub into `unseamless-coop/send-<pid>/`, replaces a line the check
      still objects to (`<line N withheld by the privacy check: RULE>`), keys the tags with the password read
      at send time, masks instead when a run log's header names another key, and writes
      `logs: scrubbed <F> file(s) before sending (ids .., user folders .., old tags .., secrets .., withheld
      ..; key kf=....|none, key mismatch .., skipped ..)`. Only a staging failure refuses the send.
    - **The release tool and the scripts.** `unseamless_release pack` has a release gate: a DLL or launcher
      that holds a `<drive>:\Users\` shape, the builder's profile folder or the bare user name, in single-byte
      text or UTF-16, is refused before anything is written. `scripts/win/publish.ps1` (parameter
      `-CargoHome`) mirrors the cargo registry and git checkouts to `target\publish-cargo-home` (robocopy,
      nothing downloaded; a folder it did not create is refused) and builds the published files from there
      into `target\publish`; the tool is found from either target folder (`repo_from`), and the notices
      check also looks in the publish build's `deps`. New `unseamless_release scrub <in> (--out <dir> |
      --count) [--config FILE] [--no-tag-map]` makes scrubbed copies of a folder of logs (never in place,
      nothing deleted; a private `<dir>.tag-map.txt` beside it) or counts what the scrub would change (exit
      code 3 when anything). `scripts/win/fetch-logs.cjs` downloads into `dist/session-logs/.incoming/`,
      unpacks there and puts only the tool's scrubbed copies into the session folder; when the tool is not
      built or fails, the download is held and nothing raw is unpacked. The friend README's sentence about
      logs is corrected.
    - Switch (new, on): `log_privacy` (gates the run file's sink and the forward sink only; the key, the
      header, the statements, the host's scrub on arrival and the launcher's scrub are not switchable);
      defaults stamp `2026-12-04h`.
    - **Review fixes (2026-12-04, after three reviews of the change).** `logger.rs` `ScrubWrite`: with
      `log_privacy` off the bytes are written as they come, without framing, so a line over 64 KiB is
      written whole again (it got the placeholder whatever the switch said); what the framer still holds
      from the time the switch was on is settled first (`LineFramer::skipping`). `net_trace.rs`: the head of
      a message that was read is taken no further than the handler's buffer (`head_len`: the answered
      length, the buffer size passed to the game's read, and the shown 8 + 7 bytes bound it; if the heads in
      `net: ... read ...` lines ever come out shorter than the message, that size argument is what to
      look at). `publish.ps1` refuses a mirror folder path over 110 characters before it copies anything
      (the git checkouts lie deep; cargo's "path too long" reads like a missing crate). `stage-run.ps1`
      without `-Manifest` prints a note when the DLL it staged is not the one the last release lists
      (`dist\last-serial.txt`, `dist\release-<N>\update.toml`): the published files exist only in
      `target\publish` and `dist\release-<N>`, so the plain call takes `run\` off the published build.
    - **Second look (2026-12-05, built, NOT run in game).** The session sentences of item 91 name the partner
      by the roster's Steam name, and `coop_messages::show` logs what it shows: `coop_messages: shown
      (queued=true): You joined <persona name>'s world.` went into the run log, the forwarded log and the
      upload. Each sentence now carries a second text for the log with the partner's tag in place of the name
      (`session_flow::Line`, shown through `show_logged_as`); `session_flow`'s own two lines use it too.
    - **Not done / unknown (the spec's one-run proof and the first publish settle each):** nothing here has
      run in a game and no publish was made with it. The scrubber's real cost per line on the writer thread
      (`scrub_avg_ns`, `slow_lines`); `publish.ps1` itself was parse-checked, not run (a reviewer built the
      release offline from scratch copies of the `registry` and `git` folders made with the script's
      robocopy flags, behind the rustup proxy, and found no profile path left in either file; that is a
      scratch test, not the script; the release gate was run only on made-up bytes, and the files of a
      plain local build still hold the profile path, so `pack` refuses them by design); whether the
      bare-user-name search ever fires on a
      string that is not a path; `fetch-logs.cjs` was syntax-checked, not run. The on-screen log ring is not
      passed through the sink (both shipped configs have the overlay off; its export is scrubbed). Old logs
      on disk and in the log channel are untouched: the tool exists, the owner decides.
95. **PlayStation button pictures, chosen in the game's own prompt-device row (2026-12-04, built, NOT run in
    game; spec docs/plans/2026-12-04/06-playstation-button-icons.md).** A player with a DualShock 4 or DualSense
    saw Xbox pictures in every prompt. The PC layout already lists a `KG_PS4_*` and a `KG_PS5_*` picture
    beside each of the 21 pad pictures (public copies up to March 2024; whether the installed 2.7.2.0 layout
    still does is settled by the first run's `layout check` lines), so no artwork and no game file is shipped
    and nothing is written to the game folder. New `unseamless-core/src/pad_glyphs.rs` (names, indexes,
    decisions; host-tested) and `unseamless-coop/src/pad_glyphs.rs` (the hooks). Installed from `app.rs`
    after `solo_rules::install` and ticked from the session-actions feature outside the co-op module gate: it
    does not depend on `gameplay.solo_rules`.
    - **G1, the picture name.** One getter turns a prompt's button into a picture name:
      `0x140D13DF0(text repository, id) -> wide string`, whose only caller is the call at `0x1407641A3`; the
      pointer is stored as it is (`0x140676BC6`) and copied into the tag. The caller then asks the layout
      repository (`[0x143D895A0]`, pinned by the load at `0x140752827`) for the size through
      `0x140D675A0(repository, out {i32; 4}, name)`, which leaves zeros for a name the layout lacks. The
      hook (ilhook, returning) calls the original first; for a name that is `KG_` + one of the 21 pad
      suffixes, and a style of DualShock 4 or DualSense, it makes that same size lookup for our
      `KG_PS4_*` / `KG_PS5_*` name (Back becomes `TP`, the touchpad) and returns our immortal string only
      when the live layout has it. A missing picture is the game's own name, never a blank. On first use per
      layout and style a census of all 21 standard and 21 style names is logged
      (`layout check (dualsense): standard 21 of 21, dualsense 21 of 21[; missing: ..][; not in the layout:
      ..]`, at most 8 lines), every later answer is checked against the layout again (a differing answer
      makes the next call count again), each swap is logged once (`KG_x -> KG_PSn_x (first use)`) and every
      other `KG_` name once (`other glyph name left alone`). The `KG_` text at `0x142A9A468` is a guard.
    - **H1 / H2, the options row.** The row "Device for On-Screen Prompts" is a controller (vtable
      `0x142B175E8`: update `0x140959300`, restore default `0x140959000`) with an embedded list at `+0x8C8`
      (vtable `0x142B16B88` behind its type record `0x143321C28`: destructor `0x1409536C0`, count
      `0x140967390`, four item-at slots `0x14094ED60`, `0x14094ED80`, `0x140953CD0`, `0x140953CB0`; two
      inline items of 0x48 bytes at `+0x08` / `+0x50` with vtable `0x142B16B30`, value byte at `+8`, text
      pointer at `+0x10`; count at `+0xA0`), the setting pointer at `+0x8B8` and the on-change object at
      `+0xE8`. The constructor calls find `0x140963E90(controller, *value) -> index` at `0x14094D182`
      before the view is handed the list (`0x14094D1AF`), and the view asks the count once. H1 hooks find:
      only when its return address is that constructor call, the list still carries the game's vtable, is
      as charted (count 2, two items of the game's class with values 0 and 1) and the entries are active, it
      writes our table into the list's vtable word (count 4; items: the game's two, then ours "DualShock 4"
      and "DualSense", both with the game's pad value 0); for a list that carries our table it answers value
      0 with the entry of the current style (0, 2 or 3) and leaves value 1 to the game. H2 hooks the
      selection callback `0x140962A20` (call slot of the table `0x142B18498`): on a row with our table it
      sets the style from the picked index, runs the game's function exactly once (which writes only 0 or 1
      to its setting, `0x140962A3D`), and when the game saw no change of its own value calls the row's
      on-change itself if it is the charted one (`0x140962F40`, call slot of `0x142B17628`; the game's own
      call is at `0x140962A60`). The destructor (`0x14094E551` -> `0x14094E050`) writes the game's vtable
      back and frees only the two inline items by the stored count (`0x14094E087`); nothing of ours is
      freed or written. Further guards: the per-frame compare `0x14095932A`, the item's text use
      `0x140959175`, the page passing `false` to the row adder `0x14095E3A9`. H2 is placed first and is
      inert without H1.
    - **P0 / P1 / P2, the controller picture probe (log only; showing the PS4/PS5 controller pictures in
      Key Bindings and Controller Settings is NOT built).** `CS::KeyConfigDialog` (constructor
      `0x14093E8E0`, mode in its third argument) and `CS::PadSettingDialog` (`0x1409692E0`) hide
      per-platform picture nodes by name through `0x140734640(node, false)`, which jumps on to
      `0x140D87970` only for a node that exists (type field `[value+0x20] & 0x8F` of 2 or more;
      `0x14073464F`). Twelve of those calls are known by the node name each passes (`0x14093EBA3`
      SelectKey, `0x14093EBE8` Help, `0x14093EDFA` SelectKey/Win64, `0x14093EE3F` SelectKey/PS4,
      `0x14093EE84` SelectKey/PS5, `0x14093EF61` Help/Win64, `0x14093EFA6` Help/PS4, `0x14093EFEB`
      Help/PS5, `0x140969361` PS4, `0x14096938B` PS5, `0x1409693B5` XboxOne, `0x1409693DF` Scarlette); at
      install each site must be a call to `0x140734640` preceded by the load of exactly that name. The hook
      at `0x140D87970` recognises them by return address and notes which arrived and whether the node is a
      display object (type 10); the tick logs one line per dialog opening (`pad picture probe:
      KeyConfigDialog built (pad mode): SelectKey/Win64 yes, SelectKey/PS4 ..`, at most 6 per dialog).
    - **The style.** Remembered per PC in `unseamless-coop\pad-glyphs.txt` (written by the game-thread tick
      after a pick and read back). It counts only while the row entries are active (both row hooks in, both
      switches on); otherwise the new config key `[input] pad_glyphs` (`xbox` | `dualshock4` |
      `dualsense`, read leniently) decides, and it is the start value before the first pick. The key is
      read by a deserializer that takes any TOML value, so a wrong value can no longer fail the whole file
      (which would read as the default config and close the game on the empty password): unknown text is
      a config warning, Xbox, and one line on the game's message line. `unseamless_release pack` takes
      `input.pad_glyphs` out of the copied friend config and out of `[set]` of the friend settings.
    - **On screen** (through `coop_messages::show`, each at most once per run, 60 characters or fewer):
      `<Label> button pictures not found. Standard ones shown.`, `Some <Label> button pictures not found.`,
      `pad_glyphs in unseamless_coop.toml is not a known pad style.`
    - Switches (new, on): `pad_glyphs`, `pad_menu_entries`, `pad_picture_probe`; defaults stamp
      `2026-12-04i`. Every address above is byte-checked or word-checked at install; a failed G1 check
      leaves glyphs and row vanilla, a failed row check leaves the row vanilla (the config key decides), a
      failed probe check only the probe; one log line each. `scripts/port/check-source.cjs` passes with the
      new constants.
    - **Second look (2026-12-05).** `pad-glyphs.txt` is read 65 bytes far at most (`sidecar_bytes`); it was
      read whole before its length was looked at. Same verdict, same log lines.
    - **Third look (2026-12-05, item 100).** Build 19's probe read `PadSettingDialog built: PS4 no, PS5 no, XboxOne
      no, Scarlette no`: the PC Controller Settings dialog has no PlayStation picture node to show (its PC picture is
      the `Win64` node, which goes to its own set-up function `0x1409476D0`, not to the hide call); the Key Bindings
      dialog has them. The probe was right; stage 2 of the PlayStation icons cannot use the game's own nodes there.
    - **Not done / unknown (the spec's one-run proof settles each from one log):** nothing here ran in a
      game. Whether the installed layout lists all 42 PlayStation names; whether every pad prompt goes
      through the one getter; whether the row's grid takes four entries (a fault or a broken row right
      after `menu: row built` means the build ships with `pad_menu_entries` starting off); whether prompts
      already on screen refresh on a pick; whether the game's code protection leaves these sites alone;
      whether the PC menus contain the PS4/PS5 controller picture nodes (the probe's answer decides whether
      a second stage gets its own spec). No automatic pad detection; the entry labels are not translated.

96. **The memory check no longer asks Windows every time (build 19).** Live, build 18, 2026-12-05: the host's game
   was closed by Windows as hung (Application Hang, exit code 0xcfffffff; not a crash) while a new character's
   first world loaded. The host's log shows why: every `door_watch: event N instructions` dump stalled the game
   thread 0.2 to 0.8 s, 99 dumps, 29 s in all. `door_watch::readable` asked Windows (VirtualQuery) once per
   instruction, and inside this game one such call takes 6 to 17 ms (the same cost per instruction is in the
   logs of builds 16 and 17, where only 12 scripts were dumped). Build 17 began dumping every script that asks
   "is this my world" (`solo_rules::dump_world_script`, up to 600), which a new character's first load hits
   about 100 times in one frame. Fix: `readable` keeps the regions Windows reported for one second (16 slots)
   and answers from them; an address outside all of them is asked as before. One log line per 64 real questions
   says what they cost (`door_watch: memory checks so far: ...`). Four unit tests. Built, NOT run in game.
   What that run did prove for item 95: the prompt-device row took four entries, both PlayStation sets read
   21 of 21 glyph names, and the choice was saved and read back.

97. **No spectating after a scripted loss (2026-12-05, built, NOT run in game; spec
    docs/plans/2026-12-05/01-scripted-death-no-spectate.md).** Live, build 19: the guest died to the Grafted Scion,
    the host's scripted loss stopped at 1 HP, the cutscene moved the host to the Stranded Graveyard (m18) without a
    load, and the guest spectated until the host rested (102 s; test 3 the same, 68 s), because the host's game
    still said "in a boss fight". Static reading of 2.7.2.0 (read-only):
    - **The boss bar slots.** CSFeMan `[0x143D72910]` +0x5BF0 + slot * 0x20 (3 slots), +8 the boss's
      FieldInsHandle. A slot is set only by the event instruction "display boss health bar, on" (dispatcher call
      `0x14056D9A7`, writer `0x1405F58B0`) and one slot is emptied only by the same instruction with "off"
      (`0x14056D9B1` -> `0x1405ED570`). All three are emptied only by `0x14076EAE0`, reached from the multiplay
      map-event steps of a boss clear or a phantom leave (via `0x140592D90`) and from world setup (via
      `0x140593860`, most likely every load). The HUD loop `0x140771C10` never writes a slot's handle: a handle
      that no longer resolves only draws an empty bar. So a fight that ends without "bar off" (the Scion's scripted
      loss, unless the Chapel's script hides it) leaves its slot set until the next load.
    - **The boss's map.** The handle's low dword is the selector (`0xFFFFFFFF` = empty; top nibble 1 = a
      character), its high dword the map block whose character set holds it: the game's lookup
      `0x140508CD0(WorldChrMan, &handle)` is keyed on exactly that block (helper `0x1401D2F70`; the area byte
      `block >> 24` picks the area's set at WorldChrMan+0x10DC8). Block 0 or `0xFFFFFFFF` is a global set (no
      map). The lookup takes no lock, allocates and writes nothing in the code read, and is called by the game
      from 266 sites (its HUD loop 3 times a frame for these slots); it needs a non-null WorldChrMan (the block
      path reads +0x10ED8 without a check) and a pointer to a handle (the mod passes a local copy). Its 9-byte
      guard `LOOKUP_PROLOGUE` (horse_watch.rs) also pins the callee `0x140508BF0` through its rel32; it is now
      checked once per run (`horse_watch::lookup_ok`) and shared through `horse_watch::chr_by_handle`.
    - **The death flag.** ChrIns +0x1C5 bit 7 is set only by the kill helpers `0x1403EE730` (which also sets HP
      0) and `0x1403F91D0` (debug kill-all); it is cleared with HP unchanged by the per-character death handler
      `0x1403F8550` under a per-character state bit, and with HP refilled by every revive or place path (ChrIns
      vtable slots 180/181, `0x1403FCC60`). Build 19's held guest read "alive" by the flag at 0 HP and sent its
      cutscene move as a living one. HP decides now.
    - **The camera override.** `[0x143D6D228]` is WorldChrManDbg; its +0xB8 is `cam_override_chr_ins`, which
      boss_rules writes while spectating. `0x140509040` ("who is the player" for the door prompt finder, and via
      `0x140B01800` for the camera update `0x1403B11D0`) returns that character when it is set, else this game's
      own player: while it is set, door prompts are looked for around the followed character.
    - **Built.** `boss_rules`: a bar counts only while its boss is in this player's own area (`bar_state`: area
      byte compare, global-set bosses and an unusable lookup count as before), for `FIGHT_ON` and `LAST_FIGHT`
      alike (review fix: a boss in another area is elsewhere during a load too, when the lookup cannot run; only
      a failed lookup guard keeps the raw test; no slot lines during loads; spec implementation note 10); `next_fight` extracted; the quiet map-change release waits for this game's own cutscene; a held-state
      line every 5 s; slot lines and fight on/off lines; `alive_for_places()` (HP > 0, nothing held or just
      released); a camera guard clears an override left on a living, unheld player. `follow_host`: a move inside
      a fight starts a trip whose arrival waits until that player's place says its fight is over (`ARRIVE_ANYWAY`
      too); a traveller whose place says it is down ends the trip; `live_place` uses `alive_for_places`.
      `grace_watch::own_spot` the same. `respawn_target` logs each player's place changes. Switches (new, on):
      `fight_needs_boss_here`, `spectate_camera_guard`; stamp `2026-12-05a`. No new hooked or called game
      address. Unit tests for every new decision. Nothing of this ran in a game; the spec's one-run proof says
      which lines settle it.
98. **Probes for the white walls and the door prompt (2026-12-05, built, NOT run in game; spec
    docs/plans/2026-12-05/02-wall-and-door-probes.md).** Log only: nothing here changes the game, and no probe calls
    a game function except `flag_sync::read_flag` for a door's flag in a line that is written. Owner, build 19: "It
    appeared to the fogwall that prevents multiplayer from exploring the map together" and "The guest was unable to
    open the doors, the prompt never appeared." Static reading of 2.7.2.0 for the probes (read-only, 2026-12-05):
    - **The ObjAct update.** `0x1405C0C50(man, _)` tests `man+0x10` and only when it is set runs the candidate
      registration `0x1405C1D30` and the finder `0x1405C1080` with the same `man`, then updates every entry of
      `[man+0x78]` (count `[man+0x80]`, stride 0xE0). So the finder's object carries the enable byte, and a
      finder line can only read enable 1 (a sub-manager that is off has no finder line).
    - **The asset manager's block map.** `CSWorldGeomManImp` (`[0x143D70C38]`) keeps its blocks in an ordered tree
      whose head node is `[manager+0x20]`; `0x1406D8560` walks it in order (left `+0`, parent `+8`, right `+0x10`,
      is-nil byte `+0x19`) and hands each node's `+0x28` (the block) to the toggle `0x1406A7170` (block mode
      `+0x18E`, assets `[+0x3B0, +0x3B8)`). The lookup `0x1406D0B30`, called by the same caller `0x1406D44F0` with
      the same manager, compares a u32 at node `+0x20`: the sort key. That it equals the map block id is inferred,
      so the line names it "block key" and also prints the block object's address. The enable decision
      `0x1406CAF30` reads the asset's `+0x19C` and its block `[asset+0x10]`; the builder `0x1406C6120` works on the
      asset's `+0x18` part, so its geometry id (`+0x10` there) is the asset's `+0x28`.
    - **The bank handlers.** The EMEVD dispatcher `0x140569040` calls each bank handler with four register
      arguments (r8 = the running event, verdict in al); the 2006 handler takes the arguments from `[event+0xD8]`
      or through the resolver `0x140CE3A30` (`[[event+0xC8]+8]`, `+0x78`, -1 = none).
    - **Built.** `draw_watch.rs` (2005 / 2006 / 2012 handlers, once per generation: a load, a world reset, a dead
      guest's reload); `objact_watch.rs` (finder `0x1405C1080`, reach `0x1405B98B0`, press `0x1405BBC20` as Retn
      hooks; this game's door use `0x1405C04A0` and the other game's applied use `0x1405C05D0` as jump-back
      hooks; a per-load use count; flag_sync's "object flag ... applied without this game's own door use
      arriving" line); `door_watch.rs` repaired (out = not reached or not in it, region edges and verdict changes,
      epochs per load and spectate edge, a summary per epoch, a live switch); `wall_watch.rs` (the multiplay mode
      byte per frame, the block walk on a change to 1 and at load ends, the player's `+0x1CA` bit 0x04);
      `script_watch` (condition lines keyed and printed by the asking event's map block, every map's event 0 and
      50 dumped per block up to 600 instructions, map-owner / character-type / multiplay-state askers dumped,
      talk lines once per (script, question, answer) per load, 300 a load); `show_players` sends its load number
      with "finished loading" and writes two `probe sync` lines per load. Every new hooked address has a
      `*_PROLOGUE` guard (`DRAW_2005/2006/2012`, `OBJACT_FINDER/REACH/PRESS/USE_HERE/USE_REMOTE`), all matching.
      Switches (new, on): `draw_watch`, `objact_watch`, `door_watch`, `wall_watch`, `script_watch`; stamp
      `2026-12-05b`. Unit tests for every pure decision. Nothing of this ran in a game; the spec's decision table
      and one-run proof say which lines settle what, and its implementation notes list where the build differs
      from the spec.
    - **Review fixes (2026-12-05, NOT run in game; spec implementation note 14).** Every capped probe line kind
      writes one cap line when it runs out (`door_watch::take_line`; draw_watch's could never be written before). No
      probe asks Windows about memory per frame any more: exe statics and the SDK's active player are peeked, other
      pointers are checked once per load and pointer (`door_watch::Known`), the entry walk asks once per array. The
      finder's inputs are read once a frame and logged once a value has held 1 s; reach lines are real edges only;
      entry states start over per load and array; the load-end use line is written with zeros too; door_watch
      summarises an epoch the frame it ends. wall_watch's block walk is spread over frames: at most one OS question a
      frame and 32 a walk, 1 ms a frame, checked per page, mode-change walks rate-limited, a cut walk says so. No new
      hooked or called game address; no new switch. Unit tests for each.
    - **Second review fix (2026-12-05, NOT run in game; spec implementation note 15).** The capped log kinds still
      silent at their caps now write one cap line too: another player's place, boss bar slots, fight edges, the
      camera guard, the expired load word, the memory-check note, the shared script-dump set and the session-wide
      talk-question cap (so the per-load "until the next load" line is followed by a session cap line once that is
      spent). Log text only; no new hooked or called game address; no new switch. Test for the dump set.
99. **No multiplayer-only walls in a session (2026-12-05, built, NOT run in game; spec
    docs/plans/2026-12-05/03-white-walls.md).** Owner, build 19: "there was not a statue next to it, it wasn't one of
    the stonesword key fogwalls. It was on both of our screens. It appeared to the fogwall that prevents multiplayer
    from exploring the map together." Static reading of 2.7.2.0 (read-only, 2026-12-05; medium confidence that the
    walls seen are these assets, `wall_watch` (item 98) settles it in one run):
    - **The param bit.** No event script raises these walls. They are assets whose `AssetEnvironmentGeometryParam`
      row (param index `0x45`, looked up at `0x140D256F0`) has byte `0x102` bit `0x04` set (`isCreateMultiPlayOnly`;
      behavior type `+0x0D` must not be 1). The asset info builder `0x1406C6120` (at `0x1406C66A6`) turns the bit
      into a 1 at the asset's `+0x19C`.
    - **The enable decision.** `0x1406CAF30` (`0x1406CAFC5`..`0x1406CAFDB`) turns such an asset (and its collision)
      off whenever its block's multiplay mode byte (`+0x18E`) is 0.
    - **The mode decision and its three inputs.** `CSWorldGeomManImp` (`[0x143D70C38]`) recomputes its mode at
      `+0x194` every update in `0x1406D8560` (from `0x1406D44F0`, from `0x140624710`): the result starts at 0 and
      becomes 1 when the party's player count is not 1, or the region-multiplay predicate `0x1409FAAB0` is true, or
      a Colosseum quick match runs (`[CSNetMan]+0xB0`, states 1-5 and 8-11, asked through `0x140A4E710`). A change
      is pushed to every loaded block (`0x1406A7170`, applied by `0x1406B11E0`), which re-runs the enable decision
      for every asset; a new block copies the manager's mode (`0x1406A38B1`). solo_feel's "areas: no multiplayer
      item restriction" (`0x1406F38A0` returns 0) only removes the area-flag arm of the predicate; the player-count
      arms still made the mode 1 with two players.
    - **The patch.** `solo_feel.rs`: the first jump of the decision (`0x1406D85DA`, "count is not 1 -> mode 1", a
      short conditional jump over 9 bytes) becomes a short unconditional jump over 5 bytes, straight to the
      Colosseum test at `0x1406D85E1`. Landmark: 22 bytes at `0x1406D85D7`, offset 3, expected byte `0x75`, new
      bytes `EB 05`; one match, no fixed byte on a relocated address (check-source). Both player tests are skipped,
      so the mode is 1 only during a quick match. On both games, from install, through `live_patch`; switching it
      off restores the game's bytes and the next update brings the walls back (and on removes them the same way).
      One read-only boot line names the mode at install when the manager already exists.
    - **What else reads the mode.** `+0x194` of this manager is read only by the compare-and-store in `0x1406D8560`
      and the block-creation copy `0x1406A38B1`; a block's `+0x18E` only by the enable test (`0x1406CAFD2`), the
      toggle (`0x1406A7176`) and the apply (`0x1406B121A`). Spell, item, summon and sign rules, the distance rule,
      grace, rune and flask rules, boss fogs (9005800 family) and imp-statue seals (90005620 / 90005621) do not read
      it. The predicates `0x1409FAAB0` / `0x1409FA7E0` were left alone (other callers: `0x1405807B8`, SpEffect 4271
      at `0x140661252`, `0x1409135C5`, spirit leaders, items).
    - **At the old boundary.** The stay-in-multiplay-area tether (`CSStayInMultiplayAreaWarpStep`, step
      `0x140CBB110`) arms only with a non-zero start area id at `CSStayInMultiplayAreaWarpData +0x20`
      (`0x140CBB1D8`), the global `0x143D778D1` set and `+0x104` at 0 (`0x140CBB248`); this mod joins with start
      area id 0 (live) and holds `+0x104` at 1. The "too far from the host" countdown is patched (`no_distance_limit`)
      and the go-home wrapper `0x140596450` is skipped while alive. `CSMultiForbiddenRegion` (MSB region type 47,
      update `0x140A7A020`) only sets the player's `+0x1CA` bit `0x04` (through `0x1403FBF00`); what reads it is
      not known; `wall_watch` logs it.
    - **Built.** Switch `no_multiplay_walls` (new, on, appended at index 111), stamp `2026-12-05c`; wall_watch's mode
      line now names the switch's position. No new hooked or called game address (a byte patch, not a call). Unit
      tests: the switch's place and default, the jump's landing (`0x1406D85E1` patched, `0x1406D85E5` original),
      the mode line's switch text. Nothing of this ran in a game.
    - **Review (2026-12-05).** `EB 05` also skips the region-multiplay test (`0x1406D85DC`), so with
      `solo_items_spells` off and this switch on, a player alone in an area flagged multiplayer sees no
      multiplayer-only assets either; the game's own solo mode needs both switches off. Kept on purpose: the predicate
      `0x1409FAAB0` is also true when the count at its argument's `+0x1C` is above 1, so keeping its test (`EB 00`)
      would leave the walls up in a session. The switch's text and the spec now say so; a test pins that the region
      test lies between the site and the landing.

100. **Small defects the build 19 session showed (2026-12-05, built, NOT run in game; spec
    docs/plans/2026-12-05/05-session-side-fixes.md).** Log texts and one network-period rule; no new live switch.
    - **A raw identity at its source.** session_probe's TYPE5-VALIDATOR line printed `[conn+0x80](identity)=` with the
      raw value before its tag (build 19's final dumps: `id_catch_lines = 1` on both games; the log sink replaced it).
      It prints the tag only, or `0 (none)` (`identity_text`; the MEMBER-RESET line uses it too). Every other
      `session_probe` line with a player id already printed a tag.
    - **The 8 ms network period and loads.** Live, build 19: the host kept 8 ms through the guest's 4.5 s death reload
      (the guest's phantom stayed Active in the host's player set), and its own load stepped back 0.2 s late, because
      `join_speed::loading()` (`step <= 16`) reads false for steps 18 and 19, the first 0.7 s of every load.
      `join_speed::in_load()`: the last step seen is known and not 17 (`MOVE_MAP_STEP`, the in-world step). On the
      advance that leaves 17, in a session, the step hook sends the new progress kind `net_watch::KIND_LOADING` (32,
      id = `world_load::seq`); flag_sync's dispatch notes it (`partner_loading`) and the existing `KIND_LOADED` arm
      clears it (`partner_loaded`). net_watch's settled rule gains "another player is loading" (after the join test,
      before the player-set walk); a load word older than 30 s counts as done (`net: another player's load word is
      30 s old; counted as done`, at most 20 lines). This game's loading term is `loading() || in_load()`. An older
      partner sends neither word (today's behaviour) and logs `unknown progress kind 32` once per load of this game.
      `quick_net_tick`'s text names the partner's loads; defaults stamp `2026-12-05d`.
    - **"level now 0" after a grace repair.** The game lights the grace from the touch request on a later frame, so
      the level read in the same call was always 0. The repair line now says the touch was requested; the solo_rules
      tick (twice a second) reads the level once 3 s later (`solo_rules: grace F (entity E) level N 3 s after the
      repair`, in the same 200-line cap; at most 8 waiting, the oldest dropped; held while this game loads, dropped
      out of a session). Level 0 then means the repair did not take. `grace_list_level` is now also called from the
      tick (game thread, in the world), not only inside the grace check.
    - **`coop = off (no co-op password, ...)`.** Every leave sets the phase Off, and a too-short password stops the
      game at start. The text is `off (no session started yet)` before this process's first attempt, then
      `off (no session running; the last one ended)`.
    - **The Controller Settings picture probe.** Static (read-only): after its fourth hide call the dialog looks up
      `Win64` (`lea r8` at `0x1409693EF`) and calls `0x1409476D0` with it (at `0x14096940E`), not the hide call. At
      install the probe checks both in the image (no hook, no call); the Controller Settings line then ends `(no =
      not a picture in this PC layout; its PC picture is the Win64 node, set up by 0x1409476D0 and not probed)`, or
      `(no = not a picture in this layout)` when either differs. See item 95's third look.
    - **The guest's forwarded log is a sample.** It did not stop after 27 s: `+26923 ms` counted from a 20 s
      message-log window; the forwarded copy ran to the guest's leave, at most 32 lines and then 8 a second
      (1754 of about 12,700 lines). forward.rs counts queue drops (`queue_drops`); a forwarding client logs every
      60 s and when the link ends `coop: forwarded N line(s) to the host so far; L held back by the rate limit (8 a
      second), D dropped from the full queue — the host's copy is a sample, this log is complete` (its own log only:
      the coop module is not forwarded). The host's forwarded file header gains `sampled = yes: the guest sends at
      most 8 lines a second; its own log is complete` before its `privacy` line.
    - **Tests.** `join_speed::tests::the_load_starts_when_the_world_step_ends`, `net_watch::tests::
      a_partner_load_ends_with_its_word_or_after_30_s`, `the_progress_kind_for_a_load_start_is_free`, the settled
      rule's test with the new term, `solo_rules::grace_readback_tests` (2), `coop::tests::
      the_off_text_follows_the_first_attempt`, `the_forwarding_note_names_the_three_counts`, the probe line test
      (all four clear, the bracket either way), `session_probe::tests::an_identity_is_printed_as_its_tag_or_as_none`,
      the forwarded-file header test. No new hooked or called game address; `scripts/port/check-source.cjs` passes.
      Nothing of this ran in a game.
    - **Review fixes (2026-12-05, three reviewers).** (1) The "load started" word goes out only while the live switch
      `show_players` is on (`join_speed::load_word_due`), because show_players' "finished loading" word is sent only
      then: with `show_players` off, a start word alone held the partner's period at 33 ms for the 30 s expiry after
      every load. `show_players` off now leaves the partner's period as build 19 had it; its other receivers (horse
      re-send, grace map, spirit share) are unchanged. (2) A player's session goodbye also ends its load
      (`session_flow` calls `net_watch::partner_loaded`, whether or not the session_flow switch is on), and an expired
      load word logs the "30 s old" line only if its sender is still in this game's session roster
      (`lost_load_words`); a player who left mid-load is not a lost message. (3) `grace_list_level` reads the grace
      manager `[0x143D61EE0]` and its database `+0x88` first and does not call when either is missing (static,
      read-only: `0x1401C9B50` does not test the manager again after its error report, and the lookup `0x1401CAAD0`
      reads the database's list fields before its own test, so a call without them is an access violation that
      `catch_unwind` does not catch); the read-back line then reads `? (no grace list in this game right now)`. The
      SAFETY comment names both callers and the guards the tick relies on. New constant `GRACE_MANAGER_OFFSET` (data,
      read only; no new hooked or called address). Tests `the_load_word_goes_out_only_with_its_end_word`,
      `an_expired_load_word_of_a_player_who_left_logs_nothing`, `the_level_is_read_only_with_the_grace_list_there`.
      Not run in a game.

101. **The guest's cutscene always ends (2026-12-05, built, NOT run in game; spec
    docs/plans/2026-12-05b/01-cutscene-end-black-screen.md).** Owner, after the Gatefront grace: the guest was pulled
    into the host's Melina scene, followed the host's skip, then sat in black until Alt+F4 while the host saw the
    guest lose connection. Four parts: no world reset inside a scene, a bounded end wait, the host's scene end on the
    side channel, a log line for the network library's empty-pool close.
    - **The end wait (static, read-only).** The cutscene manager is `[[0x143D75AE8]+8]`; +0x14C bit 0 = playing.
      The end step `0x140AAC220` sets +0x14C bit 0x400 and stays while the world-ready check `0x140622A10(FieldArea)`
      returns false. That check has one caller (its return address `0x140AAC34F`). It needs this game's player
      (WorldChrMan `[0x143D6D018]` +0x1E508), FieldArea +0x118 at 0, the area chain `0x140622100(FieldArea, area)`
      (one caller, return address `0x140622B90`; it also asks the lighting done check `0x140647CF0`), and the end
      block at FieldArea +0x180..+0x18C; when it passes it clears that block (+0x180 u16 0xFFFF, +0x184 f32 0,
      +0x188 u32 0, +0x18C u8 0). An empty block (light id 0xFFFF, clock flag 0) passes that part by itself.
    - **The world reset's rebuild request.** `0x1405F48C0` sets WorldChrMan +0x1E524 to 1; the rebuild machine
      `0x14050F220` steps it 1 -> 2 -> 3 -> 0 over frames and polls the same geometry managers the area chain reads.
      The guest's "following the host's world reset" ran inside the Melina scene (the host's rest reset arrives
      while the guest still plays it), the leading suspect for the area chain staying false.
    - **The map exit.** InGameStep's map exit goes from 7 to 8 only when `0x140A9E560` (through `0x140AABB90`) finds
      the manager idle: queue count +0xB8 at 0 and +0x14C bit 0 clear. A scene stuck at 0x401 holds the trip home
      at 7, and `cutscene_watch`'s fade rescue needed "no cutscene playing", so nothing ended the black.
    - **The fade-in steps (research before F2).** `0x140AAC770` (IngameFadeInStartWait) and `0x140AAC6A0`
      (FinishWait) read none of the world-ready check's inputs (no player, area chain or end block test); they clear
      the state with the mask 0xFFFFFA04, bit 0 included. So a release after the end wait does not move the hang to
      the next step.
    - **The disconnect (static).** The reason 0x8000000800000000 has one producer in .text, set at `0x142043190`
      right after the close site `0x142043183` inside the receive deposit `0x142042DF0` (three jumps reach it:
      `0x142042FAE`, `0x142042FBF`, `0x142043058`). The deposit keeps its connection in rdi for the whole function;
      it closes it when the connection has no pool (`[conn+0x90]`) or the pool's free list (pool +0x20, allocator
      `0x1420436A0`) is empty. The pool's chunk size and count sit at +0x10/+0x14 (set by `0x1420436C0`). The
      deposit gets its connection as an argument from three thunks; that it is the same object net_watch's receive
      hook (`0x142646810`, rcx = connection + 0x20) sees was NOT confirmed, so the spec's periodic pool read (2b)
      was dropped and only the close hook ships.
    - **Run 33 / item 69 re-check (logs, read-only).** Item 69's guest leave (2026-12-02 19:48:17) carried MEMBER-LEFT
      r8 = 0x8000000800000000, the empty-pool close; so did the partner's leave of 2026-12-03 01:02:53 and three
      forwarded guest leaves of the 2026-12-01 rig runs. Item 26 read run 33's leave as the per-connection deadline
      (`0x1423FF640`, connection +0x558): that function is where the leave is decided (it sees the member's connection
      at state 0), but in every leave re-read here the connection had first been closed by the empty-pool deposit.
      No guest log of run 33 remains (the rig host logs of that day show only 0x80002005 / 0x80002009), so run 33
      itself stays unconfirmed; item 69's reading is corrected.
    - **No reset inside a scene (`solo_rules`, switch `reset_after_cutscene`).** A world reset that arrives while
      this game's scene plays or is queued, a load runs or the map exit is past 0 waits (`PendingReset`, one at a
      time, later ones counted); it runs once all three have been over 1 s (`unseamless_core::cutscene::reset_due`),
      and is dropped if this game loaded meanwhile or left that session role (`solo_rules: deferred world reset
      dropped (<why>) — ...`).
      Lines `solo_rules: world reset deferred (<why>) — ...` and `solo_rules: world reset — <why> (deferred X s; n
      reset(s) came in meanwhile)`. The host's death publish waits while the host is busy the same way. The host's
      own rest reset inside the rest step is unchanged.
    - **A bounded end wait (`cutscene_watch`, switches `epilog_bound`, `epilog_watch`).** A retn hook on
      `0x140622A10` (`EPILOG_READY_OFFSET`, 17-byte `EPILOG_READY_PROLOGUE`) calls the original first and acts only
      when called from the end step; a wrapping (retn) hook on the area chain (`AREA_CHAIN_OFFSET`, 15-byte
      `AREA_CHAIN_PROLOGUE`) calls the original and records its result (pass / fail) for the world-ready check's call
      (a jmp-back entry hook could not see the result). `unseamless_core::cutscene::end_wait_action` decides,
      at most once per scene: out of a session that the scene began in, 2 s (R2); the map exit at 5 or more, 3 s
      (R3); a session guest whose hold is the time / lighting part only (class pending), once the hold is 1 s old and
      the host's scene ended at least 1 s ago, else at 3 s (R1); any session hold, 20 s (R4). Plain single player keeps the game's own wait. A
      release clears the end block as the check does and returns ready; it logs `cutscene: closed this game's
      cutscene end (<rule>, class <c>, held X s) — <fields>` (WARN; the fields are read before the clears) and, for R2,
      R3 and R4 only, the player sees "The cutscene did not end on this game; it was closed." With `epilog_bound` off
      it logs `... would be closed by rule ... (switch epilog_bound off; it waits)`. Each end wait held over 0.5 s ends
      with `cutscene: end wait over after X s, class <c> (by itself | closed by rule ... | the scene went idle ...)`. Probe lines `cutscene: end wait X s — <inputs> — class <c>` (once a second on a change, 60 per
      scene, 600 per game): player, FieldArea +0x118, end block, area chain, WorldChrMan +0x1E524/+0x1E528/+0x1E530,
      WorldAreaTime `[0x143D70388]` +0x45/+0x28..+0x30/+0x114, the graphics byte `[[[0x143D82150]+0x10]+0x720]+0x30`,
      the lighting controller `[0x143D70410]`; its pointers are checked once per pointer, not per load. A trip home
      still at its map exit after 10 s, out of a session and not in a load, logs every 10 s (30 lines).
    - **The host's scene end on the side channel.** Progress kind 33 (`KIND_SCENE_END`; 29 and 32 are taken): the
      host sends it when its scene goes idle; flag_sync's dispatch hands it to `cutscene_watch::on_host_scene_end`.
      `net_trace`'s read hook also records every 0x66 read (only the host sends 0x66 in a session). Either counts as
      "the host's end" for R1 only if it came after this game's scene started. An older partner logs `unknown
      progress kind 33` and R1 falls back to 3 s.
    - **The fade rescue alone (`fade_rescue_alone`).** The rescue's calm test is now this game's own state (player
      active, not loading, map exit none or 0, no scene playing or queued), not "in a session", so a guest dropped out
      of its session is rescued too. In a session (lobby Host or Client) protocol 6 is still required (Run 34).
    - **The empty-pool close line (`net_watch`, switch `recv_pool_watch`, log only).** A jmp-back hook at
      `0x142043183` (`POOL_CLOSE_OFFSET`, 23-byte `POOL_CLOSE_PROLOGUE`, registers untouched) logs at most 8 lines a
      game: `net: the network library closed a connection (<address>) for an empty receive pool (<pool null, or free
      list empty / not, chunk size, count>; lobby L, cutscene C)`. The peer is not named (its field is unknown); the
      MEMBER-LEFT line that follows names it.
    - **Switches and tests.** Live switches 112-116 `reset_after_cutscene`, `epilog_bound`, `fade_rescue_alone`,
      `epilog_watch`, `recv_pool_watch`, all on, appended after `no_multiplay_walls`; defaults stamp `2026-12-05e`.
      Hooks are installed at start when their switch is on. `join_speed::map_exit_state()` exposes the last map exit
      state read (no new read). Tests `unseamless_core::cutscene::tests` (11: the spec's eight plus
      `plain_single_player_keeps_the_games_own_end_wait`, `only_the_time_and_lighting_part_makes_a_pending_hold`,
      `a_host_end_before_this_scene_does_not_count`), `cutscene_watch::tests` (8), `net_trace::tests::
      only_a_read_cutscene_end_counts_as_the_hosts_end`, `net_watch::tests::
      the_pool_close_line_names_the_pool_and_the_moment`, `solo_rules::live_default_tests::
      the_cutscene_end_switches_sit_at_their_own_names`. `scripts/port/check-source.cjs` lists the three new
      prologues as matches. Nothing of this ran in a game.
    - **Review fixes (2026-12-05, built, NOT run in game).** (1) The release WARN reads its probe fields before the
      clears (it showed the cleared block). (2) R1 means "1 s after the host's end": the hold 1 s old and the host's
      end at least 1 s old (the code had released on the call the end arrived). (3) The trip-home watch also needs
      "not in a load": the map exit state is the last InGameStep update's and stays non-zero through a load or the
      title screen. (4) The 60 probe lines are per scene (a later hold in the same scene carries the count on). (5)
      The end summaries name the class of the last "no". (6) Only the area chain's bytes differing (or its hook
      failing) no longer leaves the end wait unhooked: the check is wrapped alone, the chain reads "unhooked" and no
      end wait is closed (`would be closed ... (the area chain is not hooked; it waits)`). (7) This item said
      "jmp-back hook" for the area chain: it is a wrapping hook (above). (8) The probe's pointer checks are once per
      pointer (they ran in the cutscene step after every load). (9) R1 releases no longer show the player message
      (logged only): a healthy pending hold may be cut, see below. (10) The fade rescue keeps the protocol-6 test in
      a session. (11) A host's deferred "a guest rested" reset dropped for the host's own load is still published to
      the guests (the load reset only the host's world). Tests `cutscene_watch::tests::
      a_trip_home_is_watched_only_in_the_world_step_out_of_a_session`, `an_end_summary_names_the_class`,
      `only_releases_beyond_r1_show_the_player_message`, `the_probe_budget_is_per_scene_not_per_hold`,
      `the_rescue_keeps_the_session_protocol_test`, `solo_rules::live_default_tests::a_hosts_dropped_reset_is_still_published`,
      and `unseamless_core::cutscene::tests::a_pending_hold_releases_1_s_after_the_hosts_end_or_at_3_s` extended.
    - **Second review fixes (2026-12-05b, built, NOT run in game).** (1) "At most one release per cutscene" counted
      busy stretches: the scene count went up only when the manager turned busy, and a queued scene (its request
      count at +0xB8) keeps it busy between chained cutscenes (the Scion's loss), so after the first one's release the
      second's end wait had no bound at all (R1-R4 skipped). The count now goes up each time +0x14C bit 0 turns on (an
      unknown read is not a new cutscene), and the host's end counts from that cutscene's start; the busy signal still
      drives the deferred world reset and the fade rescue. Test `cutscene_watch::tests::
      chained_cutscenes_each_get_their_own_end_wait_bound`. (2) A deferred world reset still ran (and on the host was
      still published) after the switch `rest_resets` was turned off: in a session a waiting reset is now dropped
      while the switch is off (`deferred world reset dropped (...) — switch rest_resets off`), like the host's death
      publish.
    - **Open (needs a live run).** R1 can still close a guest's pending hold that would pass by itself: when the host
      skipped, its end is already old, so R1 fires 1 s into the guest's hold, and R1_MAX is 3 s. Build 20's healthy
      end waits took 3.7 s (host, Scion loss) and 5.5 s (guest, Scion loss: it read the host's 0x66 as the wait began
      and its map changed m10_01 -> m18_00 while it held); their class was not logged. The receive pool lasted about
      5.3 s after build 20's stuck 0x401, so R1 cannot simply wait past 5.5 s. The `class` in the probe and summary
      lines of the next run (the Scion loss replayed, Melina at Gatefront) decides it: if a healthy guest hold reads
      `pending`, R1 needs a "still moving" test or a later bound (an owner decision on the trade-off).
    - **Probe 2b re-tried (static, read-only).** Two of the deposit's callers (`0x14263F870`, `0x142640F00`) are
      callbacks that `0x14263FE60` / `0x142641A30` put into a callback table with a context pointer, handed to the
      deposit as its connection; the third (`0x1426425D0`, a virtual method at slot +0x20) finds the connection in a
      list by a key at +0x78. The receive function `0x142646810` calls its stored callbacks with the context at
      `[rcx+0x38]`. The deposit's connection is most likely that context, not `rcx - 0x20`; not proven, so 2b stays
      dropped until a run logs `[rcx+0x38]` beside the close hook's connection.

102. **Door, lever and other "Open" prompts for the guest (2026-12-05, built, NOT run in game; spec
    docs/plans/2026-12-05b/02-guest-door-prompts.md).** Owner, build 20: "The guest didn't get the prompt to open
    doors." Behaviour on the guest's game only, in memory only; nothing in the game's files changes.
    - **Live (build 20).** At the join the game's own common event 710 set event flag 200 off and 201 on on the guest
      ("is this my world" answered 1 there; on the host it answered 0 and 200 went on); nothing turned 201 off. At the
      Chapel exit (row 7200) and the Limgrave exit (row 7201) the guest's finder chose the door with clean inputs
      (in reach, its own player as the actor, entry state watch, enable 1, menu gate 0, idle word 0, no camera
      override); the guest logged no press. The finder's old "press" field is the button manager's "pressed this
      frame" answer (`man+0x84`): 0 both for no prompt and for a prompt not pressed.
    - **The prompt gate (static, read-only).** `0x140A64680(man [0x143D75498], abp id, ...)` looks up the
      ActionButtonParam row, takes its invalid flag at row+0x38 (-1 counts as 0), runs the global disables
      (`0x140A656D0`), then asks EventFlagMan (`[0x143D6F4D8]`, through `0x1405D2630`) whether that flag is on; on,
      it returns "no prompt" before the registration `0x140A65870` and the press answer `0x140A65460`. The row's ride
      and crouch bits (row+0x33) can only force "blocked"; category 11 (row+1) skips the HUD-byte test; the greyout
      flag (row+0x3C) is asked the same way after it. Nothing on this path reads the session, the world owner or the
      character type: the base game's "only the world owner opens doors" rule is made through a data flag.
    - **The rows (static, the installed regulation read in memory only by the spec's judge; nothing written).** 39
      rows carry invalid flag 201: 1050; the doors 7200, 7201, 7202, 7210, 7220, 8000; 8400-8403, 8420, 208405;
      9230, 9280, 9527; 9600-9660 and 9700-9750; 208700-208710 and 209600-209620. Rows 7300, 7301, 7320 use flag 202
      (event 711's multiplay state; never on today, solo_rules answers its test as solo on both games). Pickup row
      4200, row 1000 and row 6001 have invalid flag 0. The library's ACTIONBUTTON_PARAM_ST puts `invalid_flag` at
      +0x38 (its field order), checked once at run time against the raw u32 of row 7200.
    - **The shown prompt (static, read-only).** The registration keeps one node per category in lists at
      `man+0x8/+0x10/+0x18` (node+0x8 the row id, node+0x20 a flags byte). The manager's update `0x140A65F70` clears
      `man+0x20` and sets it to the registered node whose +0x20 byte has bit 0x4 (the prompt shown); the press answer
      needs that bit.
    - **Change (`guest_objacts.rs`, live switch `guest_objacts`, index 117, stamp `[defaults 2026-12-05f]`).** While
      this game is a lobby Client in the host's world (GameMan+0xBCA not 0) and in gameplay, every ActionButtonParam
      row whose invalid flag is 201 gets invalid flag 0 (chosen by value; the ids are logged), through the SDK's
      SoloParamRepository behind the loaded-param guard (`solo_param_holders[36]` has a res cap). Again after each
      new load (`world_load::seq`) and when a changed row reads 201 again (a regulation re-apply). The old values are
      kept in memory; each row still at 0 gets its old value back when the session ends, the role changes (host, or
      a Client back in its own world) or the switch goes off; a row that reads anything else is left as it is and
      logged (at most 20 lines). Rows gated by 202 are left alone and listed once. The flags 200/201/202 and event 710
      are never touched, nor the host's rows. Runs every 30 frames; a layout mismatch or an unreadable param changes
      nothing (one line each).
    - **Probes.** objact_watch's finder line gains the candidate row's invalid flag and its value (the game's own flag
      when guest_objacts opened the row: `invalid flag 201 = on (opened: the row reads 0)`), `pressed this frame`
      (was `press`) and `shown row {id (flags) | none | ?}` (read once per frame from `[0x143D75498]+0x20`; the
      manager checked once per load and pointer, a node once per load and node, see the review fixes; a change of it
      writes a line for a sub-manager with a candidate).
      door_watch's script dumps, under `script_watch`: a dumped event whose 3[0] / 1003[1] / 1003[2] flag test
      (flag id at argument +4) reads 200, 201 or 202 is named once per event id (`door_watch: event {id} tests flag
      {f} (instruction {bank}[{op}], #{i})`, 200 lines and a cap line).
    - **No new game call or hook** (the shown-prompt read is a data static; no new `*_PROLOGUE`).
    - **Tests.** `guest_objacts::tests` (the spec's seven, plus the layout check, the reasons' words and the id list),
      `objact_watch::tests::the_shown_prompt_counts_only_with_a_candidate`, `the_invalid_flag_reads_the_games_own_flag`,
      `door_watch::tests::a_world_flag_test_is_named_once_per_event`,
      `solo_rules::live_default_tests::the_guest_objacts_switch_sits_at_its_own_name`.
    - **Review fixes (2026-12-05, NOT run in game).** Five reviewer findings, all real. (1) The restore line accounts
      for every kept row: `rows_to_restore` returns back / changed by someone else / already at the game's value (a
      re-apply) / no longer found, and the line adds the last three when not empty. (2) Restore stays guarded by the
      loaded-param check alone (rows go back at once at the title screen; the SDK's panic is the unwired holder, which
      that check refuses); the re-apply read now runs only in gameplay. (3) The unreadable-param retry window (5 s
      tries for 60 s) starts again in each load (`Unreadable { load, since, last }`). (4) The opening test carries
      invalid flag 6001. (5) objact_watch's shown node no longer asks the OS at each new prompt: `NodeSeen` remembers
      the nodes accepted in this load, uses `door_watch::readable_cached` (never asks the OS) first and asks the OS
      about at most 4 new nodes per load; beyond that a node reads `?` with one line per load. Static: the
      registration `0x140A65870` reuses a node from the manager's lists before it allocates a 0x78-byte one, and the
      update `0x140A65F70` moves nodes between the lists without freeing them. Tests
      `a_reapply_before_leaving_reads_in_the_restore_line`, `a_new_load_gets_its_own_retry_window`,
      `objact_watch::tests::a_shown_node_asks_the_os_at_most_once_per_load`.
    - **Open (needs a live run).** A guest-started press completing on both games has never been seen live; a lift
      pulled by the guest is untested (its script answers stay the host's); which talk scripts read 200/201 is not
      known (the new line covers map scripts only); the guest's regulation is assumed identical to the host's;
      whether 4 node checks per load name the Chapel door's prompt (else `shown row ?` and the budget line).
103. **The dead guest back about 5 s after the Grafted Scion's scripted loss (2026-12-05, built, NOT run in game; spec
    docs/plans/2026-12-05b/03-scripted-loss-return.md).** Owner, build 20: "The guest spawned in about 15-20 seconds
    in after the grafted scion cutscene, but they should spawn in with me instead right away.."
    - **Live (build 20).** The guest came back by itself (item 97 worked), 19.45 s after the host's cutscene end:
      14.96 s of the host's fight mark's 15 s tail ("fight off (no boss bar of this area for 15 s)" at 04:40:03.842,
      H:10331; cutscene 2 ended at 04:39:48.880), about 0.5-0.7 s waiting for the next once-a-second place, 3.79 s of
      the guest's own respawn load. The host's slot 0 kept the Scion's handle 0x0a01000010100001 and read "its boss is
      in another area" from 04:38:52.1 (H:9284), during cutscene 1, when the host's block became 0x12000000.
    - **The chained cutscenes (live).** The scripted loss plays 10010000, then 60430000 sent by event 18000020
      (H:9479). The gap between them: about 40 ms on the host (H:9323/9483), about 70 ms on the guest (0x0 at G
      04:39:01.500, 0x1 at 01.572; G:8743/9037). Both of build 20's quiet releases tested only this frame's
      `!playing`: with the fight mark dropped early the map path would have fired in that gap and the guest would
      have lost cutscene 2.
    - **Change (`boss_rules.rs`, live switch `scripted_loss_ends_fight`, index 118, stamp `[defaults 2026-12-05g]`).**
      Host side (every game for its own living player, with `fight_needs_boss_here` on): the fight mark drops at once
      when a boss bar slot's boss map (the handle's high dword) is in `SCRIPTED_LOSS_BLOCKS` (the Chapel, 0x0A010000),
      this player stands in another area (`block >> 24`), no bar of this area counts, and that slot's handle is one of
      this fight's own bosses (`FIGHT_BOSSES`: the slots that counted on the last frame any did; a stale Scion slot
      never ends a later fight). The stale slot keeps the rule true until the next load, so the cutscene clause cannot
      re-arm the mark. Edge line `fight off (this player left the scripted loss's map 0xa010000 for 0x12000000)`.
      Every fight-off edge clears respawn_target's `LAST_SENT` (`send_soon`): the place goes out on the same frame's
      tick, still only while another player asks or is dead. Guest side (every held death): both quiet releases (the
      trip path and the map path) wait until this game's cutscene has been off `RELEASE_QUIET` 1 s
      (`NO_CUTSCENE_SINCE`, set at the top of each frame; `cutscene_over`); every quiet release comes at most 1 s
      later; the held line reads `cutscene playing` / `cutscene off {s} s`; `a quiet release waits for this game's
      cutscene to stay off 1 s` once per hold. Other bosses keep the 15 s tail; `LAST_FIGHT` (the own death hold) is
      unchanged. Off: build 20 exactly (the probes still write).
    - **Review fix (2026-12-05b).** As first built, the map path waited for the cutscene only with
      `fight_needs_boss_here` also on (build 20's `rule &&`), so with that switch off the switch's promise (both paths
      wait) was false. Now `move_waits_for_cutscene(rule, wait) = rule || wait`: with `scripted_loss_ends_fight` on the
      map path always waits for `cutscene_over`; with it off the map path is build 20's (`fight_needs_boss_here &&
      playing`). Test `the_map_release_waits_for_the_cutscene_with_either_switch`.
    - **Probes.** `boss_rules: a boss bar's boss is in an area this player left (map ..., this player ...) — not a
      scripted loss, the 15 s tail applies` (a slot found in another area during a fight's cutscene, its map not in the
      list; once per fight, at most 20 a game); `respawn_target: sent this player's place: block ... pos (...) fight
      ...` (on a change of block or fight, at most 50 a game).
    - **No new game call or hook** (no new `*_PROLOGUE`). follow_host.rs: comments only (the host's move at its
      cutscene end now carries fight 0 and takes the ordinary branch: a trip that has already arrived, and a living
      guest left in the Chapel is warped after its own cutscene).
    - **Tests.** `boss_rules::tests` `a_scripted_loss_is_left_only_by_its_own_area`, `only_this_fights_own_boss_ends_it`,
      `leaving_a_scripted_loss_ends_the_fight_but_a_phase_change_does_not`, `the_fight_off_line_names_its_reason`,
      `a_quiet_release_waits_one_second_after_this_games_cutscene`,
      `the_cutscene_clock_starts_at_the_first_frame_without_one`, `the_not_a_scripted_loss_probe_names_only_other_maps`,
      `the_scion_replay_ends_the_fight_when_the_host_leaves_the_chapel` (build 20's instants: on, the fight is off from
      t0+52.3 s; off, on until t0+124 s), `a_held_guest_never_releases_between_the_two_cutscenes`,
      `the_map_release_waits_for_the_cutscene_with_either_switch`;
      `respawn_target::tests::a_sent_place_is_logged_when_its_block_or_fight_changes`, `send_soon_makes_the_next_tick_due`;
      `solo_rules::live_default_tests::the_scripted_loss_switch_sits_at_its_own_name`.
    - **Expected (prediction on build 20's timings).** The guest's release about 1 s after its cutscene 2 ends (G
      04:39:56.2), its load done about 5.3 s after the host's cutscene end, before the host first moved.
    - **Open (needs a live run).** Whether a real phase change ever crosses an area with the phase-1 boss still there
      (the probe); the longest gap between chained cutscenes (only this chain seen; a gap over 1 s would still split
      it); whether the synced cutscene always carries the dead guest's body (the trip path covers both); beating the
      Scion instead of losing.
104. **A held death spectates the living player when the game ends the death animation, not 4 s later (2026-12-05,
    built, NOT run in game; spec docs/plans/2026-12-05b/04-spectate-at-death-end.md).** Owner, build 20: "The guest
    experienced a death in the grafted scion fight, and after a short delay they spectated the player. Instead, right
    as the player animation finishes dying, they should spectate the other player instead of the short delay."
    - **Live (build 20, guest clock).** 0 HP at 04:38:26.705 ("fight off (this player died)", G:8337); the game's
      death mark and the hold at 04:38:30.539 (G:8374), 3.83 s later; "spectating the partner (after the death
      animation)" at 04:38:34.540 (G:8404), 4.001 s after the hold: build 20's own `SPECTATE_AFTER` timer.
    - **Static (read-only, 2.7.2.0).** The death watcher's poll `0x1405AC380` calls the death sequence's first step
      (`0x14059FB20`, hooked since test 1) only once `0x1403F4740` reads the death mark: a plain bit test (ChrIns+0x58,
      then +0xC8, then the dword at +0x24, bit 0), no timer (bytes re-checked for this item). The bit is set only in
      `0x1403FCE20` (from `0x1403EDA70`), reached from the anim-event handler (`0x140428E70` -> `0x1403EDB60`: an
      ordinary death, the death animation's own end), the kill-volume code (`0x14042BB50`), and the HP-0 handler
      `0x1403F8550` only under a per-character flag or a virtual check (falls, kill volumes: at about 0 HP). The ChrCam
      type switch at `0x1403B1549` enters type 7 (the death camera) on the fall camera request: `0x1403F3A50` reads
      ChrIns+0x1C8 bit 2 (re-checked: a byte read, shift by 2, mask 1), called at `0x1403B14DA` on the character
      passed to that camera code. Re-traced in the review (direct call sites only): `0x1403FCE20` sets the dword bit
      unconditionally after two calls of its own; its four direct callers are `0x1403EDA70`, its twin `0x1403EDB60`
      (both return at once on a set mark), `0x1403EE830` (tail-jumped from `0x1405EEC10`) and a site at `0x1403F536C`
      inside a split function (chunks from `0x1403F5279`, not named); `0x1403EDA70`'s callers are the three the judge
      named (`0x1403F8550` at `0x1403F85D3`, `0x140428E70` at `0x140428F7B`, `0x14042BB50` at `0x14042BCAE`) and a
      fourth, `0x1403E93C0` (no direct call: reached through a table); the anim-event handler `0x140428E70` also
      tail-jumps to `0x1403EDB60` (`0x140428F41`). The watcher poll `0x1405AC380` calls the bit test at `0x1405AC466`
      and `0x140595510` at `0x1405AC533` (confirmed). So the mark is not only the death animation's end: what set it in
      a given death is for the live timing lines; the code does not depend on it (it spectates at the hold).
    - **Change (`boss_rules.rs`, live switch `spectate_at_death_end`, index 119, stamp `[defaults 2026-12-05h]`).**
      `spectate_due(held_for, at_end) = at_end || held_for >= SPECTATE_AFTER_OLD` (4 s, the renamed build 20 timer):
      with the switch on, `early_frame` spectates on the first frame after the hold, still after every release check;
      the camera is never written inside `gate_start` (the game's event poll). `DEAD_AT` is stamped in `frame()` on
      this player's first frame at 0 HP (`dead_at_step`: kept while dead or during a load, cleared when alive) and
      copied into the hold (`try_lock` in the event poll: busy = unknown). Off: build 20's 4 s.
    - **Log lines (whatever the switch says).** The hold line ends `— the game marked the death done {s:.2} s after 0
      HP` (or `— 0 HP time unknown`); `spectating the partner ({a:.2} s after 0 HP, {b} ms after the game's death mark,
      camera type {t})` with the type read just before the reset leaves type 7. Camera probe (`cam_probe`, once per
      hold, at most 20 lines a game and a cap line): for 2 s after spectating began, the first frame ChrCam+0x7C reads
      7 with the override set: `the camera went to type 7 {ms} ms after spectating began (fall camera request {0|1},
      override {ptr:#x})`, else `the camera stayed out of type 7 for 2 s after spectating began`.
    - **Review fixes (2026-12-05).** (1) A hold released inside the probe's 2 s (a boss kill, a grace rest, a trip)
      dropped the probe before its line: `release_early` now writes `the camera stayed out of type 7 for {ms} ms after
      spectating began (the hold was released first)`, or `no camera probe for this death (the hold was released before
      spectating began)`, through the same cap (`cam_probe_release_text`). (2) The camera reads asked the OS through
      `door_watch::readable`'s 1 s answers, so the cut frame and the probe's 1 s and 2 s frames could each stall the game
      thread 6-17 ms per question: the WorldChrMan, ChrCam and player links now go through `CAM_KNOWN`
      (`door_watch::Known<3>`, keyed by `world_load::seq()`, `try_lock`: busy = unknown), checked once per load and
      pointer, first on this player's 0 HP frame in a session (`cam_warm_due`), so the cut and the probe ask nothing.
      Rejected: "off is not build 20 exactly" for the probe itself (the spec writes the timing and camera lines whatever
      the switch says, by design).
    - **No new hook, no new game call** (no new `*_PROLOGUE`); new reads only: ChrCam+0x7C (already written by the
      camera reset) and this player's ChrIns+0x1C8.
    - **Tests.** `boss_rules::tests` `spectating_starts_at_the_games_death_mark`,
      `build_20s_death_spectates_one_frame_after_the_mark`, `zero_hp_is_stamped_on_the_first_dead_frame`,
      `the_timing_lines_read_as_specified`, `the_camera_probe_sees_type_7_only_with_the_override_within_2_s`,
      `a_release_inside_the_probe_still_writes_the_camera_line`, `the_camera_reads_ask_the_os_once_per_load`;
      `solo_rules::live_default_tests::the_spectate_at_death_end_switch_sits_at_its_own_name`.
    - **Expected.** The dead player's camera cuts to the living player at the game's own YOU DIED moment (one frame
      after the hold line); a fall or kill-volume death cuts at about 0 HP. Disproven by a spectate line more than about
      100 ms after the mark with the switch on.
    - **Open (needs a live run).** Whether the game puts the camera back into type 7 after the cut (falls: does the
      request bit stay set?); whether the owner still sees a wait (then it is the game's part, 0 HP -> the mark,
      2.85-5.99 s across the five held deaths the spec's judge measured, which the timing lines now log); host deaths (none held in build 20).

105. **Melina's first meeting and Torrent for both: probes only (2026-12-05, built, NOT run in game; spec
    docs/plans/2026-12-05b/05-melina-torrent-probes.md).** Owner, build 20: "the guest sat at the grace and did not
    start the cutscene for it. When the host sat down, the guest was pulled into the cutscene". Owner's rule: Melina's
    Torrent offer is the first shared-progress case (both players get Torrent). No behaviour change in this build.
    - **Event 950 (live, build 20's dump in both logs, decoded).** Common event 950 ends at once with flag 951 on. Else
      it registers: "is this my world" (3[26], group 10); the player 10000 within 2 m of one of eight graces (3[3],
      groups 1-8: entities 1042361950, 1043371950, 1046381950, 1041381950, 1044351950, 1042371950, 1044341950,
      1043351950); flag 9000 on (3[0], group 11, with the OR of groups 1-8); the counter 955 (3 bits) == 2 and >= 3
      (3[12], groups 12 and 13). Group 14 = 10 AND 11 AND (12 OR 13 OR grace 2 OR grace 6); the main group waits for 14
      or 3 s (1[0]) and the event ends if 14 failed. If it passed: 9001, 951, 953 and 9021 on, a short-warp skip per
      grace, cutscene 6042000N to player 10000 with method 16 (2002[3]), a warp and a camera per grace. Its steps after
      instruction 80 were not in build 20's dump (the dump stopped at 80).
    - **The 9000 window (live).** A guest's quick rest at The First Step turned 9000 off 2.6 s after sitting, before the
      followed reset that restarts its 950 (04:41:57.3 vs 04:41:59.3): even with "my world" forced, the guest's 950
      would miss its own rest. On a Client "is this my world" reads 0 (G:5698), so a guest's own rest never starts it.
    - **`LOAD_SETTLE` (static).** 951 and 953 came on 0.28 s after the host's rest reset; Emevd story flags within 10 s
      of a reset count as setup (flag_sync.rs `LOAD_SETTLE`), so they never reached the guest. Melina's conversation
      flags 4651-4653 were applied on the guest as story flags (the host cleared them at 04:46:09).
    - **Static answers (dumpbin read-only, output in the scratchpad only).** (a) The guest's 0x68 consumer
      `0x14058A4B0` (rcx = the event system `[0x143D6EC60]`, lobby 6 only) queues the read 0x68s and handles one a
      frame while its count +0x48 is not positive and the cutscene manager's check `0x140A9E4C0` says no; it looks for
      a running event with the message's event id (+0) and key (+8, the sender's event+0x38) in the system's two lists:
      none -> it plays the message's cutscene id (+0xC) directly (`0x1405F4CD0`, edx 0: build 20's guest, G:20104);
      found and no wait stored (+0xF0 null) -> the message stays queued for the next frame (an early 0x68 waits for
      the event to reach its wait); a stored wait with the same id (+0xE0) and key (+0xE8) -> the event's vtable +0x60
      resumes the stored instruction (+0xFC) and the wait is emptied (`0x140589040`: +0xF0 0, +0xFC -1); another
      event's wait -> the message is dropped. The slot is ONE wait (`0x140588A20` stores id and slot, key, a copy of
      the arguments, their length, the instruction index). (b) The host's 0x68: the bank-2002 handler builds {event id,
      slot, key, the cutscene id its play `0x140573C60` returned} and calls the send `0x140CA39A0`; the guest's direct
      play passes rcx = a block whose first dword is the cutscene id, edx 0, r8 = rcx+8 (a zeroed dword). Whether the
      mod's tick may call either: answered after the review (below). (c) Whether the host's skip (0x39) and end (0x66)
      work for a play no event started: answered after the review for the host side (below). (d) The handler
      `0x140573960(rcx = the bank, r8 = the event, xmm1)`: the instruction at `[event+0xD0]` (+4 index, +8 argument
      length, +0x10 argument offset), the arguments at `[event+0xD8]` or resolved by `0x140CE3A30` from
      `[event+0xC8]` (its +8 data, +0x78 the arguments' base) plus that offset; lobby word 3 = play and send, 6 =
      `event+0xE8` = 1 and store the wait, else play locally. Also: the condition tests are called by the group
      evaluator `0x1405835D0` with r8 = the event; `EcTestDistance`'s test `0x14057B770` (+0x2C entity A, +0x30 entity
      B, +0x34 radius) and `EcTestEventValue`'s test `0x14057D0D0` (+0x28 flag, +0x2C bits, +0x2D comparison, +0x30
      target) keep their verdict in bit 0 of +0x18.
    - **Change (log only, live switch `melina_watch`, index 120, stamp `[defaults 2026-12-05i]`).**
      - flag_sync.rs: every direct item give (`0x1405EBC80`) before the session check: `flag_sync: item give: category
        {c} id {id} x{q} (caller rva {r:#x}, lobby {l})` (this mod's own copies marked), at most 300. At each of event
        950's cutscene messages (the host's 0x68 send, the guest's 0x68 read, event 950's bank-2002 instruction):
        `flag_sync: cutscene message for event 950 — here 9000 {v} 9001 {v} 9021 {v} 951 {v} 953 {v} ({why})`, at most
        60. Flags 4651, 4653 or 4681 set by Talk (in a session) call talk_sync.
      - cutscene_watch.rs: a log-only jmp-back hook on the bank-2002 handler (`CUTSCENE_EVENT_PROLOGUE`, 20 bytes since the review):
        `cutscene: event instruction (bank 2002) in event {e}: args {hex} (lobby {l}; 2002[{i}], {n} argument bytes,
        cutscene {c} method {m}; event slot {s} key {k:#x})`, at most 100. Each 0x68 this game reads (net_trace's read
        hook calls in): the message and the wait slot at the read and when it next changes (at most 3 s later), whether
        a wait was stored, and what the consumer does with it by (a), at most 100.
      - door_watch.rs: event 950 is dumped to its end (up to 400 instructions, header `dumped to its end`).
      - solo_rules.rs: two log-only wrappers (call the original, then read): `STORY_DISTANCE_TEST_PROLOGUE`
        (`0x14057B770`) and `STORY_VALUE_TEST_PROLOGUE` (`0x14057D0D0`), acting only for event 950 (`STORY_REST_WATCH`,
        the asking event's vtable and id); "is my world" comes from the existing log, flag 9000 is read with the game's
        getter in that same call (the flag test itself is not hooked: hot). Per restart generation (load number, world
        resets this mod ran or followed) the first answers and every change: `solo_rules: story rest event 950, reset
        generation L{n}.{r}.{k}: my world {v}, resting (9000) {v}, near grace 1 {v} ... 8 {v}, counter 955 (==2) {v} (>=3)
        {v} -> {passes | ends (...) | unknown (...)}`, written from the per-frame tick, at most 100.
      - talk_sync.rs: the update hook keeps each talk script's values (ESD id, block, instance, active, base talk id,
        line) for 250 ms; the flag line `talk_sync: flag {f} set by Talk — active talk scripts: {esd} block {b:#x}
        ({grace|npc}[, updating now]) talk {base} line {l}; ...`, at most 20. "grace" = the script's talk instance
        asked env 37 / 38 in this load (solo_rules' talk question log, in a session).
    - **Failure paths.** A prologue mismatch: that hook is not installed and one line says so; the other probes run.
      Nothing here writes game memory or calls a game function beyond the flag getter (already used by flag_sync).
      `melina_watch` off in the switch file at start: the three hooks are not installed (build 20's code path).
    - **Review fixes (2026-12-06; seven findings, all real; built and gated, NOT run in game).** (1) One host message
      wrote two flag lines (the bank-2002 handler calls the send inside the same call): `flag_sync::melina_line_due`
      writes one line per message (same values within 1 s = the same message; a changed value always writes). (2) The
      play request now also triggers the flag line for cutscenes 60420000-60420007 (its rcx block starts with the id).
      (3) A restart no counted reset started (a solo rest) began no generation: a test after 1 s without one
      (`STORY_RESTART_GAP`) is a restart; the generation reads `L{load}.{resets}.{restart}`. (4) The condition test hooks
      were not in the switch table and always installed, and the distance test's check covered 9 of the 14 bytes the
      hook moves: `STORY_DISTANCE_TEST_PROLOGUE` 14 bytes, `CUTSCENE_EVENT_PROLOGUE` 20 (its moved bytes end in a
      rip-relative load); `solo_rules::melina_watch_off_at_start` reads the switch file once at install and leaves the
      three hooks out when it says off. (5) talk_sync's list keeps active scripts only (inactive updates never push one
      out). (6) The bank-2002 line names the target (third argument word). (7) The bank-2002 hook asked the OS up to five
      times per instruction (6-17 ms each): the handler itself reads the event, its instruction and the script data
      (`0x140573960`, `0x140CE3A30`), so those are read without a question; the argument bytes on the script path only
      inside the file's argument data (header +0x70, public EMEVD layout, inferred), a substituted copy after at most
      one question. Tests `one_message_writes_one_flag_line`, `a_restart_the_mod_did_not_run_is_a_new_generation`,
      `the_switch_file_is_read_for_one_switch_at_start`, `inactive_updates_never_push_out_an_active_script`,
      `instruction_arguments_are_read_only_inside_the_file`, the event instruction line test extended.
    - **Static (b), after the review (read-only).** The play `0x1405F4CD0(rcx, edx, r8)`: rcx = a block whose first
      dword is the cutscene id; edx = the play's flags (the bank passes the method, the guest's direct play 0); r8 = a
      block whose first dword is an entity id or 0 (not 0: that character is found through `0x1405EF480` and added to
      the request). It builds the request on its stack and hands it to the cutscene manager (`[0x143D75AE8]`,
      `0x140A9E5B0` -> `0x140AABAB0`: one allocation and an append to the request list +0xC0, count +0xD0); it takes no
      event (the event's +0xE8 and its wait come from the bank's play `0x140573C60` around the call). The send
      `0x140CA39A0(rdx = {event id, slot, key, cutscene id})` walks the session manager's member entries (+0x78..+0x80,
      0x100 apart), skips an entry with byte +0xEE set, and sends type 0x68 (16 bytes) through `0x140CB2130`. Neither
      takes a lock; each goes to the "singleton missing" error path `0x141EBCD00` with a null singleton. So the tick may
      call either on the game thread only (where it already runs the world reset), the singleton checked first, outside
      a load and a map exit. Not proven live.
    - **Static (c), after the review (read-only, host side).** The skip and end messages are the cutscene manager's,
      made from the scene it plays, never from an event: at a scene's end (`0x140AAC064`-`0x140AAC154`) the host
      (session check `0x1409FA8C0`, lobby word 3) sends 0x39 and then 0x66 to all (`0x140CB2450`), 4 bytes each: the
      cutscene id kept at manager+0x148; the host's skip (`0x140A9E5D0` -> `0x140AABC90`, matched by cutscene id) sends
      0x39 with the playing scene's id (`0x140AAE094`). So a host play no event started sends the same skip and end. The
      guest's 0x39/0x66 readers were not located (no plain type immediate); live, build 20: the guest's scene was a direct
      play with no event (G:20104) and followed the host's skip.
    - **Tests.** `solo_rules::live_default_tests::the_melina_watch_switch_sits_at_its_own_name`;
      `solo_rules::story_rest_tests` (5); `flag_sync::melina_watch_tests` (2); `cutscene_watch::tests`
      `the_event_instruction_line_names_the_cutscene_and_method`, `a_read_is_matched_against_the_one_stored_wait`,
      `a_read_line_waits_for_the_slot_to_change`, `the_read_line_reads_as_specified`; `door_watch::tests::
      a_story_rest_event_is_dumped_to_its_end`; `talk_sync::melina_watch_tests` (4); `net_trace` cutscene start test.
    - **Next run (after item 101).** The host sits first at Gatefront; the scene plays on both; the host accepts
      Torrent with the guest present. Read: the give line of goods 130 (caller rva; whether flag_sync copied it), the
      acceptance flags and their setters, the talk line for 4651/4653/4681, event 950's full dump, the verdict lines.
      Then at another grace of event 950 the guest sits first: the verdict lines say which test failed.
    - **Open.** Live: which talk script starts the offer; how goods 130 is given; the acceptance flags; whether vanilla
      offers Torrent again after 951 without an acceptance; whether Melina's grace talk reads the guest's flag 201; a
      tick-side play and send (static (b)) and the guest's end of a scene no event started (static (c), guest side).
      The fix (guest sits first; both get Torrent) is specified after the next run (the spec's "fix's direction").
106. **Small defects the build 20 session showed (2026-12-06, built, NOT run in game; spec
    docs/plans/2026-12-05b/06-session-side-fixes.md).** From the sweep of both build 20 logs. Live switches `talk_once`
    (index 121) and `forward_priority` (index 122), both on, stamp `[defaults 2026-12-05j]` (123 entries); the rest is log
    only, under `net_watch` or `reset_temp_flags`.
    - **Rune log budget (boss_rules.rs).** An amount of 0 is neither logged nor counted, only printed lines count, and the
      2000th line is followed by `runes: the rune log reached its 2000 lines; later rune gains are not logged`.
    - **Talk repeat (talk_sync.rs, `talk_once`).** A listener starts the same (ESD, block, base talk id, line) at most once
      in 0.5 s, whichever talk script reports it; a skipped repeat is logged once per start (at most 50) with both
      scripts; the start line names the talk script and its ESD id. Review fix: the last start keeps its talk instance;
      another script's instance of the same NPC never starts that talk while the first instance is seen playing it
      (only 0.5 s after it stopped), so two scripts no longer give a second voice 0.5 s late.
    - **Forward rules (forward.rs, `forward_priority`).** The presence and session probes and the periodic `net:` lines
      (`messages`, `side channel`, the per-peer line) are not forwarded; warnings and the boss, session, cutscene, follow,
      respawn, door and wall lines go first in each drain; a full queue drops its oldest ordinary line first; every line
      starts with the guest's UTC time.
    - **Link-step timings (log only).** The link steps run on the co-op driver thread (code fact, not the game thread):
      the side channel setup, the game lobby exchange, the lobby build read, the build check and notice, the link status
      update are timed there; on the game thread every module tick is timed; a step over 50 ms writes `net: {step} took
      {ms} ms on {thread}` (at most 50 lines).
    - **Left-over temp flags (flag_sync.rs, log only).** The first 5 followed resets of a session name the temp map flags
      left as they are (at most 150 ids a line).
    - **Texts.** Slow-frame notes count cutscene frames apart; the skip line carries its caller rva and names the map
      exit's call (static: `0x140A9E5D0`'s callers are `0x1408BDB80` and InGameStep's update `0x140AFBEB0`, return
      `0x140AFCE38`); the warp line says `caller: this mod` for any return address outside the game image, and names
      the go-home hook's trampoline (review fix: ilhook moves the go-home wrapper `0x140596450`'s call of the warp core
      into it, so a dead guest's reload returns there, in neither image); runes and grace_watch write nothing
      while the player is out of the world (not active, a load, a map exit); the join prompt is said once per stay at
      home (auto_session.rs, not coop_messages); net_trace leaves this game's own slot out; grace_watch names the grace's
      event flag (`nearest grace (flag 71800, ...)`).
    - **Tests.** `boss_rules::tests::the_rune_log_keeps_its_budget_for_real_gains`; `talk_sync::talk_once_tests` (1);
      `forward::tests` (3); `net_watch::tests::only_a_step_over_50_ms_is_named`,
      `slow_frames_of_a_cutscene_are_counted_apart`; `flag_sync::left_over_tests` (1);
      `talk_sync::talk_once_tests::a_second_script_of_the_same_npc_does_not_start_the_talk_again` (review);
      `cutscene_watch::tests::a_skip_from_the_map_exit_says_so`; `solo_rules::live_default_tests::
      the_session_side_switches_sit_at_their_own_names`, `the_warp_line_names_its_caller`;
      `runes::tests::nothing_is_logged_while_the_player_is_out_of_the_world`;
      `features::auto_session::tests::the_join_prompt_is_said_once_per_stay_at_home`;
      `net_trace::tests::this_games_own_slot_is_left_out_of_the_summary`.
    - **Next run.** No talk line twice within 0.5 s; rune lines with causes late in the session and no `+0`; the host's
      forwarded copy has the guest's time and mostly boss/session/cutscene/door lines; the guest's connect shows no long
      host frame or a `took N ms` line names the step; the left-over ids of the first resets; no `skip requested` without
      its caller.
