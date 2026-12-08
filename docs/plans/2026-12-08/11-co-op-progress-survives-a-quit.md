# 11 - Co-op progress written into the guest's own save survives a quit

Date: 2026-12-08 (plan; decision 2's re-apply narrowed after the plan check). Game: ELDEN RING 2.7.2.0. Paths relative to the repo root. Nothing built or run. Evidence
labels as in 01. Logs and clock as in 01.

Source: sweep B (B3, high). Related to report 1: the lost writes are why the guest, after restarting, replayed the
Scion's scripted loss alone.

## Goal

- A flag the mod writes into the guest's own world from co-op (story, boss, grace) is on disk within seconds, or is
  re-applied at the guest's next load, whatever ends the game (a quit, a crash, a stall).

## What is true today

- Live: G2 at 08:00:00 "8 of 18 flags written from co-op in run 1796716410-10848 still read as written (missing [9910,
  530, 532, 10010500, 10010030, 1735, 18008542, 1041350700, 18000542, 9800])". G1 last saved at 07:56:32.96; the co-op
  writes came at 07:56:58-07:57:26; the guest sat dead (report 1) and quit at 07:59:11 with no save.
- In G2 the guest loaded at home with HP 0, died again in the scripted-loss map at 08:00:08 and replayed the Scion's
  scripted loss alone (event 18000020 at 08:00:17).
- Static (our code): `flag_sync::home_write` writes the own-world flag through the game's own setter while in another's
  world; nothing asks for a save afterwards. Pickups do (`solo_feel`'s save request, `pickup_saves`), but only at home: in
  another's world it logs "no save (in another's world; its own save keeps its own pickups)". The first-load check that
  found the missing flags is log only.

## Decisions

1. **Ask the game to save after co-op writes,** debounced 2 s after the last write, through the same save request the
   pickups use (skipping the 60 s limit), if research shows a save requested in another's world writes the own-world
   flags.
2. **A pending file as the net:** every home write is also appended to `pending-home-flags.txt` (the mod's own file
   beside the logs, keyed per character, like `pending-melina.txt`) as (flag, value, write time, run, sequence).
   - A line is dropped once a save after it is confirmed (the save's own completion, research 2): it is on disk.
   - A line is dropped when the same flag is seen changed after it by anything but our own re-apply (the flag setter
     hook flag_sync already has: the player's own later progress, a script, the game's reset): the player's newer state
     wins. Because a crash can follow, the drop is written to the file at once (a "superseded" line; the file is an
     append-only journal, compacted at each first load).
   - At the first load of a new run only the lines still standing are re-applied: written after the last confirmed save
     and with no change of their flag seen since; each is written through `home_write`'s setter (at home, the plain
     setter) only if the flag does not already read as the line's value, and logged. So a pending line can never set
     again a flag the player's own later progress turned off (plan check concern 10).
3. No player-visible text.

## Research before code (read-only, results go in PORT item 153)

1. Whether the game's save request (`SAVE_REQUEST_OFFSET`, `bool(u8 respect_interval)`) in world type != 0 writes the
   own-world flag buffer to the save (vanilla co-op phantoms keep their own progress: inferred yes for flags a phantom's
   own scripts set).
   - Yes: decision 1. No (or unsafe in another's world): decision 1 is not built; decision 2 alone (the flags come back
     at the next load).
