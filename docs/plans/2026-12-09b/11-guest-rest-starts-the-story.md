# 11 - A guest's rest starts Melina's first meeting (209 built)

Date: 2026-12-09 (plan). Labels and clock as in 01.

Source: open item since build 25 ("the guest sat at the grace for Torrent, the scene never started, and the host had to
sit"); build 26 shipped 209 `guest_rest_story` reserved with probes (PORT 158). Owner rule: what happens to the host
happens to the guest.

## Goal

A guest with its own 951 off who rests at one of event 950's graces gets Melina's first meeting and Torrent on its own
game, in its own world or in the host's.

## What is true today

- LIVE b26, guest L1 (own world, joined in place): rest at grace 6 (04:48:07.49, 0.88 m, 951 off); its event 950 ran
  and asked twice (08.16, 11.70): "my world 0, resting (9000) 1, near grace 6 1, counter 0/0 -> ends". The host at
  18.40: the same but "my world 1 -> passes". Only "is my world" (3[26]) failed. The guest's 9000 does go on.
- LIVE b26 L2: 951 already on (Torrent shared at 04:50:33.9); 950's first instruction ends on 951, so "none asked" was
  expected. Build 26's stop reason ("does not run in this world") came from this and was wrong.
- LIVE b26: the probe "event 950 in this game's event lists: no" printed while 950 ran: broken (key 950 vs slot 0).
- STATIC (the host's dump of common event 0, block 0xffffffff, 435 instructions): 60 x 2000[0], index 60 1003[14] (end
  if not in own world), index 61 1003[2] (flag 2052), 373 x 2000[0]. 950's init 2000[0](slot 0, 950) is index 156.
- LIVE b25 guest: "is my world (now) (operand 1; block 0xffffffff L2) from event 0 -> 1" at its first Client load
  (00:45:42.40): event 0 ends there, so 950 never starts in a world the guest loads as a Client. Events whose init is
  before index 60 (900, 910, 1400-1403, 1600, 3040) asked in L2; those after (945, 950, 970, 705-730) only in own-world
  loads. The host's own event 0 answers "-> 0" (continues).
- STATIC (this plan, read-only): the EMEVD dispatcher 0x140569040 sends bank 2000 (0x7D0) to the handler 0x140575BB0
  (handler object at [rcx+0]); its first 18 bytes hold no relative operand (hookable). Index 0's case takes its args as
  the other handlers do (the +0xD8 override, else the args block): a slot word at +0, the event id at +4, then params
  (the dump's 00000000 b6030000 00000000 = slot 0, event 950). The handler returns 1 for a handled instruction (the
  dispatcher then advances it) and 0 for an unknown index: returning 1 without the original skips one 2000[0] cleanly.
- R3 (LIVE): flag 2052 is off in the guest's save: its event 0 went past index 61 in its own world (950 ran in L1).

## Decisions

Decisions 1-6 of 2026-12-09/01 stand (kind 70 `REST_STORY` / 71 `REST_STORY_ANSWER`, the held verdicts, the follower
2002 wait, the offer on the guest, the 8 s safety). New:

1. A (joined in place: 950 already running): on "ready", event 950's 3[26] "is my world" answers 1 for event 950 only on
   that guest until the follow reset + 3 s (the "is my world" hook already rewrites the condition flags for own-world
   scripts).
2. B (Client load: 950 never started): with 209 on, a session, this game's 951 off and the load a Client load, common
   event 0's 1003[14] (the "is my world (now)" hook, event 0, block 0xffffffff, operand 1) answers "own world"
   (`operand == 0`); 1003[2] stays vanilla. A new Retn hook on the bank 2000 handler returns 1
   without the original for every 2000[0] of common event 0 in that load except (slot 0, event 950). Then A applies at
   each followed reset. Only while B's answer was given in this load; any other event's 2000 runs vanilla.
3. The guest's 2002[3] plays 6042000x as a direct play; it depends on spec 06 (the b26 direct play at G 04:48:23 hung).
   A near host watches via the 0x68; a far host sees nothing.
4. Fallback (R1 hook refused at install, or B's answer not per-event): the mod runs 950's steps: on "ready", play
   cutscene 60420000 + (grace - 1) through the direct-play path, set this game's 951, 953, 9001, 9021 (the event's
   2003[66] list), skip the warp and camera steps; the grace talk then spawns her with 20006 and the 128/20006 offer runs
   on the guest; melina_share gives the host Torrent as today.
5. Probe fixes: drop `event_listed` from the rest line; the "none asked" text names 951 when it is on.

## Research before code (PORT item 180)

1. Answered above (handler, prologue, args, "done" value). At build: byte-check the 18-byte prologue; confirm the
   handler's first three arguments are the same as the 2004 handler's (draw_watch's `instruction_args` reads them).
2. Answered (b25 line, host lines): the "now" hook sees event 0 / slot 65535 / block 0xffffffff on every load.
3. Answered: 2052 off on the guest.
4. Answered (b26 L1 generations): 950 restarts at each followed world reset once started.
Stop rule: the bank 2000 hook cannot be placed -> ship A plus decision 4; decision 4 not buildable -> 209 reserved again,
probes ship.

## Changes

- `crates/unseamless-coop/src/solo_rules.rs`: B's answer in `log_my_world_now`; 209 from reserved to built (same index,
  name, default on); the probe fixes.
- `crates/unseamless-coop/src/draw_watch.rs`: the bank 2000 Retn hook (beside the 2004 one) and its matcher.
- `crates/unseamless-core/src/melina.rs` (pure): `story_init_skip(event, slot, init_event, load_kind, armed) -> bool`,
  `rest_story_answer`, the held verdict.
- `crates/unseamless-coop/src/flag_sync/melina_share.rs`, `progress.rs`: kinds 70/71.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `guest_rest_story` | 209 (reserved -> built) | on | behaviour | build 26: a guest's rest never starts the meeting |

No stamp (reserved -> built with the same default, as 195 in build 26).

## Log lines

- `melina_story: common event 0 on a client load: own world answered; 950 started, {n} other inits skipped`.
- `melina_story: guest rest at grace {i} {d} m (951 {v}) -> asked the host (kind 70)`; `host answer {ready|busy(why)}`.
- `melina_story: 950's my-world test answered 1 for this guest ({A|B})`; the 950 verdict line as today.
- Fallback: `melina_story: running 950's steps here (scene {id}, flags 951 953 9001 9021)`.

## Failure paths

- The skip leaves a common event unstarted that the guest needed in the host's world: only in a load where B answered,
  only inits after index 60 that vanilla never starts on a client anyway (they all end at index 60 today).
- The scene start hangs on the guest: spec 06's close and message; the safety clears 9001/9021.

## Tests

`melina::tests`: `only_950_starts_from_event_0_on_a_client`, `a_pre_guard_init_is_never_skipped`,
`own_world_loads_are_vanilla`, `951_on_never_arms`, `ready_answers_950s_my_world_until_the_reset`;
`solo_rules::live_default_tests::guest_rest_story_is_built`.

## Proof from normal play

A guest's first rest at Gatefront (or any 950 grace) with 951 off: the "950 started" line at its load, kind 70/71,
"answered 1", the scene, Torrent on both games.

## Still unknown

- Whether the guest's direct play of the scene starts (spec 06).

## Implementation notes

Built 2026-12-09 (build 27), NOT run in game. PORT item 180. Switch 209 `guest_rest_story` reserved -> built (same
index, name, default on; no stamp).

- Research at build: the bank 2000 handler `0x140575BB0`'s 18-byte entry has no relative operand (check-source
  `DRAW_2000_PROLOGUE ... matches`); its arguments are the 2004 handler's (r8 = the running event, instruction at
  `[r8+0xD0]`, index at +4; index 0's arguments from the `+0xD8` override else the resolver `0x140CE3A30`, the address
  draw_watch's `instruction_args` computes); slot word read as a u16 at +0, the event id at +4; `sil = 1` is "handled".
