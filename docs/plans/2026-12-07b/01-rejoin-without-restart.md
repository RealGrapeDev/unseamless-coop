# 01 - Leaving and rejoining without a restart: research and probes (the fix follows in the next plan)

Date: 2026-12-07. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live** (a log of test 8), **static** (read-only reading of
the 2.7.2.0 executable or of our code) or **inferred**.
Logs: H run 1 / H run 2 (the host's own logs), G1-G4 (the guest's four uploaded runs,
`dist/session-logs/2026-12-07-*_Partner_<id>/logs/`). Times on the host clock (H) unless marked G; the guest's clock
reads about 13.5 s ahead (checked on the guest's quit goodbye against the host's "goodbye from ...: quit", and on both
sides' link lines).

Source: the rejoin judge (two investigators, one judge who re-read every log, the code and the investigators'
claims). The judge's verdict: two defects, high confidence; `build_now` **no** (a short static study and probe lines
first). So this spec builds research and log-only lines; its "Planned fix" section is the design the next plan builds
from these answers (owner decisions 1-4 in the README).

Owner: "After creating a new character, it told the guest to restart the game to join the host, and upon restarting it
said the same thing. After the host restarted, and the guest restarted, it kept saying couldnt reach your friend to the
host and the guest. We could not resolve the issue and that was the end of the tests. Is there a reason we are forced
to restart to leave and rejoin or is there a way to fix this as well."

## Goal

- This build: one run answers the judge's open questions (what calls the veto method on an idle guest about 119.5 s
  after a load, who nulls the holder, what Steam holds for the partner before the first send of a link and on the
  first failed send), with nothing for the testers to do beyond the sheet.
- The next build (planned fix, below): leaving and rejoining work in place on both games, after a quit, a lost
  connection, F10, and with new characters; "restart the game" is never said for a state the mod can rebuild.

## What is true today

### Defect 1: "Joining again needs a game restart" (guest; live + code)

