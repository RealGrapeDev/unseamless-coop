# 03. The guest's boss reward: no helper reward, and the host's copy after the load (items 5 and 6)

## Facts

- 23:01:51.04: the guest's game got a copy of the host's reward (lot 10000, the talisman pouch) while its boss-defeat
  scene was settling. The item-get queue sat in "waiting" until the next load at 23:02:12; presses did not clear it.
- 23:01:56.01: the guest's own game awarded lot 5410 in mode 6, called from eldenring+0x5f046e: the helper's reward
  (a Rune Arc). The hold bit read 0, so what gates it is unknown.

## The change

- Helper reward veto: in `flag_sync::gate_award_lot`, a guest in a session gets no award whose caller is rva
  0x5f046e with mode 6 (`unseamless_core::boss_reward::helper_reward_vetoed`); logged.
- Reward after load: items_both holds a guest's reward copy (not treasure pickups) while less than 60 s have passed
  since the boss defeat and no load has ended at least 2 s ago (`reward_waits`), and while a boss fight is on.
  After 60 s it goes anyway. Logged once.

## Switches

239 `helper_reward_veto`, 240 `boss_reward_after_load`, both on. Off = build 27.

## Unknown

Whether the helper reward always comes from that one caller and mode, and whether a copy after the load always shows
and closes. Both need the next play test.
