# 06 - Leaving and rejoining in place, the link: every side-channel link ends cleanly, and a lost join retries by itself

Key: `rejoin_link`. Date: 2026-12-07. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live** (a log of test 8), **static** (read-only reading
of the installed `steam_api64.dll`, the Steamworks headers already on this PC (the steamworks-sys 0.13.0 crate in the
cargo registry), the 2.7.2.0 executable or our code) or **inferred**. Built after spec 05 (it reads 05's
`session_probe::last_join_end`).

Source: spec 01's "Planned fix" C1-C3, C5 and the link part of D (C4, the send flag 8|32, is built:
`send_auto_restart`); owner decisions 3 (a received goodbye ends the host's link at once) and 4 (retry by itself while
the partner's lobby is visible, instead of asking for F9 again); two independent static reports, and the checks made
for this spec where they disagreed.

Owner: "Is there a reason we are forced to restart to leave and rejoin or is there a way to fix this as well."

## Goal

- No side-channel link ever leaves Steam holding a broken session to a partner: a goodbye ends the link on both sides
  in the same pump, every link end closes what it opened (once the partner can take it), every link start closes a
  broken leftover, and a refused send repairs itself inside the handshake window.
- After a lost link, both sides end it, nothing is latched, and the guest joins again in place.
- A guest whose join failed for a reason that can pass (no answer, a lost link, a failed game join) tries again by
  itself while its partner's world is listed, and says "Couldn't reach" only when the series really ends.
- A build 22 partner still links, and nothing this spec does can leave it refused.

## What is true today (build 23 as built)

- **Bindings (static, both reports agree):** the installed DLL hands out `SteamNetworkingMessages002`
  (`SteamAPI_SteamNetworkingMessages_SteamAPI_v002`, which `resolve_net_accessor` finds) and `SteamNetworking006`.
  Every flat method export is a two-instruction stub that jumps through one vtable slot of its first argument.
  Messages002 slots: Send +0x00, Receive +0x08, AcceptSessionWithUser +0x10, **CloseSessionWithUser +0x18**,
  CloseChannelWithUser +0x20, GetSessionConnectionInfo +0x28. Networking006: SendP2PPacket +0x00, IsP2PPacketAvailable
  +0x08, ReadP2PPacket +0x10, AcceptP2PSessionWithUser +0x18, CloseP2PSessionWithUser +0x20,
  **CloseP2PChannelWithUser +0x28**, GetP2PSessionState +0x30 (the order of the headers and of session_probe's
  `ISTEAM_*` constants). The linker folded identical stubs: one address serves a Messages method and a legacy (or
  ISteamUser) method of the same slot, so the interface pointer alone decides which runs. `CloseSessionWithUser` is
  `fn(iface, const SteamNetworkingIdentity*) -> bool`; it is not bound (`Networking::resolve`'s comment says so on
  purpose).
- **The game never uses ISteamNetworkingMessages** (static: the exe holds only the "SteamNetworking006" interface
  string): closing a Messages session touches only the mod's channel 0x5543. Of the game functions that reach its
  legacy interface holder `0x143C67320`, none calls CloseP2PSessionWithUser; two (`0x142643F90`, `0x142645100`) call
  CloseP2PChannelWithUser on the socket manager's own channel (`[socketmgr+0x50]`, 30 on the rig) for a deferred list
  of peers.
- **`GetSessionConnectionInfo` and `ConnInfo` are right** (static: 696 bytes, 8-byte packing on Windows, state @176,
  end reason @180, end text @184; `RealTimeStatus` 120 bytes with `pending_reliable` @40 and `sent_unacked_reliable`
  @44). Both reliable counts at 0 = everything sent was acknowledged.
- **A goodbye does not end the host's link (code + live):** the goodbye only records `BYE_SEEN`; the host ends a link
  only on `Absence::Left` (three 1 s checks without the partner in the lobby, players < 2, 3 s of silence). The goodbye
  frame itself reset `heard_at`, so the first full check read "its link still answers; link kept" (H 05:56:46.31) and
  Left came one check later. Meanwhile `Session::maintain` sent a ping, the hello and the config each second and the
  game thread's legacy ping went on (PHASE still Linked; its 14-byte payload is the "queued 14 B" of the reopened
  legacy session at 05:56:46.10).
