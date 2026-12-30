# 02 - A guest that stays loses the "going home" lock, and gets the host's reward, not the helper's

Date: 2026-12-28 (plan). Labels and clocks as in 01.

Source: owner 5 "Talisman pouch bug for the guest happened again", 6 "The guest appeared to get a Rune Arc upon defeating
Margit", and the first half of 7 (dead grace prompts after a session end).

## Goal

After a boss kill the guest's reward popup closes on its first press, every grace, door and pickup answers, and the
guest gets what the host got, once. The same after a session end or a rejoin with no load.

## What is true today

- STATIC: when a boss dies, the Lua step BlockClear2 (`0x140598260`) runs on each game. A player whose own character type
  is 1 (co-op helper) takes the branch "about to be sent home", which calls `0x140595E80`: event proxy byte +0x75 = 1 and
  bit 0 of the proxy's +0x88. Proxy = `[[0x143D6EED8]+8]`.
- STATIC: `0x140596290` copies +0x75 to ActionButtonMan+0x85 every frame (`0x140596390`); while it is 1, `0x140A656D0`
  refuses EVERY action button. The item popup is closed only through the same manager (row 4400), so it can never close.
- STATIC (full listing searched): +0x75 has one setter, one reader and one clear, the proxy's constructor (`0x1405920F0`:
  +0x72..+0x75 = 0x00000101, +0x88 = 0), which only a load runs. The original always loads (the helper goes home at
  kill + 15 s). We cancel that trip (`boss_clear_stays`) and left the lock.
