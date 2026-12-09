# 01 - A quit to the title leaves the session first (the host crash)

Date: 2026-12-09 (plan). Labels: H = host clock (the shared clock), G = guest clock (= H + 4.65 s).

Source: build 26 play, the host's game closed with 0xc0000005 after 22 min 20 s (H 05:03:11.52).

## Goal

Quitting to the title (or the desktop) never crashes either game while a partner is still connected. The quitter leaves
the session the game's own graceful way before the title tears it down; the partner sees the normal "left the world".
Host and guest alike (the same Cleanup site runs on both).

## What is true today

- LIVE (host log): H 05:02:45 go-home, load #4 done 48.54. H 05:03:08.88 a map exit starts with no warp request, no
  trip, no go-home. H 09.23 `stay_connected` site A suppresses the game's own leave at the map exit's Cleanup (caller
  rva 0xb07b5f). H 09.27 ~MoveMapStep, and no new MoveMapStep follows (every warp or death load in this run built one
  0.39-0.59 s after the destructor). H 09.84 world gone; H 10.80 flag 6951 by CSDlcImp::ApplyEventFlag (seen in the
  build 25 quit too). H 11.394 MEMBER-RESET of both members, state 2, through a hard teardown (not Session::Leave).
  H 11.524 the crash, on a game network thread (not main).
- STATIC (peek): the faulting write is the game's fatal null-write stub (+0xc91c80); its caller is the CRT purecall path
  (0x142520430); the frame before it dispatches incoming traffic through vtable slot +0x10 of an object in the session
  heap. A pure virtual call on an object being destroyed.
- LIVE, pattern: 19 earlier host crashes (12-01/12-02) have the same address and frames, each 2.3-2.8 s after a site-A
  suppressed leave. Two quits with the same sequence did NOT crash (build 25 12-09 01:22, 12-08 02:25): in both the peer
  was already silent (last packet 38.7 s / 17.8 s earlier). The guest here sent packets 0.01 s before. A race that needs
  a live partner.
- Our DLL and steamclient frames on the crash stack are stale locals: the MEMBER-RESET hook's GetP2PSessionState call
  ran 130 ms earlier on that thread and returned. No build 26 switch is involved; the bug dates from 12-01.
- INFERRED (medium-high): the owner chose Quit Game at the grace. Asked in the README (decision 1).

## Decisions

1. Primary: at Cleanup's leave (site A), tell a title return from a warp or death load. If it is a title return,
   `stay_connected::allow_next_leave()`, then run the mod's own leave the way F10 does (`session_actions`): goodbye sent,
   then the game's `leave_session` runs vanilla. Our probe pings and sends stop at once.