- **What refused the next link (live):** the partner's quit left the survivor at state 0, not a refusing state; the
  survivor's OWN sends after the goodbye opened a new connection to a gone player (state 1, 578/588 B pending), which
  timed out into state 5 and refused the next link's sends (EResult 35) for the whole 20 s. C4's AutoRestart is the
  header's cure for that; the rest of this spec removes the cause and repairs what is left.
- **Where links start and end (code):** start: `run_session`'s `net.accept_session(peer_id)` (after
  `LinkStatus::resolve` and the "before the first send" line), then `session.connect()`. Ends: the stale branch at the
  top of the loop (F10, the item, the menu Leave, `leave_quiet` from the join driver, a newer Open/Join, and the
  `SteamAPI_Shutdown` hook's `shutdown_and_wait`, which sets `BYE_QUIT` and waits up to 3 s); `Absence::Left`; the
  handshake give-up (`HANDSHAKE_TIMEOUT` 20 s, `fail_session("Couldn't reach your friend, no response. Try again.")`);
  the early returns before any send. A received goodbye and "Lost" (30 silent maintain ticks) are not ends.
- **The legacy ping** (`TransportStandupDriver::drive_p2p`): accepts once per peer (`accepted_for`), sends
  `USC-GAMEP2P#n` reliably on channel 0 every 120 frames while `target_peer()` is Some, which with the release settings
  (`p2p_test_peer` 0, `instrument_host_accept` and `suppress_syn` on) is `coop::linked_peer()`: Linked only.
- **The host re-resolves anyone in its lobby at once:** after `PeerLeft`, `poll_host_members` resolves any non-self
  member; the departing guest leaves the lobby only after its goodbye (its `Drop`), so a host that ended at the goodbye
  would resolve the leaving guest again (inferred from the code; the reason for the skip rule below).
- **The guest's only retry is F9:** with the flow on and a connect key, auto_session starts a join only on the key;
  every failure says its text once.

### Where the reports disagreed, and which is right

1. **Where a received goodbye mutes the link.** Report 1: after the pump. Report 2: in the transport's poll, before
   the `Peer` handles the batch. **Report 2:** a hello earlier in the same batch makes `Peer::handle` answer with its
   auth in the same pump; that send would reopen a session to a player who is leaving.
2. **CloseP2PSessionWithUser.** Report 1: never. Report 2: optional, behind a gate (lobby None, driver idle). **Report
   1:** every refusal of test 8 was on the Messages session; the game itself never calls it; it would close the game's
   channel 30 with its queued leave packets. Closing our own channel 0 is enough: Steam ends a legacy session only when
   none of its channels is open.
3. **Which states a send-failure repair may close.** Report 2: on any 3/35. Report 1: only states 0, 4 and 5.
   **Report 1:** a state 1-3 connect through Steam's relay takes seconds (test 8: state 1 for up to 30 s before 5);
   closing it every 2 s would abort a valid connect.
4. **Where the automatic retry lives.** Report 1: inside `run_discovery`, same generation. Report 2: in auto_session,
   a normal `coop::join` per try. **Report 2:** each try is exactly F9's path with every join gate, a fresh generation
   and a fresh join request; a same-generation loop would have to keep the join driver's request alive past
   `JOIN_LINKED_MAX`.
5. **A host whose partner went silent.** Report 1: back to waiting after 60 s Lost. Report 2: keep the link while the
   lobby lists the partner (a returning guest relinks by its new nonce). **Report 2:** `Absence::Left` already ends it
   once the partner is gone from the lobby, and a crash or a pulled cable that comes back within Steam's membership
   time relinks on the same link with no wait.

## Decisions

Owner decisions 3 and 4, applied as below. Added by this spec
1. **Close only what is broken or finished:** at a link start only states 4 (ClosedByPeer) and 5
   (ProblemDetectedLocally); a repair only in states 0, 4, 5; at an own end (our goodbye, leave, quit) only when the
   partner runs this fix (`Verdict::Same`, or its token's release is 23 or later) or the state is 4/5; at a received
   goodbye, a give-up, `Absence::Left` and a lost end always.
2. **Our own goodbye is flushed before the close:** the close waits until both reliable counts read 0, at most 1 s
   (inside the shutdown hook's 3 s).
3. **The legacy channel:** CloseP2PChannelWithUser on our channel 0 only, never CloseP2PSessionWithUser.
4. **The retry is the guest's, never after a goodbye, an own leave, a build that differs or a world that is not
   listed;** at most 5 minutes; the host never retries a partner (it waits in its kept lobby).
5. **No wire change:** the goodbye is still Progress kind `KIND_SESSION` with codes 1-3.

## Research before code (read-only, results go in PORT item 125)

1. Re-read the Messages002 and Networking006 stubs' slots in the installed DLL (both reports: as above) and record
   the DLL's SHA-256 next to them.
2. The header text of `CloseSessionWithUser`, `AcceptSessionWithUser` and the send flags (what a close does to unsent
   reliable data; that Accept returns false with no pending request), from the headers already on this PC.
- Output only in the session scratchpad. A research answer that breaks this design stops the spec and is reported.

## Changes

### `crates/unseamless-coop/src/steam.rs`

This spec owns everything it changes in steam.rs except `logged_on` (spec 05's).
- `type CloseSessionFn = unsafe extern "C" fn(*mut c_void, *const SteamNetworkingIdentity) -> bool`;
  `Networking.close: Option<CloseSessionFn>` bound by name (`SteamAPI_ISteamNetworkingMessages_CloseSessionWithUser`)
  next to send/receive/accept; missing -> one line, `None` (the 8|32 flag still covers). The comment that says it is
  deliberately unbound is rewritten. `pub fn close_session(&self, peer) -> bool` (false when unbound). Only ever
  called with the Messages pointer (folded stubs).
- `LinkStatus::queue(peer) -> (i32 state, i32 pending_reliable, i32 sent_unacked_reliable)` and
  `LinkStatus::end_of(peer) -> (i32 state, i32 end_reason, String end_text)` (the same query as `describe_full`).
- `LobbyDiscovery`: `skip: Option<Skip { peer, since, seen_absent }>` and `skip_peer(peer)`; `poll_host_members`
  passes over the skipped peer until it has been seen absent from the member list once (polled every 250 ms) or 30 s
  have passed (pure `host_skip`); `listed_once: bool` (a list returned this password's lobby at least once: a search
  that ends without entering it is "refused", not "not found"); `owner_is_self(lobby) -> Option<bool>`
  (`GetLobbyOwner`; `None` when unreadable).
- `host_exists_verdict`: with `rejoin_retry` on and this process's own lobby lost within 60 s
  (`coop::lobby_lost_within`), a listed lobby waits up to 30 s (not 8 s) before "already open" (it is most likely the
  old lobby, briefly owned by the guest).

### `crates/unseamless-coop/src/coop.rs`

This spec owns `run_session`, `run_discovery_inner`, `fail_session`, `SteamP2PTransport`, `SessionEnd` and the new
items below.
- `enum LinkEnd { ByeReceived(u32), OwnBye, Leave, Quit, GaveUp, AbsenceLeft, LostEnd, LobbyLost, NotFound, Refused,
  Differ, SetupFailed }`; `static LAST_END: Mutex<Option<(u64 generation, LinkEnd, Instant)>>`;
  `pub(crate) fn last_link_end()`; `pub(crate) fn lobby_lost_within(d)`.
- Pure: `close_at_end(end, state, partner_has_fix) -> bool` (Decision 1), `close_before_accept(state) -> bool` (4, 5),
  `repair_due(result, state, since_last) -> bool` (result 3 or 35, state 0/4/5, at least 2 s since the last),
  `partner_has_fix(verdict, partner) -> bool` (`Verdict::Same`, or `Partner::Token` whose release field parses to 23 or
  more).
- `SteamP2PTransport` gains `closing: Rc<Cell<bool>>`, `linked: Rc<Cell<bool>>` (set by the loop) and
  `broken: Rc<Cell<Option<i32>>>`. `send` does nothing while `closing`; a result of 3 or 35 sets `broken`. `poll`
  decodes each kept frame with the decoder `Peer` uses (read only); a `Progress` of kind `KIND_SESSION` from `peer_id`
  while `linked` sets `closing` before the batch reaches the `Peer` (C1).
- `fn end_link(why: LinkEnd)` (one helper for every end): mute; if this side said goodbye, poll `LinkStatus::queue`
  every 10 ms until both reliable counts read 0 or the state is not 3, at most 1 s; if `close_at_end(...)`: read
  `end_of` (one line), `close_session`; record `LAST_END`; set `LINK_ENDED` (spec 01's) so drive_p2p closes its
  channel.
- `run_session`, with `link_lifecycle` on:
  1. **Start (C3):** before `accept_session`, read the state; `close_before_accept` -> one line with `end_of`, then
     `close_session`. Then accept as today.
  2. **Goodbye received (C1):** after `pump` and `take_progress`, a `KIND_SESSION` event from `peer_id` (honoured only
     while linked) is delivered first (session_flow keeps its sentence), then `end_link(ByeReceived(code))`. Host under
     `session_repeat`: `discovery.skip_peer(peer_id)` and return `PeerLeft` (decision 3). Guest: return
     `SessionEnd::PartnerLeft`, and the caller ends the published session for this generation only:
     `end_generation(g)` = compare-and-swap of `SESSION_GEN` from g to g+1, then the Off stores of `leave()` without
     its toast (never `leave()`, whose unconditional bump could end a session a new F9 just started). The join driver
     then sees a newer generation (no `LeaveQuiet`).
  3. **Own end (the stale branch):** the goodbye as today, then `end_link(OwnBye | Leave | Quit)` (Quit when the code
     is `BYE_QUIT`).
  4. **`Absence::Left`:** `end_link(AbsenceLeft)`, then `PeerLeft` as today. "Link kept" stays only for an absence
     with no goodbye.
  5. **Repair (C5):** each pass, when `broken` is set and `repair_due`: one line per link with `end_of` (read before
     the close, which erases it), `close_session`, `accept_session`, `session.connect()` (the hello again), clear
     `broken`. Inside the 20 s window up to ten tries; once linked the same, while liveness still decides the end.
  6. **Give-up:** `end_link(GaveUp)`. Guest: `fail_session` as today (the sentence is held for the retry, below).
     Host under `session_repeat`: no `fail_session`; `skip_peer` and return `PeerLeft` (back to waiting in the kept
     lobby, nothing said; today it left the lobby and auto_session reopened it 15 s later).
  7. **Lost (D):** on the Lost edge, one repair check (states 4/5 only). A guest Lost for a further 30 s
     (`LOST_END_AFTER`) whose join driver is Idle or Wanted (not Joining or InSession: the join driver ends those when
     the game's session ends) returns `SessionEnd::LostEnd` -> `end_link(LostEnd)`, `end_generation`. The host keeps
     the link while its lobby lists the partner; `Absence::Left` ends it.
  8. **Lobby ownership (D):** once a second, host: `owner_is_self` false three readings in a row (its Steam dropped
     out of its own lobby) -> `end_link(LobbyLost)`, `SessionEnd::Ended` with no failure sentence; auto_session's host
     intent opens a new lobby. Guest: owner == self three times (the host's lobby passed to it) -> `LostEnd`.
- `run_discovery_inner`: `PartnerLeft` / `LostEnd` end the driver (the lobby is left by `Drop`); a search that ends
  without entering a listed lobby records `Refused`, one that never saw it `NotFound`; `Verdict::Differ` records
  `Differ`.
- `fail_session(generation, why)` gains the end's kind and passes it to `session_flow::driver_failed(why, retryable)`.

### `crates/unseamless-coop/src/session_probe.rs`

This spec owns only `TransportStandupDriver::drive_p2p` and a new field `last_target: u64` on
`TransportStandupDriver` (initialised in `new`), plus the constant `ISTEAM_CLOSE_CHANNEL_SLOT = 0x28`. It is needed
here because the legacy ping, its once-per-peer accept (`accepted_for`) and the game's legacy interface pointer all
live in that driver on the game thread. Spec 05 never touches these; this spec touches nothing else in the file.
- `drive_p2p` (C2), with `link_lifecycle` on: when `target_peer()` changes from `Some(p)` to `None` or another peer,
  or `coop::link_ended_ago(p)` is newer than the last check: `CloseP2PChannelWithUser(p, P2P_PROBE_CHANNEL)` once
  through slot +0x28 of `self.iface` (the game's Networking006, as the other slots), `accepted_for = 0`, one line.
  Never CloseP2PSessionWithUser.

### `crates/unseamless-coop/src/features/auto_session.rs` (owner decision 4)

- `RetrySeries { armed_at, tries, next_at, said }` on `AutoSessionFeature`.
- Pure `retry_kind(link: Option<LinkEnd>, join: Option<JoinEnd>, own_leave_recent, verdict_differs) -> Retry`:
  `Stop(why)` for a goodbye, an own leave (`session_flow::own_leave_within(10 s)`), `Quit`, `Differ`, `NotFound`
  (the partner's world is not listed), `JoinEnd::Unsupported` / `NoSocketLayer` / `OwnLeave` / `Cancelled`;
  `Again` for `GaveUp`, `LostEnd`, `LobbyLost`, `Refused` (a full or refused lobby: a ghost member of the guest's old
  process), `JoinEnd::{SessionEndedByGame (with no goodbye), TwoAttemptsFailed, NotJoinedAfterLink, RecoveryTimedOut,
  LobbyStuck}`; `Nothing` otherwise.
- Each frame, intent Join, the flow active, `rejoin_retry` on: after an end, `Again` arms (or continues) the series;
  a try (`crate::coop::join(&cfg)`, F9's own call) runs only with the guest view Home, the join driver Idle and no
  side-channel session, after 3, 5, 10, 20 s, then every 30 s (pure `retry_gap(tries)`). The series ends on a join
  (InSession), on `Stop`, on F10 or the item, or 5 minutes after it armed. A press of F9 starts a new series.
- Sentences (through `session_flow::say`, so `coop_messages::show`): on arming, once per series, "Reconnecting to
  your partner's world..."; at the end, once: "Couldn't reach your partner's world. Press F9 to try again." (the time
  cap), or "No open world found. Ask your partner to open their world, then try again." (not listed).
- The host intent is unchanged (it reopens its lobby after an `Ended`, as today).

### `crates/unseamless-coop/src/session_flow.rs`

This spec owns `join_failed`, `driver_failed` and the new `held_failures()`. (Spec 05 owns the version sentences and
`key_connect`.)
- `driver_failed(why, retryable)` and `join_failed()`: with `rejoin_retry` on, role Guest and the flow active, a
  retryable failure's sentence is held (logged `session_flow: held for the retry: {text}`), not said;
  `held_failures()` hands them to auto_session, which drops them when it arms or continues a series and says them when
  it does not. Non-retryable failures are said as today.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `LinkLifecycle` (156) and `RejoinRetry` (157) to `enum Live`; `LIVE_NAMES`:
  `("link_lifecycle", "the side channel's link ends cleanly: a received goodbye ends it at once with no further send, every end closes the Steam session once the partner can take it, a link start closes a broken leftover, a refused send repairs itself, a lost link ends, the old game-link ping closes its channel (coop.rs, steam.rs, session_probe.rs drive_p2p)")`,
  `("rejoin_retry", "a guest whose join failed for a reason that can pass tries again by itself while its partner's world is listed (3 to 30 s apart, at most 5 minutes) and says it could not reach the partner only at the end; a host whose own lobby was lost waits longer for the old one to go (auto_session.rs, session_flow.rs, steam.rs)")`;
  `LIVE_ON` gains two `true`; `LIVE_FILE_STAMP` -> `"[defaults 2026-12-07g]"`; `live_link_lifecycle()`,
  `live_rejoin_retry()`.

### `crates/launcher/src/logsend.rs`

- Two summary flags: `link repaired` (the repair line) and `retried by itself` (the series line). Words only.

### `docs/PORT-2.7.2.0.md`

- Item 125: the bindings and slots, the DLL's hash, the folded stubs, the game's own legacy closes, the header texts.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `link_lifecycle` | 156 | on | behaviour | build 23's link: a goodbye only recorded, "link kept", no close, no repair, the ping's channel left open, a host give-up leaves its lobby |
| `rejoin_retry` | 157 | on | behaviour | build 23's guest: every failure says its text, F9 is the only retry; the 8 s "already open" wait |

Stamp: `[defaults 2026-12-07g]` (the batch's last). Both read each frame.

## Log lines

- `coop: goodbye from {peer} ends the link (code {c}); no further send; {closed|left open: partner build {b}}`
- `coop: link to {peer} ended ({why}); acknowledged in {ms} ms; Steam session {closed|left open} — state {s} end reason {r} "{text}"`
- `coop: a broken session to {peer} before the link (state {s}, end reason {r} "{text}"); closed`
- `coop: repairing the side channel to {peer}: send EResult {e}, state {s}, end reason {r} "{text}"; closed, accepted, hello again` (once per link; later repairs counted in the link's end line)
- `coop: {peer} lost for {s} s and not joining; link ended`
- `coop: our lobby is no longer ours (owner {self|other|unreadable} x3); link ended` / `coop: the host's lobby passed to us; leaving it`
- `coop: skipping {peer} in our lobby until it is seen gone (or 30 s)` / `... seen gone after {ms} ms` / `... 30 s passed`
- `coop: the handshake with {peer} gave up; back to waiting in our lobby` (host)
- `session-probe: game-p2p — closed channel 0 to {peer} (link ended {s:.1} s ago); accept again next link`
- `auto-session: retry series armed ({why}); try {n} in {s} s` / `auto-session: retry {n} ({why})` /
  `auto-session: retry series ended: {joined|stopped: why|5 minutes}`
- `session_flow: held for the retry: {text}`
- Caps: 20 a session per kind.

## Failure paths (what the player sees)

- A goodbye: as today ("{name} left your world. Your world stays open." / "{name} closed their world."), now with no
  stray traffic after it.
- Guest, a give-up, a lost link or a failed game join with the world still listed: "Reconnecting to your partner's
  world..." once, then the join ("You joined {name}'s world."). The series' end: "Couldn't reach your partner's world.
  Press F9 to try again." or "No open world found. Ask your partner to open their world, then try again."
- Host, a give-up: nothing new; the world stays Open.
- Host, its own lobby lost: "Your world's session ended. Opening it again..." (the host view goes Opening), then Open.
- `CloseSessionWithUser` missing from the DLL: one line; links run as with the switch off but with the send flag.
- A build 22 partner: it is never closed while it may still send (Decision 1), so it links as before; it keeps its
  own build 22 behaviour on its side.

## Tests

`coop::tests`
- `a_received_goodbye_means_no_send_after_the_pump_that_read_it` (fake transport: a batch of hello + goodbye; zero
  sends after the poll)
- `a_goodbye_before_the_link_is_ignored`
- `the_start_closes_only_a_broken_session` (`close_before_accept`: 4, 5 yes; 0-3 no), and the order read -> close ->
  accept
- `close_at_end_table` (each `LinkEnd` x state x partner fix; never an own-end close toward a build 22 partner in
  states 1-3)
- `partner_has_fix_reads_same_or_release_23` (same, 23, 24, 22, dev, older, unknown)
- `a_repair_never_closes_a_connecting_session` and `repairs_are_two_seconds_apart`
- `our_goodbye_is_acknowledged_before_the_close` (the queue reads: wait, ack, 1 s cap)
- `end_generation_ends_only_its_own_generation`
- `a_lost_guest_ends_only_when_not_joining`, `three_foreign_owner_readings_lose_the_lobby`
- `the_switch_off_keeps_build_23s_link`

`steam::tests`: `the_skipped_peer_waits_until_seen_gone_or_30_s`, `a_listed_lobby_waits_30_s_after_our_lobby_was_lost`,
`close_is_optional_when_unbound`.

`session_probe::tests`: `the_ping_channel_closes_when_the_target_goes` (pure step on old/new target).

`auto_session::tests`: `retry_kind_table` (every `LinkEnd` and `JoinEnd`), `retry_gaps_3_5_10_20_then_30`,
`the_series_ends_at_5_minutes_on_a_join_or_on_stop`, `a_try_waits_for_home_and_an_idle_driver`,
`an_own_leave_never_retries`.

`session_flow::tests`: `a_retryable_failure_is_held_and_a_final_one_said`.

`solo_rules::live_default_tests`: `link_lifecycle_sits_after_host_repair` (156, on); `rejoin_retry_ends_the_table`
(157, on, 158 entries, stamp `[defaults 2026-12-07g]`; the table-end and stamp pins move here).

`logsend::tests`: the two flags present and absent.

## Test sheet rows (no file edits, no toggles; no restart; no "couldn't reach")

| row | what the testers do | what this spec must show |
| --- | --- | --- |
| 1 | the guest loads in, idles 3 min at home, then F9 | `before the first send` with no broken session (or one closed); the link; the join (spec 05) |
| 2 | the guest quits to the desktop, relaunches, F9 within 30 s | host: `goodbye ... ends the link`, no sends after it, `skipping ... until it is seen gone`, `seen gone`; the relaunched guest links at once (no `first failed send`, or one followed by a repair) |
| 3 | the host quits to the desktop, relaunches, opens its world; the guest F9s once the world is open | guest: `goodbye ... ends the link`, Steam session closed; the next link with the new host process completes; no retry series (a goodbye) |
| 4 | the guest presses F10, then F9 | guest: own goodbye acknowledged, closed (same build); host: link ended at the goodbye, back to waiting; the next link in place |
| 5 | both make new characters (title, new character, load); the host opens its prologue world; the new guest character joins it | each side's link ends with a reason and the next one completes; nothing carried from the old character |
| 6 | one side pulls its network cable for 30 s (once each side), then plugs it back | guest side pulled: its link Lost, then ended (`lost ... not joining`) once its game session ended; `Reconnecting to your partner's world...`; a retry joins. Host side pulled: the guest's series retries until the host's world is listed again; the host's link ends by absence or `lobby is no longer ours`, then its world opens again |

## One-run proof

SEAMLESS-TEST-9 rows 1-6. Proven by: no EResult 35 for a whole handshake anywhere; every link end line carries its
reason and its close; on row 2 zero host sends after the goodbye line; on row 6 the series line and a join with no F9.
Disproven by: "Couldn't reach" on any row, `link kept` after a goodbye, a send to a peer after its goodbye, or a build
22 partner refused after a link with this build.

## PORT item

- Item 125 (above).

## Still unknown (only a live run shows it; each case is handled)

- Why a fresh process got EResult 35 on its very first send in test 8: the start's broken-session line and the first
  repair line give Steam's state and end reason; both causes (a leftover record, a refused first connect) are closed
  and repaired the same way.
- Whether `CloseSessionWithUser` drops unacknowledged reliable data: the close waits for the acknowledgement anyway.
- What Steam does to the lobby of a host whose network is gone 30 s (kept, passed to the guest, or removed): the
  ownership readings and the 30 s "already open" wait handle each.
- How long Steam keeps a quit or crashed guest listed in the host's lobby: the skip rule (seen gone, or 30 s) and the
  retry of a refused lobby handle it.

## Implementation notes

Built 2026-12-07 directly in the repo; static and unit tests only, NOT run in game (PORT item 125). Where the code
and this spec disagreed, the code's facts won:

- **One wire for the link (coop.rs).** The transport and the loop share a `Wire` trait (`SteamWire` = Steam's
  Messages calls and `LinkStatus`; a fake in the tests) behind one `Rc`. The spec's three `Rc<Cell<..>>` are one
  `LinkFlags { closing, linked, broken, bye }`; `bye` carries the code the transport read, because the `Peer` queues
  `Progress` only from a peer whose proof it verified: a goodbye the `Peer` did not queue is pushed as a synthetic
  `ProgressEvent` (empty name) before `progress::deliver`, so session_flow still picks its sentence.
- **Who honours a goodbye.** `linked` is set only when linked and on a guest or a host under `session_repeat`; a host
  without `session_repeat` keeps today's goodbye handling (recorded only; its link ends as in build 23).
- **The host's lost lobby ends its generation.** `SessionEnd::Ended` with no `fail_session` would leave the published
  state "hosting" (auto_session would never open a new lobby), so the host's `LobbyLost` calls `end_generation(g)`
  (the Off stores with no toast) before returning. The owner count also counts unreadable readings (`None`), as the
  log line's `unreadable` says.
- **Differ** is recorded at the handshake give-up inside `run_session` (the build verdict the loop already holds),
  not in `run_discovery_inner`. A new `BUILDS_DIFFER` (set on every verdict change to Same or Differ) lets
  auto_session stop on builds that differ.
- **The not-listed end.** The series' "No open world found..." is the existing not-found failure text (`NotFound` is
  final, so `driver_failed` says it at once); auto_session adds only "Reconnecting..." and the time-up sentence
  (`Press {key}` from `gameplay.connect_key`; with no key, "Couldn't reach your partner's world.").
- **Held sentences.** auto_session keeps a held sentence 1 s (`HELD_GRACE`) before saying it, so a failure held a frame
  before its end is visible is not said and then retried; a link end and a join end within 30 s of each other are
  judged together (a goodbye before the game session's end stops the series). A try whose end never comes lets the
  next try go after 60 s. `RetrySeries` also keeps `tried_at` and `why`. The no-key self-join (every 15 s) is skipped
  while a series runs, and the "Press F9 to join" prompt is not said in a stay at home where a series ran.
- **drive_p2p.** Besides the close, the accept and the ping are skipped while `link_ended_ago(target)` is Some (the
  record is cleared by the next link's start), so the ping cannot reopen a session to a gone player before the next
  link. The close line also gives the call's result (`= true|false`) and says `no longer the target` when the target
  changed with no link end. Lines capped at 20 (door_watch::take_line).
- **Repairs.** At most 10 a phase (`repairs_phase`, reset at the link edge); the first repair of a link logs the line
  (a lost-edge repair logs `lost` in place of the send EResult); the total is in the link's end line.
- **EResult names.** 3 = `k_EResultNoConnection`, 35 = `k_EResultConnectFailed` (steamclientpublic.h); the spec's
  "3 or 35" is unchanged.

### Review fixes (2026-12-07, static and unit tests, NOT run in game)

Seven findings of the cross review; each checked against the code, all real, all fixed:

1. **The 5 minutes held only once (auto_session).** A try still running at the cap (a 20 s search plus a 20 s
   handshake) ended after it, its end (Again) armed a new series and said "Reconnecting..." right after "Press F9 to
   try again"; it could repeat every 5 minutes. Now a series that ran out latches (`Retrier.timed_out`, pure `arms`
   and `timed_out_step`): no new series arms until the connect key is pressed or a join; that try's own failure
   sentence is dropped (the time-up sentence said it).
2. **`BUILDS_DIFFER` was sticky for the whole process.** One Differ (an earlier partner, or the same partner before it
   updated) stopped every later retry until some link read Same. It is now cleared when a search starts
   (`run_discovery_inner`) and when a link starts (`run_session`): `forget_build_verdict`.
3. **NotFound vs row 6 (a conflict inside this spec).** Decision 4 stopped the series on a world not listed; row 6
   (host side) wants retries until the host's world is listed again. Settled: a not-found inside a running series goes
   on with it (pure `in_series`; the 5 minutes still bound it); a not-found with no series running stops, and its
   sentence is said. `NotFound` is now `retryable` (its sentence is held like the others: dropped inside a series,
   said by auto_session after `HELD_GRACE` when none runs), and a series whose last try found nothing listed ends with
   "No open world found..." (`session_flow::RETRY_NOT_LISTED`) instead of the time-up sentence.
4. and 7. **The lobby owner ended links that still answered.** A host whose Steam dropped out of its own lobby for a
   few seconds (the relay link and the guest in its world going on) closed a healthy link and ended its generation; the
   guest, now the owner, ended its side channel while still in the host's world and said "Reconnecting..." for a
   series that ended the next frame. Now the owner readings end a link only while it is silent (lost, or nothing heard
   for `ABSENT_SILENCE` 3 s; pure `owner_ends_link`), a guest's only while its join driver is Idle or Wanted (as
   `lost_guest_ends`). A host whose link later ends (a goodbye, an absence, a give-up) while its lobby still reads
   lost does not wait in that lobby (`kept_lobby_lost` -> `end_in_lost_lobby`: one line, the lost lobby noted for the
   30 s existence wait, its generation ended, auto_session opens a new one).
5. **Uncapped skip lines (steam.rs).** The three `skipping ...` lines go through `door_watch::take_line`, 20 a session
   per kind.
6. **A close toward build 22 at every end it did not make.** Decision 1 always closed at a received goodbye, a
   give-up, an absence, a lost end and Differ. Build 22 never calls `CloseSessionWithUser` and sends without
   AutoRestartBrokenSession, so a session we closed would sit "closed by peer" on its side and refuse its next link in
   the same process (the header: sends fail until the app closes it or sets flag 32), the very symptom of test 8.
   Decision 1 as built now: every end closes toward a partner without the fix only a broken session (states 4, 5);
   only the partner's goodbye that it quits (`BYE_QUIT`: its process exits) always closes. A partner with the fix
   (`Verdict::Same`, or release 23 or later) is closed at every end as before.

Part A (the implementer's open items): `retry_frame` is now a thin reader around `Retrier::step` (no game or Steam
reads; `RetryFrame` brings them), so the series runs end to end in the tests (`the_series_runs_end_to_end_with_its_
sentences_and_tries`, `a_try_still_running_at_5_minutes_arms_nothing_after_them`, `not_listed_goes_on_inside_a_
series_and_is_said_outside_one`). `run_session`'s loop stays covered through its pure steps and the fake-wire
transport tests only (it needs Steam's interfaces); the live proof is still SEAMLESS-TEST-9 rows 1-6.

New tests: `coop::tests` `a_link_that_answers_is_never_ended_over_the_lobby_owner`,
`a_new_search_forgets_the_build_verdict` (`close_at_end_table` and `our_goodbye_is_acknowledged_before_the_close`
extended); `auto_session::tests` `a_series_that_ran_out_waits_for_the_key_or_a_join`,
`a_world_not_listed_goes_on_with_a_running_series` and the three end-to-end tests above.

Still open (only a live run shows it): whether Steam keeps a host in its own lobby through a short loss of its
connection to Steam (the silence gate and `kept_lobby_lost` handle either answer), and the rows of the one-run proof.
