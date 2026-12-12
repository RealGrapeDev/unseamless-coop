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
  the session (`skip_reset`). (Superseded: see "Revised after review" below for the per-partner guard and the text
  shown now.) Each skip is logged and reported to the guests, 30 times a run at most.

## Switch

237 `reset_drop_guard`, on. Off = build 27 (resets always run).

## Unknown

The cause of the drop. The new lines give the reset reason and the gap for every drop, to narrow it next play test.

## Revised after review (2026-12-12)

The review of the first version found four gaps, all fixed here:

- **Host-only.** A guest could skip its own instant join's reset (instant_join's `rest` called the guard on any game),
  leaving a world its host had reset. Now `unseamless_core::reset_drop::skip_reset` takes `host`, and only the host
  skips. All five build 27 drops followed a host reset.
- **Per partner.** The guard was armed for any partner for the rest of the run. Now the partner linked at the reset
  (`coop::linked_peer`) is armed; a different partner's session resets as before. A partner whose link is down, or a
  drop where no partner was read, counts as "any" (the safe side). The armed list is kept for the run, so a closed and
  reopened session with the same partner stays guarded.
- **The deferred reset.** A guest's rest that waited for the host's cutscene ran through `run_reset` without the guard.
  `run_reset` now checks it for the host, and a deferred reset dropped by a load no longer tells the guests to reset
  while the guard holds.
- **Telling both players.** The host sends progress kind 80 (`KIND_RESET_SKIPPED`) when it skips; a guest shows the
  same line once: "Enemies no longer come back when you rest while you play together, to keep everyone connected."

Probe (logging only): at a reset-bound drop the line lists the progress words this game queued between the reset and
the drop (`kind@ms`), the link state and whether this game hosts. The cause of the drop is still unknown.

Tests: a guest never skips; an unbound drop never arms; arming is per partner; an unknown partner arms for any; arming
survives a session reopen.

## Second review (2026-12-12)

- **The host's death.** The host's death publish (the guests follow the host's death reset) was not guarded. It is now:
  `publish_host_death` asks the guard first, like the deferred drop path.
- **Still open (design risk).** On a rejoin the guest resets its own world a few ms before the host's `on_rest` reset.
  The guest's reset is never skipped. The build 27 drops were tied to host resets by timing only, so if the guest's own
  reset is what drops it, the loop goes on and the guard cannot stop it. The guest's log line for a drop names the
  guest's last reset and its gap, which tells the two apart in the next play test.
- **Low.** The 30-line cap also caps the kind 80 reports; the on-screen line is shown once a run per game, whatever
  role the game had when it was shown.
