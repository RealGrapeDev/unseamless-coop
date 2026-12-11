# 01. A guest drop bound to a world reset arms a no-reset guard (item 10)

## Facts

After Godrick, the guest was dropped and rejoined in a loop. Every member-disconnect line on the host came 170-330 ms
after a world reset on the host (its own rest, a guest's rest, or an instant-join reset). Closing and opening the world
did not help, because each rejoin was followed by another reset. Why a reset drops the guest is unknown.

## The change

- Every world reset records its time and reason (`reset_drop::note_reset`) and, while a partner is in the session,
  asks net_watch to watch the link around it (`watch_reset`).
- Each member-disconnect line now says how long after the last reset it came. A drop within 1 s
  (`unseamless_core::reset_drop::BOUND_WINDOW_MS`) of a reset is "reset-bound" and arms the guard (a warn line).
- Once armed, the host skips world resets (its rest, a guest's rest, an instant-join reset) while another player is in
  the session (`skip_reset`). The guest is told once: "Resting no longer resets enemies while you play together, to
  keep everyone connected." Each skip is logged (30 a session).

## Switch

237 `reset_drop_guard`, on. Off = build 27 (resets always run).

## Unknown

The cause of the drop. The new lines give the reset reason and the gap for every drop, to narrow it next play test.
