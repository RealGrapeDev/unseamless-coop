# 05: Melina removed in full (the Roundtable grace bug, item 7)

Live switch 243 `melina_full_remove`, on. PORT item 192.

## What the play test showed

The guest, after the Roundtable cutscene and prompt: "at any grace the guest went to ... they would be asked to rest at
the round table, and when they rested they'd be standing, and the grace wouldn't work properly, having to find a sweet
spot to actually rest."

Build 27's guest log:

- A grace press is answered by the talk dispatcher's env 56. It is 1 only when the action-button region system's
  nearest candidate in the button's category is this grace's talker (research, PORT item 130). From the Torrent grace
  (22:49) on, presses near a grace were answered 0 again and again, with 1 only at some spots: the "sweet spot".
- Each run of 0 answers came after a Melina dismiss (talk command 129) at that grace, at the Torrent grace,
  Stormhill and Stormveil, and they went on after the Roundtable exit (warp caller 0x596686).
- At Stormveil (22:56:50) the guest's own Melina gave the Roundtable invitation. The session ended at 22:57:26 while she
  stood. instant_leave switched the guest's world home in place, and nothing removed her: the mirror's teardown covers
  only a Melina shown for another player. Her own dismiss came 9 s later in the switched world (state 3).

## Hypothesis (low-medium confidence)

A Melina left half-dismissed, or carried through the in-place switch, keeps a talker registered in the action-button
region system. That stale candidate, not the grace, is then "nearest" for the button, so the prompt is hers (the
Roundtable offer) and the grace's own press is answered 0 except where the grace is nearer.

## The fix

- **Own Melina after her 129.** Her controller is watched from her grace script's update. If it is not idle (state None,
  no character) 5 s after the dismiss (her dismiss animation is 1.4 s), the controller's own Remove step runs
  (byte-checked `0x140EA07B0`, safe outside the controller's update; research, PORT item 132). An armed request with no
  character is taken back instead.
- **A mirror let go out of range** (a hide not finished in 5 s): removed the same way from its script's next update.
- **The in-place switch.** This game's own Melina that stood at the session's end is kept and removed before the switch
  home, with the mirror, under the same freshness test as the mirror (her script updated in the last 0.5 s of this
  load).
- Pure rules: `unseamless_core::melina_mirror::{full_remove_step, switch_removes_own, FULL_REMOVE_AFTER}`, with tests.
- Flag 10009655 is not touched.

## Logging

- Each Remove names what was removed, and the controller's state and character before and after.
- A grace press near a grace whose env 56 answered 0 (or was not asked) lists the Melina controllers this module knows,
  with their state, character and spawn request.

## Unknown

- Whether the stale candidate is Melina's. The button's nearest candidate is not read: the region system's candidate
  list is not charted in this build, so it is not logged. If presses still answer 0 with no Melina controller listed,
  the cause is elsewhere (the Roundtable grace 11101950 left in the guest's grace list is the next lead).
- The ActionButtonParam row is still not read.

Off: build 27 (the game's own dismiss only).

## Second review (2026-12-12)

- **Dismissed just before the switch.** An own Melina dismissed less than 5 s before the in-place switch was dropped
  from the watch without a Remove. The switch now removes it too (her talk script's last update is kept for the
  freshness test).
- **The switch before the session end is seen.** `own_left` is set only when `frame()` sees the lobby gone, and the
  in-place switch reads another signal. The switch now falls back to the Melina this game is still sending (created).
- **A new talk.** A new own 128 on a dismissed controller clears the 5 s removal, so a re-summon is never removed mid
  talk.
- **Doc fix.** With state 0 and no character the controller counts as idle (`Done`), so the "taken back" case above
  does not happen in the 5 s watch; only the in-place switch's teardown takes a spawn request back.
- **Low, not changed.** The controller listing on a grace press runs only in a session; presses after the switch home
  are not logged.