- The veto hook (`session_probe::log_veto_field`, on the container's veto method `0x1423F82E0`) runs its levers on
  ANY call of that method: it drives the session-established handler (when armed), lands the mod's socket holder at
  `[container+0x708]` (`land_socket_holder`), sets bit 2 of `+0x7C0`, and latches `VETO_FIELD_READ` for the process.
  Once latched it returns at its first line on every later call.
- G1: the veto came inside our own join (G 05:49:53.41, container ...44a0, bit 2 = 1), the holder landed, the join
  worked.
- G2 and G3: the game called the method by itself 119.53 s and 119.49 s after the world load (G 05:55:55.90, G
  05:59:25.08), with no join running and `+0x7C0` = 0. The hook landed a holder on that container (...33a0 in G2) and
  latched. At the next F9 (G 05:56:34, G 05:59:38) `[G+0x60]+0x708` read 0, so `holder_gate` gave `NullAfterLever`,
  `wanted_step` step 5 pushed `JoinFx::Block`, `JOINS_BLOCKED` was stored for the process and
  `session_flow::guest_cannot_join` (CANNOT_JOIN) was shown. Given the latch the block was correct (the game reads
  `+0x708` with no null check); the latch firing on a foreign call is the bug.
- G1 joined at +34 s and G4 quit to the title at +115 s: neither reached +119.5 s. A 12-05 guest run went to its quit
  menu at about +120 s with no such call, so a pure timer is likely but not proven.
- Not the cause (judge, re-checked): "the conn-graph shows the standup connection freed" (investigator 1) is wrong:
  `[+0x10]` reads as text in 9 of 11 conn-graph lines since 12-02, every successful join included; it is past the end
  of the 0x10-byte wrapper.

### Defect 2: "Couldn't reach your friend, no response. Try again." (both sides; live + code)

- When a partner process quits, the survivor keeps sending to it for 3-4 s after the goodbye. A host does not end the
  link on a goodbye: `coop::run_session` waits for `absence()`, which logged "its link still answers; link kept". The
  old game-link probe ping (`TransportStandupDriver::drive_p2p`, `USC-GAMEP2P#n`) also goes on every 2 s.
- Steam has already dropped the old session (state 0). Those sends open a NEW outbound session to the player who left
  (state 1, 578/588 B pending), which times out into state 5 (ProblemDetectedLocally).
- The mod never closes it: `steam::Networking` deliberately does not bind `CloseSessionWithUser`, and sends use flag 8
  (`SEND_RELIABLE`) without AutoRestartBrokenSession (32). So every send of the next link to that player returns
  EResult 35 for the whole 20 s `HANDSHAKE_TIMEOUT`, and `fail_session` shows "Couldn't reach your friend".
- Seen twice: H run 1 after G2 quit (state 0 at H 05:56:44, state 1 at 05:56:46, EResult 35 from 05:57:18); H run 2
  after G3's goodbye (goodbye 05:59:54, state 0 at :55, state 1 at :57, EResult 35 at 06:00:53 and 06:01:50).
- The FRESH partner (G3, G4) also got 35 on its very first send, 17-18 µs after "side-channel up" (synchronous). How
  that state got into a fresh process is not proven.
- Host F10/F9 keeps the same process and the same unclosed session, so it does not help.

### Why both restarting did not help (live)

They never restarted so that both were clean at once, and the guest never pressed F9 within 2 minutes of loading in:
G3 met host run 1's failed session; host run 2 linked at once (H 05:59:21) but G3 had passed +119.5 s 9 s before its
F9; G4 met host run 2's failed session from G3's goodbye.

### The mod's other permanent texts (static, code)

`lobby_stuck` ("a failed attempt's lobby state cannot be reset"), `!JOIN_OK`, `HolderGate::Unexpected` after the
first Client, LEAVE_REFUSED, and the host create driver's `Stopped(STOP_CONTAINER / STOP_NO_RESET /
STOP_CREATES_FAILED / STOP_NEVER_GONE)` which lead to HOST_CANNOT_OPEN. None fired tonight except the holder block;
the planned fix covers them too.

## Decisions

From the judge, kept
- This build is research and probes only (`build_now` no). Every probe line is log-only: no lever, no latch, no Steam
  call that changes a session.
- The probe lines ship in the same build as spec 02-04's fixes, so test 9 answers them while the rest is tested.

Added by this plan
1. **`JOIN_IN_FLIGHT` is added now, as a read-only label** (set by `call_join` around the wrapper call, cleared after
   it): the foreign-call line prints it, and the planned fix gates the levers on it. Setting it changes nothing.
2. **The stopgap goes on the test sheet**, not into code: the guest presses F9 within 2 minutes of loading in; after
   a quit, wait about 2 minutes and press F9 once.

## Research before code (read-only, results go in PORT item 120)

1. What reaches the veto method about 119.5 s after a load on an idle guest: the vtable caller of the readiness method
   that ends in `0x1423F82E0`, whether its `rcx` is `[G+0x60]`, and whether it runs only because the mod holds the
   online-availability or host-validity gate open.
2. The container cleanup: its address and prologue (for the log-only hook), its callers, whether any of them runs on
   the path of 1, and whether it releases `[container+0x708]`.
3. Whether releasing the holder frees the mod's standup wrapper (`STANDUP_CONNECTION`): this decides whether a re-land
   needs a fresh standup in the planned fix.
4. The establish handler `0x1423F67D0` and the session-established handler `0x1423F8820`: prologues for log-only entry
   hooks (first whole instructions, no relative operand), as `*_PROLOGUE` constants.
5. `SteamNetConnectionInfo_t` for the installed `steam_api64.dll`: its size and the offsets of `m_eState`,
   `m_eEndReason` and `m_szEndDebug`, from the Steamworks header of the version the DLL exports; a `const` size assert
   as `RealTimeStatus` has.
- Output only in the session scratchpad.

## Changes

### `crates/unseamless-coop/src/session_probe.rs`

- `static JOIN_IN_FLIGHT: AtomicBool`; `call_join` sets it before the join wrapper call and clears it after (every
  return path, a guard struct).
- `log_veto_field`: a new first step, BEFORE the `VETO_FIELD_READ` early return, with `rejoin_watch` on: when
  `JOIN_IN_FLIGHT` is clear or `rcx != [G+0x60]` ("a foreign call"), write the foreign-call line (below) at most once
  a minute and at most 20 a session. It reads `[rsp]` (the caller's return), then scans up to 0x200 bytes of stack for
  the first 4 values inside the game image (as return-address candidates; printed as rvas), `rcx`, `[G+0x60]`,
  `[rcx+0x708]`, `[rcx+0x7C0]`, the seconds since this game's last world load, the lobby and `VETO_FIELD_READ`. Every
  read checked (`>= 0x10000`, inside the readable-memory budget of door_watch). Nothing else in the function changes
  in this build.
- Log-only entry hooks (installed only when `rejoin_watch` is on at start and the prologue matches, else one warn line):
  - the container cleanup (research 2): caller rva, container, `+0x708` before, and after (read on the next frame),
    the holder's refcount (`[holder+8]`);
  - the establish handler `0x1423F67D0` and the session-established handler `0x1423F8820`: caller rva (ours or the
    game's), container, `+0x708` and `+0x7C0` before and after.
- `TransportStandupDriver::drive_p2p`: one line when its ping is sent after the side channel's link has ended (the
  peer it pings, the seconds since the link ended, `log_p2p_state`'s last state). The ping itself is unchanged here.

### `crates/unseamless-coop/src/steam.rs`

- `ConnInfo` (research 5) and `LinkStatus::describe_full(peer) -> String`: the same call as `describe` with the info
  struct passed: `state`, `end reason`, `end debug` (text, cut at the first NUL, at most 127 characters, scrubbed),
  then `describe`'s fields.
- No new binding that changes anything (`CloseSessionWithUser` stays unbound in this build).

### `crates/unseamless-coop/src/coop.rs`

All with `rejoin_watch` on:
- At each link start, right after the networking interface resolves and before the first send: one line with
  `describe_full(partner)` and the legacy `GetP2PSessionState` (through session_probe's reader).
- On the first send result that is not OK in a link (EResult 3 or 35): one line with `describe_full`, the seconds since
  the link start and since this game last saw a goodbye from that player (if any). Later failures in the same link are
  counted and summed in one line when the link ends or gives up.
- On a received goodbye: start counting this game's sends to that player; when the link ends (or 10 s pass) write
  `sends after the goodbye: n over s s; side channel state ...` with `describe_full`.
- On "link kept" (`Absence::Answers`): add the seconds since the last goodbye from that player, if any.
- On "never completed the handshake": `describe_full` and the count of failed sends.

### `crates/launcher/src/logsend.rs`

- The one-line summary gains flags read from the staged mod log: `veto outside our join` (the foreign-call line
  present), `EResult 35 on first send` (the first-failure line with 0.0 s since the link start), `joins blocked` (the
  block line present). Words only; no counts of IDs.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `RejoinWatch` (index 145) to `enum Live`; `LIVE_NAMES`:
  `("rejoin_watch", "log only: every call of the join veto method outside our own join, the network container's cleanup and establish handlers, the Steam side channel's full state before the first send and on a failed send, sends after a goodbye (session_probe.rs, coop.rs, steam.rs)")`;
  `LIVE_ON` gains one `true`; `LIVE_FILE_STAMP` -> `"[defaults 2026-12-07a]"`; `pub fn live_rejoin_watch()`.

### `scripts/port/check-source.cjs`

- The new `*_PROLOGUE` constants (cleanup, establish handler, session-established handler).

### `docs/PORT-2.7.2.0.md`

- Item 120: the research answers, the veto method's callers, the cleanup, the holder's life, the Steam info layout.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `rejoin_watch` | 145 | on | probe | none of these lines, and the three entry hooks are not installed (read at start); build 22's picture |

Stamp: `[defaults 2026-12-07a]`.

## Log lines

- `session-probe: veto call outside our join — caller rva {r:#x}, stack {r1:#x} {r2:#x} {r3:#x} {r4:#x}; container {c:#x} ([G+0x60] {g:#x}, same {yes|no}), +0x708 {h:#x}, +0x7c0 {f:#x}; {s:.1} s after the load; lobby {l}; first lever {done|not yet}; in our join {yes|no}`
- `session-probe: container cleanup (caller rva {r:#x}) on {c:#x}: +0x708 {before:#x} -> {after:#x}, holder refs {n}`
- `session-probe: establish handler {name} (caller {rva or "this mod"}) on {c:#x}: +0x708 {a:#x} -> {b:#x}, +0x7c0 {x:#x} -> {y:#x}`
- `session-probe: game-p2p ping to {peer} {s:.1} s after the side channel's link ended (last state {..})`
- `coop: before the first send to {peer}: {describe_full}; game p2p {state}`
- `coop: first failed send to {peer} (EResult {e}) {s:.3} s after the link start, {g} s after its last goodbye: {describe_full}`
- `coop: sends after the goodbye from {peer}: {n} over {s:.1} s; {describe_full}`
- `coop: {n} failed sends to {peer} this link (EResult {list}); {describe_full}` (at the link's end or give-up)
- Caps: each line kind at most 20 a session, the foreign-call line at most once a minute.

## Failure paths (what the player sees)

- Nothing new: this build changes no behaviour. The restart text and "couldn't reach" can still appear; the stopgap on
  the sheet avoids both.
- A probe hook whose prologue differs is not installed (one warn line); the other lines still run.
- A read through a bad pointer in the foreign-call line: every read is checked and budgeted; a fault is caught by the
  hook's firewall and the line is dropped.

## Tests

`session_probe::tests`
- `join_in_flight_is_cleared_on_every_return` (the guard struct, an early return and a normal one).
- `a_foreign_veto_call_is_named` (pure: `in_flight false` or `rcx != G60` -> foreign; both true -> ours).
- `the_foreign_line_is_capped` (once a minute, 20 a session).

`steam::tests`
- `conn_info_size_matches_the_sdk` (const assert), `end_debug_text_stops_at_nul_and_is_scrubbed`.

`coop::tests`
- `sends_after_a_goodbye_are_counted_until_the_link_ends`, `the_first_failed_send_is_logged_once_per_link`.

`logsend::tests`
- `the_summary_flags_come_from_the_staged_log` (each flag present and absent).

`solo_rules::live_default_tests`: `rejoin_watch` at index 145, on; stamp `[defaults 2026-12-07a]`.

## One-run proof

SEAMLESS-TEST-9, first part (before the stopgap is used):
1. The guest loads in and idles at home 3 minutes, then F9. Expected: the foreign-call line at about +119.5 s naming
   the caller (research 1 then names the routine), the cleanup line if the game ran it, and today's block. The owner
   is asked to quit and relaunch the guest once after this (known).
2. With both games fresh: the guest joins (F9 within 2 minutes), plays a minute, quits to the desktop and relaunches;
   the host stays in. Expected on the host: `sends after the goodbye`, state lines; on both: `before the first send`
   and, if it happens, `first failed send ... EResult 35` with Steam's end reason.
3. Same with the host quitting and relaunching.

Proven by: the foreign-call caller and whether `[G+0x60]` matched; the Steam end reason on the first failed send
(which decides close-before-accept vs AutoRestart as the main cure; the planned fix does both anyway).

## PORT item

- Item 120 (above).

## Planned fix (next plan; NOT built in this batch)

The judge's design, kept whole so the next plan only has to fill in the research answers.

A. Guest join: no per-process block (`session_probe.rs`)
1. `log_veto_field` lands the holder, sets bit 2 or latches only when `JOIN_IN_FLIGHT` is set and `rcx == [G+0x60]`;
   any other call only writes this spec's line and touches nothing.
2. `VETO_FIELD_READ` leaves `holder_gate`; `HOLDER_LANDED` plus `LANDED_CONTAINER` replace it. A null holder with no
   session (lobby 0, G+8 0, registry count 0) is `NotLanded` and the join goes ahead (the in-flight lever lands the
   holder inside the veto, before the game reads it, as G1 did). Null after our own landing on the same container
   (the game released it): stand the transport up again (a fresh wrapper, never the old `STANDUP_CONNECTION`, if
   research 3 says the release frees it), then `NotLanded`. If `+0x708` is still 0 after the lever: abort the attempt
   (JoinFailed, retry), never block.
3. `JOINS_BLOCKED` only for join-wrapper bytes that differ (`!JOIN_OK`). `Unexpected` and `lobby_stuck` try a
   recovery first, then JOIN_WAITS and a retry. CANNOT_JOIN is never said on request serial 1 and never for a state
   the mod can rebuild.
4. Tests: a foreign veto, then a join -> Attempt; null after our own landing -> re-standup, then Attempt; no
   CannotJoin on serial 1.

B. Host create driver: the `Stopped(STOP_*)` stops try a reset and rebuild in place before HOST_CANNOT_OPEN; that text
stays only for wrapper bytes that differ (shared with auto_session and rehost).

C. Steam side channel lifecycle (`coop.rs`, `steam.rs`)
1. A received goodbye ends the link at once on both sides and stops sending in the same pump; "link kept" stays only
   for a silent absence with no goodbye.
2. The game-link probe ping stops at link end; `CloseP2PSessionWithUser` for the legacy channel once the game session
   is over (lobby None; never before, or it cuts the game's own transport).
3. Bind `CloseSessionWithUser`; call it on every link end after the goodbye is flushed (goodbye, lost, handshake
   give-up, leave, F10, the shutdown hook) and once before `AcceptSessionWithUser` at every link start.
4. Send with `8 | 32` (Reliable | AutoRestartBrokenSession).
5. On a send result of 3 or 35: close, accept and retry every 2 s inside the 20 s window; log the end reason once.
6. Fake-transport tests: a goodbye stops the sends on the same pump; close-before-accept order; the send flags.

D. After "lost", both sides close their sessions and the guest's driver returns to Home with nothing latched, so F9
works in place. A new character needs nothing (no per-character join state).

E. Live sheet, no file edits, each with no restart and no "couldn't reach": the guest idles 3 min then F9; the guest
quits, relaunches and F9 within 30 s; the host quits and relaunches; the guest F10 then F9; both make new characters,
including a first join of a new guest character into the host's new prologue world; a 30 s cable pull.

## Not doing / still unknown

Not doing (this build)
- Any behaviour change in the join, the create driver or the side channel (the planned fix).
- Any change to the 05:52:25 link loss (spec 02).

Still unknown
- What calls the veto method about 119.5 s after a load (research 1 and the foreign-call line).
- Who nulled `+0x708` after the foreign landing: the game's cleanup, or the hook landed on another object (the cleanup
  line).
- Whether releasing the holder frees the mod's standup wrapper (research 3).
- Why a FRESH process got EResult 35 on its first send. Leading guess (not proven): the survivor's reopened session or
  its legacy P2P traffic reached the new process before the mod accepted, and left a failed record there. The planned
  fix's C3 (close before accept) and C4 (AutoRestart) cover both causes.
- How long Steam keeps an untouched failed session (gone after 102 s idle here; still there 37 s after the last
  retry).

## Implementation notes

Built 2026-12-07 (static, NOT run in game). Research answers and the full change list: PORT item 120.

Deviations from this spec
- Research 1: the spec's "vtable caller of the readiness method" does not hold. The test 8 foreign call wrote no
  create-gate4 line, so it did not go through the readiness `0x142401750`; the veto method is only reached through the
  `ManagerImplSteam` vtable (slot +0x8), and the factory `0x140CAD070` (three callers) makes more than one container.
  The caller is left to the foreign-call line's return addresses; the gate question (online availability / host
  validity) is not settled statically.
- The foreign-call line prints the caller as `caller rva 0x..`, or `caller: this mod (0x.., outside the game image)`
  for a return outside the game image, or `caller unknown`; the same words name the entry hooks' callers.
- The cleanup line also prints `+0x41` (whether that call releases anything at all).
- The handshake give-up line carries the failure count and codes (`coop: the handshake with {peer} never completed: {n}
  failed sends (EResult ..) ({since the last goodbye}); {describe_full}`) in place of a separate summary line there;
  the `{n} failed sends ... this link` line is written at the stale and left exits.
- `LinkStatus` is resolved before `AcceptSessionWithUser` (it was resolved after), so "before the first send" sees
  Steam's state before this link touches it. No behaviour change: the accept and the status reads are as before.
- `Networking::send_to` is replaced by `send_code`, which returns the EResult; the transport still counts a report only
  on OK.
- `JOIN_IN_FLIGHT` is set around the join wrapper call only (not the whole of `call_join`).
- The stack scan reads the hook's own stack without the readable check (as `caller_of` does); the container's fields
  go through the budgeted `door_watch::readable`, `G`'s (`+0x60`, `+0x0c`) through `readable_always` (review fix 3).
- The entry hooks' "after" values are read by `rejoin_tick` on a later frame (called from session_actions after
  `world_load::tick`), not inside the hooks.