2. A completion signal for a save (GameMan +0xb72 request byte returning to 0, or the save's own finish function).
   Fallback: a line is removed when the first-load check of a later run reads it as written.
3. The first-load point of a new run (the existing check's place in `flag_sync`) is early enough that a re-applied story
   flag (for example 18000542) changes what that load's scripts do. If not, the re-apply runs at the earliest flag-ready
   point and the line says which.

## Changes

### `crates/unseamless-coop/src/flag_sync.rs`

- `home_write`: on success, record (flag, on, time, run, sequence) in the pending file and arm the debounced save
  (decision 1).
- The flag setter hook: a change of a pending flag not made by our re-apply writes a "superseded" line (decision 2).
- The save completion (research 2): a "saved up to sequence N" line.
- The first-load check: compact the journal, re-apply the standing lines (decision 2) and log each.

### `crates/unseamless-coop/src/solo_feel.rs`

- The save request becomes `pub(crate) fn request_save(why)`; the "in another's world" refusal stays for pickups and is
  lifted for co-op writes only when research 1 says yes.

### `crates/unseamless-core/src/home_flags.rs` (new, pure)

```rust
pub fn encode(line: &PendingFlag) -> String; pub fn decode(s: &str) -> Option<PendingFlag>
pub fn save_due(last_write: Duration, now: Duration) -> bool         // 2 s debounce
pub fn to_reapply(pending: &[PendingFlag], last_saved_seq: Option<u64>, superseded: &[(u32, u64)],
                  reads: &dyn Fn(u32) -> Option<bool>) -> Vec<PendingFlag>   // newer than the save, not superseded, differs
pub fn compact(journal: &[Line]) -> Vec<Line>                 // drops saved and superseded lines
```

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `CoopWriteSaves` (206); `LIVE_ON` `true`; stamp `"[defaults 2026-12-08j]"`.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `coop_write_saves` | 206 | on | behaviour | no save request and no pending file (build 24); the first-load check still logs |

Stamp `[defaults 2026-12-08j]`.

## Log lines

- `flag_sync: co-op writes saved ({n} flags since {t} s; answer {a}, request byte {b} -> {c})`.
- `flag_sync: first load of a new run - {k} of {m} co-op flags re-applied ({list}), {j} already written, {s} saved, {p}
  superseded by later progress ({list})`; `flag_sync: pending flag {F} superseded ({value} by {who})` (cap 20 a session).
- `flag_sync: pending home flags file {written|unreadable ({why})}` once a session.

## Failure paths (what the player sees)

- The save request is refused: the pending file still brings the flags back at the next load.
- The file cannot be written: build 24 behaviour, logged.

## Tests

`unseamless_core::home_flags::tests`: `line_round_trip`, `save_debounced_2_s`, `only_missing_flags_are_reapplied`,
`a_line_older_than_the_last_save_is_not_reapplied`, `a_flag_changed_since_by_own_progress_is_not_reapplied`,
`compact_drops_saved_and_superseded_lines`.
`solo_rules::live_default_tests`: 206 on, stamp `[defaults 2026-12-08j]`, end pinned at 206.

## Proof from normal play (no test sheet)

Any co-op story or boss flag written on the guest: "co-op writes saved" within about 2 s. The guest's next game start:
"0 re-applied" (saved) or a list of re-applied flags; no replayed story event.

## Still unknown

- Whether vanilla saves a phantom's own-world flags while in another's world (research 1).

## Implementation notes

Built 2026-12-08 in the spec's parallel copy (NOT run in game); PORT item 153 holds the research answers.

- Research 1 answered yes (static: the request reads no world type; live: ten game saves in world 1 on guests, and G1's
  07:56:32.96 save in world 1 kept every non-temp flag written before it), so decision 1 is built; research 2 found
  the save state word `GameMan+0xB80` (1 while the queued write runs, 0 when it ended); research 3: the existing check
  point (the group rebuild hook in the home load) is before the map's scripts. No fallback was needed.
- Switch: in this copy index 185 and stamp `[defaults 2026-12-08a]` (the merge gives 206 and `j`); the end and stamp
  pins moved from `crit_every_enemy`'s test to `coop_write_saves_sits_after_mirror_cheap_reads`.
- The journal code is a new submodule `crates/unseamless-coop/src/flag_sync/home_pending.rs` (fewer merge conflicts
  in `flag_sync.rs`, which only gains one call in `home_write`, the setter hook, `tick` and the two first-load points).
- The debounce also has a 10 s cap from the first unsaved write (`home_flags::SAVE_MAX_WAIT`), so a long burst of
  writes cannot postpone the save forever; `save_due` takes the times since the first write, the last write
  and our last request (review fix: requests 30 s apart) instead of (last, now).
- The sequence is one counter for the whole file (not per run), so "saved up to N" and "superseded at N" compare with
  any run's lines; a superseded mark drops only the writes of its flag older than it.
- A change counts as superseding only in the own world (world type 0), where every setter write lands in the own
  save; in another's world the own world changes only through `home_write` (a newer line). Only a change to the other
  state counts (a write of the same value is not a change).
- The re-apply uses the plain setter with its 5th argument 0 (`set_flag_quiet`): nothing is queued for the network at
  the load. Unreadable flags are not written; their lines wait for a later load. The proof check (log only) runs first,
  so it still reports the save as loaded.
- A save that queued but whose write ended with an error cannot be told from a success from outside (the game shows
  its own save error); the proof check still names a flag missing afterwards. A save never seen writing within 10 s
  (or still writing after 60 s) leaves the lines standing.
- The file is compacted at each first load, written through a temporary file renamed over it.

### Review fixes (2026-12-08, after the implementer's pass; built, NOT run in game)

Four review findings were checked against the code; three were real and are fixed. The fourth (the save rate) was
partly real and is fixed too. Unit tests: `home_flags::tests` now has 8 (the six named above, all updated, plus
`another_character_with_the_same_name_gets_nothing` and `a_line_kept_unread_stays_after_a_later_save`).

- **A name is not a character (two findings, real).** The journal was keyed by the name alone. So a first load could
  re-apply, and then save, boss and story flags into any character with that name: another slot, a character made
  again in the slot, or another Steam account sharing the install. That is the failure PORT item 89 retired the old
  queue for. A same-named character's save mark also covered the other one's lines.
  - Every line now carries an owner: the save slot (`GameMan+0xAC0`, the field the save request itself checks), the
    starting class (PlayerGameData `archetype`, fixed per character), a play time, and the name.
  - `home_flags::is_same_character`: the loaded character owns a line only if slot, class and name match and it has
    played at least as long as the character had when the line's run began (less 60 s of slack, `PLAY_SLACK_MS`).
    Any later save of that character has played at least that long.
  - Marks carry the play time when they were made and cover only that character's lines.
  - Another character's lines are neither written nor dropped. The first-load line counts them and prints the loaded
    character's slot, class and hours, never its name.
  - A write with no first load seen in its run carries the play time at the write. A crash-reload of an older save then
    keeps the line waiting instead of risking another character.
- **Kept lines were dropped by the next save (real).** Lines kept at a first load (unreadable, or the re-apply did not
  read back) stood with their old sequence numbers. The next confirmed save's `k` mark covered them, so the following
  load dropped them, although that save could not hold them.
  - They now stand as waiting: a save mark never removes them from memory.
  - When a mark would cover them, they are written again with new sequence numbers (`home_flags::carried`) ahead of the
    mark, in the same append.
  - A save with only waiting lines standing is not watched.
- **Save rate (partly real).** The game's own 60 s limit is skipped, so a host opening chests every few seconds would
  make the guest save every few seconds. Our requests now stay at least 30 s apart (`home_flags::SAVE_MIN_GAP`, in
  `save_due`); the journal covers a quit in between. The "save finished" line also gives the time from the save entry
  to flag_sync's next tick, an upper bound on the frame that built the slot. That is how normal play shows whether our
  saves hitch. The finding's other idea, an immediate save only for story and boss classes, was not adopted: with the
  journal, every class is covered within 30 s.

Still open, and needing a live run:
- whether the play time and slot are the loaded save's at the group-rebuild point. If they are not, the character's
  own lines show up as "another character" in the first-load line and wait; they are never written wrongly;
- whether our saves hitch.

## Build 25 merge

- Build 25 merge (2026-12-08): final switch 206 `coop_write_saves` (one above the plan's first table), stamp
  `[defaults 2026-12-08j]`, PORT item 153. No combination failure.
