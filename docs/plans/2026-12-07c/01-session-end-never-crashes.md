# 01 - A session end never crashes the game: the standup manager gets a real session-request callback

Date: 2026-12-07 (plan; the session ran 2026-12-08 01:40-02:26 UTC). Game: ELDEN RING 2.7.2.0. All paths are relative
to the repo root. Nothing in this spec was built or run. Evidence is labelled **live** (the logs), **static** (our code,
or the 2.7.2.0 exe read-only with `scripts/port/peek.cjs` or the PC's disassembler; listings only in the session
scratchpad) or **inferred**.

Logs: host `run/unseamless-coop/logs/unseamless_coop-1796694012-3364.log` (H); the guest's four uploads
`dist/session-logs/2026-12-08-02-02-32_Partner_<id>/` (G1), `...-02-09-05_Partner_<id>/` (G2),
`...-02-10-14_Partner_<id>/` (G3), `...-02-25-46_Partner_<id>/` (G4). The guest's clock reads about 1.1-1.3 s ahead
of the host's (shared clock lines +1112..+1195 ms in the host's lines, -1167..-1296 ms in the guest's, all night); times
are each PC's own.

Source: the melina_crash judge (high confidence; it re-read the four crash blocks, the host log around each, our code,
`git log -S` and the exe), sweep A findings F1-F4 and F8, sweep B finding B1.

Owner: "The guest experienced a game crash after sitting a grace when Melina appeared on their screen. Attempting to
rejoin caused further crashes until the host Closed and Reopened the world."

## Goal

- No game crashes when a session ends, on the guest or the host, whatever ended it (a game leave, F10, a quit, a lost
  link). After this spec a session end is a session end: the guest is told, the rejoin retry runs, nothing closes.
- Every future crash names itself in the log (registers, the caller, our last call into the game) without a dump.
- What drops a session after a guest rest, and why a rejoin into a kept host session fails, is answered by log lines
  written in normal play.
- Two small session-end defects of build 23 are fixed: the "partner has the fix" verdict stays known for a link's life,
  and the upload summary's "retried by itself" flag means a retry really ran.

## What is true today

The crash (live, all four guest runs; static)
- Every guest run ended in the same crash: `ACCESS_VIOLATION`, an attempt to execute address `0x1` (DEP), the same
  16-frame game backtrace: bt[0] `eldenring.exe+0x264493e`, bt[1] `+0x1ed97a0`, bt[4] `+0x2648271`, bt[7] `+0xe8df65`
  (the return from `SteamAPI_RunCallbacks`), bt[15] `+0x24ff83b`. Only stack addresses differ. No crash with this
  stack appears in any log of builds 18-22 (14 session-log folders: 0 "closed channel" lines, 0 crash blocks).
- Static: our `TransportStandupDriver` step 5 (`session_probe.rs` about line 7956) calls the game's connection creator
  `0x142644510` with `params[0] = 1`, commented "nonzero guard". The creator copies the params into manager
  `+0x40..+0x70`; `+0x40` is the manager's member-resolve callback. The creator also registers the manager in the
  game's 4-slot P2P callback dispatcher (`0x142647F90` fills the first free slot with (fn, fn, ctx)).
