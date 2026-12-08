# 02 - A guest always gets back in: the boss kill no longer closes the session to joiners, and the travel drop is named

Date: 2026-12-08 (plan). Game: ELDEN RING 2.7.2.0. Paths relative to the repo root. Nothing built or run. Evidence
labels as in 01. Logs and clock as in 01 (H, G1, G2).

Source: the travel_drop judge (report 5, medium confidence overall: high on the refused rejoin, low on what raised the
drop), sweep A (spec 01 notes).

Owner: "The guest dropped connection while travelling, i had to reopen the world for them to rejoin properly."

## Goal

- A guest that drops for any reason gets back into the host's kept session by itself, in about 20 s, with no world
  reopen and no restart.
- The host's game never refuses a returning guest because a boss was killed earlier in the session.
- The next travel drop names what raised it (a transport timeout, a close sent by the host's game, or a local close),
  so the next build can prevent it.

## What is true today

Two separate faults.

The drop (live, G2; static)
- G 08:21:09.52, during the guest's follow of the host's trip from the Roundtable Hold to Castleward Tunnel, the guest
  was past its load end (WaitReentryToMap / TexStabilizeWait). Its game asked the timeout leave 0x81040006 (caller rva
  0x23ff6f1). The host member's +0x68 was already 0, the last host packet was 21 ms old, Steam P2P was active.
- Static: only two code points write 0 to member +0x68: the hooked Reset `0x142404A30` and the member close state
  `0x1424053E0` (not hooked). No MEMBER-RESET came first, so the close state ran. It is reached from the
  transport-disconnected callback `0x142404C00` (+0x144 := 0, a lost timer armed) through the waiting state
  `0x142405230` and the lost state `0x142404EA0`; for the host's member the lost state goes straight to close. So the
  game's transport layer reported the host connection gone while Steam P2P was healthy. What raised it is unknown.
- Excluded: the empty-pool close (its hook was installed and logged nothing); the 0x5e message (the same 928 B arrived
  harmlessly at 08:20:00 and 08:26:26); the map-exit leave (suppressed on every trip).
- Both drops of this kind on record (12-08 02:02 G1 of build 23, and 08:21 here) were follows of a host trip OUT of the
  Roundtable Hold. Four other follows and the guest's own Roundtable round trip held.

The refused rejoin (live; static, high confidence)
- Every boss kill runs `BlockClear2` (`0x140598260`), which calls through the Lua thunk `0x140594130` -> `0x1405F2760` ->
  `0x140CB16C0`. That function sets CSSessionManager +0x18 = 1 ("closed to joiners") and kicks player entries flagged
  +0xEA. Vanilla then ends the session at kill + 15 s (`BlockClear2_3Leave`); `stay_connected` suppresses that, so
  session #2 lived on with +0x18 = 1 after the 08:09:57 kill. +0x18 is cleared only when the session is gone.
- At the rejoin: the roster add `0x140CB5FE0` has a branch "lobby state 3 and +0x18 != 0" -> KickMember `0x1423FA3D0` ->
  `0x1423FF2E0` queues the kick task -> the kick step `0x142403290` (mislabelled HOST-SEND-PHASE "init data" in our log)
  sends message kind 6; the guest's pump hands kind 6 to member vt+0x90 = `0x142406E70`, which asks the leave 0x81040007.
  Live: the kick 16 ms after the roster add (H 08:21:35.12-35.137, cid=-1 because the kick branch skips the slot set-up)
  and the guest's 0x81040007 0.16 s after "joined" (G 08:21:35.80).
- It matches all three cases on record: 12-08 02:10 (G3 of build 23, after Margit at 02:08:28), 08:21:35 (after the boss
  at 08:09:57), and the counter-example 12-07 00:24 (build 21: a kept-session rejoin with no boss clear held 11 min).
- F10/F9 ended session #2 and created #3 with +0x18 = 0; the guest's own retry series then joined at 08:22:06.

## Decisions

1. **A kept co-op session stays open to joiners after a boss kill** (owner decision 2, default yes). Only the "closed to
   joiners" flag of the vanilla boss clear is undone, only when our session is kept.
2. **The automatic world reopen (07c owner decision 12) ships, but only as the safety net** for a roster-add kick from
   another branch; it keeps the side-channel lobby and link (owner decision 3, default yes).
3. **A guest refused right after "joined" waits for the reopen**, not counted as a failed try.
4. **The drop itself: probes now, prevention next build.** Never refuse 0x81040006 after the member is closed and never
   write +0x68 back (that leaves a zombie session: players blinking out). Until prevention lands, decisions 1-3 turn
   any drop into an automatic rejoin ("Reconnecting to your partner's world...").

## Research before code (read-only, results go in PORT item 144)

- R-B1: what sets player-entry +0xEA, and whether it is set for our co-op guests.
  - If set: B1 skips the original `0x140CB16C0` instead of calling it and restoring +0x18. If not: call and restore
    (default).
- R-B2: no other path into `0x140CB16C0` / `0x1405F2760` (one jmp and one Lua thunk caller found), and other writes of 1
  to SM+0x18 / +0x250.
  - If any: B2's clear at the roster add becomes the main fix, and their callers are logged under `session_drop_watch`.
- R-B3: readers of SM+0x18 besides the roster-add branch, on a client and in sign or summon paths.
  - If a client reader acts on it (a leave): apply B1 on the guest's game too, and check it against the 07c G2/G4 rest
    drops (all after boss clears). If a sign or summon gate reads it: note it in specs 06 and 07.
- R-B4: the reopen (B3) can run `leave_session_now` and the create driver without leaving the side-channel Steam lobby.
  - If the create needs the lobby re-made: keep F10's path, and the guest's retry keys on `usc_game` (it already handles
    "host has no game session").
- R-A1: from the listener thunk that jumps to `0x142404C00` (near `0x1424049F9`), walk up to the transport event source;
  name what raises "disconnected" (a timeout constant, a remote close message type, a local close call).
- R-A2: decode vt+0x60 called in the waiting state `0x142405230` (a time limit?) and the deadline source of
  `0x142404570` (session +0x78).
- R-A3: diff the host's Roundtable-exit trip path (caller rva 0x596686 from block 0xb0a0000) against an ordinary grace
  trip for any transport or session call toward members (the game's CloseP2PSessionWithUser / CloseP2PChannelWithUser
  wrappers).
- Stop rule: R-A1..R-A3 decide only the next build's prevention design; nothing of decision 4 is built now beyond the
  probes. If B1's prologue check fails, B1 is not installed (logged) and B2-B4 still act.
- Prevention designs prepared for the next build, one per answer: a transport keepalive/ack timeout during the guest's
  load steps -> extend that deadline only during a follow load with Steam P2P active and a host packet under 1 s old; a
  close sent by the host's game on its Roundtable exit -> suppress that call site on the host while the peer is our
  linked partner; a local close in the guest's map change out of a no-multiplayer area -> suppress that call site while
  in our co-op session.

## Changes

### `crates/unseamless-coop/src/boss_clear.rs`

- B1: a byte-checked hook on `0x140CB16C0`. When this game is the host of our co-op session and `stay_connected` will
  keep it (armed, `host_keeps_session` and `boss_clear_stays` on: the same test that suppresses `BlockClear2_3Leave`),
  run the original, then restore SM+0x18 to its value before the call (read through the SDK's CSSessionManager, checked
  access). Single player, or a session we would not keep: untouched.
- The static notes gain BlockClear2's kick-all.

### `crates/unseamless-coop/src/session_probe.rs`

- B2: in the existing roster-add hook `0x140CB5FE0`, a pre-step on the host of our kept session: SM+0x18 != 0 -> log and
  clear before the original. Always log SM+0x0C / +0x18 / +0x250 and entry +0xE9 there.
- B3: a log hook on KickMember `0x1423FA3D0`; the return address names the branch (`0x140CB616A` owner map,
  `0x140CB62D0` +0x250, `0x140CB630C` +0x18, `0x140CB64A9` the `0x140C92450` branch, `0x140CB1739` the kick-all,
  otherwise a KickPlayer caller). If a roster-add kick still hits our linked partner: the reopen (alone, not loading, no
  cutscene, no warp, map exit 0): `session_actions::leave_session_now`, then the `host_repair` create driver, side lobby
  and link kept; publish the new `usc_game` and a `usc_reopen` counter; `coop_messages::show("Reopening your world so
  your partner can rejoin...")`. Never suppress the kick itself (its branch skips the slot set-up).
- The HOST-SEND-PHASE line renamed "kick step (sends kind 6, the member's leave)".
- The drop probes (below), under the existing `session_drop_watch` (158).

### `crates/unseamless-coop/src/features/auto_session.rs`

- B4: in `RetrySeries`, a 0x81040007 within 2 s of "joined" is "host session refused": not counted as a failed try;
  the next try waits up to 20 s for a changed `usc_reopen` / `usc_game`, then tries as today.
  `coop_messages::show("Reconnecting to your partner's world...")` as today.

### `crates/unseamless-core` (new `session_join.rs`, pure)

```rust
pub fn restore_joinable(host: bool, kept: bool, before: u8, after: u8) -> Option<u8>
pub enum KickBranch { OwnerMap, Flag250, Flag18, Other, KickAll, KickPlayer }
pub fn kick_branch(ret_rva: u32) -> KickBranch
pub fn reopen_due(kicked_partner: bool, alone: bool, loading: bool, cutscene: bool, warp: bool) -> bool
pub fn refused_after_join(code: u32, ms_after_joined: u64) -> bool
```

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `BossClearJoinable` (187) and `KickReopen` (188); `LIVE_ON` `true`; stamp `"[defaults 2026-12-08b]"`.

### `scripts/port/check-source.cjs`, `docs/PORT-2.7.2.0.md`

- The `0x140CB16C0` and `0x1423FA3D0` prologues, the six KickMember return sites, the member-state prologues of the
  probes. Item 144; item 69's +0x68 writers corrected (add the close state `0x1424053E0`); item 121 gains the kick-all.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `boss_clear_joinable` | 187 | on | behaviour | the boss kill closes the kept session to joiners (build 24); B2's log line still names +0x18 |
| `kick_reopen` | 188 | on | behaviour | a kicked rejoin needs the host's F10/F9 (build 24); the kick line still logs |

Stamp `[defaults 2026-12-08b]`. No new progress kind (the counter is lobby data).

## Log lines

All under `session_drop_watch`, both roles, about 40 a game; upload flag "member closed by transport".
- Member state machine: hooks on `0x142404C00` (disconnected), `0x142404B60` (connected), `0x142404570` (lost timer
  armed: its deadline and session +0x78), `0x1424056F0` (state 3), `0x142404EA0` (lost: next state), `0x1424053E0`
  (close). Each line: member, peer tag, host flag +0x150, +0x68, +0x141, +0x144, caller rva plus 8 stack code rvas,
  protocol, load step, block, ms since this game's load end, last game packet in and out ages, Steam P2P active/error,
  side link state, SM+0x18. At the close also the last 8 game messages in and out (a ring in the net hooks); in
  `0x142405230` vt+0x60's answer when it sends a member to lost.
- Host, at any guest MEMBER-LEFT: callers of the close wrappers in the previous 2 s and the host's trip origin block.
- `boss_clear: the kill closed this session to joiners (+0x18 {a} -> {b}); opened again for the kept session ({n}
  entries kicked by the game)`.
- `session_probe: roster add - SM +0x0C {a} +0x18 {b} +0x250 {c}, entry +0xE9 {d}{; +0x18 cleared}`.
- `session_probe: kick of {peer} by {branch} (session {id})` and `... reopening the world for {peer} (usc_reopen {n})`.
- Guest: `auto_session: refused by the host session (0x81040007 {ms} ms after joined) - waiting for a reopen (usc_reopen
  {a} -> {b})`, and the relink time split (Steam relay connect vs our handshake).

## Failure paths (what the player sees)

- B1 not installed: B2 still clears the flag at the roster add.
- A kick from another branch: "Reopening your world..." on the host, "Reconnecting..." on the guest; back in about 20 s.
- The travel drop itself still happens until the next build: the guest is told and rejoins by itself.
- Mixed builds: a fixed host with a build 24 guest is fixed (no kick is issued); a fixed guest with a build 24 host
  behaves as today plus at most 20 s of waiting.

## Tests

`unseamless_core::session_join::tests`: `the_flag_is_restored_only_for_a_kept_host_session`,
`kick_branch_by_return_site`, `reopen_only_when_quiet`, `a_refusal_within_2_s_of_joined_is_not_a_failed_try`.
`solo_rules::live_default_tests`: 187-188 on, stamp `[defaults 2026-12-08b]`, end pinned at 188.

## Proof from normal play (no test sheet)

- Every boss kill in a session: the "closed ... opened again" line on the host.
- Any later rejoin: the roster add line with +0x18 0 and no kick; the guest in the world.
- The next drop: the member state lines name the source (R-A answers), the guest's rejoin with no reopen.

## Still unknown

- What raised the guest's transport "disconnected" at 08:21:09.5 (probes answer it).
- Whether the same close path explains the 0x81040006 drops after rests (07c G2/G4): a lead only.
- What +0xEA marks (R-B1), other readers of +0x18 (R-B3), the writer of +0x250, why the relink took 12 s.

## Implementation notes


Build 25 copy `travel_drop` (2026-12-08, built, NOT run in game; research answers in PORT item 144):

- **Step 0 wrappers.** The base has no `patch::OURS` / `hook::place_retn` helpers: the hooks are written in build 24's
  style (`boss_clear::hook` for the `Retn` hook, `session_probe::place_jmp_back_hook` through `prologue_ok` for the
  rest; one hook per entry, so an entry another install already hooked keeps that hook).
- **B1 is a hybrid.** R-B1 found +0xEA marks a player still arriving, so the kill's call is skipped whole on a kept
  host session while another player's entry has +0xEA set (it would kick that player); otherwise it runs and +0x18 gets
  its value from before the call (`restore_joinable`). Extra pure function `session_join::skip_close`.
- **B2's line** lists every entry's +0xE9/+0xEA (own mark / arriving) instead of the new entry's +0xE9 only (the new
  entry does not exist yet at the add's entry); the line is written on a change of (lobby, +0x18, +0x250, entry count)
  or when it clears +0x18, at most 40.
- **B3.** The reopen runs from the frame tick (`join_guard_tick`, called first in `rejoin_tick`), not from the kick's
  hook: the kick only records the pending reopen (60 s), and the reopen waits for the host to be alone with no load,
  cutscene or map exit (the map exit stands for "warp"). Reopens are at least 30 s apart. The partner check is the
  side-channel partner (linked, or its link ended within 60 s). The kick line adds the caller rva.
- **B4.** The 20 s wait also ends on a new `usc_game` (not 0). The refusal must come within 5 s of the join end
  `SessionEndedByGame` it explains; the refused try is taken off the series' count. The relink split is logged at the
  wait's end and at the next join.
- **Member-state probes.** "vt+0x60's answer" is not called from the hook: the waiting state's line gives the time
  limit (+0x48) it compares, on a change of its fields per member. The "last 8 in" are the newest 8 message kinds read
  from the peer (net_trace's read notes), the "last 8 out" this game's newest 8 packets out. "Trip origin block" is this
  game's block at the MEMBER-LEFT line. "ms since load end" comes from the frame tick's load edge. The Steam exports are
  looked up once (`net_watch::link_brief`), not per line.
- **Switch numbers.** In this copy `boss_clear_joinable` = 185 and `kick_reopen` = 186 (the plan's 187-188 come from the
  merge order), stamp `[defaults 2026-12-08a]`; the table's end and stamp pins moved from
  `crit_every_enemy_sits_after_parry_claim_watch` to `boss_clear_joinable_and_kick_reopen_sit_after_death_restart_driver`.
- **Stop rule (R-A).** The travel drop's prevention is not built: the probes ship to name the closer first.

Review of the build (2026-12-08; built and gated, NOT run in game; PORT item 144 "Review fixes"):

- **Fixed: the roster-add line no longer needs `boss_clear_joinable`.** Only the +0x18 clear is gated on it (and on a
  kept host session); with the switch off the line still names +0x18, as the switch table says.
- **Fixed: every later rejoin gets its roster-add line.** The line is written on new values, a clear, or the same
  values again 5 s after the last line (`roster_line_due`); the cap stays 40.
- **Fixed: a pending kick no longer reopens a session the partner rejoined.** Once the host was seen alone after the
  kick, another player in the session lets the kick go (`session_join::partner_back`, logged "a player is back in the
  session; no reopen").
- **Fixed: the refused guest waits for the new session, not the count.** The wait ends on a non-zero `usc_game` that
  differs from the one seen at the refusal (`session_join::reopen_seen`), or after 20 s; a bumped `usc_reopen` beside
  the old session's id no longer starts a try into the session being torn down.
- **Fixed: routine member states no longer spend the drop's cap.** Disconnected, lost timer, state 3, lost and close
  share a cap of 150 lines; connected and the waiting state have their own 30.
- **Fixed: the lost line names its next state** as the probes saw it: the next event of the same member in the frame
  tick's batch (the close, for the host's member), or "no other state of this member by the frame tick". The member's
  +0x68 is not read again after the hook (the member may be freed by then).
- **Fixed: the MEMBER-LEFT part** names the trip origin (this game's block at its last map-exit edge, and how long ago)
  beside the block now; the accept/set-up caller is written "accept/set-up ran (it may close nothing)" (its hook sees
  only the entry), the flush "deferred-close flush (list not empty)".
- **Fixed: the relink split** is now the spec's: "{a} ms to the host's first game packet (Steam relay connect), {b} ms
  from it to joined (handshake)", the first game packet from the side-channel partner read after the wait's end; with
  none seen before joined the line says so.
- **Fixed: the upload flag "member closed by transport"** (launcher `logsend`): a member-close line after a
  member-disconnected line; last in the flag order.
- **Still open (live run):** whether the trip-origin block and the close callers name the closer of the next travel
  drop; whether the guest's first game packet after a reopen is the relay connect (a stray packet of the old session
  after the wait would shorten the first part).

## Build 25 merge

- Build 25 merge (2026-12-08): final switches 187 `boss_clear_joinable` and 188 `kick_reopen`, stamp
  `[defaults 2026-12-08b]`, PORT item 144. `boss_clear.rs` holds both this spec's close-to-joiners hook and spec 01's
  P2/P5 probes. No combination failure.

## Cross review of build 25 (2026-12-08; unit tests only)

- The upload flag "member closed by transport" fired on any disconnected line followed by any close line. It now pairs
  the two by the member's peer tag and leaves out a close after a goodbye since that member's last close (the partner's
  `session_flow: goodbye from`, or this game's `coop: said goodbye`): a normal leave, not a drop. New rows in
  `logsend::tests::member_closed_by_transport_flag`. Whether a goodbye-less normal quit also raises the transport
  "disconnected" callback is only known from live logs.
- PORT item 144.