2. Fallback (no title signal charted): a suppressed leave followed by ~MoveMapStep with no new MoveMapStep within 1.0 s
   (warps take 0.39-0.59 s; the title's teardown came about 2.1 s after the destructor in all 3 logged quits) -> the same
   leave then: allow_next_leave + leave_session, side channel stopped, the game P2P link to each member closed.
3. Both may ship together: the primary acts at Cleanup, the fallback only if the primary did not.
4. Never cancel a warp's or death load's suppression: stay_connected stays armed, it carries every warp.
5. Partner side: the normal leave message through `coop_messages::show`; nothing new.

## Research before code (PORT item 170)

1. R1: who requests the map exit on Quit Game, against warp (0x596686), go-home (0x5a8cdd), coffin/waygate/cutscene
   warps: the writer of the map-exit state 0 -> 5 that `join_speed` reads, and its callers; pick a field or caller that
   marks "to title" and is set before Cleanup's leave at 0xb07b5f.
2. R2: the step built after ~MoveMapStep on a quit (a title step or its wait step, by RTTI and constructor), and that it
   runs before the hard teardown (0x1423f9da0) about 2.1 s later.
3. R3: Return to Desktop from the system menu goes through the same Cleanup leave (the 12-01 "closing the game" crashes
   suggest yes).
4. R4: a guest's Quit Game with a live host also suppresses at 0xb07b5f.
Stop rule: R1 and R2 find no signal set before Cleanup -> decision 2 alone. If the fallback's 1.0 s window could ever
cut a real load (a load slower than 1.0 s to build its step), widen to 1.5 s; never below the largest logged warp gap
plus 0.3 s.

## Changes

- `crates/unseamless-coop/src/stay_connected.rs`: site A asks `is_title_return()`; passes the leave on a title return;
  the fallback timer after ~MoveMapStep.
- `crates/unseamless-coop/src/join_speed.rs`: the requester/kind of the current map exit (R1) and "new MoveMapStep
  built" stamps for the fallback.
- `crates/unseamless-coop/src/session_flow.rs` (or where F10's leave lives): one `leave_now(why)` shared by F10, the
  title path and the fallback (goodbye, side channel closed, P2P links closed).
- `crates/unseamless-coop/src/session_probe.rs`: MEMBER-RESET line gains the thread id and "live peer: last packet s ago".
- `crates/unseamless-coop/src/crashdump.rs`: stack-scan entries that sit inside a game frame's locals marked `stale`.
- `crates/unseamless-core/src/` (pure, new or in `session`): `title_leave_due(view) -> Option<Why>` (suppressed at,
  destructor at, new step at, title signal, now).
- `solo_rules.rs`: switch 227.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `title_leave` | 227 | on | behaviour | build 26: Cleanup's leave suppressed on every map exit, the title included |

Stamp `[defaults 2026-12-09l]`.

## Log lines

- `stay-connected: map exit Cleanup leave - requester rva {rva} (warp/go-home/death/our travel seen {s} s ago | none) -
  {suppressed | passed: return to title}`.
- `session: return to title detected ({signal}) - leaving the session first (goodbye sent, side channel closed,
  leave_session runs)`.
- `session: ~MoveMapStep with no new map load in 1.0 s after a suppressed leave - leaving now (fallback)`.
- MEMBER-RESET: `thread {id}, live peer: last packet {s} s ago`.

## Failure paths

- A warp mistaken for a title return: the session ends mid-warp (partner sees "left the world"); the requester line names
  it, the next build narrows the signal. Mitigation: the primary needs a positive title signal; the fallback needs no
  new step for 1.0 s.
- The leave runs but the crash repeats: the MEMBER-RESET line then shows whether the peer was still live; the crash
  record marks stale frames.

## Tests

`title_leave_due`: a warp (step at +0.5 s) never leaves; a quit (no step for 1.0 s) leaves once; a title signal leaves
at Cleanup; a leave already passed is not repeated; switch off -> never. stay_connected: an F10 leave and a title leave
share one path.

## Proof from normal play

Any Quit Game or Return to Desktop with the partner still in: "return to title detected" (or the fallback line), the
partner's "left the world", no crash. Every warp still shows "suppressed".

## Still unknown

- The exact destroyed object (in the session heap, not charted); not needed if the leave comes first.

## Implementation notes

Built 2026-12-09, NOT run in game (PORT item 170). Switch 227 `title_leave` (on), stamp `[defaults 2026-12-09l]`; the
end pin is `title_leave_ends_the_table` (228 entries).

- R1 (static): the in-game update writes the exit kind `[[0x143D74F28]+0x10]+0x180 = 4` only for the system menu's
  request byte `[[CSMenuMan]+8]+0x5D` (set by the pause menu's quit callback), 3 for a warp. Read on the exit's first
  frame (state 0 -> 5) with the warp request; guards at 0x140AFC424 and 0x1407A4C07 (check-source: match).
- R2: not charted; the fallback needs only "no new MoveMapStep". R3: same request byte by the code, not proven live.
  R4: the leave at 0xb07b5f is the TestNetStep destructor's, the same on host and guest.
- Stop rule: logged warp gaps reach 0.93 s, so the fallback waits 1.5 s (not 1.0 s).
- Decision 1 as built: site A lets the title exit's leave run vanilla (atomics only in the hook); the next tick runs
  `session_actions::leave_session_now("return to title")` (goodbye, side channel closed; its game leave is already under
  way). Decision 2: `leave_session_now("title fallback")` plus CloseP2PSessionWithUser per member.
- Final pass: site A passes a title leave only for a game in a session as of the last frame (`world_mirror::in_session`,
  an atomic); a solo quit keeps build 26's path (no goodbye, no leave).
- Lines: `join_speed: map exit started - ...`, `stay-connected: map exit Cleanup leave - ...`, the two `session:` lines,
  MEMBER-RESET's thread and live peer, crashdump's `stale` marks.
- Tests: `title_leave::tests` (6), `crashdump::tests::stale_slots_lie_between_game_return_sites`,
  `solo_rules::live_default_tests::title_leave_ends_the_table`.