- B (decision 2): `log_my_world_now` answers common event 0's guard (block -1, operand 1, the game's own answer "end")
  "own world" when 209 is on, this game is the Client, its own 951 reads off and the bank 2000 hook is placed; the
  event instance is armed for 1 s. draw_watch's bank 2000 hook (`init_hook`, one atomic for every other event) asks
  `solo_rules::story_init_skip`: a 2000[0] of that instance positioned after the guard other than (slot 0, event 950)
  answers 1 without the original. Any other answer of the guard disarms it (own-world loads stay vanilla).
- Review fix (build 27, PORT item 180): the first build armed the instance address for 10 s and matched only the
  address and the age, so the next load's common event 0 (possibly at the same address) within 10 s would have lost
  its pre-guard inits (indices 0-59: 900, 910, 1400-1403, 1600, 3040, which vanilla starts on clients) for a whole
  load. Now `story_init_skip` re-checks the instance as the arm did (`event_of` id 0, block `0xffffffff`) and skips
  only instructions positioned after the guard (index > 61, `door_watch::current_index` from `[r8+0xD0]`, as
  `dump_event` numbers them; an unread position runs); (slot 0, event 950) still runs. The pure decision is
  `unseamless_core::melina::story_init_skip(event, block, index, slot, init_event, armed)` with `GUARD_END_INDEX` 61.
  The arm is cleared when a load starts (`world_load::tick`, the player active -> inactive, calls
  `solo_rules::story_load_started`) and `INIT_WINDOW` is 1 s (event 0 finishes in the frame its guard passes). The
  arm's time is an atomic (`net_watch::mono_ms`), so the hook takes no lock. The line's "950 started" counts only
  950's own init (pre-guard inits no longer count as started).
