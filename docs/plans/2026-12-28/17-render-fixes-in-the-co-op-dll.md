# 17 - The render fixes ship inside the co-op DLL; the profiling session does not

Date: 2026-12-29. Labels as in 01. Joins build 29. PORT item 202.

Source: the owner's reports of a dark flicker, far shadows that jump, and short stops; the render study of 2026-12-28; two measured
sessions of 2026-12-29. Until now the work lived in a second work tree, made from build 27.

## What is true today

LIVE, 2026-12-29, two sessions of 17 minutes on the owner's PC (Ryzen 9 5900X, RTX 3070 Ti), the same fixed route (four places, 60 fps, then the
game's own 120 fps mode): A at 1920x1080 with ray tracing on high, B at 1280x720 without ray tracing. **The co-op features did not run in either**:
only the save redirect and the render library did.

| part | seen in A and B |
| --- | --- |
| watched game code | 28 of 28 places the game's own; no part switched itself off; both sessions ended normally |
| light boxes (dark flicker) | marks 1 -> 0 at 3.5 s. The one state that can draw a box black was there in 0 of 1868 looks, so these sessions do not show that the flicker is gone |
| far shadows | 300 frames / 1 / 2 degrees -> 1 s / 0.1 / 0.2 degrees; the largest step in a 10 s window is 0.1 degree at the median. The large ones left (up to 60 degrees) are travels that set the time of day |
| video memory | blocks 128 / 128 / 256 MB -> 64 MB, read back right |
| pipelines | ages 12000 / 6000 / 3000 -> 72000 / 36000 / 18000 frames; 0 failed. 842 of 1402 (A) and 899 of 1377 (B) were still dropped (up to 1085 held; above 700 the limit is 18000 frames, 2.5 to 5 minutes) |
| ray-tracing updates (A) | 68 to 95 a frame overlapped with 9 to 12 barriers instead of one each; 384 scratch buffers, 24 MB |
| timed calls | 18 of 18 in place, one probe about 19 ns |
| frame, B at 120 fps mode | 9.26 ms at the median (108 fps), the main thread the limit in 80 % of the frames |
| frame, A at 60 fps | the card works 14.8 ms on a frame, the main thread 10.0 |

STATIC / measured outside the game: one memory question to Windows (`VirtualQuery`) costs 5 to 35 ms on the game's heaps of 0.9 to 1.6 GB (LIVE,
logs of 2026-12-10); asking about single pages costs about 2 us.

## Decisions

1. **One DLL.** `crates/render-tune` is linked into `unseamless_coop.dll` and started by `app.rs` on a thread of its own after the features are
   registered, for host and guest alike, all of it on. Nothing more to deliver, stage or sign. Each game draws for itself: no message, no
   save, nothing of the simulation is touched, so mixed builds and a partner without it are no matter.
2. **The light ray-tracing profile stays off** (it can be seen). The game's frame cap stays the game's.
3. **The cheap memory question** (`mem_ask.rs`) stands in front of the slow one in `door_watch`. It only ever says yes; everything else goes the
   old way, budgeted and counted by ONE function (`ask_os`). `world_mirror` learns the run its flag heap lies in through `span_now`, which obeys
   the same budget: over it, the heap is learned on a later frame.
4. **The profiling session is not in the DLL friends get**: the CPU sampler, the autopilot with its pad, the snapshot handshake, the raised
   cap and the session's start in the co-op mod are behind the cargo feature `profile-session`, off everywhere. Only
   `scripts/win/profile-session.ps1`'s own build has it, in a target folder of its own (`target\profile-session`), so `run\` cannot pick it up by
   accident. `unseamless_release pack` refuses to sign a DLL that has it.
5. **The path tracer check stays**: with `erpt.dll` in the process the overlapped updates and the light profile switch off for the run.
6. **No live switch.** An optional `unseamless-coop/render_tune.toml` can change each part; no file is needed.

## Changes

- New crates: `render-tune` (the library), `render-tune-dll` (the same alone, not part of a release), `cpu-sampler`, `offline-kit` (measuring tools).
- `unseamless-coop`: `app.rs` (`spawn_render_tune`), `mem_ask.rs` (new), `door_watch.rs`, `world_mirror.rs`; `profile_session.rs` (new, only with the
  feature), `saves.rs`, `guard.rs`, `coop_messages.rs` (small doors for it).
- `build.rs`: the build id covers the sources of the three linked crates, and the feature changes it.
- `launcher`: `release.rs` (the gate); `logsend.rs` needed no change, it takes every `logs/*-<process>.log`.

## Lifecycle, failure paths

- Start: only when the executable's header is 2.7.2.0's and no anti-cheat module is loaded. Any "no" leaves the picture the game's own and
  says why in the co-op log.
- Every write needs the way to the field, a landmark, the exact old value and unchanged game code around it; one mismatch ends that part for the
  run. Calls are replaced after 300 frames in the world, five exact bytes each, with one locked instruction.
- A panic in the frame task ends the library, not the game.
- No address of the co-op mod lies in a range the library watches or in a call it replaces (checked over all sources, 5119 numbers).

## Log

A file of its own beside the co-op log: `render_tune-<time>-<process>.log`, five runs kept, sent with the session's logs. LIVE rate 16 to 18 KB a minute,
about 4 MB in four hours; the limit is 12 MB (it was 8: four hours with eight slow frames in every ten seconds would have passed it). Packed it
is a seventh: a full render log and the largest co-op log so far (11.6 MB) make 2.6 MB, the launcher sends up to 8.

Lines that matter: `render-tune: started` / `not started, ..` (co-op log); `light boxes: DARK CONDITION` (lay its time beside a flicker);
`compared: overlapped ray-tracing updates, ..` (once, alone in the world); `frames .. limited by ..`; `slow frame .. likely: ..`;
`mem_ask: .. answered page by page` (co-op log).

## Tests

`render-tune` (its unit tests run with and without the feature), `report::tests::four_hours_fit_into_the_log`, `mem_ask::tests`,
`door_watch::tests::the_question_for_a_run_is_counted_and_budgeted`, `logsend::tests::the_render_log_is_sent_too`, release tool
`a_dll_with_the_profiling_session_is_refused`. By hand: `real_executable` (every address against the game's file).

## Open

- The library beside the co-op features, the overlay and a partner: never run together. The two sessions had none of them.
- `mem_ask` in play: not run live (it serves the co-op features only).
- The on/off comparison of the ray-tracing updates (alone in the world, blocks of 20 s, then the better state stays): never run live, a session
  leaves it out.
- Whether the light boxes are the cause of the dark flicker.
- Ray-tracing updates in a boss fight, and beside ERSS.
