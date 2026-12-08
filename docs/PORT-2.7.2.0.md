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
    - **Build 25 pointer (item 146).** The owner map's setter, the game's own transfer and the host's unload hand-over
      were re-read for a guest-owned block (research 10: vanilla supports it); no grant is made in build 25.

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
      (grace: notice "<who> discovered <grace>"; the banner, row 11, was never built until build 25 (item 151);
      gift: the same item lot). A guest keeps the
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
    `unseamless-coop/transient-flags.txt`, read at the next start; build 24: `transient-flags-2.txt`, re-asserts not
    counted, item 133). **Load bursts:** event-script flags set
    in the first 10 s after this game's player came (back) into the world are not shared (area setup
    from the game's own save; a save that is behind would push old quest states onto the other player).
    Live switches `story_flags`, `world_flags` (and `flag_sync` for all of it). Open: sharing at the moment
    of joining (the join packet's own groups). A guest catching up on the host's NPC spot groups (thousands digit
    9, which the game's own sync never sends) and the quest blocks 3100-4999: item 133 (the world mirror).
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
    - **Build 25 pointer (item 146).** The bank-2002 handler and the skip are now boss_intro's `Retn` hooks; this
      module's lines run from them.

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
      alone; each change is logged (first 40). Build ed31fcfe. **Correction (item 114):** it never fired: map NPCs
      are chr type 5 (Kale and Ranni were chr type 4 on the guest, made so at creation by the wander-ghost test); the
      doc comment's "chr type Local" was wrong. Build 22 removes the rewrite; the switch only logs.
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
    `0x1405E2E80`, or to return the row look in `gate_phantom_look`. **Correction (item 114, build 21 logs and static):**
    not a SpEffect: map NPCs are chr type 5, and Kale and Ranni were created as chr type 4 (team 5, look 900, the
    NpcParam row's wanderGhostPhantomId) by the creation-time wander-ghost test `0x140509C30`, true on a Client; so
    `npc_solo_look` (chr type 0 only) never fired.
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
      **Corrected (item 144, static, 2026-12-08):** `0x142404A30` is not the only writer of `+0x68`: the member's close
      state `0x1424053E0` writes 0 too (after posting a disconnect notice when it was 3), reached from the lost state
      `0x142404EA0` for the host's member; state 3 `0x1424056F0` writes 2 -> 3. Build 25's member-state probes log
      both paths.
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
    - `spirit_ashes`: the summon reads no session (build 25, item 148: incomplete - the bell also needs a rebirth
      monument's stone, whose script asks env 234 "multiplayer session on", and the spawn reads the session slot, 255
      on a guest in our sessions, which refuses every guest spawn). A guest's item check refuses goods not marked for white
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
    Untested in game. Build 25 (item 148): the delete-first at the create read deleted whatever spirit sat at the
    handle, this game's own included; now only a copy of the same owner's spirit is replaced (switch `spirit_slots`).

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
    same-step rule. Test a_host_never_takes_a_main_story_flag_from_a_guest. One owner-approved exception (2026-12-06,
    "the guest accepting melinas offer themselves, should accept it for the host as well"; live switch
    `melina_share_guest_first`): 951 / 953 reach the host inside a guest's Melina bundle (progress kind 35), for the
    bundle's listed ids only; as story flags they still never do (item 112).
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
      Memory of Grace. (Build 25, item 148: "spirit ashes handled" was never true in game: the bell stayed grey in
      every session, and a guest's spawn was refused by its session slot.)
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
      - NPC summon signs: a feature of its own. (Corrected 2026-12-06, item 115: the NPC signs are NOT on
        `0x1409FC780`, which is item 59's Tanith / Millicent pseudo-multiplayer ceremony. The golden signs are placed by
        the map scripts' 2003[25] only in the player's own world, as for a vanilla phantom, and summoned through
        `0x1406F8DB0`, which has no multiplayer test of its own; build 22 only logs them, build 23 plans the guest's
        view and touch.)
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
    - **Build 25 pointer (item 146).** The 0x68 send and the send to all are also called by boss_intro (the host-far
      hold's own 0x68 and its 0x66).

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
107. **Boss fog, imp seal and script lever prompts come back: the region hook forwards all seven arguments (2026-12-06,
    built, NOT run in game; spec docs/plans/2026-12-06/01-boss-fog-prompts.md).** Owner, build 21: "Neither the guest
    or the host could enter through a yellow boss fog wall. The prompt never appeared." Our own bug: every EMEVD 3[24]
    prompt (boss fog walls, imp-statue seals, script levers and lifts) has been dead on every game since build 13
    (2026-12-02); doors use the ObjAct path, which is why build 21's guest door fix worked while fogs stayed dead.
    - **The region function (static, read-only).** `0x140A67800` (three pushes and a 0x80 frame) takes seven
      arguments: sys, player, target, the ActionButtonParam id in registers, then on the stack the key (entry
      `+0x28`), a dword dummy-poly offset (`+0x30`) and a float radius margin (`+0x38`). It reads `+0x30` for all three
      shape tests (`0x140A67916` loads it from `[rsp+0xC8]`), `+0x38` for the cylinder test only (`0x140A67976` loads
      it from `[rsp+0xD0]`) and the key at `+0x28`. Its only callers are the two calls in the condition test
      `0x140577F90` at `0x1405780FA` and `0x140578197`: each zeroes xmm6, stores it as the margin at `[rsp+0x30]`, a
      dword 0 as the offset at `[rsp+0x28]`, the key at `[rsp+0x20]`, then calls. The box test `0x140A687D0` adds the
      offset to the row's dummy poly before the lookup `0x140A66B70`; a failed lookup puts the box at the asset's
      origin. The condition step skips the button manager when the region answers false (`0x1405781AC`/`0x1405781AE`),
      so no prompt is drawn.
    - **The defect (static, high confidence; live consistent).** door_watch's `Retn` hook called the trampoline with
      five arguments: the offset and the margin were whatever lay in the hook's own outgoing-argument area. Margit's
      fog row (ActionButtonParam 10000, a 1.5 x 1.5 x 1.0 m box on dummy poly 101; dummy poly 101 exists on the fog
      asset: draw_watch's 2006[4] line placed the fog effect there) never held the player. No box row was "in" in any
      log since build 13; the only "in" lines were one-frame hits on cylinder rows (junk in the margin). The hook was
      installed whatever `door_watch` said.
    - **Change (door_watch.rs, hook.rs, solo_rules.rs).** `hook::stack_slots::<N>(rsp)` reads the raw 8-byte slots from
      the entry's `rsp+0x28`; `hook::forward_with_stack(r, ori, &slots)` calls the trampoline with rcx, rdx, r8, r9 and
      up to four stack slots (more refused at compile time). The region hook forwards its three slots raw (the float
      as its slot's bits: the callee loads it from memory). It is installed only when its entry (`REGION_PROLOGUE`),
      both callers (`REGION_CALL_A_PROLOGUE` at `0x1405780DA`, 37 bytes, and `REGION_CALL_B_PROLOGUE` at `0x140578174`,
      40 bytes: the xmm6 zeroing through the call) and its two stack reads (`REGION_READ_DUMMY_PROLOGUE`,
      `REGION_READ_MARGIN_PROLOGUE`) read as charted, and only with `door_watch` on at start (read from the switch file
      at install, as `melina_watch`; the live value is not loaded yet then). Off at start: nothing hooked on the region
      function; switched off later: the hook only forwards. No new live switch: forwarding the game's own arguments is a
      fix; the rollback is `door_watch` off at the next start. Lines: `door_watch: the action-button region hooked at
      {site} (7 arguments forwarded)`, `door_watch: region hook off (door_watch off at start; ...)`, the warn `door_watch:
      the region's callers or reads differ at {rva} — not hooked (...)`, and once per key and load `door_watch: L{n}
      first in-region for key {event slot button entity}: dummy-poly offset {d}, margin {f}` (both expected 0; 300
      lines and a cap line).
    - **The arity sweep (static, read-only; listings only in the session scratchpad).** Every `Retn` hook on a game
      function whose body calls the trampoline (65 targets in boss_rules, coop_messages, cutscene_watch, door_watch,
      draw_watch, ending, features/boot_volume, flag_sync (+ handins), grace_map, instant_leave, items_both, net_trace,
      objact_watch, pad_glyphs, pseudo_multi, quest_watch, session_items, solo_feel, solo_rules, spectate_hud,
      spirit_share, stay_connected, travel; input.rs hooks OS functions and is out of scope; `jmp_back` hooks let the
      original run on the game's own stack). For each target: the stack depth from its unwind info, every memory
      operand at entry `+0x28` or above (through `rsp`, the frame register and registers copied from them, tail jumps
      and thunks followed), the argument registers and xmm0-xmm3 read before written, and every direct E8 caller's
      stores to `[rsp+0x20..]` before the call. Result: only the region function reads stack arguments beyond what its
      hook forwards. Stack forwards confirmed: flag_sync's event flag setter `0x1405D3410` (forwards 6; reads `+0x28`;
      88 direct callers, each stores `[rsp+0x20]` and `[rsp+0x28]`), coop_messages' queue (row) `0x14076F640` (forwards
      5; reads `+0x28`; 3 callers store `[rsp+0x20]`), net_trace's per-member read `0x140CB7820` (forwards 6; reads
      `+0x30`; 5 callers store `[rsp+0x20]`/`[rsp+0x28]`). Register-only targets forward at least the registers they
      read; the ones forwarding fewer than four (cutscene_watch's area chain 2 and world ready 1, grace_map 1,
      solo_feel 1, travel 2, flag_sync's item-lot filter 2, boss_rules' death start 3) read no more. spectate_hud's
      gauge fill reads its float in xmm1 and gets it (forwarded as an f32). boss_rules' guest death step and flag_sync's
      item-lot filter end in tail jumps to thunks and a leaf that read no stack argument. Callers' stores the target
      never reads (locals or unused slots: the hand-in count, the team-join read, the multiplay-state test, the local
      session id, leave_session) do not matter. No other hook needed a fix.
    - **The table and the port check.** `hook::RETN_ARITY` lists the 65 hooks: (module: function, forwarded, passed).
      `scripts/port/check-source.cjs` (check 5) reads it and, for the region function, the flag setter, the queue (row)
      and the per-member read, counts the outgoing stack stores before each direct call in the executable (a byte scan
      of mov/movss/movsd/movaps/movq stores to `[rsp+0x20..0x58]`, inside the caller, after its last stack allocation
      and its last call; checked against a disassembly of all 98 callers: same counts) and fails with `arity: {hook}
      forwards {n}, caller {rva} passes {m}`; else `arity ok`. On 2.7.2.0: region 2 callers, most 7; setter 88, most
      6; queue 3, most 5; read 5, most 6: `arity ok`.
    - **Tests.** `hook::tests::stack_slots_come_from_28_30_38_in_order`,
      `every_forwarding_retn_hook_passes_what_its_callers_pass` (also ties the region row to `REGION_STACK_SLOTS`),
      `the_trampoline_gets_every_argument_unchanged`; `door_watch::tests::the_region_hook_installs_only_with_the_switch_on`
      (also: each caller's run ends with its call of the region function), `the_first_in_region_line_is_once_per_key_and_load`.
    - **Next run (SEAMLESS-TEST-8).** At a boss fog the host walks up first: both games log `in region ... button 10000`
      and `verdict 0->1`, the first-in-region line shows offset 0 and margin 0, the prompt shows; the next fog the guest
      walks up alone (guest_boss_fog_first, never run live); one imp seal and one script lever or lift. Disproven by the
      first-in-region line with offset 0 and margin 0 and still no prompt (a later gate: the verdict line names it).
    - **Review follow-up (built, NOT run in game).** (1) Without the region hook (door_watch off at start, or a byte
      check failed) the condition hook sees no region answer: `REGION_HOOKED` is set only when the hook goes in; while
      it is false, turning `door_watch` on writes one line (`door_watch: on, but the action-button region function is
      not hooked ...`), verdict lines say `(region unhooked)` and summaries end `(region function not hooked: reached
      and in not measured)` instead of reading as "not reached" (test `an_unhooked_region_is_named_not_read_as_not_reached`).
      (2) The stack-forwarding rows are tied to the code: `hook::Arity` gives the argument count of a trampoline type;
      `flag_sync::CALL_ORIGINAL_FORWARDS` (6, five rows), `coop_messages::CALL_ORIGINAL_FORWARDS` (5, both queue rows)
      and `net_trace::READ_FORWARDS` (6) are the arity of the type aliases their transmutes use (tests
      `the_stack_forwarding_rows_are_what_their_bodies_forward`, which also requires every row whose callers pass more
      than four to be tied, and `every_file_that_installs_a_retn_hook_has_arity_rows`, which requires rows for every
      source file installing a `Retn` hook, input.rs excluded). A new hook in a file that already has rows is still
      caught only by review. (3) `LIVE_FILE_STAMP` is not bumped here: the batch's later specs bump it (06a-06l), which
      rewrites the switch file with the new `door_watch` text; the rollback (`door_watch = off`) takes a restart.
108. **A player who died and came back inside the session is seen again: its copy's death fade is undone in place
    (2026-12-06, built, NOT run in game; spec docs/plans/2026-12-06/02-revive-remote-players.md).** Owner, build 21:
    "Guest spawned in about 5 seconds after the cutscene, however the guest was invisible to the host. The guest could
    see the host, but not the other way around. Having the host teleport and reload themselves fixed the issue."
    - **The census signature (live, build 21 host log).** The guest's copy read `4/4/0x496` (entry status / target /
      latched mask) before the Scion's scripted loss, `4/2/0x416` 9 s after the guest's death, then `2/2/0x416` every
      5 s for 55 s, the same copy (one address) throughout, moved only by the host's origin shifts while the guest's
      packets kept arriving; it came back only as a new copy at the host's own reload. The guest's copy of the host
      showed the same signature before the guest's own death later on.
    - **The gate (static, read-only).** The target decision `0x140400CF0`, player branch from `0x1404013BF`: the main
      player (WorldChrMan +0x1E508) skips it; for any other player the transparency bit 0x80 of the reason mask is set
      unless bit 0 at `[[chr+0x58]+0xC8]+0x24` is set and the product of the tint alphas +0x240, +0x238 and +0x248 is
      not above 0 (`0x1404013E3`..`0x140401412`); ChrIns +0x53A bit 4 forces mask 0xFFF and target 4; the mask is
      stored at **+0x1B0** (`0x14040142E`) and the entry's target (+9) set to 4 or 2. The census reads +0x1B4, which
      `0x1403F8800` latches from +0x1B0 (the previous value going to +0x1B8). 0x496 -> 0x416 with target 2 is this
      gate: the copy keeps the death fade (alpha 0) and is neither drawn nor updated. In vanilla the dead phantom
      leaves and its copy is dropped; here the player respawns inside the session (protocol 7), so the PlayerIns stays.
    - **The game's restore (static).** `0x1403F5790` (vtable +0x5A8 of PlayerIns, ChrIns and EnemyIns) sets +0x240 =
      1.0, +0x238 = 1.0 with an 8-byte write (+0x23C = 0), +0x248 = 1.0 (`0x1403F57D4`), calls `0x14049AAA0(chr+0x308)`,
      passes its position and orientation arguments to the modules behind `[chr+0x58]` (`0x1403C8290` forwards the
      position to the module at `[[chr+0x190]+0x68]`: it places the character), clears bit 0 at
      `[[chr+0x58]+0xC8]+0x24` (`0x1403F58C3`), later clears +0x1C5 bit 7 (the death flag), calls vtable +0x480, and
      ends with `0x14043B020` and `0x140400090` (no call of `0x14050AF40` in it). Its only caller is `0x1404BE170` in the
      walker `0x1404BE0A0`: it walks the list at its owner's +0x78, takes characters whose `[chr+0x10]+0xA` bit 2 is
      set (the restore clears it at its end), computes a position and orientation for each and calls the restore, then
      sends events (`0x1403E8DC0`): a respawn in place that also moves the character. Not usable for a remote player
      as is (it would need the copy's own current place); not used.
    - **Research: `0x1404B87B0`, the walker's caller (static, read-only, review of spec 02).** Its only call site is
      `0x1405123B6` in `0x140512180`, the WorldChrMan per-frame update (it reads the main player at +0x1E508 and writes
      +0x1E518, +0x1E558 and +0x1E694 of the same object): `0x1404B87B0` runs every frame with the frame's time step, only
      when WorldChrMan +0x1E538 is set, on that object, followed by `0x1404B7F20` on it. +0x1E538 is the SDK's
      `summon_buddy_manager`: `0x1404B87B0` is the spirit summon ("buddy") manager's update, and the walker
      `0x1404BE0A0` (called from it at `0x1404B8ABA` every frame) walks the manager's buddy groups (+0x78, each with its
      character list at +0x30), asks the manager for a place near the summoner (`0x1404BCA30`), restores the flagged
      buddy there through vtable +0x5A8 and then calls `0x1403E8DC0` with ids from the group's entry (+0x24, +0x28, and up
      to five more from a param row). So the full restore is the spirit summons' respawn in place: as a later fallback
      for a player's copy it could only be called with the copy's own current place and orientation (the restore
      writes them to the character), without the walker's follow-up calls. Recorded only; not used in this build
      (spec: no use of the full restore).
    - **Research: `0x14049AAA0` (static).** It finds the slot of kind 0x1B in the list at +0x308 (`0x14266E4A0(list,
      0x1B, 0)`; found: its +0x19 = 1) or makes one (`0x140498DD0`: 0x58 bytes from the list's allocator `[list+8]`,
      constructor `0x1404A2F50`, vtable `0x142A44B40` = `CS::ChrFadeOutDeleteSlot`, added to the list, vtable +0x10
      init), then tail-calls `0x1404A3160`: it clears the slot's two timers (+0x48, +0x50) and two effect handles
      (+0x38, +0x40) and sets its step (+0x34) to 4. The slot's update (vtable +0x20, `0x1404A31A0`) dispatches on its
      mode (+0x28, 1..5: `0x1404A3ED0`, `0x1404A3B00`, `0x1404A3810`, `0x1404A34B0`, `0x1404A3DF0`; any other mode
      switches the slot off); in every mode step 0 starts the fade-out, step 2 waits for the alpha product (vtable
      +0x4C8 times +0x4C0) to reach 0 or a timer and then sends event 0x48116, and step 4 only switches the slot off
      (+0x18 = 0). So the call STOPS a running fade-out (it never starts one): kept in the revive.
    - **Change.** `unseamless_core::revive` (pure): `CopyRead` (target, mask, death-done latch, alpha product), `still_hidden`,
      `gate_failed`, `death_mark`, `Seen`, `Step`, `should_revive`. `revive_players.rs` (new): once a second in a
      session (lobby Host or Client), for every other player's copy in the player set at entry status 2 or 4 with a
      session entry, it reads target, mask (+0x1B0; +0x1B4 logged as latched), alphas, death-done latch, death flag, draw
      flag, HP, block and position; the death mark comes from the first fresh "watching" word of that player
      (spectate_hud's ask, its own time), else the first pass with the death flag or the copy failing the gate; after
      a revive only a later watching word or the death flag turning on again marks a new death. A revive needs the
      gate failed, the player's "finished loading" word (show_players `KIND_LOADED`) after the mark, no watching word
      within 2 s, this game not loading (`join_speed::in_load()` or its main player not active) and the player not in
      the in-area warp fade list; one retry 3 s later if the target still reads 2 (whatever holds it), then one
      give-up line per load. The revive (game thread, the restore's order): +0x240 = 1.0, +0x238 as 8 bytes, +0x248 =
      1.0; the slot stop (when its bytes and the list's allocator read as expected); death-done latch 0 cleared; +0x1C5 bit 7
      cleared; `show_players::forget(chr)` so the draw-flag step runs again. Guards: `REVIVE_SLOT_PROLOGUE` (16 bytes
      at `0x14049AAA0`), and the landmarks `REVIVE_ALPHAS_PROLOGUE` (`0x1403F57D4`, 38 bytes up to the call),
      `REVIVE_LATCH_CLEAR_PROLOGUE` (`0x1403F58B8`, 15), `REVIVE_GATE_PROLOGUE` (`0x1404013E3`, 47) and
      `REVIVE_MASK_PROLOGUE` (`0x14040141D`, 23): a landmark that differs turns the feature off at install (no reads,
      no writes); a differing slot stop is left out of the revive. A panic stops the feature for the session with one
      error line and a `coop_messages::show` message (the overlay, where the firewall's toast goes, is off on both PCs);
      it starts again, with fresh records, once the session has ended. `show_players::last_loaded` / `forget`, `spectate_hud::
      on_watching(from)` / `last_watching`. Live switch `revive_players` (index 123, on, stamp `[defaults
      2026-12-06a]`, 124 entries); off writes nothing and logs `would revive` (with the same after lines).
    - **Lines.** `revive_players: {name}'s copy {chr} is faded out here (target, mask, alphas, death-done latch 1, death flag)
      — waiting for its load` (once per death mark); `revive_players: {name} loaded (L{n}) after its death — reviving
      its copy ... (alphas, HP, block, at)` or `... would revive ... (revive_players off)`; `{name}'s copy 1 s after:` and
      `3 s after:` (target, mask, latched mask, alphas, death-done latch, death flag, draw, HP, moved); warns `still faded 3 s
      after the revive (target, mask, alphas, death-done latch) — trying once more` / `— giving up for this load (the viewer's
      reload still cures it)`, both ending `(revive_players off: nothing was written)` when the switch is off;
      `the slot restart differs at {rva} — left out` (once a session) and `{name}'s copy's slot list has no allocator —
      the slot restart is left out` (once per copy), both inside the caps. At most 40 lines per player per session and 200 in all
      (one cap line) in build 23; 60 and 300 since spec 2026-12-07c/09, whose probe lines have their own budget (item
      134). Names are the copy's character name.
    - **Tests.** `unseamless_core::revive::tests` (gate_failed_needs_all_four, a_copy_loaded_after_its_death_is_revived,
      a_load_before_the_death_does_not_count, a_fresh_watching_word_holds_the_revive, nothing_happens_while_this_game_
      loads, the_same_load_is_revived_at_most_twice, bit_0_clear_with_zero_alpha_is_not_a_candidate, the_death_mark_
      comes_from_the_first_sign, after_a_revive_only_a_new_death_moves_the_mark, a_second_death_is_not_judged_against_
      the_older_load, a_copy_first_seen_dead_is_dated_by_the_last_word); `revive_players::tests` (line texts, the off
      marker, the per-player line share); `solo_rules::live_default_tests::revive_players_sits_after_forward_priority`
      (index 123, the table's end at 124 and the exact stamp `[defaults 2026-12-06a]`).
    - **Review fixes (2026-12-06, built, NOT run in game).** (1) The retry and the give-up follow the spec's test "the
      target still reads 2" (`should_revive`, tries > 0), so a copy held by another gate after the alphas were written
      still gets the retry and the warn lines, which now name target, mask, alphas and death-done latch. (2) The death mark
      (`death_mark`, which now also takes the player's last load word): a mark older than the later of the last revive
      and the player's last load moves on a new death (a watching word after it, or the death flag turning on), so a
      second death is never judged against the older load (before, an un-revived first death kept its mark and a
      second death could be revived 2 s into the player's own respawn load); a copy first looked at when it already
      looks dead is dated by the player's last watching word within 120 s (`WORD_MEMORY`), else now; a record whose
      copy is missing or at another status is kept 5 s (`KEEP_UNSEEN`) instead of being dropped on one pass; a lookup
      of the words that meets a busy lock keeps the last answer. (3) With the switch off the warn lines carry the off
      marker. (4) The slot lines go through the caps; the differs line prints the rva. (5) A panic stops the feature for
      the session, not the run (the message stays on `coop_messages::show`). (6) "After" lines that came due while
      their copy was not read are dropped at the end of the pass (before, a load of this game right after a try made
      the pass run every frame for the whole load and the lines fire late against a rebuilt copy); the records are
      cleared at this game's own load (it rebuilds every copy, possibly at an old address). (7) The switch test pins the
      table's end and the exact stamp again.
    - **Next run (SEAMLESS-TEST-8).** The Scion's scripted loss (the guest dies): on the host `faded out here`, then
      `loaded (L#) after its death — reviving` right after the guest's respawn load and the census back at
      `4/4/0x496` within about 2 s, no host reload; then a plain death each way with the other alive (partner_motion
      shows updates again). Disproven by an after line with alphas 1.00, death-done latch 0 and target still 2 (another gate),
      or the census at 4/4 while the owner still sees nothing (a draw problem outside the target decision).
    - **Renamed and extended (2026-12-07c, spec docs/plans/2026-12-07c/09-revived-copy-slides.md, PORT item 134).** The
      bit at `[[chr+0x58]+0xC8]+0x24` (ChrCtrlModifier +0x24) is the **death-done latch** (build 23's "fade bit"): the
      death handler `0x1403FCE20` sets it (its only setter, item 134), `0x1403EDA70` and `0x1403EDB60` skip the handler
      while it is set, and the per-character death check `0x1403F8550` calls `0x1403EDA70` when the death flag (+0x1C5
      bit 7) is set and the latch clear, and clears the death flag when the latch is set (static, read-only). This is
      the path that cleared a held copy's death flag (plan 2026-12-05/01's open question). The code, the lines and the
      landmark (`REVIVE_LATCH_CLEAR_PROLOGUE`) now say "death-done latch"; the revive's own caps are 60 lines per player
      and 300 in all, and spec 09's probe lines have their own budget (item 134).
109. **The rider and horse in a wrong place after a join: probe only (2026-12-06, built, NOT run in game; spec
    docs/plans/2026-12-06/03-horse-after-join-probe.md).** Owner, build 21: "After the guest rejoined the host, they got
    on Torrent, and they went invisible with torrent. They appeared to be spazzing out. When they got off torrent, the
    issue fixed. The issue was fixed for the host by the host teleporting to the grace and reloading."
    - **The pattern (live, build 21 logs; inferred, medium confidence).** All three bad mounts were on copies the
      viewing game built while it was not loading: the host's copy of the guest built at the guest's rejoin (no host
      load), the guest's copy of the host built at its instant join. 0.5 / 2 / 5 s after the summon the horse stood near
      (43.3, 110.7, 91.1) with its rider beside it, the rider having been at (0.3, -1.3, -6.9) at the summon; on the guest
      (-157.9, -4.6, 367.0) against the guest at (-14.3, 10.8, 8.7). Every mount on a copy built at the viewing game's
      own load was right. The y error (about 111 m) equals the players' block-local y; x and z do not fit a plain
      "block-local used as physics" rule. The spazzing: the rider's own updates fighting the misplaced horse
      (partner_motion: 46.7 m and 48.5 m in 5 s, no net travel).
    - **The field offsets (static, the pinned SDK; checked by a test).** ChrIns `chr_set_entry` +0x10, `backread_state`
      +0x20, `block_id` +0x30, `block_id_override` +0x34, `block_origin_override` +0x38, `block_origin` +0x3C,
      `chunk_position` +0x80, `modules` +0x190, the flag bytes +0x1C4 / +0x1C5 / +0x1C8 / +0x1C9 (`net_chr_sync_flags`);
      a ChrSetEntry is 0x10 bytes (status +8, target +9, flags +0xA). WorldChrMan +0x10F90 is the SDK's
      `summon_buddy_chr_set`.
    - **The creator's horse branch (static, read-only).** At `0x140B09413` the remote-player creator `0x140B091A0` calls
      `0x140508030(WorldChrMan, the PlayerGameData +0x950 handle, &0)`: it builds a create request at the origin
      (0, 0, 0, 1) with no turn and calls `0x14050D8C0`, which fills in the request (the caller's 0 word, a -1 word
      next to it) and creates the character in WorldChrMan +0x10F90 (`0x140493780`: the summon-buddy set, 6 entries),
      puts it in backread (`0x1403F6590(chr, 1)`: the set entry's +0xA bit 0, +0x1C8 bit 3; then +0x20 = 1) and calls
      its vtable +0x610 with WorldChrMan +0x1E620 (that body lies in the protected part of the code; not read). Right
      after (`0x140B0941D`..`0x140B09477`), when the player data's ride word ([PlayerGameData +0x8E0] +0x34) has bit 0
      and bit 3 set and bit 1 clear, the creator summons the horse at once through `0x14065ACB0` with a zero place and
      turn (a player who was already riding when its copy was built).
    - **Who writes the block fields (static, read-only).** The ChrIns base constructor `0x1403E6E30` sets all four
      words to -1 (two 8-byte writes, `0x1403E6EA1` and `0x1403E6EA9`); neither the EnemyIns constructor `0x1404CEF50`
      nor the PlayerIns constructor `0x140651140` writes them. The initial-place setter `0x1403F7340` (called by the
      EnemyIns constructor) writes the request's position to the chunk position +0x80 and the initial position +0x90,
      the turn to +0xA0, and places the physics body through `[chr+0x58]` (`0x1403C8290`). The summon `0x14065ACB0`
      (its live branch) places the horse only through `[chr+0x58]` (`0x1403F7640`, which also sets +0x350 = 1.0) and
      turns it (`0x1403F6210`); it writes none of +0x30..+0x3C and not +0x80. So a horse copy starts with the four
      block words at -1 and a chunk position at the request's origin, and the summon does not set them; the step that
      fills them in for a character that already exists (at a load, or later) was NOT found (the creation's vtable
      +0x610 call is the first candidate; it could not be read). The probe's created lines name what they read on a
      copy built at a load against one built mid-world.
    - **Change (log only).** horse_watch.rs under the live switch `horse_origin_probe` (index 124, on, stamp
      `[defaults 2026-12-06b]`, 125 entries): the checks after a summon at 0.1 / 0.25 / 0.5 / 2 / 5 s (off: 0.5 / 2 / 5 s,
      the old check lines keep their text); for each remote horse the lookup finds, every frame: its first sight in each
      load (a `created` line: the load number, whether this game is loading, the copy's origin judged at its first
      sight, the fields of the horse, its rider, this game's own player and own horse, and the set holding the horse
      with its entry's status / target / flags), a change of its +0x30 (at most 50 a session) and a fall from active
      to inactive while its rider's mount is pending (5) or it rides (ride node state 3, read only at that moment);
      `fields` lines just before and after the summon and at each check (`far` over 30 m from the rider's place at the
      summon, CSSessionManager +0x1D4 / +0x1D8, and while the horse is inactive this player's menu gate and state word
      from objact_watch); one 0x100-byte header dump of the first far horse and of the first good one (active and near
      at a check) a session. An active character's physics position is read directly (its modules are wired, as
      `chr_state` reads them); the pointers behind an inactive character's position and behind the ride node are
      checked from the last second's OS answers (`door_watch::readable_cached`), with at most 2 OS questions
      (`door_watch::readable`) per load key, else `?` (one note line); the character's own fields are read directly (the
      game's lookup or set returned it this frame). The copy's origin (`copy_origin`, pure): an instant join in progress or ended within 5 s
      (`instant_join::busy`), else this game loading or a load finished within 5 s, else a member's join_wait set by
      rebuild_players within 5 s (`rebuild_players::since_rebuild`, new), else mid-world. New accessor
      `objact_watch::latest_gate_and_idle`. No game function is called that was not called before; no write.
    - **Lines.** `horse_watch: remote horse {h} created (L{n}, this game loading|in the world, copy at this game's load |
      at an instant join | mid-world (rebuild_players) | mid-world[, first seen in L{m}]) — horse {fields}; rider
      {fields}; own player {fields}; own horse {fields|none}; set {name} #{i} entry {status}/{target} flags {f}` with
      `{fields}` = `block .. override .. origin-override .. origin .. chunk (x, y, z) at (x, y, z)|? +0x20 .. bytes .. ..
      .. ..`; `horse_watch: remote horse {h} before summon|after summon|at {t} s: horse {fields}; rider {fields}; far {d}
      m|near|distance ?; timers {t3} {t5}[; inactive, this player menu (gate ..)|busy (state word ..)|free|?]`;
      `horse_watch: remote horse {h} header dump (far|good): +00 .. +f0 ..`; `horse_watch: remote horse {h} moved block
      {a} -> {b} at {pos} (active|inactive)`; `horse_watch: remote horse {h} went inactive again while its rider rides
      (block .., at .., rider pending .., riding ..)`. 300 lines a session in all (one cap line), the block lines 50 of
      them (their own cap line).
    - **Tests.** `horse_watch::tests` (the_sdk_field_offsets_are_the_planned_ones, far_is_over_30_m_from_the_summon,
      check_times_are_in_order_and_cover_the_old_ones, copy_origin_names_the_join_kind,
      a_horse_inactive_again_counts_only_while_its_rider_rides, this_players_state_comes_from_the_finders_inputs,
      fields_and_dumps_read_as_planned, a_set_entry_is_found_by_its_array);
      `solo_rules::live_default_tests::horse_origin_probe_sits_after_revive_players` (index 124 next to
      `revive_players`, the table's end at 125 and the stamp `[defaults 2026-12-06b]`).
    - **Review fixes (2026-12-06, built, NOT run in game).** (1) A copy is forgotten at the end of any frame in which
      the lookup did not find it for its rider (the rider left the player set, or the horse is gone), and a horse
      address seen for another rider is a new copy (`same_copy`, `forget_unseen`): a copy destroyed and rebuilt at the
      same address while this game stays in its load (a partner's F10 and rejoin) gets its own created line and origin.
      Build 21's host log never shows a remote horse "not found" while its rider was present, so a live copy is not
      dropped by a passing miss. Switched off, nothing is kept. (2) A line written while this game loads names the load
      in progress (`load_tag`: `seq + 1`, the number world_load gives it on the frame the player is active again;
      world_load::tick runs first each frame): a copy built during a load gets one created line, not one tagged with
      the previous load and a second `first seen in` line a frame later. (3) Every summon walks the full 0.1 / 0.25 /
      0.5 / 2 / 5 s list whatever the switch says later; with the probe off only 0.5 / 2 / 5 s write (`check_writes`), so
      a switch flipped mid-way neither skips build 21's checks nor labels a late check 0.25 s. (4) At the checks the
      rider stored at the summon is read (the old check line's `chr_state` and the fields line) only while it is still
      in this frame's player set, else `rider none`. (5) The memory checks are kept per load key (the load tag and
      whether this game is loading), so they start over when a load starts and again when it ends, and are bounded: no
      OS question for an active character, at most 2 per key otherwise (build 21's horse_watch asked none; the first
      version could ask up to 8 in the first frame of a join or after every load, an estimated 50-130 ms, not
      measured). (6) objact_watch's tick clears its latest inputs while it is switched off, so the `inactive, this
      player` tail reads `?` then instead of an old gate. Tests `a_switch_flipped_mid_checks_keeps_build_21s_checks`,
      `a_copy_built_during_a_load_is_tagged_with_that_load`, `a_rebuilt_copy_at_the_same_address_is_seen_anew`,
      `memory_checks_ask_the_os_at_most_twice_per_load_key`; `check_times_are_in_order_and_cover_the_old_ones` now
      checks `CHECK_AT` and `check_writes`.
    - **Next run (SEAMLESS-TEST-8).** Right after the first join, with no reloads, each player mounts next to the other
      (both directions): the hypothesis predicts `far` both ways with `created` lines saying `mid-world` or `at an
      instant join`; then one player rests and mounts again: `near`, and the copy `at this game's load`. The two dumps
      and the field lines side by side name the differing word. Disproven by a `far` mount on a copy built at the
      viewing game's own load, or a first-join mount `near` both ways. Testers' workaround for build 22: after a join
      or rejoin, rest once or travel to a grace before riding near each other. No fix in this build
      (`horse_origin_fix` waits for this probe).
    - **Merged (2026-12-06, static, NOT run in game).** Final indices: `horse_origin_probe` index 124; stamp letter
      `b` (the file carries the batch's last stamp `[defaults 2026-12-06m]`, 145 entries). Switch test:
      `horse_origin_probe_sits_after_revive_players` (adjacency to `revive_players`, index 124; its end and stamp pins
      removed). Details: docs/plans/2026-12-06/03-horse-after-join-probe.md, "Merge into the repo".
    - **Cross review (2026-12-06, static, NOT run in game).** The probe's OS question was the budgeted
      `door_watch::readable`: a question `os_check_budget` refused was kept as "no" for the load key and read `?` with
      no note. Now `readable_always` (the probe's own 2 a load key is the bound). Details:
      docs/plans/2026-12-06/03-horse-after-join-probe.md, "Cross review of the merged build".
    - **Later (item 145).** The partner blinking after a ride end: the ride link re-bases the rider copy every frame;
      the game's own ride end is asked again for a rider left linked (`ride_end_resync`), see item 145.
110. **The other player moves smoothly: the game's chase gets a two-frame time base; clock, event and frame probes
    (2026-12-06, built, NOT run in game; spec docs/plans/2026-12-06/04-smooth-partner-movement.md).** Owner, build 21:
    "The movement visually was not very smooth. There were definitely moments where the guest seemed to be moving in
    30fps, or teleporting around. The nameplate also seemed to skip around a lot at times", and the guest's parries and
    the hits looked late.
    - **The chase rule (static, read-only).** Each frame `0x1403D5AA0` (a remote character's manipulator update) calls
      `0x1403D6940`, which drains the sample queue (`0x1404EA080` per sample) and, when it read one, calls
      `0x1403D62B0(manipulator)` once (return site `0x1403D6A02`); the function's other caller is `0x1403D6E1C` in
      `0x1403D6DC0` (left alone). `0x1403D62B0` computes the error to the new target (+0xE0) and, from the time since
      the last applied sample (+0x148): a jump to the target (flag +0x120 = 1, `0x1403D65F5`) when that time is 0 or less,
      over 2.0 s (`0x1432A3C04`) or the implied speed over 20.0 m/s (`0x142A07FA0`); else velocity +0x100 = error /
      (time x 1.05, `0x142A303E8`); a distance under 0.001 (`0x1432A3BA0`) gives no movement. Then the turn: +0x110 =
      turn delta / time (or the whole delta with flag +0x121 when the time is 0 or less). Within the manipulator's
      functions +0x148 is read only in `0x1403D62B0` (twice: `0x1403D659B`, `0x1403D6669`/`0x1403D66B4`) and written only
      in `0x1403D5AA0` (frame time added after the chase: the whole frame time in mode 1, frame time / the ChrIns'
      omission mode +0xB4 in the third branch) and at `0x1403D6C7E` (0, right after the apply). Between `0x1403D6A02`
      and `0x1403D6C7E` the manipulator itself is passed to no callee. The chase `0x1403D6720` moves by velocity x frame
      time and stops at the target (it passes the remaining error when the step would pass it).
    - **Research 1: who applies the turn value (static).** `0x1403D6150` (called from `0x1403D5AA0`'s third branch):
      with flag +0x121 it applies the whole delta and clears it; else it compares the frame's yaw step (time x +0x114)
      with the remaining yaw to the target (+0xF0 minus the current) and, when the step would pass it, applies the
      remaining rotation and zeroes +0x110: it stops at its target. So the entry floor covers turning too; the
      position-only hook at `0x1403D659B` was not needed.
    - **Research 2: the return site `0x1403D6A02` (static).** Its 14 bytes are two rip-free movs (rax = [rdi+0xA8],
      rcx = [rax+0x190]); a whole-image scan (every rel8/rel32 jump, jcc and call, every 32-bit rva and 64-bit absolute
      value in the image) finds nothing that lands in `0x1403D6A03`..`0x1403D6A0F`; the same scan finds the two known
      calls of `0x1403D62B0` (`0x1403D69FD`, `0x1403D6E1C`). rdi is the manipulator there (set at `0x1403D6973`,
      callee-saved). So the snap counter is built.
    - **Research 3: the guest-only message 0x02 (static).** Its one sender is `0x1404E0220` (called from `0x1404DFA0A`
      and `0x1404DFA61`, also listed at `0x1434D8668`): gated by `0x140CB1300` and protocol 6, it walks the character
      sets round-robin (set index +0x1418, character index +0x141C, at most [+0x1430] characters a frame), and for each
      character the check `0x140509950` refuses it sends an 8-byte type 0x02 with the character's id through
      WorldChrMan's send helper `0x14050BB40` (r8d = 2; to one member `0x140CB2380` or the host `0x140CB24D0`). A
      per-frame character round-robin of the guest, not player movement; its 100-215/s are the character count it
      walks. Not changed.
    - **Research 4: animation ids (SDK).** The SDK charts `CSChrTimeActModule` (ChrIns modules' `time_act`): a ring of 10
      animations (`anim_queue`: animation id, play time, length) with `read_idx` = the last one played or updated. B3
      reads the entry at `read_idx` (id, play time as the elapsed time). Guard and parry animation ids are NOT charted
      (no research on the player's TAE ids was done): B3 logs every animation change of this player and the other player
      while a boss fight is on, which includes guards and parries, and outside boss fights within 10 s after an HP drop.
    - **The model (`unseamless_core::motion::model`, our own words).** Sender at 60 frames/s, 8 ms network ticks on both
      sides, 50 ms plus 0-20 ms uniform jitter, 1 % sender frames without a send and 1 % lost packets, holes of 67 and
      200 ms. On foot (6 and 10 m/s): the game's own time base gives a step spread (CV) of 0.52-0.66, 18-23 % short
      frames and (at 10 m/s) about 500 snaps a minute (the judge's model: 548); two frames give CV 0.18-0.27, 0.2-1.7 %
      short frames, no snap at 6 m/s and 0-2 a minute at 10 m/s outside the holes, 11-15 ms more lag; three frames CV
      0.11-0.17 and 28-33 ms more lag. **Riding is only partly fixed:** two samples read in one frame right after a frame
      with one carry the floor's own lag plus two steps over the floor's time (implied speed 1.55 x the speed with two
      frames, 1.38 x with three), so at 16 m/s with jitter two frames still give 300-400 snaps a minute (the game's own:
      700-800) and three frames 180-250; at 13 m/s three frames end them (0-1), two frames do not (about 170). A
      fixed floor cannot end them at 16 m/s; a later fix would add the samples drained in the apply's frame to the time
      base (it needs a hook in the drain loop `0x1403D69A0`..`0x1403D69E7`, whose bytes hold relative jumps and calls:
      not built, to be planned after B1's live snap counts while riding).
    - **Change A (`smooth_partner`, `smooth_partner_more`).** `unseamless_core::motion` (new): `chase_time` (t unchanged
      when not finite, <= 0, > 2 s or frames 0; else max(t, frames x the frame-time average clamped to [1/60, 1/30])),
      `dt_ewma` (alpha 0.1, a frame over 0.1 s counts as 0.1, not-finite / <= 0 ignored), `frames_bucket`,
      `floor_frames`, `hp_drop`, `clock` (ping/pong texts, `ping_due`, `offset_ms`, `Best`), `EventBudget`, `model`.
      `partner_motion.rs`: `CHASE_PROLOGUE` (15 bytes at `0x1403D62B0`), a jmp-back hook that acts only when `[rsp]` is
      the per-frame apply's return (`0x1403D6A02`), the session is Host or Client at protocol 6, the owner [rcx+0xA8] is
      one of this frame's other players (player set, load status 4, active; refreshed every tick) and its omission mode
      (ChrIns +0xB4) is 0; then [rcx+0x148] = `chase_time(...)`, written only when it changed. The frame-time average is
      updated every tick. Counters (atomics): applies, the time base at the apply in frames (1, 2, 3+), floors written.
      `CHASE_DONE_PROLOGUE` (14 bytes at `0x1403D6A02`): with `net_watch` on, a log-only hook counts applies that set the
      snap flag +0x120. The counters count only the other player the window line follows (`REMOTES[0]`, the same pick as
      the line's position reads); the floor is written for every other player. A prologue that differs: no hook, one warn line, movement as in build 21.
      Live switches `smooth_partner` (index 124 in this spec's tree, on) and `smooth_partner_more` (125, off; "starts
      OFF"), stamp `[defaults 2026-12-06b]` in this spec's tree (the merge assigns the final indices and letter).
    - **B2, the side-channel clock (`net_watch`).** Progress kinds 36 `KIND_TIME_PING` (id = this game's wall-clock ms,
      low 32 bits; who = this run's nonce) and 37 `KIND_TIME_PONG` (id = the ping's id; who = the answering game's wall
      ms, the nonce, whether it hosts). Every 10 s in a session; every game answers at once (whatever its switches say);
      the pinging game takes the round trip on its monotonic clock and keeps the sample with the smallest round trip of
      the last 60 s per player; one line a minute. Wall clock, not monotonic: the offset is between the logs' time
      stamps. Mixed builds: build 21 logs `unknown progress kind 36` per ping, so while one player of the session's
      roster has left 3 pings unanswered (never a ping or pong from it; kept per player, `motion::clock::silent_tries`)
      a game pings only every 5 minutes, even when another player answers. `shared_clock_ms` = the host's clock (on a guest: its own
      plus the host's offset, once known; else its own, and the line says "own clock"); `peer_clock_offset`.
    - **B3, event stamps (`net_watch`).** Every frame in a session: this player's HP drops, the first other player's HP
      drops as read here, the animation changes of this player and the other player while a boss fight is on
      (`boss_rules::fight_boss_handles`, new) and outside one within 10 s after an HP drop of either
      (`motion::anim_kind`), and the fight's bosses' animation changes (each boss through the game's handle lookup), with
      the animation's elapsed time at first sight. At most 4 lines a second, 600 a session (one cap line), 200 animation
      lines per fight, 200 outside fights a session. A session = lobby Host or Client at protocol 6 with another player
      in the roster: the budget and the values start again after one (a guest's leave and rejoin).
    - **B4, frame attribution (`net_watch`).** `game_step_took` (session_actions' timed module ticks, game thread only;
      the co-op thread's `step_took` steps are not counted) adds each tick's time; the net frame step takes the sum once
      a frame (cleared when `net_watch` is switched off); per 2 s window the frames over 4 ms, how many of them were slow
      frames, and the longest, appended to the slow-frame line. Hook time is not in it.
    - **B6, around world resets (`net_watch`).** `world_reset_seen(why)` (instant_join's rest) starts a 5 s watch.
      The network thread's tick (static, read-only): `0x14263C900`, the per-tick sleep the tick `0x14263F180` calls
      (sleep `[mgr+0x6C]` ms, then the receive drain), is referenced only by the manager's vtable `0x14327C238` slot
      +0x80 (and its unwind entry); a whole-image scan finds no jump, call, rva or absolute value landing in its first
      15 bytes (three rip-free movs, `NET_TICK_ENTRY_PROLOGUE`). A log-only jmp-back hook there notes the gap between
      two entries per manager (rcx). Game packets read (the receive hook) or sent (the send hook) give the packet gaps.
      Both keep the longest gap per second of the last 16 s (so the 33 ms ticks of the settle time after a reset never
      push the hole out). Steam's queued packets per player are read once a second; 5 s after the reset one line with
      the longest tick gap and packet gap in the 10 s around it (plus the gap still open) and the most packets queued.
      The game's own send queue is not read (not charted); Steam's queue stands in for it.
    - **Lines.** `partner_motion: the chase hooked at {site} (two-frame time base: on|off)` / warn `the chase reads
      differently at {site} — not hooked (movement as the game does it)`; `the chase's return site hooked at {site}
      (snap count, net_watch)`; the 5 s window line gains `; applies {n}/s, at 1/2/3+ frames {a}/{b}/{c}, floors {f}, dt
      {ms} ms, smooth on|off 2|3, snaps {j}`; `net: clock — the other game ({tag}[, the host]) reads {offset:+} ms from
      this one (round trip {rtt} ms, best of {n})`; `net: event {t} ms (shared clock|own clock) — own|partner|boss hp -N
      | anim A (elapsed E ms)`; the slow-frame line gains `; ours over 4 ms in {k} frame(s) ({j} of the slow ones),
      longest {ms} ms`; `net_watch: the network thread's tick hooked at {site} (its gaps around world resets)` / warn
      `... does not read as expected; its gaps are not measured`; `net: around world reset {why}: longest network tick
      gap {ms|?} ms, longest packet gap {ms} ms, queued sends {n}` (60 a session).
    - **Tests.** `unseamless_core::motion::tests` (chase_time_leaves_zero_negative_and_over_two_seconds_alone,
      chase_time_floors_to_two_frames_and_clamps_the_frame_time, twelve_per_second_input_is_untouched,
      frames_zero_is_off, dt_ewma_ignores_nan_and_spikes_slowly, frames_bucket_counts_the_time_base_in_frames,
      hp_drop_is_a_real_lower_value, the clock tests, the event budget, a_sixty_per_second_chase_is_smooth_with_the_floor,
      riding_snaps_are_fewer_with_the_floor_and_end_at_thirteen_with_three_frames,
      the_unfloored_model_reproduces_build_21, one_silent_player_quiets_the_pings_even_when_another_answers,
      animations_outside_boss_fights_are_logged_only_near_a_hit); `net_watch::tests`
      (the_slow_frame_line_names_our_own_frames, the_gaps_around_a_reset_keep_the_hole_through_the_slow_ticks_after_it,
      each_network_manager_has_its_own_tick_gaps, only_the_game_threads_module_ticks_count_as_ours,
      the_clock_kinds_are_new); `partner_motion::tests` (the_window_line_counts_only_the_partner_it_follows,
      a_new_session_gets_a_new_event_budget);
      `solo_rules::live_default_tests::the_smooth_partner_switches_sit_after_revive_players` (adjacency, the table's
      end, the stamp) and `only_the_switches_that_say_they_start_off_are_off` (now with `smooth_partner_more`).
    - **Next run (SEAMLESS-TEST-8).** The four 2-minute phases (a `smooth_partner` off, b on, c `smooth_partner_more` on,
      d `fast_sync` and `quick_net_tick` off with `smooth_partner` off), on foot and riding, a fight in b and d. Pass: CV
      <= 0.3 on foot in b with `floors` > 0; B3's partner display delay lower in b than in d; the owner calls it smooth.
      Riding in b: expect fewer snaps than in a, not none (the model above); c should show fewer still. Disproven by CV
      above 0.5 in b with floors > 0, or riding snaps in b not below a.
    - **Review fixes (2026-12-06, NOT run in game).** B4 counted the co-op thread's Steam steps (now game-thread module
      ticks only); B6's 64-gap ring lost the reset's hole under the settle time's 33 ms ticks (now the longest per
      second) and measured packet gaps under the tick's name (now the tick hook above, both named); one answering player
      kept the pings at 10 s for a build 21 player (now per player); the other player's animations only in boss fights
      (now also in 10 s combat windows); the event budget was per process (now per session); the window line's chase
      fields mixed players (now the followed one only); this item was numbered "NaN.". Details: the spec's
      Implementation notes, "Review fixes".
    - **Merged (2026-12-06, static, NOT run in game).** Final indices: `smooth_partner` 125 (on),
      `smooth_partner_more` 126 (off); stamp letter `c` (the file carries the batch's last stamp `[defaults
      2026-12-06m]`, 145 entries). Switch test: `the_smooth_partner_switches_sit_after_horse_origin_probe` (renamed from
      `..._after_revive_players`; adjacency to spec 03's `horse_origin_probe`; its end and stamp pins removed). Details:
      docs/plans/2026-12-06/04-smooth-partner-movement.md, "Merge into the repo".
    - **Build 22 review fix (2026-12-06, static, NOT run in game).** The B3 event lines' 600-line budget started again
      on every load inside a session (protocol 6 is left for the whole load). Now only leaving the lobby, or no other
      player in the roster while in the world, ends it; a load logs nothing and keeps the budget. Test
      `a_load_inside_the_session_keeps_the_event_budget`. Details: the spec's "Build 22 review fix".
111. **The guest's slow stamina: no death debuff from a scripted loss, a fair Emaciation, stamina probes (2026-12-06,
    built, NOT run in game; spec docs/plans/2026-12-06/05-stamina-death-debuff.md).** Owner, build 21: "The guest
    experiences stamina regeneration significantly more slowly compared to normal."
    - **The cause (live, build 21 logs).** `features/death_debuffs.rs` counted every debounced HP <= 0 edge. In the
      Chapel of Anticipation (m10_01_00_00, the Grafted Scion's scripted loss) the world owner is held at 1 HP while a
      session guest really reaches 0 HP, so only the guest got death #1 and Emaciation (guest 00:10:45, block
      0xa010000 at the death), re-applied after each load until it rested at a grace about 4 minutes later. After
      Margit both players got it (symmetric).
    - **The size (static, read-only).** The regen rate: `0x1406579B0` calls `0x1404F7EB0` on the player's SpEffect
      list `[chr+0x178]`; it walks the entries (next at +0x30), leaves out an entry whose flag word +0x60 has any of
      0x800C0003, and sums each row's i32 at +0xB8 (stamina_recover_change_speed in the pinned SDK) as a float; the
      caller adds the float at `0x143B3AC20` (reads 45.0) and scales the result by the animation's regen percent and the
      equip-load modifier (constants 100.0, 0.8, 0.7, 1.0 at `0x1432A3C58`, `0x1429CCBC8`, `0x1432A3BEC`, `0x1432A3BF8`).
      Build 21's Emaciation delta of -30 left 15 of 45 per second (a third), 0 from the 6th death without resting, and
      its -300 floor allowed a negative rate. Every other tier is a 10 % penalty. The sum has no character-type branch
      (not a vanilla multiplayer rule).
    - **Change.** `unseamless_core::death_debuffs`: `BASE_STAMINA_RECOVERY` 45.0; `DebuffTier::rates(intensity,
      fair_stamina)`: on, Emaciation = `FAIR_STAMINA_RECOVER_DELTA` (-4.5, written -5) x intensity floored at
      `FAIR_STAMINA_DELTA_FLOOR` -22 (regen never below about half; infinity takes the floor, NaN stays neutral as
      before); off, build 21's `OLD_STAMINA_RECOVER_DELTA` -30 / `OLD_STAMINA_DELTA_FLOOR` -300; `counts_as_death(block,
      scripted)` (false only for a known block in the list). `boss_rules`: `SCRIPTED_LOSS_BLOCKS` and `own_block()` are
      `pub(crate)` (the one source of the map list). `features/death_debuffs.rs`: on the debounced death edge, with
      `debuff_skip_scripted_loss` on, a death in a scripted loss's map is not counted (no tier, no toast, one line); an
      unreadable block counts with one line. `write_tier_row`, with `emaciation_tenth` on, sets every debuff row's
      change_stamina_rate 0 (the paramdef default: "% of max stamina taken per activation", so 1.0 would be a 1 % loss
      each time), change_stamina_point 0, consume_stamina_rate 1.0 and copies guard_stamina_cut_rate /
      guard_stamina_mult live from row 6860 (as the icon) before the overlay; each row's five stamina fields as the game
      loaded them are saved at our first write of the row, and with the switch off they are written back (build 21's
      row, also after an "on" write); a flip of the switch while tiers are on rewrites and re-applies the active rows at
      once (remove-then-apply, as on a death), so it does not wait for the next death. The tier-1 log line says "(slower
      stamina until you rest at a grace)" (the message text stays "Afflicted by Emaciation"). The death debuff messages
      ("Afflicted by ...", "Your afflictions deepen", "Afflictions cleansed") also go through `coop_messages::show` (the
      game's own message line; the overlay toast, off on both PCs, stays) under `debuff_messages`. `stamina_watch.rs` (new): the regen
      trace (feature `stamina-watch`, WorldChrMan PostPhysics: stamina rising 1 s with no drop, no 0.3 s stall and no
      0.5 s frame gap gives the rate, at most every 10 s), the load-end stamina line (2 s after each `world_load` end),
      the diag block's "stamina" section (`diag.rs`) and the event SpEffect log by (effect, entity) (solo_rules' hook at
      `0x1405E2E80`, unchanged: first apply with the row's stamina fields read through SoloParamRepository behind its
      loaded check, a count line per pair every 60 s, and a stop line once a pair has had no apply for 10 s (60 s or
      more after its last line; from the frame tick about once a second), 1000 lines with one cap line; off: build 21's
      silent 600-line cap). The stamina section and the load-end line list a row when any of recover, change rate or
      change point is non-zero (all three default to 0). Reads go through the SDK's live objects (the active main player, its SpEffect list walked at most 128
      entries, the entry's +0x60 flag word); no OS call, no new hook, no new called game address. Each game decides its
      own debuff; nothing is sent (a build 21 peer is unaffected).
    - **Live switches** (stamp `[defaults 2026-12-06b]` in this copy, the merge assigns the letter; 128 entries here):
      `debuff_skip_scripted_loss`, `emaciation_tenth`, `stamina_watch`, `debuff_messages` at 124-127 here, right after
      `revive_players` (127-130 once specs 03 and 04 are merged in front), all on. Off: the Scion death counts (build
      21); -30 / -300 and the rows' other stamina fields as the game loaded them, the active rows rewritten at once; no
      stamina section, no regen trace, no stop lines, the 600-line cap; the death debuff messages as overlay toasts only
      (build 21).
    - **Lines.** `death debuffs: a scripted loss's death (map {map:#x}) - not counted (the world owner is held at 1 HP
      there)`; `death debuffs: this player's map block could not be read at this death - it counts`; `diag: stamina —
      effects {id: recover r, rate c, point p (skipped); ...} sum {s}; chr type {t}; recovery modifier {m}; stamina
      {cur}/{max} (load L{n}, {no debuff | Emaciation x{i} | ...})`; `stamina: regen {r:.1}/s for 1 s (effects sum {s};
      {no debuff | Emaciation x{i}}; recovery modifier {m}; chr type {t}; stamina {cur}/{max})`; `solo_rules: SpEffect
      {id} applied to entity {e} by {source} (caller rva {rva}) (row stamina: recover {r}, rate {c}, point {p})`,
      `solo_rules: SpEffect {id} on entity {e}: {n} more applies in {s} s`, `solo_rules: SpEffect {id} on entity {e}:
      {n} more applies in {s} s, then none for {q} s` (the pair stopped; its last apply was {q} s before the line), the
      cap line `solo_rules: event SpEffect log: line cap reached (1000 lines); nothing more of this kind is logged this
      session`, and `death debuffs: emaciation_tenth is now {on|off} - the active rows are written again`.
    - **Tests.** `unseamless_core::death_debuffs::tests` (emaciation_is_a_tenth_of_base_regen, emaciation_never_halves_
      regen, emaciation_off_is_build_21, a_scripted_loss_death_does_not_count; intensity_deepens_then_floors_every_
      field_including_infinity, each_tier_changes_exactly_its_own_fields and zero_negative_and_nan_intensity_are_neutral
      for both sizes); `stamina_watch::tests` (speffect_log_throttles_by_effect, the_effect_pairs_stay_bounded, the regen
      trace's rates, drops, stalls, full bars and gaps, the game's sum with its skip mask, the line texts);
      `solo_rules::live_default_tests::the_stamina_switches_sit_after_revive_players` (adjacency) and
      `debuff_messages_sits_after_stamina_watch` (adjacency, the table's end, the stamp). Review fixes:
      `features::death_debuffs::tests` (a_fair_row_takes_no_stamina_per_activation, emaciation_tenth_off_restores_the_
      rows_own_stamina_fields, a_switch_flip_rewrites_the_active_rows), `stamina_watch::tests::a_repeating_effect_that_
      stops_gets_its_last_count`, and only_non_neutral_stamina_rows_change_stamina / the regen-sum fixtures with 0 as
      the neutral change rate.
    - **Next run (SEAMLESS-TEST-8; its step 10 of SEAMLESS-TEST-7 becomes "no debuff after the Scion").** The Scion's
      scripted loss: the guest logs `a scripted loss's death (map 0xa010000) - not counted`, no `death #1`; both games'
      `stamina: regen` lines read about 45 x their load modifier; one plain death each: Emaciation, a regen line about
      40/s, cured at a grace; the SpEffect lines go on past 00:17 / 00:30 with their stamina fields. Disproven by a
      regen line clearly below 40/s with no debuff (a second cause: the stamina section names the effect).
    - **Merged (2026-12-06, static, NOT run in game).** Final indices: `debuff_skip_scripted_loss` 127,
      `emaciation_tenth` 128, `stamina_watch` 129, `debuff_messages` 130; stamp letter `d` (the file carries the batch's
      last stamp `[defaults 2026-12-06m]`, 145 entries). Switch test:
      `the_stamina_switches_sit_after_smooth_partner_more` (renamed from `..._after_revive_players`; adjacency to spec
      04's `smooth_partner_more`) and `debuff_messages_sits_after_stamina_watch` (its end and stamp pins removed).
      Details: docs/plans/2026-12-06/05-stamina-death-debuff.md, "Merge into the repo".
    - **Build 22 review fix (2026-12-06, static, NOT run in game).** The skip went by the map alone, so the Chapel's
      revisit (a real Grafted Scion) gave free deaths. Now a death there waits for the story's move to the Stranded
      Graveyard (m18_00_00_00) and is not counted only then; back alive, another map, another death or 120 s without
      the move: it counts. Lines `waits for the story's move`, `the story moved this player to` ... `not counted`,
      `with no story move after it` ... `it counts`. Test `a_chapel_death_counts_unless_the_storys_move_follows`.
      Details: the spec's "Build 22 review fix".
112. **Melina's acceptance reaches the guest's own save whole; probes for seeing and hearing her (2026-12-06, built, NOT
    run in game; spec docs/plans/2026-12-06/06-melina-shared-outcome.md).** Owner, build 21: "The guest had their own
    Melina cutscene when they went into their world, causing them to get the other dialogue where melina mentions they
    have the ring already, like it does in NG+." and "the guest could not see Melina on the ground talking to the Host,
    nor could the guest hear Melina talking."
    - **The three paths (live, build 21 logs; the guest's clock 13.26 s ahead).** (1) 951 and 953, event 950's own
      "done" flags, came on 0.29 s after the host's rest reset (H:22526-22528); `story_flag` shares an Emevd flag only
      once `settled_in_world()` (LOAD_SETTLE 10 s, restarted by `world_reset_now`), so they were never sent; event 950
      only passes right after a rest reset, so this happens every time. (2) 4680 and 4681 (Talk) were sent and applied
      on the guest (G:22040, G:22309) in its per-world view only (flag mode 1: groups 0-5 and 9 per world; 60, 400 and
      710 are the own save); `keep_for_own_world` leaves 3100-4999 out, so nothing wrote them home and F10 dropped them.
      (3) The KIND_GIFT copy of lot 100000 (H:23354, G:22310) put the whistle, with 60100 and 710520, into the guest's own
      save (`award_lot` under APPLYING, no double test). At home the guest's event 950 passed on its first Gatefront
      rest (G:24827-24830, 951 off) and Melina's talk found the whistle owned: the NG+ branch.
    - **Change, Part B.** `unseamless_core::melina` (pure): `MELINA_LOT` 100000, `WHISTLE_FLAG` 60100, `BUNDLE_IDS`
      [951, 953, 4680, 4681], `GRACE_TALK_IDS` (4651, 4652, 4653, 4655, 4656, 4698, 9000, 9001, 9020, 9021), `Bundle`,
      `encode` / `decode` (`name|951,953,4680,4681`; only bundle ids, each once, the last `|` splits), the pending file's
      `file_line` / `parse_file_line` / `replace_line` / `line_for` (one line per character: `character<TAB>bundle`),
      `receive` -> `Take` (AlreadyAccepted, NeedWhistle, WaitWhistle, Write). `flag_sync/melina_share.rs` (new): the
      host's talk award of lot 100000 sends one progress kind 35 `KIND_MELINA_DONE` (id = the lot, who = the bundle of
      the ids that read on there) and then build 21's gift copy (review fix, below); a guest keeps it pending (memory and
      `unseamless-coop/pending-melina.txt`, under its character's name) and, in the world with no load, map exit or
      cutscene and the flag manager, MapItemMan and (in another's world) the home setter there, takes it: the whistle
      first (`award_lot`, once a run), then each listed id that reads off with `set_flag_quiet` (nothing goes on the
      game's own list of flags to send) and `home_write` in another's world; done when every id reads on in the world
      and the own save; a wait is looked at again after 2 s. The file is read again at each load while nothing is
      pending, so a bundle not finished in the session is taken at the next start, at home (a plain write there). A
      host logs and ignores a bundle. A guest's own acceptance in another's world (its own talk awarded the lot) sends
      nothing to the host: 4680 / 4681 set there stay its own (951 / 953 already did, `guest_story_choice`), and the
      award keeps all four plus its whistle in its own save through the same pending path. A received gift copy whose
      lot flag already reads on in the own save, or that follows a bundle taken from the same sender, is skipped. The ten grace conversation ids join the transient seed (read
      once a run; a switch set off in the switch file at that moment keeps build 21's seed) and are refused when another
      game sends them as story flags or offs. Live switch `melina_share` (on; off = build 21: the whistle as a gift
      copy, no bundle, the old seed, no double guard).
    - **Lines (Part B).** Host: `flag_sync: Melina's Torrent accepted here — sharing [951, 953, 4680, 4681] and the
      whistle`. Guest: `Melina's acceptance from {name} received — [..] and the whistle, kept until taken`, `... — the
      whistle given` or `... — the whistle already here`, `Melina {id} on (world ok|no, own save ok|no — {why}|not needed)` (again
      only when the result changes), `Melina's acceptance complete` or `Melina's acceptance pending ({why}); kept for the
      next frame / start` (once per reason), `Melina's acceptance already in this save — nothing taken`; `a gift copy of
      lot {lot} skipped — this save already has it (flag {f})`; `a Melina bundle from a guest ignored (the story goes host
      -> guest)`; `this guest accepted Melina's offer in another's world — kept whole in its own save, not sent to the
      host`; `Melina's acceptance flag {id} on|off on this guest stays its own`; `grace conversation flag {id} from {who} not
      applied`. At most 80 lines of the bundle per session (plus 20 + 20 of the kept / refused kinds), one cap line each.
    - **Part A, static (read-only, 2.7.2.0).** WorldTalkMan's update `0x140EB14D0` loads `[this+0x9350]` at
      `0x140EB16A2` and, when set, calls `0x140EA2140` (one jump into protected code) with the frame time. The slot is
      zeroed by the constructor `0x140EAFE80` (`0x140EAFFDE`) and freed by `0x140EB0430` (`0x140EB05CE`..`0x140EB0606`,
      its destructor `0x140EA20F0` is protected code too); the only other store is in protected code (`0x1459457E7`).
      Talk command 128 `0x140E9F080` (executor case `0x140EAB1EC`, at least 9 arguments, arguments 1-8 read; rcx =
      `[[context+0x10]+0xA8]`, the talk instance's controller): it asks the controller's state (vtable +0x50) and only in
      state 0 stores argument 1 at +0xB8, 2 at +0xBC, 3 at +0xC0, 4 at +0xC4, 5 at +0xC8, 6 (a byte) at +0xCC, 7 (a
      float) at +0xD0, 8 (an integer in degrees, times pi/180) at +0xD4, and sets +0xB0 = 1. Command 129 `0x140E9F120`
      (case `0x140EAB398`, at least 3 arguments): only in states 2-3 stores argument 2 (a float) at +0xD8 and argument 1
      at +0xDC and sets +0xB1 = 1. The spawn step `0x140EA0390` reads the main player (WorldChrMan +0x1E508), its
      position (`0x1403F0E20`) and orientation (`0x1403EEB80`) into its own frame, calls the placement `0x140E9F740`
      (controller, &position, &orientation), turns +0xB8 into a name string (`0x140404800`), builds the creation request
      with +0xBC, +0xC0 and +0xC4, creates the character through `0x140507F80(WorldChrMan, &request)` and stores it at
      the controller's +0xA8 (`0x140EA05F5`).
    - **Part A, the research questions.** (1) Command 128's arguments: as above; argument 1 is turned into a name
      string for the creation, 2-4 go into the creation request (live H:22837: NpcParam 21800000, entity 0; which slot is which is for
      the spawn line), 6 switches the placement's path (`0x140E9F8B3` tests +0xCC), 7 and 8 are a distance-like float and
      an angle the placement uses (it negates +0xD4) — the exact meaning of 1, 5 and 7 is NOT settled. (2) Whether a talk
      start from our tick on an idle +0x9350 instance plays voice and subtitles: NOT settled (the object's update is
      protected code; the poll shows whether its instance has the CSNpcTalkIns fields the listener uses). (3) Does
      `0x140E9F740` read its position and orientation inputs only at entry: NO. It keeps both pointers in its frame
      (`0x140E9F7BB` / `0x140E9F7BF`) and reads through them near its end (`0x140EA0019`, `0x140EA00EE`, `0x140EA0128`,
      `0x140EA01FD`), after many calls: a caller keeps both inputs valid for the whole call (the spawn step passes its
      own frame). **Corrected 2026-12-08 (item 150):** those four sites are STORES, not reads: the placement reads the
      main player itself and writes her spot and (0, yaw, 0, 0) into both outputs on every path with a main player. (4) Whether a guest has a +0x9350 object when not resting: NOT settled statically (created in protected
      code); the poll answers it.
    - **Change, Part A (live switch `melina_watch`, log only).** talk_sync.rs: a 4 Hz poll on the game thread (session
      tick), in a session while flag 9000 reads on here or within 60 s of Melina news (an event 950 cutscene message on
      this game, a Melina flag from the other game, the bundle), one line per change of `[[0x144592C28]+0x9350]`: none,
      or its ESD id (+0x20), block (+0x58), instance (+0x28) with active / base talk / line, the instance's +0xA8
      controller with its request bytes (+0xB0, +0xB1) and ids (+0xB8..+0xC4), the spawned character's NpcParam (+0x60)
      and physics position, and the three objects' vtable rvas (to name their classes later). Every pointer is checked
      readable once per pointer and load (`GraceLinks<7>`: at most one OS question a poll, review fix), a character whose first word is not in the game image
      is not read. The controller's state getter (a virtual call) is NOT called. Three log-only jmp-back hooks, byte
      checked (whole instructions, no relative operand; the hook library moves 15 bytes of each):
      `MELINA_SPAWN_PROLOGUE` (`0x140E9F080`, 20 bytes): rcx, rdx, r8, r9, the five stack arguments (the 6th as a byte,
      the 7th and 8th as floats) and whether rcx is the grace talk's controller (read at the call through known memory, else the poll's reading of this
      load within 1 s, else unknown);
      `MELINA_DISMISS_PROLOGUE` (`0x140E9F120`, 20): rcx, rdx, xmm2; `TALK_START_HOOK_PROLOGUE` (`0x140E9CE20`, 24, the
      talk start the listener calls: installed after the listener's own byte check): logged only for an instance whose
      script the update hook has not seen in this load (talk id, line from memory already known readable, a2, flag, and
      whether it is the grace talk's instance). Not installed when the switch file says `melina_watch` off at start. Caps:
      200 poll lines, 50 per command, 100 talk starts, one cap line each.
    - **Lines (Part A).** `melina_watch: grace talk object none` / `melina_watch: grace talk object exists — ESD {esd}
      block {b}, instance {ti} active {a} talk {t} line {l}, controller {c} state (spawn asked {s}, dismiss asked {d},
      request [..]), spawned NpcParam {n} at (x, y, z) | none; vtable rvas {..}`; `melina_watch: talk command 128 (spawn)
      rcx .. rdx .. r8 .. r9 .. stack [..] (controller of the grace talk: yes|no|yes, as polled|no, as polled|unknown)`; `melina_watch: talk command
      129 (dismiss) rcx .. rdx .. xmm2 .. (...)`; `melina_watch: a talk started outside the update hook: instance {ti}
      talk {t} line {l} (a2 .., flag ..[, the grace talk's instance])`.
    - **Switches.** `melina_share` appended after `revive_players` (index 124 in this spec's tree; the batch table says
      130, the merge assigns it), on, stamp `[defaults 2026-12-06b]` (the merge assigns the letter), 125 entries; the
      table's end and stamp pins moved from `revive_players_sits_after_forward_priority` to
      `melina_share_sits_after_revive_players`. `melina_watch`'s text gains "the grace talk object, Melina's spawn and
      dismiss requests".
    - **Tests.** `unseamless_core::melina::tests` (the_bundle_carries_the_ids_on_at_the_award, the_receiver_writes_only_
      ids_that_are_off, a_receiver_that_already_accepted_takes_nothing, no_flags_without_the_whistle_flag, the_bundle_
      text_round_trips_and_rejects_other_ids, the_pending_file_line_names_its_character, the_pending_file_keeps_one_line_
      per_character, the_grace_conversation_ids_are_not_progress); `flag_sync::melina_share::melina_share_tests`
      (a_gift_copy_is_skipped_when_the_lot_flag_is_on, the_transient_seed_holds_the_ten_grace_conversation_ids, a_host_
      ignores_a_guests_bundle, a_guests_own_acceptance_flags_stay_its_own, a_bundle_waits_for_the_world, a_retried_write_
      logs_only_a_change, the_lines_read_as_specified, the_gift_copy_after_a_taken_bundle_is_skipped, a_pending_bundle_is_
      taken_only_by_its_own_character, an_own_save_refusal_says_why); `talk_sync::grace_probe_tests` (the_grace_poll_runs_only_while_
      melina_is_near, the_grace_line_reads_as_specified, the_command_lines_read_as_specified, seen_instances_belong_to_
      their_load, a_vtable_is_named_only_inside_the_image, a_command_line_never_uses_a_stale_reading, the_grace_poll_keeps_
      to_its_os_budget); `solo_rules::live_default_tests::melina_share_sits_after_
      revive_players`.
    - **Mixed builds.** A build 21 guest logs kind 35 as unknown and takes the gift copy that follows it: the whistle, as
      in build 21. A build 22 guest with `melina_share` off takes no bundle and the same gift copy (build 21). A build 21
      host's gift copy reaches a build 22 guest as before, without a second whistle. A build 21 peer's grace conversation
      flags are refused by a build 22 game.
    - **Review fixes (2026-12-06, two reviews of the build; static, NOT run).** (a) The host sends build 21's gift copy
      right after the bundle (it sent none before: a build 21 guest, or a guest with the switch off, got no whistle at
      all). The progress gate accepts a sender's frames only in rising sequence, so a guest that takes the bundle has it
      before the copy; the copy from the same sender within 60 s is skipped (`gift_follows_bundle`), the bundle gives the
      whistle first. A bundle that does not read is not marked, so the copy gives the whistle then (build 21). (b) The
      pending bundle in memory has its owner (the character name, read without `own_name`'s stand-in); another
      character in the world drops it from memory without touching the file and reads its own line; a bundle kept with
      no readable name is adopted (with its file line) by the next ready frame's character; done removes the owner's
      line. Before, a bundle still pending for one character was applied to the next character loaded without a restart.
      (c) An own-save `no` says why, in the home write path's order: not a flag the home setter writes / live switch
      world_changes is off / the game's home setter or getter is missing / the write does not read back. (d) The command
      lines compare rcx with the grace talk read at the call through memory the OS reported in the last second
      (`readable_cached`, no OS question in the game's talk code), else with the poll's reading of this load within 1 s;
      the poll forgets its reading when it stops and keeps reading past its own line cap while a command kind still
      logs, so a "no" never comes from a stale pointer. (e) The poll asks the OS at most once a poll (6 to 10 ms a
      question in this game); a link past the budget is put off to the next poll, never recorded as refused, so after a
      load or a spawn the chain is read over a few polls. (f) A guest's own award of the lot at home logs that its own
      save has it.
    - **Next run (SEAMLESS-TEST-8).** The host sits first at Gatefront and accepts: the host's share line; on the guest
      the received line, the whistle line, one own-save line per id and `complete`; the poll lines on both games (does
      the guest have the grace talk object, Melina's line ids on the host), the host's command 128 line (the spawn
      arguments). The guest then F10s, goes home and rests at Gatefront: event 950's verdict "ends" (951 on) and no
      scene. Disproven by an own-save line with `no` (the home write refused it), or a first-meeting scene at home with
      every id on (event 950 then tests something else).
    - **Merged (2026-12-06, static, NOT run in game).** Final indices: `melina_share` 131; stamp letter `e` (the file
      carries the batch's last stamp `[defaults 2026-12-06m]`, 145 entries). Switch test:
      `melina_share_sits_after_debuff_messages` (renamed from `..._after_revive_players`; adjacency to spec 05's
      `debuff_messages`; its end and stamp pins removed). Details: docs/plans/2026-12-06/06-melina-shared-outcome.md,
      "Merge into the repo".
    - **Cross review (2026-12-06, static, NOT run in game).** The grace talk poll kept a question `os_check_budget`
      refused as "not readable" for the whole load. Now `readable_now`: no answer puts the chain off to the next poll
      and keeps nothing. Test `a_question_the_shared_budget_refused_is_asked_on_the_next_poll`. Details:
      docs/plans/2026-12-06/06-melina-shared-outcome.md, "Cross review of the merged build".
    - **Build 22 review fix (2026-12-06, static, NOT run in game).** 951 and 4681 in the guest's own save no longer
      mean "already accepted" without the whistle's flag (4681 comes on in the offer's talk, also on a decline): such a
      guest gets the whistle, then 4680. Test `met_and_4681_without_the_whistle_still_takes_the_whistle`. Details: the
      spec's "Build 22 review fix".
    - **Owner decision 2 reversed: a guest-first acceptance reaches the host too (2026-12-06, built, NOT run in game;
      a bullet here, not a new item: the same module and message kind, no new hook or game function).** Owner: "the
      guest accepting melinas offer themselves, should accept it for the host as well." New live switch
      `melina_share_guest_first` (index 144, on, needs `melina_share`; stamp `[defaults 2026-12-06m]`, 145 entries; off =
      build 22 as it was). A guest's own talk award of lot 100000 in another's world keeps the whole state in its own save
      as before and sends ONE kind 35 bundle (`name|951,953,4680,4681`) to the host, never a gift copy; an award this mod
      made never sends (`APPLYING`, `melina::award_step` answers Ignore). The host takes it by the pending path (its
      character's line in `pending-melina.txt`; the whistle first, then the ids still off, quiet writes; AlreadyAccepted
      = 951, 4681 and the whistle's flag: nothing), waiting while any grace conversation flag reads on (or unread), at
      most 180 s (live, build 21 host: 9000 on for the whole 38.5 s Melina sit, H:22407-23728, and every conversation
      flag of that session went off again); its grace talk's award of lot 100000 is skipped once its save has the
      whistle (`talk_award_is_double`, the award hook before the original, caller rva `0xEAA689`). A take that gave the
      host's save something shows "{guest} accepted Melina's offer — Torrent's whistle is yours too" (`coop_messages::
      show`) and, in a session, is passed on as the host's own acceptance (bundle, then gift copy) to every guest: the
      side channel links a guest to the host only, so the host is the one game that reaches other guests; the accepting
      guest's bundle step answers AlreadyAccepted and the copy is skipped. 951 / 953 reaching the host inside the bundle
      is an owner-approved exception to item 85 for the bundle's listed ids only (as story flags they still never reach
      the host). Not seen live: a guest's own grace talk reaching the award in the host's world (build 21 showed its talk
      running Melina's conversation there, H:22945-22947; build 22 refuses those flags from another game; the offer
      branch is not decoded); the path is built anyway. Mixed builds: a build 21 host logs kind 35 as unknown; a build 22
      host with either switch off logs that it ignored or did not take the bundle; the guest keeps its own acceptance in
      every case, and logs the host's answer when a bundle comes back within 600 s. Tests: `unseamless_core::melina`
      (a_guest_first_acceptance_is_sent_once_and_never_from_our_own_award, the_host_takes_a_guests_bundle_only_with_both_
      switches, the_take_waits_while_the_own_grace_talk_is_open, the_hosts_talk_cannot_give_a_second_whistle, only_a_
      hosts_real_take_is_passed_on, and the model tests a_guest_first_acceptance_reaches_the_host_and_the_other_guests_
      once, a_host_that_declined_takes_the_whole_state, crossing_acceptances_give_one_whistle_each, a_bundle_arriving_
      during_the_hosts_own_offer_waits_for_it); `melina_share_tests` (a_host_ignores_a_guests_bundle updated, the_guest_
      first_lines_read_as_documented, the_accepting_guest_skips_the_pass_ons_copy); `solo_rules::live_default_tests::
      melina_share_guest_first_sits_after_os_check_budget` (the table's end and stamp pins moved there). Details, logs,
      failure paths and the one-run proof: docs/plans/2026-12-06/06-melina-shared-outcome.md, "Owner decision 2 reversed
      (2026-12-06)".
    - **Guest-first review fixes (2026-12-06, built, NOT run in game).** Nine findings checked; fixed: (1) a guest whose
      own save already has the whistle now still sends: the award `items_both` skips (Melina's lot from the talk,
      `melina_share::award_skipped` from `gate_award_lot`'s guard) and the talk's own 4680 (set by Talk) are triggers
      besides the award, one bundle per acceptance (`melina::guest_sends`, `SEND_ONCE` 60 s); (2) a pending bundle
      carries its origin (`from_guest`, a third field `guest` in its `pending-melina.txt` line): only a guest's
      acceptance the host took shows the host's message, suppresses the item notice and is passed on (`melina::finish`,
      `whistle_item_notice`), never a guest's own or a stale line finished at home or while hosting later; (3) an
      unanswered send is kept in `pending-melina-out.txt` (the host as a salted hash, `host_tag`, never its id) and sent
      again at each new link to the same host, at most 5 sends (`Outgoing`, `resend_step`, `answers`; replaces the 600 s
      answer window); (4) the conversation wait is one pure step `talk_wait` and the model drives it past 180 s; (5) the
      talk's award guard covers this game's own world, not only the host; (6) a second bundle for the same character
      merges (`merge`) and `receive` answers AlreadyAccepted only with every listed id on (else the ids still off are
      written; `gives_acceptance` keeps 953 / 4680 alone from counting as an acceptance); (7) the batch's other specs and
      items here now name stamp `m`, 145 entries. Kept by choice: the conversation wait for every own-world take (the
      same protection), and the pass-on of a guest's acceptance after the host's restart (the host-first rule, not a
      catch-up). Left open (live): whether the talk offers at all, or takes its NG+ line, when the guest owns the whistle.
      Tests: `unseamless_core::melina` (the_send_triggers_give_one_bundle, an_unanswered_send_is_kept_for_the_same_host,
      a_pending_line_keeps_its_origin, a_second_bundle_merges_into_the_pending_one, the_talk_wait_counts_from_its_first_
      open_read, the_own_worlds_talk_cannot_give_a_second_whistle, only_a_guests_acceptance_taken_by_the_host_is_shown_
      and_passed_on, already_accepted_needs_every_listed_id, and the model tests a_guest_who_already_has_the_whistle_
      still_accepts_for_the_host, past_the_longest_wait_the_take_goes_ahead_and_the_talk_gives_no_second_whistle, a_
      guests_line_finished_at_home_is_neither_shown_nor_passed_on, a_pass_on_reaching_an_unfinished_take_still_writes_
      the_rest); `melina_share_tests::only_the_talks_own_4680_is_an_acceptance_trigger`. Details: the spec's "Review
      fixes to the guest-first path".
    - **Premise disproven (2026-12-07, build 23 logs and static; item 132).** WorldTalkMan +0x9350 is not the grace
      talk: the poll read garbage and every 128 / 129 line said "controller ... unknown". Melina's lines go through
      TalkScript::Update, and her controller is stepped there (item 132). Build 24 removes the poll; the 128 / 129
      lines stay, with the running script's key.
113. **A boss's battle lines stay in each game; shared talk lines never echo or replay; the dying player's own boss line
    is quiet while a partner fights (2026-12-06, built, NOT run in game; spec
    docs/plans/2026-12-06/07-boss-talk-and-echo.md).** Owner, build 21: "Margit bossfight had some issues, the host
    experienced margit repeating his second phase transition voiceline over and over again, the guest did not
    experience this, but once the guest heard it once, it fixed it for the host." and "When the Host died, margit spoke
    his dialogue to like the bossfight was over, margit spoke it again when the guest died as well."
    - **The talk owner (static, read-only, re-checked for this build with `scripts/port/peek.cjs`).**
      `TalkScript::Update` `0x140EA2B10` loads the script's +0x28 (the talk instance) into rcx at `0x140EA2BCD` and
      calls `0x140E9BEB0` at `0x140EA2BDE`; `0x140E9BEB0` is a plain jump to `0x140E9CDB0`, which keeps the instance,
      loads WorldChrMan (`0x143D6D018`) into rcx, passes the address of the instance's +0x40 in rdx and tail-jumps to
      the handle lookup `0x140508CD0` (the function horse_watch byte-checks as `LOOKUP_PROLOGUE` and boss_rules uses for
      the boss bar slots). So **talk instance +0x40 is its owner's handle**, comparable with a bar slot's handle
      (CSFeMan +0x5BF0 + slot * 0x20 + 8). No new hooked or called address: the start `0x140E9CE20` and the end
      `0x140E9D380` keep their build 21 guards (`START_PROLOGUE`, `END_PROLOGUE`).
    - **The four faults (live, test 7 logs; mechanism from the code).** (1) Echo: a report of a talk this game also
      played marked the entry ended and the listened branch always cleared the own record, so the next update reported
      the line again; 0x55 rose from 18 to 93 per 2 s, and an END was lost whenever the own record had just been
      cleared. (2) Replay: a listener restarted a finished line whenever it was not playing and no END came
      (`listen_due` only spaced restarts 0.5 s apart): host starts of 20480000 at 33:55.29, 34:01.81, :08.33, :14.85,
      :21.35. (3) Leak: `REMOTE_STALE` (30 s) dropped the entry while the 5th replay played, the talker path reported it
      as the host's own and the guest played it (the owner's "once the guest heard it once"). (4) Death lines: the kill
      line 20480100 plays only in the game whose player reached 0 HP, and was relayed to the other (H 41322 -> G 43606,
      G 43790 -> H 41420). Kale's lines repeated by the same restart fault.
    - **Change (talk_sync.rs).** The update's decision is the pure `step` (after `receive` and `expire`), with the game
      asked through a small `Env` (classify an owner: boss_rules' bar slots and fight bosses; this player's 0 HP time
      and the other players alive) only when a talk starts; `on_update` reads the script and its instance (+0x40 owner
      added) and carries out the `Actions` (start, end, line skip, reports, logs) after the state's lock is let go.
      With `talk_no_echo` off the listener is build 21's code (`listen_old`).
      - A `boss_talk_local`: a talk whose owner is a boss of this fight (`boss_rules::is_fight_boss`: a bar slot now,
        or the fight's bosses while a bar counted within 10 s, `BOSS_TALK_WINDOW`) is never reported (line or END); a
        report for an NPC whose talk here is the boss's is not played. Classified once per (script, base); an
        unreadable or empty owner is not a boss.
      - B and C `talk_no_echo`: entry phases none / both / started / seen_playing / done. A report of a talk this game
        plays, or played itself lately (`own_played`, at most 64: within 20 s when the report's first line is past 0,
        within 2 s when it began at line 0, which may be the other player's new conversation with the same greeting),
        becomes `both`: absorbed, the own record kept (this game's own END always goes), the entry kept until the
        talker's END, a new base or this game's copy ending; one this game only played lately blocks talking to the NPC
        like a conversation. A started talk becomes `seen_playing` on its own instance, then `done` (never restarted until a report
        of another base); one that never plays is started again at most 2 times 1 s apart, then given up. An entry
        that expires while this game's start of it may still play leaves a replay marker: the talker path does not
        report it; the marker goes when the instance stops playing it. A talker's END for a talk started on another
        instance of the same NPC waits for that instance's update, unless that instance is gone (not updated for 1 s,
        or the same address in a later load not playing it): the updating instance then takes the entry over (starts
        the talk again, or carries out the END), as build 21 did after a reload.
      - D `boss_death_line_quiet`: the first boss talk of this game's own that begins from 0.2 s before to 1 s after
        this player's 0 HP (boss_rules `DEAD_AT`, read through `dead_since`; build 21 live: the partner started the
        kill line about 0.1 s after the 0 HP, latency included) is this death's line: ended at once with `0x140E9D380`
        while another player is alive (`boss_rules::others_alive`), and its restarts (the same script and talk id)
        up to 3 s after the 0 HP, at most 3 re-ends a death; any other boss talk plays (a phase or death line the
        partner causes); nobody else alive (a wipe): kept. A line it ends is not reported; an END goes only for a talk
        whose line was reported.
    - **boss_rules.rs.** `BossView` / `boss_view` (bar slots, `FIGHT_BOSSES`, `LAST_FIGHT` age; locks with
      `try_lock`), the pure `fight_boss_in`, `is_fight_boss`, `BOSS_TALK_WINDOW`, `dead_since`, `others_alive`.
    - **Probes (`talk_watch`, log only).** Each report sent or received with the own record's and the entry's state
      (with the other talk_watch lines at most 200 a load, one cap line); the classification line (owner, the three
      bar handles, the fight's bosses, the last fight's age); boss scripts' talk questions (solo_rules' talk question
      hook asks talk_sync with the asking instance: its owner a boss of this fight -> each (instance, env, answer) once
      a load, at most 100 a session, outside the question budget; the ESD when the instance was classified the boss's
      in this load, else the instance and owner); each D end (talk, ms after 0 HP, restarted or not) and a kept wipe
      line; the relayed start's time when over 20 ms (at most 50).
    - **Live switches.** `boss_talk_local`, `talk_no_echo`, `boss_death_line_quiet`, `talk_watch` appended after
      `revive_players` (indices 124-127 in this spec's tree, 128 entries; stamp `[defaults 2026-12-06b]`; the merge
      assigns the final indices and letter), all on. All three behaviour switches off = build 21's module
      (`live_switches_off_reproduce_build_21`).
    - **Tests.** `talk_sync::echo_tests` (a_line_both_games_play_is_reported_once_and_does_not_bounce, a_late_report_of_
      a_line_played_here_is_not_started, a_finished_listened_line_is_not_started_again, a_start_that_never_plays_is_
      retried_twice, a_replay_is_not_reported_after_its_entry_expires, boss_talk_is_neither_reported_nor_played_from_a_
      report, a_partners_death_line_is_not_heard, the_own_death_line_is_quiet_while_a_partner_fights, a_wipe_keeps_the_
      last_death_line, the_death_line_window, live_switches_off_reproduce_build_21, a_new_conversation_with_the_same_
      greeting_is_heard, a_talk_whose_instance_went_in_a_reload_is_taken_over, only_the_death_line_and_its_restarts_
      are_quiet, and the pure helpers);
      `boss_rules::tests::a_talk_owner_is_the_boss_by_its_bar_or_the_recent_fight`;
      `solo_rules::live_default_tests::the_boss_talk_switches_sit_after_revive_players` (adjacency, the table's end and
      the stamp; `revive_players_sits_after_forward_priority` no longer pins the end).
    - **Review fixes (2026-12-06, built, NOT run in game).** (1) `own_played` took the other player's new conversation
      with the same greeting within 20 s for a late echo: not heard here, and not busy; now a report from line 0 counts
      as played here only within 2 s, and such an entry is busy (`a_new_conversation_with_the_same_greeting_is_heard`).
      (2) An entry started on an instance a reload replaced waited for that instance forever (no restart, the END not
      carried out, this game's own talk unreported until the 30 s expiry); now the new instance takes it over
      (`START_GONE`, `a_talk_whose_instance_went_in_a_reload_is_taken_over`). (3) D ended any boss talk in its
      window, a phase or death line the partner caused too; now only the death line and its restarts, the first-line
      window 0.2 s before to 1 s after the 0 HP (`only_the_death_line_and_its_restarts_are_quiet`); "at most 3
      re-ends" as the spec says (4 ends in all). (4) The given-up line keeps "after 2 retries" (the start and 2
      retries); the spec's log line was reconciled.
    - **Next run (SEAMLESS-TEST-8, Margit).** The phase-2 line heard once per game, no `playing the other player's
      talk 2048xxxx` line on either game, 0x55 near 18 per 2 s during the line; the classification line names the bar
      handle as the owner; one player dies while the other fights: the D line on the dying game, nothing on the
      survivor; Kale's lines heard once. Disproven by a classification line whose owner matches no bar handle while
      Margit's bar is up (+0x40 is then not the boss for this script), or 0x55 rising again during a shared line.
    - **Merged (2026-12-06, static, NOT run in game).** Final indices: `boss_talk_local` 132, `talk_no_echo` 133,
      `boss_death_line_quiet` 134, `talk_watch` 135; stamp letter `f` (the file carries the batch's last stamp
      `[defaults 2026-12-06m]`, 145 entries). Switch test: `the_boss_talk_switches_sit_after_melina_share` (renamed from
      `..._after_revive_players`; adjacency to spec 06's `melina_share`; its end and stamp pins removed). Details:
      docs/plans/2026-12-06/07-boss-talk-and-echo.md, "Merge into the repo".
    - **Build 22 review fix (2026-12-06, static, NOT run in game).** A report of another talk while this game's copy
      of the old one (started for the other player) still plays now leaves a replay marker, so the new talk's END does
      not hand that copy to the talker path as this game's own (it was reported back). Test
      `a_started_talk_left_by_a_new_talks_end_is_not_reported`. Details: the spec's "Build 22 review fix".
114. **Kale and Ranni solid on the guest: the creation-time wander-ghost test drops its "Client" term in a session
    (2026-12-06, built, NOT run in game; spec docs/plans/2026-12-06/08-npc-ghost-look.md).** Owner, build 21:
    "Merchant Kale and Princess Ranni look like ghosts to the guest. The guest is able to interact and speak with them,
    but they are visually ghosts."
    - **Live (build 21 logs).** The guest's look log has exactly 5 lines with chr type 4, all "team 5, look 900" with
      +0x540 -1, effects-module look -2 and row looks -1 -1 -1 -1: Kale (entities 1042360710 / 711) and Ranni
      (1041360700 / 701) at two spots, and 18000701. The host has none; the same entities read chr type 5, team 26,
      look -1 there (18000701: type 5, team 0, look 340 from the effects module). Every other NPC and enemy has the same
      chr type and team on both games. At the guest's session loads its pseudo-multiplayer state read (0, 0, 0) at lobby
      (6, 6): PMI +0x178 = 0.
    - **The test (static, read-only, re-read with peek.cjs for this build).** `0x140509C30` (21 bytes) calls
      `0x14067B5D0` (it returns `[GameMan]+0xD90`, GameMan at `0x143D709A8`, and ignores rcx) and jumps to `0x1409FA6D0`
      (43 callers). That test is true when `[[0x143D81560]+0xC]` reads 6 (this game is a Client), or the
      pseudo-multiplayer state's +0x178 is not 0 (a ceremony made this game an NPC host), or `0x14067B2B0` answers
      true (its body is "al = 0; ret": always false); the terms are read at `0x1409FA710`. `0x140509C30` has exactly two
      callers (a full E8/E9 scan): `0x1404CF2E1` in the character constructor `0x1404CEF50` and `0x140404DC3` in
      `0x140404CA0`; both load rcx from a global first (the test ignores it) and branch on al.
    - **Its consequence (static).** In the constructor (`0x1404CF280`..`0x1404CF346`): when the test is true and the
      NpcParam row has wanderGhostPhantomId (+0x240 > -1) or byte +0x149 >= 0x80 (isChangeWanderGhost), the type
      becomes 4 (`0x1404049F0` writes 4, `0x140402C40` writes 5; the +0x149 path also calls `0x1403F6250` with +0x110,
      the ghost model) and goes through SetChrType `0x1403F62F0`. The second site (`0x140404DC3`..`0x140404E16`) runs the
      same test and stores 4 into the creation data. Chr type 4 then gets the fixed team 5 from the team code
      `0x1403F7840` (via `0x1403FA1E0`) instead of the row's team, and the look choice `0x1403F0C20`
      (`0x1403F0C9B`..`0x1403F0CCD`, past the two explicit looks) takes the row's +0x240 as its PhantomParam look: 900.
      The host (lobby 3) makes the same NPCs type 5, team 26, no look. Not a SpEffect, a draw param, the event scripts
      or the row-look index.
    - **Change.** `unseamless_core::npc_look` (pure): `wander_ghost_answer(original, switch_on, lobby, npc_host)` (a
      "yes" becomes "no" only with the switch on, lobby word 6 and +0x178 == 0; any `None` read keeps the game's
      answer), `caller_name`, `log_masked`. solo_rules.rs: a `Retn` hook "wander-ghost test" on `0x140509C30`
      (`gate_wander_ghost`): the original always runs (no side effects); a true answer is masked to 0 only with the
      switch on and the raw reads saying a session guest with no ceremony. The reads are made exactly as the original
      makes them (raw, null-checked; creation runs in load jobs too, so no `sdk::with_instance` and no `any_session()`).
      A panic returns the original answer. Guards (`install_wander_ghost`, all byte-checked before the hook; any
      mismatch: one warn line, no hook): `WANDER_GHOST_TEST_PROLOGUE` (the whole 21-byte function; the bytes the hook
      library moves hold a relative call, relocated by it, as `STORY_DISTANCE_TEST_PROLOGUE`'s did live) and the
      landmarks `WANDER_GHOST_CTOR_CALL_PROLOGUE` (`0x1404CF2E1`, 9), `WANDER_GHOST_DATA_CALL_PROLOGUE` (`0x140404DC3`,
      9), `WANDER_GHOST_FALSE_PROLOGUE` (`0x14067B2B0`, 3), `WANDER_GHOST_PMI_GET_PROLOGUE` (`0x14067B5D0`, 15) and
      `WANDER_GHOST_TERMS_PROLOGUE` (`0x1409FA710`, 34). Arity row `solo_rules: wander-ghost test` (forwards 4, passes
      1). Live switch `npc_plain_look` (on; appended after `revive_players`, stamp `[defaults 2026-12-06b]` in this
      spec's copy, the merge assigns the final index and letter); off = build 21 (the guest's wander-ghost NPCs are
      type 4, team 5, look 900). Characters already made keep their type until they are next created (the next load
      or world reset).
    - **`npc_solo_look` retired as a rewrite.** Its rewrite (chr type 0 only) could never fire: map NPCs are type 5
      (items 42 and 56 corrected). The switch keeps index 37 and its name; its text is "log only: adds the NpcParam
      row's wander-ghost fields to each NPC's look line (the line itself is written in a session either way)"; it
      adds the NpcParam row's wander fields to the look line (`wander ghost {id} change
      {0|1} ghost model {m}`), read through the character's vtable +0x178 holder as the look choice reads it (landmark
      `WANDER_LOOK_ROW_PROLOGUE`, `0x1403F0C5F`, 72 bytes: the holder call, the row pointer, the +0x240 compare; the
      virtual's address must lie in the game image; any null: `?`). The look line itself stays as before.
    - **Owner decisions.** Investigator 2's variant: only the Client term is dropped; an NPC-host ceremony keeps
      vanilla's ghosts; out of a session nothing changes. Friendly NPCs become team 26 on the guest, so the guest can
      target and hit them as the host can ("a guest can do by hand everything the host can"); Kale's own other-world
      event still makes him immortal on the guest.
    - **Lines.** `solo_rules: wander-ghost test hooked at {site}` or the warn `solo_rules: the wander-ghost test or its
      callers differ at {rva} — not hooked (NPCs as the game makes them)`; `solo_rules: an NPC created as a visitor's
      wander ghost is made solid here (#{n}, caller {rva} constructor, NpcParam {id}, wander ghost {phantom} change
      {0|1}; {all} visitor answers dropped in all)` and `solo_rules: a visitor answer is dropped for a character whose
      row is not read here (#{n}, caller {rva} creation data|other, NpcParam {id}: ...)`, each kind the first 20 (the
      20th saying further ones of that kind come every 1000th), then every 1000th. Ordinary rows are counted only.
    - **Tests.** `unseamless_core::npc_look::tests` (the answer table: (true, on, 6, 0) -> false; a ceremony, the switch
      off, the host's lobby and every other word, a "no", a failed read keep the game's answer; the caller names; the
      log cap; `masked_kind`: a row with +0x240 > -1 or +0x149 >= 0x80 is a wander ghost, any other row plain, no row
      unread); `solo_rules::live_default_tests::npc_plain_look_sits_after_revive_players` (adjacent to
      `revive_players`, on, the table's end and the exact stamp; `npc_solo_look` at 37 says log only and names the
      look line's wander fields).
    - **Review fixes (build 22 batch, static; NOT run in game).** (1) The SAFETY comment of `log_npc_look`'s two row
      calls named the removed `npc_solo_look`; it now names its guard (`code_ok`: `CHR_ROW_PROLOGUE`, `ROW_LOOK_HEAD`,
      `ROW_LOOK_TAIL` checked in `npc_look_log`). (2) `npc_solo_look`'s switch text said it logs each NPC's look and
      team, but the look line is written whatever the switch says; the text now says it adds the wander fields. (3)
      The masked-answer line could not show Kale or Ranni: both callers run the test before they look at the row
      (checked read-only: the constructor runs it for every character whose creation type is 5, i.e. enemies and
      NPCs, then reads `[[chr+0x598]]` +0x240 / +0x149; the creation-data path looks its row up by `[[r14+0x68]+0xC]`
      only after the test), so the first 20 lines went to the guest's first enemies and carried no id. Now the
      answer is still masked for every character (an ordinary row is unchanged by it), but each masked answer is
      sorted by `npc_look::masked_kind` from what its caller holds (`wander_caller_row`: the constructor's rdi = the
      character and r15 = its creation data, whose +0x4C is the NpcParam id the row was looked up by; the
      creation-data path's id; callee-saved registers reach the hook unchanged): wander-ghost rows get the "made
      solid" line with their NpcParam id and ghost fields, rows not read their own line, ordinary rows a count only.
      The reads are the ones the callers themselves make around the call, pinned by three log-only landmarks
      (`WANDER_CTOR_ID_PROLOGUE` `0x1404CF014` 34 bytes, `WANDER_CTOR_ROW_PROLOGUE` `0x1404CF2EA` 49 bytes,
      `WANDER_DATA_ID_PROLOGUE` `0x140404DCC` 34 bytes); a mismatch only drops the id and row from the line (kind
      unread), never the hook. Cost per creation: a few plain reads and atomic adds.
    - **Still unknown.** Which creation site made Kale and Ranni (the masked-answer line names it); whether type 5
      instead of 4 changes anything else on a Client (lock-on, hostility flags reaching the host); that talk and shop
      still work with type 5 (should: talk is gated by the talk range and the talk scripts' client check, not the chr
      type); the NpcParam value 900 at +0x240 is inferred from the code path (the new log fields will show it).
      18000701 (SpEffects 7800 / 9624 on the host) may look solid on the guest now: a separate SpEffect-parity item if
      so (not patched here).
    - **Next run (SEAMLESS-TEST-8).** The guest's log reads Kale and Ranni as "chr type 5, team 26, look -1", no chr
      type 4 look lines; the masked-answer lines appear with their caller; the owner sees Kale and Ranni solid on the
      guest, and talk and Kale's shop still work; a golden NPC summon of the host (Rogier at Margit) still looks like a
      summon on the guest. Disproven by type 4 lines on the guest with masked-answer lines present (another creation
      path), or no masked lines at Kale's spot (the test was not reached).
    - **Merged (2026-12-06, static, NOT run in game).** Final indices: `npc_plain_look` 136; stamp letter `g` (the
      file carries the batch's last stamp `[defaults 2026-12-06m]`, 145 entries). Switch test:
      `npc_plain_look_sits_after_talk_watch` (renamed from `..._after_revive_players`; adjacency to spec 07's
      `talk_watch`; its end and stamp pins removed; the `npc_solo_look` checks kept). Details:
      docs/plans/2026-12-06/08-npc-ghost-look.md, "Merge into the repo".
115. **The golden summon signs: where the guest's go, and a probe (2026-12-06, built, NOT run in game; spec
    docs/plans/2026-12-06/09-summon-signs-probe.md).** Owner, build 21: "The guest is unable to see the golden summon
    signs." Build 22 logs only; nothing in play changes (the guest still sees no NPC sign, the host summons as in
    vanilla).
    - **Why the guest sees none (static and live).** The golden signs are NPC summon signs, placed by the map scripts
      with PlaceNPCSummonSign (2003[25]): 90005780 the boss signs (m10_00 near Margit, m60_43_36), 90005790 the field
      signs (m60_43_37, Stormhill m60_42_39). Both place a sign only in this game's own world: 90005780 waits on a
      condition group with 3[26] "world type 0" (instruction [7]); 90005790 starts with 1003[14] "end if world type 1"
      ([1]). Indexes (host log, build 21): 90005780 [0] 1003[12], [1] 2004[28], [7] 3[26], [11] 2003[25]; 90005790 [1]
      1003[14], [5] 1003[12], [6] 2004[28], [8] 3[26], [18] 2003[25]. A session guest is world type 1, as a vanilla
      white phantom is, so on the guest 90005780 waits forever and 90005790 ends at once: nothing to draw, nothing to
      touch. (Corrected in item 135: wrong for the boss sign; see the correction below.) This is vanilla's phantom rule; no rule of ours adds or removes it (both scripts carry 2004[28], which
      keeps them out of solo_feel's own-world lists; `no_multiplay_walls`, `solo_items_spells` and `guest_solo_state` do
      not reach them). Live (build 21): the host's own world reads 1 at both scripts (m10_00 L1, Stormhill L4); after
      joining, the guest's 90005780 reads own world 0 and its skip-if-other-world 1, 90005790's end-if-other-world 1;
      alone at home own world 1. Neither log has a `pseudo_multi: start` line; nothing logged 2003[25] or a touch.
    - **The sign add (static, read-only).** The 2003[25] case of the bank 2003 handler `0x14056CF80` (the running event
      in rsi, `mov rsi, r8` at `0x14056CFC3`) resolves the NPC entity (`0x1405C65A0`) and calls `0x14060BA50` at
      `0x14056E380`, its only direct caller (no pointer to it in the image): rcx = the event sign ctrl
      (`[CSEventManImp+0x60]`), dl = the sign type, r8 = &NPC entity, r9 = &region, and four stack arguments (entry
      +0x28 summon flag, +0x30 the event's block, +0x38 dismiss flag, +0x40 the last byte): eight arguments. With a sign
      manager at the ctrl's +0x48 it passes them to the manager's add `0x1406FACA0` -> `0x1406FD3A0`, which looks the
      NPC up (`0x1405EF480`), refuses a second sign for it (`0x1406FB650`) and refuses when the character's vtable
      +0x118 answers yes and its +0x130 no, then builds the sign (NPC entity at +0x234, summon flag +0x238, dismiss flag
      +0x23C, type +0x2E), adds it (`0x1406FE110`) and goes on to `0x1406FEDB0` (the add-time path). No lobby or world
      type test for this sign type. The manager's sign count is its map size at +0x18 (the SDK's SosSignMan layout; the
      delete below walks the map's head at +0x10 and erases from the map object at +0x8, so +0x18 is the size word
      after the head: static layout, the size itself not seen read).
    - **The sign delete, 2003[82] (static, R1).** The bank 2003 switch (index - 3, table at rva `0x56F230`) sends 82 to
      `0x14056E3BA`: one argument, the NPC entity (-1 read as 0), and a call of `0x14060BF20` on the same sign ctrl
      (`[0x143D6F788]+0x60`, as the 2003[25] case loads it), which jumps to the manager's delete `0x1406FD8A0` when the
      ctrl's +0x48 holds a manager. That finds the first sign in the map whose +0x234 is the entity, calls out with the
      sign's id (`0x1401D3510` on `[0x143D61EE0]+0x68`, then `0x1406FD9D0` on the manager), frees the sign
      (`0x1406FAE70`), erases its node (`0x1407018D0` on the map at +0x8) and calls `0x140700140`. Not hooked in build
      22 (build 23's placed-sign list needs it).
    - **The summon from a sign (static).** `0x1406F8DB0(sign manager, sign)` returns at once for a null sign, then
      compares the party count PartyMemberInfo +0x1C (`[GameMan+0xD90]`, the getter `0x14067B5D0`) with the session
      player limit `[[0x143D81560]+0x170]` (6 in our session), walks the manager's list at +0x60 for the sign's id (a
      request already made), and for an NPC sign (+0x234 non-zero) calls `0x1406FE9D0`, looks the character up
      (`0x140508D80`) and adds it to the party (`0x1409FC690`); a player sign goes through `0x140CB0210` instead. No
      call to `0x1409FC780`. Direct callers: the touch (return `0x1405B20C1`, in `0x1405B1BB0`) and the add-time path in
      `0x1406FEDB0` (returns `0x1406FEF5E`, `0x1406FEFCC`). `0x1406FE9D0` (read for R1): it drops entries of the
      manager's join list (+0x58/+0x60) whose wide id text (+0x1C) matches the sign's (+0x34), then makes a new
      0x78-byte join record from the sign (id, identifier, type): the summon request's record, not a flag write (the
      spec guessed "sets the summon flag and consumes the sign"; not so on this reading).
    - **The PORT note on item 87 was wrong** (it put NPC signs on `0x1409FC780`, item 59's Tanith / Millicent ceremony):
      corrected there and in docs/PLAYTHROUGH-RISKS.md B6 / B7.
    - **Change (log only).** `sign_watch.rs` (new): two byte-checked `Retn` hooks that only read, installed when the
      live switch `sign_watch` is on in the switch file at start (`solo_rules::sign_watch_off_at_start`); a differing
      landmark leaves that hook out with one line. (1) The add `0x14060BA50` (`SIGN_ADD_PROLOGUE`, 42 bytes: the 20
      moved bytes and on to the ctrl's +0x48 test), forwarding all eight arguments (`hook::forward_with_stack` with 4
      stack slots; `hook.rs` RETN_ARITY row 8/8 tied to `ADD_STACK_SLOTS`, and the port script's ARITY_TARGETS checks
      its one caller passes 8). Landmarks `SIGN_ADD_CALL_PROLOGUE` (the handler's argument stores and call,
      `0x14056E350`, 53 bytes) and `SIGN_HANDLER_EVENT_PROLOGUE` (`0x14056CFC3`). It logs the sign type, NPC entity,
      region, summon and dismiss flags, block and byte from the call itself, the event id and slot (rsi, only when the
      return address is the handler's `0x14056E385` and the event's vtable checks out), the instruction's own argument
      words through draw_watch's reader (`draw_watch::script_args`, split out of its `note`, unchanged there), and the
      manager's sign count before and after the original; once per (NPC entity, load); it hands both flags to flag_sync.
      (2) The summon, hooked at `0x1406F8DB9`, after the entry's `test rdx,rdx; je` (a relative jump: not moved; the
      stack there is still the entry's) (`SIGN_SUMMON_PROLOGUE`, 26 bytes: the 15 moved bytes and on to the party read's
      call), forwarding the four registers (row 4/2). Landmarks `SIGN_SUMMON_ENTRY_PROLOGUE` (the null test),
      `SIGN_PARTY_READ_PROLOGUE`, `SIGN_SUMMON_TESTS_PROLOGUE` (limit, asked list, +0x234, +0x2E),
      `SIGN_PMI_GETTER_PROLOGUE` and the three callers' calls (`SIGN_TOUCH_CALL_PROLOGUE`,
      `SIGN_AT_ADD_CALL_A_PROLOGUE`, `SIGN_AT_ADD_CALL_B_PROLOGUE`). It logs the caller (touch / at the add / other),
      the sign type, NPC or not, the party count against the limit, the outcome the game's own order gives (party full,
      already asked, NPC summoned, player summon asked), the party count and sign count after, and hands the sign's
      flags to flag_sync. The reads (second pass): the fields the game's own code reads in the same call go without
      `door_watch::readable` (an OS question, 6 to 17 ms each in this game): the add's ctrl +0x48 and its manager's
      count, the add's entity / region when r8 / r9 are the handler's own stack locals (entry rsp +0x84 / +0x68, its
      `lea r8, [rsp+0x7C]` / `lea r9, [rsp+0x60]`), the summon's GameMan -> +0xD90 -> +0x1C, `[0x143D81560]+0x170`, the
      asked list only below the limit, and the sign of a touch or of the add-time path; an unknown caller's reads are
      checked, and so are a placed line's event and script words, only after its line is granted. (3) `flag_sync::watch_flag` keeps at most 32
      sign flag ids (lock-free for the setter hook); the setter hook logs each edge of them with the game that set it
      (the game's network receive or this module applying a message = the other game; the own-world writes are left
      out). 100 lines a session in all, through `door_watch::take_line` (one cap line). Live switch `sign_watch` (index
      124 in this copy, after `revive_players`; on; `[defaults 2026-12-06b]`; 125 entries; the merge assigns the final
      index and stamp letter): off at start, nothing is hooked; switched off later, the hooks only call the original.
    - **Lines.** `sign_watch: L{seq} event {ev} placed an NPC sign — type {t}, NPC {entity}, region {r}, summon flag
      {f}, dismiss flag {d}, byte {b}; signs {n0} -> {n1} (slot, block, caller rva, script args, world type, lobby)`;
      `sign_watch: a summon from a sign ({touch | at the add | other}) — type {t}, npc sign {yes|no}, party {p}/{limit},
      result {r} (NPC {e}, caller rva, party then, signs before -> after, summon flag, dismiss flag, world type,
      lobby)`;
      `flag_sync: sign flag {id} {on|off} ({this game | from the other game})`; `sign_watch: {name} not hooked (the code
      differs at {site:#x})`; `sign_watch: not hooked (sign_watch off at start)`.
    - **Tests.** `sign_watch::tests` (the_caller_is_named, a_placement_is_logged_once_per_npc_and_load,
      the_verdict_follows_the_games_order, the_add_arguments_come_from_the_registers_and_four_slots,
      the_lines_read_as_the_spec_says, known_callers_and_the_handlers_locals_are_read_without_asking_the_os); `flag_sync::sign_flag_tests` (the set, the edge rule, the line);
      `solo_rules::live_default_tests::sign_watch_sits_after_revive_players` (adjacent to `revive_players`, on, the
      table's end and the stamp).
    - **Not covered.** A guest places no sign, so its game learns no sign flag ids: its `flag_sync: sign flag` lines
      appear only for a sign it summoned from; the host's summon flag reaching the guest shows in the guest's own `flag:
      {id} on [NetSynced]` line (flag_sync's general flag log) under the id the host's placed line names.
    - **R1 for build 23 (open).** Whether a guest-side add passes the character tests (vtable +0x118 / +0x130) for an
      NPC whose network authority is the host's (a live guest add, or the NPC class's two vtable functions read
      statically); whether the send-home scripts 90005783 / 85 / 93 dismiss an NPC the guest summoned while the host
      is far away (their EMEVD instructions); how a host's summon reaches a phantom's game in vanilla (the party add
      `0x1409FC690` and its network send, or a vanilla co-op log). The 2003[82] delete is answered above.
    - **Next run (SEAMLESS-TEST-8, after Margit's fog works).** At Margit's fog (Rogier) and one Stormhill field sign:
      the host's placed lines, none on the guest (as predicted). The host touches Rogier's sign: the summon line with
      caller `touch`, the party count, and the summon flag's edge (`this game` on the host; the guest's `flag:` line).
      The NPC appears for both. Disproven by a placed line on the guest, or a touch with no summon line.
    - **Merged (2026-12-06, static, NOT run in game).** Final indices: `sign_watch` 137; stamp letter `h` (the file
      carries the batch's last stamp `[defaults 2026-12-06m]`, 145 entries). Switch test:
      `sign_watch_sits_after_npc_plain_look` (renamed from `..._after_revive_players`; adjacency to spec 08's
      `npc_plain_look`; its end and stamp pins removed; the switch-file checks kept). Details:
      docs/plans/2026-12-06/09-summon-signs-probe.md, "Merge into the repo".
    - **Cross review (2026-12-06, static, NOT run in game).** The once-per-NPC placed line read its event and
      `2003[25]` words through the budgeted check after its slot was taken, so a refusal lost them for the load. Now
      `readable_always` (also `draw_watch::script_args`); the add's entity and region from another caller use
      `readable_now`, and a refusal puts the line off without taking the slot. Test
      `a_placement_read_the_budget_refused_is_put_off`. Details: docs/plans/2026-12-06/09-summon-signs-probe.md, "Cross
      review of the merged build".
    - **Correction (2026-12-07, the build 23 session's logs, item 135).** "90005780 waits forever on the guest" is wrong for the boss
      sign: both games logged the same placed line for type 20, NPC 10000716 (Rogier), the guest's at world type 1,
      lobby Client, signs 0 -> 1, tens of ms after the host's (inferred: the game's event sync of the host's 90005780).
      The guest has the sign; it is not drawn because the sign rule refuses it: a Client's co-op slots (ctx+0x4,
      ctx+0x8) are closed and types 0, 15 and 20 need an open slot. Item 135 shows exactly the host's gold signs.
116. **The partner's summoned Torrent shows sooner: the block owner answers a wanted list at once (2026-12-06, built,
    NOT run in game; spec docs/plans/2026-12-06/10-torrent-ready-sooner.md).** Owner, build 21: "Torrent is invisible
    for a brief moment before coming visible to both the host and guest."
    - **Two things (live, build 21 logs).** (1) The partner's horse on the other game: horse_watch summons it for the
      remote rider (item 41), and the copy stays inactive (not drawn, the rider floating) until the character handshake
      readies it. On the guest the host's horse took 1.64-2.44 s (outliers 7.1 s and about 20 s); on the host the
      guest's horse 68-117 ms (the first 6.1 s, unexplained). The traced guest case: the guest's wanted-characters
      list (0x16, sent at once by `join_speed::sync_now` at the summon) was read by the host at H 00:27:26.864 (H:35320)
      and answered (0x17, 184 B, the same leading word) only at 00:27:28.246 (H:35443), on the host's own cadence of
      about 3.05 s; the guest read it and the horse went active about 76 ms later. In the whole session the host sent
      no 0x16 and the guest no 0x17: the host owns the blocks and does the answering. (2) Each summoned Torrent's own
      fade-in: the summon `0x14065ACB0` writes 0 to ChrIns +0x238 (the opacity keyframe multiplier and its previous
      copy) at `0x14065AE27`; every horse read 0.00 there when it first showed (the host's own, the guest's own, the
      remote copy), ordinary NPCs 1.00. That is vanilla (also in solo) and stays.
    - **Correction of item 41 (run 39).** Item 41 read the 5.5 s as this game's own list waiting for its 5 s timer and
      made both timers due at the summon. That half was right (the list now goes out at once), but the rest of the wait
      is the owner's side: the block owner answers a list only when ITS 3 s timer is due.
    - **The reply timer (static, read-only, re-checked).** The getter `0x140CB1300` is true when CSSessionManager +0x1D4
      is at least 3.0 (the constant at `0x1432A3C08`) and the 67 ms tick +0x1CC has come (at least the constant at
      `0x142B9F820`, about 0.067); `0x140CB1380` is the same for the 5 s timer +0x1D8 (5.0 at `0x1432A3C24`). The 0x17
      sender `0x1404E1BA0` asks `0x140CB1300` (the call at `0x1404E1C8D`) and latches a byte of its own object (+0x1388)
      when it is true. The timers' tick `0x140CB7EB0`: once +0x1CC has reached its period it zeroes +0x1CC and every
      timer that reached its own period, then adds the frame time to all four; so a written 3.0 is used on the next
      tick frame. The update order at `0x1404DF951`..`0x1404DF973`: `0x1404E3120`, the `0x1404E2FF0` loop, the 0x17
      sender `0x1404E1BA0`, the `0x1404E1960` loop. 0x03 (block owner) is not a second gate: guest activations at
      20:57.06 and 25:38.03 fell in read windows holding 0x17 and no 0x03.
    - **Change A (`quick_wanted_reply`).** net_trace's per-member read hook (`0x140CB7820`, installed already) calls
      `join_speed::wanted_list_read(member)` when a read returned a message of type 0x16 (`is_wanted_list`: length not
      0, the low byte of the type 0x16), outside the `net_watch` gate; it sets an atomic flag and, under a lock only the
      hook takes (`try_lock`), notes the time since that member's previous list (the member pointer is a key only; no
      byte of the message and nothing of the member is read). join_speed's frame tick (game thread) takes the flag: in a session as Host or Client with the switch on,
      and at least 0.25 s (`REPLY_MIN_GAP`) since the last early reply, it writes CSSessionManager +0x1D4 = 3.0 (never
      +0x1D8; the same field write `sync_now` already makes); a read inside the gap is kept and answered when the gap
      ends (`reply_step`); out of a session or with the switch off the read is dropped. No content check and no
      `sync_now`: answering early only moves the game's own reply forward. Cost: about one extra 0x17 (150-300 B) per
      list read, at most 4 a second; every character a guest newly wants in a block this game owns (enemies, NPCs) is
      readied up to 3 s sooner, and the 3 s job's other consumers (`0x1404E0220`, `0x140A112C0`) run a little more
      often (they already run at every `sync_now`). No wire change; a build 21 peer simply gets its replies sooner.
    - **Change B (`horse_sync_nudge`).** horse_watch keeps a watch (`State.nudges`, apart from the timed `after`
      checks) for each horse this game summoned: while the horse is inactive (+0x1C8 bit 0x10 clear), its rider still
      mounts (pending +0x84 = 5 under +0x18, or its ride node at state 3) and less than 10 s have passed, this game's
      character sync is made due again (`join_speed::sync_now`) when the horse's block (ChrIns +0x30) changes and at
      0.5 s and 2.0 s (`nudge_due`, `retries_due`; a block change and a due retry in one frame are one ask). Never a
      re-summon, never a forced readiness. The watch ends at the horse active, the mount ended, 10 s, or the rider gone
      from the player set (then nothing of it is read again, but its result line is still written). With the switch off
      nothing is asked; the result lines stay (log only).
    - **Lines.** `join_speed: a wanted-characters list was read — reply made due now (reply {n} this session; {off
      cadence: {g} ms after that sender's previous list | on its sender's cadence}; held {h} ms by the gap)`: the first
      10 of a session, then every reply to a list read less than 4.5 s (`OFF_CADENCE`) after the same sender's previous
      one (off that game's 5 s timer: its `sync_now` at a summon, a nudge, a join or a load), within 300 a session and
      one cap line; `join_speed: {n} wanted lists answered early this session` (every 30 s when the count changed)
      counts every one. `horse_watch: summoned horse {h:#x} active after {ms} ms ({k} nudges; ChrIns {c:#x})` and
      `horse_watch: summoned horse {h:#x} still not active after {ms} ms ({the rider's mount ended | watch time over |
      the rider left this game}; {k} nudges[; ChrIns {c:#x}]); no more asks` (100 a session); `horse_watch: summoned
      horse {h:#x} nudged (block change {a:#x} -> {b:#x} | at {t} s; ChrIns {c:#x})` (50 a session). `{h}` is the
      horse's FieldInsHandle saved at the summon (as horse_watch's other lines name it), `{c}` this frame's ChrIns (0x0
      when not found); the rider-left line reads nothing.
    - **Review fixes (2026-12-06, built, NOT run in game).** (1) The "made due now" line had a flat cap of 30: the
      guest's routine 0x16 every 5 s (host log: reads at 00:09:30.0, :35.0, :40.1, :45.1, :50.1 and on) used it up
      about 150 s into a session, so no whistle later could be tied to its early reply (the off-cadence 0x17 send is
      logged only inside a load's detail window). Now the first 10 and then every reply to an off-cadence list are
      logged, with the gap and the time held by `REPLY_MIN_GAP` (`read_gap`, `reply_logged`). The off-cadence test is
      per sender, so a second guest's lists do not make the first's look early. A whistle whose list happens to come
      within 0.5 s of its sender's routine one counts as routine (answered early all the same, in the count line only).
      (2) A watch whose rider left the player set ended with no line; it now writes `... still not active ... (the
      rider left this game; ...)` from the saved handle, reading nothing (`WatchEnd::RiderLeft`). (3) The result and
      nudge lines named the horse by this frame's ChrIns (0x0 when not found); they now name it by its handle, the
      ChrIns as an extra field (`result_line`).
    - **No new game call or hook.** The only new write is the session manager's +0x1D4 (already written by
      `sync_now`); the read hook and the lookup are build 21's, guarded as before.
    - **Switches.** `quick_wanted_reply` and `horse_sync_nudge`, appended after `revive_players`, both on (in this
      spec's copy indices 124 and 125, stamp `[defaults 2026-12-06b]`; the batch merge assigns the final indices and
      stamp). Off: `quick_wanted_reply` = the owner answers on its own 3 s timer (build 21); `horse_sync_nudge` = only
      build 21's single ask at the summon.
    - **Tests.** `net_trace::tests::a_wanted_list_read_is_recognised`, `join_speed::tests::a_wanted_list_is_answered_
      at_once_but_not_more_than_every_quarter_second`, `horse_watch::tests::a_summoned_horse_is_nudged_on_a_block_
      change_and_at_its_retries`, `horse_watch::tests::the_retries_come_in_order_inside_the_watch_time`, `horse_watch::
      tests::every_watch_end_names_the_horse_by_its_handle`, `join_speed::tests::a_list_off_its_senders_cadence_is_told_
      apart_per_sender`, `join_speed::tests::every_off_cadence_reply_is_logged_after_the_first_ten`, `solo_rules::
      live_default_tests::the_torrent_switches_sit_after_revive_players`.
    - **Next run (SEAMLESS-TEST-8).** The host whistles near the guest: on the guest `summoned horse ... active after`
      150-350 ms; on the host, for that list, a "reply made due now" line marked off cadence with held 0 ms (the 0x17
      itself goes out on the session's next 67 ms tick). The guest whistles: the host's view stays at 70-120 ms. The owner sees only the short vanilla
      fade on both screens. Disproven by an early-reply line on the host followed by the guest's horse still taking
      over 1 s (another gate; spec 03's timer fields name it).
    - **Merged (2026-12-06, static, NOT run in game).** Final indices: `quick_wanted_reply` 138, `horse_sync_nudge`
      139; stamp letter `i` (the file carries the batch's last stamp `[defaults 2026-12-06m]`, 145 entries). Switch
      test: `the_torrent_switches_sit_after_sign_watch` (renamed from `..._after_revive_players`; adjacency to spec 09's
      `sign_watch`; its end and stamp pins removed). Details: docs/plans/2026-12-06/10-torrent-ready-sooner.md, "Merge
      into the repo".
117. **While spectating, the skill (Ash of War) box shows the watched player's skill (2026-12-06, built, NOT run in game;
    spec docs/plans/2026-12-06/11-spectate-skill-box.md).** Owner, build 21: "Spectating works properly. However the Ash
    of War / Skill still shows at their own, and not the player they are spectating."
    - **The skill block (static, read-only, re-checked with dumpbin and `scripts/port/peek.cjs`).** The HUD step
      `0x140773DB0` (spectate_hud's hook) reads the main player once (r12 = `[0x143D6D018]+0x1E508`, `0x140773E4E` /
      `0x140773E5E`) and fills the skill box in its own block `0x1407749CD`..`0x140774D8B` with rsi = the HUD (rcx, kept
      at rbp-0x68 and reloaded at `0x140774694`). `0x140D54180` empties a SwordArtsParam {id, row} pair at the step's
      rsp+0x60 / +0x68 (it clears eax and stores it as the id and as the row: the game's empty pair is id 0, null row); three paths (two-handed; one-handed left; the "use right" row bit) choose the pair from r12's own
      weapons: two of them call the lookup `0x140D541A0` on rsp+0x60 (`0x140774A45`, `0x140774B07`), the third copies a
      pair from rbp-0x50 at `0x140774B89`; each also computes the FP cost (edi) and a grey bit from the row. All three
      reach `0x140774BC5`, the instruction after a call of the pair release `0x140D54190` (at `0x140774BC0`; the first
      path jumps there from `0x140774A7D`). From there the box is built from the row alone: "not enough FP" = this
      player's FP (`[[r12+0x190]]+0x148`) below half the cost (r13b), +0xF20 = 1, +0xF28 = row present, the icon block
      +0xF30..+0xF6F from the row's +0x1A, the name at +0x1030 from its +0xC (a negative text id takes a fixed string),
      +0x1068 = greyed (the row's bit, the stack byte at rsp+0x30, or `0x140770F90(rsp+0x58 value, rbp-0x78 value, r12)`),
      +0x106A = r13b; the release is called again on rsp+0x60 at `0x140774D90`. No other read of rsp+0x60 / +0x68 after
      the site.
    - **The lookup and the release (static).** `0x140D541A0(&pair, id)` stores the id at [pair], reads the
      SoloParamRepository global `[0x143D88F78]` (null: the game's own error path, then a second read), takes param
      table 0x52, binary-searches the id and stores the row (or null when not found) at [pair+8]; when the table itself
      is missing it leaves [pair+8] as it was (so the hook stores a null row before calling it). `0x140D54190` is `ret 0`
      (C2 00 00; the spec expected a one-byte `ret`), with no function-table entry: the pair owns nothing.
    - **Research (static).** (1) A whole-image scan for branches into `0x140774BC6`..`0x140774BD2` (direct E8/E9, short
      jumps and conditional branches rel8, conditional branches rel32, 32-bit image offsets and 64-bit absolute
      addresses anywhere in the image): one byte-pattern hit, at `0x140774B8B`, which is inside the 6-byte store at
      `0x140774B89` (not an instruction start); no real branch, no table entry, no function start in the range. (2)
      peek.cjs re-read the 16 bytes at `0x140774BC5` (as the spec gives them), the lookup's first 42 bytes (up to and with
      its rip-relative read of `0x143D88F78`) and the release's 3 bytes. (3) The site follows a call, so no volatile
      register (rax..r11, xmm0..xmm5) is live there; ilhook's trampoline saves rax, rcx..r11, rflags and xmm0..xmm3 and
      the callback keeps every callee-saved register.
    - **Change.** `unseamless_core::spectate::Skill` (`encode` "id grey short", `decode`: exactly three integers, the two
      bytes 0 or 1), `ShownSkill` (`Id(id, grey, short)` / `Empty`) and `shown_skill(watched, last_shown)` (the message,
      else the one shown for this watch, else empty; never the own). `spectate_items.rs`: progress kind 34 `KIND_SKILL`;
      an ilhook jmp-back hook at `0x140774BC5` (14 stolen bytes: `mov rax,[r12+0x190]`, `mov rcx,[rax]`, `mov eax,edi`,
      `cdq`); guards `SKILL_SITE_PROLOGUE` (16 bytes), `SKILL_LOOKUP_PROLOGUE` (42 bytes at `0x140D541A0`; a test checks
      that its rip-relative displacement lands on `SKILL_PARAMS_OFFSET`) and `SKILL_RELEASE_PROLOGUE` (3 bytes at
      `0x140D54190`) and the read-only `SKILL_EMPTY_PROLOGUE` (12 bytes at `0x140D54180`, pinning the empty pair the hook
      copies; not hooked, not called); a mismatch: no hook, one warn line, the box stays this player's own. The hook acts only inside
      `around_hud_step` on the same thread (its own thread-local step, independent of the items' functions and their
      preparation). Not spectating: it reads the pair (id, or -1 for a null row) and after the step the two bytes
      +0x1068 / +0x106A (`OWN_SKILL`, changed only on a change). Spectating (`boss_rules::spectating()`) with `spectate_skill` on, whatever `spectate_hud` says: it stores the
      game's empty pair (0, null row, as `0x140D54180` does), then, for a skill with an id >= 0 and a set repository, calls `0x140D541A0` on
      the same pair (the game builds icon and name from the row it finds); after the step it writes the watched game's
      two bytes (0 and 0 for the empty box). The game whose skill is shown: the one the items picked for the watched
      character in the previous step, when it sent a skill; with no items pick, the only game that sent one; else none.
      A shown skill is kept through a late or missing message; a new watched character starts empty. Sending
      (`send_skill_due`, from spectate_hud's tick next to `send_due`): once when a watch begins, then only on a change,
      at most 4 a second, whatever `spectate_skill` says. The watched game sends only while its own `spectate_hud` is on (spectate_hud's tick
      decides when a player is watched: asked lately or another player dead). flag_sync dispatches kind 34 to
      `on_skill`; a build 21 peer shows its own skill and logs one uncapped "unknown progress kind 34" warn per message
      (once when a watch begins and once per change of the sender's box, at most 4 a second, only while a player is dead
      or spectating; it is forwarded with the guest's log). Accepted as log noise (its game is unchanged); narrowing the
      send to `asked_recently()` would not stop it (a build 21 spectator also asks) and would delay the first message. Live switch `spectate_skill` (index 124 in this copy, on,
      stamp `[defaults 2026-12-06b]`, 125 entries; the merge assigns the final index and stamp letter); off: the box
      shows the spectator's own skill (build 21), the message is still sent.
    - **Lines.** `spectate_items: skill box hooked at {site}` / warn `the skill box reads differently at {rva} — not
      hooked (the box stays this player's own)`; sender once `skill read from its own HUD step (id {id})`; spectator per
      change `sword art {id} (row found yes|no), grey {g}, FP mark {s}` or `no skill message yet - shown empty`; a
      warn for an unreadable message. At most 50 lines a session with one cap line (`door_watch::take_line`).
    - **Review fixes (2026-12-06, in the same copy).** (1) The swap no longer needs `spectate_hud`: `around_hud_step`
      hands the skill the spectate target itself and `skill_mode` decides by it and `spectate_skill` alone (spectating
      with `spectate_skill` off leaves the step alone; before, `spectate_hud` off made the step capture the spectator's
      own box and never swap). (2) The empty pair the swap stores is the game's own (0, null), not (-1, null): peek.cjs
      reads `0x140D54180` as clearing eax and storing it at [pair] and [pair+8]. (3) KIND_SKILL documents the build 21
      noise (above).
    - **Tests.** `unseamless_core::spectate::tests` (skill_text_round_trips, decode_rejects_two_and_four_numbers,
      a_shown_skill_is_kept_through_a_missing_message, no_message_gives_the_empty_box_never_the_own);
      `spectate_items::tests` (a_new_watch_resends_and_an_unchanged_skill_is_not_resent, the_skill_follows_the_items_
      pick_and_never_guesses, the_skill_progress_kind_is_free, the_skill_site_guard_covers_the_stolen_bytes,
      the_swap_stores_the_games_own_empty_pair, the_skill_box_follows_its_own_switch_not_the_hud_one);
      `solo_rules::live_default_tests::spectate_skill_sits_after_revive_players` (the table's end and the exact stamp,
      moved there from revive_players' test).
    - **Next run (SEAMLESS-TEST-8).** One player dies while the other fights with a weapon whose Ash of War differs
      from the dead player's: the dead player's box shows the living player's skill and the spectator's line names its
      id with `row found yes`; the living player two-hands or swaps: the box follows within a second; after the respawn
      the box shows the player's own skill again. Disproven by a `row found yes` line while the box still shows the
      spectator's own skill (the HUD reads the box elsewhere) or an empty box with a message logged.
    - **Merged (2026-12-06, static, NOT run in game).** Final indices: `spectate_skill` 140; stamp letter `j` (the
      file carries the batch's last stamp `[defaults 2026-12-06m]`, 145 entries). Switch test:
      `spectate_skill_sits_after_horse_sync_nudge` (renamed from `..._after_revive_players`; adjacency to spec 10's
      `horse_sync_nudge`; its end and stamp pins removed). Details: docs/plans/2026-12-06/11-spectate-skill-box.md,
      "Merge into the repo".
    - **Build 22 review fix (2026-12-06, static, NOT run in game).** With no items pick (a watch's first step) the
      "only sender" rule now looks only at skill messages that arrived after this player was last alive, so a third
      player's, a departed player's or another session's skill is never shown; a kept skill is dropped when the items
      pick another game. Test `an_old_skill_message_is_never_the_watched_players`. Details: the spec's "Build 22 review
      fix".
118. **No grace prompt after an in-place leave (F10): probe only (2026-12-06, built, NOT run in game; spec
    docs/plans/2026-12-06/12-grace-after-leave-probe.md).** Owner, build 21: "The guest is unable to touch the grace
    after pressing f10 to leave the game. This is fixed by the guest opening the map and teleporting to the grace,
    causing the prompt to reappear after they reload."
    - **What the logs showed (live, build 21 guest log).** After the in-place leave the flags and events were home
      (world type 0, flag mode 0, chr type 0/0, world reset, common and 23 block events restarted), but from then until
      the map travel no grace talk question (env 37 / env 38) was logged, while right after the travel's load they ran
      at once and resting worked. Every grace-gate log was off outside a session, so the gate that refused is unknown.
    - **The grace condition chain (static, read-only; from the spec's judge, re-checked where marked).** The builder
      `0x140590680` calls the constructor `0x1405AAF40` (`0x1405906D2`) and the set-up `0x1405AB760` (`0x140590724`) of
      `CSLuaEventConditionBonfire` (vtable `0x142A6CB88`). The set-up finds or creates the database item
      (`0x1401CA510`), resolves the asset handle into +0x28 (8 bytes, `0x1405AA4E0`), writes +0x30 (a dword, the level,
      from `0x1401C8FB0`) and +0x34 (a dword) (re-checked). `check_condition` (`0x1405AB070`) ends by writing the item
      through `0x1401CA490` (its only caller is the site `0x1405AB42D`, re-checked) with "usable" = none of +0x3C, +0x3D
      (asset not resolved), +0x3E (enemy near, `0x1405AB640`) and the level from +0x30.
    - **Research: the builder's caller (static, read-only).** No direct call or jump reaches `0x140590680`, no 8-byte
      pointer to it and no RIP-relative `lea` of it in the code; its only 4-byte references are its function-table and
      unwind entries. It is reached by a computed call (most likely a block's event-0 RegisterBonfire through the Lua
      binding tables): not found.
    - **Research: the block-event unload (static, read-only).** `0x140588290` -> `0x140589700` (four callers:
      `0x140588290`, `0x1405883A0`, `0x1405884D0`, `0x140588749`) first calls `0x1405890B0`, then EventMan
      (`[0x143D6F788]`) `0x1405E5560(block)`, then erases the block from the tree at its +0x30/+0x38 (`0x14058B1F0`).
      `0x1405E5560` passes the block to four sub-managers: +0x18 `0x140605C00` (the manager only), +0x88
      `0x140609F20`, +0x90 `0x1405FD880`, +0x20 `0x1406072F0`. Whether the Lua bonfire conditions belong to one of
      them is not settled (that is the probe's candidate (a)).
    - **Research: the grace talk queries (static, read-only).** Env 37 (`0x1401C9BC0`) and env 38 (`0x1401C9AC0`) each
      have one caller in the talk dispatcher `0x140EA3B90` (`0x140EA4D69`, `0x140EA4E4D`), which passes `rcx` = the
      address of its own local holding the talk's entity id (filled by `0x140E9BD70(talk instance)`; the same address
      for every grace). Neither reads r8 (the spec said "r8 (the entity)": the entity is `[rcx]`). Both look the entity
      up with `0x1401CAAD0([[0x143D61EE0]+0x88], &entity)` and answer the item's +0x11 (usable, env 37) and +0x12
      (level, env 38); `0x1401C9B50` answers +0x10. The lookup (boot patch: this save's list at database +0x08) walks
      the list (head at list +0x08, next at node +0, item at node +0x10, entity at item +0x08; `0x1401CAAF9`..
      `0x1401CAB21`) and moves a found item to the list's front (`0x1401CAB70`).
    - **Research: the button gate `0x1403F2D30` (static, read-only).** A leaf: no call, no write, no stack frame; 27
      direct callers, among them the talk dispatcher (`0x140EA58CC`: a talking character for which it answers 1 gets
      the default answer) and env 19's setter `0x140EA8610` (`0x140EA8688`: stores the answer at `[talkEnv+0x22]`). It
      answers 1 (closed) when the character's set entry (`[chr+0x10]`) has flag bit 0 at +0xA, or a status (+8) other
      than 4, or flag bit 1 or bit 2 with bit 0 at `[[chr+0x58]+0xC8]+0x24` (the death fade bit, item 108) clear, or
      `chr+0x1CA` bit 0; else 0 (open). It dereferences the entry and the module block without null tests, so it is
      not called: its inputs are read directly (null-checked) in its own order, with the whole function (85 bytes) as
      a landmark.
    - **Candidates (the judge's ranking).** (a) the event restart (`leave_events`, switch 66) duplicates each loaded
      grace's condition or sets one up again outside a load; (b) check_condition's +0x3E "enemy near" after the
      in-place world reset; (c) a grace talk script stuck in a state it reached in the session; (d) a player-side or
      global button gate (`0x1403F2D30`, the global disables in `0x140A656D0`). Weak: flags 200/201, talk_sync's
      "listened" records, env 19.
    - **Change (log only).** `leave_watch.rs` (new): `arm(Arm::Leave)` from instant_leave's `switch_home` (after the
      switch, before the world reset and the events' restart) and `arm(Arm::Load)` from world_load's load end; an arm
      lasts 90 s, starts only out of a session with the switch on, ends at a session or the switch off, and a new arm
      replaces a running one. While armed: solo_rules' talk dispatcher hook drops its session gate for leave_watch only
      (env 37 / 38 of any script, env 56 of the scripts that asked them, also env 56 refused by talk_sync's
      `busy_elsewhere`): env 37 / 38 once per (script, question, entity, answer, env+0x21, env+0x22), carrying the
      script's last env 56 answer; env 56 on change only (review: env 56 is not in the env 37 / 38 key, so a new env
      56 answer does not write the grace questions again); the entity comes from the env 37 / 38 hooks inside the same
      call. The `check_condition` hook logs each condition object (pointer,
      entity, +0x28, +0x30, +0x34, +0x3C/+0x3D/+0x3E) when new or changed, whatever the lobby state. Once a second
      (not during a load): per grace (every one of the 16 graces remembered from checks and talk questions while the
      switch is on, also in a session; review: a grace keeps its place when seen again, so the game's check order does
      not decide which are kept, and a new grace replaces the one seen longest ago among those no talk question asked
      about, so the grace the player stood at is not crowded out) the condition objects checked in the last 2 s and in
      the arm, and its item in this save's list (+0x10 +0x11 +0x12, walked read-only); flags 200, 201, 202 and the
      graces' own flags; the main player's button gate (open, closed with the reason, or unknown). Each on change.
      No write. Game calls (review: the first notes said none): the event-flag getter (`flag_sync::read_flag`, byte-
      checked) for up to 19 flags once a second, and, out of a session while armed, each talk question's own id getter,
      which the dispatcher has just called; the list and the button gate are read, never called. Caps: 400 lines an arm
      (200 of them talk lines), 2,000 a run through `door_watch::take_line`, each with one cap line. Guards:
      `BUTTON_GATE_PROLOGUE` (`0x1403F2D30`, 85 bytes) and `GRACE_WALK_PROLOGUE` (`0x1401CAAF9`, 40 bytes), both
      landmarks (never called or hooked): a differing one leaves its part of the report out ("does not read as
      expected"). `solo_rules::log_grace`'s change key now includes the entity `[rcx]` always (two graces' answers hid
      each other) and its line names it. Live switch `leave_watch` (index 124 in this spec's tree, on, stamp
      `[defaults 2026-12-06b]`, 125 entries; the merge assigns the final index and letter); off: no arm and none of the
      lines (the log key stays).
    - **Lines.** Every arm line starts `leave_watch: +{ms} ms ({leave|load})`: `... armed for 90 s (L{n}; graces seen
      before: ...)` (at +0 ms); `leave_watch: +{ms} ms
      ({arm}) talk ESD {env} asked env {id}(entity {e}) -> {answer}; env+0x21 {a} +0x22 {b}; env 56 -> {c|not asked
      yet|blocked (talk_sync: another player's talk)}`; `... grace {entity} condition {ptr}: asset {h} level {l} +0x34
      {x} flags {3c} {3d} {3e}`; `... grace {entity}: {n} condition object(s) checked in the last 2 s ({m} in this arm);
      database {10} {11} {12} | none (not in this save's list) | ? (why)`; `... flags 200 {a} 201 {b} 202 {c}; grace
      flags {flag v, ...}; button gate {open | closed (why) | unknown (why)}`; `... over ({why})`, also `... over (a new
      arm: {leave|load})` when a new arm replaces a running one. Two lines carry no arm prefix: the install line
      `leave_watch: ready ...` (once, before the switch file is read, so also with the switch off) and door_watch's
      shared run cap line `leave_watch: line cap reached (2000 lines) ...` (once a run).
    - **Tests.** `leave_watch::tests` (arms_after_a_leave_and_a_load_never_in_a_session, the_arm_lasts_90_s,
      conditions_are_counted_per_entity, the_condition_list_keeps_the_most_recent, the_button_gate_follows_the_games_
      order, an_arm_writes_400_lines_200_of_them_talk, graces_are_remembered_least_recent_out, the_check_order_does_
      not_decide_which_graces_are_kept, a_grace_asked_about_is_not_crowded_out_by_checks, a_new_button_answer_does_not_
      repeat_the_grace_questions, talk_lines_name_the_entity_and_the_button); `solo_rules::grace_readback_tests::the_grace_log_key_differs_per_entity`;
      `solo_rules::live_default_tests::leave_watch_sits_after_revive_players` (the table's end and the exact stamp).
    - **Next run (SEAMLESS-TEST-8).** The guest: F10 with `leave_events` on, stand 10 s at the grace rested at in the
      session and at one not rested at, press interact, try a door or an item; travel by the map to the same grace and
      repeat (the load arm is the control); rejoin, F10 again with `leave_events` off, repeat. Reading: two live
      condition objects per grace after the leave and one after the load -> (a); +0x3E set after the leave only -> (b);
      no env 37/38 line, or env 56 staying blocked -> (c); the button gate closed after the leave only -> (d); the
      prompt in the second leave but not the first -> (a) by the A/B.
    - **Merged (2026-12-06, static, NOT run in game).** Final indices: `leave_watch` 141; stamp letter `k` (the file
      carries the batch's last stamp `[defaults 2026-12-06m]`, 145 entries). Switch test:
      `leave_watch_sits_after_spectate_skill` (renamed from `..._after_revive_players`; adjacency to spec 11's
      `spectate_skill`; its end and stamp pins removed). Details: docs/plans/2026-12-06/12-grace-after-leave-probe.md,
      "Merge into the repo".
119. **Side fixes the build 21 session showed: the grace menu's gives are not copied, a budget for the OS memory
    checks, the forwarded log, the grace repair's read-back, an unshared kill line (2026-12-06, built, NOT run in game;
    spec docs/plans/2026-12-06/13-session-side-fixes.md).**
    - **The grace menu's gives (live, build 21 host log H:39391-39394; guest G:41550-41551 / G:41893-41894).** A Golden
      Seed used at a grace took goods 10010 x-1 and gave goods 1001 x1 through the direct give `0x1405EBC80`, called from
      talk command 52 (return rva `0xEA9CF5`), the same call an NPC's gift uses: the mod copied the 1001 to the other
      player each time. Goods category `0x40000000` (handins.rs). R1 (inferred from the ids, not checked in the param
      table): the grace menu's goods are taken as Flask of Crimson Tears 1000-1025, Flask of Cerulean Tears 1050-1075 and
      the Flask of Wondrous Physick 250-251; only 1001 was seen live. R3: no base-game NPC conversation is known to give
      one of them (the talk scripts were not searched). Melina's whistle comes through the item lot award (KIND_GIFT),
      not the direct give, so it is not touched.
    - **What tells the grace's talk at the give (static, read-only, R2).** The TalkScript constructor `0x140EA2220`
      builds the talk environment `CS::CSEzStateTalkEnv` (vtable `0x142C05018`; its +0x08 the TalkScript, +0x10 the
      talk ESD id, +0x18 the talk instance) and the command executor `CS::CSEzStateTalkEvent` (vtable `0x142C050C8`;
      +0x08 the TalkScript, +0x10 the talk instance, +0x18 the talk ESD id); the TalkScript keeps the environment at
      +0x10, the executor at +0x18, the ESD id at +0x20 and the instance at +0x28. Each vtable is used by this
      constructor only. The executor's command function (vtable slot 1, `0x140EA87F0`, `rcx` the executor) runs talk
      command 52; before it calls the give it has reused the register that held the executor for the item category, so
      the give cannot reach the executor from its own registers. The grace's talk asks the grace questions (env 37
      usable, env 38 level) through `0x140EA3B90` (the environment's slot 1), which solo_rules hooks always; its
      `rcx` is the environment, so the ESD id of a script that asks env 37 / 38 is a grace's. Grace talk is updated
      through WorldTalkMan +0x9350, not TalkScript::Update (talk_sync's update hook never sees it). Flag 9000
      (resting) was not used: Melina's talk also runs at a grace.
    - **Change (live switch `no_grace_gift_copy`, index 124, on).** `flag_sync/grace_gift.rs` (new): a jump-back hook at
      `0x140EA87F0` (`TALK_EVENT_RUN_PROLOGUE`, 18 bytes: the 14 moved bytes end on an instruction boundary) keeps the
      executor in a thread-local; at the give, `grace_talk_now` checks the executor's vtable (`TALK_EVENT_VTABLE_OFFSET`)
      and reads its ESD id; `note_grace_talk_esd` (from solo_rules' talk question hook, in a session and, with the
      switch on, outside one: the review found a solo seed before the first session went to the hand-in learner) learns
      the grace ESD ids (up to 4; one capped line each). Pure `gift_copy(caller, qty, goods_id, grace_talk, grace_goods)
      -> Copy { Send, NotGrace, HandIn, Other }`: a talk give from a grace's talk, or of one of the grace goods (the
      second guard, used also while the talk is not known), and a talk take of a Golden Seed 10010 (live) or Sacred Tear
      10020 (inferred) (`GRACE_TAKES`, the third guard, with the goods guard), is `NotGrace`; it is not copied and a take
      is not learned as a hand-in (a Golden Seed is not learned as an NPC hand-in item); lines `flag_sync: the grace menu gave item {id}
      (x{q}) — not copied (each player upgrades their own flasks)` / `... took item ... — not a hand-in, not copied`
      (200 lines, one cap line). Off: build 21 (copied). Not done: the extra 1001 each player got in test 7.
    - **The OS memory checks (live: guest 960 asks, 9,301 ms; host 768 / 4,611 ms; 6-10 ms each).** Live switch
      `os_check_budget` (index 125, on): `door_watch::readable` asks the OS (`VirtualQuery`) at most once per 0.5 s per
      process (`OS_ASK_GAP`, a lock-free claim); an ask over the budget is "not known now" (`readable_now` -> None,
      `readable` -> false, so a probe skips its line). Not budgeted: `readable_always` (build 21) for the callers whose
      answer decides behaviour (solo_feel's boss fog rules through `instruction_ids` / `current_index`, spirit_share's
      create guard, the grace give), the probes with their own budget (wall_watch's walk, objact_watch's node walk) and
      the one-shot reads a refusal would lose for the session (review: `dump_event`, whose key is kept before it reads,
      once per (event, block) and 600 a session at most; solo_feel's install-time mode line); and every ask made through
      `Known::check` (asked once per pointer per load, so a budget refusal would have been kept for the load: the camera
      guard and cutscene_watch keep build 21's behaviour). objact_watch's entry-array check (once per array per load)
      uses `readable_now`: an ask over the budget keeps nothing (`keep_array_answer`) and the next walk asks again
      (review: build 22's first cut kept the refusal for the load). The `memory checks so far` line also counts the
      asks made outside the budget and the skipped ones, and names the five callers with the most OS time
      (`#[track_caller]`, a table of 16 locations, try_lock); the switch's text says that only the probes are limited.
    - **The forwarded log (live: F2 started at record 33).** Cause (static, this code): the guest's driver drained the
      forward queue from the session's start; the host drops a `Log` record of a peer it has not linked (`Peer::handle`:
      `is_host() && is_linked(from)`), and it links the guest only when the guest's proof arrives, so the rejoin's first
      32 records were sent before that. Under `forward_priority`: the queue is held from `forward::set_enabled(true)`
      until this game has had the host's proof (`peer.is_linked(host)`) for 1 s (`hold_due`), and while held a full
      queue drops every new record, whatever its rank, instead of its first ones (`enqueue`; review: a high line evicted
      a held first record; instead of the spec's separate 64-record hold); `net: +` joins `DROPPED_STARTS`; the
      periodic diagnostic block is forwarded once per link; an ordinary line whose text (digits and the hex after them
      masked) comes again within 10 s is sent once, then one `(repeated N times) ...` line at the next drain after its
      window (64 texts at most), except the flag_sync and world_load lines (`FOLD_EXEMPT_MODULES`, review: the logs are
      aligned by their flag and load ids; each still goes as in build 21).
    - **The grace repair's read-back (log only, `grace_list_repair`).** The 3 s line now also reads this game's bonfire
      database item through the lookup `0x1401CAAD0(database, &entity)` (`GRACE_DB_LOOKUP_PROLOGUE`, bytes 0-15; the
      boot patch rewrites bytes 16-20): +0x10 (list level, read by `0x1401C9B50`), +0x11 (usable, env 37, `0x1401C9BC0`),
      +0x12 (level, env 38, `0x1401C9AC0`), and says `repair took` (in the list with a list level above 0) or `repair
      did not take`.
    - **An unshared kill (log only, `net_watch`).** A map-block flag (10 digits) an event script turns on, whose event
      is an enemy death event (seed 90005300, inferred from the build 21 host dump right after flag 1041370340; others
      learned from a flag set within 0.2 s after this game's kill runes), with no kill runes on this game within 1 s,
      gets one line naming the flag, the event and how long before it this game's last world reset ran (50 lines; the
      other game's runes are not reported to this game). The event id is read from the flag tag's +8 only from the
      region cache, never from the OS (review: the first cut asked the OS inside the flag write under the budget); a flag
      whose event was not read is counted, and the count goes out in one line at most once a minute (30 lines), so a
      quiet log tells "no unshared kill" from "not judged".
    - **Tests.** `flag_sync::grace_gift::tests` (a_grace_menu_give_is_not_copied, an_npc_gift_is_still_copied,
      a_hand_in_is_never_copied, a_seed_taken_before_the_grace_talk_is_known_is_not_a_hand_in);
      `door_watch::tests::an_ask_over_budget_is_unknown_not_false`, `known_asks_are_never_budgeted`;
      `objact_watch::tests::an_ask_over_the_budget_is_asked_again_on_the_next_walk`; `forward::tests`
      (each_forward_rule_ranks_its_line: `net: +` is Drop now, the_periodic_block_is_told_apart,
      a_repeated_line_is_sent_once_then_counted, the_queue_waits_for_the_hosts_link, a_held_queue_keeps_its_first_records,
      flag_and_load_lines_are_not_folded); `solo_rules::grace_readback_tests::the_repair_read_back_says_whether_it_took`;
      `net_watch::tests` (a_kill_elsewhere_is_named_with_the_reset_age, an_event_setting_a_flag_right_after_a_kill_is_learned,
      a_flag_whose_event_was_not_read_is_counted);
      `solo_rules::live_default_tests::grace_gift_and_os_budget_sit_after_revive_players` (indexes 124 and 125, 126
      entries, stamp `[defaults 2026-12-06b]`; the table-end checks moved there from
      `revive_players_sits_after_forward_priority`).
    - **Next run (SEAMLESS-TEST-8).** A Golden Seed at a grace by each player: `the grace menu gave item ... not
      copied` on the user's game and nothing received on the other; `talk ESD ... asks the grace questions` once. The
      `memory checks so far` lines: the asks inside the budget (all asks minus those "outside the budget") about 2 a
      second at most, with their callers; the share of `dump_event` and the other unbudgeted callers decides whether
      they need a budget of their own. A Sacred Tear at a grace (R1: which goods it gives and takes). The forwarded copy: no `net: +`
      lines, one diagnostic block, `(repeated N times)` lines, and the rejoin's first records. The repair lines say
      took / did not take. Any unshared kill names its world-reset age. Disproven by a grace give copied with the switch
      on (the ESD id or the vtable reads differently: the goods guard still holds for flasks), or the host's forwarded
      file still starting past record 1.
    - **Merged (2026-12-06, static, NOT run in game).** Final indices: `no_grace_gift_copy` 142, `os_check_budget`
      143; stamp letter `l` (the file carries the batch's last stamp `[defaults 2026-12-06m]`, 145 entries). Switch
      test: `grace_gift_and_os_budget_sit_after_leave_watch` (renamed from `..._after_revive_players`; adjacency to spec
      12's `leave_watch`; the only test that pins the table's end: 144 entries, `os_check_budget` at 143 and last, stamp
      `[defaults 2026-12-06l]`; since spec 06's guest-first switch the end, 145 entries and stamp `[defaults 2026-12-06m]` are pinned by `melina_share_guest_first_sits_after_os_check_budget`). Details: docs/plans/2026-12-06/13-session-side-fixes.md, "Merge into the repo".
    - **Cross review (2026-12-06, static, NOT run in game).** Three callers of specs 03, 06 and 09 still kept or
      wrote a "no" that only meant the shared budget refused the question: horse_origin_probe -> `readable_always`, the
      grace talk poll -> `readable_now` (put off, nothing kept), the sign placed line -> `readable_always` and
      `readable_now` for its entity and region (put off). Details: docs/plans/2026-12-06/13-session-side-fixes.md,
      "Cross review of the merged build".
120. **Leaving and rejoining without a restart: research and log-only probes (2026-12-07, built, NOT run in game;
    spec docs/plans/2026-12-07b/01-rejoin-without-restart.md; the fix follows in the next plan).**
    - **What test 8 showed (live).** Guest runs 2 and 3: about 119.5 s after the world load, with no join running, the
      game called the container's veto method `0x1423F82E0` itself; the veto hook took it for this mod's join, landed
      its holder on that container and latched `VETO_FIELD_READ`, and the next F9 found `[G+0x60]+0x708` null and
      blocked every join until a restart (CANNOT_JOIN). Both sides: after a partner quit, the survivor kept sending, which
      reopened a Steam session to the player who left; it timed out into state 5 and every send of the next link
      returned EResult 35 for the whole handshake window ("Couldn't reach your friend").
    - **Research 1 (static): what calls the veto method.** It is `ManagerImplSteam@DLNR3D`'s vtable slot +0x8; the
      image holds no direct call to it, so the caller cannot be named statically. The session readiness `0x142401750`
      (`SessionSteam` slot +0x8) is not on the path: the foreign call wrote no create-gate4 line (the spec's "vtable
      caller of the readiness method" is dropped). More than one container exists: the container constructor
      `0x1423F5E30` is called only by the factory `0x140CAD070`, which has three callers (`0x140C91ED0`, `0x140CABD50`,
      `0x140CAE8B0`); the destroy `0x1423F57A0` is reached from `0x140CAD0B0`. Whether the call runs only because the
      mod holds the online-availability or host-validity gate open is not settled statically. The foreign-call line
      answers both from the live call: its return address, four return-address candidates from the stack, and whether
      `rcx` is `[G+0x60]`.
    - **Research 2 (static): the container cleanup `0x1423F6EE0`.** With `[C+0x41]` set it drops one reference of the
      holder at `[C+0x708]` and writes `[C+0x708]` = 0; with `+0x41` clear it touches neither. Callers: the container
      shutdown `0x1423F6480` (from the destroy `0x1423F57A0` and the network facade's `0x1423F66E0`), the facade's
      `0x1423F6560`, and the establish handler `0x1423F67D0`'s own bail. The foreign veto path does not call it
      statically; the cleanup line tells whether it ran between the foreign landing and the null.
    - **Research 3 (static): the holder's life.** Releasing the last reference destroys the holder, and the holder's
      destructor destroys the socket-manager wrapper it wraps: the mod's `STANDUP_CONNECTION` when the holder is the
      mod's. A re-land after a release therefore needs a fresh standup (planned fix A2).
    - **Research 4 (static): the entry prologues.** `CONTAINER_CLEANUP_PROLOGUE` (`0x1423F6EE0`, 15 bytes: mov rax,rsp;
      push rbp; lea rbp,[rax-68h]; sub rsp,160h), `ESTABLISH_HANDLER_PROLOGUE` (`0x1423F67D0`, 18 bytes: mov rax,rsp;
      push rbp; push rdi; push r14; lea rbp,[rax-5Fh]; sub rsp,0B0h), `SESSION_ESTABLISHED_PROLOGUE` (`0x1423F8820`,
      `ManagerImplSteam` slot +0x68, 18 bytes: the same shape with lea rbp,[rax-28h]; sub rsp,110h). Whole
      instructions, no relative operand, and no branch in the image lands inside them (a byte scan's one hit inside the
      cleanup's bytes, `0x1423F6E64`, is the displacement of a call that starts at `0x1423F6E63`, not an instruction).
      `check-source.cjs` pairs them with their `*_OFFSET` by name: all three read "matches" on the installed exe.
    - **Research 5 (static): `SteamNetConnectionInfo_t`.** 696 bytes, 8-byte packing (`steamnetworkingtypes.h`):
      `m_eState` at 176, `m_eEndReason` at 180, `m_szEndDebug` (128) at 184, `m_szConnectionDescription` at 312,
      `m_nFlags` at 440. `steam::ConnInfo` with a const size and offset assert.
    - **Change (live switch `rejoin_watch`, index 145, on, stamp `[defaults 2026-12-07a]`, 146 entries; read at start
      for the hooks).** Log only: no lever, no latch, no Steam call that changes a session; no new message kind (mixed
      build 22 / 23 pairs are unaffected).
      `session_probe`: `JOIN_IN_FLIGHT` (set by `call_join` around the join wrapper call only, cleared by a guard on
      every way out; a label, nothing decides on it) and `CREATE_IN_FLIGHT` (the same around the create wrapper call
      in `call_create`). `log_veto_field` calls `note_veto_call` first, before the `VETO_FIELD_READ` early return;
      pure `foreign_veto(in_join, in_create, container, g60)` and `veto_verdict` (`[G+0x60]` read only with a join or
      create in flight); the line reads `[rsp]` and scans 0x200 stack bytes for the first 4 values inside the game
      image (the hook's own stack, read as `caller_of` does); `G`'s fields (`+0x60`, `+0x0c`) through
      `door_watch::readable_always` (G lives for the process), the container's through the budgeted
      `door_watch::readable`. Three jmp-back entry hooks (installed only when the switch file does not say
      `rejoin_watch = off` at install, `solo_rules::rejoin_watch_off_at_start`, and the prologue matches, else one
      line each) keep an entry note (8 at most; notes dropped over that are counted and reported in one line);
      `rejoin_tick` (each frame after `world_load::tick`) reads the "after" values on a later frame and writes the
      line. `drive_p2p` writes one line when its ping goes after the side channel's link ended. `game_p2p_state` reads
      the legacy `GetP2PSessionState` (slot +0x30) through the interface the standup resolved.
      `steam`: `LinkStatus::describe_full` (state, end reason, end debug text cut at the first NUL, 127 bytes at most,
      scrubbed by `privacy::text`, then `describe`'s fields; `describe` unchanged); `Networking::send_code` returns the
      EResult (it replaces `send_to`; the transport counts a report only on OK, as before).
      `coop`: `LinkStatus` is resolved before `AcceptSessionWithUser`, so "before the first send" sees Steam's state
      before this link touches it; pure `SendWatch` (first failure, failures counted with up to 8 codes, sends after a
      goodbye until the link ends or 10 s pass); goodbyes are seen through `take_progress` (session kind from the
      partner); the give-up line carries the failure count and codes in place of a separate summary line; "link kept"
      adds the time since that player's last goodbye.
      `logsend` (launcher): the one-line summary gains `Flags: ...` from the staged mod log only (`veto outside our
      join`, `EResult 35 on first send` when under 0.05 s after the link start, `joins blocked`), each once, words only.
    - **Lines.** `session-probe: veto call outside our join — {caller}, stack {rvas}; container {c} ([G+0x60] {g}, same
      {yes|no}), +0x708 {h}, +0x7c0 {f}; {s} s after the load; lobby {l}; first lever {done|not yet}; in our join
      {yes|no}; in our create {yes|no}` (caller `caller rva 0x..`, `caller: this mod (0x.., outside the game image)`
      or `caller unknown`; once a minute, 20 a session);
      `session-probe: container cleanup ({caller}) on {c}: +0x41 {x}, +0x708 {a} -> {b}, holder refs {n}`;
      `session-probe: establish handler {connection-establish 0x1423f67d0|session-established 0x1423f8820}
      ({caller}) on {c}: +0x708 {a} -> {b}, +0x7c0
      {x} -> {y}`; `session-probe: game-p2p ping to {peer} {s} s after the side channel's link ended (last state ..)`;
      `coop: before the first send to {peer}: {describe_full}; game p2p {state}`; `coop: first failed send to {peer}
      (EResult {e}) {s} s after the link start, {since the last goodbye}: {describe_full}`; `coop: sends after the
      goodbye from {peer}: {n} over {s} s; {describe_full}`; `coop: {n} failed sends to {peer} this link (EResult
      {codes}); {describe_full}`; `coop: the handshake with {peer} never completed: {n} failed sends (EResult {codes})
      ({since the last goodbye}); {describe_full}`; `session-probe: {n} container entry note(s) dropped (8 were already
      waiting for a frame): those calls ran, their lines are missing`; `session-probe: rejoin entry hooks not installed
      (live switch rejoin_watch is off at start)`. Each kind 20 a session (`door_watch::take_line`, which writes the
      kind's "line cap reached" line at its 21st call; the entry hooks keep taking notes until that line is written).
    - **Review fixes (static, 2026-12-07).** (1) The entry hooks' "off at start" read `LIVE_ON`, which still holds the
      built-in default when session_probe installs (before the first `live_poll`): a switch file saying `rejoin_watch
      = off` placed the hooks anyway. Now `solo_rules::rejoin_watch_off_at_start` reads the file at install, as
      `door_watch_off_at_start` does. (2) The create wrapper calls the veto method too (build 22 host run 1: a
      veto-field line inside its drive-create call), so every host create would have written the foreign-call line and
      raised the launcher's `veto outside our join` flag: `CREATE_IN_FLIGHT` marks the mod's own create. (3) `[G+0x60]`
      went through the OS-budgeted check on every veto call: a refused ask made this mod's own join read as foreign and
      took the minute's slot; now it is read only with a join or create in flight, without the budget (G lives for the
      process). (4) The entry hooks stopped at 20 notes, so `take_line`'s cap line was never written; they now stop
      after it (`entry_open` = `door_watch::cap_open`), and notes dropped over 8 waiting are reported.
    - **Tests.** `session_probe::tests` (join_in_flight_is_cleared_on_every_return, a_foreign_veto_call_is_named with
      the host's create, the_veto_verdict_reads_g60_only_for_our_own_calls, an_entry_kind_reaches_its_cap_line,
      the_foreign_line_is_capped, rejoin_callers_are_named_by_rva); `steam::tests` (conn_info_size_matches_the_sdk,
      end_debug_text_stops_at_nul_and_is_scrubbed); `coop::tests` (sends_after_a_goodbye_are_counted_until_the_link_ends,
      the_first_failed_send_is_logged_once_per_link); `logsend::tests::the_summary_flags_come_from_the_staged_log`;
      `solo_rules::live_default_tests::rejoin_watch_sits_after_melina_share_guest_first` (index 145, the table's end,
      146 entries, the exact stamp, and `rejoin_watch = off` read from a current switch file; the melina test keeps
      its index 144 and gave up its end and stamp pins).
    - **Next run (SEAMLESS-TEST-9, first part).** The guest idles 3 minutes after loading in, then F9: the foreign-call
      line at about +119.5 s names the caller and whether `[G+0x60]` matched; a cleanup line if the game ran it. Both
      fresh, the guest joins within 2 minutes, quits and relaunches (then the host does the same): `sends after the
      goodbye`, `before the first send` on both, and any `first failed send ... EResult 35` with Steam's end reason
      (close-before-accept vs AutoRestart as the main cure). Stopgap on the sheet: F9 within 2 minutes of loading in.
    - **Merged (2026-12-07, static, NOT run in game).** Final index: `rejoin_watch` 145; stamp letter `a` (the file
      carries the batch's last stamp `[defaults 2026-12-07d]`, 152 entries). Switch test:
      `rejoin_watch_sits_after_melina_share_guest_first` keeps the adjacency and index 145; the table's end and the
      stamp are pinned by spec 04's `hook_timing_sits_after_death_move_follows`. Combination fix: the logsend flags
      test builds a `Staged` with spec 04's new `names_known` field (0). Shared files: coop.rs, logsend.rs and
      session_actions.rs with spec 04 (no conflict but the upload's note lines: both kept, names first).
    - **Cross review of the merged batch (2026-12-07, static, NOT run in game): two parts of the planned fix built now.**
      The review found both faults of test 8 still in the build (the probes only described them). (1) Planned fix A1,
      live switch `veto_levers_own_calls` (index 152, on): `log_veto_field` runs its levers (the session-established
      handler, `land_socket_holder`, bit 2, the establish experiment) and sets `VETO_FIELD_READ` only when
      `levers_skip` says the call is this mod's own: its join or create in flight (`JOIN_IN_FLIGHT` /
      `CREATE_IN_FLIGHT`) on `OWN_CONTAINER`, the `[G+0x60]` that `call_join` / `call_create` read right before their
      wrapper call (`note_own_container`; unread = never ours). Any other call returns to the game untouched and latches
      nothing (`session-probe: veto call outside our own join or create on {c} — left to the game (no lever, no latch;
      veto_levers_own_calls)`, 20 a session, only while the latch is not set). Why that is safe (static, 2.7.2.0): the
      veto method `0x1423F82E0` tests `[rcx+0x7C0]` bit 2 first and returns false when it is clear (test 8's foreign
      calls read `+0x7c0` 0), and it never reads `+0x708` (the gate4 helper on the create and join paths does). Why the
      container test keeps our own calls (live): G1's join OR-ed bit 2 into `[G+0x60]` and its veto came on that
      container; every host create (host runs 1 and 2 and three older host runs) wrote `[G+0x60]+0x720` and its leg B
      and veto calls came on `[G+0x60]+0x710` and `[G+0x60]`. Effect: test 8's G2/G3 call at +119.5 s no longer takes
      the levers for the process, so the next F9 lands the holder inside its own join (the G1 path) and the guest is not
      told to restart. Not built (next plan): A2-A4 (a fresh standup when the game released the holder after our own
      landing, no permanent block), B, D. (2) Planned fix C4, live switch `send_auto_restart` (index 153, on): every
      side-channel send carries `k_nSteamNetworkingSend_AutoRestartBrokenSession` (32) with reliable (8)
      (`steam::send_flags`); steamnetworkingtypes.h / isteamnetworkingmessages.h: without it a send on a session that
      failed or was closed is refused until CloseSessionWithUser, with it the session is restarted. Test 8's state-5
      session to a player who had quit (opened by the sends after its goodbye) refused every send of the next link
      (EResult 35); now the next link's first send restarts it. Not built (next plan): C1-C3, C5 (the goodbye ends the
      link at once, the old ping stops, CloseSessionWithUser bound and called). Mixed builds: no wire change; a build 22
      peer keeps build 22's behaviour on its side. Off: build 22 for each. Stamp `[defaults 2026-12-07e]`, 154 entries.
      Tests: `session_probe::tests::only_our_own_join_or_create_runs_the_levers`,
      `steam::tests::sends_restart_a_broken_session`, `solo_rules::live_default_tests::send_auto_restart_ends_the_table`
      (the table's end and stamp pins moved there from `hook_timing_sits_after_death_move_follows`). Next run: the guest
      idles 3 minutes, then F9: the foreign-call line still names the caller (`first lever not yet`), the "left to the
      game" line follows it, and the join works with no restart text; after either side quits and relaunches the next
      link links with no "Couldn't reach your friend" (the `first failed send` line, if any, comes once and the
      handshake completes). Disproven by: the restart text after a foreign call, or EResult 35 for a whole handshake.
121. **A boss clear keeps the session: the guest's return home does not run and its departure stays on its own game,
    every game drops a member's departure event, an unread guard (2026-12-07, built, NOT run in game; spec
    docs/plans/2026-12-07b/02-boss-clear-keeps-session.md).**
    - **Live (build 22, SEAMLESS-TEST-9).** After a boss kill the guest (a white phantom) ran the original game's phantom
      boss-clear chain: 0x0e broadcasts at K+0.5, K+7 and K+11, the phantom reward at K+5, the return at K+15 (GameMan
      +0xB28 = 1, its go-home skipped by solo_rules, a leave suppressed by stay_connected). Right after the guest's third
      0x0e the host hid the guest's copy and stopped reading its 0x01 and 0x18 while its packets kept arriving; the
      receive pool (2048 chunks of 152 B) ran dry and the link closed about 34 s later.
    - **R1 (static, read-only).** Each chain step is a Lua event function registered by name (a CSLuaEventMsgExec_Func;
      the dispatcher `0x140597950` calls it with `(state, event context in rdx, params)` and ignores what it returns: its
      vtable's first slot answers 1 whatever happened). `BlockClear2` (`0x140598260`) schedules `BlockClear2_1` at +5 s,
      `GetBlockClearBonus`, and on a phantom's game `BlockClear_LeaveAction1` at +11 s; on the host's game (lobby Host)
      it sends event 0xFD6. `BlockClear2_1` (`0x140598910`, the reward) sets PartyMemberInfo+0x1A1 first and schedules
      `BlockClear2_2` at +2 s. `BlockClear2_2` (`0x140598AA0`) sends 0xFDF (argument: its own id) on a guest and
      schedules `BlockClear2_3` and `BlockClear2_3Leave` at +8 s (K+15). `BlockClearAnim` / `BlockClearAnim_1` send
      0xFD4 / 0xFD5. Every event is family 0x36, sent through `0x140592E90` -> `0x140595510`: queued on this game and,
      with the context's network flag, sent as message 0x0e (16 bytes: family, id, two arguments) to every member. The
      return `BlockClear2_3` (`0x140598B70`, context in rbx = rdx) on a guest: GameDataMan+0x8C = 1 (`0x140595760`), the
      respawn-target step `0x140595F30(ctx, 0)`, the respawn `0x140595BF0`, the go-home through `0x140596450` ->
      `0x1405F8E70`; every path ends with `and [ctx+0x88], ~3`. With nothing to do it returns nothing anyone reads. The
      chain on the guest is started by its own game's boss kill (its event script; inferred from the live order); whether
      the host's K+0 0x0e start anything on the guest is not charted (the new 0x0e lines name every id both ways).
    - **R2 (static).** The departure is `BlockClear_LeaveAction1` (`0x140598E70`, a 19-byte thunk with no function-table
      entry): it loads 0xFD3 and tail-jumps to the event sender, so the sender's return address is the dispatcher's, not
      this chain's. The function 0xFD3 runs on the receiving game, `BlockClear_LeaveAction2` (`0x140598E90`), reads it as
      a network event, looks up the SENDER's character and fades it out (`0x1403EE360`: alpha +0x240 towards 0 at 0.5 a
      second, the speed at +0x244, +0x1C7 bit 7), clears `[ChrIns+0x58]+0xE8` bit 5 (`0x1403EE260`) and starts a slot of
      the list at ChrIns+0x308 (`0x1403F5750`); on the guest's own game it fades its entity 10001. The departure list is
      that one id: `DEPARTURE_IDS = [(0x36, 0xFD3)]`. 0xFDF is watched, not dropped (nothing on the host followed it
      live). The read stop: the host's last 0x01 window shrank right after the third 0x0e (0xFD3); the type-1 reader of
      `0x140CB7820` is still not charted, so the cause of the stop is inferred (the hide's ChrCtrl bit is the lead). The
      0x0e message is read by `0x140C9B5A0` through `0x140CB1F70` (any member), which calls `0x140CB7820` per member and
      moves on when it answers 0: the drop at that read is enough.
    - **R3 (static).** The host's own branch between K+0 and K+15: its `BlockClear2` sends 0xFD6 and its
      `BlockClear2_3Leave` leaves through the Lua thunk `0x140594120` -> `0x1405F2740` -> the leave helper `0x1409F9F10`
      (stay_connected suppresses it); no host-side "phantom leaving" mark was found; no hook added for it.
    - **R4 (not charted).** The item-get dialog, its confirm path and any input hold: not found statically. The guest's
      samples log the popup menu's dialog state (travel.rs's dialog read), the pad buttons held (input.rs's XInput
      import capture, installed once for this on a guest's first window when the overlay has not: `install_xinput_once`;
      it never blanks the pad without the overlay), the confirm keys (E, Enter, Space, left mouse; GetAsyncKeyState
      while in front), and whether the dialog closed after a confirm.
    - **R5 (not cleared).** `0x140CB7820` reads the network library's queue through virtual calls (`0x1420427F0`); that
      one call outside the handler's poll consumes exactly one message, frees its chunk and has no other effect was not
      shown. No discard is built (`DISCARD_CLEARED` false); the guard warns and re-arms only.
    - **Change, guest (live switch `boss_clear_stays`, on).** `boss_clear.rs` (new): Retn hooks on the return
      (`BOSS_RETURN_PROLOGUE`, 14 bytes) and the departure thunk (`BOSS_LEAVE_ACTION_PROLOGUE`, 14 bytes; the hook moves
      the four register loads and returns to the tail jump). `chain_gate` (core) gates both on a session guest in
      another's world: the return clears its context's bits 0-1 (its own last write) and returns. For the departure, the
      sender `0x140595510` (context in rcx = the thunk's rdx) queues the event on its own game (`[ctx+0x30]`) and sends
      it as 0x0e only when `[ctx+0x73]` is set, so the hook clears that byte for the one call and puts it back: no 0xFD3
      goes out, and the guest's own copy (`BlockClear_LeaveAction2`'s local branch, entity 10001) runs as in build 22.
      Landmarks `BOSS_LEAVE_JUMP` (the tail jump to `0x140592E90`), `BOSS_SEND_CALL` (its call of `0x140595510`),
      `BOSS_SEND_CONTEXT` (`mov rdi, rcx`) and `BOSS_SEND_NET_FLAG` (`cmp byte [rdi+0x73], 0; je`). If any differs, the
      departure runs whole and the others drop it at the read. The reward handler is not hooked (its first bytes hold
      a relative call): it runs; its done-mark is sampled and never put back (no reader of PIM+0x1A1 was found). Off:
      both forward and write `would skip`. solo_rules' go-home skip at `0x598bdd` stays as a fallback.
    - **Change, every game.** `net_trace::gate_read`: a 0x0e message from a session member, in a session, whose (family,
      id) is on `DEPARTURE_IDS` is answered as length 0 after the game's read took it (`boss_clear::drop_read`; an older
      guest cannot hide itself); off: `would drop`. The read hook also keeps per member and type the last read's time,
      caller rva and rate (`read_age`, `read_notes`), and writes the 0x0e lines (first 20 per id each way, then a count
      per id each 2 s). stay_connected's suppressed-leave line names the caller's rva, the leave helper's own caller and
      a reason (`leave_reason`: "boss clear (Lua)", "Lua", "go-home", "other").
    - **The unread guard (live switch `unread_guard`, on).** net_watch runs a pass every 500 ms in a session. It
      watches a member's per-frame character sync (`GUARDED_KINDS` = 0x01) once this game has read it steadily in this
      session: 3 windows of 2 s in a row at 20 a second or more, with no 1 s gap (`ReadNote::steady`). Other types come
      in bursts (0x02, 0x0e, 0x18, 0x24, 0x26, 0x31, 0x46), and a sender can stop any of them. A read that closes an
      unsteady window ends the watch. The guard steps only when all of these hold:
      - the type is unread for 3 s while the member's packets keep arriving: above 10 a second, in a net_watch window
        that began after the last read, the last packet under 1 s old (so only with `net_watch` on);
      - the member is not loading and its last "finished loading" word is over 10 s old;
      - protocol 6;
      - this game has had no load or cutscene in the last 10 s.

      Its steps: a warning with the packets-in rate (once per episode, 20 a session), then one re-arm of the copy
      (`show_players::rearm`), at most 3 a member a session. The re-arm keeps show_players' rules (its switch, the
      player's "finished loading" word): it forgets the copy and sets its draw flag when the copy is hidden and not mid
      in-area warp. It reports `Faded` for a drawn copy at alpha 0, and it does NOT undo a `LeaveAction2` fade. Off:
      `would re-arm`. With `recv_pool_watch`, an estimated pool-use line every 2 s while a type is unread (the rate
      before the stop x unread time / 2048 chunks; the free count is not read). The read notes and the 0x0e lines start
      over when this game enters or leaves a session.
    - **Probe (live switch `boss_clear_watch`, on).** For 30 s after each boss defeat (`boss_rules::BOSS_DEFEATS`; a
      change within 5 s of the open window's start is the partner's count of the same kill), at most 3 windows a
      session, one line a second: host, each copy's draw bit, alphas +0x238/+0x240/+0x248, fade speed
      +0x244, fade bit, ChrCtrl+0xE8 bit 5, set entry status and update type, warp fade entry, the 0x01 and 0x18 read
      ages with the reader's rva; guest, PIM+0x1A1/+0x1A2, GameMan+0xB28, GameDataMan+0x8C, the dialog, the confirm.
    - **Switches.** `boss_clear_stays` 145, `unread_guard` 146, `boss_clear_watch` 147 in this copy (148 entries, stamp
      `[defaults 2026-12-07a]`); the spec's 146-148 and stamp `[defaults 2026-12-07b]` apply after the merge.
    - **Tests.** `unseamless_core::boss_clear::tests` (only_a_session_guest_skips_the_return_and_the_departure,
      the_reward_always_runs, a_departure_is_dropped_only_from_a_member_in_a_session, other_0x0e_ids_pass,
      a_lua_event_head_reads_family_then_id, unread_watch_warns_at_3_s_then_rearms_once,
      no_guard_during_a_load_a_cutscene_or_with_no_packets, discard_only_when_cleared_and_the_pool_is_a_quarter_used,
      a_read_resets_the_episode, the_pool_use_is_estimated_from_the_backlog, a_suppressed_leave_names_its_path,
      only_the_steady_per_frame_sync_is_watched);
      `boss_clear::tests` (a_boss_is_recent_for_30_s, a_window_opens_on_a_new_defeat_three_times_a_session,
      the_partners_count_of_the_same_kill_keeps_the_window, a_confirm_is_seen_from_the_pad_or_a_key,
      a_confirm_reached_the_dialog_only_when_it_closed, the_hooked_functions_are_the_chains_return_and_departure);
      `net_trace::tests` (a_dropped_departure_reads_as_nothing, read_ages_are_kept_per_member_and_type,
      a_read_window_is_steady_only_without_a_hole, a_session_change_is_told_apart,
      lua_event_lines_are_capped_per_id_then_counted); `net_watch::tests` (the_guard_warns_then_rearms_a_watched_type_once,
      the_guard_rests_without_packets_in_a_load_or_a_cutscene, a_burst_then_silence_is_never_watched,
      a_trickle_ends_the_watch, an_older_sessions_read_is_not_watched, a_loading_member_is_not_guarded,
      re_arms_are_capped_per_member); `show_players::tests` (a_rearm_shows_only_a_hidden_copy_that_is_not_warping,
      a_rearm_keeps_show_players_rules_and_names_a_fade); `solo_rules::live_default_tests::
      boss_clear_switches_sit_after_melina_share_guest_first`. hook.rs RETN_ARITY rows for both hooks (4 forwarded, 3
      passed). check-source: both prologues and the four send-path landmarks match.
    - **Review (2026-12-07).** Nine findings on the first implementation, all real. Fixed:
      - the confirm press was never seen with the overlay off (the pad capture is now installed for the probe, and the
        keys are read);
      - the guest's departure skip removed its own game's copy (now only the network copy is held back);
      - each kill opened two windows (same-kill rule);
      - read notes and 0x0e lines lived across sessions (now reset), and a 256-id cap dropped counts;
      - the warning had no packets-in rate;
      - the guard watched any burst type and re-armed without a cap or show_players' rules (now steady 0x01 only, 3
        re-arms a member a session);
      - a member's own load could warn (now rests the guard).

      Open: undoing a `LeaveAction2` fade (its ChrCtrl bit, +0x1C7 bit 7 and +0x308 slot are not charted; the host's
      samples print them), and the reward line's lot and flag (no reward hook; see flag_sync's lines of the same
      second).
    - **Next run (SEAMLESS-TEST-9 again, any boss both reach).** Expected on the guest:
      - at about K+11, `helper-going-home step skipped (BlockClear_LeaveAction1, its departure event 0xfd3 to the other
        games; its own game's copy ran ...)`;
      - `BlockClear2_3` at about K+15;
      - the reward line (PIM+0x1A1 0 -> 1);
      - samples with `confirm seen ... (pad buttons ..., keys ...)`, and the pad capture line once.

      Expected on the host:
      - no `0x0e in ... id 4051` line and no `dropped a departure` line (one per departure only with an older guest
        build or a differing send path);
      - the guest's copy samples keep draw bit 1 and alpha 1, with 0x01 read ages under 0.1 s through K+30;
      - one boss window per kill on each game;
      - no guard warning, no empty-pool line.

      Disproven by the host's 0x01 read age growing after a departure with `boss_clear_stays` on (another id: the 0x0e
      lines name it), a guard warning during play with no boss, or the guest's pop-up now staying up after K+11 where
      build 22 freed it.
    - **Merged (2026-12-07, static, NOT run in game).** Final indices: `boss_clear_stays` 146, `unread_guard` 147,
      `boss_clear_watch` 148; stamp letter `b` (the file carries `[defaults 2026-12-07d]`, 152 entries). Switch test
      renamed `boss_clear_switches_sit_after_rejoin_watch` (adjacency to spec 01's `rejoin_watch`, index 146; the
      table's end and stamp pins moved to spec 04's `hook_timing_sits_after_death_move_follows`). net_trace's per-member
      read: spec 04's hook timer starts right after the original call, so the read book and the 0x0e drop count in the
      hook's own part. The death sites' check (item 122) still runs in `install` before `boss_clear::install`.
    - **The kill also closes the session to joiners (item 144, static, 2026-12-08).** `BlockClear2` reaches, through the
      Lua thunk `0x140594130` and one jump in `0x1405F2760`, the session manager's `0x140CB16C0`: it sets the manager's
      +0x18 and KickMember-s every player entry whose +0xEA ("still arriving") is set (its kick-all, return site
      `0x140CB1739`). With +0x18 set the host's roster add kicks every later joiner: build 24's refused rejoins after a
      kill. Build 25 hooks it (`boss_clear_joinable`, item 144).
122. **A death restart's go-home always runs, whatever the HP; the Chapel jump moves both players on (2026-12-07,
    built, NOT run in game; spec docs/plans/2026-12-07b/03-death-restart-never-skipped.md).**
    - **What happened (live, test 8, build 22 host).** After a Scion win the host jumped off the Chapel; the Chapel held
      it at 1 HP (`own hp -48`, 49 -> 1) while the game ran its real death (anim 4100/4101, flags 10010030 and 9910,
      `GameMan+0xB60` = 18002020). The host's death kick called the go-home wrapper once (caller rva `0x5a8cdd`); the
      gate read HP > 0 as alive and skipped it, the game never asked again, and the host stood in the death fall until
      its menu quit loaded the pending respawn (the Stranded Graveyard).
    - **Research (read-only, peek.cjs; listings in the session scratchpad only).** The call at `0x1405A8CD8` (`E8`, to
      `0x140596450`, return `0x1405A8CDD`) lies inside `0x1405A89A0`..`0x1405A8D9A` (the host's death kick), right
      after its call of the return target `0x140595BF0` at `0x1405A8CD0`; the call at `0x1405A93C8` (return
      `0x1405A93CD`) inside `0x1405A9330`..`0x1405A93F0` (the phantom death go-home); the boss-clear handler's call at
      `0x140598BD8` (return `0x140598BDD`) inside `0x140598B70`..`0x140598BEA`. Both functions' first 15 bytes are kept
      as `DEATH_KICK_PROLOGUE` / `PHANTOM_GO_HOME_PROLOGUE` (solo_rules). The guest's own Chapel sequence (G1): flag
      10010030 on in its own event script at G 05:52:30.786 (the host's fall), `+0xB60` 10012020 -> 18002020 at
      30.801, its HP 0 at 33.25: the respawn point is set 2.45 s before its death. The death mark on a living player:
      not answered statically; the new lines carry the bit (probe). The logs also show the death sequence's first step
      called for ANOTHER player's death with this player at full HP and every other copy reading alive (the guest at
      the host's fall, G 05:52:30.80, 5 calls; a host right after its own load, 12-07 00:34:59): "HP > 0 and no other
      player dead" alone would mark a living player's own death; the HP floor (1) is required as well.
    - **Change (live switch `death_restart_runs`, index 145 in this copy, on).** unseamless_core::death_restart (pure):
      `death_restart(rva, sites_ok, own_death_seen)` = a charted death site (`DEATH_SITE_RVAS`, each checked on its own
      at install before any hook goes in: `E8`, its rel32 target the wrapper, the function entries) or this player's own
      death seen (never for
      `BOSS_CLEAR_RET_RVA` 0x598BDD); `go_home_skip(armed, in_session, alive, pseudo_trip, death_restart)`. solo_rules
      `gate_go_home` reads the caller first, passes the restart to `dead_guest_stays` (dead = restart or HP 0), writes
      one decision line (the skip line with its reason "boss clear" / "a living player's go-home" and the death mark; `a
      death restart's go-home runs (HP, caller, signal site|own death, death mark)`; `a go-home runs (caller) — dead |
      not in a session | ...`; 20 each), and sets `DEATH_WARP` around the original call so the warp core's hook sends
      `warp_is_living_trip(alive, death_warp)` (false) to travel. boss_rules `gate_start` notes, before every early
      return, this player's own death (`own_death_start`: HP <= 0, or, for the world owner in a scripted-loss map only,
      HP <= 1 with no other player dead), one line per
      sequence (calls within 2 s; 5 sequences), `own_death_restart()` = such a call in the current load within 30 s.
      respawn_target sends `alive 0` while it holds. The watchdog (log only, either way): `death restart stuck` once per
      death after 10 s with no hold, no load, an active player and HP not back above the floor.
    - **Change (live switch `death_move_follows`, index 146 in this copy, on).** `death_move(host, scripted_loss_map,
      boss_beaten, own_story_set)`: the host's death restart in a scripted-loss map whose `+0xB60` became the post-loss
      grace in this load (`boss_rules::SCRIPTED_LOSS_STORY`: 0xA010000, boss flag 10010800, grace 18002020) is the
      story's move: `follow_host::story_move_due()` before the warp, and after the load `KIND_MOVED` "H|place" (a living
      guest follows by build 21's warp, a held guest is released there). A guest's own death there after the boss
      flag, with its own story move set within 1 s of its own death's start (`STORY_LEAD`), is not held (`guest_held`;
      also not by the late hold; seen just after the hold began, the hold lets go into the restart): its reload goes to its
      own new respawn point (respawn_target, the grace branch) in the host's world, and "G|place" after the load; the
      host shows `{name} has moved on to {place}` (coop_messages, once per guest and load, only for the story's
      destination block and grace). The normal scripted loss (boss not beaten) is held as before.
    - **check-source.cjs.** A "charted call sites" section: `DEATH_SITE_RVAS[0]`, `[1]` (inside
      `DEATH_SITE_FN_RVAS`) and `BOSS_CLEAR_RET_RVA` must follow an `E8` call of `GO_HOME_WRAPPER_RVA` (= solo_rules
      `GO_HOME_OFFSET`), no byte relocated. 2.7.2.0: all three `matches`.
    - **Tests.** `unseamless_core::death_restart::tests` (16: the_test_8_host_runs, the_phantom_death_site_runs,
      a_boss_clear_go_home_of_a_living_guest_is_still_skipped, the_own_death_signal_runs_without_a_charted_site,
      a_dead_player_and_the_solo_case_run_as_today, sites_off_after_a_failed_check_leave_only_the_own_death_signal,
      a_death_warp_is_not_a_living_trip, death_move_table, the_normal_scripted_loss_still_holds_the_guest,
      a_guest_jump_after_a_win_is_not_held, only_this_players_own_death_starts_the_mark, ...);
      `boss_rules::tests` (one_own_death_line_per_sequence, the_mark_clears_at_the_next_load,
      the_death_watchdog_reports_once, every_scripted_loss_has_its_story_row); `follow_host::tests`
      (a_story_move_reports_after_the_load, the_host_is_told_once_per_guest_story_move);
      `solo_rules::live_default_tests::death_restart_switches_sit_after_melina_share_guest_first` (the table's end and
      the stamp `[defaults 2026-12-07a]` in this copy; the merge assigns the final indexes and letter).
    - **Review fixes (2026-12-07, same copy, NOT run in game).** (1) The install check read `0x1405A9330`'s entry
      after boss_rules had hooked it ("death step (guest)"), so it failed on every run and its single flag turned signal
      (a) off for the host's kick too (row 4, a dead held guest, was test 8's hang again): the check now runs first in
      `solo_rules::install`, one flag per site, the warn line names the failed part ("call" / "entry"); static xref:
      `0x1405A89A0` is reached only from the host death step `0x1405A8590`. (2) G1's guest was killed by its own event
      2.45 s after its story move was set at the HOST's fall; that is not the guest's own move: `STORY_SEEN` and
      `story_came_with_own_death` (within 1 s either side) keep it held (build 22; the host's "H|" releases it), and the
      host shows no "moved on" for a guest move in the load of its own story move or the next (`host_moved_first`). (3)
      Every death restart at HP > 0 writes its own line (alone, no lobby, too); a dead player's still reads "dead". (4) The HP floor counts only for the world owner in
      a scripted-loss map. Tests: one_failed_site_leaves_the_other, a_living_player_at_one_hp_elsewhere_is_not_marked,
      the_host_fall_kill_of_a_guest_is_held (core); the_death_sites_are_checked_before_any_hook (solo_rules);
      no_moved_on_message_after_the_hosts_own_story_move (follow_host). Open: whether a guest's own jump sets its own
      `+0xB60` at all (if not, it stays held until the host jumps).
    - **Next run (SEAMLESS-TEST-9).** A fresh prologue world: the Scion's normal loss unchanged; the host jumps off the
      Chapel alone, with a living guest, with a dead held guest: `this player's own death at an HP floor (HP 1 ...)`,
      `a death restart's go-home runs (HP 1, caller rva 0x5a8cdd, ...)`, a load into 0x12000000 in about 5 s, then
      `this player's death restart was the story's move ... the others follow` and the guest's warp or quiet release
      there; at startup two `the death site at ... reads as a call of the go-home wrapper` lines and no death-site warn;
      after a Scion win with the host jumping first, the guest's death by its own event is held (`died with another
      player alive`), not `moves on by itself`. A plain death each way: `a go-home runs ... dead`. A boss kill: the guest's `skipped a go-home (caller rva
      0x598bdd) ... (boss clear ...)`. Disproven by a `death restart stuck` line, or a host warp at HP 1 sent as "A".
    - **Merged (2026-12-07, static, NOT run in game).** Final indices: `death_restart_runs` 149, `death_move_follows`
      150; stamp letter `c` (the file carries `[defaults 2026-12-07d]`, 152 entries). Switch test renamed
      `death_restart_switches_sit_after_boss_clear_watch` (adjacency to spec 02's `boss_clear_watch`, index 149; the
      table's end and stamp pins moved to spec 04's `hook_timing_sits_after_death_move_follows`). check-source on the
      merged tree: both death sites and `BOSS_CLEAR_RET_RVA` match, no failures.
    - **Cross review of the merged batch (2026-12-07, static, NOT run in game).** A bare HP-floor mark made the host's
      place go out as dead: in the Scion's normal loss the host, held at 1 HP, can be marked by the first step's calls
      for the GUEST's death before the guest's copy reads dead (the same order test 8 showed on the guest's game for the
      host's fall); its places then said dead for up to 30 s, follow_host dropped the host's cutscene move ("the
      traveller is down") and `spot_in_block` stayed false, so the held guest kept spectating instead of coming back
      about 5 s after (test 9 row 1). Fixed: respawn_target sends dead only when `death_restart::place_says_dead` (the
      switch on, the mark pending AND this load's death restart go-home already ran: `solo_rules::RESTART_RAN_LOAD`,
      `death_restart_ran_this_load`); before that the place goes out alive as build 22. The host's own jump is unchanged
      in effect (its story move is reported after the load, alive). follow_host's `traveller_down` doc names the rule.
      Left as is: the same stray mark can still write a `death restart stuck` line on the host in the normal loss (log
      only; the line prints the HP and `last go-home none`, which tells it from a real stuck restart) and let a living
      host's go-home through within 30 s of it (none is called in the normal loss as far as the logs show; the next
      run's row 1 checks for a `death restart's go-home runs` line there). Test:
      `death_restart::tests::a_bare_floor_mark_does_not_send_the_place_as_dead`.
123. **Side fixes the build 22 session showed: hook timing for the guest's frame stalls, a cap on horse_watch, the
    forwarded file's clock line, character names masked, no dirty publish (2026-12-07, built, NOT run in game; spec
    docs/plans/2026-12-07b/04-session-side-fixes.md).**
    - **Hook timing (live switch `hook_timing`, index 145 in this copy, on; log only).** Live (test 8, G1): 8 guest
      frames of 400-450 ms in about 2.6 min of session; the B4 line ("ours over 4 ms in 0 frames") times the module
      ticks only. net_watch.rs: `HookSlot` (condition 'character type', 'multiplay state', grace usable, the other
      logged conditions, net_trace's per-member read and send, door_watch's OS asks), `HookCounters` (relaxed atomics:
      calls, total ns, longest call per 2 s window; ns per frame), `HookTimer` (a drop guard: one `Instant::now()` at the
      start and one at the drop, only while `HOOK_TIMING_ON`, which `hook_tick` sets from the switch once a frame), and
      `hook_time_us` for the OS asks (door_watch already measured them: no extra clock read). Timed: solo_rules'
      `gate_multiplay_state`, `gate_chr_type`, `log_grace_usable`, `log_client_count`, `log_my_world`,
      `log_my_world_now`, `log_map_owner`, `log_grace_level`, `gate_coop_count` (each from after the original returned
      to its return), `gate_grace_check` (the guest's grace check: its repair and grace_map part before the original and
      its part after, one call in `grace usable`) and `log_talk_env` (the talk question: both parts, or the whole of a
      refused question, in `other conditions`; `HookTimer::start_with` + `hook_part`), net_trace's read (after the
      original) and its send callback (whole). No hook was added or moved; no prologue changed. Lines: `net_watch: hooks over 2 s — {slot} {calls} calls {total} µs (max {max} µs); ...` when one slot
      passed 2 ms in the window or a frame of 250 ms or more happened (in a session; 900 slot-only lines and, apart, 900
      lines with a long frame, each with one cap line), and the slow-frame line's tail `; the hooks took {us} µs of the
      {ms} ms frame at {UTC time} (most: {slot})` per such frame (8 kept per window; a window whose long frames all came
      in this game's cutscene, which has no slow-frame line, writes them as `net: this game's frames of 250 ms or more
      during a cutscene; ...`; with `net_watch` off the tails go into the hooks line). Off: no clock read in those hooks, no
      timing lines (build 22).
    - **horse_watch.** The "another player's horse" line is compared without the +0x1C4 / +0x1C5 bytes (still printed;
      `horse_found_texts`), at most 10 lines per rider and load (`RiderLines`), then one `horse_watch: another player's
      horse — ({n} more changes since the last load)` at the next load, or when the rider leaves this game.
    - **The forwarded log (under `forward_priority`).** The host's forwarded files carry `[clock] forward: forwarded from
      {peer}: its clock reads {+/-ms} against this PC's (shared clock, {age} s old)` right after the file's header, from
      the host's own shared-clock sample of that guest (`net_watch::peer_clock_by_tag`, core `Best::best_with_age`; the
      last known one when the session is over), and one in the stream every 5 min after the record that was last then
      (`forward::ClockMarks`, `with_clock_lines`; written by coop.rs `with_clock` at each write of the file). A
      `(repeated N times, first t1, last t2) ...` line carries the guest's UTC times of its first and last repeat.
      npc_plain_look's `solo_rules: look of a non-player character` lines stay in the guest's own log (`DROPPED_STARTS`).
    - **Character names (owner decision 9; not switchable).** core scrub.rs: `Hits::names`, `Scrubber::add_character_name`
      (pass N1, last, whole words only: a letter, digit, `_` or non-ASCII byte on either side keeps the name; 2-32
      characters), `char_tag_with(key, name)` = `char-` and 8 hex digits of SHA-256 over the key, a domain text and the
      name (the player tags' key: the same tag on both PCs with one password), a process list (`learn_character_name`,
      32 at most, `mask_learned_names`), `NAME_LINE` / `names_in_log`. DLL: `privacy::tick` (a module tick, once a second)
      learns this game's own name (GameDataMan, its player data null-checked) and every other player's in its player
      set (entry status 2, Active, only; the entry array and each player data pointer checked), only while
      `runes::world_readable_for_logs()` and not `join_speed::in_load()` (no read at the title, in a load, at a quit or
      a map exit: the set's copies are rebuilt then), and only names with no control or undecodable character
      (`plausible_name`); it writes `privacy: character name to mask: {name}` once per name into the run log
      (which keeps the names); `forward_text` masks learned names in every forwarded line, and the host's
      `LogBundle::add` masks the names it learned in what a guest sent (a build 22 guest sends them as they are).
      Launcher: `logsend::stage` reads the names from this session's mod logs first and masks them in every staged copy
      (launcher.log too); `logsend: masked {n} character name(s) ({k} name(s) named by the mod log)` in launcher.log.
      The diag `log privacy` section gains `character_names` and `name_masks`. Not covered: a name this game never had
      in its world (a third player's that never loaded in, an old character's name in an old log).
    - **publish.ps1.** Before anything is built: `git status --porcelain --untracked-files=all` over what the build is
      made of (crates\, scripts\, Cargo.toml, Cargo.lock, rust-toolchain.toml, .cargo\, "Publish build.cmd"; docs\ does
      not count) not empty -> `publish.ps1: the working tree has uncommitted changes: {files}; commit first or pass
      -AllowDirty`; with `-AllowDirty` the release label gets ` (built from uncommitted changes)`.
    - **Tests.** `net_watch::tests` (hook_time_sums_per_window, a_long_frame_names_its_largest_slot,
      no_timing_line_below_the_threshold, a_cutscene_long_frame_still_gets_its_share, a_long_frame_window_has_its_own_cap,
      a_two_part_hook_counts_once_with_both_parts); `horse_watch::tests` (the_flickering_byte_is_not_a_change,
      ten_lines_per_rider_per_load); `forward::tests` (the_clock_line_leads_each_file,
      a_repeat_line_carries_its_first_and_last_time; each_forward_rule_ranks_its_line and
      a_repeated_line_is_sent_once_then_counted updated); `unseamless_core::scrub::tests` (character_names_become_tags,
      a_name_inside_a_longer_word_is_left); `motion::tests::the_clock_offset_uses_the_smallest_round_trip_of_the_last_minute`
      (the age); `privacy::tests::a_learned_name_is_masked_in_forwarded_lines_only` (and the section's keys),
      `privacy::tests::names_are_read_only_in_the_world_and_garbage_is_not_learned`;
      `logsend::tests::the_upload_has_no_character_name`; `solo_rules::live_default_tests::hook_timing_sits_after_melina_share_guest_first`
      (index 145, 146 entries, stamp `[defaults 2026-12-07a]` in this copy; the merge assigns the final index and letter).
    - **Next run (SEAMLESS-TEST-9, no extra steps).** Every frame of 250 ms or more on either game gets a hooks share:
      a small share says the stalls are the PC's; one slot taking most of the frame names what the next plan cuts. The
      uploads and the host's forwarded copies carry `char-<tag>` instead of the names; the forwarded copies start with
      the clock line; horse_watch writes at most 10 lines per rider and load.
    - **Merged (2026-12-07, static, NOT run in game).** Final index: `hook_timing` 151; stamp letter `d`, the batch's
      last: `[defaults 2026-12-07d]`, 152 entries. Switch test renamed `hook_timing_sits_after_death_move_follows`
      (adjacency to spec 03's `death_move_follows`; the only test that pins the table's end: index 151, 152 entries,
      stamp `[defaults 2026-12-07d]`). net_trace's per-member read: the timer starts right after the original call,
      before spec 02's read book and 0x0e drop. logsend: spec 01's flags test gained `names_known: 0`.
    - **Cross review of the merged batch (2026-12-07, static, NOT run in game).** `world_player_names` read other players'
      copies at entry status 2 only, but in this mod's sessions a partner's copy normally sits at 4 (test 8 host run 1:
      "players status/target/mask ... 1:4/4/0x496"; item 9's seventh set; revive_players and boss_rules read 4), so the
      partner's name was never learned and revive_players' lines (`{name}'s copy ...`) left unmasked. Fixed: status 2
      or 4 (`privacy::copy_name_readable`, as `revive_players::copies`); a copy still being built stays out by the
      player-data pointer check, the in-load guard, `plausible_name` and the 2-32 character name rule. Test:
      `privacy::tests::a_partner_copy_at_status_4_has_its_name_read`.
    - **Review of build 23 (2026-12-07, static, NOT run in game).** Privacy: a name that arrives in a message or a file
      (a Melina bundle, kept in `pending-melina.txt` across runs; a partner's hand-in) is learned before it prints, by
      `privacy::learn_name` (also `learn_names`' one path); before, a bundle whose player never loaded in this run left
      its name in the upload. melina_share `bundle_name`, handins `on_count` / `on_handin`. Tests
      `privacy::tests::a_name_from_a_message_or_a_file_is_learned_once`,
      `melina_share_tests::a_bundles_name_is_found_before_it_is_logged`. logsend: the summary's flags come from the
      originals of the staged mod logs, not the masked copies (a lowercase name equal to a flag line's word hid its
      flag); test `logsend::tests::a_name_like_a_flag_word_keeps_the_flags`. No address, no switch.
124. **Leaving and rejoining in place, the game side: the guest's join and the host's create never need a restart
    (2026-12-07, built, NOT run in game; spec docs/plans/2026-12-07b/05-rejoin-in-place-game.md).**
    - **Research 1 (static): the holder release the cleanup does.** `0x141EBD760` is `or eax,-1; lock xadd [rcx],eax;
      ret` (it returns the OLD count). The cleanup `0x1423F6EE0`, at `0x1423F6F59..0x1423F6F7C`: holder = `[C+0x708]`; if
      non-zero, the decrement on `holder+8`; with an old count of 1 or less, a call of the holder's vtable slot +8 with
      `rcx` = the holder alone; then `[C+0x708]` = 0. Slot +8 of the holder vtable `0x1431FE7E0` is `0x1423FB1C0` (the
      delete: `test rcx,rcx`, the owning heap's lookup `0x141EC9340`, vtable slot 0 (the destructor `0x1423FB160`) with
      `edx` = 0, then the heap's free, its slot +0x68). Entry `48 85 C9 74 37 57 48 83 EC 20` (test rcx,rcx; je; push
      rdi; sub rsp,20h): `HOLDER_DELETE_OFFSET` / `HOLDER_DELETE_PROLOGUE`, found and checked by check-source.cjs with no
      script change (it reads every `*_PROLOGUE` paired with its `*_OFFSET`). The mod's `release_holder` does the same:
      a `lock xadd`-equal `fetch_sub` on the dword at +8, and at an old count of 1 the delete with the holder alone; only
      with the holder's vtable, that vtable's slot +8 reading the delete, and the delete's bytes checked at boot
      (`HOLDER_DELETE_OK`).
    - **Research 2 (static): the cleanup with `+0x41` 1 and the slot 0.** With `[C+0x708]` = 0 the cleanup jumps over the
      release and the slot write (`je 0x1423F6F87`), then puts `+0x41` back to 0 and writes the config defaults again.
      So the host's `Broken` repair writes the slot 0 first (a valid holder with one reference is released the game's
      way before; any other value is leaked, never read or called), then calls the cleanup; no spare is landed over it.
    - **Research 3 (static): the `+0x708` writers.** A re-scan of the container code (scratchpad only) found three:
      `0x1423F6109` (the constructor `0x1423F6060`), `0x1423F6930` (the establish handler `0x1423F67D0`) and
      `0x1423F6F7C` (the cleanup `0x1423F6EE0`); every other match of the pattern is in an unrelated function. The
      slot holds a holder or 0 (no writer leaves anything else), so the guest's `Invalid` gate is freed memory and is
      replaced, never read. Finished in the review (static, read-only, scratchpad only): the image holds no direct call
      or jump to the veto method `0x1423F82E0`; its address is stored once, in `ManagerImplSteam`'s vtable
      (`0x1431FDCE0` slot +8); the method's bit-2 test of `[reg+0x7C0]` occurs once in the image (in the method
      itself), so no inlined copy of its body exists; the one `mov rcx,[rcx]; mov rax,[rcx]; jmp [rax+8]` thunk that
      reaches it, `0x1423F58A0`, has one caller (`0x1401CED80`), and the only other match of that byte pattern is inside
      other code with no reference. A call through a container's vtable from elsewhere cannot be told apart from any
      other vtable +8 call by bytes; the rejoin_watch lines name such a caller live.
    - **Research 4 (static): the facade.** The network facade sits at `G+0x48`: its state dword at facade+0x10 =
      `[G+0x58]`, its "network allowed" byte at facade+0x20 = `[G+0x68]`. Its connect `0x140CAD600` returns at once for
      state 1 or 2; with the byte at 0 it stores state 9 and builds nothing, else it runs the establish handler. One
      line per world load: `session-probe: rejoin — load: facade state {[G+0x58]} network allowed {[G+0x68]}`.
    - **Research 5 (static, the installed steam_api64.dll, read only).** `SteamAPI_ISteamUser_BLoggedOn` is exported at
      RVA 0x1870, the same stub as `SteamAPI_ISteamNetworkingMessages_ReceiveMessagesOnChannel` (a folded thunk through
      vtable slot +8); `SteamAPI_ISteamGameServer_BLoggedOn` is at 0x1980. steam.rs `logged_on()` calls it only with the
      ISteamUser pointer `resolve_user_accessor` returns (as `GetSteamID` does); `None` when Steam is not up.
    - **The foreign veto call.** As item 120: the veto method is `ManagerImplSteam@DLNR3D`'s vtable slot +0x8 and the
      image holds no direct call to it. Its only static route is the thunk `0x1423F58A0` from `0x1401CED80` (the
      unique-id seeder, research 3 above); a vtable call from elsewhere is named live by build 23's `rejoin_watch`
      lines (RVA). Nothing here depends on it: A1 (build 23) leaves every foreign call to the game.
    - **The guest (live switch `join_rebuild`, index 154, on).** `LANDED` (`Landed { container, holder, wrapper, socketmgr }`)
      replaces `HOLDER_LANDED` as the gate's input (`HOLDER_LANDED` stays written); `SPARE` (a built, never-landed
      wrapper); `STANDUP_CONFIG` (the socket manager's `[0x58..0xA0]`, copied once); `CLEANED` (at most 8 holders the
      game's cleanup released, recorded by the cleanup's entry hook, which is now placed with `rejoin_watch` or
      `join_rebuild` on at start). `build_socket_layer` is standup step 6 alone (socket manager `0x14263C0F0`, wrapper
      `0x142042660`, vtable `0x14327BF80`, the game heap; in game with a player; a failed try waits 2 s); the standup runs
      steps 1-5 once (`stepped`; `STANDUP_STEPS` 1 done / 2 failed, `STANDUP_FAILED_AT`) and sets `built` only when the
      interface resolved. `land_socket_holder(container, overwrite) -> Landing` takes the spare once, runs the init,
      and writes the holder only when the init returned true and the service `[sm+0x38]` reads non-zero. `call_join`'s
      preflight lands on `[G+0x60]` while its slot reads 0 and reads it back; 0 -> no wrapper call (`JoinCall::NoHolder`,
      a failed attempt). The in-veto landing stays only for own creates; an own create whose slot still reads 0 leaves
      bit 2 clear (`veto — own create with no holder after the levers`). `holder_gate(s, landed, container,
      wrapper_vt_ok)`: NotLanded, Released (forgotten once the old session is gone), Ours, GameOwned (used; our old
      holder released by the game, released the game's way at one reference, or left alone: `orphan_fate`), Invalid
      (replaced after the old session is gone and 10 s). Nothing blocks: only the join's (or a needed reset's) bytes
      refuse, with "Joining is not available with this game version."; a stuck lobby waits per request (a reset once a
      second, the request ends after 20 s); a recovery ends after 30 s; every end has a `JoinEnd` (`last_join_end()`
      for spec 06). `drive_establish_handler` no longer writes `+0x40`/`+0x41` (it runs only when they read 1/0), seeds
      from `STANDUP_CONFIG`, and runs its gate probe once.
    - **The host (live switch `host_repair`, index 155, on).** `container_plan` (Ready, Levers, CleanThenLevers, Broken,
      Wait: a session still holds the holder, `+0x40` 0, Steam not signed in, no lever armed) before every later
      create; repairs call the game's cleanup `0x1423F6EE0(C)` directly (never `0x1423F6560`), at most 3 in 2 min then a
      60 s pause, their entry bytes (`CONTAINER_CLEANUP_PROLOGUE`, `ESTABLISH_HANDLER_PROLOGUE`) checked at boot
      (`REPAIR_OK`); a false create with no reset drains; failed creates back off 600/1800/3600 frames; a long drain
      never stops (a line every 30 s; the game's reset `0x140CB69B0(G,1)` after 120 s, once a minute, only for lobby
      2/5/7 with no request, handle 0 and no players); Host with holder 0 for 120 frames ends the game session
      (`leave_session_now("host alone")`); a skipped first create follows the foreign session as its own once it ends.
      Stops only for `STOP_WRAPPER`, `STOP_RESET_BYTES`, `STOP_REPAIR_BYTES` ("Opening your world is not available with
      this game version."); everything else reads Waiting (Opening), and F9 in Opening nudges the driver.
    - **Switches.** `join_rebuild` 154 and `host_repair` 155, on, stamp `[defaults 2026-12-07f]`, 156 entries; off is
      build 23. solo_rules' test that pinned the table's end (`send_auto_restart_ends_the_table`, named in item 123's
      merge notes and in spec 01) is now `send_auto_restart_follows_veto_levers_own_calls`; the end, length and stamp pins
      moved to `join_rebuild_sits_after_send_auto_restart`.
    - **Launcher.** logsend's summary gains `join rebuilt` (the `holder released` / `game-owned` / `invalid` lines) and
      `create repaired` (the `rehost — repair` line).
    - **Tests.** `session_probe::tests`: a_foreign_veto_then_a_join_attempts, a_failed_landing_latches_nothing_and_skips_
      the_wrapper, the_landing_needs_init_and_a_service, a_spare_is_landed_once_and_never_twice, released_waits_for_the_
      old_session_then_rebuilds, a_game_owned_holder_is_used_and_our_orphan_released_only_at_one_ref, a_holder_the_game_
      cleaned_is_never_read, an_invalid_holder_is_replaced_never_called, a_stuck_lobby_waits_per_request_and_ends_after_
      20_s, only_differing_join_bytes_refuse_with_the_version_sentence, every_request_end_has_a_reason, the_switch_off_
      keeps_build_23s_join, container_plan_table, a_torn_down_container_is_repaired_not_stopped, repairs_pause_after_
      three_in_two_minutes, a_false_create_with_no_reset_drains, failed_creates_back_off_10_30_60_s, a_long_drain_never_
      stops, the_drain_reset_only_for_an_empty_failed_or_leaving_lobby, only_differing_bytes_stop_the_create_driver,
      a_host_session_with_no_holder_is_ended_host_alone, the_switch_off_keeps_build_23s_stops, the_saved_config_seeds_
      the_descriptor_in_the_handlers_layout; `session_flow::tests::f9_in_opening_nudges_the_create_driver` (and the
      version sentences in item_action_table / message_for_table); `solo_rules::live_default_tests::join_rebuild_sits_
      after_send_auto_restart`, `join_rebuild_off_at_start_reads_only_an_explicit_off`; `logsend::tests::the_rebuild_
      and_repair_flags_come_from_their_lines`.
    - **Next run (SEAMLESS-TEST-9 rows 1-6 of spec 05).** No restart text and no `rehost — stopped:` line with a reason
      other than the bytes ones; every guest request ends with a reason; at least one host `container plan` line other
      than ready, followed by an open world.
    - **Review of the build (Part B, 2026-12-07, static and unit tests only, NOT run in game).** Fixed:
      - Decision reads were budgeted (`checked` through door_watch's OS budget: a refusal read as None). The landing
        (`land_socket_holder`), the join's preflight, the veto hook's create landing and holderless guard, the cleanup
        hook's `CLEANED` record (`note_cleaned`), `clear_connection_statics` and the repair's `+0x41` read now read
        plainly (the live container, as `snapshot` reads it every frame; the wrapper and socket manager are the mod's own
        allocations); `release_holder`, the orphan check and the holder gate's wrapper read ask the OS unbudgeted (once
        per pointer for the gate: `WRAPPER_ASKED`). A refusal can no longer drop a good spare, throw away a socket
        manager whose init started its worker thread, or skip the holderless guard.
      - The holderless guard on an own create now clears bit 2 of `+0x7C0` whoever set it (`bit2_for_holderless_create`);
        a bit the game had set is put back when the create call returns (`BIT2_TAKEN`, `restore_taken_bit2`), so the
        create fails cleanly instead of reading through the null slot.
      - A released holder's address handed out again: `rebuild_holder` forgets `LANDED` when the cleanup released our
        holder and the slot holds a value again (`forget_released`), and a landing takes its holder out of `CLEANED`. An
        `Invalid` gate is written over only when the slot cannot be a live holder (not a pointer, a wrong vtable, no
        reference; `holder_action(.., freed)`); a holder whose wrapper reads otherwise waits (the 30 s recovery ends it).
      - An orphan is released only with the cleanup's entry hook in place (`cleanup_watched`) and while it still reads
        as ours: the holder's vtable, our wrapper at +0x10 and our socket manager in the wrapper (`Landed.socketmgr`).
      - `build_socket_layer`: only a failed build starts the gap, now 2 s (under the join's 3 s retry), so a request's
        second attempt can always build after a failed landing.
      - The zombie guard reads `[G+0x60]` and `+0x708` plainly (no OS question per frame on a hosted session).
      - The third-retry clean of a Ready container needs `clean_ok`: the holder's references at 1, a lever armed and
        Steam not signed out; otherwise the create is retried on the intact container.
      - A false create's own lobby 2 (read before the reset) no longer hides the reading that failed: the line names
        the holder, bit 2, the registry, then `; lobby 2`.
      - A request still wanted or joining that a newer one replaces ends `Superseded` (with `join_rebuild` on); a
        `NoSocketLayer` end names the standup step that failed.
      Tests added: a_holderless_own_create_clears_bit_2_whoever_set_it, only_a_failed_socket_build_waits_and_less_than_
      a_retry, no_socket_layer_names_the_step, a_released_holders_address_reused_by_the_game_is_game_owned; cases added
      to failed_creates_back_off_10_30_60_s, a_false_create_with_no_reset_drains, a_holder_the_game_cleaned_is_never_
      read, an_invalid_holder_is_replaced_never_called and every_request_end_has_a_reason. Left for a live run: the
      SEAMLESS-TEST-9 rows 1-6 and the one-run proof.
125. **Leaving and rejoining in place, the link: every side-channel link ends cleanly, and a lost join retries by
    itself (2026-12-07, built, NOT run in game; spec docs/plans/2026-12-07b/06-rejoin-in-place-link.md).**
    - **Research 1 (static, the installed steam_api64.dll, read only; SHA-256
      `ca1fa9a7609ab10b7926400559cf073e5888423cc156af72c6027d72a89eea73`).** Every flat method export below is a
      two-instruction stub that jumps through one vtable slot of its first argument. ISteamNetworkingMessages (v002,
      `SteamAPI_SteamNetworkingMessages_SteamAPI_v002` RVA 0x31B0): ReceiveMessagesOnChannel RVA 0x1870 slot +0x08,
      AcceptSessionWithUser 0x1860 +0x10, **CloseSessionWithUser 0x1850 +0x18**, CloseChannelWithUser 0x1840 +0x20,
      GetSessionConnectionInfo 0x1940 +0x28 (SendMessageToUser 0x2130 is not a stub). ISteamNetworking (v006,
      `SteamAPI_SteamNetworking_v006` RVA 0x3210): IsP2PPacketAvailable 0x1870 +0x08, AcceptP2PSessionWithUser 0x1850
      +0x18, CloseP2PSessionWithUser 0x1840 +0x20, **CloseP2PChannelWithUser 0x1940 +0x28**, GetP2PSessionState 0x18C0
      +0x30 (SendP2PPacket 0x2130 and ReadP2PPacket 0x20C0 are not stubs). The orders match the headers and
      session_probe's `ISTEAM_*` constants.
    - **The folded stubs.** The linker folded identical stubs: `CloseSessionWithUser`'s address (0x1850) is also
      `AcceptP2PSessionWithUser`'s and two dozen other interfaces' slot +0x18 exports; `CloseP2PChannelWithUser`'s
      (0x1940) is also `GetSessionConnectionInfo`'s and every other slot +0x28 export. The interface pointer alone
      decides which method runs, so steam.rs calls the Messages close only with the Messages pointer
      (`Networking.close`, bound by name next to send/receive/accept; missing -> one line, `None`, and the send flag
      8|32 still restarts a broken session), and session_probe calls slot +0x28 only on the game's Networking006
      pointer (`TransportStandupDriver.iface`).
    - **The game's own legacy closes (static, from the spec's reports).** The exe holds only the "SteamNetworking006"
      interface string, never ISteamNetworkingMessages: a Messages close touches only the mod's channel 0x5543. Of the
      game functions that reach its legacy interface holder `0x143C67320`, none calls CloseP2PSessionWithUser; two
      (`0x142643F90`, `0x142645100`) call CloseP2PChannelWithUser on the socket manager's own channel
      (`[socketmgr+0x50]`, 30 on the rig) for a deferred list of peers. The mod closes only its probe ping's channel 0
      (`ISTEAM_CLOSE_CHANNEL_SLOT` 0x28), never the session, so the game's channel 30 is left to the game.
    - **Research 2 (static, the Steamworks headers of the steamworks-sys 0.13.0 crate already in the cargo
      registry).** In words: `CloseSessionWithUser` frees the session's resources at once, and a later message from
      that user raises a new session request; a send on a failed or peer-closed session returns NoConnection unless
      AutoRestartBrokenSession (32) is set, and closing the session is how a broken one is acknowledged;
      `AcceptSessionWithUser` returns false when no session with the user is pending, true for an existing active one;
      `CloseP2PChannelWithUser` closes one channel, and the session closes once every open channel to the user is
      closed. The headers do not say whether a close drops unacknowledged reliable data, so the close waits for both
      reliable counts (`GetSessionConnectionInfo`'s `RealTimeStatus` pending @40, sent-unacked @44) to read 0, at most
      1 s. EResult 3 = NoConnection, 35 = ConnectFailed (steamclientpublic.h).
    - **The link (live switch `link_lifecycle`, index 156, on).** coop.rs `LinkEnd` (ByeReceived, OwnBye, Leave, Quit,
      GaveUp, AbsenceLeft, LostEnd, LobbyLost, NotFound, Refused, Differ, SetupFailed), `last_link_end()`, `end_link`
      (mute, our goodbye acknowledged first, `end_of` read, `close_at_end` -> `close_session`, `LAST_END`,
      `LINK_ENDED`); the transport mutes itself in the pump that reads the partner's goodbye once linked (no send to a
      leaving player); a link start closes a broken session (states 4, 5) before its accept; a refused send (3 or 35)
      on a session in state 0, 4 or 5 is repaired (close, accept, hello) at most every 2 s, 10 times a phase; a guest
      lost 30 s and not joining ends its link; three lobby-owner readings end a host's link (lobby lost: a new lobby)
      or a guest's (the host's lobby passed to it), only while the link is silent (review below); a host's give-up goes back to waiting in its lobby and passes the
      old guest over until it is seen gone (or 30 s). session_probe's ping channel 0 is closed once when the target
      goes or its link ended, and nothing is accepted or pinged to a player whose link ended until its next link.
      Off: build 23's link.
    - **The retry (live switch `rejoin_retry`, index 157, on).** auto_session's retry series (a guest's link end
      GaveUp / LostEnd / LobbyLost / Refused or a game join end that can pass): "Reconnecting to your partner's
      world..." once, tries F9's own `coop::join` after 3, 5, 10, 20 s, then every 30 s, only home, with the join
      driver idle and no side-channel session; ends on a join, a goodbye, an own leave, builds that differ, a world not
      listed with no series running, F9 (a new series) or 5 minutes ("Couldn't reach your partner's world. Press F9
      to try again."). The
      failure sentences of a series are held by session_flow (`held_failures`). steam.rs waits 30 s (not 8 s) before
      "already open" while this process's own lobby was lost within 60 s. Off: build 23's guest.
    - **Switches.** `link_lifecycle` 156 and `rejoin_retry` 157, on, stamp `[defaults 2026-12-07g]`, 158 entries; the
      table's end, length and stamp pins moved from `join_rebuild_sits_after_send_auto_restart` to
      `rejoin_retry_ends_the_table`.
    - **Launcher.** logsend's summary gains `link repaired` (the `coop: repairing the side channel to` line) and
      `retried by itself` (the `auto-session: retry series armed` line).
    - **Mixed builds.** No wire change: the goodbye is still Progress kind `KIND_SESSION` codes 1-3. A build 22
      partner's session is closed at any end only when it is broken, or at its own goodbye that it quits (review
      below); `partner_has_fix` = the same build, or a build token whose release is 23 or later.
    - **Tests.** `steam::tests`: the_skipped_peer_waits_until_seen_gone_or_30_s, a_listed_lobby_waits_30_s_after_our_
      lobby_was_lost, close_is_optional_when_unbound; `coop::tests`: a_received_goodbye_means_no_send_after_the_pump_
      that_read_it, a_goodbye_before_the_link_is_ignored, the_switch_off_keeps_build_23s_link, a_refused_send_marks_
      the_link_for_a_repair, the_start_closes_only_a_broken_session, close_at_end_table, partner_has_fix_reads_same_or_
      release_23, a_repair_never_closes_a_connecting_session, repairs_are_two_seconds_apart, our_goodbye_is_
      acknowledged_before_the_close, end_generation_ends_only_its_own_generation, a_lost_guest_ends_only_when_not_
      joining, three_foreign_owner_readings_lose_the_lobby; `session_probe::tests::the_ping_channel_closes_when_the_
      target_goes`; `auto_session::tests`: retry_kind_table, retry_gaps_3_5_10_20_then_30, the_series_ends_at_5_
      minutes_on_a_join_or_on_stop, a_try_waits_for_home_and_an_idle_driver, an_own_leave_never_retries;
      `session_flow::tests::a_retryable_failure_is_held_and_a_final_one_said`; `solo_rules::live_default_tests`:
      link_lifecycle_sits_after_host_repair, rejoin_retry_ends_the_table; `logsend::tests::the_link_repair_and_retry_
      flags_come_from_their_lines`.
    - **Review (2026-12-07, static and unit tests, NOT run in game).** Seven findings, all real, all fixed:
      (1) the retry series' 5 minutes: a try still running at the cap ended after it and armed a new series right
      after "Press F9 to try again"; now a series that ran out latches (`timed_out`, auto_session `arms` /
      `timed_out_step`) until the connect key or a join, and that try's own failure sentence is dropped (the time-up
      sentence said it). (2) `BUILDS_DIFFER` was process-wide and sticky; it is cleared when a search
      (`run_discovery_inner`) or a link (`run_session`) starts (`forget_build_verdict`). (3) The spec's own conflict
      (NotFound stops the series, yet row 6 host side wants retries until the host's world is listed again): a
      not-found inside a running series goes on with it (`in_series`); with none running it stops and is said;
      `NotFound`'s sentence is held like the other retryable ones, and a series whose last try found nothing ends
      with "No open world found..." (`RETRY_NOT_LISTED`). (4, 7) The lobby-owner readings ended a link that still
      answered (a host's Steam dropped from its own lobby for a few seconds while the relay link and the guest in
      its world went on): now they end a link only while it is silent (lost, or nothing heard for 3 s,
      `owner_ends_link`), a guest's only while its join driver is Idle or Wanted; a host whose link later ends (a
      goodbye, an absence, a give-up) while its lobby still reads lost does not wait in that lobby
      (`kept_lobby_lost`: the lost lobby noted, its generation ended, auto_session opens a new one). (5) The three
      skip lines in steam.rs are capped (20 a session per kind, `door_watch::take_line`). (6) Decision 1 closed the
      Steam session toward a build 22 partner at every end it did not make itself; build 22 never closes and sends
      without AutoRestartBrokenSession, so a session we closed would sit "closed by peer" on its side and refuse its
      next link in the same process. Now every end closes toward a partner without the fix only a broken session
      (states 4, 5); only its goodbye that it quits (`BYE_QUIT`, its process exits) always closes. New tests:
      `coop::tests` a_link_that_answers_is_never_ended_over_the_lobby_owner, a_new_search_forgets_the_build_verdict
      (and close_at_end_table, our_goodbye_is_acknowledged_before_the_close extended); `auto_session::tests`
      a_series_that_ran_out_waits_for_the_key_or_a_join, a_world_not_listed_goes_on_with_a_running_series.
    - **Next run (SEAMLESS-TEST-9 rows 1-6 of spec 06).** No EResult 35 for a whole handshake; every link end line
      carries its reason and its close; zero host sends after a goodbye line; on the cable row, the series line and a
      join with no F9. Not run in game.
126. **A session end never crashes the game: the standup manager gets a real session-request callback (2026-12-07,
    built, NOT run in game; spec docs/plans/2026-12-07c/01-session-end-never-crashes.md).**
    - **The callback and the crash (static: the 2.7.2.0 exe read only with scripts/port/peek.cjs and the PC's
      disassembler; listings only in the session scratchpad).** The connection creator `0x142644510(manager, params)`
      copies the params' 0x30 bytes to `manager+0x40..+0x70`. `+0x40` is the manager's session-request callback
      `fn(remote, out, ctx) -> u32` (nonzero = refused; `+0x48` is its third argument). The creator also registers the
      manager in the game's P2P callback dispatcher. On Steam's P2P session request (callback 1202) the dispatcher's walk
      calls every filled slot; the manager's slot reaches the request handler `0x142644860`, which calls
      `[manager+0x40]` at `0x14264493B`. Build 23's standup passed 1 there ("nonzero guard"), so the call went to
      address 1: the four guest crashes of the 2026-12-08 session (bt[0] `eldenring+0x264493e`, that call's return
      address), each 0.28-0.33 s after a host ping into the guest's closed legacy session. The game's own managers hold
      a real function there.
    - **Research 1.** The creator checks only `[params] != 0` and the count `[params+0x18] != 0`, then copies the 0x30
      bytes; a ring size `+0x1C` of 0 becomes 0x4B0 (capped at 0x7FF); the flags that land at `+0x60/+0x62` gate
      optional buffers (0: none, as in build 23). A function pointer at +0 and 0 at +8 pass. In the manager's code range
      `0x142643000-0x142648400` the only calls through a manager field are the two `+0x40` calls, at `0x14264493B`
      (the request handler) and `0x142644E7A` (the admit path `0x142644DE0`); every other indirect call there is a
      vtable call on another object. The other copied fields are only read as values (`+0x48` as the callback's third
      argument, `+0x50` as a channel by the worker drain, `+0x61/+0x62/+0x68` passed on to the buffer setup
      `0x142647D00`), and each reads 0 in build 23 and now alike: the only change is `+0x40` itself.
    - **Research 2.** Both callers test the answer right after the call and leave on nonzero before they read the out
      buffer: the handler jumps to its epilogue; the admit path returns 0. The admit path zeroes the out buffer before
      the call and, on a zero answer, calls through `[out+0x60]`: a refusing callback must answer nonzero, and
      `standup_refuse_session` answers 1.
    - **Research 3.** In session_probe.rs, `CONN_PARAMS_WORDS` / `CONN_PARAMS_COUNT_WORD` only built the params (now
      `ConnParams`); the one other reader of `manager+0x40` is the host-admit trace, which logs it as an rva. Nothing
      relies on the value 1.
    - **Research 4.** Steps 1-5 run once a process (`built` / `stepped`; the driver is registered once by
      `probe_features`); with `join_rebuild` on, the standup returns after step 5 and step 6 is `build_socket_layer`'s.
      The night's five logs (the host, G1-G4) hold exactly one "connection-creator 0x142644510" line each. The once-flag
      `CREATOR_RAN` makes it a hard rule: a second call is refused with an error line, never made.
    - **Research 5 (the dispatcher).** A pointer at the global `0x144863950`, made lazily; its getter `0x142647F70`
      reads the global RIP-relative. The object: a lock at +0, four slots from +0x30, 0x18 bytes each (first function
      +0, second +8, context +0x10). The register function `0x142647F90` fills the first slot whose two functions are
      both 0; the creator passes the shims `0x142643CB0` (to the request handler) and `0x142643CA0` (to `0x1426447A0`)
      with the manager as context. The walk `0x142648220` calls each filled slot's first function with the event and
      the context, with no early exit. The unregister `0x142648060` is called by the manager's shutdown `0x142643F90`;
      decision 2: the standup manager is never unsubscribed (its callback is valid now).
    - **Research 6 (no new address).** The drop probes read what MEMBER-RESET and LEAVE-REQUEST already read: the
      session's member vector `[session+0x4F0..+0x4F8)` (pointers; the lookup `0x1423FFD30` walks it by the member's
      id), member `+0x68` (state, 0 = dead: the session then leaves with 0x81040006, item 69), `+0x80` (the Steam id),
      `+0x150` (the host's member), `+0x168` (authenticated). HOST-SEND-PHASE `0x142403290` (rcx = the session) looks
      up the member whose id is read at `step_holder(session) + 0x38`; with none found it leaves with
      0x8104030100000000. No research answer breaks the design.
    - **Built.** session_probe.rs: `ConnParams` (`#[repr(C)]`, 0x30 bytes asserted) with `resolve =
      standup_refuse_session` (two atomics, returns 1; it runs inside `SteamAPI_RunCallbacks` with the dispatcher's
      lock held), the read-back of `+0x40` after the creator (`callback_verdict`: ours -> one line; another value ->
      ours written, one error line; a write that does not hold -> the standup fails at "the session-request callback"),
      the once-flag, the refusal line from the frame tick (at most one a second, 20 a process), the dispatcher dump
      (after the standup and at each channel-0 close, 24 a process; each value named `rva`, `ours` or `FOREIGN` from
      the image's executable sections and this DLL's image), the ping ring `PING_RING` (the last 5 s of probe pings and
      SYN sends, written as one block at a link end, a target change, a channel-0 close, a refused request, a
      LEAVE-REQUEST or a roster drop, plus every ping of the next 5 s; 40 ping lines an event, 400 a process), and the
      drop probes under the new live switch `session_drop_watch` (index 158, on). Landmarks: `CONN_CREATOR_PROLOGUE`,
      `SESSION_REQUEST_*`, `HOST_ADMIT_PROLOGUE`, `ADMIT_RESOLVE_CALL_*` (3 bytes: the gate-c hook owns the bytes after
      it), `P2P_REGISTER_*`, `P2P_DISPATCH_*`, `P2P_DISPATCHER_GET_*` and `P2P_DISPATCHER_GLOBAL_OFFSET`, read at boot
      before any hook (logged only) and by check-source.cjs (its new session-request section also checks the getter's
      rel32). crashdump.rs: the 16 registers labelled, `[rsp]` on an execute fault, the stack values in our DLL and
      Steam's two modules, the thread (main or other), and the breadcrumb of our last call into the game. coop.rs: the
      partner-fix answer is kept for a link's life (`kept_fix`). logsend.rs: "retried by itself" needs a try line; new
      flag "session request refused".
    - **Mixed builds.** No new message kind and no wire change. A peer still on build 23 keeps its own `+0x40 = 1` and
      stays exposed until it updates (the build-mismatch message tells both players).
    - **Tests.** `session_probe::tests`: conn_params_layout, standup_refuse_session_refuses_and_counts,
      the_creator_runs_once, the_callback_read_back_decides, ping_close_unchanged, dispatcher_slot_naming,
      ping_ring_flushes_around_a_link_end, the_refusal_line_is_due_once_a_second, the_drop_probes_decide;
      `crashdump::tests`: register_labels, breadcrumb_age; `coop::tests::the_fix_verdict_survives_a_lobby_leave`;
      `logsend::tests`: retried_needs_a_try_line, refused_flag; `solo_rules::live_default_tests::session_drop_watch_
      ends_the_table`.
    - **Proof from normal play (NOT run in game).** A session end with the other game up: the guest's log shows
      "refused P2P session request #1" within about 0.2-2 s of "closed channel 0" and no crash block; the upload
      summary carries "session request refused"; the dispatcher line shows four slots with no `FOREIGN`. Disproven by a
      crash block with bt[0] `eldenring+0x264493e`, or a refusal line followed by a crash.
    - **Cross review (2026-12-07, built, NOT run in game).** (1) The drop probes' per-frame member read used the
      budgeted `door_watch::readable`, whose over-budget "no" read as "no members": a flap cleared the members seen and
      the guest's host member state, so the next frame logged false roster adds and `+0x68 none -> N` changes that
      spent the 40 / 60 caps before a real drop, and the read took the shared OS-ask budget every second (the region
      cache keeps an answer 1 s). Now `read_members_with` returns None when any answer was not known (or the vector
      reads torn) and `drop_probes` then changes nothing that frame (members seen, host state, rest and load counts
      kept: the next known frame compares with the last known one, and a rest or load end is logged then); its answers
      come from `MemberReads`, a per-load table of (address, length, answer) asked through `readable_now` (an
      over-budget None is not kept), so steady frames ask the OS nothing (the `door_watch::Known` convention).
      (2) The one-shot reads a refusal would lose use `readable_always`: the HOST-SEND-PHASE context (8 lines a
      process), the guest's LEAVE-REQUEST probe (now its own cap, 20, checked before any read) and the dispatcher dump
      (24, its cap taken before it reads). (3) The refusal line adds the requester's last game packet
      (`net_watch::last_in_age`, read whatever our drain does), says `not read (our drain is off)` instead of `never`
      when `suppress_drain` keeps our drain off (the shipped config's `instrument_host_accept`), and its game session
      reads `lobby {l} protocol {p} state {+0x3CC}` (the session's state as the HOST-SEND-PHASE line names it). Tests:
      `session_probe::tests::a_missed_member_read_is_not_no_members`, `the_member_reads_are_kept_per_load`,
      `the_refusal_line_says_when_our_drain_is_off`.
    - **Merged into build 24 (2026-12-07).** `session_drop_watch` is 158, stamp `[defaults 2026-12-07h]`;
      `session_drop_watch_ends_the_table` keeps its name and pins 158 next to `rejoin_retry`; the table's end, 184
      entries and the stamp `[defaults 2026-12-07u]` are pinned by `parry_claim_watch_sits_after_smooth_enemy`.
127. **A boss intro keeps the game's own world answers on a guest, and the guest can follow the host through a boss fog
    (2026-12-07, built, NOT run in game; spec docs/plans/2026-12-07c/02-guest-fog-and-boss-intro.md; live switches
    `intro_keeps_world` and `guest_fog_follow`, indices 158 and 159 and stamp `[defaults 2026-12-07h]` in the spec's own
    copy, renumbered by the merge to the plan's 159 and 160, stamp `i`).**
    - **What the playthrough showed (live, build 23, 2026-12-08).** Report 9: Godrick's intro script 10002810 holds
      2005[6] (an ObjAct state) and neither 2009[6] nor 2004[28], so the `guest_interactions` rule classed it a hand
      interaction; both of its world-type skips (index 38 over 2009[8], index 40 over 2002[11] + 1000[3]) were answered
      "own world" on the guest, which ran the owner's branch (2009[8], then 2002[11] PlayCutsceneToPlayerAndWarp) and was
      warped into the arena when the host's 0x68 resumed its wait. Report 10a: the cooperator fog 9005801 asks "is 10000
      a co-op phantom" (4[3] at 4 and 9), `no_coop_phantoms` answered no in a session (and the guest's own chr type read 0
      after each death reload), and the guest's forced 9005800 ended outside on the host's X12: no way in after the host.
    - **Research 1 (offline, the logged dumps).** The new classifier (`unseamless_core::fog_rules`) ran over every
      `door_watch: event N instructions` dump of builds 20-23 (the host's own and forwarded logs and the guests'
      uploads, 20 files): 480 scripts (a map's start-up scripts per block), 36 hand interactions by build 23's rule, 32 by
      the new one. Four change class: 10002800 (Godrick's defeat script: 2003[12], 2003[16]), 10002810 (Godrick's intro:
      2009[8], 2002[11], 2003[11]), 930 (the lift medallions: 2002[11]) and 916 (2002[11]). No door, lever or lift loses
      its guest answer: 930 is on the `guest_item_events` list (GUEST_ITEM_EVENTS), which answers before the class and
      is untouched, and the test-level rule does not apply to listed events. 916 is an action-button trip (a yes/no
      dialog, two flags, a respawn point in m20_01, then a cutscene with a warp to region 20012020); it is not a door,
      lever or lift, so the stop rule does not apply, but it is reported: on a guest the bank-2002 handler only stores a
      wait for the host's 0x68 (cutscene_watch.rs module notes), so in build 23 a guest working it alone would have set
      its flags and its respawn point and then waited for a scene that never came (inferred, static; never seen live).
      With the new rule the guest's 916 keeps the game's answers: the host makes that trip. Test level: 22 hand
      interactions hold an immediate world test; none of their covered ranges holds a bank-2002 instruction, so decision
      2 changes nothing in any logged script (it is a net for a lever with a scene). 24 dumps are cut at 80 instructions
      (one interaction among them, 90005500, the Stranded Graveyard door); the live classifier reads the whole script.
      Tool and output: the session scratchpad (play10/b24-02, classify.cjs / classify.out).
    - **Research 2 (EMEDF names).** Bank 2009 in `re-output/scratchpad-2026-12-05/survey/emedf_names.txt` is exactly
      [0] RegisterLadder, [3] RegisterBonfire, [4] ActivateMultiplayerdependantBuffs, [6]
      IssueBossRoomEntryNotification, [8] SendInvadingPhantomsHome, [11] SendAllPhantomsHome, [12]
      SendAllPhantomsHomeAndUpdateServerPvpStats; 2003[11] DisplayBossHealthBar, [12] HandleBossDefeatAndDisplayBanner,
      [16] TriggerMultiplayerEvent; 2002[11] PlayCutsceneToPlayerAndWarp, [12] ...AndWarpWithWeatherAndTime. One logged
      dump holds 2009[3] (map block 0x12000000's start-up event 0; no hand interaction by either rule); none holds
      2009[0].
    - **Research 3 (code).** `door_watch::current_index` names the running instruction inside the 1003 handler and
      `draw_watch::script_args` reads its arguments (the substituted copy `[event+0xD8]` or the script data), both
      outside the OS-check budget. The first argument byte is a skip's line count and a goto's label (9005800 index 15
      `03 01`: L3, the 1014[3] at 29; 930 index 16 `02 01`: skip 2); an end's first byte is its end kind.
    - **Research 4 (live).** 9005801's 4[3] reach `gate_chr_type` with entity 10000, type 1, op 0, target 1.0 (guest
      condition lines "character type (entity 10000 type 1 op 0 target 1 (vanilla 1)) from event 9005801 ... -> 0" at G1
      01:43:45 and G2 02:03:39; the dump's argument bytes give the same).
    - **Research 5 (static, read-only, 2.7.2.0).** A running event (`CSEmkEventIns`) keeps its script state at `+0xA0`
      (built by `0x140585ED0`, passed as `event+0xA0` by the event's constructor and its step, `0x140586280`): `[+0xA0]`
      the script holder (its `+8` the script data), `[+0xA8]` the event header, `+0xB0` the parameter bytes' length and
      `[+0xB8]` the game's own copy of them, `+0xC0` the running index, `[+0xD0]` the instruction, `[+0xD8]` its
      argument copy. The substitution `0x1405861F0` walks the header's `+0x18` entries at `+0x20` in the data's
      parameter table (`[data+0x58]`, `0x140CE3A50`: 0x20 bytes an entry, +0 instruction index, +8 target byte, +0x10
      source byte, +0x18 byte count) and copies the source bytes into the argument copy. 9005800's X12 is the flag its
      2003[69] at index 48 sets (argument byte 4: the type / flag / state layout of 2003[66], the dumps' `00000000
      00000000 01000000`); 9005801's is the flag of its 3[0] at index 3 (`01 01 ..`: group 1, ON, byte 4), after the
      "defeat flag off" test at 2 and the end on the defeat flag at 1. So 9005801 offers nothing before the host's X12,
      and 9005800 is forced only while X12 is off: no double prompt. solo_feel reads the parameter entry for that
      instruction and byte (the source byte is not assumed) and logs each fog's parameter words (once per event id
      and X12 flag a session, review fix 2 below).
    - **Research 6 (live).** Margit's intro 10002860 on the guest (G1 01:57:50.306): 2002[3] stored a wait; the host's
      0x68 read 15 ms later matched it by event and key ("the waiting event resumes"); the host's scene end reached the
      guest at 01:57:54.18. The same path resumes a guest's 2002[3] at any intro.
    - **Built.** `unseamless_core::fog_rules` (pure): `owner_only` (2009[4], [6], [8], [11], [12], 2003[11], [12], [16],
      2002[11], [12], 2004[28]; 2009[0] and [3] are not), `is_interaction` / `is_interaction_build23`, `WorldTest`,
      `covers_cutscene`, `keeps_true`, `COOP_FOG_SHAPE` (the 18 instructions of 9005801), `phantom_yes`, `fog_forced`,
      `ParamEntry` / `param_word`. solo_feel.rs: the class cache keeps both rules' answers per id (the switch picks; one
      line per id whose class changed); `keeps_true_answer(id, event)` (decision 2, cached per (id, index), only for
      class-based interactions with a scene); `boss_fog_own_world` forced only while the fog's X12 reads off
      (`fog_forced`, X12 cached per fog event and load); `guest_fog_follow` (decision 3). solo_rules.rs: `log_my_world_now`
      forces "own world" only when `own_world_event` and not `keeps_true_answer`; `gate_chr_type` writes verdict 1 for
      9005801 on a guest before `no_coop_phantoms` is asked. No new hook, no game write beyond the condition verdict
      the hooks already write, no wire change (guest-local; a build 23 partner sees no difference).
    - **Design note corrected.** X12 does not start a boss: every boss start tests the local player's own body in its
      start region (spec 03); X12 only opens the fogs (9005801, the start's first-encounter wait at Godrick).
    - **Failure paths.** A class the new rule misses: build 23's behaviour for it, the class line names it. 9005801 with
      another shape: one warning a load, no prompt for the guest there (build 23). X12 unreadable: build 23's forced
      9005800 (the guest-first walk still works, the follow does not); the parameter line says "not readable". Either
      switch off: build 23 for its feature.
    - **Review fixes (2026-12-07, static, NOT run in game).** (1) The X12 cache and the follow line's once-per-fog key
      were the event's address alone; map blocks stream in and out with no loading screen, so a freed event's address
      could hold another fog's 9005800 or a 9005801 in the same load and inherit the old fog's X12 (a cleared fog's "on"
      would cost the next fog its guest-first walk). Keyed now by `FogKey` (address, event id, map block `+0x7C`, slot
      `+0x34`): a reused address is another fog and its parameters are read again (test
      `solo_feel::tests::a_reused_event_address_is_another_fog`). (2) The fog lines (parameters, X12 on, follow, the
      shape warning) have their own budget, `FOG_LOG_MAX` 400, so every loaded fog asking on every load cannot use up
      solo_feel's shared 2000 lines; the parameter line is written once per event id and X12 flag a session (unread: per
      block and slot), and the follow line only when that fog's X12 reads on (9005801 asks every frame whatever X12 says,
      so the line now marks a real offer). (3) The class line says which rule is in force: with `intro_keeps_world` off it
      reads "build 23's rule in use ... its class is unchanged"; the kept-true line says "this test only, not own world"
      (the id's first own-world line may come just before it). (4) An end test (1003[14]) whose range runs a command (bank
      2000 and up) before its first cutscene keeps build 23's "own world" (`fog_rules::end_runs_commands_first`, test
      `an_end_test_with_effects_before_its_scene_keeps_the_own_world_answer`): its true answer would end the guest's whole
      interaction, flags and items included, where build 23 ran them and only the scene waited. One line per such test
      ("end test before a cutscene answered own world (the guest runs X first)"). No logged script has that shape (research
      1); skips and gotos are unchanged (the script goes on after their range).
    - **Open: 916, an owner decision.** 916 (a common event in every guest log: the action button, a yes/no dialog
      2007[10], two flags, a respawn point 2003[23] in m20_01, then 2002[11] to region 20012020) changes class under
      decision 1. Build 24: its 1003[14] at index 1 keeps the true answer on the guest, so the guest gets no prompt there
      and only the host can make the trip. Build 23's class would show the prompt but leave the guest with the flags and a
      respawn point in m20_01 and a wait for a scene that never comes (static), so it is not kept either. Neither lets the
      guest make the trip by hand; giving the guest its own trip (a guest-side warp, as 930's lift path) needs its own spec
      and the owner's ruling. Put to the plan as a stop-rule case.
    - **Proof from normal play.** Host first: the guest's `boss fog ...: X12 ... is on`, `guest fog follow: 9005801 ...
      yes`, a condition line for 9005801 -> 1, the guest's walk 60060 and its own "fight on". An intro: the guest's
      bank-2002 line names 2002[3], no warp. Disproven by a 2002[11] line on the guest at an intro, or a guest at a fog
      with X12 on and no 9005801 verdict line. NOT run in game.
    - **Merged into build 24 (2026-12-07).** `intro_keeps_world` 159 and `guest_fog_follow` 160, stamp `[defaults
      2026-12-07i]`; `guest_fog_follow_ends_the_table` pins adjacency to `session_drop_watch` and 160; the table's end,
      184 entries and the stamp `[defaults 2026-12-07u]` are pinned by `parry_claim_watch_sits_after_smooth_enemy`.
    - **Cross review of build 24 (2026-12-07, static and unit tests only).** The fog lines stopped silently at
      `FOG_LOG_MAX` 400 a session (no cap line, so a missing follow verdict or shape warning would read as a missing
      event). `solo_feel::fog_take()`: 200 a load (`door_watch::take_load_line`, one cap line) under a session safety
      cap of 4000 (`take_line`, one cap line); the shape warning goes through it too. Test `solo_feel::tests::
      fog_lines_are_budgeted_per_load_with_a_cap_line`.
    - **Build 25 pointer (item 146).** A guest walker's warp test is answered "another world" on the host; a fog whose
      block the host has not loaded is refused on the guest (decision 7's last resort).
128. **Either player's body starts the host's boss: a guest that walks in first starts the real fight (2026-12-07,
    built, NOT run in game; spec docs/plans/2026-12-07c/03-boss-starts-for-either-player.md, owner decision 8 "Pull the
    host in").**
    - **Why (live, 2026-12-08 session).** Every boss start waits for EMEVD 3[2] "entity 10000 inside the start region"
      and 10000 is each game's own player: on the host (which runs every boss) only the host's body started the real
      fight. Report 11 (the cave, m31_03): X12 31032805 reached the host at H 01:48:41.79, nothing started until the
      host's own walk (31030801 at H 01:48:47.54). Report 10's "guest first" at Godrick and Margit: the host happened to
      stand inside the start region at the fog. The design note on solo_feel's `boss_fog_own_world` ("X12 ... starts the
      boss") was wrong and is corrected (comment only).
    - **Research 1 (static, read-only).** `CS::EcTestRegionSide`, vtable `0x142A62818` (RTTI), slots: 0 the destructor,
      1 the test `0x140582390`, 2-4 small helpers (the spec's "slot 2" counted from 1). The test is `0x140582390(cond,
      _, CSEmkEventIns*)`; it calls its evaluator `0x140582310` and writes the verdict by the mode. Layout (from the
      constructor `0x140582230` and the test): `+0x18` bit 0 the verdict, `+0x28` u8 mode (0 the plain test: verdict =
      the evaluator's answer; 1-3 edge modes using `+0x2A` the last state), `+0x29` u8 inside (1) or outside (0),
      `+0x2C` u32 entity, `+0x30` u32 region, `+0x34` f32 the count compared with (1.0 for 3[2]'s "1"), `+0x38` u8 ratio
      (the count becomes a ratio of the group). Evaluator: count = `0x1405E2930(&entity, &region)` (inside) or
      `0x1405E29A0` (outside), `count >= target`, inverted for outside. Prologue (`REGION_SIDE_TEST_PROLOGUE`, 14 bytes:
      three plain instructions and the call of the evaluator): the hook library moves exactly these 14 bytes, including
      a relative call that it relocates (as `STORY_DISTANCE_TEST_PROLOGUE` and the wander-ghost test's did live); the
      guard holds the call's displacement, so the relocated call can only land on `0x140582310`. No `*_OFFSET` of build
      23 names `0x140582390`, `0x140582310`, `0x1405F21E0` or anything in `0x1405822xx`-`0x1405825xx` (door_watch's
      `0x140577F90` and `0x140A67800` are other functions): one owner.
    - **Research 2 (static).** `EcTestRegionSide_AllPlayer` (vtable `0x142A62898`, test `0x140582550`) asks
      `0x1405F22A0(&region)`: the region by id from the manager `[0x143D6F830]` (`0x1405EA820`), then every player of
      WorldChrMan `+0x10EE0` = the SDK's `player_chr_set` (through its vtable: slot 0 the count, slot 1 the entry; the
      same set every module walks for remote copies, so it counts them), each character's position by `0x1403F0F90` and
      the region's containment (its vtable `+0x10`); false as soon as one player is outside. It answers "all players"
      for one region only, never one character. The plain test's single-entity path is the helper: `0x1405E2930` -> (not
      a group id, `0x1405C67F0`) `0x1405F21B0(&entity, &region)` = the entity's ChrIns (`0x1405EF480`) then a tail jump
      to **`0x1405F21E0(ChrIns*, &region id) -> bool`** (a function start): null character -> false; the region manager
      missing -> the game's fatal singleton error (so the hook reads `[0x143D6F830]` first); an unknown region -> false;
      else the position `[[[[chr+0x58]+0x10]+0x190]+0x68]+0x70` (ChrCtrl's chain, plain reads; `0x1403F0F90` ->
      `0x1403C7000` -> `0x14045E9D0`) and the region's own containment. It reads nothing of the main player: it applies
      to a copy's ChrIns. Its guard `IN_REGION_PROLOGUE` (17 bytes; called, not hooked). The stop rule does not apply.
    - **Research 3 (logs).** Every logged door_watch dump of the 2026-12 logs (274 files, 478 events) was scanned for
      2003[11] boss bar, 2004[1] AI on and 3[2]: exactly 10002810 (Godrick), 10002860 (Margit, its 3[2] at index 40),
      10012810, 31032810 (the cave) and 32012810, each with a 3[2] on entity 10000 (argument bytes `10270000`). Not
      matched: 9005800 (two 3[2] on 10000, no bar, no 2004[1]) and the common enemy wake-ups 90005250 / 90005260 /
      90005261 (2004[1] and a 3[2] on 10000, no bar). The recogniser is `is_boss_start` = all three present in the
      event's full instruction list (read at run time, not the dump's first 80).
    - **Research 4 (code).** boss_rules' fight on comes from the boss bar slots (`bar_state`): a bar counts when its
      boss exists and its map's area (`block >> 24`) is this player's area; the 15 s `FIGHT_RECENT` keeps it through a
      phase cutscene. A guest-started start runs 2003[11] on the host's own game, so the host's fight-on edge fires
      whenever the host is in the boss's area: always after a first encounter's intro (the warp puts the host in the
      arena); on a repeat with the host in another area the bar reads "its boss is in another area" and the host is not
      counted in the fight (correct: it is not there). The start event only runs at all while its map block is loaded on
      the host.
    - **Research 5.** Every EcTest test gets the asking event in r8 (item 21; the same condition-group caller, three
      arguments: condition, scratch, event). The hook reads it through `door_watch::event_of` (vtable-checked; anything
      else -> no decision).
    - **Research 6.** The host-ready inputs, all plain reads safe from the event thread: loaded = WorldChrMan's main
      player active (`chr_flags1c8`, world_load's test) and its player-set entry at status 4; cutscene =
      `cutscene_watch::playing()` false and `cutscene_watch::idle_for()` >= 1 s (`idle_for` counts a queued scene as
      busy too, a little stricter than the spec's `playing()`; a busy lock reads 0 = wait); alive =
      `solo_rules::player_alive()`; held = `boss_rules::held()` or `boss_rules::own_death_restart()` (one input). A
      waiting start re-asks its condition group every frame (EMEVD's wait; live: the cave's start ran 1.4 s after the
      host's press, the moment its body entered), so a false verdict only delays.
    - **Change.** core `boss_start` (pure): `is_boss_start`, `RegionTest` (+`player_inside_shape`: mode 0, inside,
      entity 10000, target 1.0, no ratio), `CopySeen`, `ask` (-> `NotOurs` / `NoCopyInside` / `CopyUnreadable(i)` /
      `CopyInside(i)`; dead copies never count, no living copy = not ours), `any_player_starts`, `HostWait`,
      `host_ready`, `cutscene_quiet`, `StartLog` (per load: the recognised / outside / unreadable / off lines once per
      event, the waits once per reason per event, the start once per event with the time waited and the reasons, the
      host-follows line once) and `LineBudget` (20 a load, 100 a session, each cap said once). cdylib `boss_start.rs`: a
      `Retn` hook on `0x140582390` (guards: the 14-byte prologue, the vtable's slot 1, the helper's 17 bytes; any
      mismatch: one warn, no hook). After the original: only mode 0, inside, entity 10000; a true verdict only feeds the
      host-follows line; a false one with target 1.0 and no ratio, on a session host, for a recognised boss start
      (cached per event id and load; an unreadable list = not one) -> the copies (player set status 2 or 4, not this
      player, not dead, HP > 0, Steam id for the tag), each asked with `0x1405F21E0` after its four ChrCtrl links were
      checked (`door_watch::Known<24>`, once per pointer and load) and the region manager read; one inside and the host
      ready -> bit 0 of `+0x18` set; not ready -> the game's false stays and the wait is logged. Registered: `mod
      boss_start` in lib.rs, `boss_start::install` after `solo_feel::install` in `solo_rules::install`; no tick (the
      per-load memory rolls on `world_load::seq`). hook.rs `RETN_ARITY` row `boss_start: the region test` (4, 3).
      check-source.cjs: the two prologues are found by the usual scan; new `VTABLE_SLOTS` check (EcTestRegionSide slot 1
      = the hooked test).
    - **Lines.** `boss_start: hooked the region test (0x140582390); containment by helper 0x1405f21e0` / warn `the
      region test not hooked ({why})`; `boss_start: event {e} is a boss start (region {r})`; `boss_start: boss start by
      another player: event {e} region {r}, peer copy {tag} inside, this player inside no (vanilla 0) - started` (or `-
      not started (boss_start_any_player off)`), `..., {n} living peer copies outside, ...` (first 10 events a load),
      `..., peer copy {tag} unreadable ({link}) - vanilla kept`; `boss_start: boss start by another player waits: ...,
      peer copy {tag} inside - the host is {loading|in a cutscene|dead|held}` and `... - started after waiting {s} s
      ({reasons})`; `boss_start: host follows into a started boss fog (X12 on, fight on {yes|no})` (the host's own body
      in a 9005800 region after a guest-started start in that load; X12 inferred: the guest's walk through the fog sets
      it before its body reaches the start region). Decision lines 20 a load and 100 a session, wait lines apart, the
      same.
    - **Live switch `boss_start_any_player`** (on; index 158 and stamp `[defaults 2026-12-07h]` in this spec's copy, 161
      and `j` in the batch's numbering: the merge assigns them). Off: build 23 (nothing written); the decision lines
      still name a copy inside. Test `boss_start_any_player_ends_the_table` (adjacency to `rejoin_retry`, the end, the
      stamp); `rejoin_retry_ends_the_table` became `rejoin_retry_sits_after_link_lifecycle`.
    - **Mixed builds.** No message, kind or layout changes: a build 23 guest needs nothing (its own start event is
      unchanged; the bar reaches it by the host's xxxx0801 flag, as in the cave).
    - **Tests.** core `boss_start::tests`: recognises_the_cave_and_godrick_starts (31032810, 10002810 and 10002860 as
      dumped), not_9005800_nor_a_plain_region_event (9005800 and 90005250 as dumped),
      only_the_plain_one_player_inside_shape_is_ours, any_player_starts_table, unreadable_copy_keeps_vanilla,
      host_ready_table, a_waiting_start_runs_once_the_host_is_ready,
      a_second_reason_gets_its_own_line_and_the_copy_walking_out_starts_nothing,
      the_switch_off_writes_nothing_and_names_the_copy_once, outside_lines_are_once_per_event_and_ten_a_load,
      the_line_budget_caps_a_load_and_a_session; cdylib `boss_start::tests::the_moved_call_lands_on_the_evaluator`.
    - **Proof from normal play.** The next guest-first fog (any boss): the host's `boss start by another player ...
      started`, its "fight on" within a second of the guest's walk, the guest's bar. A busy host: the `waits` line
      first, `started after waiting` within a second of its ready state. Disproven by X12 on the host with the copy in
      the region and no decision line, a "fight on" only at the host's press, or a `waits` line with no start after the
      host's ready state while the copy is still inside. Built, NOT run in game.
    - **Review 2026-12-07 (code review of the built spec; static and unit tests only, NOT run in game).** Ten findings
      checked; all ten real, nine fixed, one (the hook's own timing slot) answered by what already exists:
      - *A guest's join still running* (important): the in-place join's world reset (`instant_join::on_rest`, a rest
        that re-creates every character) runs on the host up to `BLOCKS_MAX` 10 s after the joining copy appears, so a
        copy that lands in a start region could start a boss (or a first encounter's intro warp) that the reset then
        cuts. New `HostWait::Joining` ("finishing a guest's join"), the second host-ready input: `net_watch::
        guest_join_open()` (the host's `joins_open` from the roster's growth to the world reset it runs, at most
        `NET_JOIN_WAIT` 15 s; unknown = not ready).
      - *Unreadable host-ready inputs failed open*: the cutscene input is now `cutscene_watch::playing_known()` (the
        frame tick's last read, None when the manager was not readable) with `cutscene_quiet(Option, Option)`; the hold
        is `boss_rules::held_known()` (None when a lock is busy and the other does not already say held). Every None
        waits under its own reason.
      - *Which copies count* (`unseamless_core::boss_start::copy_alive`): entry status 4 AND update type 4 (drawn and
        updated; the dead guest's frozen faded copy sits at 2 / 2 at its death spot with the death flag cleared and HP
        back above 0 after the guest's respawn), `chr_flags1c8` active (the modules are read only then), a session member
        (session entry present: a copy left behind by a leave or a lost link has none; as revive_players skips it), not
        dead, HP above 0. Before, status 2 counted and the modules were read at status 2 too.
      - *Hot path*: the event id's recogniser answer is looked up before anything else; an id known not to be a boss
        start (the enemy wake-ups that ask every frame) returns before the session read and the player-set walk. The
        answer is kept for the session (`Recognised`: event ids name the same script in every load; the start-up
        scripts 0 / 50 and an unreadable list only for the load), so each id's instruction list is read once a session,
        and only with a living guest copy. Line texts are formatted only when written.
      - *OS memory questions*: the copies' four ChrCtrl links are checked through `door_watch::readable_now` (the OS
        check budget) with `LinkMemo<24>` (kept per pointer and load; a deferred check is not kept, is asked again next
        frame and writes no line), not `Known` (exempt from the budget). Their OS time already lands in net_watch's
        `OsAsk` hook-timing slot and door_watch's "top askers" line by caller line, so no new slot.
      - *The host-follows line*: the fog script's region test before its prompt (index 5, waited on at 7) reads true
        while the host only stands at the fog; after the prompt (index 32, waited on at 39) after the walk. The line now
        reads `door_watch::current_index` (read-only): past the prompt wait (index 21) -> `host follows into a started
        boss fog (past its prompt, script at {i}; X12 on, fight on {yes|no})`; at or before it -> `host at a started
        boss fog, not through yet (its prompt not answered, script at {i}; ...)`, which no longer uses up the follow
        line; unreadable -> `host in a started boss fog's region (the script's place unreadable; ...)`. Each once a
        load. That `[event+0xD0]` is the waiting instruction while the game asks the conditions is a static reading; the
        index in the line shows it live.
      - *Budgets*: "is a boss start" and "copies outside" have their own notice budget (20 a load, 100 a session), so
        the started / not started / unreadable / follow lines keep the decision budget.
      - *A wait the copy walked out of* is closed: one wait-budget line `boss start by another player stopped waiting:
        event {e} region {r}, every living peer copy outside again after {s} s - nothing started`; a later entry reports
        only its own wait and reasons (each reason's waits line is still once per event per load).
      - *Switch off at start*: `solo_rules::boss_start_any_player_off_at_start()` (as door_watch's): off in the switch
        file when the hooks are installed -> not hooked at all, one line `boss_start: the region test not hooked (live
        switch boss_start_any_player is off in the switch file at start) ...` (build 23's code path); turned off later:
        hooked, nothing written, the decision lines still name the copy inside.
      - Tests: core only_a_living_member_in_the_world_counts, the_recogniser_keeps_ids_for_the_session,
        a_deferred_link_check_is_asked_again, a_wait_the_copy_walked_out_of_is_closed,
        standing_at_the_fog_is_not_going_through, host_ready_table (joining, unknown cutscene state); solo_rules
        boss_start_any_player_off_at_start_reads_only_an_explicit_off.
      - Still open (live): whether `current_index` reads 7 / 39 at the fog script's region tests (the follow line
        shows it); whether a living guest's copy ever reads update type 2 while in the host's loaded area (it would
        then not start a boss: build 23 for that copy; the outside line's living count would show 0); with
        `net_watch`'s sleep check failing (not on 2.7.2.0) the join input stays unknown and guest starts wait (build 23).
    - **Merged into build 24 (2026-12-07).** `boss_start_any_player` 161, stamp `[defaults 2026-12-07j]`; its test pins
      adjacency to `guest_fog_follow` and 161; the table's end, 184 entries and the stamp `[defaults 2026-12-07u]` are
      pinned by `parry_claim_watch_sits_after_smooth_enemy`. The install list runs `boss_start::install` before
      `boss_watch::install`.
    - **Build 25 pointer (item 146).** The written verdict records the walker for the intro; with `intro_by_walker` on
      the host is no longer pulled in.
129. **Who a boss fights: target lines, the game's own target clear and replan for a boss left on a dead host, fight
    lines with their own caps (2026-12-07, built, NOT run in game; spec docs/plans/2026-12-07c/04-boss-targets-probe.md).**
    - **R1, the target (static, settled).** ChrIns vtable +0x1D0 is the AI holder getter: EnemyIns `0x1404D0580` reads
      the manipulator at [chr+0x580], asks its type (its vtable +0x10) and returns it only for type 5 (Com, this
      game's AI), else null (PlayerIns `0x140656560` reads +0x588; the ChrIns base returns null). From the holder:
      +0xC0 the AI, +0xC950 its targeting system (class `CSTargetingSystem`, vtable `0x142A1FAE8`).
      `0x14033E830(targeting system)` only reads: it walks the search slots' lists at +0x10 and returns, by the
      target info's kind (+0x14), one of its accessors: kind 1 at +0x40 `CSChrInsHandleTargetAccessor` (vtable
      `0x142A1E998`, the target's FieldInsHandle at +8), kind 2 at +0xA0 `CSObjInsAccessorBase` (`0x142A1EDC8`),
      kind 3 at +0xB0 `CSSoundTarget` (`0x142A1EFC8`), kind 4 at +0xF0 `CSMemoryTarget` (`0x142A1F1C8`), or null.
      So a target is told apart by the accessor's class and, for a character, by handle: this game's player's
      handle = "this player", a handle in the player set = "peer copy #slot", an empty handle (low 32 bits all ones)
      or no accessor = "none". The spec's `0x1402CA600` chain (an entity id through vtable +0xE0) is not used: the
      handle names a peer copy directly.
    - **R1b, the search (static, NOT settled).** The search slots' fill code runs through the protected region's
      obfuscated stubs; no HP, death-flag or latch test was found on the candidate path. The character accessor's
      set-handle path tests chr_flags1c8 bit 4 (`0x1403F2AE0`), not death. Nothing *shows* the search keeping a dead
      character, so the stop rule did not apply; fix A carries a runtime guard instead: a boss that picks the dead
      host again within 1 s of a clear three times is left alone for that death (one warn line), and every act's
      result is read back 1 s later.
    - **R3, the two calls (static, settled).** The clear `0x1402CA4F0(chr)` runs the same chain (each step
      null-checked) and calls the targeting system's vtable +0x18 = `0x14033A6C0`: every search-slot entry marked
      invalid (byte +0xA), invalid nodes freed (`0x1403444A0`, the AI's own list), the target info at +0x1D0 reset,
      +0x30C/+0x314 zeroed. The replan `0x1402CA830(chr)` calls `0x1402D67B0(AI+0xDEE8)` (its replan byte +0x10 = 1
      and its owner's command block's mark [x+0x18]+0x1A = 1), then, if `0x1403F2C10(chr)` (the manipulator type is 5,
      Com), sets [chr+0x18]+0x1A = 1. The only reader of that mark is the ComManipulator's update (`0x1403CE000`),
      which asks the AI to replan; `0x1402D6800` clears it. Local AI state only: no packet, no write to the main
      player, no position, no character placed, no event executor or event context read, no lock taken. The spec's
      guess that the host's own boss reads "a kind other than 5" was wrong: 5 is Com, the local AI, so a host's boss
      is 5 and a character another game runs returns null from the getter (nothing acts on it: the getter is checked
      again right before a call). Both functions, both bodies, the getter and the current-target read are byte-checked
      whole at install (none holds a relocated slot), and the targeting system's +0x18 slot must name the clear's body.
    - **Threading (R3's "callable from our frame task on the game thread": settled by the mod's frame-task contract,
      not by a disassembly of the task scheduler).** Neither helper reads an event executor or event context (each
      takes only the character), so the game's EMEVD caller adds nothing they need. Our tick is a recurring CSTask in
      FrameBegin, the frame's first task group; the AI runs in its own later groups (ChrIns_AILogic, AI_SimulationStep)
      and the game runs this same pair from its event scripts, also outside the AI's update. Every feature of this mod
      rests on tasks running in frame order (docs/ARCHITECTURE.md, AGENTS.md "Safety is frame-ordering"; the SDK lets a
      task take the world's singletons mutably), and FrameBegin calls that change the world through the game's own
      functions have run live for many builds (horse_watch's Torrent summon since run 37, instant_join's world reset,
      rebuild_players' rebuilds). So the clear carries the same exposure as those, not a new one; the review of
      2026-12-07 kept fix A on that ground. Not checked: the task runner manager's six concurrency slots (which groups
      may overlap); a live crash with the clear's node free on a worker stack would be the sign.
    - **R2, the battle state (static, NOT settled: fix D stopped).** "GameData.PlayerNoStaminaConsume_onNonBattle" is a
      debug option name (UTF-16) whose only reference is in the protected, obfuscated region; no reader of a player
      battle state and no setter were found. `CSAiFunc::IsBattleState` (`0x140300790` -> `0x1402C31E0`) is the enemy
      AI's own state; FieldBattleState / BgmBossBattleState are sound states (`EcTestFieldBattleBgmSoundPlaying` exists).
      Stop rule: no game setter -> `guest_in_battle` is reserved (`"reserved: not built in build 24 (see PORT item
      129)"`, one install line); the sprint stamina line says "battle state unknown".
    - **R4, the copy (static field names; values from the lines).** The SDK's ChrIns chr_type (i32, +0x68) and
      team_type (u8, +0x6C). The host's copy lines (fight on, every 5 s, and the first time a copy is seen in a session,
      made by a join or a rebuild) and the guest's own line (every load and fight on) give the before/after values.
    - **R5, Godrick's 10009201/02/04 (logs, NOT settled).** The flag log names the setter's caller inside the bank-2003
      handler (`0x14056CF80`), i.e. 2003[66] from an event script, on for about 0.5 s each time, during and after the
      fight. No logged `door_watch` dump holds the ids as literals (parameters, or an event that was never dumped); no
      event scripts exist in the research folders. Meaning unknown; the host now logs them on change in a fight.
    - **Built.** `boss_watch.rs` (hooks nothing; its tick in session_actions' module_ticks): the target lines, the host
      death marks (0, 1, 6, 10 s) and cutscene-end lines, the copy lines, the fight flag lines (switch
      `boss_target_watch`); fixes A and B (switch `boss_retarget`, host only, the pure rule
      `unseamless_core::boss_target::retarget`); `motion.rs` fight lines (an animation or HP line in a boss fight has
      its own caps, 300 HP lines and 800 lines a fight, one cap line per kind per fight, and no longer uses the
      session's cap). A boss is resolved by handle every frame through the game's lookup with its set entry's back
      pointer and status (2 or 4) checked; an unreadable boss gets one line naming why (its status) and nothing acts.
    - **Review fixes (2026-12-07, same copy).** (1) boss_rules drops its fight mark on the frame this player's HP
      reaches 0 (`next_fight`: dead -> None) and ticks before boss_watch, so the first build never ran its host pass
      for a dead or held host: no death marks, no fix A, no fix B after the host's death. Now `boss_watch::
      fight_bosses` keeps the fight through this player's death in it (a latch stepped every frame: the fight on in a
      load, then dead or held in the same load; ended by a load, being alive with the fight off, or 15 min) with the
      bosses from `boss_rules::boss_view().fight` (no boss_rules edit). partner_motion's fight lines (`hp_kind`, the boss
      animation lines) use the same view, so a dead host's HP lines keep the fight's caps. (2) The clear and the lone
      replan keep their own limits (`since_last_clear` 2 s, `since_last_replan` 3 s): a replan no longer holds a clear
      back. A killed boss (HP 0) is never acted on (`Facts::boss_alive`). (3) A copy is noted on the frame it appears
      in the player set (every host frame in a session, fight or not; forgotten when it leaves, so a rebuild after a
      load is noted again), labelled by rebuild_players' last rebuild then, and its first-seen line names that
      rebuild's age. (4) Every character field (a copy's modules at entry status 2 too) is read through
      `patch::field`; unwired modules read `hp ?`. (5) `boss_target_watch`'s switch text no longer names battle-state
      lines. Kept as the spec decides: "another player lives in the fight" is `others_alive() > 0 ||
      living_in_fight()` (decision 3; a living copy outside the arena makes a clear that the re-pick guard ends).
      Tests: `boss_target::tests::a_clear_and_a_replan_keep_their_own_limits`, `boss_watch::tests::
      the_fight_outlives_this_players_death_in_it`, `a_copy_is_labelled_when_it_appears`,
      `a_character_without_modules_reads_nothing`.
    - **Next run.** A boss fight with both players: target lines while both live; after a host death `host death +0
      s` .. `+10 s` lines, a `cleared and replanned` line and `1 s later: target peer copy #..`; no event-line cap
      before the fight's end. Not run in game.
    - **Merged into build 24 (2026-12-07).** `boss_target_watch` 162, `boss_retarget` 163 (behaviour, built: fixes A
      and B, on by default; this note first called it reserved, corrected by the cross review), `guest_in_battle` 164
      (reserved), stamp `[defaults 2026-12-07k]`; `guest_in_battle_ends_the_table` pins adjacency to
      `boss_start_any_player` and 164; the table's end, 184 entries and the stamp `[defaults 2026-12-07u]` are pinned by
      `parry_claim_watch_sits_after_smooth_enemy`. `boss_watch::target_now(handle)` (read-only, the stored target and
      its target handle, no age: `Boss` keeps no read time) was added at the merge for item 140.
    - **Cross review of build 24 (2026-12-07, static and unit tests only).** The combat lines now use this item's fight latch:
      claim_watch (the owner line's boss test, so `target_now` is asked; the record's boss order; the budget scope),
      combat_watch (its fight and boss handles) and enemy_sync (its budget refill) read `boss_watch::fight_bosses()`
      instead of boss_rules' `fight_on` / `fight_boss_handles`, which go off at the host's 0 HP. A dead or held host's
      claim lines on the boss now name the stored target. Test `claim_watch::tests::the_combat_lines_keep_the_fight_
      through_this_players_death`.
130. **After a lost boss fight: no stale boss bar on the guest, the host held while the guest fights, the host's grace
    prompt probed (2026-12-07, built, NOT run in game; spec docs/plans/2026-12-07c/05-boss-wipe-and-grace.md).**
    - **Research 1 (live logs, read only).** The guest's flag store survives its protocol-7 stay-in-session reload:
      Margit's fight-start flag 10002860 stayed on from before the reload (G 02:00:52) until the followed reset cleared
      it at G 02:00:58.37, with no load of the store in between. So a temp flag cleared in the go-home hook just before
      the reload call stays cleared into the load. Nothing in our code sets it back by itself: flag_sync's "after the
      world reset ... set back" only answers the asks of a followed reset, and the wipe reset sends none. Built: the
      clear before the reload (primary) and, at the guest's first load end after the wipe, a check of the cleared ids
      ("held through the load" or "not stuck ... cleared again"; the ids the other game set since are left alone).
    - **Research 2 (static).** EMEVD 2003[11] DisplayBossHealthBar is case 11 of the bank 2003 handler
      `0x14056CF80` (jump table at rva 0x56F230, case at `0x14056D93F`). With "disabled" it calls `0x1405ED570(slot)`
      (`0x14056D9B1`, its only caller), the bar-off: CSFeMan `[0x143D72910]` (null -> the game's error routine), its
      slot through `0x14076EFF0` (slots 0-2 bounds-checked, +0x5BF0 + slot * 0x20): +0 = -1, +0x10 = 0, +0x18 = 0,
      +0x1C = 0, +8 = -1; then, if no bar is left (`0x1405F0FE0`), it reads the player by entity and with HP above 0
      calls the manager `[0x143D74F28]` (null -> the error routine) `+0x10` with `0x140A31AF0(_, 0, 0)` and tail-jumps
      `0x140257C90` (the boss music's end, by its place). No send, no session change, no load, no position, no save;
      a plain function of one i32. Its first 8 bytes are the check-source landmark `BAR_OFF_PROLOGUE`; the guard calls
      it on the game thread (boss_rules' frame) outside a load, with both globals read first.
    - **Research 3.** `TEMP_ASK_MAX` (56) was both the ask limit and the clear limit of `follow_reset`; it is now only
      the ask limit when `wipe_reset_first` is on. The host's post-load notice is `HOST_DEATH_LOAD` ->
      `publish_host_death` (WORLD_RESETS_TO_PUBLISH after the host is alive after its load and its scene has been
      quiet 1 s), unchanged.
    - **Research 4 (static).** The action-button manager's global disables `0x140A656D0(ABM)` (ABM =
      `[0x143D75498]`, passed by `0x140A64680`, its one call at `0x140A647CC`): ABM +0x85, then the dist view
      `[0x143D6E650]`'s getter `0x140552BA0` (+0xF9), then EventMan `[0x143D6F788]` +0xC8's getter `0x1406017C0`
      (+0xC5). The probe reads the three bytes directly (landmarks `BUTTON_DISABLES_PROLOGUE` 25 bytes,
      `DIST_VIEW_GETTER_PROLOGUE` and `EVENT_MAN_GETTER_PROLOGUE` 8 bytes each), the button gate `0x1403F2D30` as
      leave_watch already did (item 118), GameDataMan's boss_fight_active as instant_leave reads it, and the death mark
      as boss_rules writes it.
    - **Research 5 (static, partial; review pass 2026-12-07).** The NOPed call at `0x1405A0353` is `0x140592E90(session
      manager, 4000, 0, 0)`, which only forwards to `0x140595510(manager, 0x36, 4000, 0, 0)`. That one hands the event
      to the packet send `0x1405B7F90` and, when the manager's byte +0x73 is set, also to `0x140CA0360`, which writes a
      16-byte record of kind 0x0E (event id and its arguments) through `0x140CB2450` into the object at `[0x143D81560]`
      (the same object the go-home path calls `0x140CB00E0` on right after the NOP, and the buffer whose 0x0E events
      4006 / 4200 the guest reads at its load end). So the NOP removes two things on the host: the packet to the guests
      and, when +0x73 is set, that local 0x0E record. No local HostDead handler on the host was found on this path.
      Not traced: whether anything on the host reads its own 0x0E record back and clears state the action button
      depends on (the lead for the missing grace prompt), and what +0x73 means.
    - **Research 6 (live logs).** Godrick at 02:19 (G4): the guest reloaded at G 02:19:22.44, its load ended at 25.97
      with bar slot 0 empty, its events started at 27.15; the host's world reset was followed at 27.30, 1.3 s after
      the guest's load end, and restarted the events with the fight flags cleared. So the order of the two loads
      explains the missing bar there; at Margit the host's notice came 5.4 s after the guest's load end, after its
      events had shown the bar again.
    - **Research 7 (live logs and static).** The repair's "missing" test is `grace_list_level` (the database item's
      +0x10) == 0. At H 02:00:58.45 the same grace read +0x11 = 1, +0x12 = 3 (usable, in the list) with +0x10 = 0, and
      rests there worked: +0x10 is not "in the list", so the test misreads and the 95 of 95 "did not take" follow from
      it. No behaviour change (decision 10): its lines now name the list walked read-only (count and the first 8
      entities) and, read back, the level and the list count. The map menu's warp list was not compared in this pass.
    - **Research 8 (static, the prompt's chain).** Talk dispatcher `0x140EA3B90`, env 56 at `0x140EA5816`: argument
      count check `0x140EA86A0`; the button player `0x140509040` (the camera override's character via `[0x143D6D228]`
      -> `0x1405142B0`, else WorldChrMan +0x1E508); the talk's character `0x140E9BEB0`; the button gate `0x1403F2D30`
      on it; handles `0x140A66AD0`; `0x140A67620(region system, player, talker, button param, chr, 0, 0.0)`, which
      checks the param row's +0x40 and +0x33 bits 1-2 and answers 1 only when the category's nearest candidate
      (+0x28) is this talker. The prompt's draw is the action-button manager's frame (`0x140A65F70`: registration,
      then the global disables above). L6's live objact_watch lines read camera override none and menu gate 0.
    - **Research 9-11 were NOT done; the clear is NOT built (stop rule 12, because the research is missing, not because
      it found nothing).** R9 (every store the go-home path, return rva 0x5a8cdd, and the death load make to R8's
      inputs, compared with the solo death restart) and R10 (what the map-travel load through the warp core
      `0x1405F8E70` and instant_leave's teardown reset among R8's inputs) were not traced input by input, so R11 had
      nothing to check, and R8's own question (which of its inputs a death restart can leave set) is still open. The
      only reasoning recorded is circumstantial: build 22's host got its prompt back at its own session end (F10, no
      load) while instant_leave's switch home is guest-only, which suggests session-dependent state rather than one
      store; that rules nothing out. The next round must still do R5's read-back question, R9 and R10. Until then
      `grace_gate_clear` (switch 161 here) is reserved ("reserved: not built in build 24 (see PORT item 130)", on,
      changes nothing; one install line says why), the probe lines below are the source of the answer in normal play,
      and map travel stays the owner's workaround (owner decision 10).
    - **Built (boss_rules.rs, flag_sync.rs, solo_rules.rs, respawn_target.rs, leave_watch.rs, draw_watch.rs, core
      wipe.rs and death_restart.rs).** A wipe is owed (`boss_rules::WIPE_OWED`, blocks from the fight's bar handles,
      else this player's block) by this player's own death finding no one alive in a fight (`gate_start`), its held
      death let go because every other player is down or gone in a fight (`early_frame`), or, on a guest that is dead,
      held or restarting, the host's kind 51 `KIND_DEATH_RESET` (`who` = the blocks in hex, no name; a living guest
      writes "ignored (this player is alive)"). The host sends kind 51 from its go-home only for a death restart in a
      session after a wipe it saw, once a load. The guest's stay-in-session reload clears every seen temp flag of those
      blocks that reads on, no cap, before its reload call. A followed world reset clears the fight's whole block (the
      56 is the ask limit only). At each guest load end in a session a 15 s guard logs every bar slot that fills; with
      a wipe owed it ends the fight and calls the bar-off (at most 3 a load), without one it logs the host's place now
      and 5 s later and writes nothing. The hold reads the guest's fresh place message (2 s, this fight's area) when
      this game's copy reads dead, stale or missing: held, the missing time not started, the death camera kept (one
      line) until a copy reads alive. The stuck watchdog waits 20 s while every other player reads down. Each own death
      the hold skips writes its reason (first 10 a session per reason). The grace probe arms in a session at each own
      load end (death restart, travel, other) and at the session's end, 90 s, 300 lines a session of its own: per grace
      within 10 m on change, the talk answers (env 19, 26, 37, 38, 56; env +0x21 / +0x22), the button player (camera
      override or this player), the button gate, the three disables, boss_fight_active, the bars, the death mark,
      "nearest-candidate check not read", "named gate not named"; an interact press (the game's own Event Action
      through the player's bindings, as travel's follow prompt reads it; default E / pad Y) within 3 m with no env 56 =
      1 within 0.5 s is one line.
    - **Review fixes (2026-12-07, after the implementer's pass; NOT run in game).**
      - A wipe noted by this game itself ("all down here") needs the other player SEEN down: every other copy present
        at entry status 4 reading dead, or a fresh place saying dead (`wipe::wipe_here`'s `down_seen`). A missing or
        rebuilding copy with no fresh place is unknown and gets one "no wipe noted" line a load (sweep F6: a rebuilt
        copy of a living player failed the alive test).
      - A guest acts on a wipe (its reset before the reload, the load-end check, the guard, a followed reset's whole
        block) only once the host's kind 51 notice confirmed it (`WipeOwed.confirmed`, `wipe::guest_acts`); its own
        readings are noted and logged only. A notice that comes up to 10 s after the guest's own death-restart load
        ended still counts (the host died first and went home after the guest's reload); the load-end check then runs
        on the frame it is confirmed, and bar fills the guard saw before the confirmation are judged again by their own
        fill time.
      - The guard takes a bar down only when it is the wiped fight's (one of its bosses or a boss of its blocks), fills
        within 5 s of the load's events starting (8 s after the load end when their start was not seen; the Margit
        refill came 17 ms after the events started) and the host's place since the load end does not say it fights. A
        guest that walks back through the fog keeps its bar. When the bar-off is not available nothing is written
        (the fight state is left alone; one line).
      - A followed world reset clears whole blocks only for a confirmed wipe still owed, never the last fight's bosses'
        blocks (`FIGHT_BOSSES` is never cleared): a rest or field death later keeps build 23's newest-56 rule.
      - The camera never follows a copy that reads dead: the death camera stays with one line naming the copy it would
        have followed. Not charted: whether the game clears WorldChrManDbg +0xB8 before it frees a remote PlayerIns
        (the camera update and the button player `0x140509040` read it every frame); build 23 only pointed it at a
        living copy.
      - This spec's line caps (skip reasons, wipe, notice, guard, place and flag_sync's wipe lines) start again at each
        session's start; the "not armed" reason reads "the death sequence's first step is not hooked".
    - **Switches (this copy's numbering, appended after `rejoin_retry` 157; stamp `[defaults 2026-12-07h]`).**
      `wipe_reset_first` 158, `grace_gate_watch` 159, `hold_by_place` 160, `grace_gate_clear` 161 (reserved), all on.
      Off: build 23 for each (the guest's reset only after the host's notice, 56-capped, no guard, no kind 51; no gate
      probe; the copy alone; the skip lines are written anyway).
    - **Mixed builds.** A build 23 peer logs kind 51 as one "unknown progress kind" warn per message and ignores it;
      its `who` carries no name. Everything else is local.
    - **Tests.** `unseamless_core::death_restart::tests::the_watchdog_waits_20_s_when_everyone_is_down`;
      `unseamless_core::wipe::tests` (wipe_owed_only_when_every_other_player_is_down,
      a_guest_death_with_the_host_alive_owes_nothing, a_living_guest_ignores_the_hosts_notice,
      the_host_sends_the_notice_only_after_a_wipe, guard_acts_only_on_a_filled_slot_with_a_wipe_owed,
      the_place_message_keeps_the_hold, camera_falls_back_to_the_copy_by_place_then_the_death_cam,
      flags_belong_to_their_map_block, the_wipe_ids_have_no_cap, a_followed_reset_takes_the_whole_fight_block,
      fight_blocks_come_from_the_bar_handles, and from the review a_missing_copy_is_not_a_wipe,
      the_guard_leaves_a_real_retry_alone); `boss_rules::tests::one_reason_line_per_reason` (and
      the_death_watchdog_reports_once extended); `flag_sync::tests::wipe_reset_has_no_cap`,
      `follow_reset_clears_the_whole_fight_block`; `leave_watch::tests::arms_at_each_load_end_in_a_session`,
      `own_budget_outside_the_talk_cap`, `the_gate_line_names_the_button_player`;
      `respawn_target::tests::a_place_counts_only_fresh_and_in_the_fights_area`;
      `solo_rules::live_default_tests::wipe_and_grace_switches_end_the_table`.
    - **Proof from normal play.** A wipe: the guest's `wipe owed` and `wipe reset before the reload` lines, then
      `held through the load` (or `not stuck`), and no `bar slot ... filled` line or the guard's `stale bar ... taken
      down`. A host death while the guest fights: a hold line (by the copy or `held by the other player's place`), never
      a silent skip. A death restart at a grace in a session: the `grace_gate` lines name the button gate, the
      disables and the talk answers; the interact-press line shows the owner tried. Not run in game.
    - **Merged into build 24 (2026-12-07).** `wipe_reset_first` 165, `grace_gate_watch` 166, `hold_by_place` 167,
      `grace_gate_clear` 168 (reserved), stamp `[defaults 2026-12-07l]`; `wipe_and_grace_switches_end_the_table` pins
      adjacency to `guest_in_battle` and 168; the table's end, 184 entries and the stamp `[defaults 2026-12-07u]` are
      pinned by `parry_claim_watch_sits_after_smooth_enemy`. Progress kind 51 stays distinct from the combat batch's
      48-50.
    - **Cross review of build 24 (2026-12-07, static and unit tests only).** The gate lines' budget is per arm (spec 11's per-load
      rule): `GATE_ARM_LINES` 80 an arm, one cap line (`grace_gate: 80 lines in this arm; ...`), the `arm is over` line
      outside it; session safety cap `GATE_SESSION_LINES` 2000 (was 300 a session in all, spent at 2 lines a load even far
      from a grace, so a long session's late wipes had no lines); the run's 3000 stays. Test `leave_watch::tests::
      own_budget_outside_the_talk_cap`.
    - **Correction (2026-12-08, item 155, docs/plans/2026-12-08/13).** Research 7's reading holds and is now settled
      statically: the level function the repair's test calls returns the database item's +0x10, and its neighbour
      (the "grace usable" answer) returns +0x11; a grace is in this game's list when the database lookup finds its item.
      +0x10 is therefore the wrong byte for "missing" (build 24: 26 and 34/32 "did not take" with the graces in the list,
      usable 1, +0x12 at 2 or 4). The repair ships off (`grace_list_repair` default off); its "missing" line stays.
131. **One reward pop-up at a time: research, a reserved hold and log-only probes of the item dialog (2026-12-07,
    built, NOT run in game; spec docs/plans/2026-12-07c/06-one-reward-popup-at-a-time.md).**
    - **Live (build 23).** After a boss kill a phantom guest got two reward pop-ups (the boss item, then the helper
      reward at K+5) and could close neither with a press; only a load freed it. travel.rs's dialog read (the popup
      menu's yes/no dialog) read "down" through the whole stuck period, so the stuck pop-up was not that dialog.
    - **R0 (static, read-only) - STOP for the hold.** The item give `0x1405618B0` stores a dialog handle at MapItemMan
      +0x90 (`0x140561DEC`, after the dialog open `0x140811270` at `0x140561DE3`) only when its leftover count is above
      0. That count grows only at `0x140561D05`, on the fall-through of the test at `0x140561CF6`: a quantity that
      neither the inventory nor storage took (the room check `0x14055FF90` returns the smaller of the request and the
      room); the leftover is dropped at the player (`0x14055BF70`). A normal award or pickup opens no +0x90 dialog: its
      entries go to MapItemMan's list (+0xA0, count +0x148, at most 10), which MapItemMan's frame (`0x140564B00`)
      drains every frame into the HUD item log (`0x14077AEB0`, the object at `[0x143D73440]`) while no +0x90 dialog
      is current; the same frame clears +0x90/+0x98 when that dialog is no longer current (`0x140564B40`). A scan of
      every +0x90 store in 0x140550000-0x140570000 found only the give, that clear, a local copy in `0x14055BF70` and
      stores into other objects. So MapItemMan's handle cannot tell that a reward pop-up is up: the hold (A: an award
      held while a dialog is current, `held-awards.txt`, the REISSUE queue, items_both's copies waiting) is not built
      (the spec's stop rule); its switch `award_one_at_a_time` is reserved. The handle is current from its creation:
      the replace `0x1407F1E80` moves the popup menu's top job (+0xB0) to its +0xD0 list (`0x1407AB730`), bumps the
      id at +0x168 (`0x1407F1F53`) and sets the new job at +0xB0 (`0x1407F2122`, through `0x1407AA790`) in the same
      call. The game's still-current test `0x14080EAF0`: the pointer set, equal to the popup menu's +0xB0, and its id
      (when not 0) equal to +0x168. CSMenuMan's static `0x143D72840`, the popup menu at its +0x80.
    - **R3 (static).** +0xD0 is an inline array of at most 8 counted job references (count at popup+0x118). The popup
      menu's update `0x1407EFB80` calls the sweep `0x1407F0E20` every frame (the call at `0x1407EFD29`), which
      releases every reference in the list (`0x140793880` over the whole range, no test, no close request). The
      replace asks the replaced job nothing. So nothing is left listed for a frame and there is no close request to
      send: C (closing a replaced dialog) is not built; P3 is expected to stay silent.
    - **R1 (static).** Readers of GameDataMan (`0x143D64FB8`) +0x8C/+0x8D: only the map exit `0x140AFD940`, the save
      serialisation and the writers `0x140257590` (from menu code) and `0x140595769` / `0x140595779`. GameMan
      (`0x143D709A8`) +0xB29/+0xB59: the getter `0x14067B460` is called only by `0x140AFD940`; the setter `0x14067C150`
      by BlockClear's tail jump `0x1405957F5` and `0x140AFE0B5`. No reader in CSMenuMan, the popup menu's input or the
      player's input path. LeaveAction1's local writes (ChrCtrl+0xE8 bit 5, +0x1C7 bit 7, +0x308) were not charted to
      the end. The item-get manager's frame `0x14077B270` (from `0x14076FAF0`) keeps CSMenuMan+0x19C at 1 while its
      list is not empty and pops through `0x140816200`, a help notice path (likely the same object as
      `[0x143D73440]`). Lead for the visible pop-up (not charted): the HUD item log path `0x14077AEB0` ->
      `0x1408446C0` / `0x140816200`. B (an input hold by those marks) is not built: no reader of the GDM / GameMan
      marks was found, but LeaveAction1's local marks are not charted, so B is UNDECIDED, not ruled out (review of the
      build): P4 now samples those marks on the guest's own player (below) and the next plan decides.
    - **R1, the item-get queue (static, review of the build).** The object at `[0x143D73440]` (the HUD item log's
      owner; its frame is called every frame at `0x14076FBC2`) keeps a singly linked list at +8 (free nodes at +0x10).
      The item log push `0x14077AEB0` takes a free node, fills it (item id, count, flags) and links it as the head at
      +8 (`0x14077B04F`) when its checks pass (`0x1408483C0` and two flags; which items is not charted), besides or
      instead of the HUD log push `0x1408446C0`. The frame `0x14077B270` reads CSMenuMan+0x19C (`0x14077B320`); when it
      is 0 and the list is not empty it sets it to 1 (`0x14077B334`). While it is set it hands out one entry: not while
      bit 9 of the main player's `[[[chr+0x58]+0xC8]+0x1C]` is set (`0x14077B412`..`0x14077B448`, WorldChrMan
      `0x143D6D018` +0x1E508), and only when `0x140A673D0` (through `[0x143D75498]`, id 0x1130) answers yes; then it
      requests `0x140816200` with id 0x3FC kind 1 (a priority request copied to `0x143B3C600`; not the pop-up itself)
      and moves the head node to the free list. At its end it puts +0x19C back to 0 once the list is empty
      (`0x14077B598` / `0x14077B5DD`); the manager's teardown `0x14077AD70` empties the list and clears it too. Among the
      functions that load the CSMenuMan static, only these touch +0x19C (CSMenuMan's own methods reading it through
      their object were not searched). What the handed-out entry opens on screen is not charted (the
      `0x140A673D0` answer is the open). So the queue and +0x19C are the game's own one-at-a-time state for item
      pop-ups: P1, P2 and P4 now log them with the hold bit (below).
    - **R2.** Moot (B not built).
    - **R5 (static).** Param 20000's +0x3C is regulation data (not in the exe). The helper reward `0x1405F0400` ->
      `0x14055DC70` tail-jumps to the award `0x140564170`, so P1 names its lot and caller rva.
    - **R6 (static).** The award `0x140564170` gives each lot row in turn (one give per row: one row's items open at
      most one dialog); same-frame awards without a leftover open no dialog. The host's live half waits for P1's lines.
    - **Code check / R7.** Moot (no hold, no file). melina_share's `pending-melina.txt` stays the only per-character
      file beside the logs.
    - **Change.** `item_popup.rs` (new, no hook): reads MapItemMan+0x90/+0x98/+0x148, the popup menu's +0xB0/
      +0x118/+0x168, `[CSMenuMan]+0x1C` and +0x19C and the item-get queue's head (`[0x143D73440]+8`), each pointer
      checked once by `door_watch::readable`, and (outside the award hook) the main player's hold bit through its
      ChrCtrl; armed only when the sweep's call and seventeen landmarks match (`POPUP_*_PROLOGUE`, listed by
      check-source.cjs by their names): the give's store and leftover test, the still-current test, the replace's
      take/list/id/set, the list push, the sweep, MapItemMan's frame, the give's count, and the item-get queue's frame
      call, busy flag, hold bit, empty test, clear and insert. Not armed: no lines, build 23's behaviour.
    - **Probe (live switch `item_dialog_watch`, on).** P1: flag_sync's award gate reads the dialog before and after
      every award in a session: `items: award lot {lot} mode {r8}/{r9} caller rva {x} - before: ...; after: ...`
      (200 a session; each part ends with `item-get queue waiting|empty (menu+0x19C n, hold bit ?)`). P2: for 60 s
      after an award, each open, close and replace of the item dialog and of the popup menu's top job and each `item-get
      queue filled` / `item-get queue emptied`, with the menu gate, the replaced list, the job id, the item list, the
      item-get queue (+0x19C, hold bit 0/1), the pad buttons by name (A, B, X, Y, START, BACK, ...) and how far the
      player moved in the last second, then `items: the {change} {s} s after the press {buttons}` (an emptying counts as
      a close) (300 a session). The first window asks for input.rs's read-only XInput capture on any game in a session
      (boss_clear's `start_pad_capture`, once a process; without the overlay it never blanks the pad), so the host's
      lines name buttons too; presses before it is up read `unknown (no capture)`. P3: `items: a replaced
      dialog is still listed after 10 s (list n, current y/n, menu gate hex)` once per episode (20 a session). P4:
      boss_clear's guest sample shows `own alpha a fade speed s fade bit 0/1 ChrCtrl+0xE8 bit 5 0/1` (the marks
      LeaveAction1's local copy writes on the guest's own player; the +0x308 slot is not read, its layout is not
      charted), `item dialog current y/n (popup job set id n|none, replaced list n, item list n), item-get queue ...`,
      the yes/no dialog beside it, GameMan B28/B29/B59 and GDM+0x8C/+0x8D, and names the pad buttons (`pad buttons
      0x1000 (A)`); `reached` follows the item dialog, the popup job or the item-get queue going away. Off: no P1-P3
      lines and no pad capture asked by item_popup; the boss_clear sample keeps its new fields.
    - **Switches.** 158 `award_one_at_a_time` (reserved: not built in build 24, on, gates nothing; one install line
      says why), 159 `item_dialog_watch` (on); 160 entries, stamp `[defaults 2026-12-07h]` in this copy (the spec's
      169-170 and stamp `m` once merged after the other copies).
    - **Tests.** `item_popup::tests`: dialog_current_predicate, changes_name_the_item_dialog_and_the_popup_job,
      pad_buttons_are_named_one_by_one, the_boss_sample_names_the_dialog_fields, a_replaced_reference_warns_once_
      after_10_s, the_dialog_watch_runs_60_s_after_an_award, movement_is_measured_over_the_last_second, a_close_names_
      the_press_after_the_open, an_award_line_says_what_the_call_opened, the_landmarks_are_the_researched_sites,
      the_item_get_queue_fills_and_empties, the_item_get_queue_text_names_the_flag_and_the_hold_bit;
      `boss_clear::tests::a_confirm_is_seen_from_the_pad_or_a_key` (Y and START named apart from A),
      `boss_clear::tests::the_guest_sample_names_its_own_fade_marks`; `solo_rules::live_default_tests`:
      rejoin_retry_sits_after_link_lifecycle, item_dialog_watch_ends_the_table.
    - **Next run (normal play, no sheet).** The next boss killed with a phantom guest: P1 on the guest says whether the
      boss item and the helper reward opened a +0x90 dialog (expected: no, unless the inventory was full) and whether
      each filled the item-get queue; P2 shows which popup job opened, when the item-get queue filled and emptied and
      whether a press closed each (with the buttons on both games); P4 shows the marks, the guest's own fade marks and
      the queue with its hold bit while stuck. A queue left waiting with the hold bit set names the hold; a queue
      emptied with the pop-up still drawn moves the lead to what the handed-out entry opens. If P2 shows a job that
      never takes a press while GDM+0x8C/+0x8D, B29/B59 or the own fade marks are set, B is the lead and its reader is
      the next research.
      Built, NOT run in game.
    - **Merged into build 24 (2026-12-07).** `award_one_at_a_time` 169 (reserved) and `item_dialog_watch` 170, stamp
      `[defaults 2026-12-07m]`; `item_dialog_watch_ends_the_table` pins adjacency to `grace_gate_clear` and 170; the
      table's end, 184 entries and the stamp `[defaults 2026-12-07u]` are pinned by
      `parry_claim_watch_sits_after_smooth_enemy`.
132. **Melina on both screens, and a guest's yes to the Roundtable Hold (2026-12-07, built, NOT run in game; spec
    docs/plans/2026-12-07c/07-melina-on-both-screens.md).** Build 23: Melina at a grace was a local dynamic character
    of the resting player's game only; her lines were relayed but nothing played them on the other game ("own none,
    entry none"), and a guest's yes to her Roundtable offer flipped only 11109786 (event 945 cannot make the trip in
    another's world). Item 112's +0x9350 premise is disproven (below and there).
    - **Research 1 (static, 2.7.2.0).** The placement `0x140E9F740` has one caller, the controller's Create step; its
      first 21 bytes are whole instructions with no relative operand (`MELINA_PLACE_PROLOGUE`). **Corrected 2026-12-08
      (item 150):** its two pointer arguments are outputs only; a write into them before it runs is overwritten. Command 129's prologue
      is build 22's `MELINA_DISMISS_PROLOGUE` unchanged; the hook is now a returning one (RETN_ARITY row "talk_sync:
      talk command 129 (dismiss)", 4 forwarded, 3 passed by its callers; the port script's ARITY_TARGETS checks the
      callers). 129 is void: its caller ignores the return value, so a skipped call returns 0. The two ChrIns getters
      (`0x1403F0E20` position, `0x1403EEB80` orientation, both `(chr, out16) -> out16`) are byte-checked
      (`CHR_POS_GETTER_PROLOGUE`, `CHR_ROT_GETTER_PROLOGUE`, 13 bytes each).
    - **Research 2.** The controller steps only inside TalkScript::Update behind a distance gate: the range is the
      talk instance's own +0x84 when it is not negative, else WorldTalkMan's default (17.0 m); the owner character's
      distance field is compared, and the script must have its owner (script +0x38 non-zero, live). A mirror armed on
      a far script is caught by the 2 s create check ("not created within 2 s").
    - **Research 3.** Only Create reads the main player (its position and orientation for the placement; with no main
      player it clears +0xB0 and creates nothing). **Corrected 2026-12-08 (item 150):** the placement reads the main
      player too (WorldChrMan +0x1E508, its position and forward getters) and places her 2 m out at +-60 degrees from
      it, facing it: build 24's placement hook (a jump-back hook writing before the original) had no effect. WaitActivate (`0x140EA0830`), Active (`0x140EA02F0`) and Disappear
      do not read the main player beyond the look-at: no dismiss when the main player is far.
    - **Research 4.** ESD 3000's conditions are not readable statically (the talk ESD is data, not code). Live G4: the
      guest's own controller spawned her in the host's world and that session ran about 14 more minutes without
      harm, so the stop rule does not apply. Designed out by listen-only (env 56 refused on her instance, a talk her
      own ESD starts is ended) and probed: every flag her script sets on the receiving game is logged ("flag {id} on|off
      set by her talk script here (listen-only probe)").
    - **Research 5.** The Remove step `0x140EA07B0` takes only the controller: the WorldChrMan delete (which has
      callers outside any controller update), then +0xA8 and +0xB1 cleared and the state set to None. Safe from the
      game thread outside an update while the script's instance is still alive (updated in the last 0.5 s of this
      load).
    - **Research 6.** The ESD executor `0x140EA87F0` (where command 128 is called) runs inside TalkScript::Update, so
      the script last seen by talk_sync's update hook is the spawning script; `on_128` also checks that the script's
      instance's +0xA8 is rcx.
    - **Research 7.** WarpPlayer's entry `0x1405F8DD0`: area, block, region and index bytes in ecx, edx, r8d, r9d, the
      fifth argument a pointer to the start entity (-1 replaced by the game). It writes GameMan fields only (the
      target map, start point and the warp request) and calls the warp core (return rva 0x5F8E5E); no EMEVD executor
      context, no lock. `0x14067BCE0(61000)` only stores the arrival popup id at GameMan +0xC60. Both are called from
      our frame task on the game thread.
    - **Research 8.** Flag 105 is set by event 11100020 at the arrival (host, H 02:01:48, 1.1 s after the load); that
      event waits on "my world", so it never sets 105 on a guest in another's world.
    - **Research 9.** No refusal of m11_10 anywhere in solo_rules, travel or the follow path; a guest's own warp stays
      in the host's world (`solo_rules::gate_warp_core`) and travel offers the host to follow ("T"), precedent G1
      01:50:22 (the follow dialog answered Yes at H 01:50:24.4). The trip is built.
    - **Research 10.** door_watch keeps no WarpPlayer bytes (its lines are text only), so the trip uses the constants
      both games' event 945 dumps showed: block 0x0B0A0000 (m11_10_00_00), entity 11100980, popup 61000. 11109786's
      only reader is event 11103775 (its one-time message branch).
    - **Research 11.** Progress kinds 52 and 53 are free (every KIND_ constant checked; 48-50 claimed by the unbuilt
      combat plan).
    - **The mirror (live switch `melina_mirror`, index 158 in this copy, on).** `unseamless_core::melina_mirror`
      (pure: `arm`, `controller_idle`, `on_own_128`, `skip_own_129`, `hide_due`, `hide_matches`, `relay`,
      `mirrored_npc` (NpcParam 21800000), `refuse_talk_start`, `create_check`, `teardown`, `heartbeat_due`; the SHOW and
      HIDE texts) and `unseamless-coop/src/melina_mirror.rs`. The game whose own grace talk runs command 128 for
      NpcParam 21800000 sends progress kind 52 `KIND_MELINA_SHOW` (sequence, the talk script's ESD and block, the eight
      128 arguments, its position) and the same SHOW every 5 s while she stands; her 129 (its anim and seconds), her
      controller changing or never creating her, a load, or her script no longer updating send kind 53
      `KIND_MELINA_HIDE`. The host
      relays a guest's SHOW / HIDE to the other guests once. A receiver arms its own grace controller with the game's
      own command 128 from talk_sync's update hook for the script with the same ESD and block, only when that
      controller is idle (state None, +0xA8 null, +0xB0 0), not its own Melina, not loading, no cutscene, no world
      reset, once per sequence; the game's own Create / WaitActivate / Active run in that same update. Not created
      within 2 s: +0xB0 back to 0, logged. A byte-checked jump-back hook on the placement overwrites its position and
      orientation inputs, for our armed controller only, with the two getters called on the sender's character as
      drawn here (found by Steam id, load state 4); sender not drawn: left at this player. Listen-only: her lines are
      never reported, a talk start on her instance is refused in `solo_rules::log_talk_env`, a talk her own ESD starts
      is ended. The receiver's own 129 is skipped only for the mirrored controller; its own 128 while mirrored hands
      her over in any state (she stands in state 2 or 3; a later HIDE is ignored) and makes this game her sender. The mirror ends on a HIDE, 12 s without a SHOW, the sender leaving or the
      session ending: the game's own 129 (anim 20010, 1.4 s) from that script's update. A load: the instance's
      destructor deletes her. A hide not finished within 5 s (this player out of her controller's range) is let go
      and kept as a leftover. Before instant_leave's in-place switch (in-world): the Remove step on our controller (or
      the leftover's) from the game thread, only if that script updated in the last 0.5 s of this load, else "not
      touched (stale)"; armed but not created: the spawn request taken back instead. The session end hides her by the
      game's own 129 (no Remove from the frame tick). No character pointer is kept across frames.
    - **Talk commands.** The +0x9350 poll is removed (decision 7). Command 128 (jump-back) and 129 (returning) are
      hooked unless `melina_mirror` is off in the switch file at start (`solo_rules::melina_mirror_off_at_start`: then
      build 23's set, 128 and 129 as jump-back log probes, none with `melina_watch` off too, and no placement hook);
      the talk start probe still follows `melina_watch` at start. The 128 / 129 lines name the running
      script's key, whether rcx is that script's controller and the state.
    - **The Roundtable trip (live switch `roundtable_trip`, index 159 in this copy, on).** `unseamless_core::roundtable`
      (pure: `guest_yes`, `trip_flag`, `arrival_story`, `never_shared`, `arrived`). flag_sync's `after_set`, before its
      early return: a guest's Talk set of 104 or 11109786 on, world type not 0, in a session queues a trip (never a
      warp inside the setter). travel's tick makes it within 3 s when `guest_yes` says Trip (alive, in the world, not
      loading, no cutscene) and no follow, carried host trip or follow dialog is under way: byte checks of the entry,
      the popup setter, the warp core and its helpers, then the entry with [11, 10, 0, 0] and entity 11100980, then the
      popup 61000. The existing hooks see the core's return rva 0x5F8E5E as a guest script trip: the guest stays in the
      host's world, the host is offered to follow. One trip per talk (30 s). Refused: one `coop_messages::show` line,
      "Melina's trip: can't travel right now ({why})".
    - **The arrival state.** A guest's completed load into block 0x0B0A0000 (own trip or following) writes 104, 105, 945
      on and 11109786 off into its own save (`flag_sync::home_write`, now pub(crate)), once per such load in a session;
      "own trip" when the trip was made within the last 120 s, else "following". The host lets 105 through LOAD_SETTLE
      when it turns on [Emevd] within the settle after a load into m11_10 and was off before (`ARRIVAL_STORY` [105]);
      every other Emevd flag under 10,000,000 held by the settle is logged (cap 200; map-block flags are not: about 25
      of them came on with the H 02:01:48 arrival, they would spend the cap in a few loads, and they are per world). `NEVER_SHARED` [11109786]: not sent, refused on
      receive (also from older guests by `host_refuses_story`).
    - **Removed.** Build 22's melina_news call (flag_sync, melina_share) and `is_melina_flag`, which only fed the poll.
    - **Lines.** Sender: `melina_mirror: Melina shown here by talk script {s} (ESD {e} block {b}) args [..] - told the
      other players`, `created after {n} frames`, `dismissed ({anim}, {t} s, {why}) - told`, `not mirrored: NpcParam
      {n}`. Receiver: `{who} has Melina (ESD {e} block {b}) - armed this game's controller (state None)` or `- not
      shown: {why}`, `placement moved to {who} as drawn here ({x},{y},{z}); {d} m from the sender's spot`, `sender not
      drawn: left at this player`, `created after {n} frames; her talk script ESD 3000 {seen after n frames|not seen}`,
      `not created within 2 s: state {s} - unarmed`, `own grace talk's dismiss skipped (mirror stands)`, `own 128 while
      mirrored (state {s}) - handed over`, `talk start on the mirror refused`, `her own talk {t} ended (listen-only)`,
      `hidden ({why})`, `hidden ({why}) - out of range: {her dismiss waits for this player to come back in range|left
      for the load to delete}`, `the let-go mirror is gone (her dismiss ran)`, `not shown: an earlier mirror is still
      being hidden|another player's Melina is mirrored here`, `removed before the in-place switch`, `spawn request taken
      back before the in-place switch (armed, not created)`, `nothing to remove before the in-place switch`, `not
      touched (stale)`, `flag {id} on|off set by her talk script here (listen-only probe)`. Roundtable: `roundtable: invitation on {host|guest} world {t} lobby {l} ({what}) - view
      104/105/945/11109786/10009655 = ..; own save = ..`, `roundtable: Melina's yes on this guest - trip queued (flag
      {id})`, `- trip made (block 0x0b0a0000 entity 11100980; ...)`, `- refused: {why}`, `roundtable: arrived at m11_10
      ({own trip|following}) - own save 104/105/945 on, 11109786 off written`; `flag_sync: Emevd flag {id} ... held by
      load settle, not shared`, `flag_sync: arrival flag 105 shared past load settle`, `flag_sync: trip flag 11109786
      from {who} refused`. Every hot-path line is capped.
    - **Switches.** `melina_mirror` and `roundtable_trip` appended at the table's end, on, stamp `[defaults
      2026-12-07h]` in this copy, 160 entries (the spec's 171 / 172 and `07n` are assigned by the merge); the end and
      stamp pins moved from `rejoin_retry_ends_the_table` (renamed `rejoin_retry_follows_link_lifecycle` in this copy; `rejoin_retry_sits_after_link_lifecycle` after the merge) to
      `roundtable_trip_ends_the_table`.
    - **Mixed builds.** Build 23 logs kinds 52 / 53 as unknown and ignores them; it still shares 11109786, which this
      build's host refuses.
    - **Port checks.** check-source: the placement, getter, Remove, WarpPlayer entry and popup guards (each
      `*_PROLOGUE` with its `*_OFFSET`), the 129 arity row, and `TRIP_CORE_RET_RVA` as the warp core's call site in
      the WarpPlayer entry.
    - **Tests.** `unseamless_core::melina_mirror::tests` (armed_only_when_ready_and_idle, own_melina_wins_and_handover,
      one_arm_per_sequence, hide_for_one_never_shown_is_a_noop, a_stale_heartbeat_hides_her, own_129_skipped_only_
      while_mirrored, listen_only, teardown_removes_before_the_switch, host_relays_once, npc_param_filter, show_and_
      hide_round_trip, own_128_hands_over_in_any_state, teardown_takes_back_an_armed_spawn, a_hide_out_of_range_is_
      let_go); `unseamless_core::roundtable::tests` (a_guest_in_another_world_gets_a_trip, the_host_is_ignored,
      dead_loading_or_cutscene_refuse, one_trip_per_talk, flag_105_passes_only_on_a_real_arrival, other_emevd_flags_in_
      the_settle_are_held, flag_11109786_never_shared); `melina_mirror::tests` (the_kinds_are_52_and_53, the_guards_
      cover_what_the_hooks_move, a_show_is_kept_relayed_once_and_hidden, a_new_sequence_hides_the_old_mirror_and_
      waits); `talk_sync::grace_probe_tests`
      (the_command_lines_read_as_specified, seen_instances_belong_to_their_load, the_hooked_entries_are_where_they_
      should_be, her_own_talk_is_ended_and_never_reported); `solo_rules::live_default_tests::roundtable_trip_ends_the_
      table`, `melina_mirror_off_at_start_reads_only_an_explicit_off`.
    - **Review fixes (2026-12-07, static, NOT run in game; spec 07's Implementation notes).** The handover now holds in
      any state (`own_128`; before, `on_128` returned outside state None, so a receiver's own talk with a standing
      mirror stayed listen-only until the sender stood up); a hide left out of range no longer holds every later SHOW
      back silently until a load (`hide_waited_out`, `Leftover`, `unseen_reason`); the session end no longer calls
      the Remove step from the frame tick (a quit to title could free the instances within its 0.5 s proof); the
      switch's Remove takes back an armed, not created spawn request (`remove_step`: the Remove step never clears
      +0xB0); `melina_mirror` off at start restores build 23's hooks. The settle-held line keeps to ids under
      10,000,000 (documented above).
    - **Proof from normal play.** A grace rest that brings Melina: the other game's `armed this game's controller`,
      `placement moved to ...`, `created after n frames`, the NpcParam 21800000 look line and "playing the other
      player's talk ... ESD 3000". A guest's yes: `trip queued`, `trip made`, the host's follow offer, `arrived at
      m11_10 ... written`, and no warp at the guest's next home load. Disproven by a SHOW with no `armed` / `not shown`
      line on the receiver, or a yes with no trip line. Built, NOT run in game.

    - **Merged into build 24 (2026-12-07).** `melina_mirror` 171 and `roundtable_trip` 172, stamp `[defaults
      2026-12-07n]`; `roundtable_trip_ends_the_table` pins adjacency to `item_dialog_watch` and 172; the rejoin test
      keeps the name the other copies used, `rejoin_retry_sits_after_link_lifecycle`. the table's end, 184 entries and
      the stamp `[defaults 2026-12-07u]` are pinned by `parry_claim_watch_sits_after_smooth_enemy`. Progress kinds
      52-53.
133. **The host's world reaches the guest: NPC spot flags and quest steps the game never sends (Gostoc) (2026-12-07,
    built, NOT run in game; spec docs/plans/2026-12-07c/08-world-mirror-npcs.md; live switches `world_mirror`,
    `presence_diff`).** Build 23: Gostoc stayed hidden on the guest at Stormveil. His setup event 10003700 shows him
    only when one of 3265-3268 and the spot flag 10009514 are on in the world it runs in; 10009514 never reached the
    guest's view of the host's world.
    - **Research 1 (static, 2.7.2.0).** The flag manager `[0x143D6F4D8]` keeps 1000 flags (`+0x1C`) of 125 bytes
      (`+0x20`) a group, `group = id / 1000`. Its group map (`+0x38`, an MSVC tree: key `+0x20`) gives each group a
      node of type 1 (`+0x28`; the own save's block index at `+0x30`, blocks at `+0x28` of the manager) or type 2 (a
      buffer pointer at `+0x30`). Flag world mode 1 (a guest in another's world; the mode at `+0x78`; setup
      `0x1405D1AF0`) leaves per-world: the global groups 0-5 and 9 and the groups 90-99 (it points 0-9 and 60-99 at
      the per-world buffers, then sets 6-8 and 60-89, every site-of-grace group, back to the own save: items 54, 65),
      and for every map block of the manager's block list the digit groups 0, 2, 4, 5, 7, 8 and 9 at the buffers of
      the per-world tree (`+0x158`: key `+0x20`, buffer `+0x28`; the world-group setter `0x1405FAE70` writes the node)
      when that tree holds one; otherwise the group stays type 1 (the own save). Mode 0 (`0x1405D3B20` and its lambda `0x1405CEA00`) points every
      group back at the own save, which drops the views at home. The setter `0x1405D3410` writes the bit through the
      node, so a write with 5th argument 0 on a guest in mode 1 lands in the per-world buffer when the node is type 2.
      A read tells the two apart: type 2 and a buffer the `+0x158` tree holds is per-world; grace_map's overlays are
      type 2 too but their buffers are the mod's own (`grace_map::is_overlaid`) and are excluded. Groups 3 and 4 read
      as world buffers on the guest (build 23 live log, quest_watch). The stop rule did not apply: the mirror is built.
    - **Research 2 (static).** A map flag's group is `((((a * 10 + b) * 100 + c) * 100 + d) * 10 + digit`
      (`0x1405CC180`); (a, b, c, d) = (0, 0, area, block) for a legacy map `mAA_BB` (m10_00 -> 10009), (1, 0, x, y) for
      an overworld tile `m60_x_y_00` (m60_42_36_00 -> 1042369) and (2, 0, x, y) for the DLC's `m61` (`0x1405D4D80`).
      The larger overworld tiles (`_01`, `_02`) and the areas 50-88 other than 60 and 61 have no group of their own
      (`spot_group` answers None); areas under 10 would collide with the global groups. The guest's loaded blocks:
      `instant_join::loaded_blocks` (the game's own active-area list, byte-checked calls), behind its install check
      (`instant_join::blocks_now`).
    - **Research 3-5, 7, 8 (static, source).** flag_sync's progress match logs an unknown kind once per message and
      ignores it (build 23 meets the kinds 54-56 safely). The bank 2004 handler `0x140569740` (through the dispatcher
      `0x140569040`) has draw_watch's handler shape: `(table, _, event, _)`, the instruction at `[event+0xD0]`, its
      jump table on `[ins+4] - 1`, the arguments at `[event+0xD8]` or resolved by `0x140CE3A30`; its first 16 bytes hold
      no relative instruction (byte-checked as `DRAW_2004_PROLOGUE`). Index 5 is the character enable (entity, state).
      A quiet write (`APPLYING`) never reaches after_set, so it never enters the seen-temp set (temp_note only reads
      digits 2 and 5); the mirror asks again after every followed reset (draw_watch's generation). The game's send-list
      filter `0x1405CC240` keeps the thousands digits 2, 3 and 5 only, so packet 0x1A never carries a digit-9 id.
      Progress kinds 54, 55 and 56 are free.
    - **Research 6 (static, the build 23 host log).** At H 02:12:43 Gostoc's manager turned 10009514 off through the
      event scripts' batch setter (return site `RET_EMEVD_NET[1]`, rva 0x56D3FC) and on again (rva 0x56D262 or
      0x56D19A) in the same frame; `note_on` counted the second on and marked 10009514 temporary for good (3269 the
      same at H 02:25:34).
    - **The mirror (guest).** core `world_mirror` (pure: `spot_group`, `diff`, `apply_ok`, the chunk formats) and the
      cdylib's `world_mirror.rs`: after the join, every load, every followed reset and every change of its loaded
      blocks (2 s settle) a guest in mode 1 asks the host (kind 54) for each loaded block's spot group and the quest
      groups 3 and 4; 3 s wait, 3 tries, then one line. The answer (kind 55, two hex halves per group, then an end
      marker) is applied bit by bit, differing bits only, with the quiet setter, only in mode 1 and only on a
      per-world node (`flag_sync::set_flag_quiet_view`). Never mirrored: this game's own event-script sets since the
      last load or reset (`own_script_set_since_load`, event-script tag kind 2 only), changes here in the last 5 s
      (a guest's own talk flags), item-lot and shop flags, Melina's acceptance and grace talk flags, the main story's
      choices and ending requests. The end marker carries its group count; an answer with a group missing keeps the
      ask open (asked again). A guest whose host never answered two asks asks again only at loads.
    - **The mirror (host).** In its own world it answers from the group nodes (type 1, its own save's blocks), only
      spot and quest groups, then re-reads the asked groups every 0.5 s and sends the changed ones; it forgets a guest
      that leaves the roster or at the session's end. It sends answers and pushes only while every other player of
      the session has asked at least once (an older build never asks; its log would name each chunk as an unknown
      kind), and answers a blocks change with the new groups only. The flag setter is not hooked for this (after_set
      untouched).
    - **Memory checks.** No OS ask per frame: the guest's "ready" test reads the manager's mode and layout as
      grace_map does; the work (asks, answers, pushes, applies) keeps each OS answer per (mode switches, load,
      generation) and asks within `os_check_budget` only, waiting for a later frame when over it.
    - **The learner fix.** An on right after the batch setter's off of the same id in the same frame is not counted
      and not shared (`flag {n} re-asserted (batch off + on in one frame) - not counted, not shared`, 50 lines; the
      held off of that id is dropped, npc_steps). The batch off and the own-event-script changes are recorded in
      `gate_set_flag` (after_set and tick are build 23's). Learned flags go to `transient-flags-2.txt`; at its first
      start build 24 copies build 23's `transient-flags.txt` into it without the NPC quest blocks 3000-4999 and the
      map spot groups (thousands digit 9), where re-asserts taught it wrongly, and leaves the old file in place (one
      line); the seed stays in memory.
    - **Presence diff (probe).** draw_watch hooks the bank 2004 handler and logs 2004[5] once per generation; it keeps
      every character (2004[5]) and asset (2005[3]) enable of the current generation, in a session only, and on a
      guest the flag tests (3[0], 3[1], 1003[1], 1003[2]; 8 at most) of each event that hides something; its memory
      checks keep page answers 10 s and ask within the budget. The host sends its shown ones of the asked blocks with each
      answer (kind 56); 10 s after a mirror the guest names each one it hides, with the event and its flags (20 a load).
    - **Switches.** `world_mirror` (behaviour, on; off: build 23, no asks, answers or writes; the learner fix and the
      new file stay), `presence_diff` (probe, on; off: no 2004[5] lines, no enables kept, no diff). In the copy they
      are the last two entries under `[defaults 2026-12-07h]`; the merge assigns the final indices and stamp.
    - **Tests.** `unseamless_core::world_mirror::tests` (spot_group_of_legacy_overworld_and_dlc_blocks,
      diff_only_changed_bits, never_mirrored_table, encode_decode_round_trip, reasserted_is_not_a_second_on,
      an_unanswered_ask_is_sent_three_times, only_what_this_game_hid_is_named); `flag_sync::tests`
      (the_old_transient_file_is_carried_without_the_npc_groups, note_on_skips_a_same_frame_reassert,
      an_own_script_set_counts_only_since_the_load, only_event_scripts_count_as_own_script); `world_mirror::tests`
      (with a_lost_half_keeps_the_ask_open, a_blocks_ask_is_answered_with_the_new_groups_only,
      answers_wait_for_every_player_to_have_asked, a_silent_host_is_asked_only_at_loads); `draw_watch::tests`
      (enables_and_flag_tests_are_read_from_their_instructions, enables_keep_the_last_state_of_a_generation,
      a_check_covers_its_pages); `melina_share_tests::the_mirror_keeps_the_acceptance_and_grace_
      talk_flags`; `solo_rules::live_default_tests::world_mirror_and_presence_diff_end_the_table`.
    - **Still unknown (the next session's logs answer them).** Whether per-world block buffers survive a load in the
      host's world (the mirror asks again after every load either way); which other NPC setup events read families
      outside the mirrored ones (presence_diff); whether a guest-started Gostoc talk drives his gate event 10003737.
      Not run in game.
    - **Merged into build 24 (2026-12-07).** `world_mirror` 173 and `presence_diff` 174, stamp `[defaults 2026-12-07o]`;
      `world_mirror_and_presence_diff_end_the_table` pins adjacency to `roundtable_trip` and 174; the table's end, 184
      entries and the stamp `[defaults 2026-12-07u]` are pinned by `parry_claim_watch_sits_after_smooth_enemy`. Progress
      kinds 54-56.
    - **Correction (2026-12-08, item 152).** The per-world test never passed on 2.7.2.0: in build 24's playthrough guest
      G2 skipped all 100 applied groups ("node missing or not per-world", quest groups 3 and 4 included) although
      quest_watch listed 3 and 4 as world buffers. The tree layout above is right (proven in item 152 from the game's
      own lookups), but the `+0x158` tree is keyed by the game's slot key (`0x1405D4B90`), not by the group, and holds
      at least the 10,000 keys of the groups 90000-99999 besides the global and map groups; build 24's walk stopped at
      8192 nodes and answered "not per-world" for every group, never keeping a result (about 1.4 ms per group in G2's
      log). "The work ... keeps each OS answer per (mode switches, load, generation)" above also cost the host 1285 OS
      queries of about 14 ms each; item 152 replaces it.
134. **The revived partner copy slides: the game's own in-place revive researched (the research stops the fix), and
    probes of every revive (2026-12-07, built, NOT run in game; spec docs/plans/2026-12-07c/09-revived-copy-slides.md).**
    Owner, build 23: "After the Scion loss and the cutscene was over, the host experienced hearing the guest die, and then
    they were instantly alive behind them, but their animations were broken. They were sliding on the ground instead of
    walking properly. Reloading at a grace fixed this."
    - **What happened (live, build 23 logs, from the spec).** The host's copy of the dead guest froze in its death clip
      (target 2); build 23's revive (item 108) woke the same PlayerIns with its four writes at HP 414; within 1 s the
      death-done latch read 1 again (the copy's death handler ran a second time) and the host drew a copy in its death
      state moved by the guest's positions: the slide. The host's own load built a new copy (the grace cure).
    - **Research 1 (static, read-only): the wrapper's check `0x140437B10`.** On the data module: it reads HP (+0x138);
      above 0 it returns **false** at once; at 0 or below it calls `0x14043D2F0` on the same module and, when that
      returns an object, `0x1404FA750` and `0x1404FA6A0` on it: either true -> false; otherwise true. It is a "this
      character is dead" test (HP 0 or below, no exception), not "HP above 0". The wrapper `0x1403EDA10` returns without
      a write when it is false; only when it is true does it set +0x1C9 bit 7 and then either mark chr+0x20 = 1 (+0x1C8
      bit 4 set and the latch clear: the deferred branch) or jump to `0x1403FCC60`, which itself exits at once unless
      +0x1C9 reads 0x80 or more and clears that bit as its first write. On a remote copy the check reads the copy's own
      data module (the HP this game synced for it). So the spec's design (decision 2: call the wrapper only once the
      copy's synced HP is above 0) can never revive anything: the Scion copy (HP 414) would be left as it is, and only an
      HP-0 copy (G4's case, which decision 2 was written to exclude) would be revived. **The design is broken by its own
      first research answer.**
    - **Research 2 (static): the revive's steps on a remote copy.** `0x1403FF100` calls `0x14055E660` on MapItemMan
      (`[0x143D6EAE0]`) with kind 2, the copy's handle (ChrIns +8) and 0: kind 2 walks the manager's list at +0x40 for an
      entry whose +0x30 is that handle; found, `0x14055E5F0` runs `0x140562080` on every item of the entry's chain,
      which may call `0x1405FD800` on `[[0x143D6F788]+0x90]` with the item's handle, may set the event flags 0xB43729 ..
      0xB4373D through the flag setter `0x1405D3410` (the path flag_sync hooks), and always ends in `0x140564030`, which
      removes the item from its kind's list (`0x140563BA0`, `0x140563A80`, `0x140563F10`, `0x140563CD0`, `0x140563DF0`);
      then +0x1C6 bit 0 is cleared. **The revive deletes the map items this world keeps under the copy's handle** (which
      items a player's copy can have there was not settled): the stop rule's map-item clause holds on its own. The HP
      refill `0x1404388A0` goes through `0x140437D30` and the HP setter `0x1404374E0` (the one the death handler calls
      with 0); whether a remote copy's setter sends anything, and `0x1404FB630` (+0x178), `0x140400090`, `0x14043EB20` /
      `0x14043E6E0` (module +0x20) and ChrCtrl vtable +0x28 with 0, were not traced further (the fix was already stopped).
    - **Research 3 (static).** `0x1403FCC60` skips its re-enable steps (`0x1403C8110`, `0x14049B8B0`, `0x1404C8210`,
      `0x1403C8C90`) when bit 0 of `[chr+0x10]+0xA` is set (ChrIns +0x10 is the character's set entry) and sets that bit
      itself; the death handler may set bit 1 of the same byte (`0x1405089F0`). Whether a remote copy carries bit 0 is
      not settled statically: every after line now prints the byte (`entry 0A`).
    - **Research 4 (static): the latch's setters.** A scan of the whole first code section for every OR or BTS that sets
      bit 0 and every store to +0x24 of a base loaded from a +0xC8 field within the 20 bytes before: exactly one setter,
      the death handler `0x1403FCE20` (at `0x1403FCE71`); the only other store is a -1 initialiser in `0x1404599D0`
      (called from `0x140458510`) on another kind of object (a +0x10 flag and vectors at +0x20..+0x58). A write whose
      base came from further away or another register is beyond such a scan. The death handler has four ways in:
      `0x1403EDA70` (skips when the latch is set; called by the death check `0x1403F8550`, the action-flag handler
      `0x140428E70` for action 12, `0x1403E93C0` and `0x14042BB50`), `0x1403EDB60` (skips when set; action 47),
      `0x1403EE830` (no latch test; then clears +0x1C6 bit 0 and calls `0x1403FEEA0`; the EMEVD force-death by entity,
      `0x1405EEC10` through `0x1405E2020`) and `0x1403F5200` (no latch test; called by `0x1405161C0`, `0x140AFE300`,
      `0x140B0354A`). Each sets the latch, so a per-frame read of it sees any re-run of the handler.
    - **Research 5 (static).** `0x14041C2B0` takes the behaviour module's +0x10 (the behaviour graph), resolves a handle
      (`0x140C09640`, only while `[0x143D7CBC8]` is set) and fires the event `[0x143B1E3B0]` names through `0x140C15F70`;
      nothing in it depends on the character being local. When a target-2 copy processes it (inferred: its next
      behaviour update, after its alphas return) was not settled.
    - **Research 6 (static).** The death handler itself: the HP setter with 0, `0x1403C7F90`(ChrCtrl, 0), the latch,
      `0x1405089F0` on WorldChrMan, clears +0x1C5 bit 1 and +0x1C4 bit 0, +0xB8 = -2, `0x140457320` (module +0x130),
      vtable +0x1F8, `0x1404FB3C0` (+0x178), `0x14049B8A0` (the slot list +0x308), `0x1403C25E0` (+0xF0), `0x1403EA1E0`,
      WorldChrManDbg +0xA4 counted up, an event flag through `0x1405D3410` when the character's vtable +0x178 data names
      one, `0x140A2F6B0` on `[[0x143D74F28]+0x10]` with ChrIns +0x60 unless vtable +0x130 / +0x118 says otherwise, and
      +0x1CC bit 4 for a character that is not the main player. No sound or effect call shows in it directly; "heard the
      guest die" stays best explained by the resumed death clip's own animation events (inferred).
    - **Research 7.** Plan 2026-12-06/02's four-write revive and its "no remove-and-rebuild" stand unchanged (this
      spec's replacement of the four writes is stopped). Plan 2026-12-05/01's open question (which game path cleared the
      held guest's death flag) is answered by the death check's clear while the latch is set (item 108's new bullet).
    - **Research 8.** No landmark added: nothing calls the wrapper or the revive.
    - **Verdict: `revive_full` is reserved, not built** (research 1 breaks the design; research 2 meets the stop rule's
      map-item clause). Its switch stays in the table (`"reserved: not built in build 24 (see PORT item 134)"`, on, gates
      nothing); one install line says why (written after the landmarks matched, beside the `ready` line); build 23's
      revive runs, and with `revive_watch` on the revive line, the after lines and the re-death warning name `path
      partial` (the "still faded" warnings name no path; with `revive_watch` off the lines are build 23's). A later
      fix needs a new design: calling `0x1403FCC60` without the wrapper's dead test means setting +0x1C9 bit 7 itself and
      still runs the map-item deletion, and the HP refill at an HP-above-0 copy is undecided.
    - **Change (probes, live switch `revive_watch`, on).** `unseamless_core::revive`: `CopyRead.latch` (was `fade_bit`),
      `after_secs` (+1, +3 s; +10 s with the probe), `RE_DEATH_WINDOW` 3 s, `REVIVED_WINDOW` 10 s, `REVIVED_LINES` 40,
      `Watch`, `watch_due`, `re_death_seen` (one warning per revive, the first time the latch reads set again after it
      read clear or the revive cleared it), `revived_anim` (the first read and every change, at most 40). The spec's
      `Path` / `choose` / `Guard` / `re_death` belong to the stopped fix and were not added. `revive_players.rs`: the
      faded-out line names the animation and play time the copy froze in; the after lines at +1, +3 and +10 s add the
      time-act animation id and play time, ChrCtrl +0x128 / +0x12C (ragdoll state and revive time), +0x1C9 bit 7, +0x1C8
      bits 2/3/4/6, the fall module's +0x1D, the action flag module's +0x34, the set entry's +0xA and the path; for 3 s
      after a try the latch is read every frame (`watch_frame`: the copy looked up in the player set by address and Steam
      id each frame, no pointer kept; nothing while this game loads), for 10 s every animation change; the frame watch
      also runs with `revive_players` off (it then only watches, the latch must first read clear). Every read goes
      through `patch::field` (null and low-address checked); nothing is written. Caps: the revive's own lines (faded,
      reviving, +1 s / +3 s after lines, the "still faded" warnings, the slot lines) `LINES_PER_PLAYER` 60 and
      `LINES_MAX` 300 (the game's run); the probe's lines (the +10 s after line, the re-death warning, the revived
      window) their own budget `PROBE_LINES_PER_PLAYER` 126 (three full windows; core `after_is_probe` picks the +10 s
      line) and `PROBE_LINES_MAX` 400, both cleared when the session ends; a player's used-up share writes one cap line. "Fade bit" is "death-done latch" in the names (`latch_word`, `REVIVE_LATCH_CLEAR_*`) and lines.
      Live switches `revive_watch` and `revive_full` appended (in this batch's numbering 175 and 176; the parallel
      build's copy had them at 158 and 159, stamp `[defaults 2026-12-07h]`; the merge assigns the final indices and
      stamp). Off: build 23's revive lines only. No wire change: each game reads only its own copies, so a build 23
      peer is unaffected.
    - **Lines.** `revive_players: revive_full is reserved, not built (PORT item 134): ...` (once at install);
      `... is faded out here (target, mask, alphas, death-done latch 1, death flag) — waiting for its load — frozen at
      anim {a} t {s} s`; the revive line ends `, path partial (the game's revive is not built: PORT item 134)`; `{name}'s
      copy {1|3|10} s after: ... death-done latch, death flag, draw, HP, moved, anim {a} t {s} s, ragdoll {r}/{t}, 1C9.7
      {b}, 1C8 2:{} 3:{} 4:{} 6:{}, fall {f}, action {x}, entry 0A {e}, path partial (...)`; warn `{name}'s copy died
      again {ms} ms after the revive (death-done latch set; anim {a} t {s} s, HP {hp}, death flag {d}) — no guard in
      this build (path partial ...); the viewer's next load cures it`; `{name}'s copy, revived {s} s ago: anim {a} t {s}
      s` (10 s window, at most 40 per revive). The revive's lines and the probe's lines each inside their own caps;
      `revive_players: one player's share of these lines ({n}) is used up ...` / `revive_players probe: ...` once per
      player and budget.
    - **Tests.** `unseamless_core::revive::tests`: after_lines_at_1_3_10, re_death_warn_once_within_3_s,
      revived_window_logs_each_change_for_10_s (and the existing tests with `latch`); `revive_players::tests`:
      the_probe_text_names_the_bits_and_the_path, the_probe_offsets_match_the_sdk, the_caps_leave_room_for_the_probe,
      busy_revived_windows_leave_the_revive_lines_alone, an_unread_latch_prints_as_unknown; `solo_rules::live_default_tests::revive_full_ends_the_table` (adjacency, both
      on, the reserved text, the table's end and the stamp).
    - **Proof from normal play.** The next in-session respawn of either player writes, on the other game, `path
      partial`, the +1/+3/+10 s lines and the revived window: a re-death warning with a 17xxx/18xxx clip, HP above 0
      and death flag 0 names the resumed death clip's action event; with HP 0 or death flag 1 the death check; ragdoll
      and `entry 0A` show what the game's revive would have reset. Not run in game.
    - **Review fixes (2026-12-07, built, NOT run in game).** (1) The revived window's animation lines (up to 40 per
      try, a fresh 40 on the 3 s retry) shared the revive's per-player and per-run budget: one or two busy revives
      could use up a player's 60 lines and about seven the run's 300, after which the revive line, the after lines and
      the "still faded / giving up" warnings of a later death were dropped without a word. Fix: the probe's lines have
      their own budget (above) and the revive's lines keep theirs; a used-up per-player share now writes one cap line
      (build 23 stopped silently). Test busy_revived_windows_leave_the_revive_lines_alone (eight revives with full
      windows: all forty revive lines written, the probe stops at its share, another player keeps its own). (2) The
      install line saying build 23's revive runs was written before the landmarks were checked (contradicted by "is off"
      when one differs): now written after them. (3) The record said every revive line names the path: corrected above.
      (4) Item 108's Lines bullet still gave 40 / 200 alone: corrected. Research 1 was re-read from the listing (HP above
      0 returns false) and stands. Left as it was: build 23's run-wide `LINES` counter is never reset (the shared cap
      line says "this session"; spec 11's budgets own that wording), and research 2-5's open static questions (they
      change nothing while the fix stays stopped; a new fix design would reopen them).
    - **Merged into build 24 (2026-12-07).** `revive_watch` 175 and `revive_full` 176 (reserved), stamp `[defaults
      2026-12-07p]`; `revive_full_ends_the_table` pins adjacency to `presence_diff` and 176; the table's end, 184
      entries and the stamp `[defaults 2026-12-07u]` are pinned by `parry_claim_watch_sits_after_smooth_enemy`.
135. **The gold summon signs for the guest: the guest sees exactly the host's gold signs, a guest touch summons through
    the host's game, field signs are mirrored (2026-12-07, built, NOT run in game; spec
    docs/plans/2026-12-07c/10-gold-signs-for-the-guest.md).** Owner: "The guest still cannot see the gold summon
    signs." Corrects item 115 (the guest does get the boss sign by sync) and plan 2026-12-04/04's remedy note.
    - **Research 1 (static, read-only): the touch's "nothing happened".** The touch handler `0x1405B1BB0` ignores the
      summon's return value (rax is not read after the call returning at `0x1405B20C1`). After the call it resets the
      sign manager's touch state (`0x1406FADF0`: the +0x90 object's +0xA8 word and +0x274), stores its own two fields,
      calls a log-like function with the sign type and, for one sign category, a function at the sign's position; none
      of these depends on the summon having run. The summon's own "party full" path returns with nothing summoned and
      rax undefined. So skipping the original and returning 0 is the game's own "nothing happened": the stop rule does
      not apply and decision 2 is built.
    - **Research 2: the summon from a host tick.** No lock is taken in `0x1406F8DB0`, `0x1406FE9D0` or `0x1409FC690`;
      the add-time caller in `0x1406FEDB0` calls it from the manager's own update (game thread), and the repo's ticks
      already call game functions on the game thread. One trap: the NPC path calls the character lookup `0x140508D80
      (WorldChrMan, &entity)` and dereferences its result's +8 with no null test. The host therefore calls the same
      lookup first (read-only: it walks WorldChrMan's character sets) and summons only with a result whose +8 is
      non-null.
    - **Research 3: prologues.** `0x1406F3440` (the sign context): 19 bytes moved, no relative operand; checked over 38
      bytes. `0x14060BF20` (the 2003[82] delete thunk) is 14 bytes ending in a relative `jne` to `0x1406FD8A0`: not
      hookable. The hook is on `0x1406FD8A0` (the manager delete: rcx manager, rdx &entity; 15 bytes moved, no relative
      operand; checked over 21), reached only by that jump (no other reference in the image); the thunk's one caller is
      the 2003[82] handler, whose return `0x14056E434` is the delete's [rsp] at entry. `0x1406F3CE1` is the rule's
      +0x69 test, `0x1406F3DFC` the builder's copy of the debug byte into ctx+0x69: both landmarks.
    - **Research 4: the map walk.** Confirmed against the update `0x140700490`: manager = [[CSEventMan]+0x60]+0x48, an
      MSVC map (head +0x10, size +0x18; node left +0, parent +8, right +0x10, nil byte +0x19, sign +0x28); sign shown
      byte +0x30, NPC entity +0x234. Both acting callers of the context keep the node in rbx, pass r8 = "NPC sign" and
      one stack argument (byte 0), and store the NPC test at ctx+0x33 right after the call.
    - **Research 5 (the guest-local terms).** The busy test `0x1401D3000` is a pure read of the SOS database's +0x68
      object (+0x30 or +0x48 non-zero). The rule wrapper `0x1406F3610` writes only its home slots and passes a null out
      pointer: callable for the log. The region test `0x1406FCD00` reads through CSEventMan (and asserts on a null
      one). Not read: `0x14050ADD0` / `0x14050AD50`, the [rsp+0xE0] gate and SosDb+0x10; the view line names the
      context's own terms instead.
    - **Research 6: the add outside a script.** `0x14060BA50(ctrl, type, &entity, &region, summon flag, block, dismiss
      flag, byte)` uses no event state; the region is looked up by id and a missing one leaves the position at zero, so
      the guest adds only with the block loaded (`instant_join::loaded_blocks`, the same id format); the game itself
      uses the ctrl outside the handler (the summon reaches it). It looks the NPC up and refuses a duplicate itself.
    - **Research 7: the touch thunk.** `0x1406F3600` is one jump into an Arxan stub that sets r8 from ctx+0x21 and goes
      on to `0x1406F38C0` with the same context: the touch search honours +0x69, so forcing at the context's return is
      enough for both callers.
    - **Research 8: kinds.** Progress kinds in use: 2-6, 8-37, 40, 44-47; 57-61 are free.
    - **Change (sign_watch.rs).** Two new byte-checked `Retn` hooks, placed when `guest_npc_signs` is on in the switch
      file at start (the add and the summon hooks are now placed when either `sign_watch` or `guest_npc_signs` is on;
      the probe's lines still follow `sign_watch`):
      (1) The sign context `0x1406F3440`: the original always runs first (forwarding 4 registers and 3 stack slots;
      RETN_ARITY row 7/7 tied to `CONTEXT_STACK_SLOTS`, and the port script's ARITY_TARGETS checks its ten callers).
      On a session guest (role by lobby, the lobby word [CSSessionManager+0xC] == 6, the ceremony word PMI+0x178 == 0),
      r8 == 1, a return at the update's `0x14070051E` or the touch search's `0x1406FB36F`, a sign at [rbx+0x28] with an
      NPC entity: ctx+0x69 = 1 when the host's verdict for that entity is "shown" and fresh within 2 s
      (`npc_signs::force_shown`). Landmarks: both callers' calls, the debug copy, the +0x69 test, the rule thunk and its
      stub. (2) The manager delete `0x1406FD8A0` (row 4/2): on the host, from the 2003[82] handler's return only, the
      entity ([rdx], the handler's own local) is dropped from the host's placements and `SIGN_GONE` is sent; then the
      original. Landmarks: the thunk and the handler's call.
      Host tick (every 0.25 s, the player active, the switch on, and only while a build 24 guest asked in the last 75
      s): the map walk (bounded by the map size and 128 nodes, every read direct on the game thread: see the review
      fixes), the NPC signs' shown bytes, `SIGN_SHOWN` chunks of 8 entries: the whole list on a guest's ask and after
      every load, else the changes plus a 1 s keepalive of the shown entries; the host's scripts' placements
      (`SIGN_PLACED`, from the add hook at the 2003[25] handler's return) are resent with a whole list, and one that is
      no longer in the host's map is sent as `SIGN_GONE` "map". A guest's `SIGN_SUMMON`: answered when the player is
      alive and active, no cutscene, its own sign for that NPC in its map and shown by its own game now, and the lookup
      finds the NPC; then the summon `0x1406F8DB0(manager, sign)` on the game thread; the answer
      (`npc_signs::host_answer`: summoned, party full, already asked, no sign, busy) goes back as `SIGN_RESULT` with the
      request's nonce and the party count. The answer is predicted from the summon's own reads and then the call is
      made: for an NPC sign the summon has no refusal after its party test and its asked-list test (static: past them
      it always runs `0x1406FE9D0`, the lookup, `0x1409FC690`, the event ctrl's `0x14060B9C0` and the SOS call), and it
      does not raise the party count within the call (the live probe line of the host's touch: "party 2/6 ... party
      then 2"), so nothing could be read back afterwards. An asked list longer than 64 nodes reads as "busy" with no
      call. The host's own touch of a gold sign is also sent as `SIGN_RESULT` with nonce 0 (no request has it), so the
      guests' gone lines can name a summon.
      Guest: asks once per load (at most every 5 s) and every 30 s while in the session (player active); the summon hook, for a touch (return
      `0x1405B20C1`) of an NPC sign on a guest with the switch on, does not run the original, returns 0, sends
      `SIGN_SUMMON` (one request in flight) and shows "Summoning..."; the result's sentence is shown when it comes, "The
      host did not answer" after 3 s. Field signs: `SIGN_PLACED` waits until the block is loaded, the NPC is found by
      the lookup and no sign of that NPC is in the map, then the game's add with the event sign ctrl; a copy that is
      gone is logged and may be added again in a later load; `SIGN_GONE` deletes only a copy this game added (the
      thunk `0x14060BF20(ctrl, &entity)`). Every game call is byte-checked at install (`CALLS_OK`; the add, the delete
      thunk, the lookup, the rule, the region test, the busy test, the summon's lookup and statics) and made with the
      module's lock released.
    - **Core (`unseamless_core::npc_signs`, new, pure).** Kinds, the wire texts (shown list `e:b:1,...`, request
      `block:nonce`, result `code:nonce:party:limit`, placement `type:region:sf:block:df:byte`), `force_shown`,
      `forward_touch`, `may_add_copy` / `add_refusal`, `host_answer`, `HostShown`, `Publisher`, `Asking`, `Mirror`,
      `ViewLog`, the line helpers.
    - **Wiring.** flag_sync's dispatch: kinds 57-61 -> `sign_watch::on_progress`; session_actions' `module_ticks`:
      `sign_watch::tick`; instant_join: `loaded_blocks_checked` (its two calls byte-checked before sign_watch lists
      blocks).
    - **Live switch `guest_npc_signs`** (index 158 in this copy, after `rejoin_retry`; on; `[defaults 2026-12-07h]`;
      159 entries; the merge assigns the final index and stamp letter). Off at start: the context and delete hooks are
      not placed (build 23). Switched off later: no force, the guest's touch runs its own summon, the host answers no
      request (one line each), no mirror; the guest's sign_view lines are still written.
    - **Lines** (capped per session with `door_watch::take_line`: view 80, host 40, summon 40, mirror 60). `sign_view:
      NPC {e} ({update|touch search}) - game says {shown|hidden|?} (busy, rule, region; slots, host-term, client, area,
      npc, pending, debug); host shows {y|n|?} ({age} ms); forced {y|n}` (guest, once per NPC, site and load and on
      change; the game's own terms read before the force); `sign_view: host shows NPC {e} {y|n} (party {p}/{limit})`;
      `sign_summon: guest touch NPC {e} -> request sent`; `sign_summon: request NPC {e} from a guest -> {summoned|party
      full|already asked|no sign|busy} (party {p}/{limit})`; `sign_summon: result {r} after {ms} ms (NPC {e})`;
      `sign_summon: result none after 3000 ms`; `sign_mirror: added|refused({why}) NPC {e} block {b}`; `sign_mirror:
      deleted NPC {e} ({why})`; `sign_mirror: NPC {e}'s copy not deleted at the session's end ({why})`; `sign_mirror:
      the game's add would summon NPC {e} at once on this guest; not run`; `sign_mirror: the host's placed signs of NPC
      {list} are no longer in its map at L{load} (gone sent)`; `sign_watch: guest copy of NPC {e} gone ({reset|script
      delete|party|the host hides it too|the host still shows it|unknown}; {added by this game|not added by this game})
      at L{load}`; `sign_watch: {name} differs at ..; no game call of the gold signs`.
    - **Mixed builds.** A build 23 host logs one warn per kind-57 ask (one a load and one every 30 s) and ignores it;
      the guest then sees no gold sign and a touch says "The host did not answer" (build 23's guest saw none either). A
      build 23 guest never asks; a build 24 host sends only while a build 24 guest asked in the last 75 s. Progress is
      broadcast, so a build 23 member hears the sign kinds while a build 24 guest is in the same session (three
      players), or within 75 s after one left: its flag_sync logs one uncapped warn per message (build 23's code), at
      most one a second while the host's game shows a gold sign (the keepalive) plus one per change, placement or
      summon. Build 24's own flag_sync writes at most 3 lines per unknown kind and session.
    - **Tests.** `unseamless_core::npc_signs::tests` (caller_and_return_filter, npc_only,
      force_only_when_the_host_entry_is_fresh_and_shown, shown_list_round_trip,
      touch_never_forwarded_when_off_or_not_a_guest, duplicate_add_refused, the_host_sends_only_after_an_ask,
      the_view_line_is_written_once_per_load_and_on_change); `sign_watch::tests` (the_gold_sign_sites_are_the_landmarks_
      calls, a_nonce_is_seeded_per_process_then_counts_up, the_role_follows_the_lobby, the_view_line_names_the_games_terms_and_the_hosts,
      the_map_walk_follows_the_games_order); `hook::tests` (the context row tied to `CONTEXT_STACK_SLOTS`);
      `solo_rules::live_default_tests::guest_npc_signs_ends_the_table`.
    - **Review of build 24 (fixes, built, NOT run in game).** (1) The gone line covers every NPC sign of the guest's
      map that a host verdict names (its synced boss sign included) or that it added (`npc_signs::Watched`), with the
      reason (`gone_reason`): a load in between, a script delete the host sent, a "summoned" answer heard within 30 s
      (any guest's request or the host's own touch), the host's verdict. (2) The sign map, the ceremony word and the
      lookup's result are read directly on the game thread (`sign_watch::direct`: not null, user space, aligned), as
      the game's update walks the same map every frame: build 24's first cut read them through `readable_now`, whose
      shared budget could refuse the host's walk (no verdicts, or "no sign" to a touch) and asked the OS about once a
      second (10-35 ms each). A walk that cannot finish answers "busy", never "no sign". (3) The host walks only while a
      build 24 guest asked in the last 75 s; the guest walks only with something to watch or add. (4) A mirror refusal
      is logged once per placement and reason, not once a load. (5) The host summons only a sign its own game shows
      now. (6) The touch search's view line calls the rule as its stub does (`0x1406F38C0` with ctx+0x21 and a null
      out pointer; landmark `SIGN_RULE_CORE_PROLOGUE`); the touch search's own pick shows as the `sign_summon: guest
      touch` line. (7) The guest deletes its copies on the first frame its lobby is not Client (the in-place leave
      switches the world two frames later at the earliest), one line each. (8) While the mirror's add runs, the summon
      hook skips the add-time summon (`0x1406FEDB0`'s two calls ignore the return, static) and returns 0, so a type
      that summons at once cannot add the host's NPC to the guest's party. (9) The host's ask runs out after 75 s
      without an ask; guests ask every 30 s. (10) The add and summon hooks follow either switch (documented); with the
      context unhooked the tick reads nothing. (11) Part A: a placement of the host's script that leaves the host's map
      is sent as `SIGN_GONE` "map" (one line a walk). (12) flag_sync's unknown-kind warning: at most 3 a kind.
      Tests: `npc_signs::tests::{a_sign_the_host_hides_is_not_summoned, the_ask_runs_out_unless_the_guest_asks_again,
      a_watched_sign_that_goes_is_named, a_refusal_is_logged_once_per_reason}`, `sign_watch::tests::
      {the_touch_searchs_rule_is_called_as_its_stub_calls_it, direct_reads_refuse_null_kernel_and_misaligned_addresses}`.
    - **How the placement reaches the guest (live logs, build 23).** The guest's boss-sign placed lines name caller rva
      `0x56e385` (its own 2003[25] handler) and event 90005780 slot 65535 at world type 1: the guest's own instance of
      90005780 runs the instruction (what starts it there, the host's event sync or its own condition, was not read).
    - **Not covered.** A second sign context call for player signs (r8 = 0) is not touched (decision 4: white signs are
      a separate item). The guest-local terms `0x14050ADD0` / `0x14050AD50`, the [rsp+0xE0] gate and SosDb+0x10 are
      not read (the view line names the context's own terms). Three players: every answer reaches both guests; a
      request's nonce is seeded per process (`next_nonce`), so a guest takes only its own answer.
    - **Proof from normal play.** At the next gold sign: the guest's `sign_view ... host shows y ... forced y` line, the
      owner's report that the guest saw it, and on a touch `sign_summon: request ... -> summoned` on the host and the
      NPC in both games.
    - **Merged into build 24 (2026-12-07).** `guest_npc_signs` 177, stamp `[defaults 2026-12-07q]`;
      `guest_npc_signs_ends_the_table` pins adjacency to `revive_full` and 177; the table's end, 184 entries and the
      stamp `[defaults 2026-12-07u]` are pinned by `parry_claim_watch_sits_after_smooth_enemy`. Progress kinds 57-61;
      the capped unknown-kind arm stays last in the dispatch, after the combat batch's 48-50.
    - **Build 24's touch was always "busy" (see item 149).** The call check read the module's own add hook; item 149
      checks the calls first and makes every byte check read through the mod's own hooks and patches.
136. **Logs that last the whole session, a smaller log, and fewer memory-query hitches (2026-12-07, built, NOT run in
    game; spec docs/plans/2026-12-07c/11-logs-that-last-and-fewer-hitches.md).**
    - **R1 (live logs, build 23's "top askers" lines).** Host 02:25: function.rs:250 (the `Known::check` shim, never
      budgeted) 157 asks 478 ms; objact_watch.rs:649 27 asks 286 ms (78 skipped by the count budget);
      door_watch.rs:1052 (`dump_event`, `readable_always`) 25 asks 274 ms; door_watch.rs:292 (`own_chr_type`,
      budgeted) 10 asks 134 ms; draw_watch.rs:197 97 asks 108 ms. Guest G1: door_watch.rs:932 and :959
      (`instruction_ids` / `current_index`, `readable_always`: decision callers) 24 asks 560 ms and 24 asks 388 ms;
      function.rs:250 70 asks 392 ms. Guest G4: door_watch.rs:959 27 asks 537 ms. So most of the OS time is spent by
      decision and `Known::check` callers, which are never budgeted: the time budget helps only in part. Build 23 never
      logged a slow ask's address or region, so whether they lie in a committed heap arena or a reserved/free range is
      not known; the new probe line answers it.
    - **R2 (static, existing reads).** The talk env is `CSEzStateTalkEnv` (item 119: +0x08 the TalkScript, +0x10 the
      ESD id); talk_sync's TalkScript reads hold the ESD id at +0x20 and its block at +0x58. The talk line's id: block
      = [env+0x08]+0x58, taken only when the pointer is an aligned user-space address inside memory the OS reported
      readable in the last second (`door_watch::readable_cached`, no OS question in the talk code) and [env+0x08]+0x20
      equals env+0x10 (`talk_script_id`); else the line says `block ?`. The env's own fields (+0x08, +0x10) are read
      unchecked like the hook's other env reads; no new address.
    - **R3 (static, the installed exe; listings kept out of the repo). No complete proof: the load-long cache is NOT
      built.** The exe imports VirtualAlloc, VirtualFree and HeapFree. The game's VirtualFree wrappers are reached only
      through a global table of function pointers, filled by code outside the exe's function table; no direct code
      reference to the table's free slots was found, so the callers that reach a release or decommit cannot be listed.
      Another VirtualFree runs from a CRT-like function, and one through an import jump stub in an uncovered region.
      Other modules in the process (Steam, the driver, the overlay) can also release memory. Under the stop rule the
      cache is dropped: the 1 s `REGION_TTL` stays, nothing weaker replaces it, and the install line says so
      (`door_watch: load-long region cache not built (...)`).
    - **R4 (the earlier plans' proof lines).** Spec 01's crash timing rests on probe pings #550/#720/#725/#1146 and
      spec 01's `PING_RING`; that ring is not in this build, so a ping's own line is still written for the first ping
      to a peer and whenever its result changes (only identical repeats are counted). Plan 2026-12-07b/04 used the
      presence and session-probe lines: the roster's change key keeps status, update type and block, and the EDGE
      lines are unchanged. Plan 2026-12-04/04's 30 vs 60 packets/s proof still shows: the stats' rate bands (0.5, 10,
      25, 45, 75 /s) separate them. The "net: messages" lines (per member and type every 2 s; combat plan 2026-12-07/01
      reads its per-2 s rates from them) and the side-channel lines are build 23's, not cut.
    - **R5 (flags, research only, no code).** 1041375002 and 1041385004 follow the flag numbering of m60_41_37 local
      5002 and m60_41_38 local 5004. Both are temporary flags (flag_sync's "temp flag ... off after the reset"),
      cleared at every world reset; the common enemy-death event 90005300 sets them again about 1.3 s after each reset,
      on the host and on guest G1 alike, so it is a re-sync both games agree on, not a one-sided kill. The enemy itself
      is not named: no flag table in the research folders lists it.
    - **Budgets (live switch `log_budgets`, index 158, on; off = build 23's caps and volume).** Talk questions: 400 a
      load (`TALK_LOAD_LINES`), 60 a talk script (ESD id and block) a load, a 30 s window after a talk command 128
      (`talk_sync::last_spawn_age`, only while 128's hook is installed) with its own 300, the session total a safety
      cap of 6000, counted apart from the 8000-line world-condition log (`talk_apart`; build 23 counted talk lines in
      both, so the raised talk total would have filled it), and a full condition log writes one cap line ("solo_rules:
      world conditions: line cap reached ..."; build 23 stopped silently); the kept lines carry the ESD id and block and
      are numbered `condition #t{n}`. Hook timing: 900 lines a load per kind (build 23's whole-session number; the
      spec's 150 would have lasted about 5 minutes of one long load) and a session safety cap of 6000 per kind (net_watch
      `hook_take_line`). SpEffect log: 1000 lines a load (build 23's whole-session number; the spec's 200 lasted about 3
      minutes at build 23's rate) and a session safety cap of 10,000 (stamina_watch, its own path only); at a new load the
      pairs start over after each pair with applies not yet in a line gets its count line ("... then a new load ...").
      Message trace: 3000 lines a trace window, the session safety cap 60,000. Each cap writes one line naming its
      scope (`door_watch::take_load_line`: "{what}: {max} lines in load L{n}; nothing more of this kind until the next
      load"; the safety caps "... (whole session): line cap reached ...").
    - **Volume (same switch).** net_trace: messages to this game's own Steam id are counted, not traced; message 0x26
      counted per window; one summary line a window ("net_trace: window {n}: {k} messages to this game itself (not
      traced, {b} B); 0x26 x{c} ({bytes} bytes) per member [..]; {o} lines over the window's 3000"). net_watch: the
      stats on a changed shape (rate and gap bands, link state) or every 30 s. presence_probe: the roster on change or
      every 30 s. session_probe: the "SYN SUPPRESSED" line once per process, then counted; a probe ping's own line only
      for the first ping to a peer or a changed result; the counts are kept per peer and join that peer's net_watch line
      (" | probe pings since the last line: ..."). door_watch's instruction dumps are unchanged (already once per id;
      scripts 0 and 50 per block).
    - **Memory queries (live switch `os_query_budget`, index 159, on; off = build 23's 1 s cache and count budget).** A
      frame (from one start of the session-actions frame, `door_watch::frame_begin`, to the next, so a 280-470 ms frame
      keeps one budget and the modules before door_watch count in their own frame; 33 ms time slots only after 1 s with
      no frame start) stops budgeted asks once 2 ms
      of OS asks were spent (`FRAME_OS_BUDGET_US`; the ask that crosses it still costs its time), together with the
      0.5 s count budget; decision callers (`readable_always`, `Known::check`) always ask. Every 10 s a probe line
      names the slowest ask (file:line, address, region base, size, type, state) and the asks the frame budget skipped
      (written whatever the switch, capped at 1500 lines). net_watch's slow-frame note now reads "ours (module ticks and
      hooks) ... module ticks, hooks, OS queries" with their own labels (decision 4, under `log_budgets`).
    - **Switches.** `log_budgets` 158 and `os_query_budget` 159, on, stamp `[defaults 2026-12-07h]`, 160 entries; the
      table's end pin moved from `rejoin_retry_ends_the_table` to `os_query_budget_ends_the_table`. The spec's
      indices 178/179 and stamp `r` assume the whole batch; merging renumbers.
    - **Mixed builds.** No wire change.
    - **Tests.** `solo_rules::script_watch_tests`: talk_budget_per_load_and_per_script, the_128_window_has_its_own_
      allowance; `solo_rules::live_default_tests::os_query_budget_ends_the_table`; `net_trace::tests`: self_messages_
      are_counted_not_traced, message_0x26_counted_per_window, window_budget; `door_watch::tests`: frame_time_budget_
      reads_none_after_2_ms, decision_callers_are_never_budgeted, without_the_proof_the_ttl_stays_1_s, the_slowest_
      query_line_names_the_region, a_load_cap_starts_over_at_each_load; `net_watch::tests`: stats_only_on_change_or_
      30_s, ours_adds_the_hooks_with_their_own_label; `session_probe::tests`: only_a_changed_probe_ping_gets_its_own_
      line, heartbeat_counts_are_kept_per_peer; `features::presence_probe::tests::the_roster_is_written_on_change_or_
      every_30_s`; `stamina_watch::tests::a_new_load_starts_the_effect_pairs_over`; `solo_rules::script_watch_tests`:
      talk_lines_do_not_fill_the_condition_log, a_talk_script_pointer_is_followed_only_when_plausible.
    - **Review fixes (2026-12-07, same copy, NOT run in game).** Talk lines counted apart from the condition log, and its
      cap line; the "net: messages" 2 s lines restored (the first build wrote them only on a change of their types or
      every 30 s, which the spec never asked for); the frame budget's frame begins at the session-actions frame and
      only a 1 s stall falls back to slots (a 100 ms limit gave a long frame a fresh 2 ms every 33 ms); the SpEffect pairs
      flush their pending counts at a load; hook timing and SpEffect per-load caps at build 23's whole-session numbers with
      session safety caps; the probe ping counts per peer; the TalkScript read only inside memory the OS reported
      readable in the last second. Rejected: none of the findings.
    - **Next run (normal play, 45 min or more).** No session-wide cap line before the end for talk questions, hook
      timing, SpEffects, the world conditions or the trace; the host log under about 5 MB; the slowest-query line's
      skipped count above 0 at joins and loads, and its region words say where the slow asks land. The spec's "OS-query
      time at most 2 ms plus one ask per frame" holds for the budgeted callers only: R1 found most of the OS time spent by
      the decision callers (`readable_always`: door_watch's `instruction_ids` / `current_index`, `dump_event`) and
      `Known::check`, which are never budgeted, so a guest's slow-frame lines can still show 20-40 ms of OS queries; the
      next session should show (a) the budgeted callers' asks stopping at the frame's 2 ms (the skipped count), and (b)
      in the slowest-query line which caller and region the remaining slow asks come from, which decides the next fix.
      Not run in game.
    - **Merged into build 24 (2026-12-07).** `log_budgets` 178 and `os_query_budget` 179, stamp `[defaults
      2026-12-07r]`; `os_query_budget_ends_the_table` pins adjacency to `guest_npc_signs` and 179; the table's end, 184
      entries and the stamp `[defaults 2026-12-07u]` are pinned by `parry_claim_watch_sits_after_smooth_enemy`. The
      combat probes' message lines use combat_watch's own budget (outside the `net_watch` gate), so the trace window
      budget here needed no tie-in.
    - **Cross review of build 24 (2026-12-07, static and unit tests only).** It did need one: net_trace's `detail_open()`
      (combat_message's "the trace logs this message itself") compared with build 23's `DETAIL_MAX` 40,000 and ignored
      the window's 3000, so past 40,000 trace lines a combat message was written twice, and in a window past its 3000
      not at all. It now uses `detail_max()` and, with `log_budgets`, the window's own lines (pure `trace_takes`). Test
      `net_trace::tests::the_trace_takes_a_combat_message_only_under_the_same_limits_as_its_lines`. Two per-session
      budgets became per load / per arm under safety caps: the grace gate lines (item 130) and the fog lines (item 127).
137. **Combat probes: who decided each hit and parry, what each hit sent, how late the guest's enemies are (log only;
    2026-12-07, built, NOT run in game; spec docs/plans/2026-12-07/01-combat-probes.md; live switch `combat_watch`,
    index 158 in this tree, on; stamp `[defaults 2026-12-07h]`).**
    - **Research 1, the damage module's owner (static).** The owning character sits at the damage module's +0x8, right
      after its vtable, as in the SDK's other modules (the game's own owner getter reads exactly that field). The
      damage module is the ChrIns module container's +0x98 (index 19); the ride module is +0xE8, the super armor
      module +0x40 (public in the SDK, `sa_durability` at +0x10).
    - **Research 2, is the attacker a character (static, RTTI).** The classes with a ChrIns vtable at offset 0 are
      ChrIns `0x142A330D8`, EnemyIns `0x142A49090`, ReplayEnemyIns `0x142A4DD48`, ReplayGhostIns `0x142A4E558`,
      PlayerIns `0x142A81CB0` and CSHamariSimulateChrIns `0x142BF8B90`; the game's "is a character" virtual returns 1
      for all six. The hook reads rdx as a character only when its first quadword is one of them (`class_of`), else
      "not a character" (bullets, assets) and no table cell (the game itself takes its non-table path then).
      check-source names each as an RTTI vtable.
    - **The categories are fully readable (static).** The game's classifier `0x14044A7F0`: no character 0; this
      game's main player (WorldChrMan +0x1E508) 1; a player class whose PlayerGameData event id (+0x580, then +0x8)
      is 1..9997 and which is not the main player 2; a player class with an event id 10,000,000..10,000,039 3 or 4 by
      "runs here"; any other character 5 or 6 by "runs here". So 3/4 is told from 5/6 by reads, and the spec's `~`
      mark is needed only when "runs here" itself is unknown (the line then adds the side's raw `network_authority`
      +0x1E4 and `net_chr_sync_flags` +0x1C9).
    - **The table (research 6, static).** Victim x 7 + attacker, u32 cells, in `0x142A3B3F0`, or `0x142A3B4C0` when
      the damage struct's byte +0x11C is not zero; both are in .rdata (read-only), read at run time, never copied.
      In our words: the row "victim = this game's main player" is 1 for every attacker (apply here, send nothing);
      2 applies here and tells the block's owner (0x15) and everyone (0x57); 3 applies here and sends the full record
      0x0F to all (no send when the struct's +0x267 bit 4 is set); 4 asks a virtual of the damage module (+0xA8); 0
      goes to a separate path. The value is printed as read, whatever it is.
    - **Research 3, the player hit function (static).** The player damage module's slot 7 `0x14044D130` applies by
      itself only when the struct's +0x115 bit 1 is set AND the victim is this game's main player (network flag 0)
      or a category-2 player (flag 1); every other hit goes on into `0x140445650` with the same stack pointer. So a
      second log-only entry hook at `0x14044D130` (15 bytes, no relative operand) records only those two cases;
      the rest are seen once, at `0x140445650` (20 bytes: seven pushes and the frame pointer's set-up, no relative
      operand).
    - **Research 4, the call sites (static).** Slot 7 is called by a 3-byte call through the vtable at +0x38 from: the parry
      block (return `0x14044B565`), the defender's `force_parry_mode` block (`0x14044B32A`; the struct is a local with
      kind +0x34 = 0x40), the hit test's normal hit (`0x14044B3C9`), a parry counter (`0x14044B409`; the hit test sets
      +0x25E/+0x25F = 0x0101 for a kind below 0x40 when the victim's guard test passes and the attacker's virtual
      +0x68 agrees, so slot 7 goes straight to the apply), and a nested call inside slot 7 itself (`0x140445AF8`, on
      a linked character's damage module found by handle), which the per-thread stack keeps apart from the outer
      hit. check-source checks each return address follows such a call (`HIT_SITE_RVAS`).
    - **Research 5, "runs here" as reads (static).** `0x1403F4060`, in order: (1) not in a session -> yes (in a
      session: CSSessionManager +0xC is 3, or 6 with GameMan's byte +0xBCA set); (2) a ridden mount whose ride state
      (ride module +0x10, then +0x50, through the 9-entry table `0x142A3F520`) is 2 follows its rider (a call:
      reported unknown); (3) the main player -> yes; (4) the main player's own handle (PlayerGameData +0x950; with
      its low word -1, a character whose handle's low word is -1) -> yes; (5) ChrIns +0x53B bit 4 -> yes; (6) the
      NetChrSync entry: the p2p handle at +0x70 (second word -1 -> no); its set number (second word >> 11, low byte)
      equal to the local set number + 3 -> yes; else the set's sync object (WorldChrMan +0x1E5E0, count +0x8,
      entries +0x10) -> its character set (+0x8) -> the set's index of the character -> bit 1 of the flag word
      (+0x18, count +0x10) at that index. The index needs no call: for a plain ChrSet (`0x142A43348`) it is the index
      bits masked with the run-time mask at `0x143B3A940` (used only when the masks at `0x143B3A938..0x143B3A940`
      leave the index bits apart); for an OpenFieldChrSet (`0x142A4D620`) a bounded scan of its sorted table (at
      +0x5E48 aligned, count +0x5E48+0x5DC8) for the one entry of kind 1 with the handle's first word and index bits.
      Anything else -> unknown (then the raw `network_authority` / `net_chr_sync_flags`; bit 0 of the flag word is
      "ready", bit 1 "this game has authority", matching the older note). PORT item 129 (the fix batch's spec 04 R3)
      is not in this tree; this chart does not depend on it.
    - **Research 7, synchronous sends (static).** 0x0F (`0x140CA1A80`, 0x140 bytes) and 0x15 (`0x140CA3D10`) go
      through the to-all helper `0x140CB2450` into the per-member send `0x140CB2130` on the calling thread; 0x1C
      (`0x140CA0060`) and 0x57 (`0x140CA1AE0`, from slot 7's end) the same. Nothing is queued, so a hit's sends are
      attributed to the hit, by thread and stack pointer.
    - **Research 8, the 0x04 walk (static; reader `0x1404E2A70`, record writer `0x140CA9800`).** A record count byte
      (at least 1, at most a cap the reader keeps), then per record a network handle as u32, u16, u8 (the second
      word is (u16 << 3) | u8), 12 bytes (8 packed position and rotation bytes and a u32 whose low 16 bits are a
      signed short), and 16 bytes more when that short is not negative: 19 or 35 bytes. The handle is compared with
      ChrIns +0x70. The walk is certain; a walk that does not end exactly at the length is dropped (one warn line a
      session).
    - **Research 9, 0x46 (static, writer `0x140CA9600`).** A behaviour-sync record: a count byte and variable-length
      integers, a count byte and u16s, a count byte and 8-byte entries, a u32, a byte, 16 bytes, a flag byte and 8
      optional bytes, a u32. Whether it carries an animation id and a time is not settled; nothing depends on it.
    - **Research 10, the latch (static).** The action-flag module's +0x214 is not charted by the pinned SDK (an
      unnamed field; `action_flags` is elsewhere); read raw, bit 4. The parry block sets it after the slot-7 call, so
      the P1 line's "latch before" is expected to read 0; a 1 would mean a second parry of the same touch.
    - **Research 11, threads (log lines).** Once each `combat_watch: thread {hit hook|gate_read|send hook|tick} =
      {id}` (the TEB's id, read without a call), and every 60 s `combat_watch: {n} hook calls off the tick thread`
      and `combat_watch: {n} hits lost (the book busy or full)` when not zero. Until a run answers it, every state
      shared with the tick is an atomic or a `try_lock`.
    - **Research 12, guard recoil and stance breaks (static, one level; partly inferred).** The attacker-side on-hit
      callback (slot +0x60: `0x140445480` for characters, `0x14044CF70` for players; +0x68 `0x140444BC0` /
      `0x14044CD80`) runs on the game that ran the hit test and calls none of the session senders: a guard recoil
      against an enemy copy is that game's own, and the owner's real enemy reacts from its own hit test (the
      parry's shape; inferred). A stance break follows the owner's poise, which reaches it in 0x0F / 0x57; the
      critical after it is a throw (0x12) started by the thrower's game. Reads for P7: the super armor's durability
      crossing from above 0 to 0 or below = a stance break. Guard recoil and deflect ids are not charted: P2's parry
      counter and kind, and P3's 0x1C, stand in.
    - **Built (combat_watch.rs, unseamless_core::combat, net_trace.rs, partner_motion.rs, motion.rs).** Two log-only
      jmp-back hooks (installed unless the switch file says `combat_watch = off` at start); the hook reads victim,
      attacker, categories, "runs here", the table cell, the struct's +0x34 / +0x11C / +0x25E and `[rsp]`, opens a
      hit on its thread's stack; net_trace's send hook appends each send's type; `tick()` writes the lines at the
      frame's end, in a session only. Line budgets: parries 20/s and 300 a scope, hits (and stance breaks) and
      messages 20/s and 3000, enemy lines 20/s and 400; a scope is a boss fight or a load; a session safety cap of
      ten scopes' worth. HP lines (`EventKind::Hp`): 8 a second and 1000 a session of their own.
    - **Line formats.** `combat: parry {t} ms ({clock}) — {parrier} parried {parried} ({a copy|runs here}), its anim
      {id} ({e} ms in), parrier anim {id}, latch {0|1}[, the defender's force parry]; sent {..}`; `combat: hit {t} ms
      ({clock}) — {victim} by {attacker}: table {v}[~] ({vc}/{ac})[, second table][, parry counter|, nested][, parry
      bytes set][, kind {k:#x}]; sent {0x0f 0x1c|nothing}` (a side: `own player`, `player {handle} (..)`, `enemy
      {handle} (runs here|copy|runs ?)`, `not a character`; the player function's own cases read `the player hit
      function's own apply (flag {0|1}), no table`); `combat: msg {t} ms ({clock}) {sent|read} {type} {len} B
      {to|from} {peer tag} [{16 bytes}]`; `combat: enemy {h} anim {id} {t} ms ({clock}) ({e} ms in at first sight,
      {copy|runs here|runs ?})`; `combat:
      enemy {h} 0x04 every {p50} ms (max {max}, {n} records), update mode {m}, {copy|runs here}`; `combat: this game
      runs {n} of {m} characters within 30 m of a player ({u} unknown); bosses {h} {here|elsewhere|?}`; `combat:
      enemy {h} now runs {here|elsewhere}`; `combat: enemy {h} stance break {t} ms ({clock}) ({..}), anim {id}`;
      `net: event {t} ms ({clock}) — {own|partner|boss|enemy {h}} hp -{n}`; cap lines `combat: {parry|hit|message|
      enemy} lines: cap reached ({n}); nothing more this {fight|load|session}`.
    - **Tests.** `unseamless_core::combat::tests` (8: the hit stack, categories, the combat set, the line budget, in
      combat, gaps, the sync walk, set indexes), `motion::tests::hp_lines_have_their_own_allowance`,
      `an_hp_line_in_a_fight_has_its_own_allowance`; `combat_watch::tests` (6); `net_trace::tests::
      trace_types_are_not_noisy_types`, `a_walk_that_does_not_end_at_the_length_is_dropped`;
      `solo_rules::live_default_tests::combat_watch_sits_after_os_query_budget` (named `..._after_rejoin_retry` in the copy),
      `combat_watch_off_at_start_reads_only_an_explicit_off`.
    - **Review fixes (2026-12-07, static and unit tests, NOT run in game).** (1) Only the hit lines need the hook: the
      per-frame part (the fight, the combat window, scope resets, the census, the bosses' 5 s lines and stance breaks,
      the 0x04 gaps, P3, P6) runs on `combat_watch` alone, so a prologue mismatch loses only P1/P2. (2) P4's animation
      line carries the shared clock and is written for combat-set enemies on both games (copy and owner), so the lag
      can be read; the animation an enemy is already in when first watched gets no line. (3) A hit with a player opens
      the combat window in the hook itself (an atomic), and a sent or read hit record (0x0F, 0x15) opens it in
      net_trace, so the first hit of a field fight is traced on both games. (4) A hit's "sent" lists only its own types
      (0x0F, 0x15, 0x57, 0x1C); any other send seen while it is open is listed apart (`(other sends while open: ..)`),
      and a hit closes as soon as its entry's return-address slot no longer holds its return address (checked on the
      hit's own thread only, whose stack is live). (5) Every parry gets its P1 line, before P2's player / watched filter.
      (6) The tick never takes P3's budget with a blocking lock: a reset or new scope it cannot make at once waits in an
      atomic for the next holder (a reset is never downgraded), and `message_line` writes its line after letting the
      budget go. (7) With `combat_watch` off the players' HP lines are build 23's plain kind again. (8) The bosses' and
      combat-set enemies' HP lines have a second budget of their own (8 a second, 1000 a session, cap line `net: event
      boss and enemy HP lines: ..`), so they never use up the players' HP lines; the merge with the fix batch's spec 04
      puts them under its `FightHp`. Tests: `combat::tests::a_hit_whose_return_slot_changed_closes_with_the_hits_inside_it`;
      `combat_watch::tests::every_parry_is_a_p1_line_before_the_hit_filter`, `a_hit_lists_only_its_own_types_as_sent`,
      `the_combat_window_keeps_the_newest_hit`, `an_animation_start_line_has_the_shared_clock_and_the_owner`,
      `a_budget_change_never_waits_and_is_made_by_the_next_holder`; `partner_motion::tests::
      hp_lines_use_build_23s_kind_with_combat_watch_off_and_enemy_lines_have_their_own_budget`. Still open: the thread
      answers (research 11), guard recoil and deflect ids (research 12), the tie-ins to specs 04 / 05 and the fix batch's
      spec 11 window budget (absent from this tree; the merge), `FightHp` (the merge).
    - **Next run.** Normal play, nothing toggled: the spec's One-Run Proof. Not run in game.
    - **Merged into build 24 (2026-12-07).** `combat_watch` 180, stamp `[defaults 2026-12-07s]`; test
      `combat_watch_sits_after_os_query_budget` (adjacency to `os_query_budget`, 180); the table's end, 184 entries and
      the stamp `[defaults 2026-12-07u]` are pinned by `parry_claim_watch_sits_after_smooth_enemy`.
      `motion::hp_kind(true)` returns the fix batch's `EventKind::FightHp` (per-fight caps; `Hp` keeps its own 8 a
      second and 1000 a session outside fights), the enemy HP budget starts a new fight with the players'; the two
      copies' `combat.rs` became one file (one `LineBudget`); `HOOK_SLOTS` is 9 (`CombatHit` and `EnemyTimer`). The P1
      parry branch hands every parry to `claim_watch::on_parry` and every hit an enemy lands to `claim_watch::on_hit`
      (item 140); `hooked()` and `runs_here_now(chr)` added for it.
    - **Cross review of build 24 (2026-12-07, static and unit tests only).** The tick's fight and boss handles come from
      `boss_watch::fight_bosses()` (item 129's latch), so a dead or held host keeps the fight's scope and logs the boss
      as a boss. The `detail_open()` seam with item 136 is fixed there. The hooks stay installed on `combat_watch` alone;
      the "not hooked (combat_watch off at start)" line now adds that parry claim logging rides on these hooks.
138. **Combat capabilities: each game says what it can do, no trials and no rows (2026-12-07, built, NOT run in game;
    spec docs/plans/2026-12-07/02-combat-capabilities.md).**
    - **The hello.** Progress kind 48 (`combat_caps::KIND_COMBAT_HELLO`), id = the mask, words `combat1 {mask}` (no
      player name: a build 21-23 game prints the words in its one `unknown progress kind 48` warn per message and
      ignores the word). Bits (`unseamless_core::combat::caps`): 1 `FAST_ENEMY` (spec 03: `fast_enemy_sync` on, its
      timer hook in, and a receiving side proven smooth: the floor, or the other path spec 03's research 4 proved;
      never neither), 2 `ENEMY_FLOOR` (`smooth_enemy` on and built), 4 `CLAIM_LOG` (`parry_claim_watch` on and spec
      01's hit hook in), 8 `PARRY_APPLY` (`parry_claims` on, the hit hook, the claim receiver and the apply point in,
      and no `not in the apply task` refusal this session). `combat::own_caps(Offers)` decides the mask;
      `combat_caps::offers()` fills `Offers` (each of specs 01, 03-05 fills its own fields). Bits a later build adds
      are dropped on reading.
    - **Schedule (`combat::HelloClock`).** At the session's first frame in the world, then every 10 s while a roster
      member is unheard, every 60 s while every member is heard, every 5 minutes to a member that left 3 hellos
      unanswered (one line names it); the interval is the quickest any member needs, so a heard member always keeps its
      60 s. A new or changed hello (none fresh before, or another mask) is answered at once (the answer goes out within
      250 ms; the exchange ends after one answer each way). Counts are per member: hearing a member starts its count
      again, a session start or a roster change starts every count again. A mask of 0 sends nothing (exactly build
      23); a mask that drops to 0 after this session offered something is said once (`combat1 0`), so the other games
      drop the bits at once.
    - **Rules.** A hello counts for 90 s after it was heard (`HELLO_FRESH_MS`). Every game (`combat::every_game`,
      `combat_caps::fast_enemy_ok()`, spec 03): this game's own mask has the bit and every other roster member has a
      fresh hello with it; otherwise the first reason in the roster's order (`OwnOff`, `NoOtherPlayer`, `Unheard`,
      `Lacks`). A pair (`combat::pair`, `combat_caps::claim_log_peer()` / `parry_apply_peer()`, specs 04-05): this game's
      mask and that peer's fresh hello both have the bit; the peer named is the first roster member that holds it.
    - **Session.** As build 22's B3 events read it: the lobby Host or Client; the roster read only in the world
      (protocol 6); in the world with nobody else, or out of the lobby, = over: every atomic off at once and every hello
      forgotten. A load inside the session keeps everything and goes on with the last roster (nothing pauses here; spec
      03 pauses on loads, spec 05 refuses on its own load).
    - **Research 1 (static, our code).** `net_watch::other_members()` (now `pub(crate)`, nothing else changed) reads the
      SDK's `CSSessionManager` singleton through `sdk::with_instance` (a null instance gives an empty list) and walks its
      player list (at most the session's 2-6 entries), keeping the Steam ids of the non-local players. It is not read
      only when a load word expires (the spec's premise): build 22's clock ping (`clock_tick`, at most once a second)
      and build 23's unread guard (`unread_guard_tick`, every 500 ms) already read it, both from `net_watch::tick` on the
      game thread in `module_ticks`. `combat_caps::tick()` runs in the same list (game thread) and reads it at most once a
      second, in the world only.
    - **Research 2 (static, our code and both plans).** Kind 48 is free: build 23's kinds are 2-37, 40 and 44-47; the
      fix batch takes 51-61 and reserves 48-50 for the combat plan. Build 23's dispatch (`flag_sync::apply`) reaches its
      `unknown progress kind` arm for 48 (no early filter takes it: the Melina, story and misfiled filters test story
      kinds only), one warn per message (the peer's sequence gate drops the 4 resends).
    - **Research 3 (static, our code).** A progress word's sender is the side channel's transport id: steam.rs takes it
      from the received message's `SteamNetworkingIdentity` (its Steam id), `Peer::handle` keeps it as
      `ProgressEvent.from` (linked peers only); the roster's ids are the session manager's `base.steam_id`. Both are the
      64-bit Steam id; build 22's clock ping already matches its pongs' senders against `other_members()` the same way.
      Spec 05's sender check can use the same id.
    - **Log lines (capped at 400 a session, each written on a change only).** `combat_caps: hello sent (can: ...)`,
      `combat_caps: {tag} can: ...`, `combat_caps: {tag} has not answered 3 hellos - asking every 5 minutes (an older
      build?)`, `combat_caps: fast enemy sync on (every game can)` / `off (this game cannot | no other player | {tag} not
      heard | {tag} cannot)`, `combat_caps: parry claims with {tag} on (both can)` / `off (this game cannot | {tag}
      cannot | not heard)` and the same for claim logging, `combat_caps: boss fight started: fast enemy sync {on|off},
      parry claims with {tag|nobody}, claim logging with {tag|nobody}`, `combat_caps: session over - fast enemy sync and
      parry claims off`.
    - **Wiring.** `combat_caps.rs` (new, `mod` in lib.rs), its `tick()` last in `features/session_actions.rs`
      `module_ticks`; the dispatch arm for 48 in `flag_sync::apply` before the unknown arm. No live switch of its own (the
      hello carries only what switches 03-05 allow), no `SessionAction`, no wire version change, no overlay change, no
      hook, no game call. With specs 01 and 03-05 not built in the copy this was built in, the mask is 0 and nothing is
      sent: exactly build 23.
    - **Tests.** `unseamless_core::combat::tests`: every_game_needs_each_roster_member_and_this_game, a_stale_hello_no_
      longer_counts, a_third_player_without_a_hello_turns_every_game_off_but_leaves_the_pair, a_pair_needs_the_bit_on_
      both_sides, hello_words_round_trip_and_reject_junk, a_new_or_changed_hello_is_answered_at_once_and_resets_the_
      quiet_count, the_hello_clock_slows_after_three_silent_tries_and_restarts_at_a_roster_change, a_mask_of_zero_sends_
      no_hello, the_own_mask_offers_only_what_its_switches_and_hooks_allow; `combat_caps::tests`: the_phase_follows_the_
      lobby_the_world_and_the_roster, a_roster_change_is_a_change_of_players_not_of_order, claims_go_to_the_first_roster_
      member_both_can_with, the_log_words_name_the_reason, the_hello_kind_is_new, nothing_built_yet_offers_nothing.
    - **Review fix (2026-12-07, static, NOT run in game): a slow join no longer reads as an older build.** A hello
      counts against a roster member only while that member's game is in the world as this game sees it
      (`combat_caps::in_world`, read with the roster at most once a second through `show_players::copy_views()`): its
      copy is in this game's player set and drawn, or in the session's in-area warp fade list, or has been here 60 s
      (`HIDDEN_IN_WORLD_MS`, for a copy left invisible). A co-op copy is created hidden and drawn by its own game's "in
      the world" event, so a guest in its join load is not counted (hellos still go out every 10 s); during this game's
      own load nobody is counted. The quiet line is written by `HelloClock::newly_quiet` once the third counted hello has
      gone unanswered for its 10 s window (once per episode), no longer as the third hello goes out. Tests
      `combat::tests::a_member_still_loading_is_not_counted_and_is_named_quiet_only_after_its_third_answer_window`,
      `combat_caps::tests::a_member_is_in_the_world_once_its_copy_is_drawn_fading_or_here_a_minute`.
    - **Next run (normal play, nothing toggled).** Within a second of the session's start both logs carry `hello sent`
      and `{tag} can: ...`; `fast enemy sync on (every game can)` and `parry claims with {tag} on (both can)` follow on
      both games where specs 03-05 are built; each boss start logs what runs. Disproven by no hello heard within 10 s
      while both games are in the session, or a roster member named that is not in the session. Not run in game.
    - **Merged into build 24 (2026-12-07).** Unchanged numbers (progress kind 48); the hello's `hit_hook` is now filled:
      `combat_watch::hooked()` and `combat_watch` on.
139. **Fast enemy sync: each game sends the positions of the enemies it runs every frame, and enemy copies get the
    chase floor (2026-12-07, built, NOT run in game; spec docs/plans/2026-12-07/03-fast-enemy-sync.md, design C).**
    - **Research 1, the hook site (static, 2.7.2.0).** `0x140CB1360` is a 19-byte leaf with no function-table entry: a
      load of the session manager's +0x1CC (8 bytes), a compare with the 0.067 constant at `0x142B9F820` (7 bytes, a
      rip-relative operand), set-if-above-or-equal, return. The hook moves the first 15 bytes (`TIMER_PROLOGUE`, the
      load and the compare). A whole-image scan finds no jump or call landing inside them; the image calls the function
      from exactly two sites: the player sync (PadManipulator `0x1403D99F0`, the call at `0x1403D9ACC`) and the 0x04
      sender (`0x1404E2CF0`, the call at `0x1404E2DDD`, return `0x1404E2DE2`). ilhook 2.3.0 relocates the moved compare
      correctly in both of its modes (within 2 GB iced's block encoder rewrites the rip-relative displacement; beyond
      it `relocate_ip_rel_memory_inst` loads the absolute address into a scratch register). Neither caller reads xmm0
      after the call (ilhook's `Retn` stub restores the entry xmm0 anyway), so answering without the original is safe.
    - **Research 2, a running pass (answered, re-checked).** At `0x1404E2DE2` the result is tested; a "due" answer
      starts a pass only while the pass flag +0x13DC is clear (it then zeroes the cursor +0x13D4 and sets the flag); the
      flag is cleared when the walk ends. A running pass is never restarted, so no hook on the sender's entry.
    - **Research 3, the timer field (answered, re-checked).** The sender never writes +0x1CC; only the session
      manager's update `0x140CB7EB0` resets it. Forced answers cannot move the player sync's fire times.
    - **Research 4, the receiving side (the gate): another path with the same rule; the floor is the way.** Enemy copies
      do not use the player chase (`0x1403D6940` / `0x1403D62B0`). The 0x04 reader `0x1404E2A70` drains every queued
      type-4 message and writes each 0x38-byte record into a per-character latest-value slot of the set-sync object
      (`[obj+0x20] + index * 0x38`, a flag word with bit 0 "new" at `[obj+0x38] + index * 2`). The take `0x1404DF2C0`
      (through `0x14050AFA0`, WorldChrMan+0x1E5E0) is called only by NetAIManipulator (vtable `0x142A2F868`): its update
      `0x1403D3B10` (slot +0x50) and slot +0x100 `0x1403D37E0`. The SDK's EnemyIns holds `com_manipulator`,
      `net_ai_manipulator` and `ride_manipulator`: enemy copies run NetAIManipulator. Its update, for a character this
      game does not run (ChrIns+0x414 neither 1 nor 2), takes the record and applies it (`0x1403D4730`, its only caller
      `0x1403D3D4D`, return `0x1403D3D52`), then zeroes +0x104; it moves by the velocity +0xE0 x dt and stops at the
      target, or jumps to the target when the flag +0x100 is set (tested at `0x1403D4056`, cleared after the jump); the
      turn works the same way (+0xF0, flag +0x101, applier `0x1403CDC20`); at the end +0x104 += dt. The apply: velocity
      = error / (1.1 x t) with t = +0x104 (the time since the last record; constant 1.1 at `0x142A2FA88`), and the jump
      (the flag's only setter) when the implied speed is over the character's own cap +0xA0 (set at creation from a
      param; 0 if none), when t <= 0, or when t > 2 s; the turn rate = delta / t, a snap over pi/2. +0x104 is read only
      in the apply and written only by the constructor, the reset after the apply and the accumulation. So it is the
      player chase's rule (slack 1.1 instead of 1.05): at 60 records a second t is one frame and the copy jerks as build
      21's players did; the same two-frame floor makes it smooth (model below). Update modes (the SDK's omission enum:
      -2 no update, 0, 1, 5, 20, 30): a mode N > 0 updates every Nth frame with ChrIns+0xB0 = N x the frame time (the
      gate at `0x14051185A`, `0x140414820`); the character steps read +0xB0 as their dt (the manipulator getting it is
      inferred), so at N >= 2 t is already N frames and the floor is needed only at modes 0 and 1.
    - **Research 4's gate (review 2026-12-07; LEFT OPEN for the plan owner).** The spec's gate had two outcomes (the
      player chase, or another path smooth without a floor); this is a third (another path with the same rule, smooth
      only with a floor), built without a plan check. The plan owner ratifies it as an amendment of the gate before the
      merge, or the stop rule applies (no timer hook, `FAST_ENEMY` never offered, no switches). Slot +0x100
      (`0x1403D37E0`, read for the review, static): it takes the latest record through the same take (which clears the
      record's "new" bit: a record is used by one of the two, never both), decodes position and turn into +0xC0 / +0xD0,
      sets +0x1DC and hands them to two ChrIns calls (inferred: a direct placement); it neither reads nor writes +0x104
      nor the flag +0x100, so the floor cannot change it. Its caller (a virtual call) and rate are not known.
    - **The model (`unseamless_core::motion::model::run_with`, `Chase::enemy`).** At 2-6 m/s under a 12 or 20 m/s cap:
      the game's own 12 a second gives a step spread (cv) of 0.36-0.43 with about 150 ms of lag; 60 a second without the
      floor 0.50-0.59 with 600-800 short frames in 60 s; with the floor 0.17-0.24, no snap, about 60 ms less lag than 12
      a second. With a cap near the enemy's speed (6-8 m/s) both rates snap, and the floored 60 a second is still
      smoother than 12. The floor never acts at 12 a second (t = 83 ms).
    - **Research 5, the dirty bit.** ComManipulator (slot +0x68, `0x1403CEC10`) fills its own record and sets bit 0x2
      (through `0x14050B050` -> `0x1404DF400`) whenever the "runs here" test `0x1403F4350` holds, with no change test:
      every update. The sender sends only records with the bit and clears it. So a forced pass every frame sends every
      enemy this game runs every frame (or every ceil(n / L) frames, below).
    - **Research 6, the sender's object.** `[WorldChrMan+0x1E5E0]` (`0x140511381` -> `0x1404DF940` -> the sender, and
      the reader): +0x13E0 the per-call limit, +0x638 the set count, +0x640 + i * 16 the sets, +0x13D4 / +0x13D8 /
      +0x13DC cursor, character index, pass flag, +0x1290 the message buffer (its first byte = the records in it). At
      the timer hook rbx is the sender's rbx (callee-saved): the hook reads the limit and the pass flag there, no hook
      on the sender. Send-to-all `0x140CB2450` calls the per-member send `0x140CB2130` for every member
      ([mgr+0x78..+0x80), stride 0x100).
    - **Research 7, a loading game's queue.** The per-member read's type table (`0x140CB10D0` / `0x140CB110C`) refuses
      type 4 outside protocol 6, so a loading game's 0x04 messages wait queued in the network library's pool (about 2048
      chunks, the unread guard's note) and the reader takes the latest per character after the load. The queue does grow
      during a load: the pause and its 2 s tail are needed.
    - **The hook (`enemy_sync.rs`, new).** A forwarding `Retn` hook on `0x140CB1360` (`TIMER_OFFSET`, 15-byte
      `TIMER_PROLOGUE`): from the sender's site (`[rsp]` = `SENDER_RETURN_OFFSET`) and while
      `combat::enemy_sync_due(every game ok, load near, from sender)` holds it returns 1 without the game; every other
      call goes to the original with the four registers (RETN_ARITY row `enemy_sync: the enemy sync timer check`, 4,
      1). +0x1CC and the constant are never written. "Every game ok" = `fast_enemy_sync` on and
      `combat_caps::fast_enemy_ok()` (spec 02: every roster member's fresh hello offers `FAST_ENEMY`). "Load near" =
      this game's own load (`join_speed::loading()` or `in_load()`, or in the lobby but not at protocol 6), another
      player's load word until its "finished" word or goodbye (`net_watch::held_loads()`, a second map the 30 s expiry
      of the period hold never touches; enemy_sync's own safety expiry `HELD_LOAD_MAX_MS` 120 s; roster members only),
      or a roster member whose game is not in the world here (`combat_caps::first_not_here()`: a join load sends no
      load word), and 2 s after any (`combat::load_near`, `LOAD_TAIL_MS`; review 2026-12-07). combat_caps also forgets
      the hello of a member that left the roster (`Hellos::forget`), so one back within 90 s is unheard until it says
      hello again. Installed in `solo_rules::install` after net_trace's, only when `fast_enemy_sync` is not off in
      the switch file at start (`fast_enemy_sync_off_at_start`). Timed in `net_watch::HookSlot::EnemyTimer` ("enemy
      sync timer"). Its tick runs after combat_caps' in `module_ticks`.
    - **The floor (`partner_motion.rs`).** A jmp-back hook on the apply's entry (`ENEMY_APPLY_OFFSET`, 16-byte
      prologue, rip-free; no jump lands inside): from the update's call (`[rsp]` = `ENEMY_APPLY_RETURN_OFFSET`), in a
      session in the world, the owner (+0xA8) not one of this frame's other players, update mode (+0xB4) 0 or 1
      (`enemy_floored_at`): `motion::chase_time(t, frame average, 2 or 3 with smooth_partner_more)` into +0x104. A
      log-only jmp-back hook on the move's snap test (`ENEMY_SNAP_OFFSET`, 16 bytes: the compare, a short jump that
      ilhook re-encodes, a lea; no jump lands inside) counts snaps (rdi = the manipulator, flag +0x100). The apply's
      return site cannot be hooked (a jump lands inside its first 14 bytes). Both installed unless `smooth_enemy` is off
      in the switch file at start (`smooth_enemy_off_at_start`); the switch is read at every apply.
    - **The hello (`combat_caps::offers`).** `fast_enemy_sync` = the switch, `timer_hook` = the hook in, `enemy_floor`
      = `smooth_enemy` on and the floor hooked; `smooth_without_floor` stays false (research 4). So `FAST_ENEMY` needs
      the switch, the hook and the floor; a game whose floor is rolled back offers neither.
    - **Live switches.** `fast_enemy_sync` (158 in this copy) and `smooth_enemy` (159), both on; stamp
      `[defaults 2026-12-07h]`. Off restores build 23 (no hook with the file at start, no hello bit).
    - **Log lines.** `enemy_sync: the timer check hooked at {site} (enemy positions every frame whenever every game can
      take them)` / the warn `... reads differently ... - not hooked (no fast enemy sync)`; `enemy_sync: on (every game
      can)` / `off (paused: this game loading | paused: {tag} loading | paused: {tag} joining | {spec 02's reason})` on
      a change (200); `enemy_sync: {tag}'s load word is 120 s old with no finished word - counted as done`; every 5 s
      while on, and while off in the world when 0x04 went out or an enemy copy moved (marked `enemy_sync (off): ...`,
      the 12 a second baseline) (720): `enemy_sync: passes {n}/s (forced {f}/s), 0x04 sent {m}/s, {kb} KB/s, limit
      {l} a call, {c} characters a pass (an enemy every {g} frames); enemy chase applies {a}/s, at 1/2/3+ frames
      {x}/{y}/{z}, at a slower update mode {s} (at 1/2/3+ frames {p}/{q}/{r}), floors {fl}, snaps {sn}` (modes 0/1
      bucketed before the floor; the slower modes apart, so a mode N >= 2 apply at one frame shows). Both budgets
      fill again at each load of this game and each boss fight start, at most every 30 s. The 0x04 counts are one receiver's (the first
      other member a window's 0x04 goes to), from net_trace's existing send hook (`enemy_sync::on_send`, atomics only);
      the chase numbers are every enemy copy's.
    - **Port script.** `TIMER_PROLOGUE`, `ENEMY_APPLY_PROLOGUE`, `ENEMY_SNAP_PROLOGUE` by name; CALL_SITES
      `SENDER_RETURN_OFFSET` (a call of `TIMER_OFFSET` inside `SENDER_FN_OFFSET`) and `ENEMY_APPLY_RETURN_OFFSET` (a call
      of `ENEMY_APPLY_OFFSET` inside `ENEMY_UPDATE_OFFSET`).
    - **Bandwidth.** Live today (build 22): 0x04 every 83 ms, 36 bytes a message on average (about 0.43 KB/s). At 60 a
      second about 2.2 KB/s per receiver at those sizes (inferred); the 5 s line measures it.
    - **Mixed builds.** A build 23 game sends no hello: `fast_enemy_ok()` stays false and nothing is forced. A game that
      cannot take it (switch off, a hook missing) does not offer `FAST_ENEMY`, which turns it off for the session.
    - **Tests.** `unseamless_core::combat::tests`: the_sender_is_due_only_when_every_game_can_from_its_own_site_and_no_
      load_is_near, the_expected_gap_is_whole_frames_of_enemies_over_the_limit, a_load_pauses_until_two_seconds_after_it_
      was_last_seen, a_forgotten_hello_is_unheard_until_said_again; `unseamless_core::motion::tests`: an_enemy_copy_at_
      sixty_a_second_is_smooth_with_the_floor, an_enemy_copy_with_a_low_speed_cap_is_still_smoother_than_at_twelve_a_
      second, the_floor_never_acts_at_twelve_a_second; `enemy_sync::tests` (7, with the_pause_holds_through_long_loads_
      and_joins and the_window_line_is_written_while_off_when_enemies_moved), `partner_motion::tests::an_enemy_copy_is_
      floored_only_when_it_updates_every_frame`, `the_enemy_chase_words_keep_the_slower_modes_apart`, `the_enemy_hook_
      sites_are_the_charted_ones`, `combat_caps::tests::fast_enemy_sync_is_offered_only_with_its_hook_and_the_floor`,
      `a_member_that_left_is_forgotten_and_one_not_here_is_named`, `net_watch::tests::held_load_words_keep_their_age_
      past_thirty_seconds`, `solo_rules::live_default_tests::fast_enemy_sync_and_smooth_enemy_sit_after_combat_watch` (named `..._after_rejoin_retry` in the copy),
      `..._off_at_start_read_only_an_explicit_off`.
    - **Next run (normal play, nothing toggled).** Both logs: `enemy_sync: on (every game can)` within seconds of the
      session's start and after each load; the 5 s line's passes near 60/s and the enemy chase's applies mostly at 2
      frames with snaps near 0; the slower modes' applies at 2 or 3+ frames, not 1 (else the mode inference of research 4
      was wrong); `paused: {tag} loading` through each long load of the other game and `paused: {tag} joining` through a
      rejoin. Disproven by no change in the 0x04 rate (research 2 or 5 wrong) or jerking enemy copies
      with snaps up (research 4 wrong): then a patch ships `fast_enemy_sync` off. Not run in game.
    - **Merged into build 24 (2026-12-07).** `fast_enemy_sync` 181 and `smooth_enemy` 182, stamp `[defaults
      2026-12-07t]`; test `fast_enemy_sync_and_smooth_enemy_sit_after_combat_watch` (adjacency, 181-182); the table's
      end, 184 entries and the stamp `[defaults 2026-12-07u]` are pinned by `parry_claim_watch_sits_after_smooth_enemy`.
      The install list runs `combat_watch::install` before `enemy_sync::install`. Research 4's gate amendment (finding
      12) is left to the plan owner.
    - **Cross review of build 24 (2026-12-07, static and unit tests only).** The window's budget refill at a boss fight's
      start reads `boss_watch::fight_bosses()` (item 129's latch), as the other combat lines do. Log only.
140. **Parry claims dry run: the parrier's game claims a parry of an enemy copy and the enemy's owner logs what it
    would do (2026-12-07, built, NOT run in game; spec docs/plans/2026-12-07/04-parry-claims-dry-run.md, design B,
    log only).**
    - **Research 1, the owner's record (static, 2.7.2.0).** The game's parry block reads the parried character's
      action-flag module +0x40 bit 10 (`parryable`, the SDK's `action_modifiers_flags`) at `0x14044B4D5`, tests the latch
      at action-flag +0x214 bit 4 at `0x14044B51B`/`0x14044B526` and sets it at `0x14044B570`, after the slot-7 call
      that returns to `0x14044B565`. Whether `parryable` holds for the whole window on enemies (the SDK: set by TAE
      event 0, action 5) is not settled statically: every record entry keeps it, and the owner line gives the matched
      entry's flag and how many entries of that play of the animation had it set.
    - **Research 2, the same animation on both games (live, build 23's B3 `boss anim` lines in the host's and guest's
      logs of 2026-12-07).** The guest's copies play the same animation ids as the host's enemies (for example 3009,
      3033, 3035, 8700), each starting about 20-60 ms later on the shared clock, at elapsed 0. So the lead matches by
      id and time into it; no id rule is needed. When no entry matches, the line lists the ids the record holds.
    - **Research 3, candidates.** The character sets walked every 0.5 s (as spec 01's census does): the fight's bosses
      plus the nearest active non-player characters within 20 m of any player (the player set: this game's player
      and the copies), at most 16; each is read every
      frame by handle (`horse_watch::chr_by_handle`, guarded, game thread). The record runs only while a peer offers
      claims or parry apply.
    - **Research 4, the kinds.** 49 and 50 are free in this copy and in every par24 copy (this copy uses 2-37, 40,
      44-48). A build 23 peer logs `unknown progress kind {k} from {who}` once per word as a warn and ignores it.
    - No stop rule applied. Not settled: whether character handles are the same across games (spec 05 research 1(g));
      the owner line's `for enemy` handle and `not in the record` answer it in the logs.
    - **Code.** Core `combat.rs`: `FastClaim`, `claim_text`/`parse_claim` (`claim1 boot seq handle at into`), `Answer`,
      `answer_text`/`parse_answer` (`answer1 boot seq code lead|-`), `RiposteNote` (`riposte1 boot seq age restarted`,
      also kind 49), `EnemyState` + `state_check` (spec 05's table order), `Refuse` (13), `Outcome` (applied, already
      staggered, refused, would apply, would refuse; a word only ever gets a would), `claimable` (only the main
      player's parry of a copy run elsewhere), `carrier` (fast peer, else word peer, else nobody), `Ring` (one entry a
      frame per enemy, 2 s, lead, `parryable_at`, hits since the animation began, starts, thrown), `nearest_own_parry`,
      `BossSeen`, `OwnerLine`, `stagger_age`, `stagger_lead`, `LineBudget` (spec 01's). Coop `claim_watch.rs` (new):
      the record, the claim on the parrier, the would on the owner with the answer word, the copy's anims 500 ms
      around T, no answer in 3 s, the riposte lines from the 0x12 throw message (net_trace's send hook and gate read,
      only while a claim waits). flag_sync routes kinds 49/50; combat_caps offers `claim_watch` from the switch;
      session_actions ticks it after enemy_sync.
    - **Lines (capped 4 a second and 300 per boss fight or load, 10 scopes a session, one cap line).** Parrier:
      `combat: claim {seq} {t} ms ({clock}) - parried enemy {handle} (a copy) in anim {id} ({ms} ms in); {carrier} to
      {who}`, `... - copy anims around it: {id@±ms ...}`, `... - {who} says {outcome} (lead {l} ms|lead unknown)`,
      `... - no answer from {who} in 3 s`, `combat: claim {seq} riposte: sent 0x12 ...; own stagger {age} ms in; enemy
      anim next {id} (thrown|not thrown)`. Owner: `combat: claim {seq} from {who} (fast|word) for enemy {handle} -
      {outcome} (unread: ...); lead {l} ms, parryable there ({n} frames of that play) | lead unknown (...); anim at
      arrival {id} ({ms} ms in); own parry {..}; hits since its anim began {n (...)}; boss target {..}` and the
      riposte line with `lead against the stagger's age {ms}`.
    - **Switch.** `parry_claim_watch` (index 160, default on, last in the table; stamp `[defaults 2026-12-07h]`
      unchanged). Off: no `claim_watch` offer, no record, no words, no lines (build 23's behaviour).
    - **Inert in this copy until the merge.** `CLAIM_LOG` needs `claim_watch && hit_hook`, and spec 01 (the hit hook,
      the parry input `on_parry`, the victims `on_hit`, `runs_here`) and fix 04 (`boss_watch::target_now`) are not in
      this copy: `runs_here` and `boss_target` are stubs, so no peer is offered claims and nothing is sent or logged.
      The merge wires spec 01's parry and hit reads into `claim_watch::on_parry`/`on_hit` and replaces both stubs.
    - **Tests.** Core: claim_and_answer_words_round_trip_and_reject_junk, the_lead_is_to_the_entry_in_the_same_
      animation_at_the_claims_time_into_it, no_matching_entry_gives_lead_unknown_and_changes_no_outcome, the_ring_
      forgets_entries_older_than_two_seconds, hits_landed_since_the_animation_began_are_counted_with_their_victims,
      the_boss_target_is_named_as_boss_watch_last_read_it_and_changes_no_outcome, a_word_gets_the_same_state_check_as_
      a_fast_claim_but_only_as_a_would, claim_lines_cap_per_second_and_per_scope_with_one_cap_line, only_the_main_
      players_parry_of_a_copy_is_claimed_and_carried_by_one_peer, the_own_parry_and_the_ripostes_stagger_are_numbers_
      against_t. Coop: `claim_watch::tests` (3: the_claim_kinds_are_49_and_50_and_free, spec_01s_inputs_are_queued_
      for_the_tick_only_when_useful, the_riposte_line_names_the_next_animation_and_a_throw), `solo_rules::live_
      default_tests::parry_claim_watch_sits_after_smooth_enemy`.
    - **Review fixes (2026-12-07, static and unit tests only).** Own parries are kept 2 s per enemy (core `OwnParries`;
      `nearest_own_parry` takes only parries within 2 s of T), so a parry of the same enemy a minute earlier is no
      longer this swing's, and the 32-enemy cap counts only enemies parried in the last 2 s. A `would apply` names every
      check it did not read, the apply task, the parrier copy's hostility and the parried reaction included
      (`unread_words`). `BossSeen::PeerCopy` carries the peer, logged as `peer copy {tag}`. The record's misses are
      counted per scope (core `RecordCounts`) and summed in one line when the scope ends: `combat: claim record this
      {fight|load}: {n} claims received; lead known {a}, lead unknown with the enemy in the record {b}, not in the
      record {c}; most enemies near past the 16 in one walk {d}` (only when a claim came in). A candidate takes a ring
      kept only for an enemy's hits when the 32 rings are full. The record (the character-set walk included) runs only
      with `horse_watch::lookup_ready()` and no load of this game (`join_speed::in_load`); otherwise its rings and
      candidates are cleared. Tests: own_parries_are_kept_two_seconds_per_enemy_and_the_cap_counts_only_recent_enemies,
      record_misses_are_counted_per_scope_and_summed_in_one_line (core), a_would_apply_names_every_check_it_did_not_read,
      the_record_runs_only_outside_a_load_with_the_main_player_active (coop); the boss-target test checks the tag.
    - **Next run (after the merge with spec 01 and fix 04; normal play, nothing toggled).** A guest parries a host's
      enemy: the guest logs the claim, the host logs `would apply` or `would refuse: ...` with a lead, and the guest
      logs the answer. Leads within a frame or two and `parryable there` show spec 05 can apply the parry on the
      owner; `not in the record` for an enemy in reach says handles differ across games. Not run in game.
    - **Merged into build 24 (2026-12-07).** `parry_claim_watch` 183, the last switch, stamp `[defaults 2026-12-07u]`
      (184 entries), pinned by `parry_claim_watch_sits_after_smooth_enemy`. Wired: `combat_watch`'s P1 parry branch
      calls `on_parry`, its enemy hits call `on_hit`, `runs_here` is `combat_watch::runs_here_now`, `boss_target` maps
      `boss_watch::target_now` (a peer copy by the Steam ID of the copy with that handle; no age); `CLAIM_LOG` is
      offered with `parry_claim_watch`, the hit hooks in and `combat_watch` on. The hooks still install on
      `combat_watch` alone: with `combat_watch` off nothing reaches claim_watch (it stays inert). The one `LineBudget`
      is core `combat`'s.
    - **Cross review of build 24 (2026-12-07, static and unit tests only).** Log only, no outcome changed. (1) The owner
      line's boss test, the record's boss-first candidates and the budget scope read `boss_watch::fight_bosses()` (item
      129's latch): with the host dead or held, every claim on the boss logged `boss target not read` although boss_watch
      had it stored. (2) The owner's hit count starts at the claimed play (core `Ring::play_start` / `claim_hits`, the
      entry `lead` matched), not at the animation its enemy plays when the word arrives (often the combo's next one,
      which left the parried swing's hit out): `hits since the claimed play began {n}`, or with no matching entry
      `hits since its anim at arrival began {n} (claimed play not in the record)`. (3) A claim whose `no answer` line
      was written stays findable for `LATE_ANSWER_MS` 15 s; a late answer writes `combat: claim {seq} - {who} says
      {outcome} ({lead}), late: {ms} ms after the claim (after its no-answer line)` once. (4) `solo_rules::
      parry_claim_watch_off_at_start` (dead; its comment said the hit hook also installs for this switch) removed;
      `live_parry_claim_watch`'s doc says the switch rides on `combat_watch`. Tests `combat::tests::the_owners_hit_count_
      starts_at_the_claimed_play_not_the_animation_at_arrival`, `claim_watch::tests::a_late_answer_after_the_no_answer_
      line_is_still_found_and_named_late`, `the_combat_lines_keep_the_fight_through_this_players_death`.
141. **Parry claims apply (design B): unstopped by plan 2026-12-08/05 (built as item 147, NOT run in game). Before
    that: STOPPED at its research, nothing built (2026-12-07, NOT run in game; spec
    docs/plans/2026-12-07/05-parry-claims-apply.md, README D5).** The spec's stop rule applied in research 6 (and the
    third leg of research 4's `already staggered`): no static read tells a boss's scripted phase change, and none tells
    an enemy already in its parried stagger once the game has consumed the reaction. So build 24 ships without the
    apply: no claim capture, no fast message, no receiver, no apply, no `parry_claims` switch (184 and stamp `[defaults
    2026-12-07v]` not added), `PARRY_APPLY` never offered in the hello (spec 02's `parry_claims`, `claim_receiver`,
    `apply_point` stay false). Parries are as today; spec 04's claim logging (item 140) still runs. No call or write of
    route (ii) was made or added; the owner's approval (ruling 4) stays unused. Research 1 is not closed either: its
    (e) and (g) are open, and (g) is one of research 1's own stop conditions (below).
    - **Research 1, the struct and the reaction request (static, 2.7.2.0; (a)-(d) and (f) answered; (e) and (g)
      OPEN, and (g) is one of research 1's own stop conditions, so research 1 has not ended in a safe answer).** (a) Slot 7 with +0x25E set goes
      to the apply `0x140444BD0` with its 4th argument (network flag) 1. The apply fills +0x24 (`0x1406914D0`) and
      +0x208 (`0x1403C6FD0`, from +0x204), then calls `0x140449E10` (5th argument 0) unless the victim's action-modifier
      bit 2 is set (skipped), bit 3 is set and +0xD9 is not 2 (skipped; with +0xD9 2 the 5th argument is 1), or
      `0x140480CF0` and `0x140480D30` on the victim's module +0x88 both hold (skipped). In `0x140449E10` the network
      flag skips the guard path; with the constructor's +0x70 (-1) the stack byte it passes to `0x140446D90` as 5th
      argument stays 0. `0x140446D90` goes straight to its tail when its 4th argument (the victim's `0x140437B10`, "HP
      0") is set or +0x25F / +0x260 is set; the tail (`0x140447197`) calls `0x140445FA0` when +0xD9 is not 3 and the 5th
      argument is 0 (with +0xD9 3: when it is 1). The constructor leaves +0xD9 0. So **slot 7 alone requests the parried
      reaction** for a parry struct whenever the apply reaches `0x140449E10`. (b) `0x140445FA0` has exactly two callers:
      slot 9's success path (`0x14044529F`) and that tail (`0x1404471C9`). The vanilla parry block therefore requests
      the reaction twice (slot 9 before +0x25E/+0x25F are written, the tail after); a direct call by us is not needed
      (the spec's step 3 condition is false) and was not planned. (c) Readers: `0x140445FA0` reads +0x1C0 (with the
      victim's position, `0x140405120`), +0x263, +0x34 (0x40: the reaction is the damage module's slot +0x50; for kind
      0x40 nothing else); `0x140446160` reads +0x40, +0x44, +0x25F, +0x260, +0x24 (only with both clear), +0x267 bit 2,
      +0x116 bit 0, +0x20C, +0x25, +0x26, +0x67, +0x208, +0x1C0 and `0x14051E630` (+0x0..+0x10) and writes the pending
      reaction (research 4). The game's own force-parry block (`0x14044B285`..`0x14044B340`) builds its struct with the
      constructor and sets only +0x34 = 0x40 before slot 9, `0x1404455F0`, +0x25E/+0x25F = 0x0101, slot 7 and the latch:
      constructor defaults plus kind 0x40 are enough for the game itself (the reaction's direction then comes from the
      default +0x1C0, not from an attack). (d) Size 0x270 (the force-parry frame holds it at rbp-0x40 with the next
      object at rbp+0x230; the constructor `0x1405294B0` = the base `0x14051E420` plus the fields up to +0x268). Pointer
      fields +0x178..+0x188, +0x1D8 and +0x1E0 are zeroed; +0x1D8 is read by the apply only when the attacker is not a
      character (`0x140444D9C`). The destructor `0x140529660` jumps to `0x14051E620`, a bare return: nothing is owned or
      freed. (e) Whether the attacker in rdx must be a live character (and which of its team or chr type the reaction
      reads): not settled; `0x140449E10` keeps it only when its vtable +0x10 is 1 (a character) and passes it to the
      guard and reaction steps. (f) `0x1404449D0` reads the victim's debug no-hit flag (ChrIns +0x538 bit 3), its
      invincibility (vtable +0x1D8), its action-flag +0x210 bit 0 and the hit record (`0x14051BBE0` / `0x14051BA20`)
      (build 23's research). (g) Whether handles are equal across games: not settled statically (item 140's owner line
      answers it in the logs). **Open, and a stop:** research 1 says "Stop ... if handles can differ between games for
      parryable characters", so a later plan settles (g) (and (e)) before it builds anything; a claim whose handle names
      nothing or another character on the owner would give `gone` or a stagger on the wrong enemy.
    - **Research 4, a second stagger (static; answered for the latch and the pending reaction).** The latch (action-flag
      +0x214 bit 4) is set by the parry blocks (`0x14044B570`, `0x14044B335`) and cleared only by `0x140406070` (which
      also clears +0x30's low 3 bits). Its callers: an event pass `0x14041BDF0` (inferred to be the behaviour module's)
      (at `0x14041BFC0`, after a pass with at least one event, only when action-flag +0x2C bit 1 is clear and no
      reaction is pending) and `0x140442C30` (at `0x140442D30`; called from that pass and from `0x1404185ED`). The
      pending reaction is action-flag +0x34 (99999 = none, set by CSChrActionFlagModule's constructor `0x140405DD0`),
      written by `0x140446160` at `0x140446232`; the per-frame consume `0x140406080` (called at `0x1403C8D11` in
      `0x1403C8CE0`) resets it to 99999 (unless it is 8) and keeps +0x1C/+0x20/+0x24..+0x27 in +0x248..+0x253, not the
      id. Parried reaction ids: the enemy damage module's slot +0x50 (`0x14044C310`) gives 5, or 0x3F3/0x3F4/0x3F5 when
      action-flag +0x1D0 is 6/7/8; the base (`0x140446980`) gives 5. So from the parry until the behaviour's next event
      pass after the reaction was consumed, the latch or the pending id is readable (inferred: that pass comes about
      when the stagger animation starts). After it neither marks the stagger.
    - **Research 6, the state reads (static; the stop).** `dead`: the data module's HP (ChrIns modules[0] +0x138, the
      value `0x140437B10` tests); readable. `in a throw`: the throw node's state (item 140: 3/4 as thrower/thrown, 5/6
      their death throws); readable in both roles. `already staggered`: the latch and the pending id (research 4) are
      readable, but **the parried animation class is not**: the reaction id leaves the action-flag module at the consume
      and the animation the behaviour plays for it is behaviour data (no field in the exe was found that keeps "playing
      the parried stagger"). With the latch cleared at the event pass, an owner's own parry of the same swing that was
      consumed a frame or two before the claim arrives cannot be refused by a read: a double stagger the design forbids
      (README ruling 2, "apply once"). **`scripted`: no read.** Neither `0x140445FA0` nor `0x140446160` tests a phase or
      event state (their only state tests: HP 0 and ChrIns +0x1C4 bit 0x20 with module +0x68 give reactions 9 or 2,
      +0x263 gives 7); whether a boss plays the reaction in a transition is decided by its behaviour scripts and
      animation data, not in the exe, so neither "a read true in Margit's phase transitions and false in every parry
      window" nor "the reaction code refuses there" can be shown statically. `cutscene_watch::playing()` covers only the
      cutscene half of the row. Stop rule: "Stop if dead, scripted, in a throw or already staggered cannot be read this
      way; there is no fallback."
    - **Research 7, the game's own guards (static; recorded).** A target at HP 0 gets reaction 2 or 9 from
      `0x140445FA0`, never the parried one. The apply's bit-2/3 guard (above) stands, and `crit_coop` clears bit 3 on
      open-field enemies every frame, so an `in a throw` row would have stayed. Every damage module has a parried
      reaction (slot +0x50), so no `no parried reaction` row would have been needed.
    - **Research 2, 3, 5 and 8: not pursued after the stop** (their answers cannot lift it). Noted for a later plan: the
      per-member read classifies types 3..0x78 by a byte table (`0x140CB10D0`, table at `0x140CB110C`) before it hands a
      message to a reader (item 139 research 7: type 4 refused outside protocol 6), so a carrier type has to be checked
      against that class as well as against every sender and reader.
    - **What would lift the stop (a later plan; nothing toggled by anyone):** log lines written during normal play on
      the enemy's owner that show, per boss, the candidate reads at each animation start (for `scripted`: which
      exe-level state, if any, is set in the transition animations and clear in the parryable ones, item 140's
      `parryable` entries naming the latter), and the latch / pending id timeline around each own parry (how long after
      the consume the latch clears, and whether the stagger animation's id is stable per enemy so an `already staggered`
      read by animation id can be charted from the logs). Listings stay in the session scratchpad (play10/r05): the
      research-1 functions, and the stop's own evidence (the latch clear `0x140406070`, the consume `0x140406080`, the
      event passes `0x14041BDF0` and `0x140442C30`, the parried-reaction slot `0x14044C310`).
    - **Review fixes (2026-12-07, par24 combat copy).** Research 1 relabelled: (e) and (g) open, (g) a stop condition
      (above and in the spec's notes). The spec's Status line now opens with the stop. The doc comment of
      `solo_rules::parry_claim_watch_off_at_start` no longer counts `parry_claims` for spec 01's hit hook (that switch
      exists only if spec 05 is built; it is not in build 24). The stop's listings were added to play10/r05 and recheck
      the item: `0x140406070` clears +0x30's low 3 bits and +0x214 bit 4 and nothing else; `0x140406080` keeps
      +0x1C/+0x20/+0x24..+0x27 in +0x248..+0x253 (never +0x34) and sets +0x34 to 99999 unless it is 8;
      `0x14044C310` gives 5, or 0x3F3/0x3F4/0x3F5 for +0x1D0 6/7/8. Nothing there marks the stagger after the event
      pass, so the stop stands. Documentation only; no code behaviour changed.
    - **Code, switches, port script.** None (no source file changed, no live switch, no stamp, no `*_PROLOGUE` or
      `RETN_ARITY` row). Gates run on the copy as it stands.
    - **Merged into build 24 (2026-12-07).** No switch 184 and no stamp v (stopped); the build's final stamp is
      `[defaults 2026-12-07u]`.

142. **Crit co-op reaches every enemy, only during crits (2026-12-08, built, NOT run in game; owner: "there was
    updates of a setting called crit-coop. where the other player could hit the enemy/boss while they are in the
    riposte or stagger animation instead of being invincible. Is there a way we can turn that setting back on?").**
    - **What was wrong.** `crit_coop` was already in the build and on by default, but it walked
      `WorldChrMan::open_field_chr_set` only. Legacy dungeons, castles, catacombs and boss arenas keep their characters
      in their own map-block sets (`chr_sets`, as `presence_probe::chr_census` walks them), so it never reached them: in
      every log on record it cleared one enemy (cid 4311, 2026-12-07 00:21, open field), and nothing in the owner's
      2026-12-08 playthrough (Stormveil, Margit, Godrick). It also cleared the flag on anything in that set whether or
      not it was in a crit, and the TAE flag it clears (event 0 action 67) can also mark scripted moves.
    - **Change (live switch 184 `crit_every_enemy`, default on, stamp `[defaults 2026-12-07v]`).** Every map character
      set is walked (the open field and `chr_sets`, never the player, ghost, spirit-summon or debug sets, compared by
      their entry arrays), through `presence_probe::walk_entries` (now `pub(crate)`, with `STATUS_ACTIVE`), `Active`
      entries only, never chr types 0/1/2/8/17/19 (this player, phantoms, NPC summons; read as a raw i32). The flag is
      cleared only while the enemy is in a crit: its throw node (`claim_watch::throw_of`, now `pub(crate)`, item 140)
      says thrown (4/6), a player in this game is throwing (3/5), or it was thrown within 3 s (the get-up). A flag up
      300 ms with no throw seen keeps its vanilla invulnerability and is logged once per enemy (a scripted move, or a
      crit on a copy whose throw node this game does not see). Off: build 23's open-field-only clear.
    - **Log lines (info, 80 per session, then one cap line):** `crit co-op: enemy cid {cid} (chr type {t}) can be hit by
      everyone during its crit ({why}; crit #{n} this session)` and `... kept its vanilla invincibility: the flag is up
      {ms} ms with no throw seen (...; throw state {s})`. The enable line is now info and names the mode.
    - **Open, answered by those lines in normal play:** whether an enemy copy's throw node shows the throw on the game
      that did not land the crit (if not, the "a player is throwing" arm covers it only when that game sees its
      player copy throwing; the "kept" lines would show a missed crit).
    - **Numbering.** Item 141's "no switch 184 and no stamp v" still holds for `parry_claims`: 184 and `v` are
      `crit_every_enemy`'s. Tests `crit_coop::tests::only_a_crit_opens_the_enemy`,
      `friendly_characters_are_never_touched`, `solo_rules::live_default_tests::crit_every_enemy_sits_after_parry_claim_watch`
      (pins 184, 185 entries and the stamp).
    - **Build 25 probe (spec docs/plans/2026-12-08/14-smaller-logs-and-missing-probes.md decision 3, item 156; log
      only).** Build 24's playthrough logged only the enable line: no "can be hit" and no "kept" line despite throws on
      the Scion, Groveside and Margit, so `consider()` never saw the flag up on any walked enemy. Research R3 (static,
      the installed 2.7.2.0 exe, listings kept out of the repo): the TAE action-flag handler `0x140427BC0` still sets
      bit 3 of the action-flag module's word at +0x40 (`or qword [module+0x40], 8` at `0x14042885E`), and a reader at
      `0x140398EBD` tests that bit, so the SDK's field (`CSChrActionFlagModule::action_modifiers_flags`, +0x40, bit 3)
      is where 2.7.2.0 keeps it: the word did not move. Why it never reads up at `WorldChrMan_PostPhysics` (the word
      cleared or not yet set by then, or the victims not in the walked sets) is not settled statically; the probe
      answers it. Now every enemy's throw node is read each frame (three field reads), and one line per crit stage is
      written: `crit_coop: crit on cid {cid} (chr type {t}) ({thrown|the get-up}): set {open field|chr_sets[N]}, status
      {s} update {u}, flag {word} (bit 3 {up|down}) - {acted|returned: why}`, and `crit_coop: crit on none seen (a player
      throwing): ... returned: no enemy's throw node says thrown in this frame` when a player here starts a throw with no
      enemy thrown in that frame; 50 a session (10 a stretch outside one, review), then `log_budgets: crit co-op probe
      lines capped at 50 for this session`. The decision itself is unchanged; a fix is a later spec. Test `crit_coop::tests::the_probe_names_each_crit_stage`.

143. **A guest death after a boss kill always finishes: the death chain's stop byte and a respawn driver (2026-12-08,
    built, NOT run in game; spec `docs/plans/2026-12-08/01-guest-death-after-a-boss-kill.md`; owner: "Beating the Scion
    works, but since we are forced to die to continue, it never respawned the guest").**
    - **Live (build 24, G1).** After the Scion kill the guest skipped `BlockClear_LeaveAction1` and `BlockClear2_3`
      (boss_clear_stays, item 121) and stayed in the same load. Its forced death 28 s later was not held (item 122's
      decision 6); the guest chain sent 4063, 4090 and 4042, then stopped: no YOU DIED, no step, no go-home. The
      watchdog only logged; the host's rests and the session end acted on held deaths only.
    - **Static (2.7.2.0, read-only).** The guest chain's steps `0x1405A7800`, `0x1405A7950` and `0x1405A7A50` (and the
      second copy `0x1405A3D90`, `0x1405A3EE0`, `0x1405A3FE0`) return at once when the byte at the death object's owner
      +0xC (`[[rcx]+0xC]`) is not 0. The phantom step `0x1405A9330` and the host chain do not read it (`0x1405A9330`
      reads the owner's +0x14 only). The only writer of 1 to such a +0xC in the Lua-event region is `BlockClear2`
      (`0x140598260`, called from the Lua function `0x140598600`) on its phantom branch (`0x140593B50` true, the cause
      `0x140593170` not -27): the same two conditions as `BlockClear_LeaveAction1`, which ran on the guest. The stall is
      the first read, right after the 4042 send.
    - **Research 1 (answered: holds).** `0x14059FB20` keeps rcx in rdi (never reassigned) and builds each guest chain's
      functor with it (`0x140597250` copies `{step, flags, object}`; the invoke `0x1405A4140` passes the object back as
      rcx). Every step does the same: `0x1405A76E0` -> `0x1405A7A70` -> `0x1405A7800` -> `0x1405A7950` -> `0x1405A7A50`
      -> `0x1405A9330`, and `0x1405A3C90` -> `0x1405A4020` -> `0x1405A3D90` -> `0x1405A3EE0` -> `0x1405A3FE0` ->
      `0x1405A9330`. So the first step's rcx is the object whose `[rcx]+0xC` the chain reads; the existing hook on
      `0x14059FB20` is the place (no hook on `0x1405A76E0`). The death object is the Lua handler `0x1405A9410`'s object
      +0x58 (that handler registers event 4006 with it), the same object `death_event()` reaches.
    - **Research 2 (no reader found, not proven: the fallback).** No other reader of the owner's +0xC in the Lua-event
      region (`0x140590000`..`0x1405B2C00`) beyond the six chain reads; a scan of the whole .text for an owner loaded from
      a +0x58 field and then read or written at +0xC found one unrelated hit. The owner's class could not be named
      statically (the Lua functions get it from the event registry `[0x143D6EF90]`), so "no reader outside the death
      chains" is not proven. Built as research 2's fallback: the death window only. The byte is cleared at the death start
      and set back to 1 once that death's go-home ran or this player is up again, in the same load, while this player's
      character is there (not loading) and the byte still reads 0 (`restore_due`). The driver writes no byte of its own
      and its step does not end the window (decision 6's "otherwise": a late game chain step is stopped only by
      `gate_step`'s refusal).
    - **Research 3 (not settled statically).** No zeroing of the owner's +0xC was found in the region; whether a load
      rebuilds the owner is answered by probe P5 at the first load after a phantom clear.
    - **Research 4 (holds).** `release_early`'s quiet path needs no `Early`: it sets `After::Quiet` (the first step
      stays skipped until alive or a load) and calls the hooked step's entry; the phantom step's go-home reaches
      `gate_go_home`, never skipped for a dead player, and `dead_guest_stays` makes a Client's reload protocol 7. Factored
      out as `run_step_from_here(step)`, used by the quiet release and the driver.
    - **Research 5 (holds).** Out of a session `go_home_skip(.., in_session false, ..)` is false: never skipped. The
      driver uses the host step there anyway (lobby not Client), as G2 08:00:13 shows the host chain's go-home running.
    - **Research 6.** `check-source.cjs` reads `DEATH_START_PROLOGUE` (`0x14059FB20`), `GUEST_STEP_PROLOGUE`
      (`0x1405A9330`), `HOST_STEP_PROLOGUE` (`0x1405A8590`) and `GO_HOME_PROLOGUE` (`0x140596450`) as matching, and the new
      landmarks `STOP_READ_A/B/C_PROLOGUE` (`0x1405A7852`, `0x1405A7982`, `0x1405A7A50`), found from the sources with no
      edit to the script. No new hook.
    - **Change, decision 1 (live switch `death_gate_clear`, default on).** `boss_rules::gate_start`, on the first call of
      this player's own death sequence that runs the game's chain (after the hold decision; a held death's first
      forwarded call after a normal release), reads owner = `[rcx]` and the byte with checked reads
      (`door_watch::readable_always`); `death_restart::gate_clear` clears a byte of exactly 1 on a Client with
      `boss_clear_stays` on, and only while the three landmarks matched at install. The host logs only. Off: the byte is
      left (build 24), P1 still logs it.
    - **Change, decision 2 (live switch `death_restart_driver`, default on).** `death_watchdog` is kept (its line) inside
      the new `death_driver`, which follows each own death (`OwnDeathTrace`: the chain's 4063/4090/4042 sends from
      net_trace's 0x0e-out point, the death step's entry from `gate_step` as the "0x1B" step, the go-home from a new
      `solo_rules::go_home_runs` counter, the load). Its clock restarts while the death is held. `driver_due`: not held,
      no go-home or load, no cutscene (and 1 s after one), not loading, and: once the death step ran, only its go-home
      still missing 8 s after it; with 4042 sent and no step, (c) a host rest or world reset, the host's "H|" move
      (`follow_host::on_moved` -> `note_host_moved`), the session's end or every other player down or gone, acting only
      at 4042 + 4.5 s (remembered until then), else (a) at 4042 + 5 s; with no 4042, (b) at 12 s once the chain's sends
      are 5 s quiet. At the HP floor (a world owner held at 1 HP) only (a) drives. Once per death: Client the guest step (r8 = 0), else the host step,
      through `run_step_from_here`; `After::Quiet`; "Finishing your respawn..." through `coop_messages::show`. Each 5 s
      with no go-home or load: on a Client the host step, then `solo_rules::stay_reload_from_here` (the hooked go-home
      wrapper with the death's proxy: `dead_guest_stays`, then the wrapper's load), then one error line. Once one of our
      steps (the driver's or a quiet release's) reached the game's step for this own death, a later game step for that
      death is refused (`refuse_step`; per death, only while this player's HP is at the floor or below). Off: the
      watchdog only logs and nothing is refused (build 24); P3 still logs.
    - **Decision 7 (spec 04 decision 9).** `gate_start`'s own-death branch and the driver's "every other player down or
      gone" go through `counts_for_hold_here(walker_rule(), ..)` and `down_or_out_here(walker_rule(), ..)`; spec 04's
      step 0 (`wipe::counts_for_hold`, `wipe::down_or_out`) was not in this spec's tree, so both returned build 24's
      answers in its copy; the build 25 merge wired them (below). The hold-check line is written here.
    - **Log lines.** P1 `boss_rules: death chain gate - object .. owner .. byte .. (lobby .., phantom clear this load
      yes|no, .. s after it) - cleared|left (why)`; P2 `boss_clear: block-clear object .. byte+0xC .. (handler); death owner
      .. - same object yes|no` at the guest's skips; P3 `boss_rules: own death chain - 4063 +t, 4090 +t, 4042 +t, 0x1B
      +t|none, go-home rva +t|none, load yes|no, driver no|why`; P4 `boss_rules: death restart driven (why), stop byte b,
      guest|host step from here`, then `... go-home came in t s`, `... a load came ..` or `... none after 5 s - trying
      ..`; P5 `boss_clear: after load L{n} the death owner byte reads b ..`; P6 `boss_rules: driver trigger .. noted at +t
      s - waits for the chain (4042 sent +t|not yet)` and `boss_rules: stop byte set to 1 (..)` / `stop byte left (..)`.
      40 lines a session per family (P2/P5 20).
    - **Tests.** `unseamless_core::death_restart::tests`: `the_stop_byte_is_cleared_only_on_a_client_with_stays_on`,
      `a_byte_other_than_0_or_1_is_left`, `a_cleared_byte_is_set_back_only_after_its_death_in_the_same_load`,
      `the_driver_is_due_after_4042_with_no_0x1b`, `the_driver_is_due_12_s_after_the_death`,
      `a_host_rest_or_session_end_drives_only_after_4042_and_4_5_s`, `a_trigger_before_4042_waits`,
      `never_while_held_in_a_cutscene_or_loading`, `once_per_death`, `a_running_step_is_never_overtaken`,
      `a_slow_chain_that_still_sends_is_not_cut_into`, `fallback_order_guest_host_stay`;
      `boss_rules::tests::the_death_driver_helpers`; `solo_rules::live_default_tests::death_switches_sit_after_crit_every_enemy`.
    - **Mixed builds.** No wire change: a build 24 peer sees an ordinary guest reload.
    - **Review fixes (2026-12-08, static and unit tests; not run in game).** (1) A busy `HELD`/`EARLY` lock is unknown,
      not held: the driver skips that frame with the trace kept (it used to wipe the trace, losing the 4042 time and the
      P3 steps). (2) At a known hold's restart the (c) triggers' bases (rests, host moves, session) are re-taken, so the
      rest that released a hold is not a trigger for the chain it starts. (3) A running chain is never overtaken: once
      the death step ran, only a go-home missing 8 s after it drives (`NoGoHomeAfterStep`); the host step's go-home comes
      later from its functor (`0x1405A8590` builds a functor on `0x1405A8720` through `0x140597250`; the go-home runs later
      from `0x1405A89A0`, rva `0x5a8cdd`), so a second host step there would have asked for a second warp. (b) acts only with no 4042 and
      the chain's sends quiet 5 s; the event triggers at 4042 + 4.5 s (3.5 s left about 0.2 s over the normal gap). (4)
      The step refusal is per death (`OUR_STEP_RAN`, cleared at each own death's start and end), set only when one of
      our step calls reached the game's step (a failed driver attempt refuses nothing), lets release_early's quiet call
      through, and times or refuses a step only while this player's HP is at the floor or below. (5) The driver's step no
      longer sets the stop byte back (decision 6's "otherwise"); the restore also waits for this player's character to
      be there (not during a reload's teardown).
    - **Open, answered by the lines in normal play.** That BlockClear2's object is the death owner (P2 at the next
      guest boss clear); whether a load resets the byte (P5); a guest's death to a mob after a boss kill in the same load
      (inferred, P1 and P3 show it); the host step's step-to-go-home time (P3's `0x1B` and go-home times).
    - **Wired at the build 25 merge (static, unit tests; NOT run in game).** `walker_rule()` reads switch 193
      `intro_by_walker`. With it on, `counts_for_hold_here` asks core `wipe::counts_for_hold` with a `PlaceView` of the
      newest place message (alive, fresh within `PLACE_FRESH`, its fight bit, the fight's area by `block >> 24`) and the
      first living partner copy's chunk against this fight's block (`nearby::same_chunk`); `gate_start`'s wipe check asks
      `wipe::down_or_out` with "others out" (a partner alive by copy or fresh place that does not count for the hold), so
      a walker alone in its fight owes the wipe. The driver's "every partner gone" keeps its `gone_since` timing (an
      out partner reads gone through `counts_for_hold_here`). With 193 off, both return build 24's answers. The
      hold-check line takes spec 04's format (`partner alive {y|n}, in this fight {y|n} (place {fight|no fight|none}
      {age} ms, copy chunk {same|other|?}) - {counts|out}`, plus the copy and the rule).
      `boss_rules::tests::the_death_driver_helpers` tests both rules. Final switches 185 `death_gate_clear`, 186
      `death_restart_driver`, stamp `[defaults 2026-12-08a]`.
      - **Cross review of build 25 (2026-12-08, static and unit tests, NOT run in game).** (1) The walker rule applies only
        to a death in a boss fight (`boss_rules::rule_here`, core `wipe::walker_rule_applies`): an open-world death next
        to a living partner is held as in build 24 (the partner's place says no fight). (2) `place_view` folds every
        sender's newest place (`respawn_target::places_now`, core `wipe::fold_places`), so a held third player's dead
        place no longer hides a living fighter. Tests `wipe::tests::{the_walker_rule_applies_only_in_a_fight,
        a_living_fighters_place_outweighs_a_held_ones_dead_place}`, `boss_rules::tests::the_death_driver_helpers`.

144. **A guest always gets back in: a boss kill no longer closes a kept session, a kicked partner gets the host's world
    reopened, and the member-state probes (2026-12-08, built, NOT run in game; spec
    docs/plans/2026-12-08/02-rejoin-after-a-boss-kill-and-travel-drops.md).**
    - **Live (build 24).** After a boss kill the guest's rejoins reached "joined" and were left 159 ms later with
      0x81040007 (the member's leave, message kind 6); the host's HOST-SEND-PHASE line was the kick step, not a send of
      init data. Travel drops: a member closed after a warp with no line naming who closed the transport.
    - **R-B1 (static, read-only).** Entry +0xEA is set by the roster add's slot set-up for every remote player it adds
      on the host (lobby state 3), and by a session-state-7 pass; the session update clears it once the player's
      character id is present (states 6-7). It marks a player still arriving. Build 24 live: no kick step ran at either
      boss kill with the guest present (08:09:57, 02:08:28), so a present guest has it 0. Design: on a kept host session
      the kill's "close to joiners" is skipped whole while another player's entry still has +0xEA (it would kick that
      player and close the session), else it runs and +0x18 gets its value from before the call (a hybrid of the spec's
      restore: pure `session_join::skip_close` + `restore_joinable`).
    - **R-B2.** `0x140CB16C0`'s only entry is that jump; the thunk's only caller is `BlockClear2` (at +0x4D); no data
      pointer holds it. Writers of the manager's +0x18: `0x140CB16D9` (= 1) and the clears at `0x140CB4DF9`,
      `0x140CB5344`, `0x140CB6ACD` (the session gone). A whole-image scan of byte writes of 1 at +0x18 in functions that
      load the manager's global found two more, both on other objects. +0x250: only zeroed in the manager's
      constructor region; one byte write of 1 at +0x250 (`0x140AB27C3`) on its own `this`, not shown to be the manager:
      its writer is not known, so the roster-add line logs it.
    - **R-B3.** The only reader of +0x18 found is the roster add's host branch; no client reader: the fix is host only,
      nothing for specs 06/07.
    - **R-B4.** `leave_session_now("host alone")` ends only the game session (no closed world, no goodbye; the side
      lobby and link stay); the create driver makes a new one by itself (side link up, world not closed, old session
      gone, quiet, 90 frames settled) and publishes the new `usc_game`; `host_reopened()` resets its failure counters.
    - **R-A1 (member states).** The member's connect state `0x1424050C0` builds a listener (connected `0x1424049D0` ->
      `0x142404B60`; disconnected `0x1424049F0`, which swaps its arguments, -> `0x142404C00`) and asks the Steam
      member's slot +0x68 (`0x142406DC0`) for the DLNW3D connection (`0x14263B230` / `0x14263B390` -> the pooled
      connection `0x14263CD20`, bound by `0x1420423D0`), kept at member+0x130. The library code that calls the
      disconnected slot was not resolved statically: the probe's caller and stack name it. Member messages 1-8 (member
      update `0x142404790`) are separate; kind 6 goes to slot +0x90 (`0x142406E70`), the 0x81040007 leave.
    - **R-A2.** Slot +0x60 (`0x142404B40`) answers whether member+0x48 is past a clock read through member+0x18 (a time
      limit). The waiting state `0x142405230`: +0x144 == 2 goes on to connected; lost when +0x141 is set, +0x144 is 0,
      or the time limit passed. Lost `0x142404EA0`: the host's member -> close `0x1424053E0`. The lost timer
      `0x142404570`: deadline = now (ms) + the dword at [member+0x60]+0x78, queues state 3 (`0x1424056F0`, +0x68 2 -> 3)
      and sets +0x141. Close: when +0x68 is 3 it posts a disconnect notice to the session, then writes +0x68 = 0. The
      disconnected callback clears +0x144 and arms the lost timer when +0x68 is 2.
    - **R-A3.** The game's P2P channel close (ISteamNetworking slot +0x28) is called by the socket manager's deferred
      close flush `0x142645100` (its list +0x1A0..+0x1A8 against a deadline, from the worker drain `0x142644B70`) and by
      its accept/set-up `0x142643F90` (from `0x14263F770` and `0x142644510`). No direct transport call from warp or map
      code was found. **Stop rule:** the travel drop's prevention waits for the probes' answer (next build); this
      build ships the probes only.
    - **Built.** Core `session_join` (pure): `restore_joinable`, `skip_close`, `KickBranch` / `kick_branch` (return
      sites `KICK_RETURN_SITES`), `reopen_due`, `kick_still_due` (60 s pending, 30 s between reopens),
      `refused_after_join` (0x81040007 within 2 s), `reopen_wait_over` (20 s). `boss_clear.rs`: a `Retn` hook on
      `0x140CB16C0` (`CLOSE_TO_JOINERS_PROLOGUE`, 17 bytes) checks rcx against the SDK's session manager; kept =
      host lobby, `stay_connected` armed, `host_keeps_session`, `session_repeat`, `boss_clear_stays`.
      `session_probe.rs`: the roster add's hook (`HOST_ROSTER_ADD_PROLOGUE`, 18 bytes; the one hook also runs the
      `instrument_host_accept` trace) clears a kept host session's +0x18 before the add reads it; KickMember
      (`KICK_MEMBER_PROLOGUE`, 19 bytes, read-only, never suppressed) names the branch by its return site
      (`KICK_RETURN_RVAS`, checked by check-source.cjs: `call qword [r10+20h]` before each) and, with `kick_reopen`, a
      roster-add kick of the side-channel partner in a kept session waits (60 s) for the host to be alone with no load,
      cutscene or map exit; then the frame tick bumps `usc_reopen`, shows "Reopening your world so your partner can
      rejoin...", calls `host_reopened()` and `leave_session_now("host alone")`. The member-state probes (nine
      byte-checked jmp-back hooks, `session_drop_watch`) queue the member's fields at the entry and the frame tick logs
      them. `steam.rs`: lobby key `usc_reopen` (host publishes its count, also on a new lobby; a guest reads it; a build
      24 game ignores it). `features/auto_session.rs`: a refusal within 2 s of "joined" is not a failed try; the next
      try waits for a new `usc_reopen` or `usc_game`, at most 20 s.
    - **Switches.** `boss_clear_joinable` (187) and `kick_reopen` (188), both on, stamp `[defaults 2026-12-08b]` (the
      build 25 merge's numbers; 185-186 and `a` in the spec's own copy). Off: build 24 (the kill closes the session; the
      kick stands and the guest retries on its usual gaps).
    - **Log lines.** `boss_clear: the kill closed this session to joiners (+0x18 {a} -> {b}); opened again for the kept
      session ({n} entries kicked by the game)`, `... close to joiners skipped ({n} player(s) still arriving ...)`;
      `session_probe: roster add - SM +0x0C {a} +0x18 {b} +0x250 {c}, entry +0xE9 {own/arriving per entry}{; +0x18
      cleared}` (on change, 40); `session_probe: kick of {peer} by {branch} (session {id}, caller rva ..)` (40);
      `session_probe: kick of {peer} {ms} ms ago - reopening the world for {peer} (usc_reopen {n})`; `session_probe:
      member {kind} ...` with +0x150, +0x68, +0x141, +0x144, caller and 8 stack rvas, protocol, load step, block, ms
      after a load ended, last packet in/out, Steam P2P active/error, side link, SM +0x18 (the close adds the last 8
      kinds read and packets out; the lost timer its deadline; the waiting state its time limit, on change) (60); the
      host's MEMBER-LEFT adds the P2P close callers of the last 2 s and its block; guest `auto_session: refused by the
      host session (0x81040007 {ms} ms after joined) - waiting for a reopen (usc_reopen {a})`, `auto_session: the host
      reopened its world {ms} ms after the refusal (usc_reopen {a} -> {b}) - trying again` (or `no reopen seen`), and
      `auto_session: rejoined {ms} ms after the refusal ({w} ms waiting for the reopen, {j} ms joining)`. The
      HOST-SEND-PHASE line now reads "kick step (sends kind 6, the member's leave)".
    - **Open, answered by those lines in normal play:** who closes the transport on a travel drop (the disconnected
      callback's caller and stack, the close callers on the host); whether +0x250 is ever set; whether a kill ever
      skips its close (a player arriving at the kill).
    - Tests `session_join::tests::the_flag_is_restored_only_for_a_kept_host_session`, `kick_branch_by_return_site`,
      `reopen_only_when_quiet`, `a_refusal_within_2_s_of_joined_is_not_a_failed_try`;
      `boss_clear::tests::only_other_arriving_players_count`; `session_probe::tests::the_join_guard_sites_and_its_change_tables`;
      `features::auto_session::tests::a_refused_rejoin_waits_for_the_reopen_and_is_not_counted`;
      `solo_rules::live_default_tests::boss_clear_joinable_and_kick_reopen_sit_after_death_restart_driver` (adjacency only since the merge; the end and the stamp: `held_death_place_ends_the_table`).
    - **Review fixes (2026-12-08, built, NOT run in game).** (1) The roster-add line is written whatever
      `boss_clear_joinable` says; only the +0x18 clear needs the switch (off still names +0x18). (2) It is written on new
      values, a clear, or the same values again 5 s after the last line (`roster_line_due`), so every later rejoin gets
      its line (cap 40). (3) A pending kick is let go when the host, seen alone since the kick, has another player in the
      session again (`session_join::partner_back`): no reopen tears down a session the partner rejoined. (4) The
      refused guest's wait ends only on a new non-zero `usc_game` different from the one it saw at the refusal
      (`session_join::reopen_seen`); the reopen count alone no longer ends it (the host bumps it before its old session
      ends). (5) The member-state lines have two caps: the drop's kinds (disconnected, lost timer, state 3, lost, close)
      150, connected and the waiting state 30 (`drop_kind` / `member_cap`). (6) The lost line names the next state as
      the probes saw it: the next event of the same member in the frame tick's batch (`lost_next`), its +0x68 not read
      again (the member may be freed). (7) The host's MEMBER-LEFT part names the block of its last map exit (the trip
      origin, recorded at the frame tick's map-exit edge) beside its block now; the accept/set-up caller is written
      "accept/set-up ran (it may close nothing)" and the flush "deferred-close flush (list not empty)". (8) The relink
      line splits the time after the wait at the first game packet from the host (side-channel partner) read after it:
      "{a} ms to the host's first game packet (Steam relay connect), {b} ms from it to joined (handshake)". (9) The
      launcher's upload summary raises "member closed by transport" for a member-close line after a member-disconnected
      line. Tests `session_join::tests::only_a_new_game_session_ends_the_wait_for_the_reopen` (and `partner_back` in
      `reopen_only_when_quiet`), `session_probe::tests::the_join_guard_lines_stay_for_the_drop`,
      `logsend::tests::member_closed_by_transport_flag`; the auto_session test covers (4) and (8).
      - **Cross review of build 25 (2026-12-08, unit tests).** The "member closed by transport" flag pairs the
        disconnected and close lines by peer tag and skips a close after a goodbye (the partner's or this game's own)
        since that member's last close. Test `logsend::tests::member_closed_by_transport_flag`.

145. **A partner never blinks after a ride: ride-end resync, a flip watch, horses off the enemy floor (2026-12-08,
    built, NOT run in game; spec docs/plans/2026-12-08/03-partners-never-blink-after-a-ride.md).**
    - **Research 1 (static, read-only).** On an existing remote copy the four block words (+0x30 current, +0x34
      previous, +0x38 current origin, +0x3C previous origin) and the chunk position are written by the character
      block-change step `0x1403F67E0(chr, ground hit)` (wrapper `0x1403F7090`), which re-bases the copy through its
      vtable +0x170 when the hit's map differs. Two callers reach it on a remote copy: the sync reader (`0x1404DA000` /
      `0x1404E8450`, the sample's hit) and the ride link `0x140479980`, run by the ride module's update `0x140475CE0`
      every frame: a rider node in raw state 5 takes its horse's ground hit through `0x1403EFC40` after the partner
      lookup `0x1404F0A60`. A rider left linked to a horse copy in another block is re-based one way by its sample and
      back by its ride link each frame: lead (a). F2 is built (`ride_end_resync`); F1 (a word write) is not, its
      `words_disagree` rule is F2's early trigger and probe.
    - **Research 2.** In the 0x12 handler `0x140478580(rider, horse, message; kind byte +0x38)` the kinds are: 3 starts
      the mount (nodes 1 / 2, then 3 / 4); 5 finishes it (`0x140475190(dl=1)`: the ride module's +0x19E, which its
      update `0x140475CE0` turns into `0x140475720(dl=1)`: a rider node in raw 3 goes to 5, the horse's 4 to 6; raw 5
      is the only state where the ride link hands the rider its horse's ground: in the saddle); 6 starts the dismount
      (+0x19F: 5 -> 7, 6 -> 8); 4 ends the ride: with both copies active it sets the rider module's end request
      (`0x1404751B0`: +0x1A0 = 1), which the module's next update turns into the end of both nodes (`0x1404758A0`,
      state 0). With the horse copy not active a kind 4 only clears the pending ride word: the rider node keeps its
      rider state (half-detached). Only 4 and 6 open a ride end (`motion::flip::RideEnds`); 3 and 5 count as a mount.
      (Corrected in review: the first build of this item counted 5 as an end, which would have ended every partner's
      ride on this game one second after their mount finished.) A rider node seen in raw 7 with no end open also opens
      a dismount end (the message not read here). F2 calls the same end request on the rider's module when the rider is
      still linked 1 s after an end (3 s after a dismount start: its animation runs on the copy first) or its block
      word disagrees with the horse's 5 frames running; never while the node is in the saddle (raw 5) of an active
      horse copy, never after a mount or with one pending, only within 10 s; it checks the node's owner and the horse
      node's owner first. The horse copy goes to backread by itself: nothing is written to it. The 1 s / 3 s settle
      replaces the spec's "in the frame of the ride end": a normal dismount on a copy is still in a rider state (7) in
      that frame, and a kind 4 with both copies active is finished by the game's own update on the next frame.
    - **Research 3.** No safe single remote PlayerIns removal: the only path is the member-leave one, which on a host
      starts the game's own go-home. With no removal, the holder list (who keeps the copy's address across it) has
      nothing to guard; the survey of our modules found address holders that re-read each frame (partner_motion's
      `REMOTES`, horse_watch's ride tracks, retained to the frame's player set) and one that keeps an address
      (boss_rules' spectate target); the game's holders were not charted. `rebuild_players`' join wait builds only a
      member with no character here (its own rule), so it would not rebuild a copy still in the player set. F3b, the
      fallback, was then examined on the spec's own test, "a safe trigger", in both halves: (1) a fresh full state from
      the owner: our pose channel has no resend flag (none exists in any message), so a trigger needs a new message
      kind, and the owner's game has nothing fuller to send: its character is already updated every frame
      (`partner_full_update`, the owner's own copy of us likewise) and its samples already arrive at full rate (fast
      sync; the judge measured 54/s); (2) clearing this game's chase target for the copy: the target's offset is not
      charted (no safe trigger), and its effect, the next sample taken whole, is what the game's own chase snap already
      did about every second apply in both episodes without ending them. So the stop is on "no safe trigger" (and no
      effect). `copy_flip_rebuild` (191) is reserved: "reserved: not built in build 25 (see PORT item 145)". The rebuild
      decision is a log line only; the guard inputs of decision 4 were not built (nothing to guard).
    - **Research 4.** Yes: enemy_sync's forced passes send this game's own horse (a character this game runs, through its
      rider) every frame (live: "0x04 every 17 ms"). F4 send side: a hook on the sender's per-character test
      (`0x1404E2EBA`, 15 bytes: three tests and their short jumps; rbp the character, r15 zero skips it) leaves the own
      horse out of a forced pass while its last record is under 67 ms old (`motion::flip::own_horse_skip`). Receive
      side: `on_enemy_apply` leaves the floor off for an owner whose handle (+8) is another player's PlayerGameData
      +0x950 horse, only while its records come at the game's own pace (the previous apply 50 ms or more ago,
      `motion::flip::remote_horse_floor_off`): a build 24 peer still sends its horse every frame, and that horse keeps
      build 24's floor. The apply times and a 2 s apply rate are kept for the lines; enemy_sync's 5 s line counts the
      remote horse applies left off the floor and kept on it.
    - **Research 5.** No field in the logs on disk separates the bad ride ends from the good ones; the static candidate
      is a rider node still in a rider state with its horse's block unlike its own. F2 runs at every ride end that
      leaves the node linked, not only the bad ones.
    - **Changes.** Switches (the build 25 merge's numbers, after `kick_reopen`; 185-188 and `a` in the spec's copy): 189
      `copy_flip_watch` (probe), 190 `ride_end_resync`, 191 `copy_flip_rebuild` (reserved), 192 `horse_copy_vanilla_sync`,
      all on; stamp `[defaults 2026-12-08c]`. Merge: the ride-message and own-horse hooks go through
      `hook::place_jmp_back` (spec 07's recorded wrapper). `unseamless_core::motion::flip`: `flip_frame`, `FlipWatch` / `FlipNote` /
      `FlipAction` / `flip_action`, `words_disagree`, `RideEndView` / `ride_end_resync_due`, `rider_state`,
      `own_horse_skip`. horse_watch: the 0x12 handler hooked on entry (`RIDE_MSG_PROLOGUE`, 17 bytes, kept for the next
      frame), `ride_ends` each frame (ride-end lines, F2), `correct_ride_link` (F3's first step), `ride_link_text` /
      `last_ride_text`, the own horse handle and the other players' horses for partner_motion; "went inactive again"
      also with a riding state of `?` (with the watch on). partner_motion: `flip_tick` for every other player's copy
      (start, progress every 2 s, correction, 1 s look, decision, end with its cause: by the correction (no flip frame
      after it, the 1 s look's "stopped" in the same line) or by itself, a load its own line; 60 lines a session; the
      ride-end and resync lines of horse_watch have their own 40, written once per ride end), per-copy chase apply time,
      time base and snaps, the remote horse apply times, the 5 s window line also with 5+ origin shifts or 20+ snaps.
      enemy_sync: the timer hook notes whether the sender's call was forced; the own-horse skip hook.
    - **Prologues (check-source.cjs, automatic).** `RIDE_MSG_PROLOGUE` 0x140478580, `RIDE_END_REQUEST_PROLOGUE`
      0x1404751B0 (called, not hooked; byte-checked before each call), `OWN_HORSE_SKIP_PROLOGUE` 0x1404E2EBA. No jump of
      the image lands inside the moved bytes; none of them is hooked by another module.
    - **Mixed builds.** No new message kind. A build 24 peer still sends its own horse every frame; our copy of that horse
      keeps build 24's floor (the paced test above).
    - **Tests.** `unseamless_core::motion::tests`: `an_origin_shift_that_moves_both_is_not_a_flip`,
      `six_flips_in_half_a_second_trigger`, `a_rebuild_only_after_a_failed_correction`,
      `rebuild_limits_per_copy_and_session`, `disagreeing_words_need_5_frames`,
      `a_rider_left_linked_after_a_ride_end_is_unlinked`, `the_own_horse_goes_out_at_the_games_pace_in_forced_passes`,
      `a_mount_then_its_finish_is_never_a_ride_end`, `a_horse_sent_every_frame_keeps_the_floor`;
      `solo_rules::live_default_tests::phasing_switches_sit_after_kick_reopen`; horse_watch's
      `went_inactive_again` tests with the new argument.

146. **A boss intro belongs to whoever walks in: the walker controls and skips it, a near partner watches, a far one
    is left alone (2026-12-08, built, NOT run in game; spec docs/plans/2026-12-08/04-boss-intro-by-the-walker.md; owner
    rule R1 both ways, decision 7 "Research it").**
    - **Research before code (read-only, static analysis of 2.7.2.0).**
      1. Holds: the bank's play `0x140573C60` writes the instruction's first argument as the played id in every case
         read; the host's 0x68 carries it at +0xC. The id is taken from the instruction's arguments.
      2. Holds: the dispatcher (`0x1405692D5`) advances (`0x140585480`) only when the handler's al is non-zero; al 0
         returns with the event on the same instruction, asked again next step, no timer and no side effect on that
         path. The host-far hold is built on it.
      3. The 0x66 effect `0x140AA7FE0(scene)` sets scene +0xBC bit 0x40 only when 0x10 is set, and bit 0x40 is read only
         by the end step `0x140AA8420`: an early 0x66 never cuts a playing scene short. The 0x39/0x66 reads match by id.
         0x66 is sent only to games offering `INTRO_WALKER` (decision 12).
      4. Holds: a press `0x140A9E5D0` on a follower only marks scene +0x134; on the master the update turns the mark into
         +0x14C 0x200 and sends 0x39 to all. The host's call for a walker runs from its tick (game thread).
      5. Holds: the key guide (`0x140B03A2F`) is the only direct caller of `0x140A9E190`; its terms: manager +0xB8 set, a
         scene, the id match `0x140AA7E70`, +0x14C bit 1, and the follower test `0x1409FA6D0` false.
      6. Answered by design: the main player's and every copy's physics positions are one Havok frame on one game, so the
         near distance needs no tile shift; block-local places (PlayerIns `current_block_id` + `block_position`) and the
         open-world grid (256 m << scale, `follow_host::grid`) give the chunk test (core `nearby`).
      7. 2009[8] (Lua 4111) stays vanilla in both cases; its script was not read further (open, harmless: the host keeps
         it either way).
      8. The logged dumps on hand (boss_start's test lists): Godrick 10002810 (2002[11] at 41, its test at 40), Margit
         10002860 (2002[11] at 30, its test at 29, not the 2009[8] test at 27), the cave 31032810 and the fog 9005800 (no
         intro). Intros outside the recognised starts stay vanilla; Margit's first encounter starts by a 3[3] distance
         test before its 3[2] (see 5 below).
      9. Stop rule applied: the consumer `0x14058A4B0`'s queue entry layout is not proven, so no rewrite; a 0x68 whose
         event already holds the guest's stored wait is never dropped (vanilla), and the orphan guard returns 1 only for a
         0x68 this game dropped.
      10. Holds statically: the owner setter `0x140C96BB0(MOM, &block, &owner)` takes any member (owner 0 or a non-member
          erases; size < 0x80 sets the pair, then the own set gains the block when the owner is this game's id
          `0x140256000`, else loses it); the game's own transfer `0x140C978F0` checks membership (`0x140C975C0`), sets it,
          and broadcasts 0x36 {owner, block}; the host's unload `0x140C96370` hands a block it owns to a member that has
          it loaded (`0x140C977A0`); the notice reader `0x140C97A40` transfers an unowned block to a guest that asked
          (type 8) and applies 0x36 on a guest. Vanilla ER supports guest-owned blocks; only `solo_rules::
          claim_own_blocks` re-claims.
      11. **Breaks the design (stop):** a guest's 2002 always waits (lobby 6), so the walker guest's intro cannot play as
          master on its own game; the warp branch is chosen by the 1003 world test BEFORE the 2002, so a grant asked at
          the 2002 comes too late; and whether the AI, bar and defeat script run on a guest owner cannot be shown
          read-only. `far_boss_on_guest` (switch 196; 188 in the spec's copy) is reserved; decision 7's fallback ships.
          Review (2026-12-08): the first two are not stops by themselves (decision 7 already has the walker wait at its
          2002 for the grant, and the grant could be asked when the walker is recorded at its region test). The stop
          rests on the third: no event's world tests (2009[6], 2004[28], 1003[12..14], 3[26]) could be shown to run the
          boss's AI, bar and defeat script on a guest owner, so research 11's per-event fallback had no event to list
          either way. Left to the owner: ship the grant unproven behind the switch, or keep it reserved; the fallback's
          own "who runs the boss" is logged in normal play (boss_watch's guest-start line, below).
      12, 13. Rest on the far fight (not built): in the fallback the host's own game runs the boss after the hold, so the
          kill and the held events are vanilla.
      14. Holds statically: the host's block load `0x140C96130` claims only an unowned block (a guest queues a notice
          instead) and its unload touches only pairs it owns. (No grant is made in build 25.)
      15. Partly answered: CanWarp `0x1407C6040` reads one term, the player's SpEffect state 0x116; a far boss is not
          "near" the host for the grace's enemy test. Not read (open): whether the released boss event puts state 0x116
          on a far host, and the rest command's terms; no line names a refused travel yet. `boss_intro::far_fight_term`
          is pure and tested only, and the host's bar of that fight counts as elsewhere until it enters (decision 8).
      Distance start (decision 5): no game lookup of a distance test's other entity (+0x2C / +0x30, a region or a
      character id) was found, so a guest copy cannot be measured against it; `boss_start_distance` (switch 195) is
      reserved and its probe line ships. Review: the test's own routine (`0x14057B6F0`) resolves both ids through the
      game's generic entity-distance routine (`0x1405E3480` / `0x1405E3520`, on to `0x1405E42B0`), which handles several
      entity kinds; calling it for a guest copy needs that copy's entity id or its inner resolver, neither proven.
      Open: the spec has no stop rule for decision 5, so the reservation needs the owner's agreement.
    - **What ships (live switches 193 `intro_by_walker`, 194 `intro_far_none`, reserved 195 `boss_start_distance` and
      196 `far_boss_on_guest`; all default on; stamp `[defaults 2026-12-08d]`; the build 25 merge's numbers, 185-188 and
      `a` in the spec's copy).**
      - `boss_intro.rs` (new) takes over cutscene_watch's two log hooks as `Retn` hooks (one hook per site): the bank-2002
        handler (20 bytes moved, its float forwarded from xmm1) and the skip `0x140A9E5D0` (18 bytes); cutscene_watch's
        lines run from them. A third `Retn` hook on the prompt check `0x140A9E190` (18 bytes). Called, byte-checked: the
        0x68 send `0x140CA39A0` (checked before cutscene_watch's log hook goes on it), the send to all `0x140CB2450`
        (0x39 / 0x66, 4 bytes), the id match `0x140AA7E70`.
      - Host: boss_start records the walker (the guest copy whose region test it answered) and the host's own body; the
        warp test whose covered range holds the intro's 2002[11]/[12] (core `fog_rules::covers_intro`) answers "another
        world" for a guest walker (solo_rules' "is my world (now)" hook): no warp, no pull. At the 2002 the near test
        (decision 2; the walker's copy as this game draws it is the anchor): near -> the game's own handler, notice 62
        (host_sees 1), the walker controls the skip, the host's prompt withheld; far toward a guest offering
        `INTRO_WALKER` -> notice 62 (host_sees 0), the host's own 0x68, al 0 each step until the walker's scene ended, no
        scene within 5 s, the walker gone or 180 s, then al 1 and 0x66 {id}; a guest offering nothing (or any game in
        the session without the bit) -> the game's own handler, a viewer with no warp. The recognised starts asked in
        the last 3 s go to the guests as kind 65 (on change, only when every peer offers the bit).
      - Guest: a host 0x68 for a known start is answered 0 in net_trace's read hook when its event does not run here or
        this player is far (decision 3); never when the notice names this player or its own wait is stored. Its own 2002
        for a dropped 0x68 returns 1 with no wait (orphan guard). A walker's prompt is given when only the follower test
        failed; its press (not the map exit) goes to the host as kind 63 (the host calls its own skip when it plays the
        id, else sends 0x39); no skip bit within 0.5 s -> the guest sets its own +0x14C 0x200. Its scene's start and end
        go to the host as kind 64. A first walk into a boss fog whose block the host's place and start list show it has
        not loaded is refused: the vanilla phantom fog and "This boss wakes only while the host is in this area" (once
        per fog, load and 30 s).
      - `boss_rules`: a bar of a fight this host was judged far from and has not entered counts as elsewhere; the host
        confirms a guest's lone death in a fight it is not in (fresh place dead + fight, nobody else's place alive in that
        fight) with the kind 51 notice, once per guest death. `solo_rules::reset_busy`: a guest whose own fight is on
        defers following the host's reset. `follow_host`: a guest's follow of the host's move waits for its own fight to
        end. `combat_caps`: `INTRO_WALKER` = 32 offered with the switch on and the 2002 hook in; `peer_caps`,
        `every_peer_offers`. Core: `nearby`, `boss_intro`, `wipe::{PlaceView, counts_for_hold, down_or_out,
        host_confirms_absent_fight}`, `boss_start::HostWait::HoldUnknown` ("hold state unreadable").
    - **Spec 01's side (wired at the build 25 merge, item 143):** `gate_start`'s own-death branch and the death driver
      call `counts_for_hold` / `down_or_out` through `boss_rules::counts_for_hold_here` / `down_or_out_here`, and
      `walker_rule()` reads 193. The host's absent-fight notice also lets the lone walker's guest act on the wipe. Merge:
      the core `nearby` file is this spec's (spec 09's copy of the rule folded in: a non-finite distance reads as
      unread); the three `Retn` hooks go through `hook::place_retn`; the hello bit 32 sits beside spec 05's 16 (`ALL` 63).
    - **Mixed builds.** A build 24 game offers no 32: no notice, skip, phase or start word is sent while one is in the
      session (the words are broadcasts); kind 66 is never sent; a build 24 game that gets one logs one unknown-kind
      warn and ignores it.
    - **Log lines (20 a load, 100 a session per kind).** `boss_intro: event {E} 2002[{i}] cutscene {C}: walker ...;
      here {near|far} ({d} m to the fog, block ..., pos ...) - {played|held, sent by the mod|viewer, no warp|vanilla}`,
      `boss_intro: event {E} index {i}: world test answered another world (walker {p}) - no warp`, `boss_intro: 0x68
      ...`, `boss_intro: host far - ... start held` / `start released after {s} s ({why}); 0x66 sent`, `boss_intro: skip
      prompt {given to this walker|withheld from the host|given back (...)}`, `boss_intro: skip from {p} for {C} - ...`,
      `boss_rules: bar of far fight {E} counted elsewhere`, `boss_rules: absent-fight wipe confirmed for {p} ...`,
      `solo_rules: world reset deferred (following the host's rest) - this game's own boss fight is on`, `follow_host:
      offer held - own boss fight on`, `boss_start: distance start by another player: ...` (probe).
    - **Tests.** `unseamless_core::nearby::tests` (5), `wipe::tests` (6 new), `boss_intro::tests` (14, with
      `covers_cutscene_on_10002810_and_10002860`), `boss_start::tests::host_ready_with_a_none_hold_waits_unknown`,
      `combat` caps tests, coop `boss_intro::tests` (2), `solo_rules::live_default_tests::
      intro_switches_sit_after_horse_copy_vanilla_sync` (adjacency only since the merge; the end and the stamp: `held_death_place_ends_the_table`), `hook::tests` (three new rows).
    - **Open, answered by normal play's lines:** the near distance (50 m, every line logs it); whether the guest walker's
      scene resumes from the host's own 0x68 when the host is far; the prompt's re-check on the walker.
    - **Review fixes (2026-12-08, 21 findings; NOT run in game; spec "Review of the build").**
      - Guest 0x68: a guest whose own body made a test of one of the host's listed boss starts true keeps it for the load
        (`record_own_walk`); core `anchor_for_0x68`: own walk or a notice naming this player -> never dropped; a notice
        naming another walker -> judged against that walker's copy; else the host's. Drop records last the whole load
        (`keep_drop`). Line "0x68 for {E} queued with no wait - resumed after {t} ms" (research 9's stop rule).
      - Host-far hold: answers 0 on a busy lock or an unreadable event while held (lock-free hold word); "no scene" counts
        5 s from the host's own 0x68 and never after a reported start; once the walker's scene started the host sends
        0x66 {id} (research 3: harmless early, frees the follower's end step), again at the release.
      - Decision 8: the host counts as entered once its block is in the fight's chunk and it comes within 50 m of the
        bar's boss character (`entered_by`).
      - Decision 9: the host confirms a far fight's lone walker death by its own reads (`absent_walker_wipe`; the place
        path never fired: a dead guest's place says alive, fight off); kind 51 names its target (`blocks|p{word}`, core
        `absent_text` / `split_absent` / `notice_names_me`); a build 24 game cannot read those blocks and ignores it.
      - Decision 11: follow_host's held move and the deferred reset only for a fight this guest walked into (the host's
        notice named it this load; never the Scion's scripted loss), the move held at most 20 min. The walker guest is
        told "The host left this area - the boss fight ended" when the host's block no longer holds the fight's.
      - Kind 65 carries the host's own block (`starts1 {list} @{block}`), so the refusal and that message have a fresh
        host block (places come only around deaths).
      - Decision 12: `INTRO_WALKER` only with the 2002, prompt and skip hooks and the id match in.
      - Switch off at start: `intro_by_walker` off in the switch file installs none of boss_intro's hooks; cutscene_watch
        puts back build 24's log-only hooks on every site boss_intro did not take (boss_intro's guards, the 2002 one
        gated by `melina_watch` as in build 24).
      - Log: boss_watch's guest-start line (once a second for 10 s on the host: each bar boss's anim, HP and AI target;
        "no AI of this game" = its AI does not run there).
      - Still open: decision 7 and decision 5 (owner decisions above), research 15's 0x116 and rest terms, and a lone
        walker's hold when the host was near (spec 01's `counts_for_hold` wiring, done at the merge, item 143; NOT run
        in game).
      - **Cross review of build 25 (2026-12-08, static and unit tests, NOT run in game).** (1) No absent-fight notice
        within `wipe::ABSENT_AFTER_DEFEAT` (30 s) of a boss defeat the host saw (`ABSENT_DEFEAT`; a guest dead after a
        kill says "dead, fight" for its own 15 s tail). (2) One host-far hold at a time (`second_hold_refused`): a second
        far intro in the same load runs as build 24 did; the hold-gone branch clears `HOLD_EVENT` only while it names
        that hold (`clear_hold_atomic_for`). (3) Decision 9 at spec 01's call sites only in a boss fight (item 143).
        Tests `wipe::tests::a_kill_holds_the_absent_fight_notice_back`,
        `boss_intro::tests::a_second_far_hold_waits_for_the_first`. Still open: decision 5 (a guest alone and a
        Margit-type distance start, no message to the guest).

147. **One parry verdict: the parrier's game decides, the enemy's owner applies the stagger (2026-12-08, built, NOT run
    in game; plan docs/plans/2026-12-08/05-one-parry-verdict.md; owner: "The guest appeared to land parries, but they
    still took the damage from the boss.").** Unstops item 141 with the answers below. Live switch `parry_claims`
    (197, after `far_boss_on_guest`; 185 in the spec's own copy), default on, stamp `[defaults 2026-12-08e]` (`a` in the
    copy). Off (or off in the switch file at start: neither hook placed): build 24 (vanilla copy-parries,
    claim words logged as `would apply`).
    - **Research before code (static, 2.7.2.0, read-only; addresses and words only).**
      - **R1, slot 9 (answered; the primary holds, the may-hit fallback is not needed).** `0x140444E30` is slot 9
        (+0x48) of all three damage-module vtables: `CS::CSChrDamageModule` `0x142A3BA90`, `CS::CSEnemyDamageModule`
        `0x142A3C0D8`, `CS::CSPlayerDamageModule` `0x142A3C3E0` (the player module's slot 9 is the same function; slot
        7 differs: `0x14044D130` vs `0x140445650`). Arity 3 (rcx = the parried's damage module, rdx = the parrier, r8 =
        the damage struct); a bool in al. Its verdict register r14b is set to 0 at the start and to 1 only after
        `0x140445FA0` succeeds (`0x1404452A4`); every false exit returns r14b = 0 through `0x140445470`, and a kind other
        than 0x40 leaves early. When the module's +0x98 debug record is non-null it is filled with diagnostics (no game
        state). Its callers through +0x48: the hit test's parry block (`0x14044B538`, return `0x14044B53B`; false ->
        `0x14044B57B`, the same return-0 exit as the parrier-flag, may-hit, bit-10 and range tests) and its force-parry
        block (`0x14044B2E5`, return `0x14044B2E8`); no other. The [rsp] filter keeps the force-parry block vanilla. The
        prologue `4C 8B DC 55 53 56 41 56 41 57 49 8D 6B A8 48 81 EC 30 01 00 00` (21 bytes) has no relative operand
        (the next instruction is the first rip-relative one); no relocation under it.
      - **R2, the apply point (answered; the primary holds).** The hit test `0x14044AF50` has one call chain
        (`0x14051BF00` <- `0x14051BFF0` <- `0x1405247B0`); `0x1405247B0` is reached from the damage manager's
        DmgMan_Pre task (`0x140528F40` -> `0x140523780` -> `0x140525CC0`, registered with CSTaskGroupIndex 120 by
        `0x140526F40` on the object at `0x143D6D408`, its hit instances serially) and DmgMan_Post (`0x140528E00` ->
        `0x140523630`, index 122); 16 shape-cast tasks use 121. The 0x0F remote-hit receive `0x14050F520` is called
        from one place, unconditionally, every frame: WorldChrMan's task `0x140511320` (at WorldChrMan+0x1EE30,
        registered with index 64, WorldChrMan_ChrNetwork, at `0x14050B945`; return `0x14051137C`), whose rcx is
        WorldChrMan. Task groups run in index order, so 64 is serial with and before 120-122 in the frame; inside the
        receive the game itself builds a damage struct (constructor at `0x14050F7F6`), resolves characters with the
        sibling lookup `0x140508E00` and applies with `0x140444BD0`. The apply point is a jmp-back hook at the receive's
        entry (prologue `48 8B C4 55 57 41 54 41 56 41 57 48 8D A8 88 FD FF FF`, 18 bytes, no relative operand). The
        struct: 0x270 bytes; the force-parry block's own sequence is constructor `0x1405294B0`, kind 0x40 at +0x34,
        +0x25E = 0x0101, slot 7 of the parried's damage module (modules+0x98) with rdx = the parrier, latch +0x214 |= 0x10
        on the parried's action-flag module (modules+0x8), destructor `0x140529660`; everything else at the
        constructor's defaults (+0x1C0 is a runtime default from .bss).
      - **R3, the base layer (not charted: fallback used).** The SDK's time-act module charts a 10-entry anim queue (id,
        play time, length) and its read/write indexes, no layer field; the hit flinch 2009000 replaces the attack id in
        the read slot. Fallback built: overlays learned from data (`combat::Overlays`): a play that starts within 80 ms
        after a hit on that enemy type on each of its first 3 starts, keyed by (ChrIns `character_id`, animation),
        `combat: overlay learned: {type}, {id}` once.
      - **R4, the side channel (park/unpark safe; no per-message NoNagle: fallback used).** The driver loop owns its
        thread and only waits in that one place; `park_timeout` returns at the timeout or at an unpark, and a token
        left by an unpark while the loop runs makes the next park return at once (one extra pass, harmless; so does any stray unpark). The
        Transport sends bytes only and steam.rs sets one flag set (`SEND_RELIABLE`) for every send, so kinds 49/50 get
        no NoNagle of their own. Built: `park_timeout`, an unpark from `progress::report` for kinds 49/50, and the 8 ms
        poll while a sole pair is in a fight or a candidate enemy is near.
      - **R5, copy to peer (answered).** `show_players::copy_views` maps each copy's ChrIns to its Steam id without a
        game call; the tick stores the copies whose peer has the `PARRY_SOLE` pair in atomics (address, peer), which
        the slot-9 hook reads with the player-vtable check. Fallback not needed.
      - **Stop rule: not applied** (R1 and R2 both hold; fallback C not needed).
    - **Changes.** New `parry_sole.rs`: the `Retn` hook on slot 9 (`combat::suppress`: returns 0 without calling the game
      only at the parry block's call, for a copy whose peer has the pair, on a non-player character this game runs, with
      the switch on and the breaker not tripped; else forwards rcx, rdx, r8; `hook::RETN_ARITY` row `parry_sole: enemy
      slot 9 (parry test)` 3/3); the apply point hook (each pending claim checked again: age (500 ms), the switch, the
      enemy by handle and its class, runs here, HP, the throw node, the latch, a parry mark since the window, the
      claimer's copy by handle (a player class, not the main player), the enemy's damage module owner and vtable
      `CSEnemyDamageModule` whose slot 7 is the hit function, the constructor and destructor bytes; then the
      force-parry sequence above, the destructor behind a drop guard, our own parry mark). Install order: the
      constructor/destructor bytes, the apply point, then slot 9 (slot 9 of all three vtables must be the function);
      never suppression without the apply point. `combat.rs`: `caps::PARRY_SOLE` = 16 (in `ALL` and `names`),
      `Offers::{sole_hook, sole_apply, sole_tripped}`, `Refuse::{AlreadyParried, ApplyLate, ApplyUnsafe}` appended
      (codes 13-15), `SeenClaims`, `Ring::parry_window_start`, `Ring::newest_play`, `window_from`, `already_parried`,
      `scripted`, `in_throw`, `sole_check`, `SoleGate`/`suppress`, `Breaker`/`Trip`, `Overlays`, `Delays`.
      `claim_watch.rs`: dedup, the sole path in `received` (decision 4, the queue, the answers after the result), the
      overlays and ever-parryable plays from the record, the 10-frame stagger watch and the breaker, the claimer's
      own-hits line, the carrier delay line, the fast-poll flag. `combat_watch.rs`: parry marks (a 32-entry lock-free
      ring written by the hit hook at the parry and force-parry sites and by our applies), the off-tick count per hook,
      hits on enemies to the overlay learner. `combat_caps.rs`: offers 16, the per-copy `PARRY_SOLE` pair (`sole_with`,
      `any_sole`, `own_offers_sole`), a pair line `one parry verdict with {peer}`. `coop.rs`/`progress.rs`: park/unpark.
      `solo_rules.rs`: `ParryClaims`, `live_parry_claims`, `parry_claims_off_at_start`, the install.
      `scripts/port/check-source.cjs`: the four prologues (slot 9, the receive, the constructor, the destructor), slot 9
      of the three vtables and slot 7 of the enemy one, the two slot-9 call sites (`ff 50 48`, inside the hit test), the
      task's call of the receive, an arity row.
    - **Mixed builds.** Build 24 never offers 16 and its `caps::ALL` (15) drops it from our hello, so with a build 24 peer
      both directions stay exactly build 24 (the would path keeps build 24's checks and codes). A third player without
      the side channel stays vanilla (its copy is never in the snapshot).
    - **Log lines.** Claimer: the claim line, `... says applied|refused ({why}) (lead) after {ms} ms`, `combat: parry
      claim {N} own hits by {H} between the parry and the stagger's arrival = {k} (...)`. Owner: `combat: parry claim {N}
      from {peer} applied: enemy {H}, play at apply {p} ({ms} ms in), arrival {ms} ms after T, apply {f} frames after
      arrival, pending reaction {r}, stagger play {X} after {ms} ms` or `..., no stagger within 10 frames`; `combat:
      parry claim {N} stagger play {X}: bit-10 frames {b}, parry marks {m} during it (expect 0)`; `combat: copy parry
      left to {peer} (enemy {H}, anim {A} ({ms} ms in), copy parry anim {A} age {ms} ms)`; `combat: claim {N} refused
      scripted: play {X} (parryable ever: yes|no) cutscene y|n (...)`; `combat: claim {N} refused already parried: ...`;
      `combat: claim {N} from {peer} refused ({why}) ...`; `combat: claim {N} from {peer} again ... - ignored`; the
      breaker's one warn line `combat: one parry verdict off for this session ({why}); ...`. Both: `combat_watch: hook
      calls off the tick thread this minute: hit {a}, gate_read {b}, send {c}`; `parry_sole: thread of the parry test
      (slot 9) / the 0x0F receive / the first apply = {id} (the game tick's: {id})` once each; `combat: claim carrier
      delay this minute (arrival after T): min / median / max (n)` in fights. All budgeted (4 a second, 300 a scope).
    - **Deviations (also in the plan's Implementation notes).** No step-0 `place_*` wrappers exist in this tree, so
      ilhook is used directly with byte guards; the damage struct follows the force-parry block (constructor defaults,
      kind and the parry bytes only); the breaker counts misses in a row (a reaction resets it); bit-10 frames during our
      stagger are logged, only a parry mark (not ours) trips the breaker; the apply point refuses a claim queued more
      than 500 ms (`not applied in time`) and the tick answers that after 1.5 s with no result; new refusal codes are
      appended, never sent to build 24.
    - **Tests.** `unseamless_core::combat::tests::{suppress_only_for_a_fresh_sole_peer_at_the_parry_block,
      already_parried_by_the_bit10_window, scripted_by_play_not_time, throw_refused_by_the_node,
      breaker_after_two_applies_with_no_reaction, dedup_by_peer_boot_seq, a_build24_hello_keeps_vanilla,
      overlays_are_learned_from_three_starts_after_a_hit, carrier_delays_are_min_median_and_max}`;
      `parry_sole::tests` (4), `claim_watch::tests` (3 new), `combat_watch::tests::parry_marks_are_kept_per_enemy_and_
      the_off_tick_count_per_hook`, `combat_caps::tests::one_parry_verdict_holds_with_every_member_that_offers_it`,
      `progress::tests::only_the_parry_words_wake_the_driver`, `solo_rules::live_default_tests::
      parry_claims_sits_after_far_boss_on_guest_and_starts_on` (197 after `far_boss_on_guest`; the table's end and stamp are pinned by
      the newest switch's test). Merge: `caps::ALL` is 63 with spec 04's 32; `a_build24_hello_keeps_vanilla` checks that
      build 24's parse drops both; parry_sole's two hooks go through `hook::place_*` and its byte check through
      `patch::code_matches`.
    - **Open, answered by the logs in normal play:** the apply's thread (logged once) and its reaction (the stagger
      line); multi-hit swings (the own-hits line); whether any parried-stagger or phase play carries bit 10 (the
      during-stagger line); the carrier delay with park/unpark and the 8 ms poll (expected about 60-110 ms).
    - **Review fixes (2026-12-08, static and unit tests, NOT run in game).**
      - Our own apply no longer teaches the overlay learner: the apply's slot-7 call is the function `combat_watch`
        hooks, so its hit (no site, kind 0x40, the parry bytes) went to `on_hit_taken` and the stagger it starts counted
        as "after a hit"; three applies learned the stagger as an overlay, after which every apply read as "no stagger
        within 10 frames" and the breaker tripped. Now `parry_sole` marks its thread around the slot-7 call
        (`applying_on`), `combat_watch::feeds_overlay_learner` drops that hit and any parry-shaped one (the hit line says
        `one parry verdict apply`), and the record never counts a play that starts within `PARRY_START_NEAR_MS` 250 ms
        of a parry mark on that enemy as after a hit (`combat::parry_near_start`).
      - The suppression needs a live side channel: `combat::sole_link_live` (linked and heard within `LINK_FRESH_MS`
        3 s, about three heartbeats; `coop::heard_ago_ms` from the driver's pump). A silent or lost channel empties the
        slot-9 snapshot at the next tick (vanilla copy-parries) instead of after the hello's 90 s; one line per edge
        (`combat: one parry verdict: the side channel is silent or lost ...` / `... heard again ...`).
      - A claim older than `CLAIM_MAX_AGE_MS` 1 s at arrival (shared clock only) is refused `not applied in time` with
        `arrived {ms} ms after the parry`: a word the reliable carrier held through a stall no longer staggers a later
        swing.
      - Queueing takes the lock blocking (the apply point holds it for a `mem::take`); only a full queue (16) or no
        apply point refuse, logged with their own words, not as a carrier stall.
      - The per-enemy maps (types, ever-parryable plays, last hits) empty at each load and the session's end and, when
        full, give a slot of an enemy that is no longer a candidate (`room_for`); before, after 64 enemies every new
        one read as never parryable and its combo claims were refused `scripted`.
      - The overlay learner's hit records reach claim_watch's inbox only while a pair has one parry verdict, one per
        enemy (the newest), and never into its last 16 slots (`admit`), so hits on many enemies in one frame cannot push
        out a parry, a claim or an answer.
      - Tests: `combat::tests::{a_claim_older_than_a_second_is_late, the_suppression_needs_a_live_side_channel,
        a_play_right_after_a_parry_mark_is_its_reaction}`, `combat_watch::tests::our_own_apply_is_not_a_hit_for_the_
        overlay_learner`, `parry_sole::tests::a_claim_is_refused_only_by_a_full_queue`, `claim_watch::tests::{the_per_
        enemy_maps_take_new_enemies_when_full, hits_on_many_enemies_never_push_out_a_parry}`. No switch, wire format or
        hook changed.

148. **Spirit Ashes in co-op: the rebirth monuments open in a session, a guest's spirits get a spawn slot, and a
    partner's create never removes a player's own spirit (2026-12-08, built, NOT run in game; spec
    docs/plans/2026-12-08/06-spirit-ashes-in-co-op.md; owner: "The host and guest was also unable to use spirit summons.
    It was grayed out.").**
    - **Research before code (static, read-only, eldenring.exe 2.7.2.0).**
      1. `0x140493780` (the 6-entry first-free search) has one caller, `0x14050D8C0`, always on the WorldChrMan
         +0x10F90 set, reached from `0x140508030` (map and Torrent spawns at `0x140AFE300`, `0x140B0354A`,
         `0x140B091A0`). Spirits never use it: the own spawn (`0x1404BAF80`, from BuddyGenerator `0x1404BBEB0`)
         takes `0x140493460` on BuddyMan's own set (`[BuddyMan+0x30]`) at index (slot + 2) x 10 + a rolling counter
         (`[BuddyMan+0xBC]`), searching that player's 10 entries only; a copy is created at its explicit handle
         (`0x1404932F0`, -1 refused). The slot is `0x140CB0870` (its only caller is the spawn): 0 for a host or out of
         a session, else `SessionManager+0x230`, which read 255 on every game in every build 24 session; 6 or more
         refuses the spawn (`0x1404BB587`). So a guest's own spawn could never succeed, and with distinct slots two
         players' spirits never share an entry. Decision 4 (descending picks on +0x10F90) is dropped: it would only
         move Torrent's entries; its aim (no collisions) comes from giving the guest a slot of its own.
      2. The no-free exit is per member: the generator loops over the group and skips the create for a member whose
         spawn returned null; the others spawn. Decision 5 holds as written (the later summon takes the room left in
         its own block), and since every player has its own 10 entries, one player's summon can never take another's
         room: no copy is hidden and nothing is yielded. The fallback (yield copies) is not needed and not built.
      3. The group count comes from a list the generator builds from the BuddyParam rows; not traced further (the
         fallback): the request line logs the real number of new own spirits after each summon.
      4. The stone setter `0x1404B8130` is only given the talking entity (talk command 122, `0x140EAAEB4`), never 0
         or -1; +0x38 only latches until the next load makes a new BuddyMan. So the stateInfo-373 answer also needs
         the monument's own fresh "near" answer (env 214 = 1 within 2 s).
      5. `0x14068F310`'s other uses of the summon state for goods types 7/8 are "state 2" (this ash is out: call back)
         verdicts; the other verdicts near them are the row's generic flags and the chr-type check build 24 already
         patches. No other session gate found; the bell-state line names any input still missing.
      6. The talk command executor's +0x18 is the running talk's ESD id (grace_gift's executor hook, docs/plans/2026-12-06/13): the stone setter
         and the stone flags read it through `flag_sync::talk_esd_running()`.
      7. Env 234's case (`48 8B C8 E8 AD 04 00 00 E9 F3 CF FF FF`, 0x140EA766B) and the 373 test
         (`BA 75 01 00 00 48 8B 88 78 01 00 00 E8 ? ? ? ? 84 C0 74 10`, 0x1404B743C) are unique (check-source scans
         both patterns).
      8. Not researched (open): research 1-2 leave no way for a spirit to be missing on one game except an entry still
         held there (a leaver's copy not yet cleaned up, or two guests on one slot with an older host); that create
         is dropped and its line names the owner handle and says "research 8 not done: whether its hits land on this
         game's enemies is unknown"; it comes back by `KIND_SPIRIT_ROOM`.
    - **Built (live switch `spirit_stones`, default on).** solo_rules' talk question hook asks
      `features::summons::talk_answer` in a session: a monument's (ESD 2000, or one that asks 206/207/214) env 234 reads
      0 (lines #1-5, then every 10,000th); any other script that asks env 234 is logged once per ESD id. Hooks:
      the stone setter's entry (`0x1404B8130`, the stone, time and ESD id), right after the 373 test (`0x1404B744D`:
      al = 1 only for the stone a monument's command set, in a session, the monument saying near within 2 s, the
      effect never seen with that stone, 1 s after the set; never in solo). Talk flags set while a monument's
      command runs stay local (flag_sync). Off: build 24.
    - **Built (live switch `spirit_slots`, default on).** A hook right after the spawn's slot call (`0x1404BB585`):
      a guest's answer 6 or more becomes its slot 1-5 (rank among the session's guests by Steam id; host 0 as the game
      answers), so its own spirits spawn into entries (slot + 2) x 10 .. +9. spirit_share's create read: a character
      at the handle is deleted first only when it is a spirit copy filed under the packet's owner; this game's own
      spirit, main player, another owner's copy or any non-copy (Torrent) keeps its entry and the create is dropped;
      for an own spirit or another owner's copy the handle waits, and once it frees this game sends progress kind 67
      `KIND_SPIRIT_ROOM`; the owner then sends its live creates again (the existing re-send). Off: build 24.
    - **Probes (log only, about 200 lines a session):** `summons: stone {e} set by talk ESD {id} (command 122) - was
      {old}` / `stone cleared`; the bell state on change (BuddyMan +0x20/+0x24/+0x38/+0x3C/+0xB4/+0xB5/+0xE4, stateInfo
      373 yes/no from the game's own test, the summon state for any goods, the lobby, the slot; the game's functions
      are called only while a stone is set or a request is pending); `SpEffect rows with stateInfo 373: [...]` once;
      `talk ESD {id} block {b} asks env 234 ...`; `stone {e} set but stateInfo 373 missing in a session - answered
      yes`; `this guest's own spirits use slot {s}`; `spawn slot: the game's answer 255 -> {s}`; `own summon request
      SpEffect {id} -> active {a}; own spirits {k} -> {k2} (new {n}), own block ...: {used} used, {free} free;
      partners' copies {c}`; spirit_share: `create for handle {h} dropped: the entry holds ...`, `copy {h} 1 s after
      its create: here, team {t}, owner {o}`, `own spirit {h} removed: delete sent from rva {r}[ - a member joined or
      left in the last 2 s]` (a new log-only hook on the delete send `0x140CA1110`, 14 bytes checked), `spirit room
      sent` / `spirit room: ... live creates sent again`. The env 234 case is resolved at install (the global fallback
      ready, not applied).
    - **Mixed builds.** Decisions 1-2 are local. A build 24 guest's spawn is still refused by its slot (it sends no
      creates); a build 24 host keeps its slot 0 and build 24's create read (which can delete only at a colliding
      handle, impossible with distinct slots). Kind 67 is logged and ignored by build 24.
    - **Open, answered by normal play:** whether env 234 = 0 leads ESD 2000 to command 122 (the talk data was not
      unpacked); whether 373 comes from the monument or our answer opens it; whether the guest's spirits appear on the
      host at its slot's handles; how copies behave (AI, leader).
    - **Tests:** `unseamless_core::spirits::tests` (`stone_esds_are_learned_from_206_207_214`,
      `rewrite_only_234_on_a_stone_in_a_session`, `answer_373_after_1_s_only`, `a_guest_takes_its_own_block`,
      `own_spirit_or_horse_is_never_deleted_by_a_create`), `flag_sync::tests::stone_flags_stay_local`,
      `solo_rules::live_default_tests::spirit_stones_and_spirit_slots_sit_after_parry_claims` (198-199 after
      `parry_claims`, stamp `[defaults 2026-12-08f]`; 185-186 and `a` in the parallel copy). Merge: the delete-send and
      summons hooks go through `hook::place_jmp_back`; kinds 67 and 69 are this item's alone.
    - **Review of build 25 (static, the same day; supersedes the lines above where they differ).**
      - The near answer: `talk_answer` kept one last-asked env 214 answer, but several monuments' scripts ask in the
        same round with different answers (build 24 host log: five ESD 2000 scripts in one block at 07:54:33, three
        blocks at 07:57:05-25). Now any monument's 214 = 1 within 2 s counts (`NEAR_AT` only).
      - The guest's slot: the rank by Steam id could differ between games while a member list settles. Now the host
        gives each guest a slot (`spirits::assign_slots`: sticky while the guest stays, lowest free 1-5 to a new
        guest, a freed slot cools `SLOT_REUSE` 10 s) and sends it as progress kind 69 `KIND_SPIRIT_SLOT` (id = the
        guest's Steam id folded to 32 bits, who = the slot; at each change and every 5 s). A guest uses the host's
        word; with none after 10 s as a client (a build 24 host) it ranks itself once the member list has been the same
        5 s (`spirits::choose_guest_slot`, line "the host sent no spirit slot in 10 s"). A slot change while own
        spirits are out is logged. Kind 69 reaches a build 24 game as an unknown kind (its line names the sender's
        `who`, here only the slot digit).
      - The bell probe: the summon state and the stateInfo test are called only with no load of this game
        (`join_speed::in_load`), an active main player (`sdk::with_active_main_player`), a SpEffect module that is
        set and readable (both calls), and only when a cheap BuddyMan field changed or every 2 s while a stone is set
        (a load's half-built player or a freed spirit list could otherwise be walked).
      - A leaver's spirit copies: an owner that leaves sends no delete once the lobby is gone. Each copy created here is
        watched (`COPIES`, 32): once its owner's character (the copy's +0x218 handle) was seen resolving here and then
        stays gone 5 s after a member left (30 s otherwise, `spirits::ghost_due`), the copy is deleted through the
        delete read; line `copy {h}: its owner {o} gone here for {s} s - deleted`. An owner that never resolves here
        deletes nothing. The owner logs `the session ended with {n} own spirit(s) out`. The copies list is cleared at
        this game's load; the waiting handles and room words at a load and at the session's end.
      - Room words: kind 67's id is the waiting handle folded to 32 bits; only the game holding that create record
        (the owner) sends it again, and only that create (`room_resend`). A build 25 game from before this review
        does not exist in the field (no build 25 was published).
      - Log budget: the build 25 lines (drops, the 1 s copy check, room words, ghosts, own removals) have their own 400
        (`LOGS25`); the delete send's line skips this module's own teardown send and is off with `spirit_slots` off.
      - The 1 s copy check also logs the copy's NpcParam (`ChrIns+0x60`) and its distance to its owner's character
        (physics positions, each pointer checked), or that the owner does not resolve here.
      - Tests: `spirits::tests::a_host_given_slot_stays_and_a_freed_one_cools`, `a_copy_whose_owner_left_is_a_ghost`.
      - Still open: research 8; whether the game itself already removes a leaver's copies (the ghost line answers);
        the bell line for the quick-slot ash (it asks for any goods).
      - **Cross review of build 25 (2026-12-08, static and unit tests, NOT run in game).** The bell's SpEffect module is
        checked readable once per (player, module, load), not on every 2 s re-ask (an unbudgeted OS query each time
        while a stone stayed set). Test `summons::tests::the_bell_checks_its_module_once_per_load`.

149. **A guest's touch on a gold sign summons: no module reads its own hook or patch as "the game's code differs"
    (2026-12-08, built, NOT run in game; spec docs/plans/2026-12-08/07-guest-sign-summons-work.md).** Owner: "The guest
    could see the yellow summon sign, but it said the host could not summon. The host walked up and summoned the NPC
    just fine though". Build 24's `sign_watch::install` hooked the sign add `0x14060BA50` and then byte-checked the same
    entry among its 13 game calls: the check read our own jump, `CALLS_OK` stayed off for the session and the host
    answered every guest request "busy" (it also silently disabled the guest's field-sign mirror, its copy deletes and
    the view line's rule and region terms).
    - **Research 1: the overlap audit (static, our code).** 76 direct ilhook hook calls in 42 files (now all through
      `hook::place_*`; door_watch's `install_probe_retn` among them, 7 probe sites), about 300 byte checks, every code
      write. Every hook checks its own prologue before hooking. Sites shared across modules: `0x1405A9330` (boss_rules
      hooks the guest's death step; solo_rules' death-site check reads it earlier), `0x1404B7080` (solo_feel hooks the
      spirit delete read; spirit_share checks it earlier in the install order), `0x1405F8E70` (solo_rules hooks the warp
      core; travel's `entry_ok` used to accept a jump there, the overlay now reads the game's bytes), and four checked-only
      sites (`0x140508CD0`, `0x14067B5D0`, `0x140CB2A60`, `0x140CA0FD0`). A check after the same module's own hook: sign_watch's
      sign add (this bug) and, found by the review, solo_rules' `local_session_id` (the claim's game id): `install`
      hooks the getter `0x140256000` (`gate_local_id`, 10-byte check) and `claim_own_blocks` checks it at runtime. In
      build 24 that check always read our jump, returned 0 and the claim used the Steam id; through the overlay it would
      now call the getter through our own hook (a call never run in game, different log lines). It reads the live bytes
      on purpose (`patch::live_code`), so build 24's behaviour is kept. No landmark pattern overlaps any hook or patch; two pairs of patterns share a
      site (app/session_probe at `0x140CB2D5B`, mutually exclusive by `join_keep_poll`; join_speed/solo_rules at
      `0x140CB10D0`, the patterns read the code and the patches write the table after it); the grace lookup check at
      `0x1401CAAD0` (16 bytes) ends where the grace lookup patch starts. Code writes: `overwrite_landmark` /
      `nop_landmark` (app, solo_rules), direct `patch::apply` (join_speed x5 incl. its runtime restore, solo_feel,
      solo_rules x2), session_probe's own `patch_bytes`, solo_rules' `write_code_byte` (the talk check's runtime
      toggle): all record now. Not ours to record: hudhook's DX12 Present hook (outside the exe), input.rs' IAT slot
      (data, not code), the SDK crates (no code writes; arxan and the debug crate unused), foreign `mods/` DLLs (a real
      difference). No check reads bytes a hook moved elsewhere (no trampoline is ever checked), so no reordering beyond
      decision 1 was needed. AOB scans read raw memory and cannot be overlaid; none of them overlaps one of our writes.
    - **The danger found and designed out.** Some live checks were also the guard against a second hook on one entry
      (stay_connected's `charted_bytes_ok`, session_probe's prologue checks before `hook_allowed`): through the overlay
      they would pass, and ilhook 2.3.0's second trampoline on one entry jumps to itself. So `hook::place_*` refuses a
      hook whose 14-byte jump would overlap one of our own hooks (one warn line, `HookError::InvalidParameter`), and
      `patch::apply_named` / session_probe's `patch_bytes` / solo_rules' `write_code_byte` refuse a write over one of our
      hooks. session_probe's `hook_allowed` still reads the live bytes (`patch::live_code`), as does travel's jump test
      and the talk toggle's state read.
    - **Research 2: the lock check.** `host_frame` takes the requests with `with_signs(... std::mem::take ...)` and the
      guard drops before `answer_request`; the summon hook for a caller other than the touch returns before
      `try_signs` (`host_touch_before`), and `read_summon` / `note_summon` take no SIGNS lock; their untrusted reads use
      the budgeted `door_watch::readable`, and a refusal there never blocks the summon (`summon_original` always runs).
      No `HOST_TICK_SUMMON` flag is needed.
    - **Research 3: the tick summon.** Before its call at `0x1405B20BC` the touch handler only broadcasts the text
      (`0x140A67180`), tests a state (`0x14080E750`) and `[rbx+38]`, and passes rcx = the manager, rdx = the sign; its
      own fields are written after the call. The summon's NPC path (+0x234 not 0) calls `0x1406FE9D0(manager, sign)`
      (the manager's +0x60 asked list and the sign), the lookup `0x140508D80`, `0x1409FC690(pmi, chr)`, CSEventMan+0x60
      -> `0x14060B9C0` (dl 1) and the SOS database +0xA8 -> `0x140A05770`; none reads the touch state (+0x90) or
      anything the handler sets. Agrees with item 135's research 2: safe with no replay; the stop rule does not apply.
    - **Research 4.** `check-source.cjs` scans `*_PROLOGUE` / `*_OFFSET` constants; sign_watch's new `CALL_CHECKS` /
      `HOOKS` tables reuse them, so the script needed no change (rerun: failures []).
    - **The registry (patch.rs).** `patch::OURS`: every range the mod changed (name, hook or patch, site, the game's
      original bytes), appended when a hook or patch is placed, never removed; a byte already recorded is not recorded
      again (a toggle adds nothing). `record_write` takes the bytes before and after a write and records only the bytes
      that changed, with originals read through earlier records. `hook::place_retn` / `place_jmp_back` / `place_jmp`
      snapshot 32 bytes before and after ilhook writes (so the stolen length needs no decoder).
    - **The overlay rule.** `patch::code_matches` compares the expected bytes with live memory with every recorded
      original laid over it; a mismatch inside one of our ranges logs (20 a session) "patch: the code at X differs at Y:
      our own {hook|patch} of {name} sits there". `door_watch::code_matches` and the 17 local `code_reads` helpers call
      it; the inline checks use it or `patch::code_bytes` / `code_view` / `call_target` (a game call's target read
      through our writes). `patch::tests::no_module_hooks_or_reads_code_bytes_outside_hook_and_patch` scans the crate:
      no file but hook.rs names `hook_closure_`, no file but patch.rs reads code bytes for a comparison.
    - **Install order (sign_watch).** `INSTALL_STEPS`: the 13-site call check (`check_calls`, one WARN per differing
      site or "sign_watch: the gold signs' game calls read as charted (13 sites)"), then the add, summon, context and
      delete hooks (`HOOKS`).
    - **Lines (host).** `sign_summon: request NPC {e} from a guest -> {answer} (party {p}/{l}; ready {y} [alive {y},
      active {y}, scene {n}], walked {y}, sign {y}, shown {y}, npc {y|n}, calls {on|off}, host block {b} loaded {y|n})`
      (the block: the guest's, else the host script's placement; `?` when unknown), after the call `sign_summon:
      summoned NPC {e} for a guest (party {p}/{l})`, then `NPC {e} joined for a guest after {s} s (party {p2}/{l},
      summon flag {sf} on)` (the sign's summon flag on, or the party grew) or `NPC {e} not joined after 20 s (party
      {p}, flag off, sign shown {y|n})`; all capped with the summon lines (40).
    - **Review fixes (2026-12-08, built, NOT run in game).**
      - The audit's per-site list is written by the game itself at every start: `record_write` logs one INFO line per
        write, `patch: recorded our own {hook|patch} of {name} at {site} ({n} bytes in {r} range(s), {start}..{end})`
        (install time, and the first time a runtime toggle changes a byte; a toggle back records nothing). The checks
        that read an earlier write are the shared sites above, the sign add and `local_session_id`.
      - `code_matches` fast path: the live bytes are compared first, with no allocation and no lock; only a live
        difference takes the registry's lock and the overlay (`flag_sync::flag_value` checks the flag getter inside
        the game's flag-setter hook, on every flag a script sets). Test `patch::tests::a_live_match_skips_the_registry`.
      - Guest copy deletes (`delete_step`): the game's delete thunk `0x14060BF20` deletes the first sign of that NPC, and
        `CALLS_OK` now really comes on, so a copy is deleted only while the player is active (the host's gone can come
        while this game still loads; the list waits for that frame), only in the load the copy was added in (a load
        since cleared it, and a sign of that NPC now is this game's own), and only while a sign of that NPC is in the
        map; else one line `sign_mirror: NPC {e}'s copy not deleted ({why})`. `delete_on_leave` uses the same step;
        a delete still waiting when the guest leaves goes with the leave's list. Test
        `sign_watch::tests::a_copy_is_deleted_only_while_active_in_its_own_load_and_present`.
      - The follow-up waits are removed one by one (by their own start), so a second summon of the same NPC keeps its
        own "joined" / "not joined" line. Test `a_second_summon_of_the_same_npc_keeps_its_own_wait`.
      - The request line's `loaded` (a game call: the loaded block list) is read only while the host is ready; else `?`.
    - **No wire change, no new switch.** `guest_npc_signs` 177 stays the behaviour switch.
    - **Tests.** `sign_watch::tests::no_call_check_reads_an_entry_this_module_already_hooked`,
      `the_request_line_names_every_input`, `a_summon_for_a_guest_is_followed_until_it_joins_or_twenty_seconds_pass`;
      `patch::tests::a_check_over_our_own_hook_reads_the_saved_bytes`, `a_check_over_our_own_patch_reads_the_saved_bytes`,
      `a_real_difference_outside_our_writes_still_fails`, `a_patch_never_goes_over_our_own_hook`,
      `no_module_hooks_or_reads_code_bytes_outside_hook_and_patch`; `hook::tests::only_the_changed_bytes_are_recorded`.
    - **Proof from normal play.** At every start "read as charted (13 sites)" on both games; at the next gold sign the
      guest touches, the host's `-> summoned` and `joined for a guest after N s`, the NPC in both games, the guest's
      `result summoned`.

150. **Melina stands and faces exactly as on the resting player's game; every grace's mirror arms; the Roundtable
    arrival line (2026-12-08, built, NOT run in game; spec docs/plans/2026-12-08/08-melina-where-she-stands.md; owner:
    "The guest saw and heard melina, but experienced them facing and placed in the wrong direction.").**
    - **What was wrong (static, the judge's finding re-checked).** The placement `0x140E9F740` reads the main player
      itself (WorldChrMan +0x1E508, the position getter `0x1403F0E20` and the forward getter `0x1403EE860`), tries spots
      2 m out at +-60 degrees, snaps them to the ground, checks line of sight and STORES the chosen spot into [rdx] and
      (0, yaw, 0, 0) into [r8], her yaw turned toward the main player, on every path with a main player. Build 24's
      jump-back hook wrote the drawn host before it: the write was discarded and the guest's Melina stood beside the
      GUEST, facing it. Its "placement moved ... 0.0 m" line measured the discarded write. Items 112 (3) and 132
      research 1 / 3 and plan 2026-12-07c/07 decision 3 are corrected.
    - **Research R-a (static).** The per-frame refresh `0x14065B1B0` writes `PlayerIns.block_position` (+0x6C0..+0x6C8)
      as the player's position (`0x1403F1A40`: the mount's while riding) minus the block's origin, through
      `0x14061F570` (three subtractions: a pure translation), the yaw (+0x6CC) as the orientation's y (`0x1403EEBF0`),
      and `current_block_id` (+0x6D0). Its y is the Havok y except in a special-height state (`0x1404554F0` returns a
      stored height when a state bit says so). So `block_position` is NOT the player's own Havok position minus the
      origin while riding or in that state, and it is one frame old: the design stands only with this player's own
      Havok position put through the same transform in one call (review fix below); the block bridge stays first. The
      receiver's line checks it live ("block bridge vs drawn sender {e} m").
    - **Research R-b (static).** The placement reads rcx, rdx and r8 at entry and nothing else (no stack slot above its
      home space, no xmm0-3; r9 is written before any read); its single caller, Create `0x140EA0390`, ignores al. The
      first 14 bytes (`mov rax,rsp` and seven pushes) relocate into ilhook's trampoline unchanged (the trampoline's own
      frame gives rax its rsp): a returning hook works, so the fallback hook inside Create and fallback C (the game's
      NPC warp, R-e) are not needed. Create copies its two locals into the create request right after the call
      (`0x140EA0599`) and nothing writes them in between (R-c, the judge's).
    - **Research R-d.** Not answered statically (which controller field says "not the script at this grace"); decision
      4 does not depend on it: the 2 s line logs the raw state word, the spawn-asked byte and the script's own talk
      range (+0x84).
    - **Change (live switch `melina_spot`, behaviour, default on).** melina_mirror.rs: the placement hook is a returning
      one (`hook_closure_retn`, the same 21-byte `MELINA_PLACE_PROLOGUE`, installed only with `melina_mirror` on at
      start as before); the body always calls the original first with the four registers (r9 inert; RETN_ARITY row
      "melina_mirror: grace talk character placement" 4 forwarded / 3 passed, tied to `PLACE_FORWARDS`; the port
      script's `ARITY_TARGETS` checks the caller), then:
      - sender (rcx = `SENT_CTRL`, this game's own controller after its 128): her Havok spot H = [rdx].xyz and yaw
        [r8].y, with this player's Havok position P, `current_block_id` and `block_position` B read in the same call:
        `Spot { block, local = B + (H - P), havok = H, yaw }`, kept in a small static. `on_128` records the Sent and
        no longer sends: the first SHOW goes from her script's next update with the spot (`rules::first_show`: the
        placed spot, else her live spot when she already stood (a handover), else after `SPOT_WAIT` 1 s without one,
        logged with the controller state and +0xA8). Each heartbeat carries her live spot (the byte-checked ChrIns
        getters on the controller's +0xA8 character, state WaitActivate or Active, read inside her script's update)
        with this player's live P and B, else the creation spot.
      - receiver (rcx = the armed controller): `rules::place_here` picks the block bridge (own P + (grid(her block, L)
        - grid(own block, own B)); the same block or open-world tiles at most one tile apart), else the sender as
        drawn here (P_d + (H - the SHOW's pos), load state 4, no pointer kept), else the game's pick (logged). It
        writes [rdx].xyz (the game's w kept) and [r8].y = her yaw (x, z, w kept). She is placed exactly even on the
        watching player's spot (owner decision 10). With the switch off: the SHOW goes at the 128 with no spot and the
        receiver keeps the game's pick (build 24 in effect).
      - Wire (kind 52 unchanged): `Show.spot`, one appended field `|blk,lx,ly,lz,hx,hy,hz,yaw` (block hex, cm, mrad);
        `pos` is the sender's P captured with the spot and goes with two decimals; the encoder shortens the name
        (never the spot) so the text always fits `MAX_PROGRESS_NAME` (256; worst case tested). Build 24's decoder
        reads the first eight fields and ignores the rest; a build 24 SHOW decodes with no spot.
      - `follow_host::grid` / `apart` moved into core `melina_mirror` (follow_host calls them).
    - **Change (live switch `melina_rearm`, behaviour, default on).** A mirror not created within 2 s goes back to
      pending with that talk instance tried (`rules::unarmed`, `arm_candidate`): the next script with the same key is
      armed (Stormveil's block holds several graces), and a heartbeat clears the tried list, so a receiver who walks
      into the talk range later is armed again. Off: one arm try per SHOW, the sequence is done (build 24).
    - **Roundtable arrival line.** travel.rs `arrival_tick` checks every frame for up to `roundtable::ARRIVAL_WINDOW`
      (5 s) after the load's first in-world frame (`roundtable::arrival_check`); a guest not there by then logs the
      block seen.
    - **Log lines (capped).** Sender: `melina_mirror: placed here by the game: block {B} local (...) havok (...) yaw
      {deg}, {d} m from this player at bearing {b} deg (side {+|-})`, or `SHOW sent without her spot: the placement did
      not run within 1 s (state {s}, +0xA8 {null|set})`. Receiver: `melina_mirror: placed as on {who}'s game via
      {block|drawn|own}: (...) yaw {deg}; the game's own pick (...) yaw {deg} was {d} m / {dyaw} deg away; block bridge
      vs drawn sender {e}; this player {f} m from her`; `no spot from the sender (older build, or its placement did not
      run): the game's own placement beside this player`; at +2 s and per heartbeat with a spot (10 per mirror): `her
      spot here vs {who}'s live spot: {d} m, {dyaw} deg`; `script {ti} at {d} m (her spot from this player; talk range
      {r}) not created in 2 s (controller state {st}, spawn asked {a}) - trying the next script with key (ESD {e}, block
      {b}); SHOW kept pending for a heartbeat re-arm` (40 re-arm lines a session, the re-arms' "armed" lines included).
      Travel: `roundtable: arrived at m11_10 (...)` or `roundtable: no arrival: block {b} ({t} s after the load)` (30).
      Build 24's "placement moved ... 0.0 m from the sender's spot" line is gone.
    - **Review fixes (2026-12-08, static and unit tests only).** (1) `own_place` puts this player's own Havok position
      through the game's block-local transform `0x14061F570` (`BLOCK_LOCAL_PROLOGUE`, 12 bytes, checked at install and
      by the port script) with the refresh's origin block (ChrIns +0x38 unless -1, else +0x3C), instead of pairing the
      stored `block_position` (the mount's, or a stored height, a frame old) with the rider's live position; refused or
      changed bytes: no own place, the drawn sender places her. (2) In the 0.5 s before each heartbeat every sender
      script update reads her live spot again; the frame tick's heartbeat takes the newest read (at most 1 s old), so
      heartbeats really carry her live spot. (3) `her_spot` also needs the character's active flag (chr +0x1C8 bit 4,
      WaitActivate's own test) and a non-null +0x58 before calling the getters. (4) `SENT_CTRL` and the recorded spot
      are cleared wherever the Sent is dropped without a HIDE; the placement checks the armed controller first. (5)
      The arrival retry (which first lets 07c's arrival writes run in play) is behind `roundtable_arrival_wait`; the
      "no arrival" line is written only for this guest's own trip or a follow to m11_10 within 120 s.
    - **Switches.** 200 `melina_spot`, 201 `melina_rearm`, 202 `roundtable_arrival_wait`, after `spirit_slots`, stamp
      `[defaults 2026-12-08g]` (the build 25 merge's numbers; 185-187 and `a` in the spec's copy). Off restores build 24
      for each. Merge: the placement hook goes through `hook::place_retn` ("melina_mirror: grace talk character
      placement"), so spec 07's registry records it.
    - **Open, answered by the new lines in normal play:** her real spot and yaw on both games, whether the bridge and
      the drawn sender agree (R-a live), whether her talk ESD turns her toward the talker after creation (the drift
      line), and mirror 2's exact cause (the re-arm line names the script, its range and the distance).
    - **Tests.** `unseamless_core::melina_mirror::tests`: `place_here_same_block`, `place_here_neighbouring_tiles`,
      `place_here_other_map_uses_the_drawn_sender`, `place_here_without_a_sender_keeps_the_games_pick`,
      `place_here_keeps_w_and_x_z`, `show_round_trips_with_and_without_a_spot`, `a_build24_show_decodes_with_no_spot`,
      `worst_case_encode_fits_256_with_the_spot_intact`, `the_sender_waits_for_its_spot_or_1_s`,
      `rearm_and_drift_lines`, `the_live_spot_is_read_before_each_beat`,
      `a_consistent_place_bridges_exactly_wherever_the_watcher_stands`; `roundtable::tests::
      the_arrival_is_checked_for_five_seconds`, `no_arrival_is_logged_only_for_a_trip_there`;
      `melina_mirror::tests::a_dropped_sent_leaves_no_sender_controller`;
      `solo_rules::live_default_tests::melina_spot_and_rearm_sit_after_spirit_slots` (adjacency only since the merge; the end and the stamp: `held_death_place_ends_the_table`);
      hook.rs ties the new RETN_ARITY row to `PLACE_FORWARDS`.

151. **The game's own banners: LOST GRACE DISCOVERED for a near partner, the felled banner for everyone, our boss text
    gone (2026-12-08, built, NOT run in game; docs/plans/2026-12-08/09-the-games-own-banners.md; owner rulings R2 and
    R3).**
    - **What was wrong (build 24, live).** The game shows LOST GRACE DISCOVERED only on the game whose own touch found
      the grace; the other game only lights it (a guest) or does nothing (a host). Build 24 gave the host near a guest's
      discovery only our text (76101 with the host about 2 m away, 76111, 71002) and the guest near a host's discovery
      nothing (its game had lit the grace 16 ms after the 0x0e, so `already` held: 76100, 73103, 71001). Our "<who>
      defeated a great enemy" text followed the game's own felled banner at all three kills, 61-295 ms later; a player
      away from the fight would get no felled banner at all (the network copy of the kill event shows none).
    - **Research before code (static, read-only, eldenring.exe 2.7.2.0; nothing run).**
      - R-a, the sound: the front end's banner job (the job object built at `0x1408C91B0`, its body `0x1408C83F0`)
        reads the FeTextEffectParam row's `se_id` (row +8) and, when it is above 0, plays it through the sound request
        `0x140816200` (kind 6). The sound comes with the request, for row 11 and the felled rows alike: nothing more is
        needed. The boot line `grace_banner: FeTextEffectParam row 11 res_id .. se_id ..` and the felled rows' line
        show the ids in normal play.
      - R-b, the name popup: `0x14080EBB0(entity)` looks BonfireWarpParam up through `0x140D283E0`, param 43, matching
        the row's +8 (`bonfire_entity_id`) to the key, and asks CSFeMan for the row's text id 1 (+0x30). The key is the
        grace's entity: passed as is. It calls an error routine when the param repository `[0x143D88F78]` is null, so
        that pointer is checked first.
      - R-c, the field: `0x1407676A0` looks the row up in FeTextEffectParam (`0x140D2C410`, param 158), then, when
        CSFeMan `[0x143D72910]` is non-null, stores the row through `0x14076F6C0` (one store at CSFeMan +0x3760,
        the SDK's `frontend_values.full_screen_message_request_id`). The front end reads it from its frontend values
        (+0x80 base, +0x36E0) at `0x1408CA425` and resets it to -1 at `0x1408CB0C3`; a negative id finds no row. Idle
        reads -1. The request's rcx is never read (replaced before any use): called with 0.
      - R-d, the frames: BonfireWarpParam's `pos` is local to its (area, grid x, grid z) block, the frame
        `PlayerIns.block_position` uses for `current_block_id` (grace_watch's `reachable_here` already compares the two
        in one block). Not confirmed against a row read here (the regulation is not read offline): the first own touch
        of each session logs the row's distance from the toucher in one frame (`grace touch 0x0e out ... the row's
        position {d} m from this player`), which settles it in normal play (expect a few metres). Dungeon graces of
        m10_00 are in block 0x0a000000 like the player; no other frame was needed.
      - R-e, the 0x0e payload: `0x140592E90(ctx, id, arg1, arg2)` -> `0x140595510(ctx, 0x36, id, arg1, arg2)` ->
        `0x140CA0360` stores family, id, arg1, arg2 at +0, +4, +8, +12 (16 bytes). The touch handler `0x14059D4E0`
        raises 4079 with arg1 = its event's +0x24 (the grace's entity, the same the TextEffect's name popup uses) and
        arg2 0. 2003[12] (`0x14056DA6A`) raises 4050 with arg1 = the resolved entity and arg2 = the type map's result
        (`0x140577620`); BlockClear2 (`0x140598260`) passes its event's argument 2 (+0x18) straight to the full-screen
        helper: arg2 IS the felled row. The type map gives 15->2, 16->1, 17->3, 18->4, 19->6, 20->9, 27->0x16 (the felled
        rows) besides other banners.
      - R-f, other hooks and callers: nothing of ours hooked `0x1407676A0` (item_popup.rs, travel.rs and the rest
        grepped). Its callers: the Lua helper `0x140595F50` (21 Lua call sites: the grace TextEffect with 11, BlockClear2
        with the event's row, a fixed 1 in `0x14059B020`, several with a register id), EMEVD `0x140571820`, the talk
        command `0x140EA87F0`, `0x1405F3040` (fixed 2000). Other paths can reach the felled rows, so a game request with a
        felled row counts as this game's own felled banner only within 3 s of an own or peer 4050 (or kind 68) for the
        same boss entity (the review's fix below; first built without the entity).
      - BlockClear2Start (`0x140598600`) returns at once when its event's byte 0 is 1 (the test at
        `0x140598632`): the network copy shows nothing. A landmark (`BANNER_KILL_COPY_TEST_PROLOGUE`), checked at install and by
        check-source.cjs.
      No stop rule applied: every research answer kept the design.
    - **Built.**
      - Core `unseamless_core::banners` (pure): `grace_banner`, `grace_near`, `light_source`, `reported`, `lit_before`,
        `hide_added_notice`, `boss_banner` (with a cutscene input the spec's sketch did not list), `own_boss_request`,
        `double_banner`, `Kills` (one per entity in 60 s), the kind 68 word and the 16-byte event read. Core
        `unseamless_core::nearby` (the batch's one rule, spec 04's signatures: `same_chunk`, `in_one_frame`, `near`,
        `NEAR_M` 50, `TILE_M` 256), built here because this copy's base did not carry step 0; at the build 25 merge the
        one file is spec 04's (`NearWhy`), with this copy's non-finite-distance guard kept.
      - `game_banner.rs` (new): the observe hook on `0x1407676A0` (jmp_back, 19-byte prologue, always runs the
        original; each request recorded with row, time, caller rva and ours-or-not; its line written on the frame tick),
        `request(row, entity)` (CSMenuMan, CSFeMan and the param repository non-null, the slot -1, then the request with
        a thread-local "ours" mark, then for a grace the name popup), the grace decisions (queued by flag_sync, decided
        0.5 s after receipt, the banner tried each frame up to 5 s then our text), the boss kills (0x0e copies from
        net_trace and kind 68, one per entity, decision 6 each frame), kind 68 for this game's own boss flag with its
        own kill event within 2 s, the slot watch and the boot lines. Installed from solo_rules after flag_sync; ticked
        from session_actions.
      - `net_trace.rs`: the send hook and the per-member read pass 4079 and 4050 with their two arguments
        (`lua_event_args_at`, bytes 8-16, only for those two ids) to game_banner; a read from this game's own slot counts
        as its own.
      - `flag_sync.rs`: the setter's grace arm asks `game_banner::grace_lit` (records the light's source; a light the
        partner's touch caused is not reported back: the guest's echo); the GRACE arm queues the decision (switch off:
        build 24's text rule); the KIND_BOSS arm shows no text (R3, no switch) and logs `flag_sync: {peer}'s boss flag
        {F} applied (the game's banner covers it)`; the boss setter arm hands the flag to game_banner for kind 68; the
        dispatch has kind 68; `grace_place`.
      - `grace_map.rs`: "Site of grace added to your own world" stays in the log when the touch request came from the
        partner's 4079 or the grace was announced within 5 s.
      - Switches: 203 `grace_banner_near` and 204 `boss_banner_far` after `roundtable_arrival_wait`, both on, stamp
        `[defaults 2026-12-08h]` (the build 25 merge's numbers; 185-186 and `a` in the spec's copy). Merge: the observe
        hook goes through `hook::place_jmp_back`, the byte check through `patch::code_matches`.
    - **Stop rules (built as fallbacks, logged at install):** no observe hook -> a boss is "near" when this game's
      fight is on or its own 4050 went out within 10 s, a grace when this game's own 4079 went out within 3 s; the
      request's bytes not as charted -> no request all session (a grace gets our text, a boss nothing).
    - **Log lines:** `game_banner: request id {N} by the game (caller rva {X}: Lua TextEffect | Lua BlockClear2 | talk
      command | EMEVD | other)` / `by us`; `fe slot +0x3760 = {V} before / {V'} after 1 frame`; `row {N} shown after {F}
      frames`; `grace {F} fell back to text after {S} s ({why})`; `grace_banner: flag {F} ({place}) from {peer}
      source(here) {S} {near|far|unjudged} dist {D} chunk {same|neighbour|other} player block {B} grace block {G}
      {alive|dead|loading|spectating} -> {banner|text|skip(why)}`; `grace touch 0x0e {in|out} arg1 {E} (BonfireWarpParam
      row ...)`; `grace {F} lit here source {S} (own touch {dt} / partner touch {dt})`; `net_trace: 0x0e {out|in} {peer}:
      family 0x36 id 4050 (0xfd2) arg1 {entity} arg2 {type}`; `boss_banner: {peer}'s kill of entity {E} (type {T}, via
      0x0e|kind68) -> near: own banner here (gap {X} s) | far: game banner requested here after {W} s (...) | waiting:
      {why} | dropped after 60 s | refused type {T}`; `boss_banner: double banner {E}`. 50 a session each kind.
    - **Mixed builds:** a build 24 peer sends Progress GRACE, KIND_BOSS and the game's 0x0e as before; every decision is
      the receiver's, so a build 25 receiver works with it. A build 24 receiver logs kind 68 as unknown (three lines)
      and still shows its own boss text until it updates.
    - **Open, answered by the lines in normal play:** whether the front end takes a request while another full-screen
      banner animates (the slot watch says when it was taken); the grace row's frame (R-d's own-touch line); the 50 m
      radius (every decision logs its distance); a far kill (none recorded yet).
    - Tests: `unseamless_core::banners::tests` (17 with the review's), `unseamless_core::nearby::tests` (5),
      `game_banner::tests` (4 with the review's),
      `flag_sync::tests::a_light_by_the_partners_touch_is_not_reported`, `flag_sync::tests::no_boss_text_on_any_path`,
      `net_trace::tests::only_the_touch_and_the_kill_read_their_arguments`,
      `solo_rules::live_default_tests::banner_switches_sit_after_roundtable_arrival_wait`.
    - **Review fixes (2026-12-08, same copy, static and unit tests only; nothing run).**
      - `banners::lit_before`: only a light by the partner's touch within 15 s counts as "not lit before". The first
        build also excused any other light (a script), so a scripted light on both games, each reported to the other,
        gave both players an unearned banner or text where build 24 showed nothing. Tests
        `a_script_light_on_both_games_shows_nothing`, `lit_before_skips` (updated).
      - Felled requests are matched to the boss: `KILL_EVENTS` keeps (entity, time) of every own or peer 4050 and kind
        68; `banners::kill_gap` measures a request against the kill events of that boss only, so another boss's kill
        (player B's own fight) no longer makes B's banner count as the far kill's. Test
        `another_bosss_kill_does_not_make_a_request_this_bosss_banner`.
      - The grace banner's retries into a busy slot re-check the player (`banners::grace_showable`: alive, active, not
        loading, not spectating); a load or death since the decision gives our text ("loading since the decision"
        etc.) instead of the banner and popup after the load or over the death screen. Test
        `a_retry_after_a_load_or_death_is_not_shown`.
      - The slot watch runs before this frame's requests, so `fe slot +0x3760 = {V} before / {V'} after 1 frame` is
        read one frame after our request and `shown after {N} frames` is no longer one too high.
      - The boot line: said once the FeTextEffectParam table is readable; a missing row 11 is logged as `row 11: no
        row` (R-d's answer) and the felled rows' line is still written (the first build retried the lookup every frame
        and wrote neither).
      - The statics: the null checks and the slot read must use the globals the called code reads. Landmarks
        `BANNER_FE_MAN_READ_OFFSET` (the request's CSFeMan read), `BANNER_LOOKUP_CALL_OFFSET` ->
        `BANNER_ROW_LOOKUP_OFFSET` and `BANNER_LOOKUP_PARAMS_READ_OFFSET` (its row lookup's param repository read),
        `BANNER_LUA_MENU_MAN_READ_OFFSET` (the Lua helper's CSMenuMan read), `BANNER_POPUP_FE_MAN_READ_OFFSET`,
        `BANNER_POPUP_LOOKUP_CALL_OFFSET` -> `BANNER_POPUP_LOOKUP_OFFSET` and `BANNER_POPUP_PARAMS_READ_OFFSET` (the
        popup's). Each read is a `mov rcx, [rip+x]` naming the static, each call an E8 naming the callee, inside the
        charted function, on no relocated byte; all read sites lie past the hook's 19 moved bytes. Checked at install
        (otherwise no request all session: a grace gets our text, a boss nothing; the observe hook still records; the
        popup alone off when only its reads differ) and by check-source.cjs (new section `staticReads`). Test
        `game_banner::tests::the_static_reads_decode`.

152. **The world mirror stops costing frames, and its per-world test is right (2026-12-08, built, NOT run in game; spec
    docs/plans/2026-12-08/10-world-mirror-without-hitches.md; live switch `mirror_cheap_reads`).** Build 24's
    playthrough: the host's 2560 OS memory queries took 19.9 s, 1285 of them (18.3 s, about 14 ms each, 17-27 ms in 123
    "slowest OS query" lines) at `world_mirror.rs:215` (`readable`); the guest G2 skipped every mirrored group.
    - **Research 1 (static, 2.7.2.0, the installed exe; listings kept out of the repo). Layout proven; no stand-down.**
      The per-world tree's own lookups: the mode-1 setup `0x1405D1AF0` (called by the mode switch `0x1405D20C0` for
      mode 1; mode 2 runs `0x1405D1520`, mode 3 `0x1405D0F50`, mode 0 `0x1405D3B20`), its lambda `0x1405CE720` (groups
      0-9) and the step after it `0x1405D24E0` each take `head = [flagman+0x158]`, `root = [head+8]`, walk with the nil
      byte `+0x19`, key `+0x20` (u32), left `+0`, right `+0x10`, and hand the found node's `[+0x28]` to the world-group
      setter `0x1405FAE70(flagman, group, buffer)`, which inserts into the group map (`flagman+0x30`, head at `+0x38`) a
      value {type 2 at `+0x28`, the same pointer at `+0x30`}. So `in_world_tree`'s membership test (a type-2 node's
      `+0x30` equals some tree node's `+0x28`) is the game's own. What was wrong: the tree is keyed by the slot key of
      `0x1405D4B90` (0-9 for the groups 0-9, 10-49 for 60-99, 50-139 for 100-990 step 10, `(a*100+b)*10+d+0x394B` for the
      groups 90000-99999, a map-block search for the rest), and `0x1405D24E0` looks up all 10,000 keys of the groups
      90000-99999 in it (asserting each is there) when `[flagman+0x190]` is set: the tree holds more than 8192 nodes, so
      build 24's walk (cap 8192) returned "unreadable" and was never kept; every group was skipped, each after a full
      walk (G2: about 1.4 ms per skip line, 08:01:09-08:02:30). Fix: the cap is `WORLD_TREE_MAX` = 131,072 and a whole
      walk is kept for the (mode switches, load); its line names the node count. The game has no separate "is this group
      per-world" function to call (the setup is the only reader).
    - **Research 2 (live logs of build 24; static).** Every "slowest OS query" line at `world_mirror.rs:215` on one PC
      names one region end: host 123 of 123 (`... +0x5f706000` etc., one end), G2 41 of 41, G1 5 of 5; the OS reports a
      run from the asked page to that end, so the flag manager's map nodes, tree nodes and per-world buffers (G2: groups
      0-9 at `0x7ff46066..`, inside that run) are one committed run of a game heap that lives for the load. One query
      from the lowest of the map head, the tree head and the address covers it; a lower address extends it (same end),
      at most 4 learning queries a load (`HEAP_RANGES_MAX`); none of the module's reads asks the OS otherwise.
      draw_watch.rs:489 (1428 checks, 1.0 s on G2) reads the running EMEVD event, its instruction and arguments
      (`current_instruction` / `instruction_args`), not the flag heap (its regions are small, `+0x1869000`): it now uses
      the keep path's page answers (10 s per page in its load and generation).
    - **Research 3 (source).** Every world_mirror read runs on the game thread: its tick (session_actions' module ticks),
      the progress match (`flag_sync::tick`; it parses messages only) and `writable_here` (called from the apply's
      `set_flag_quiet_view` only). No read keeps a per-read check for another thread.
    - **Change (live switch `mirror_cheap_reads`, default on; off = build 24's per-read checks, 0.5 s re-reads and the
      old slow-frame sum).** `readable` -> `in_heap`: inside the learned ranges, else one budgeted
      `door_watch::readable_now` plus `door_watch::cached_span` (the fresh region the answer kept; no extra OS query);
      over the budget the work waits a frame; past the limit the address is not read (skip reason "outside the heap").
      `flag_man` no longer checks the manager itself (read every frame unchecked by `mode_cheap`, as grace_map does).
      The answers' key is (mode switches, load) (`unseamless_core::world_mirror::cache_key`, no draw generation). The
      host re-reads the asked groups every 5 s, sooner after a load in its world (never within 0.5 s;
      `host_reread_due`). A tree hit stays for the key; a miss reads the tree again after 2 s. The skip line names
      its reason (`GroupSkip`: flag mode not 1, node missing, own save or overlay node, not per-world by the tree, tree
      unreadable, outside the heap), 20 a load. net_watch's slow-frame "ours" counts the OS queries once (they are
      inside the ticks and timed hooks) and shows them as "of which OS queries". The per-world fix (the walk cap, the
      kept walk) IS behind the switch (review fix below): off walks as build 24 did, so off writes nothing build 24 did
      not; the new log lines are `world_mirror`'s (173) own.
    - **Review fixes (2026-12-08, static and unit tests; NOT run in game).** (1) A partial tree is never kept as the
      whole: the walk is the pure `unseamless_core::world_mirror::walk_tree`; with the switch the first node not read
      ends it with its reason (`TreeFail`: over the OS budget, a node outside the heap, a node unreadable, too many
      nodes), so a subtree left unread no longer reads "not per-world by the tree"; build 24's walk (switch off) skips
      unread nodes as before. A failed walk is kept for the key (budget 0.5 s, outside or unreadable 2 s, too many nodes
      the whole load), so an apply no longer walks the whole tree again each frame. (2) The learned ranges are trusted
      only while the player is active (`world_load::active`): during a load, a reload or a respawn nothing is read, the
      work waits, and the ranges are learned again after it. This IS a load-long region cache, the kind item 136's
      research R3 declined for door_watch (no proof the game never releases these regions within a load); it is kept
      narrow: world_mirror's own flag structures only, learned at the lowest anchor, never across a load or a
      not-active stretch, at most 4 ranges. (3) Past the 4 learning queries an address is read when door_watch's last
      second of regions holds it (`readable_cached`, no OS query), research 2's fallback; else "outside the heap". (4)
      The host names a group it could not read because of the heap (`world_mirror: group {g} not read on the host -
      outside the heap`, 20 a load). (5) The skip reason "buffer unreadable" (switch off, the OS called the buffer
      unreadable) is kept apart from "outside the heap". (6) The tree lines say whether `[flagman+0x190]` is set (the
      condition under which the game's setup puts the 10,000 keys of the groups 90000-99999 in the tree), and a walk that
      fails says why (`world_mirror: per-world tree not read whole - {why} ({ms} ms, flagman+0x190 {set|clear})`).
      Test `a_partial_tree_is_never_kept_whole`.
    - **Research 1, the cross-check (build 24's G2 log, static).** quest_watch at 08:00:49 and 08:05:24 lists groups
      0-5 and 9 as type-2 world buffers (`0x7ff46066..`/`0x7ff46067..`), so groups 3 and 4 had a type-2 node, not grace
      map's overlay: their skips came from the tree test. The skip lines came about 1.5 ms apart (08:00:53.046,
      .0475, .0489, .0504), and none of build 24's other ways out of the tree test fits: an unreadable head returns at
      once, a check over the budget made the apply wait (no skip line), and a whole walk was kept, so the next groups
      would have been answered from it in microseconds. Every skip was therefore a walk that passed 8192 nodes. That
      holds whether `[flagman+0x190]` is set or the map-block keys alone fill the tree; its value is logged now. The
      tree's addresses were never logged, so the buffers of groups 3 and 4 were not compared with the tree's: the new
      tree line and "first answer after the join" answer it in normal play.
    - **Log lines.** `world_mirror: flag heap {base}+{size} learned ({ms} ms, 1 query)`, `... flag heap now {ranges}
      (... query {n} of this load ...)`, `... flag heap not learned at {addr} ({why}; ...)` (6 a load);
      `world_mirror: per-world tree read: {n} nodes, {b} buffers, {u} node(s) not read ({ms} ms)` (3 a load);
      `world_mirror: group {g} skipped - {reason} (flag mode {m})` (20 a load); `world_mirror: first answer after the
      join: {n} groups per-world (of {m} applied)` (once a stay). door_watch's 60-message summary already names the
      askers per site.
    - **Tests.** `unseamless_core::world_mirror::tests::{an_address_outside_the_learned_heap_is_not_read,
      the_cache_key_ignores_the_draw_generation, the_host_rereads_at_most_every_5_s, skip_reasons_are_distinct}`;
      `net_watch::tests::ours_adds_the_hooks_with_their_own_label` (the OS counted once);
      `solo_rules::live_default_tests::mirror_cheap_reads_sits_after_boss_banner_far` (205, adjacent to `boss_banner_far`, on, stamp
      `[defaults 2026-12-08i]`; 185 and `a` in the copy; the table's end is pinned by the newest switch's test).
    - **Proof from normal play.** The whole session: world_mirror at about one OS query a load in door_watch's askers,
      no "slowest OS query" line naming it, fewer slow frames. A guest in a legacy dungeon or the open world: the tree
      line with its node count, then "first answer after the join: N groups per-world" (quest groups 3 and 4 at least).
    - **Still unknown.** Whether the mirrored groups bring NPCs to the guest once written (2026-12-07c/08's own
      unknowns); the tree's real node count and `[flagman+0x190]` (its line answers both); whether the game ever
      releases part of the learned run while the player stays active (no proof either way; the ranges are dropped at
      every not-active frame and every load). If the tree line shows a whole tree and groups 3 and 4 still read "not
      per-world by the tree", decision 5 (stand down) is the next step. Not run in game.

153. **Co-op progress written into a guest's own save survives a quit (2026-12-08, built, NOT run in game; spec
    `docs/plans/2026-12-08/11-co-op-progress-survives-a-quit.md`, sweep B3 of the build 24 playthrough).**
    - **What was wrong.** `flag_sync::home_write` writes the flags another's world changed into the guest's own world at
      once, but nothing asked for a save after it. G1 (build 24) last saved at 07:56:32.96, wrote 9910, 530, 532,
      10010500, 10010030, 1735, 18008542, 1041350700, 18000542 and 9800 after it, sat dead and quit with no save; its
      next run read 8 of 18 such flags as written and replayed the Scion's scripted loss alone.
    - **Research 1 (static + live): yes, a save in another's world writes the own world's flags.** The save request
      `0x14067B720(u8 respect_interval)` reads no world type: it checks a gate (`0x14080E8A0`), with a non-zero argument
      the 60 s interval (`GameMan+0xB88`), then `GameMan+0xAC0 != -1` and a global busy byte, and sets the request byte
      `GameMan+0xB72`. The game's in-game step `0x140AFD060` turns that byte into the save entry `0x14067CC40`, which
      serializes the slot (`0x14067EF00`, the save's event-flag data among it) and queues its write. Live: guests logged
      10 game saves in world 1 ("save written (arg 0x1, world 1, session Some(Client), request byte 1)"), and G1's
      07:56:32.96 save in world 1 kept every non-temp flag `home_write` had written before it (10010502, 10010800,
      10010801, 9103, 510030: none in G2's missing list). So decision 1 is built: our request in another's world is the
      same byte the game sets itself there.
    - **Research 2: a completion signal exists.** The save entry, when it queued the write, sets `GameMan+0xB80` to 1
      and clears the request word `+0xB72`; with `+0xB80` not 0 it refuses (busy). The in-game step polls the write job
      (`0x14067A480`) and puts `+0xB80` back to 0 when the job ended (directly, or through 3 when its result is read; a
      success and an error are not told apart from outside). So: a save entered with `+0xB80` = 0, then `+0xB80` seen not
      0, then 0 again = written. A write error (the game shows its own save error) would be read as written; the
      first-load proof check (log only, item 92) still names any flag missing afterwards.
    - **Research 3: the first load's check point is before the map's scripts.** It is the hook on the group rebuild
      `0x1405D0610` (return `0x140AF4910`, the own-world path of the MoveMapStep constructor): every group points at the
      save again, the map's event scripts start later in that load (docs/WORLD-CHANGES-PLAN.md fix 4, where an older
      build's queue was written at the same point). The re-apply runs there; if the character name is not readable yet it runs
      at the first frame at home, and its line says which ("in the load, before the map's scripts" / "after the load,
      its scripts may have run").
    - **Change (live switch 206 `coop_write_saves`, default on, stamp `[defaults 2026-12-08j]`; in the spec's own copy
      185 and `[defaults 2026-12-08a]`, renumbered by the build 25 merge).**
      - `home_write` (a write that read back, temp map flags left out as for the proof file) appends
        `w|seq|flag|0/1|unix ms|run|slot|class|play ms|name` to `pending-home-flags.txt` beside the logs (the mod's own
        file; the owner fields are the character's save slot `GameMan+0xAC0`, starting class PlayerGameData `archetype`,
        its play time `GameDataMan.play_time` at this run's first load, and its name) and arms the save: 2 s after the
        last co-op write, at most 10 s after the first, and at least 30 s after our last request,
        `solo_feel::request_save()` (the pickups' request, now `pub(crate)`; pickups keep their "not in another's
        world" rule).
      - The setter hook: a standing flag that now reads as the other state in the own world (world type 0) by anything
        but our re-apply writes `x|seq|flag|slot|class|play ms|name` at once (the player's newer state wins).
      - solo_feel's save entry hook (grace_watch's one hook on `0x14067CC40`) starts a watch with the last sequence;
        `GameMan+0xB80` 0 -> not 0 -> 0 writes `k|seq|slot|class|play ms|name` and drops those lines from memory; waiting
        lines (see the review fixes) are first written again with new sequence numbers in the same append. A save never seen
        writing (10 s) or still writing after 60 s keeps them.
      - The first own-world load of a run per character: `home_flags::plan` (last write per flag; dropped if older than
        the last `k`, or older than an `x` of its flag) re-applies, with the plain setter (5th argument 0), each
        standing line whose flag reads as the other state; written ones are counted, unreadable ones wait; the file is
        compacted (temporary file renamed over it) to the other names' standing lines and this name's re-applied or
        waiting ones; a re-apply arms a save.
      - Off: build 24 (no save request, no file; the proof check still logs). No message, no player-visible text.
    - **Review fixes (2026-12-08, after the implementer's pass; built, NOT run in game).**
      - A line is a character's only by name AND save slot AND starting class AND play time
        (`home_flags::is_same_character`: the loaded character has played at least the line's run-start play time, less
        `PLAY_SLACK_MS` 60 s). The name alone let a first load write boss and story flags into another character with
        the same name (another slot, a character made again in the slot, another Steam account sharing the install):
        the failure item 89 retired the old queue for. Another character's lines are neither written nor dropped
        (counted in the first-load line); marks (`k`, `x`) carry the same owner fields and cover only that
        character's lines. A write with no first load seen in its run carries the play time at the write (a crash
        reload of an older save then keeps it waiting rather than risk another character).
      - Lines kept at a first load (flag unreadable, or the re-apply did not read back) are not in memory, so a save of
        that run does not hold them; they used to stand with their old sequence and the next `k` mark covered them, so
        they were dropped at the following load. Now they stand as waiting: a save mark never removes them, and when a
        mark would cover them they are written again with new sequence numbers (`home_flags::carried`) before the mark,
        in the same append. A co-op write or a superseding change of the flag replaces a waiting line as any other.
      - Our save requests stay `SAVE_MIN_GAP` 30 s apart (a host opening a chest every few seconds made a full save
        every few seconds); the journal covers a quit in between. A save with only waiting lines standing is not
        watched. The "save finished" line times the save entry to flag_sync's next tick (an upper bound for the frame
        that built the slot), so normal play shows whether our saves hitch.
    - **Log lines:** `flag_sync: co-op writes saved ({n} flags since {t} s; answer {a}, request byte {b} -> {c})` (200 a
      session); `flag_sync: save finished - pending home flags saved up to sequence {N} ({k} flags on disk, {w} still waiting
      for a later load; save entry to the next tick {ms} ms)`; `flag_sync: first load of a new run ({when}; slot {s},
      class {c}, played {h} h) - {k} of {m} co-op flags re-applied ([..]), {j} already written, {s} saved, {p}
      superseded by later progress ([..])[, {w} kept for a later load ([..])][, {f} lines of another character with
      this name left alone]`; `flag_sync: pending flag {F}
      superseded ({value} by {who})` (20 a session); `flag_sync: pending home flags file written` / `unreadable ({why})`
      once a session each.
    - **Open, answered by those lines in normal play:** that a requested save in world 1 is made ("co-op writes saved"
      then "save finished" within seconds), and that a quit before it brings the flags back ("N of M co-op flags
      re-applied" at the next start, no replayed story event); that the play time and slot read at the group rebuild
      are the loaded save's (the first-load line prints slot, class and hours; a character's own lines counted as
      "another character" there would mean they are not loaded yet, and the lines then wait, never written wrongly);
      whether our saves hitch (the "save entry to the next tick" time).
    - Tests `unseamless_core::home_flags::tests` (`line_round_trip`, `save_debounced_2_s`,
      `only_missing_flags_are_reapplied`, `a_line_older_than_the_last_save_is_not_reapplied`,
      `a_flag_changed_since_by_own_progress_is_not_reapplied`, `compact_drops_saved_and_superseded_lines`,
      `another_character_with_the_same_name_gets_nothing`, `a_line_kept_unread_stays_after_a_later_save`),
      `solo_rules::live_default_tests::coop_write_saves_sits_after_mirror_cheap_reads` (adjacency only since the merge; the end and the stamp: `held_death_place_ends_the_table`).

154. **Only the guest's grace menu passes the host's time; script and load time sets stay local (2026-12-08, built, NOT
    run in game; spec docs/plans/2026-12-08/12-only-the-grace-menu-passes-time.md, sweep B5).**
    - **What was wrong (build 24 logs).** A guest forwarded every call of the time set `0x140644750(WorldAreaTime, h, m,
      s)` (switch 60 `guest_pass_time`) and the host applied all 11: 10:30:00 three times at the join and at loads (the
      Stranded Graveyard's own event set, event 18000020), then sets that echo the host's own clock (host 00:17, request
      00:17:10). A guest's load could drag the host's sky and NPC schedules, and a late echo could move its clock back.
    - **Research (static, read-only, 2.7.2.0).**
      1. The set has two direct callers: the thunk `0x1406443A0` (`sub rsp, 0x28`; refuses while `WorldAreaTime+0x114`
         is set; its call returns to `0x1406443B2`) and one call in the load code `0x140AFD520` (return `0x140AFD6A3`,
         inside an obfuscated stretch; not charted further, logged as "other"). The thunk has three callers: the time
         controller's ApplyTime step (`CSEventWorldAreaTimeCtrl::STEP_ApplyTime` `0x14060F970`, named by the step table
         `0x14009CAF0` fills at `0x143D70000`; return `0x14060F9CC`; it applies the controller's `+0xAC/+0xB0/+0xB4`, then
         the world reset with `+0xC4`), the event script's time-set instruction `0x140576AC0` (its immediate arm, return
         `0x140576BA8`; its faded arms go to the controller's requests `0x140610320` and `0x14060E870`) and FieldArea's
         world-ready check `0x140622A10` (after a load or cutscene it applies the area's pending time `+0x188..+0x18B`;
         return `0x140622C22`).
      2. The menu's call does pass through the thunk, and the thunk's caller (ApplyTime) is shared: the grace's pass time
         (talk command c1_135, item 21's twelfth set) calls the controller's request with the rest flags `0x1406103F0`
         from the talk executor `0x140EA87F0` (return `0x140EAB806`, its only direct caller); the event script's faded
         set uses the request `0x140610320`; both are applied later (after the fade) by the same ApplyTime step. So the
         set's return address alone cannot tell the menu from a script; the request one step earlier can. The
         request's guard (vtable slot 10 `0x14060F6A0`) only reads the controller's step (`+0x40`); nothing there asks
         about multiplayer.
    - **Change (live switch 207 `pass_time_menu_only`, default on, stamp `[defaults 2026-12-08k]`; 185 and `a` in the
      spec's copy).** solo_feel observes the request `0x1406103F0` at its entry
      (`PASS_TIME_REQUEST_PROLOGUE`, 16 moved bytes, no relative instruction): called from the talk command, its time is
      remembered. At the set, the caller is told by `[rsp]` (the thunk's return) and `[rsp+0x30]` (the thunk's own
      caller): ApplyTime with a remembered menu request for the same time within 60 s = menu; ApplyTime without = script;
      the event instruction = script; the world-ready check = load; anything else = other
      (`unseamless_core::pass_time::caller_of`). A guest sends only menu sets (`pass_time::forward`). The host ignores a
      request within 60 s of its own clock, across midnight too (`pass_time::is_echo`), and applies the last other one.
      Off: every guest set is sent and every request applied (build 24). The time of day keeps cycling on both games
      (owner, 2026-12-08); only the guest's script and load jumps stop reaching the host.
    - **Mixed builds.** No wire change (`usc_time` as before). A build 24 guest still sends its script and load sets; a
      build 25 host drops its echoes, not its script sets. A build 25 guest with a build 24 host sends only menu sets.
    - **Log lines (solo_feel's capped lines).** Guest: `pass time: the guest's {menu|script|load|other} set {hh:mm:ss}
      (caller rva {x}) - {forwarded|left to the game}`; at the request: `pass time: the grace menu asked for {hh:mm:ss}
      ({guest|not a guest})`, or the request's other caller with its rva. Host: `pass time: request {hh:mm:ss} from
      {peer tag} - {applied|ignored (echo of {hh:mm:ss})|ignored (a later request replaced it)|not applied (no clock
      yet)}`.
    - **Open, answered by those lines in normal play:** whether the guest's grace menu offers and runs pass time at all
      (the "grace menu asked" line on the guest), and whether its ApplyTime set reaches the set on a guest (the "menu ...
      forwarded" line); a recognised menu request whose set never comes is visible as a request line with no set line.
    - **check-source.** Prologue `PASS_TIME_REQUEST_PROLOGUE`; charted call sites `PASS_TIME_THUNK_RETURN_OFFSET`,
      `PASS_TIME_APPLY_RETURN_OFFSET`, `PASS_TIME_SCRIPT_RETURN_OFFSET`, `PASS_TIME_READY_RETURN_OFFSET`,
      `PASS_TIME_MENU_RETURN_OFFSET` (each a call of its target inside its function, no relocated byte).
    - **Tests.** `unseamless_core::pass_time::tests::only_the_menu_is_forwarded`, `an_echo_within_60_s_is_ignored`;
      `solo_feel::tests::pass_time_sites_follow_their_functions`;
      `solo_rules::live_default_tests::pass_time_menu_only_sits_after_coop_write_saves` (adjacency only since the merge; the end and the stamp: `held_death_place_ends_the_table`);
      `pass_time::tests::without_the_request_hook_every_set_is_forwarded` (review fix below).
    - **Review fix (2026-12-08).** The request hook was installed whatever the switch said, so switching
      `pass_time_menu_only` off gave build 24's decision but not its code. Now `solo_rules::pass_time_menu_only_off_at_start`
      (read once at install, like `door_watch_off_at_start`) leaves `0x1406103F0` unhooked when the switch file says off,
      and `solo_feel` records whether the hook went in (`PASS_TIME_REQUEST_HOOKED`; `hook_entry` returns it). Without
      the hook (off at start, or its bytes did not match) no menu evidence can come, so the rule stays out of effect for
      the run (`pass_time::menu_only_in_effect`): every guest set is forwarded as in build 24, even if the switch is
      turned on later, and a grace menu pass time is never lost. Install log lines say which. The host's echo test needs
      no hook and still follows the switch.

155. **The first wipe is never missed, the grace repair stops, and three small fight fixes (2026-12-08, built, NOT run in
    game; spec docs/plans/2026-12-08/13-the-first-wipe-and-small-fixes.md, sweeps A and B9 of the build 24 playthrough).**
    - **Research 1 (static, read-only; settled).** `respawn_target::tick` sent this player's place only while the other
      game asked (spectate HUD) or the other player read dead; a dead player's place carried block 0 (no live place for
      a dead player), which the host's wipe test (`fresh_place_alive`: fresh, block not 0, the fight's area) reads as no
      place at all. Sending while held has no side effect on a receiver's respawn choice: `choose()` and
      `living_spot()` take living places only; a dead place is used only by the everyone-down grace fallback (its grace)
      and by `follow_host::traveller_down` (a traveller that went down: the usual release applies, correct for a held
      player); `forget()` returns living places only. A dead place only replaces that player's older living place, so a
      respawn never goes next to a dead player. No "held" mark is needed. The held guest's own place logic is unchanged
      otherwise (the hold reads the HOST's places).
    - **Research 2 (static, settled).** See item 130's correction: +0x10 is what the game's level function returns, not
      list membership (the lookup finding the item) or usability (+0x11). Build 24's read-back showed +0x12 climbing by
      one with each repair, so the write was not idle either: every load's touch request bumped that byte. A later build
      can test "flag lit and (no item or +0x11 = 0)" and bring the repair back once it is shown to take.
    - **Research 3 (PORT item 129, NOT settled).** R1b (does the AI's own search keep a 0 HP PlayerIns as its target?)
      is recorded as not settled statically. Build 24's host log (live, read-only): after the guest's deaths at 08:04:53
      and 08:19:30 the boss kept the guest's copy at HP 0 as its target for about 2-3 s and then chose another target by
      itself; the other ~100 "target peer copy (dead)" lines (08:26:44 on) were a revived copy at HP 522 whose death
      flag was still set, fighting (a label fault, not a dead target). So decision 4 is log only (the spec's rule for an
      unknown R1b): `boss_target::PEER_CLEAR_BUILT` = false.
    - **The 08:26:08 host death (log reading).** The host's 0 HP was at 08:26:08.48; the game ran its death sequence's
      first step only at 08:26:14.46 (6.0 s later; the guest's held deaths: 2.7-2.9 s), by which time the guest was dead
      (its place said dead at 08:26:12.6), so that step's exit was "no other player alive" and the wipe was noted. No
      hold was due. Decision 6's line names the first step's delay after 0 HP so the next case reads directly.
    - **Built.**
      - `respawn_target.rs` (decision 1, new switch `held_death_place`): `held_death_sends` (pure): held by boss_rules,
        or at 0 HP with this player's fight on or recent (`boss_rules::fight_recent`, now `pub(crate)`), never while it
        reads alive. Then the place goes at once (rising edge) and every second (`SEND_EVERY`, kept under the wipe
        test's 2 s freshness) with this player's own block (`boss_rules::own_block`, dead players included), alive
        false and the fight flag. Line `respawn_target: sent this player's place: block .. fight .. alive false (held|dead
        in a boss fight)` once per such death (50 a session).
      - `solo_rules.rs` (decision 2): `grace_list_repair` (87) default off, its text says so; with it off the test still
        runs once per grace per load and writes the "missing" line with the item's bytes (`repair_probe_text`), no
        touch request, so no read-back and no "did not take".
      - `boss_watch.rs` + core `boss_target.rs` (decision 3): `Facts.boss_active` (the boss's handle in a boss bar
        slot now, `boss_rules::boss_view().bars`) and `Facts.this_in_fight` (`boss_rules::fight_on`); fix B (the lone
        replan) needs `fix_b_gate`: an active boss and a living player in its fight. Fix A is unchanged. Line
        `boss_watch: fix B skipped - boss {h} inactive|no player in its fight` once per stretch with no target
        (`fix_b_skipped`: only when build 24 would have replanned), inside the retarget cap.
      - Decision 4: `boss_target::dead_peer_target` (a peer copy at HP 0 whose player's fresh place says dead, the host
        alive) -> `boss_watch: boss {h} targets the dead guest copy #{i} - logged only`, once per case. The target line's
        label is `alive, death flag set` for a copy above 0 HP with the flag (build 24 said "dead").
      - `revive_players.rs` + core `revive.rs` (decision 5): `re_death_step` warns "died again" only with HP 0 or a
        death animation (`is_death_anim`: the 18000-18999 group, any prefix); a latch set again on a living copy writes
        one info line and keeps the watch open. `boss_rules.rs`: "died in a scripted loss" once per death (it follows
        the reason line's budget, `skip_line` now returns whether it wrote).
      - `boss_rules.rs` (decision 6): `not_held_line` at every exit of `gate_start` for this player's own death (switch
        off / not armed, a release still running, a guest's story move, not in a session, no other player alive, not at
        0 HP, scripted loss), one per own-death sequence, 10 a session: `boss_rules: own death not held - {why} ({guest|
        host} alive {y|n}, fight {y|n}; first step {s} s after 0 HP)`.
    - **Review fixes (2026-12-08, static review of the built spec; built, NOT run in game).**
      - The rising edge in `respawn_target::tick` never fell back inside a session (`held && !swap(held)` skipped the
        swap while not held), so only a session's first held or fight death sent at once and wrote its line. Now a stage
        (`held_stage`: 0 none, 1 dead in a boss fight, 2 held, `HELD_STAGE`) is stepped every tick and each rise
        (`stage_rises`) sends at once and writes the line. Because HP 0 comes 2.7-6 s before boss_rules holds the death,
        a held fight death now writes `(dead in a boss fight)` at 0 HP and then `(held)` when the hold begins (build 24
        evidence; the first fix wrote only the first). Test `respawn_target::tests::every_held_death_of_a_session_rises`.
      - 3+ players: the hold and wipe tests read `fresh_place_alive`, which took the newest place of ANY sender. With a
        held player now sending a dead place in the fight's area every second, a third player's living place could be
        hidden by whichever arrived last, and a death could be noted as a wipe. `fresh_place_alive` now folds every
        sender's fresh in-area place (`places_alive`: any alive -> alive, else any dead -> dead, else none); with two
        players (one sender) the answer is unchanged. `respawn_target::any_place` serves the guest's stale-bar guard
        (`host_fighting`: any sender's living fight place since the load) and decision 4's `other_held` the same way.
        Test `respawn_target::tests::a_living_sender_outweighs_a_held_ones_dead_place`. A build 24 receiver keeps its
        newest-of-any reading (no change it can see; with two players it reads the same).
      - Decision 6: after a normal (not quiet) release of a held death, the game's next first-step call for the same
        sequence took the After::Normal exit and wrote a false "own death not held - the last hold's release still runs"
        line, spending the 10-line budget. The hold path now marks its sequence (`NotHeldLines::mark`, no budget). Test
        `boss_rules::tests::a_held_death_released_normally_is_not_named_unheld`.
      - Decision 2's line with the repair off no longer says "was missing from this game's grace list" (it then printed
        `in this game's list: yes`): `read lit with its +0x10 byte at 0 (the old "missing" test; +0x10 is not the list
        level, PORT item 155)`.
    - **Switches.** New `held_death_place` (208, after `pass_time_menu_only`, the table's last; 185 in the spec's copy),
      on; off = build 24. `grace_list_repair` (87) default off (on = build 24's write after every load). Stamp
      `[defaults 2026-12-08l]`, the batch's final stamp (`a` in the copy); `held_death_place_ends_the_table` pins 208,
      209 entries and the stamp. Decisions 3-6 have
      no switch (163 `boss_retarget` still gates fixes A and B and the decision 4 line).
    - **Mixed builds.** No new message kind or layout: the place (kind 25) keeps its ten fields. A build 24 receiver
      reads a held player's dead place with a real block: its wipe test now sees it as dead (better than build 24's own
      sender); its respawn choice ignores dead places as above.
    - **Tests.** `respawn_target::tests::a_held_death_sends_its_place`; `unseamless_core::boss_target::tests::
      fix_b_needs_an_active_boss_with_a_player`, `a_dead_held_peer_target_is_named_only`; `unseamless_core::revive::
      tests::died_again_needs_hp_0_or_a_death_animation`; `boss_rules::tests::an_unheld_own_death_names_why_once`;
      `solo_rules::grace_readback_tests::the_missing_probe_names_the_list_with_the_repair_off`;
      `solo_rules::live_default_tests::held_death_place_ends_the_table` (adjacency to `crit_every_enemy`, the end, 87
      off, the stamp) and `only_the_switches_that_say_they_start_off_are_off` (now lists `grace_list_repair`).
    - **Proof from normal play.** The next wipe where the guest died first: the guest's `... alive false (dead in a boss
      fight)` then `... alive false (held)` places, the host's `wipe owed (all down here)` and `death reset pending
      sent`, no stale bar; the same on every later wipe of the session. Every load: the `the old "missing" test` line
      with `grace_list_repair is off` and no "did not take". A reset or left boss: `fix B skipped`, no replan lines.
      Not run in game.

156. **A smaller log, and probes for what build 24 never logged: crit co-op, the award caller, the crash filter
    (2026-12-08, built, NOT run in game; spec docs/plans/2026-12-08/14-smaller-logs-and-missing-probes.md).**
    - **Why.** Build 24's host log ran at 291 KB a minute (11.05 MB in 38 min; build 23 252), the guest's G2 at 319
      (10.4 MB in 33 min). The biggest families (host): the trace windows' side-channel tag 0x55 lines (1.9 MB), the
      other trace lines (1.7 MB), `combat: msg` (1.29 MB, 6.6k of 7.9k lines the unnamed 0x46/0x47/0x57), the 2 s lines
      (`net: messages`, `net: side channel to`, `net_watch: hooks over 2 s`: 1.4 MB), talk questions (657 KB), SpEffect
      and world-condition lines (684 KB), `flag:` lines (359 KB), the census and the door-prompt finder.
    - **R1 (the proof lines, decision 2).** Every "Proof from normal play" of the plans 2026-12-08 (01-14), 2026-12-07c
      (01-11) and every "One-Run Proof" of 2026-12-07 (combat 01-05) was read and its lines listed by how they start in
      the log: core `log_budget::PROOF_LINES` (74 lines). Each was mapped to a family of decision 1's table
      (`log_budget::CAPS`): none is in a counted cap that could cut it. Exempted by name: the combat messages a proof
      reads (combat 01 P2/P3: the hit records 0x0F and 0x15 and 0x1C; combat 05: the riposte 0x12), which keep build
      24's P3 budget, and the hook-timing windows with a long frame (spec 2026-12-07c/11's stall probe). Under a cap
      that always writes the first line of each key: the host's boss flag line of 12-08/04 (`flag:`: 2 a load per flag),
      the crit lines at the first throw (50 a session). In no capped family (review fix): every in-session world
      condition line (07c/02's own-world answer and the 9005800 / 9005801 fog verdicts are often a key's third or later
      change of a load; the per-key cap applies outside a session only). The `draw_watch` dump line of 07c/08 is in no capped family (draw_watch is not capped).
      Test `log_budget::tests::no_proof_line_is_capped` checks the table.
    - **R2 (the crash filter's interval).** The guard re-asserts on its own thread (`usc-crashdump-guard`) with one
      `SetUnhandledExceptionFilter` call; no game frame waits on it (0 ms a frame), far under the 0.1 ms rule: the
      interval is 1 s while a session is on (`crashdump::note_session`, set every frame from net_trace's event tick),
      3 s outside.
    - **R3 (crit co-op's flag).** See item 142's build 25 bullet: the flag word did not move in 2.7.2.0; why
      `consider()` never sees it up is answered by the new probe.
    - **Changes (all under live switch 178 `log_budgets`, no new switch; off = build 23's logging as before).**
      - Core `log_budget` (new, pure): the cap table, `Lines` (per scope), `PerKey` (per key per scope, 8192 keys at
        most), `Steady` (on change or every 30 s), `out_of_session_due`, `cap_line` (`log_budgets: {what} capped at {n}
        for this {window|fight|load|session}`), the combat type split, the link-state key, the proof table.
      - net_trace: a trace window writes 1000 lines (build 24 3000), 100 per message type (the rest counted in the
        window's summary: `; past 100 lines of their type [0x36 x812, ...]`), the side channel's tag 0x55 counted (`;
        side channel tag 0x55 xN (B) counted`); no window for another game's finished load or for the session becoming
        None / OnLeaveSession (one line the first time). The per-member `net: messages` lines are summed and written
        when a type new to that member this session shows, else every 30 s (`over N s` = the summed time).
      - coop: `net: side channel to` on a change of its state number, else every 30 s.
      - net_watch: `hooks over 2 s` windows with only the slots' time every 30 s; a window with a long frame always.
      - combat_watch: the combat messages no proof reads (0x46, 0x47, 0x57, 0x30) 500 a boss fight and 100 a load
        outside one (P3's scope), inside P3's budget.
      - solo_rules: talk questions 100 a load and 100 a talk window (build 24 400 / 300); outside a session (lobby None)
        a world condition 2 lines a load per key and 50 condition lines a load (review: in a session every change).
      - stamina_watch (the event SpEffect log): one (effect, entity) pair 2 lines a load (its first and one count
        line); one effect's first lines for 4 entities a load (the rest counted, their count lines cut too).
      - flag_sync: one flag's `flag:` lines and one temp flag's reset-watch lines 2 a load each.
      - presence_probe: the census on a change of its players' part, else every 30 s. objact_watch: the finder and
        finder-input lines outside a session every 30 s (every change in a session).
      - Decision 4, item_popup + flag_sync: the award line's caller is the absolute return address read at the hook's
        entry, printed `eldenring+{rva}`, `{module}+{offset}` (one module question, only for an address outside the
        exe), or `{addr} (no module), called from eldenring+{rva}` (the first exe return address in the next 16 stack
        slots: a hook's trampoline called the award). Build 24 printed `rva 0x9953a2ab1` (outside the image).
      - Decision 5, crashdump: `crashdump: our crash filter was displaced by {module} for {ms} ms - restored (at most:
        ...)`, once per episode; an episode a displacer kept re-taking ends with `... ended after {n} re-asserts in {ms}
        ms`; 1 s between checks in a session.
    - **Review fixes (2026-12-08, after the build; built, NOT run in game).**
      - World conditions (important): in a session no condition budget applies (build 24's 8000 session cap only); the
        per-key 2 a load and the 50 a load stay outside a session. A proof is a key's Nth change (build 24, guest G2,
        L16: 9005800's own-world verdict changed 7 times while the players walked through its fog); capping it this
        way saved about 4 KB a session. `no_proof_line_is_capped` now also checks that no in-session condition proof
        line is in a capped family; the solo_rules test walks the 7 changes.
      - SpEffect load-end count lines: admitted against the load that ended (`EffectCaps::admit_pending`, once per pair
        whose first line was written, past its 2 lines too); the first build asked the new load and dropped every one.
      - Combat messages no proof reads: their scope also ends when a boss fight ends, so the field after a fight gets
        its own 100 (it inherited the fight's count and capped at once).
      - Crit probe: 50 lines a session and 10 a stretch outside one (the scope moves on entering or leaving a session),
        so solo crits before a join no longer use up the session's lines; the set is named by its real
        `WorldChrMan::chr_sets[i]` index (or "open field"), not its place in a filtered list.
      - Award caller: the stack scan takes an exe address only when the OS says its 7 bytes before are readable and
        they end in a call instruction (E8, FF 15, FF /2 forms); the line says `(stack scan: the first exe return
        address)`. A data pointer into the exe is passed over.
      - `flag:` and temp-flag lines: their per-key scope is `world_load::log_scope` = the load and the session roster's
        changes (combat_caps' roster read bumps `world_load::roster_changed`), so a guest's join, leave in place and
        rejoin start the 2 lines over on a host that stayed in one load.
      - `net: messages`: a member and direction with no message for a whole 2 s window writes what it had summed
        (`...; then none for a window (forgotten until it sends again)`) and is forgotten, so a rejoin in place writes
        its first line at once with the new link's counts only.
      - Size: the in-session condition lines (+about 4 KB a session), the field's 100 after each fight and the quiet
        members' lines leave the estimate below about the same.
      - Tests: `solo_rules::script_watch_tests::condition_lines_are_capped_per_key_and_outside_a_session` (extended),
        `stamina_watch::tests::a_pairs_count_line_at_a_load_end_is_written`,
        `combat_watch::tests::the_field_after_a_fight_gets_its_own_budget`,
        `crit_coop::tests::solo_crits_never_use_up_the_sessions_probe_lines`,
        `item_popup::tests::only_an_address_after_a_call_is_a_return_address`,
        `world_load::tests::the_log_scope_moves_on_a_load_or_a_roster_change`,
        `net_trace::tests::a_quiet_member_is_forgotten_and_a_rejoin_writes_at_once`.
    - **Expected size (static: decision 1's rules applied to build 24's own log lines, a simulation, not a run).** Host
      11.05 MB -> about 5.6 MB (about 149 KB a minute, 51 % cut); guest G2 10.4 MB -> about 5.8 MB (about 177 KB a
      minute, 44 %: its combat reads in fights and its talk lines stay larger). The next session's log answers it.
    - **Not changed (the code's facts).** door_watch's event dumps are already once per event id per session (start-up
      scripts 0 and 50 per block): build 24's 597 lines are 473 different events' first dumps. join_speed's
      TexStabilizeWait lines (17 KB, a load's own diagnosis) stay.
    - **Tests.** Core `log_budget::tests` (10, `no_proof_line_is_capped` among them); `net_trace::tests::
      a_type_has_its_own_lines_in_a_window`, `side_tag_0x55_is_counted`, `fewer_windows_open`,
      `member_counts_are_summed_between_lines`; `net_watch::tests::slot_only_hook_lines_every_30_s`;
      `solo_rules::script_watch_tests::condition_lines_are_capped_per_key_and_outside_a_session`;
      `stamina_watch::tests::effect_lines_are_capped_per_pair_and_per_effect`;
      `presence_probe::tests::the_census_is_keyed_by_its_players`; `item_popup::tests::the_award_caller_names_its_module`;
      `crashdump::tests::a_displacement_is_named_and_timed`; `crit_coop::tests::the_probe_names_each_crit_stage`.
    - **Still unknown, answered by lines in normal play:** why crit co-op never acts (the probe's flag word and set at
      the first throw); the real log size (the next session's file).
157. **Crit co-op lets the other player hit the enemy during a crit, both ways: a hit gate in the damage apply, and the
    live status 4 (2026-12-08, built, NOT run in game; features/crit_coop.rs, PORT items 142 and 156).**
    - **The owner's report (build 24).** "While the guest was performing the critical hit animation, I was unable to hit
      the enemy. when the host performed the animation, the guest was also unable to hit the enemy." Crit co-op (item
      142, switch 184 `crit_every_enemy`) never worked in build 24.
    - **Research (2026-12-08, read-only: static analysis of 2.7.2.0 and build 24's logs).**
      - The walk's gate was wrong. A live character's `ChrSetEntry` reads 4 at +8 (the SDK's `chr_load_status`, its
        `ReadyForActivation`) and 4 at +9 (`chr_update_type` in the SDK, the entry's target state); 2/2 is a loaded but
        inactive character. Live census (build 24, host): 15 enemies at 4/4, 45 at 2/2; this player 4/4 in every census
        line, a present partner 4/4 (218 of 238 guest census lines), 2/2 or 4/2 while away or loading. crit_coop only
        touched status 2 entries, so it never reached a live enemy. The same constant (`presence_probe::STATUS_ACTIVE`
        = 2, the SDK's `Active`) gated presence_probe's detail and its camera lever, and `native_nameplates::
        active_characters` compared the SDK's `ChrLoadStatus::Active` (2): the partner's marker and spectate's partner
        pick (it uses `active_characters`) only saw inactive entries. claim_watch, boss_rules, combat_watch and the
        other set walks already gate on 4.
      - The refusal is in the damage apply `0x140444BD0` (rdi = the victim's damage module, rsi = the attacker, rbx =
        the damage struct, r14b = 1 for a network hit). At `0x140444C61` it loads the victim's action-modifier word (the
        module container at the owner `ChrIns`+0x190, its action-flag module at +0x8, the word at +0x40; the owner is
        `[module+8]`, the getter `0x14043D2E0` the apply calls just before). Bit 2 set (action 68, invincible during a
        throw as the attacker): the hit is skipped; else bit 3 set (action 67, invincible excluding throw attacks, the
        crit flag) and the struct's byte +0xD9 not 2: skipped; +0xD9 = 2 goes on with the throw marker (the throw's own
        hit, as action 67's name says; static reading only). That is the only test of bit 3 on the damage path. Network
        hits (0x0F) are applied by the WorldChrMan task of group 0x4A (`0x140511320` -> `0x14050F520`, the apply with
        r9b = 1), possibly before the PostPhysics clear ran; local hits come through the hit test's slot 7.
      - Live 08:27 (Margit, build 24): the guest's riposte (0x12 sent) and the host's own hit reached slot 7 while the
        enemy was thrown (both games logged its throw state 4/6) and were refused by this gate.
    - **The change.**
      - A register-only hook at `0x140444C61` (`CRIT_GATE_PROLOGUE`, the 15 bytes of the three loads; checked with
        peek.cjs; a scan of every rel8/rel32 branch and call in the executable finds none into them; check-source lists
        the guard), placed through `hook::place_jmp` (recorded in `patch::OURS`). With nothing to open it returns
        ilhook's moved copy of the three loads (the game's own path). To open a hit it redoes the loads, sets rax to the
        action-flag module and rcx to the word with bit 3 cleared (never memory) and resumes at `0x140444C70`. A hit is
        opened (`gate_verdict`) when crit co-op is on (the host-synced setting and `crit_every_enemy`, an atomic the
        frame tick sets), bit 3 is set, bit 2 is not, +0xD9 is not 2, the attacker's vtable is `PlayerIns`
        (`0x142A81CB0`, RTTI checked by check-source), the victim is not a `PlayerIns`, its chr type is not friendly (0,
        1, 2, 8, 17, 19), and the victim is in a crit: its throw node reads 4 or 6 (`claim_watch::throw_of`, guarded
        reads) or it is in the tail table (thrown within 3 s, 8 slots, filled by the frame walk). rax is checked to be
        the damage module's owner first. The hook may run on any task thread: guarded raw reads, atomics only, no lock,
        log line or allocation; a panic returns the original path.
      - The status: `presence_probe::STATUS_ACTIVE` = 4 (its status names now read 2 Inactive, 4 Active), used by its
        detail and camera lever; `native_nameplates::active_characters` reads the raw byte and compares with it (so
        spectate's partner pick follows); crit_coop's walk takes status 4 and target 4.
      - crit_coop: no PostPhysics memory clear and no "a player is throwing" arm any more; the walk (game thread, reads
        only) fills the tail table and writes the lines: the probe's stages (item 156, now ending with what the hit
        gate does), once per crit `crit co-op: enemy cid {cid} (chr type {t}) took a hit from {own player|player copy}
        during its crit ({local|network} apply; throw state {s} | get-up {ms} ms after; {n} hits opened)` ({n} = hits
        opened since start), once per enemy `crit co-op: enemy cid {cid} (chr type {t}) kept its vanilla
        invincibility: a hit from {who} was refused with no throw seen ({path} apply; throw state {s})`, once per
        load `crit co-op: load {k}: {n} enemies live at status 4 / target 4 in the walked sets ({m} entries at any
        other status)`, and every 60 s when the window counted something the opened (local / network), refused and
        owner-mismatch totals.
        80 crit lines and 40 load lines a session, one cap line each. The hook's notes reach the tick through a 16-slot
        atomic ring (lost notes are counted in the totals line).
      - Switch `crit_every_enemy` off: build 23's open-field clear, as before (the hook opens nothing). No new switch.
        solo_rules installs the hook after parry_sole; the switch's text now names the hit gate.
    - **Tests.** `crit_coop::tests::only_a_players_hit_on_an_enemy_in_its_crit_is_opened`,
      `the_gate_redoes_the_loads_it_replaces` (the prologue's displacements are the SDK's fields, the resume is right
      after it, 4/4 is the live entry), `an_event_survives_its_words`, `the_ring_hands_events_to_the_tick`,
      `the_tail_table_holds_the_recent_throws`, `the_lines_name_the_hit`, `the_census_is_written_once_per_load`,
      `the_probe_names_each_crit_stage`, `friendly_characters_are_never_touched`; `presence_probe::tests::
      a_live_entry_is_status_4`.
    - **Still unknown, answered by lines in normal play:** whether a copy's hit on the host's enemy is applied by the
      host's own apply (network path) or decided in the guest's game first (the lines name the path of every opened
      hit); whether +0xD9 = 2 marks only the throw's own hit (an opened hit with +0xD9 = 2 is never touched); whether
      the walk sees the copy's throw on the other game (the probe's stage lines and the "kept its vanilla
      invincibility" line).
    - **Review (2026-12-08, five findings checked against the code and the executable; static, not run in game).**
      - Fixed: the path label. r9b (the apply's 4th argument, kept in r14b) is 1 on local paths too: slot 7 sets it
        when the damage struct's +0x25E is set, and its other apply call takes it from the word table at `0x142A3B588`
        (low byte 1, high byte 0: the call is made with r9b = 1, for relation results 4 and 5); a thunk near
        `0x14044D19C` passes 1 as well. Only the 0x0F receive (`0x14050F520`, its call returning at `0x14050F83A`) is
        the network path. The gate now reads the apply's
        return address at rsp + 0x48 (the apply's frame: `mov [rsp+18h],rbx`, three pushes, `sub rsp,30h`;
        `CRIT_APPLY_PROLOGUE` guards those 12 bytes at `0x140444BD0`, checked at install and by check-source) and
        labels a hit "network" only for `CRIT_NETWORK_RETURN_OFFSET`; check-source charts that call site (an E8 call
        of the apply inside the receive). The direct callers of the apply: `0x140445843`, `0x140445970`,
        `0x14044D2C0`, `0x14050F835`, `0x14052291A`, and tail jumps at `0x14044D182` / `0x14044D1B7`.
      - Fixed (two findings, one cause): the gate opened the thrower's own hits and ran solo. A crit player's
        projectile, lingering hit or follow-up in the 3 s get-up was opened, a change to vanilla play solo and in
        co-op; the owner's rule is the OTHER player's hit. Now the thrower is the victim's throw node `counter_party`
        (the SDK's `CSPairAnimNode` field at +0x18 of `CSThrowNode`, a `FieldInsHandle`), read by guarded raw reads in
        the hook while the enemy is thrown and kept by the walk in the tail table for the get-up (a second atomic per
        slot; a kept enemy keeps its slot, a changed slot is written victim 0, thrower, victim, and the hook takes the
        pair only when both victim reads agree). An attacker whose `field_ins_handle` is the thrower's keeps the
        vanilla answer. `GATE_ON` also needs a session now (lobby state Host or Client), so solo play is vanilla.
        When the handle reads empty the hit is opened as before; the probe's "thrown" line names the thrower class
        (`thrower own player | a player copy | not a player | not read (every player's hit opens)`), so normal play
        shows whether `counter_party` reads in 2.7.2.0. The probe line says `no session: hits stay vanilla` outside
        one.
      - Fixed: the 60 s totals line had no cap; now 60 a session (an hour), then one cap line, like the other two
        crit co-op families (which are not in `log_budget::CAPS` either).
      - Rejected: mixed builds (a build 25 game opening its local apply on an enemy a build 24 game owns, the owner
        refusing the 0x0F hit). Mixed builds are not a supported pairing: both players are told on the game's message
        line (`build_info.rs`, switch `build_warning`) and update together; the effect is a hit shown on one game
        whose HP returns at the next sync, nothing lasting; and the hook cannot learn a peer's build without a new
        message. Not changed.
    - **Review tests.** `the_thrower_is_told_by_its_handle`, `only_the_receives_call_is_the_network_path`,
      `a_kept_enemy_keeps_its_tail_slot`; `only_a_players_hit_on_an_enemy_in_its_crit_is_opened` (the thrower's own
      hits pass, thrown and in the get-up), `the_tail_table_holds_the_recent_throws` and
      `the_probe_names_each_crit_stage` updated.
    - **Still unknown after the review:** whether `counter_party` holds the thrower's handle on a thrown enemy in
      2.7.2.0 (SDK field, read here for the first time; the probe line says), and whether a copy's throw on the other
      game fills it with the copy's handle.