- `scripts/port/check-source.cjs` is unchanged: it pairs every `X_PROLOGUE` with its `X_OFFSET` by name, and the three
  new guards read "matches" on the installed exe.
- `solo_rules::live_default_tests`: the new test is `rejoin_watch_sits_after_melina_share_guest_first`; the melina test
  keeps its index 144 and gave up its table-end and stamp pins.
- Research 3: releasing the holder's last reference destroys the holder and the socket-manager wrapper it wraps (the
  mod's `STANDUP_CONNECTION`), so planned fix A2 needs a fresh standup, as written.
- No new message kind: a build 22 peer and a build 23 peer behave as before.

Review fixes (2026-12-07, static; gates re-run on the final code)
1. Hooks "off at start" (three review findings, one defect): `install_create_gate_trace` tested `live_rejoin_watch()`,
   but `session_probe::install_hooks` runs before `solo_rules::install` and the first `live_poll`, so `LIVE_ON` still
   held the built-in default and a switch file saying `rejoin_watch = off` placed the hooks anyway. Fixed:
   `solo_rules::rejoin_watch_off_at_start()` reads the file at install, as `door_watch_off_at_start` does; off writes
   `session-probe: rejoin entry hooks not installed (live switch rejoin_watch is off at start)`. Test: the rejoin_watch
   switch test reads `rejoin_watch = off` from a current file (and None from an older one).
