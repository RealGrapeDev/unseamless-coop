# 03. The guest's boss reward: no helper reward, and the host's copy after the load (items 5 and 6)

## Facts

- 23:01:51.04: the guest's game got a copy of the host's reward (lot 10000, the talisman pouch) while its boss-defeat
  scene was settling. The item-get queue sat in "waiting" until the next load at 23:02:12; presses did not clear it.
- 23:01:56.01: the guest's own game awarded lot 5410 in mode 6, called from eldenring+0x5f046e: the helper's reward
  (a Rune Arc). The hold bit read 0, so what gates it is unknown.

## The change

- Helper reward veto: in `flag_sync::gate_award_lot`, a guest in a session gets no award whose caller is rva
  0x5f046e with mode 6 (`unseamless_core::boss_reward::helper_reward_vetoed`); logged.
- Reward after load: items_both holds a guest's reward copy (not treasure pickups) while less than 60 s (revised: 180 s) have passed
  since the boss defeat and no load has ended at least 2 s ago (`reward_waits`), and while a boss fight is on.
  After 60 s (revised: 180 s) it goes anyway. Logged once.

## Switches

239 `helper_reward_veto`, 240 `boss_reward_after_load`, both on. Off = build 27.

## Unknown

Whether the helper reward always comes from that one caller and mode, and whether a copy after the load always shows
and closes. Both need the next play test.

## Revised after review (2026-12-12)

An independent review (logs and code) found:

- What the popup waits on: the item-get queue frees an entry only when its hold bit is clear and the action-button
  check (ActionButtonMan, ActionButtonParam row 0x1130) answers yes, so closing the popup is an action-button press.
  In the stuck window the hold bit read 0 and the menu gate 0x0, and many presses did nothing. The block is somewhere
  in the action-button path; none of its gates were logged. It is not the copy's timing: the host's own copy closed on
  Y 1.3 s after its kill. The state lasts from the kill to the guest's next load (the game's helper-return warp, kept in
  the world by the mod: kill + 21 s at Margit, kill + 15 s at Godrick). Root cause still not found; the hold is a
  workaround around that state.
- The Rune Arc veto (239) is right: only the guest's own game gives it (rva 0x5f046e, mode 6), the host's handler gives
  nothing, so the veto touches no host, solo game or guest in its own world.

Changes to 240:

- Remembrances and NPC gift copies are held too (flag_sync.rs): Godrick's remembrance (lot 10011) went first into the
  stuck queue at guest 23:11:01.386. They wait in their own list and go one a frame, through the same branch as a fresh
  copy, once the hold lifts; out of a session they stay until this game is in one again.
- The hold is on while the boss fight is on, whatever an earlier defeat says (from the second boss on, the old code let
  a stale defeat decide).
- One clock: the defeat time is net_watch's monotonic ms, stored without a lock next to the defeat count it was seen
  at. A defeat the game has counted that boss_clear's tick has not recorded yet reads as "a defeat just now" (hold).
- Only a load that ended after the defeat counts, and not while another load is running.
- The cap is 180 s (was 60 s). One line says why the copies go: "a load that ended after the defeat has been over N s"
  or the cap (which may bring the stuck queue back).
- Probe: each guest sample line after a defeat ends with the three global action-button disables (ABM+0x85,
  view+0xF9, EventMan+0xC5). Row 0x1130's own flags are not read yet.

Core: `boss_reward::{CopyKind, held_kind, LastDefeat, wait_inputs, reward_waits, Release, release_reason}` with tests
(the second boss, a busy record, a load before the defeat, the release reason, the held kinds).