- LIVE: the guest's banner came from `0x598444` (the helper branch) at Margit (G 23:01:51.042) and at Godrick (G
  23:11:01.388), the host's from `0x5983F0`. Builds 24-27: 3 of 3 helper-branch kills with a reward stuck until a load,
  4 of 4 host-branch kills (the guest's type read 0) closed on Y in 0.7-1.6 s, one of them Margit's same lot 10000.
- LIVE: ActionButtonMan+0x85 reads 1 after each guest session end; the loss handler calls the same setter, and
  `instant_leave` replaces the load that would have rebuilt the proxy. Presses at G 22:49:55-22:50:03, 22:57:38 and
  22:59:30-34 failed under it.
- STATIC: the loss handler `0x14058E880` returns at once when +0x88 has bit 0 or bit 9 (0x200) set. After an in-place
  return those bits are left over, so the NEXT loss is not handled (LIVE: no error text at G 23:11:42.6 and 23:12:36.0,
  and no trip home after the first).
- STATIC + LIVE: 5 s after the kill BlockClear2_1's helper branch calls `0x1405F0400`: it awards the lot in RoleParam +0x3C
  of the player's role, returning to `0x5F046E`. Role 1: lot 5410 = one Rune Arc. The host's role has none.

## Why earlier fixes missed it

It happens only when the guest's own type is 1, which changes between loads, so a fix looked good in one session. The
popup research stopped at "a further check answers no" and logged two gates that were both open. The lock WAS logged, but
only by the grace probe. Builds 24 and 26 each cleaned one piece of the same branch (+0xC, bits 0-1), never the cause:
the game believes this guest is leaving.

## Decisions

1. **The lock exists only while this game is really leaving.** Pure rule `leave_lock::release(view) -> bool`: the lock is
   on, no load runs, no return to title (+0x88 bit 0x800), and either
   - a kept guest: lobby Client, world type not 0, another player present, no pseudo-multiplayer ceremony; or
   - at home: world type 0, no in-place leave stage running.
   Kept on while the lobby is leaving or a lost session still waits for its trip home.
2. On release write 0 to +0x75, once per time the game set it. The game's own copy opens ActionButtonMan on its next
   frame; ActionButtonMan is never written.
3. **An in-place return leaves the proxy as a load would.** In `instant_leave::finish`, and at the end of an instant join:
   +0x75 = 0 and +0x88 &= 0x800. (Investigators disagreed: one kept bit 0, one cleared bits 0-1. The constructor clears
   the whole word, and bit 9 blocks the loss handler exactly as bit 0 does, so all of it goes except return-to-title.)
   After a boss kill bits 0-1 stay as the existing BlockClear2_3 skip handles them at +15 s.
4. **LeaveAction1 does not run on a kept guest at all.** Its own-game half (`0x140598E90`) fades entity 10001, player
   index 0, the HOST's copy, over 2 s until a load. Today hidden because the stuck guest loads soon after; with the lock
   fixed the host would turn invisible. `gate_leave_action` returns on Skip without the original.
5. **The helper's role reward is not this co-op's reward.** In `flag_sync::gate_award_lot`, before the original: a guest
   (lobby Client or world type not 0) whose award returns to rva 0x5F046E gets nothing. That is the only award call in
   `0x1405F0400`, so all its callers are covered; `0x1405F03A0` (the same mode 6, other rewards) is untouched. The host's
   rewards keep coming through the event-lot and remembrance copies, once each.

## Changes

- `crates/unseamless-core/src/leave_lock.rs` (new, pure): `release`, `home_bits(word) -> word`, `role_reward_vetoed(guest,
  ret)`.
- `crates/unseamless-coop/src/leave_lock.rs` (new): the read, the one write, the lines; ticked on the game thread beside
  `boss_clear::tick` (features/session_actions.rs). Pointer path and null checks as `boss_rules::death_event`.
- `crates/unseamless-coop/src/instant_leave.rs` (`finish`, and the go-home skip) and `instant_join.rs` (its end): the
  reset of decision 3.
- `crates/unseamless-coop/src/boss_clear.rs`: decision 4; the network-byte code (CONTEXT_NET_FLAG, the four send-path
  landmarks, SEND_PATH_OK) goes; the guest's one-per-second sample gains the lock, +0x88 and
  `leave_watch::disables_text()` (made pub(crate)).
- `crates/unseamless-coop/src/flag_sync.rs`: decision 5.
- Comments: `item_popup.rs` ("hold unknown"), `boss_clear.rs` ("its own copy must run"); the texts of the reserved
  `award_one_at_a_time` and `grace_gate_clear` ("answered by kept_guest_prompts").

Landmarks (read, never hooked; any mismatch: module off, one line): `0x140595E80` = `C6 41 75 01 83 89 88 00 00 00 01
C3`; `0x140596390` = `0F B6 4B 75 88 88 85 00 00 00`; `0x14059217E` = `C7 43 72 01 01 00 00`; `0x1405F0469` = `E8 02 D8
F6 FF 48 8B 5C 24 30`. The setter is not hooked: it is 12 bytes, our jump needs 14.

## Live switches

| name | index | default | off means |
| --- | --- | --- | --- |
| `kept_guest_prompts` | 240 | on | build 27: the lock stays until a load (decisions 1-4) |
| `role_reward_veto` | 241 | on | the guest also gets the helper's lot (decision 5) |

Stamp `[defaults 2026-12-28b]`.

## Failure paths

- Link lost in or after the fight: the lock stays until home, then goes (load, or decision 3).
- The game's own go-home really runs: a load, the constructor, nothing of ours.
- Guest dies before any load after a kill: `death_gate_clear` (PORT 143, the +0xC byte) still does its part and now
  matters more often. Not removed.
- Quit to title: bit 0x800 keeps the lock.
- Mixed builds: all local to the guest's game. A 29 guest with a 27 host is fixed, a 27 guest is as before.

## Log lines

- `leave_lock: the game's going-home button lock released (kept guest | home); proxy +0x88 {word}`.
- `leave_lock: proxy after an in-place {return|join}: +0x75 {a} -> 0, +0x88 {w} -> {v}`.
- `items: role reward lot {id} (from 0x5F046E) not given: the helper's reward; the host's reward comes by its copy`.
- The kill window's sample line with `lock {0|1}`.

## Tests

`leave_lock::tests`: `a_kept_guest_gets_its_buttons_back`, `a_leaving_or_lost_guest_keeps_the_lock`, `home_with_no_load_
opens`, `title_return_and_loads_are_left_alone`, `the_home_word_keeps_only_the_title_bit`, `only_the_role_reward_of_a_
guest_is_vetoed`; `boss_clear::tests::leave_action_does_not_run_on_a_kept_guest`.

## Research before code (PORT item 187)

- R1: the setters of the other +0x88 bits (2, 5-8, 10; e.g. `0x14059CC8F`, `0x14059AE43`) and whether any is set in a
  session that goes on after an instant join. If one is: clear 0x203 there instead of the whole word.
- R2: `0x140509480` with index 0 finds the host's copy on a guest (decision 4's reason). If not, decision 4 still holds:
  the helper's departure has no place in a session that goes on.

## Still unknown

- ActionButtonMan+0x85 was not read during the two kills; that it was 1 follows from the live branch address and an
  unconditional call. If a popup sticks with the lock at 0, the remaining gates (HUD-hidden `0x14076F390`, the player menu
  control +0x70/+0x78) are in the same sample line.

## Implementation notes

Built 2026-12-28, not run in game (PORT item 187).

- R1: bits 5-8 are the seat animation at a grace (`Lua_BonfireLoopAnimBegin` / `_1` / `End`). They can be on in a session
  that goes on and through a return in place, and clearing them halfway would leave the player seated. So the join's end
  clears 0x203 (this section's fallback), and the return keeps the seat bits and bit 12 (the network error's return to the
  title) beside 0x800. `the_home_word_keeps_only_the_title_bit` tests that word; `a_join_in_place_drops_only_the_leave` the
  other.
- R2: yes, player number 0 is the host (`0x1405EF480` -> `0x140509480`).
- Decision 1 also asks for protocol 6 and keeps the lock in a ceremony at home (its end locks the buttons for its own load).
- Decision 3 runs once more when the game's queued trip home is skipped, with a line only if something had been set again.
- With `kept_guest_prompts` off LeaveAction1 runs whole: the network-byte code is gone, and the other games drop the event at
  the read (as since build 22).
- The sample line has the lock, +0x88, the HUD gate and the three global disables; the player menu control's +0x70 / +0x78 are
  not in it.