2. The host's own create read as foreign: confirmed in build 22's host run 1 (a veto-field line inside the drive-create
   call; the create wrapper reaches the veto method, which is also the create veto). Every host create would have
   written the foreign-call line and raised the launcher's `veto outside our join` flag. Fixed: `CREATE_IN_FLIGHT` (a
   `FlagGuard` around the create wrapper call in `call_create`); `foreign_veto(in_join, in_create, container, g60)`;
   the line ends `in our join {yes|no}; in our create {yes|no}` (the launcher's flag matches the line's start, so it is
   unchanged). Test: `a_foreign_veto_call_is_named` gains the host create.
3. The budgeted `[G+0x60]` read: it ran on every veto call, before the cap, and a refused OS ask gave 0, which turned
   this mod's own join into a foreign line and took the minute's slot. Fixed: `veto_verdict` reads `[G+0x60]` only with
   a join or create in flight (with neither the call is foreign without it), through `readable_always` (G lives for the
   process); for the line itself `[G+0x60]` and the lobby are read after the cap passed. An unreadable `[G+0x60]` still
   leaves the call foreign (the planned fix's gate must never take an unknown container for its own). Test:
   `the_veto_verdict_reads_g60_only_for_our_own_calls`.
4. The entry kinds' cap line: `note_entry` stopped at 20 notes, so `take_line`'s "line cap reached" was never written
   for those kinds. Fixed: `entry_open` (`door_watch::cap_open`, counter <= 20) lets the 21st note reach `take_line`;
   notes dropped because 8 were already waiting are counted and reported by `rejoin_tick` in one capped line. Test:
   `an_entry_kind_reaches_its_cap_line`.

Rejected: none. Left open (need a live run or the next plan): the caller of the foreign veto call and whether the gates
the mod holds open are why it runs (research 1, the foreign-call line in SEAMLESS-TEST-9); every new line and hook's
first live check (SEAMLESS-TEST-9, first part); the planned fix A-E (the next plan, after test 9's answers).

### Merge (2026-12-07, static, NOT run in game)

Merged with specs 02-04 in order (01, 02, 03, 04). Final switch index `rejoin_watch` 145, stamp letter `a`; the file
carries the batch's last stamp `[defaults 2026-12-07d]` (152 entries). `rejoin_watch_sits_after_melina_share_guest_first`
keeps its adjacency and index; it no longer pins the table's end or the stamp (spec 04's
`hook_timing_sits_after_death_move_follows` does). Combination fix: `logsend::tests` builds a `Staged` by hand; spec 04
added the field `names_known`, so the flags test sets it to 0. logsend's upload: both note lines kept (spec 04's names
note, then this spec's flags read). PORT item 120 has a "Merged" line. Gates on the merged tree: see item 123's.

### Cross review (2026-12-07, static, NOT run in game): planned fix A1 and C4 built now

The cross review of the merged batch found both faults of test 8 still in the build: the lines above only describe
them, and test 9 would end where test 8 did. Two steps of the planned fix need no research the next run must answer,
so they are built in this batch, each under its own switch (on; off = build 22's behaviour for that step). PORT item
120 ("Cross review") has the evidence.

- **A1, `veto_levers_own_calls` (index 152).** `log_veto_field` runs its levers and sets `VETO_FIELD_READ` only when the
  call is this mod's own: `JOIN_IN_FLIGHT` or `CREATE_IN_FLIGHT` set and the container equal to `OWN_CONTAINER`, the
  `[G+0x60]` that `call_join` / `call_create` read right before their wrapper call (`note_own_container`; an unread one
  is never ours; pure `levers_skip`). Any other call goes to the game untouched and latches nothing; while the latch is
  not set, one line says so (`session-probe: veto call outside our own join or create on {c} — left to the game (no
  lever, no latch; veto_levers_own_calls)`, 20 a session). Safe to leave the game's call alone (static, 2.7.2.0): the
  veto method tests `+0x7C0` bit 2 first and returns false when it is clear (test 8's foreign calls read 0), and it
  never reads `+0x708`. Our own calls still match (live): G1's veto came on the `[G+0x60]` its join had OR-ed bit 2
  into; the host's create wrote `[G+0x60]+0x720` and its leg B and veto calls came on `[G+0x60]+0x710` and `[G+0x60]`
  (host runs 1 and 2, three older host runs). Effect: the game's own call about 119.5 s after a load no longer takes the
  levers for the process; the next F9 lands the holder inside its own join (the G1 path), with no restart text.
- **C4, `send_auto_restart` (index 153).** `steam::send_flags`: every side-channel send carries
  `k_nSteamNetworkingSend_AutoRestartBrokenSession` (32) with reliable (8). The Steamworks headers: without it a send on
  a session that failed or was closed is refused until `CloseSessionWithUser`; with it the session is restarted. Test
  8's state-5 session to a player who had quit refused every send of the next link (EResult 35, "Couldn't reach your
  friend"); the next link's first send now restarts it. No wire change; a build 22 peer keeps its own behaviour.
- Still the next plan's: A2-A4 (a fresh standup when the game released the holder after our own landing; no permanent
  block), B, C1-C3 and C5 (a goodbye ends the link at once, the old ping stops, `CloseSessionWithUser` bound and
  called), D, E.
- Tests: `session_probe::tests::only_our_own_join_or_create_runs_the_levers`, `steam::tests::sends_restart_a_broken_session`,
  `solo_rules::live_default_tests::send_auto_restart_ends_the_table` (index 153, 154 entries, stamp
  `[defaults 2026-12-07e]`; the pins moved there from `hook_timing_sits_after_death_move_follows`).
- One-run proof (SEAMLESS-TEST-9, first part, replacing rows 1-3's expectations): the guest idles 3 minutes, then F9:
  the foreign-call line (`first lever not yet`), the "left to the game" line, and a working join with no restart text.
  A quit and relaunch on each side: the next link completes, no "Couldn't reach your friend" (a `first failed send`
  line at most once). Disproven by: the restart text after a foreign call, or EResult 35 for a whole handshake. The
  stopgap stays on the sheet only for the case that either still happens.
