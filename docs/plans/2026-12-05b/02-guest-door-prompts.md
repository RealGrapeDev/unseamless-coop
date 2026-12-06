# 02 - Door, lever and other "Open" prompts for the guest

Date: 2026-12-05. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: as in 01 (H = host, G = the guest's full log).

Sources: the P3 judge (two investigators, one judge; the judge decrypted the installed regulation in memory with the
investigators' scratch scripts, nothing written, and read the prompt gate read-only), plan 04 of 2026-12-05 (its
"invalid flag" branch).

## Goal

- The guest gets the game's own "Open" prompt (and every other prompt the game hides "in another player's world")
  at doors, levers, lifts and the other interactables, and can use them, in the host's world.
- The host's game is never changed. The flags 200/201 and the event that sets them stay as they are, because their
  other readers (talk scripts, map scripts) are not known.
- Nothing stays changed outside a session.
- The finder's log can tell "registered", "shown" and "pressed" apart next time.

## What is true today

What happened in build 20 (live)
- At the join, common event 710's "is this my world (now)" test answered 1 on the guest and the event set flag 200
  off and 201 on (G:5707-5711, 04:37:03.96 guest clock). On the host the same test answered 0 and 200 went on
  (H:2588-2590). No later line turns 201 off on either game.
- At the Chapel exit (about 9 s, row 7200) and the Limgrave exit (about 3.3 s, row 7201) the guest's finder chose
  the door: in reach, its own player as the actor, entry state "watch", candidate 1, enable 1, menu gate 0, idle
  word 0, no camera override, Client (G:6820-6821). The guest's log has no "press entry" line at all.
- The finder's "press" field reads 1 only on the frame of a press (host H:8508-8510); it is the button manager's
  "pressed this frame" answer, 0 both for "no prompt" and for "prompt shown, not pressed".
- The host's door uses reached the guest three times (G:7572, 12078, 15415). The guest picked up treasure 60210
  (G:6709): pickup prompts worked.

The rows (static, the installed regulation, read in memory only)
- ActionButtonParam rows 7200, 7201, 7202: category 5, text 3100 ("Open"), invalid flag 201. The ride and crouch
  bits are clear.
- 39 rows carry invalid flag 201: 1050; doors 7200, 7201, 7202, 7210, 7220, 8000; 8400-8403, 8420, 208405; 9230,
  9280, 9527; 9600-9660 and 9700-9750; 208700-208710 and 209600-209620.
- Rows 7300, 7301, 7320 use flag 202 (set by event 711; solo_rules answers its "multiplay state" test as solo on
  both games, so 202 never comes on).
- Pickup row 4200, row 1000 and row 6001 have invalid flag 0.

The gate (static, `0x140A64680`)
- It looks up the row, takes row+0x38 (-1 counts as 0), runs the global disables (`0x140A656D0`), then asks
  EventFlagMan (`[0x143D6F4D8]`, through `0x1405D2630`) whether that flag is on. If it is, it returns "no prompt"
  before the registration (`0x140A65870`) and the press answer (`0x140A65460`). The ride and crouch bits can only
  force "blocked". Category 11 skips the HUD-byte test.
- So this is the base game's "only the world owner opens doors" rule, made through a data flag. The earlier ObjAct
  study found no session or character-type check because there is none in the code.

Ruled out (plan 04's branches): D3 (the finder ran with clean inputs), entry state and reach, D4 for these doors,
D5 (no script region). The camera override (plan 01's guard) was null.

## Decisions

- **Change the rows, not the flag.** On a game whose session role is Client, every ActionButtonParam row whose
  invalid flag is 201 gets invalid flag 0, in memory only. Rejected (judge): answering "own world" for event 710
  on the guest (smaller, but it flips 201 for every unknown reader; in this run's ~1855 dumped events no flag test
  read 200/201, but that says nothing about talk scripts).
- **Select by value, not by id**, so a regulation that moves rows is still covered; log the ids changed.
- **All 39 rows** (owner decision default: "Nothing should be blocked because it's multiplayer"). Lifts and levers
  already get own-world answers in their scripts through `interactive_event`, with the instructions 2009[6] and
  2004[28] staying the host's.
- **Rows gated by 202 are left alone** and logged once (202 never comes on today; if it did, it would block the
  host too).
- **A row someone else changed** (it no longer reads 0 when we restore) is left as it is and logged.

## Changes

### `crates/unseamless-coop/src/guest_objacts.rs` (new)

- Ticked on the game thread next to `session_items::tick` (features/session_actions.rs).
- Param access as session_items does it (`sdk::with_instance_mut::<SoloParamRepository, _>`), behind the
  params-ready and in-gameplay guard that `features/scaling.rs` uses (`params_ready`; the SDK panics before the
  params are wired).
- Once, before the first change: check that the library's ActionButtonParam `invalid_flag` sits at row+0x38 (read
  the raw u32 next to the accessor on row 7200 and log both). A mismatch -> nothing is ever changed (one line).
- Pure helpers (unit-tested):
  - `fn other_world_flag(f: u32) -> bool` (`f == 201`);
  - `fn rows_to_open(rows: &[(u32, u32)], client: bool) -> Vec<(u32, u32)>` (`(id, old flag)` of every row with
    201, only for a Client);
  - `fn rows_to_restore(kept: &[(u32, u32)], now: &[(u32, u32)]) -> (Vec<(u32, u32)>, Vec<u32>)` (rows still at
    0 get their old value back; rows that read anything else are listed as changed by someone else).
- When it acts:
  - stamp when the role becomes Client (lobby Client and the session in the world);
  - stamp again on each new `world_load::seq()`, and when a cheap check of row 7200 reads 201 again (a regulation
    re-apply put the file's values back);
  - restore on leave, on any role change, and when the switch goes off.
- `static KEPT: Mutex<Vec<(u32, u32)>>`: the rows changed and their old values. Memory only; the game's files are
  never touched.

### `crates/unseamless-coop/src/objact_watch.rs` (probe upgrade, under the existing `objact_watch` switch)

- The finder line gains the candidate row's invalid flag id and its current value (through flag_sync's flag read),
  and the ActionButtonMan shown node's row: `[0x143D75498]+0x20`, then node+0x8 (row id) and node+0x20 (flags),
  every pointer checked with `door_watch::Known`.
- The field `press` is renamed `pressed this frame`.

### `crates/unseamless-coop/src/door_watch.rs` (its event dumps, under the existing `script_watch` switch)

- Once per event id, on both games: any dumped event whose flag-test instruction (3[0], 1003[1], 1003[2]; the flag
  operand at +4) reads 200, 201 or 202 is logged. This tells whether alternative A, or Melina's event (05), needs
  the flags themselves.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `GuestObjacts` (index 117) at the END of `enum Live`, after 01's switches.
- `LIVE_NAMES`: `("guest_objacts", "on the guest only, in memory only: the action-button rows the game hides in another player's world (invalid flag 201: doors, levers, lifts, other interactables) are opened; each goes back when the session ends, the role changes or this switch goes off (guest_objacts.rs)")`.
- `LIVE_ON` true. `LIVE_FILE_STAMP` -> `"[defaults 2026-12-05f]"`. `pub fn live_guest_objacts()`.

### `docs/PORT-2.7.2.0.md`

- Item 102: event 710 and flags 200/201, the ActionButtonParam invalid flag at row+0x38, the 39 rows (by value),
  the gate `0x140A64680` and its order, the ActionButtonMan shown node, how the rows were read (in memory, nothing
  written).

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `guest_objacts` | 117 | on | behaviour | no row is changed; rows changed before are put back |

Stamp: `[defaults 2026-12-05f]`.

## Log lines

- `guest_objacts: {n} action-button rows open to this guest (flag 201 "in another player's world": ids {...})`
- `guest_objacts: {n} rows back to the game's flags ({left the session | role {r} | switch off | ...})`
- `guest_objacts: row {id} reads {v}, not 0 — changed by someone else; left as it is` (at most 20)
- `guest_objacts: rows gated by flag 202 left alone: ids {...}` (once)
- `guest_objacts: ActionButtonParam invalid flag at row+0x38 reads {raw}, the library reads {lib} — {same | different: nothing will be changed}` (once)
- `guest_objacts: ActionButtonParam not readable; nothing changed` (once, retried at most every 5 s for 60 s)
- objact_watch: the finder line with `invalid flag {f} = {on|off}`, `shown row {id|none}`, `pressed this frame {0|1}`.
- script_watch (in door_watch.rs): `door_watch: event {id} tests flag {200|201|202} (instruction {bank}[{i}])` (once per event id).

## Failure paths (what the player sees)

- The row layout check fails, or the param is unreadable: no prompt for the guest, as in build 20. One line.
- The guest presses a door the host has not loaded: the host's receiver drops the game's use (`0x1405C4840`); the
  host's door opens through flag_sync's raw flag at its next load (D4 in reverse).
- The door needs an item or effect the guest lacks (the Chapel door has a press requirement, failure message 4072):
  the game's own failure message. Not multiplayer.
- Two presses on the same door in the same frame: the entry's execute-then-stopped state should stop the second.
  Not seen live.
- A lift pulled by the guest: untested; its script answers are the host's (2009[6], 2004[28]).

## Tests

`guest_objacts::tests`
- `the_other_world_flag_is_201`
- `a_guest_opens_only_rows_gated_by_another_world` (rows with 0, 202, 6001 and 16007690 untouched)
- `the_host_changes_no_row`
- `leaving_the_session_puts_every_row_back`
- `switch_off_puts_every_row_back`
- `a_row_changed_by_someone_else_is_not_restored`
- `a_regulation_reapply_is_stamped_again`

`solo_rules::live_default_tests`: `guest_objacts` at its name, after 01's switches, on.

## One-run proof

Scene: the Chapel of Anticipation. The guest reaches the exit door first and waits about 5 s with the host away.
- Guest: `guest_objacts: 39 action-button rows open to this guest` after the join (the number may differ if the
  regulation differs); "Open" on screen; the finder line with `invalid flag 201 = on`, `shown row 7200`; then
  `press entry ... allowed` and `use here`.
- Host: `use from the other game applied`, and the door opens on its screen.
- Then a lever in the Stranded Graveyard (the guest first), then a door the host opens (as today).
- After the session ends: `rows back to the game's flags (left the session)`.

Disproven by: the finder line with `invalid flag 201 = on` and `shown row none` while the rows read 0 (then another
gate holds; the line names the row and the flag).

## Not doing / still unknown

Not doing
- No change to flags 200/201/202, to event 710 or to the host's rows.
- No change to the game's files.

Still unknown
- The value of 201 at the Limgrave door after the guest's death reload (no write was logged; the outcome matches).
- A guest-started press completing on both games has never been seen live (static reading says yes).
- Which talk scripts and map scripts read 200/201 (the script_watch line covers map scripts only).
- The guest's regulation is assumed identical to the host's (same game version; the files were not compared).

## Implementation notes

Built 2026-12-05 (build 21), NOT run in a game. PORT item 102. Switch `guest_objacts` at index 117, the end of
`enum Live` (after 01's five), `LIVE_FILE_STAMP` `[defaults 2026-12-05f]`, 118 entries. No new hook, no new game
call, no new `*_PROLOGUE`; one new data address (`OBJACT_BUTTON_MAN_OFFSET`, `0x143D75498`). Pre-edit snapshot of
crates/ and scripts/ in the session scratchpad (`impl/snap6-doors/`).

Checked statically before building (read-only, dumpbin): the gate `0x140A64680` reads row+0x38 (-1 as 0), runs
`0x140A656D0`, asks `0x1405D2630` on `[0x143D6F4D8]`, then registers (`0x140A65870`) and answers the press
(`0x140A65460`), as written above. The shown node: the manager's update `0x140A65F70` clears `man+0x20` and sets it
to the registered node whose byte +0x20 has bit 0x4; the press answer needs that bit; the registration stores the row
id at node+0x8. The library's ACTIONBUTTON_PARAM_ST field order puts `invalid_flag` at +0x38 (also checked at run
time on row 7200). Its repository index is 36 (`solo_param_holders[36]`, the loaded-param guard).

Where the build differs from the text above (the code's facts, or a detail the spec left open):
- The finder line, for a row guest_objacts opened (it reads 0 then), names the game's own flag from the kept list:
  `invalid flag 201 = on (opened: the row reads 0)`; a row never opened reads `invalid flag {f} = {on|off|?}`, a row
  at 0 `invalid flag none`. That keeps the one-run proof's "`invalid flag 201 = on`" readable while the rows read 0.
- The shown prompt is read once per frame in `objact_watch::tick` (not inside the finder hook) as
  `shown row {id} (flags {byte}) | none | ?`, and it is part of the finder's change test only for a sub-manager with
  a candidate: a prompt appearing or going away at the chosen door writes a finder line (the spec only asked the line
  to carry it; without this the line would rarely show the prompt's arrival).
- The re-apply check reads every kept row (at most 39 param lookups, twice a second while open), not only row 7200;
  it also catches a partial re-apply.
- The decision runs every 30 frames (about twice a second), not every frame. A Client in a load waits (the world type
  can read anything there); a lobby Client whose world type reads 0 in gameplay (back in its own world) puts the rows
  back (reason `role guest back in its own world`).
- The open line ends with its reason (`— this guest is in the host's world | a new load | the regulation was applied
  again`); a new load that finds every row still open writes nothing. The restore line's reasons: `left the session`,
  `role host`, `role guest back in its own world`, `switch off`.
- An unreadable param is retried every 5 s; after 60 s in one load (the window starts again in each new load, see the
  review fixes) the line `ActionButtonParam not readable; nothing changed` is written (once per process) and the next
  load tries again.
- The door_watch world-flag line is `door_watch: event {id} tests flag {f} (instruction {bank}[{op}], #{index})`, one
  line per matching instruction of an event named for the first time, at most 200 lines and one cap line. It sees only
  the dumped instructions (the first 80; 600 for a map's start-up scripts under `script_watch`).
- Extra tests beyond the list: `the_layout_check_needs_the_same_read`, `each_reason_reads_in_the_line`,
  `the_ids_read_as_a_list` (guest_objacts), `the_shown_prompt_counts_only_with_a_candidate`,
  `the_invalid_flag_reads_the_games_own_flag` (objact_watch), `a_world_flag_test_is_named_once_per_event`
  (door_watch). The solo_rules test is `the_guest_objacts_switch_sits_at_its_own_name`.
- The 39 row ids and the 202 rows come from the spec's judge (the regulation read in memory); they were not re-read
  for this build. The code selects by value, so it does not depend on them.

Gates (2026-12-05): `cargo test --offline --workspace` passed (542 + 207 + 31 + 16 + 3); both clippy runs with
`-D warnings` clean; `cargo build --offline --release` built; check-source exit 0, failures empty, 159 guards all
`matches`; Cargo.lock unchanged.

### Review fixes (2026-12-05, after five reviewer findings; still NOT run in a game)

Each finding was checked in the code first; all five were real.
- **The restore line accounts for every kept row.** `rows_to_restore` now returns a `Restore` (instead of the spec's
  `(back, others)` pair) with four lists: `back` (still 0: written back), `others` (anything else: left, logged as
  before, at most 20 lines), `already` (reads the game's value again: a regulation re-apply, nothing to write) and
  `gone` (no longer found). The line is `guest_objacts: {n} rows back to the game's flags ({why})`, followed only when
  non-empty by `; {m} already read the game's value (ids ...)`, `; {k} changed by someone else (ids ...)`, `; {j} no
  longer found (ids ...)` (`restore_text`). A re-apply just before leaving no longer reads as a restore that did
  nothing. Tests: `a_row_changed_by_someone_else_is_not_restored` (now checks all four lists and the line),
  `a_reapply_before_leaving_reads_in_the_restore_line`, and the line in `leaving_the_session_puts_every_row_back`.
- **Restore is guarded by the loaded-param check alone, on purpose** (a deviation from "params-ready AND
  in-gameplay"). A session left for the title screen puts the rows back at once rather than at the next gameplay
  frame. The cause of the title-screen panic that the spec's guard is for is the SDK accessor's unwired holder
  (features/scaling.rs `param_loaded`'s own comment: `in_gameplay` is the second belt, the holder check the one that
  prevents the panic), and `param_loaded` refuses that case; the regulation stays wired after the boot load. Stamping
  still needs `in_gameplay` (through `decide`). The re-apply read, which only feeds a decision made in gameplay, now
  also runs only in gameplay (it read up to 39 rows twice a second during loads for nothing).
- **The unreadable-param window is per load, as written.** `run.unreadable` keeps the load it began in
  (`Unreadable { load, since, last }`); `retry_due` tries at once in a new load, `unreadable_after` starts the 60 s
  window again there. Before, a failure carried over from an earlier load shortened the next load's window (45 s
  unreadable, a load, then a give-up after about 15 s). Test `a_new_load_gets_its_own_retry_window`.
- **The untouched rows of the test.** `a_guest_opens_only_rows_gated_by_another_world` now carries a row with invalid
  flag 6001 (`(6100, 6001)`) and puts 16007690 on row 8100 (not one of the 201 doors; it was on door 8000), and checks
  `other_world_flag` is false for 0, 200, 202, 6001 and 16007690.
- **No OS question per new prompt (objact_watch).** The shown node went through a one-pointer `Known` link, so each new
  prompt's node asked `door_watch::readable`, which asks the OS (6 to 17 ms on the game thread) when the last second's
  answers do not cover it: a possible dropped frame at a prompt's first frame, with `objact_watch` on by default. Now
  `NodeSeen` (per load): a node accepted in this load is read with no question; else `readable_cached` (never asks the
  OS); else the OS, at most `NODE_ASKS_PER_LOAD` (4) nodes per load; beyond that a new node outside the cached answers
  reads `shown row ?` until the next load, with one line per load (`objact_watch: L{load} shown-prompt nodes: 4 OS
  checks used in this load; ...`, at most 20 per session). Static (read-only): the registration `0x140A65870` first
  looks the source up in the manager's lists at `+0x8/+0x10/+0x18` and reuses that node, allocating a 0x78-byte node
  only when none matches; the update `0x140A65F70` moves nodes between those lists and frees none, so a load sees few
  distinct nodes. The manager itself keeps its once-per-load-and-pointer check. Test
  `a_shown_node_asks_the_os_at_most_once_per_load`.
- Left open: whether 4 questions per load are enough to name the Chapel door's prompt in the one-run proof (if the
  line reads `shown row ?` there, the budget line says so; the cached answers often cover a heap run asked shortly
  before).

Gates after the review fixes: see PORT item 102 and the report of this step.