- A (decision 1): the guest's rest (gate_rest_wait) at one of 950's graces within 2 m with 951 off sends kind 70 (id =
  grace index, who = distance); the host answers kind 71 `ready <steam>` / `busy <steam> <dead|loading|scene|fight>`
  (whatever its own switch; only reads); the guest takes the answer that names it and matches its ask (10 s). Ready
  -> `log_my_world` writes event 950's 3[26] verdict as the own-world answer (operand == 0, the same rewrite as the
  own-world scripts) until the followed reset + 3 s (20 s with no reset). Busy -> "Melina cannot come now: <why>".
- Safety (2026-12-09/01 decision 6, reduced): 8 s after this game's 951 came on with no scene played since the ready
  answer, 9001 and 9021 are cleared and "Melina's meeting could not start." is shown. No world reset is asked
  (deviation: 951 stays on, so a rest again would not restart 950 anyway).
- Decision 4 (the fallback running 950's steps) not built: the hook places (bytes checked) and the exe is admitted
  only at 2.7.2.0 with these bytes; with the hook refused at install B is off (logged) and A alone applies.
- Probe fixes (decision 5): `event_listed` dropped from the rest line (and `boss_intro::event_listed` removed); the
  "none asked" text names 951 when it reads on.
- Decision 3 (the direct play) is the game's own 950 step; spec 06 covers a hung start.
- Mixed builds: a build 26 peer logs kinds 70 / 71 as unknown (3 lines a session); a build 26 host never answers, so a
  build 27 guest's meeting does not start (its B still starts 950, which ends at its "is my world" as before).
- Test name deviation: `951_on_never_arms` is `met_951_on_never_arms` (a Rust name cannot start with a digit).
- Still unknown: whether the guest's own counter test (955 == 2 / >= 3) passes in the host's world at graces 1, 3, 4,
  5, 7, 8 (the verdict line with `melina_watch` shows it).