- When Steam raises a P2P session request (callback 1202), the dispatcher walk `0x142648220` calls every slot with no
  early exit. Our slot reaches the request handler `0x142644860`, which calls `[mgr+0x40]` at `0x14264493B`: a call to
  address 1. The return address `0x14264493E` is bt[0] of every crash. The game's own managers hold a real function
  there (the guest's admit trace shows one at rva `0x263d7c0`).
- Both readers of `+0x40` (the request handler at `0x142644940` and the admit path at `0x142644E7F`) refuse on a nonzero
  return before they touch the out buffer. In the manager code range `0x142643000-0x142648400` the only calls through a
  manager field are these two `+0x40` calls; every other indirect call there is a vtable call on another object.
- Why build 23 and not before: every link starts with our `AcceptP2PSessionWithUser` and pings on both sides, so no
  1202 is raised while a link lives. Build 23's `link_lifecycle` (spec 2026-12-07b/06) closes legacy channel 0 when the
  link ends or the target changes; that was the guest's last channel, so the whole legacy Steam session ended. The host
  sees the link end 2-3 s later and sends one more probe ping in between; that ping raises 1202 on the guest.

| guest run | channel 0 closed (G clock) | next host ping (H clock) | crash (G clock) |
| --- | --- | --- | --- |
| G1 | 02:02:21.90 ("no longer the target") | #550 at 02:02:22.47 | 02:02:23.95 |
| G2 | 02:09:03.95 ("link ended 0.0 s ago") | #720 at 02:09:03.47 | 02:09:04.91 |
| G3 | 02:10:13.63 ("link ended 0.0 s ago") | #725 at 02:10:13.13 | 02:10:14.57 |
| G4 | 02:25:36.67 ("no longer the target") | #1146 at 02:25:37.23 | 02:25:38.72 |

  The crash follows the ping by 0.28-0.33 s on the shared clock in every run. In G4, ping #1145 arrived before the close
  and did nothing. (live)
- The host builds the same manager with the same `+0x40 = 1`; it would crash the same way if a guest pinged it after
  the host closed (static; run 3's link start was a 30 ms race, H 02:10:06.168 accept vs the guest's first ping).

What ended each session (live)
- G1: the game's own joiner leave (code `0x81040006`, caller rva `0x23ff6f1`) during the guest's follow load after the
  host's trip from the Roundtable Hold.
- G2 (report 6): Margit killed (H 02:08:28), the boss-clear leave suppressed (H 02:08:43), the guest rested (the host's
  "world reset - a guest rested" at H 02:09:01.896), Melina's talk command 128 on the guest at G 02:09:02.725, the game's
  LEAVE-REQUEST `0x81040006` at G 02:09:03.342, TEARDOWN 03.92, our close 03.952, host ping #720, crash G 02:09:04.914.
- G3: the rejoin into host session #2, kept by stay_connected after suppressed leaves (H 02:09:02.37, 02:09:12.36). In
  that join only, the host ran its type-6 step `0x142403290` (HOST-SEND-PHASE #0, the only one in the whole host
  process) and the guest's per-member pump (caller `0x2404926`) asked to leave with `0x81040007`, 0.17 s after
  "request #1 ended: joined".
- G4: the same rest-after-boss drop after Godrick (`0x81040006`, 1.64 s after rest #7).
- PORT item 69 names `0x81040006` the game's timeout leave, asked when the host member's `+0x68` state reads 0. The same
  code appeared on 12-04, 12-06 and 12-07. It is older than build 23; only the crash after it is new.
- F10/F9 did not fix the crash; it fixed the joins: both good joins (G2, G4) came right after a host F10/F9 (create #2
  H 02:02:42, create #3 H 02:10:19).

Build 23's smaller session-end defects (live, sweep A)
- F4: the host logged "Steam session left open: partner build without the fix" 4 times, each for a build-23 partner.
  `coop.rs` recomputes the verdict when the partner's build changes, and it becomes Unknown when the partner leaves the
  lobby; the next links started at state 5 / 5003 "Timed out attempting to connect" and close_before_accept repaired
  them.
- F8: the retry series armed in every guest run, but the crash came before try 1 at 3 s; logsend's "retried by itself"
  flag keys on the "armed" line, so the upload summary claims a retry that never ran.
- crashdump.rs logs only rip/rsp/rbp and exe-only stack values: no registers, no thread, no other module.

## Decisions

From the judge, kept
1. The root fix (F1) ships with no switch, on both roles: a valid callback that refuses is never worse than address 1.
2. The creator stays once per process (the dispatcher has 4 slots and the game's managers need them); a hard once-flag
   asserts it. The manager is never unsubscribed (`0x142648060` is not needed once its callback is valid).
3. Build 23's channel-0 close stays: with F1 a ping into a closed session only gives a refused request on our slot.
4. The session drops themselves (0x81040006 after a rest, 0x81040007 on the kept session) are probed, not fixed here.

Added by this plan
1. Sweep A's F4 and F8 are folded in: they are session-end defects, and `coop.rs` and `logsend.rs` are edited by no
   other spec of this batch.
2. The upload summary gets a new flag, `session request refused` (F1 acted); the existing crash flag stays, and a crash
   block now carries the breadcrumb.
3. (Plan check concern 7, resolved.) The probe-ping lines this spec's evidence rests on are kept around every link end,
   channel close, refusal and leave by an in-memory ring owned here (`PING_RING`); spec 11 removes only the steady
   per-ping lines.

## Research before code (read-only, results go in PORT item 126)

1. Re-read the creator's copy and guards: only `[params] != 0` and `count != 0` are checked. Confirm a function pointer
   at +0 and 0 at +8 pass, and that no copied field `+0x48..+0x6F` is called through or dereferenced by the manager code
   range (the judge's grep found only the two `[reg+0x40]` calls).
2. Confirm both callers jump out on a nonzero eax before reading the out buffer (`0x142644940`, `0x142644E7F`).
3. Grep `session_probe.rs` for `CONN_PARAMS` and the manager address: nothing of ours reads `mgr+0x40` or relies on 1.
4. `STANDUP_STEPS` and the `join_rebuild` path (spec 07b/05): step 5 runs once per process; `rebuild` returns after
   step 5. Every log has exactly one "connection-creator ... = true" line.
5. The dispatcher global `0x144863950`'s slot layout from `0x142647F90` and `0x142648220` (slot base +0x30, stride
   0x18, 4 slots) for the read-only dump.
6. The member `+0x68` state and the host member pointer reads already used by MEMBER-RESET / LEAVE-REQUEST (for the drop
   probe; no new address).
A research answer that breaks the design stops this spec and is reported.

## Changes

### `crates/unseamless-coop/src/session_probe.rs`

- New `extern "win64" fn standup_refuse_session(remote: u64, _out: *mut u8, _ctx: usize) -> u32`: body
  `STANDUP_REFUSED.fetch_add(1, Relaxed); STANDUP_REFUSED_LAST.store(remote, Relaxed); 1`. Nothing else: no panic path,
  no allocation, no lock, no logging (it runs on the main thread inside `SteamAPI_RunCallbacks` with the dispatcher's
  lock held).
- `TransportStandupDriver` step 5: `[u32; 12]` becomes `#[repr(C)] struct ConnParams { resolve: usize /* +0 -> mgr+0x40 */,
  ctx: usize /* +8 -> +0x48 = 0 */, _10: u64, count: u32 /* +0x18 = 1 */, ring: u32 /* +0x1C = 0 -> 0x4B0 */,
  _20: [u64; 2] }` with `const _: () = assert!(size_of::<ConnParams>() == 0x30)`; `resolve = standup_refuse_session`.
  The "nonzero guard" comment is replaced by what `+0x40` is and how it was found (the two call sites above).
- After the creator returns: read `mgr+0x40` back. Ours -> one line. Anything else -> write ours, one error line, go
  on. A rewrite that does not read back -> `STANDUP_FAILED_AT = "the session-request callback"`, step 2 (the socket
  layer is not published; the join says so as any standup failure does).
- A static once-flag on the creator call (a second call is refused with an error line, never made).
- `on_frame` (the probe tick): when `STANDUP_REFUSED` changed, one line (at most 1 a second, 20 a session) with the
  link state, the channel-0 close age, the game session state and the last ping ages.
- The dispatcher dump (read only): after the standup and at each "closed channel" line (about 20 a session), the 4
  slots (fn1, fn2, ctx) and `ctx+0x40`, each named as an exe rva, `ours` or `FOREIGN` (outside exe `.text` and not ours).
- Ping context (no switch; plan check concern 7): the probe pings stay the evidence of this spec's crash timing
  (pings #550, #720, #725, #1146), but spec 11 removes the steady per-ping lines. So this spec keeps the ping lines
  that matter: `PING_RING`, an in-memory ring of the last 5 s of probe pings and SYN-suppressed sends (number, time,
  peer tag, result; nothing logged as they happen), written out as one block when a link ends, the target changes,
  legacy channel 0 is closed, a session request is refused (above) or a LEAVE-REQUEST / TEARDOWN is seen; every ping
  for the 5 s after such an event is logged too (at most 40 ping lines per event, 400 a session). Both roles. Spec 11
  (built later) only deletes the steady "SendP2PPacket #N" / "SYN SUPPRESSED" lines and never touches `PING_RING`.
- Drop probes (switch `session_drop_watch`):
  - the HOST-SEND-PHASE hook line gains: session state, member pointer and id, whether that pointer was reset earlier
    this session and how long ago, the age of the last stay_connected suppressed leave and its site, the caller rva;
  - each roster add: member pointer, state, identity, authed, and whether an older member for the same peer exists;
  - host, at "world reset - a guest rested" and at each own load end: every guest member's `+0x68` state and the age
    of its last packet; guest, at LEAVE-REQUEST `0x81040006`/`0x81040007`: the host member's last-receive age and
    `+0x68`, and every change of the host member's `+0x68` while in a session (capped 60 a session).

### `crates/unseamless-coop/src/crashdump.rs`

- Log all 16 general registers from the ContextRecord, each as `module+offset`, as a known object of ours, or raw.
  Known objects come from a small static table filled at standup: the manager, connection, socket manager, wrapper,
  holder and the ISteamNetworking interface.
- On an execute fault, log `[rsp]` as "called from".
- Scan the stack across eldenring.exe, our DLL, steam_api64 and steamclient64, each value labelled.
- Log the thread id and whether it is the game's main thread (recorded at install).
- A breadcrumb: a static `AtomicU32` id of our last call into the game plus its frame number, set around
  session_probe's game calls; the handler prints it.

### `crates/unseamless-coop/src/coop.rs` (sweep A F4)

- The partner-fix verdict that decides "Steam session left open / closed" is taken at the link's start and kept for
  that link's life; a lobby leave no longer turns it Unknown. The next link takes a fresh one.

### `crates/launcher/src/logsend.rs` (sweep A F8)

- `log_flags`: "retried by itself" keys on the retry series' try line (`auto-session: retry {n} (...)`), not on
  "retry series armed". New flag `session request refused` from the refusal line.

### `scripts/port/check-source.cjs`

- Prologue checks for the creator `0x142644510`, the request handler `0x142644860` (and the `+0x40` call at
  `0x14264493B`), the admit path `0x142644DE0`, `0x142647F90`, `0x142648220` and the dispatcher global's reference.

### `docs/PORT-2.7.2.0.md`

- Item 126: the callback's meaning, the crash mechanism, the research answers, the dispatcher layout.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `session_drop_watch` | 158 | on | probe | no drop probe lines (HOST-SEND-PHASE context, roster adds, member states); the F1 callback, the refusal line, the dispatcher dump and the crash block are written anyway |

Stamp: `[defaults 2026-12-07h]`. F1 (the callback), F4 and F8 have no switch (each only removes a defect), nor do the
crash block and the dispatcher dump (lines around an event that is already rare), nor the ping context (it only keeps
lines that spec 11 would otherwise remove). Sweep A's F2 and F3 (the drops and G3's refused rejoin) are probed under
`session_drop_watch`, not fixed (decision 4).

## Log lines

- `session-probe: standup manager session-request callback = ours (refuses)` (once) / `log::error!`: `... was {v:#x}
  after the creator - set to ours` / `... could not be set - the socket layer is not published`
- `session-probe: standup manager refused P2P session request #{n} from {peer tag} | link {live|ended {s} s ago|none},
  channel 0 closed {s} s ago, game session {state}, last host ping {s} s ago, our ping {s} s ago`
- `session-probe: p2p dispatcher slots - [{i}] {fn1} / {fn2} / ctx {c} (+0x40 = {rva|ours|FOREIGN})`
- `session-probe: pings around {link end|target change|channel 0 closed|refused request|leave request|teardown}: #{n}
  {-s} s {peer tag} {sent|syn suppressed} = {result}; ...` (the ring's 5 s before) and `session-probe: ping #{n} {+s} s
  after {event} = {result}` (5 s after)
- `session-probe: HOST-SEND-PHASE ... | session {s}, member {p:#x} id {id}, reset {before {s} s ago|never}, last suppressed
  leave {s} s ago at site {A|B}, caller rva {r:#x}`
- `session-probe: roster add member {p:#x} state {s} identity {i} authed {a}; older member for this peer {p2:#x|none}`
- `session-probe: members at {guest rest|load end}: {peer tag} +0x68 {s}, last packet {ms} ms ago; ...`
- `session-probe: host member +0x68 {a} -> {b} (last receive {ms} ms ago)` (guest, in a session)
- crash block: `crashdump: registers rax {v} ... r15 {v}`, `crashdump: called from {module+off}`, `crashdump: thread
  {id} ({main|other})`, `crashdump: our last game call {name} at frame {n} ({k} frames ago)`, the stack scan lines.

## Failure paths (what the player sees)

- The read-back finds a foreign value and the rewrite fails: the standup reports failure; the join says the socket
  layer is missing (build 23's text for a failed standup). No crash.
- A session still ends (a game leave after a rest): the guest sees build 23's lost-partner path and the retry series
  runs; it no longer crashes 1-2 s later. If the host's kept session refuses the rejoin (G3's case), the retries fail
  until the host presses F10/F9 or the series ends (owner decision 12 in the README).
- A peer still on build 23 stays exposed (its own manager has 1). The existing build-mismatch message tells both
  players; both must update.

## Tests

`session_probe::tests`
- `conn_params_layout` (size 0x30; `resolve` at 0, `ctx` at 8, `count` at 0x18, `ring` at 0x1C).
- `standup_refuse_session_refuses_and_counts` (returns nonzero; the counter and last peer move).
- `the_creator_runs_once` (the once-flag refuses a second call).
- `ping_close_unchanged` (build 23's table still holds).
- `dispatcher_slot_naming` (exe rva / ours / FOREIGN from three fake values).
- `ping_ring_flushes_around_a_link_end` (pings older than 5 s dropped; an event writes the ring once and the next 5 s
  of pings; the per-event and session caps hold).

`crashdump::tests`: `register_labels` (module, known object, raw), `breadcrumb_age`.

`coop::tests`: `the_fix_verdict_survives_a_lobby_leave` (verdict taken at link start, a later Unknown does not replace
it; the next link starts fresh).

`logsend::tests`: `retried_needs_a_try_line` (armed only -> no flag; armed + `retry 1` -> flag), `refused_flag`.

`solo_rules::live_default_tests`: 158 on, stamp `[defaults 2026-12-07h]`, the table's end pinned at 158 (moved on by
later specs).

## Proof from normal play (no test sheet)

Any session that ends while the other game stays up (an F10, a quit, a lost link, a game leave after a rest) proves it:
- the guest's log shows `refused P2P session request #1` within about 0.2-2 s of `closed channel 0`, and no crash block
  follows; the upload summary carries `session request refused` and no `crash`;
- the host's `pings around link end` block names the ping that raised the request (the ping-to-refusal time replaces
  tonight's ping-to-crash time);
- the host's log shows the same if the guest's ping lands after the host's close;
- the dispatcher line shows four slots with no `FOREIGN`;
- a drop after a guest rest names the host member's `+0x68` going to 0 and its last-receive age (the trigger of
  0x81040006); a refused rejoin names the reused member and the suppressed leave (G3's cause).
Disproven by: any crash block with bt[0] `eldenring+0x264493e`, or a refusal line followed by a crash.

## Still unknown

- No registers were logged tonight, so it is not directly proven that the crashing call's object was our manager. The
  `+0x40 = 1` match, bt[0] and the 0.3 s ping-to-crash timing make it near certain; the refusal line settles it live.
- Which host packet raised the 1202 (our channel-0 ping by timing, or the host game's own channel-30 traffic). The fix
  does not depend on it.
- Why the guest's game declares the host member dead 0.3-1.5 s after a guest rest that follows a boss clear (G2, G4) or
  during a follow load (G1), when 13 other rests did not drop. The drop probe answers it; the fix belongs to the next
  plan (with the boss-clear and world-reset work of specs 05 and 06).
- Why the G3 rejoin got the type-6 leave step (the kept session after suppressed leaves, or a reused member). The
  HOST-SEND-PHASE and roster-add probes answer it; owner decision 12 decides the automatic reopen.

## Implementation notes

Built 2026-12-07 (NOT run in game). Research answers 1-6 are in PORT item 126; none breaks the design (no stop rule
applied). Where the code differed from the plan, the code's facts were followed:

- Research 6 confirmed the HOST-SEND-PHASE member key: the step reads the id at `step_holder(session) + 0x38` and the
  lookup `0x1423FFD30` walks `[session+0x4F0..+0x4F8)` comparing member ids; the line names the member whose `+0x80`
  equals that id, or `member none (key ...)`. The hook's existing 8-line cap is unchanged.
- Roster adds are not a new hook: the frame tick diffs the session's member vector (`session_by_handle`, then
  `read_members`: at most 16, aligned, readable, vtable in the image) and logs each new pointer (cap 40).
- The host's "guest rest" moment is the guests' summed rest count growing (`steam::GUEST_RESTS_FROM_GUESTS`, the
  counter behind "world reset - a guest rested"); a load end is `world_load::seq()` changing.
- TEARDOWN for the ping ring is the roster count (`snapshot().players`) dropping, the observer's TEARDOWN condition. A
  LEAVE-REQUEST sets a pending bit in its hook; the next frame tick writes the block. A link end / target change is a
  change of `coop::linked_peer()` seen by the frame tick (so it works with `link_lifecycle` off); the channel-0 close
  raises its own event, which only extends a window already open.
- The guest's LEAVE-REQUEST probe (0x81040006 / 0x81040007) runs in the hook itself (the session thread, checked reads),
  since the member may be gone by the next frame; it shares the 60-line cap of the host member's `+0x68` lines.
- Landmarks: `ADMIT_RESOLVE_CALL_PROLOGUE` is 3 bytes (the gate-c hook at `0x142644E7D` owns the bytes after it). All
  eight are checked in `boot_check` (the admit entry before host-admit hooks it) and only logged (the callback line
  says whether they read as charted); check-source.cjs got a session-request section (each guard present, and the
  getter's rel32 = `P2P_DISPATCHER_GLOBAL_OFFSET`).
- The dispatcher dump prints a slot's context raw (or `ours (standup manager)`) and reads `+0x40` only for slots whose
  first function is the manager shim `0x142643CB0` (others: `not a manager`), so a context that is no manager is never
  named as one. `FOREIGN` = outside the image's executable sections and outside this DLL. It is written after the
  standup and at each channel-0 close (24 a process).
- The refusal line says `last partner ping` (the last probe ping this game read on channel 0) where the plan said
  `last host ping`: the line is written on both roles. It reads `never` while `suppress_drain` keeps our drain off.
- The ping ring also keeps real SYN sends, not only suppressed ones (both are sends of the probe tick). Its caps count
  ping lines (block entries and follow lines); a block with no ping ("none in the last 5 s") counts once.
- "A session" in every cap means the process (`door_watch::take_line` counters, the ring's counter), as the other
  session_probe caps.
- crashdump.rs: the object and call ids live in `obj` / `call` submodules; the main thread is recorded at the frame
  task's first tick (`note_frame`), not at install (the filter is installed from the loader's thread).
- Breadcrumbs wrap the standup's game calls (ContextInit, the service, heap and manager constructors, the manager's
  allocation, the creator, the socket manager and wrapper), `build_socket_layer`'s two, the Steam calls of `drive_p2p`
  and both `GetP2PSessionState` queries, the channel close and the add-peer drive.
- F4: at a link's start the partner's build is usually not read yet, so the kept answer is the link's first known
  reading (a token, an older partner or a verdict); a later known reading replaces it, an Unknown one keeps it
  (`coop::kept_fix`); the next link starts with none (build 23's answer until a reading arrives).
- Extra tests beyond the plan: `the_callback_read_back_decides`, `the_refusal_line_is_due_once_a_second`,
  `the_drop_probes_decide`. docs/FFI-UNWIND-AUDIT.md lists the new foreign-called function (no firewall needed).

Cross review (2026-12-07, built, NOT run in game):
- Fixed: the drop probes' member read used the budgeted `door_watch::readable`, whose over-budget "no" read as "no
  members", so a flap made false roster adds and false `+0x68 none -> N` lines that spent the caps before a real drop,
  and the read took the shared OS-ask budget every second. `read_members_with` now answers None when any memory answer
  was not known (or the vector reads torn), and `drop_probes` then keeps everything as it was for that frame (members
  seen, the host member's state, the rest and load counts); its answers come from `MemberReads` (one ask per address
  per load through `readable_now`, an over-budget None not kept), so steady frames ask the OS nothing. Tests
  `a_missed_member_read_is_not_no_members`, `the_member_reads_are_kept_per_load`.
- Fixed: the one-shot reads use `readable_always` (door_watch's rule for reads a refusal would lose): the HOST-SEND-PHASE
  context, the guest's LEAVE-REQUEST probe and the dispatcher dump. The LEAVE-REQUEST probe has its own cap (20, checked
  before it reads) instead of sharing the host member's 60 state lines.
- Fixed: the refusal line's `last partner ping` reads `not read (our drain is off)` when `suppress_drain` keeps our
  drain off (`instrument_host_accept`, on in the shipped config: no probe ping is ever read then), and the line adds
  `their last game packet {ms} ms ago` (`net_watch::last_in_age` of the requester), the ping-to-refusal age the plan
  asked for. Test `the_refusal_line_says_when_our_drain_is_off`.
- Fixed: the plan's `game session {state}` is printed as `lobby {l} protocol {p} state {s}`: the manager's lobby and
  protocol from the session snapshot, plus the session's own state `+0x3CC` (as the HOST-SEND-PHASE line's `session
  {s}`; `?` when it cannot be read).
- Left open (needs a live run): every line above still has to be seen in normal play; the drops themselves stay probed,
  not fixed (decision 4); a build 23 peer stays exposed until it updates.

**Merged into build 24 (2026-12-07):** `session_drop_watch` is 158 with stamp `[defaults 2026-12-07h]` (as built); its
test pins adjacency to `rejoin_retry` and 158. The table's end (184 entries) and the final stamp `[defaults
2026-12-07u]` are pinned by the combat batch's `parry_claim_watch_sits_after_smooth_enemy`; gates run on the merged tree
(PORT item 126).
