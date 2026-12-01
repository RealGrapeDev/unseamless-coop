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
