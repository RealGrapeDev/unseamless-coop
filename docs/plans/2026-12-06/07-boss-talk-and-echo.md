# 07 - Margit's lines: boss battle talk stays in each game, and shared lines never echo or replay

Date: 2026-12-06. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: as in 01. Clock: the guest reads 13.2-13.3 s ahead, from flag 10002703 crossing in both directions (H
40912/40916, G 43221/43226).

Source: the Margit judge (two investigators, one judge; static read-only of the talk update) and the sweep's points 3
and 9.

Owner:
- "Margit bossfight had some issues, the host experienced margit repeating his second phase transition voiceline over
  and over again, the guest did not experience this, but once the guest heard it once, it fixed it for the host."
- "When the Host died, margit spoke his dialogue to like the bossfight was over, margit spoke it again when the guest
  died as well."

## Goal

- A boss's battle lines (phase change, kill line) play once in each game, from that game's own copy of the boss's talk
  script, as in vanilla co-op. They are never reported to or played from the other game.
- No shared talk line ever bounces between the games or plays again after it ended (this also stops Kale's repeated
  lines).
- While another player still fights, the dying player's own boss kill line is quiet (owner decision 1).

## What is true today

Settled (high confidence; both investigators agree)
- Margit's lines come from his talk script (ESD 204101000, block 0xa000000); each game runs its own copy. Phase 2:
  each game's own event script set 10002852 and 10002861; 16 ms later each game's own talk script set its "heard"
  flag 10002703 by Talk (H 40910-40912, G 43219-43222). So both games played 20480000 themselves, about 66 ms apart.
  The kill line 20480100 plays only in the game whose own player reached 0 HP.
- `talk_sync.rs` forwards both kinds of line as if they were a conversation only one game runs. Four faults:
  1. **Echo.** When a report arrives for a talk this game is already playing, the entry is marked ended and the
     listened branch always runs `state.own.remove(&key)` (about line 402). On the next update the talker path (about
     406-413) reports the line again, so reports ping-pong while both copies play. Side channel 0x55 per 2 s: the host
     sent 18, then 30/49/68/81/86/93/68, then 18 again; the guest's mirror 44 up to 90. Each report goes out 5 times
     (`peer.rs` `PROGRESS_RESENDS` 4; the receiver drops repeats by sequence). The END is sent only from (false,
     Some), so it is lost whenever a game's copy ends in a frame whose own record an echo has just cleared.
  2. **Endless replay.** A listener that started a talk starts it again whenever the talk is not playing and no END
     came; `listen_due` (about line 130) only spaces restarts 0.5 s apart. A late echo reached the host just after its
     own copy ended: start at 33:55.29 (H 41053), restarts at 34:01.81, 08.33, 14.85, 21.35, 6.52 s apart (line 1's
     length). The guest's END never arrived.
  3. **Leak when the entry expires.** `REMOTE_STALE` (30 s, about line 53; retained at about 392) dropped the entry at
     about 34:25.29 while the 5th replay still played. The talker path then reported it as the host's own line, and the
     guest started it at G 34:38.630 (= host 34:25.4, G 43571). That is the owner's "once the guest heard it once, it
     fixed it for the host": the stale drop ended the loop and caused that echo.
  4. **Death lines.** Nothing keeps a boss's battle talk local. The living guest heard the host's kill line 0.1 s
     after the host reached 0 HP (H 41322, G 43606); the dead host heard the guest's (G 43790, H 41420). Neither the
     death hold (2.87 s after 0 HP) nor flag_sync (10002703 "already on" on each side) played a part.
- The same restart fault repeated Kale's lines: 32000500 twice 0.52 s apart; 32080300 at H 37970, 38163, 38211, 38218
  and 38221. `talk_once` (build 21) only covers 0.5 s (H 38212).
- Static: TalkScript::Update `0x140EA2B10` loads the script's +0x28 (the talk instance) into rcx and calls
  `0x140E9BEB0` at `0x140EA2BDE`, which jumps to `0x140E9CDB0`; that passes WorldChrMan (`0x143D6D018`) and the
  instance's +0x40 to the handle lookup `0x140508CD0`. So **talk instance +0x40 is the owner's handle**.
  `horse_watch::chr_by_handle`, which boss_rules uses for the bar slots, calls the same lookup, so handles compare
  directly.
- solo_rules patches talk env 52 and env 235 to 0 globally (install items 2 and 15), and env 19 for a guest; whether
  Margit's script asks any of them is unknown (the talk question log was capped before the fight on both games).
- `FIGHT_BOSSES` (boss_rules, about line 254) is never cleared at the fight-on edge, only overwritten while a bar
  counts, so it needs a time bound.

Sweep point 9 (low): the only two long frames outside loads coincide with a relayed talk start: 330 ms at H:37658-
37660 (talk 32080000, ESD 320006000) and 128 ms at G:18848/18851. Unknown whether ours or the game's voice load.

## Decisions

From the judge's design, kept
- **Refactor first**: the per-update decision becomes a pure `step(&mut State, Update, Inputs, now) -> Actions`;
  `on_update` only reads game memory and carries out the actions with the existing byte-checked start/end calls.
- **A: boss battle talk stays in each game** (`boss_talk_local`). A talk is "boss" when its owner handle (+0x40) is in
  a current boss bar slot, or in `FIGHT_BOSSES` while `LAST_FIGHT` is within `BOSS_TALK_WINDOW` (10 s; owner
  decision 3). Classified once when a (key, base) starts and kept for that talk's life. An unreadable owner = not boss
  (B and C still stop the echo and replay).
- **B: no echo** and **C: one play per line** (`talk_no_echo`).
- **D: the dying player's own kill line is quiet while a partner fights** (`boss_death_line_quiet`, default ON, owner
  decision 1). In a wipe the last death keeps its line, heard only in that player's game. In vanilla co-op the host's
  death ends the fight, so the line was never wrong there; in this mod the fight goes on.
- Owner decision 2: a dead spectator outside the boss's talk distance does not hear its battle lines (vanilla: each
  game runs the boss's talk itself). Accepted.

Added by this plan
- The probes have their own switch `talk_watch`, and carry the sweep's point 9 timing line.

## Changes

### `crates/unseamless-coop/src/talk_sync.rs`

- Pure core of the module (kept in this file, or moved to `unseamless-core/src/talk.rs` if it needs no game types):
  `step(&mut State, Update { key, ti, active, base, line, owner }, Inputs { down, other_alive, boss, now_ms }) ->
  Actions { report, start, end, skip_line, log }`.
- Entry states: `none`, `both`, `started`, `seen_playing`, `done`.
- A (`boss_talk_local`): talker: never report a boss talk's lines or END; listener: ignore any report whose NPC here is
  boss talk. One log line per (key, base) with the owner and the bar handles.
- B (`talk_no_echo`):
  - a received report removes the own record only if this game started that listened talk;
  - when both games play the talk, the entry is kept, marked `both`, until the talker's END, a new base, or this
    game's own copy ending; while `both`, reports are absorbed (no start, no reply), so this game's own END is always
    sent;
  - `own_played`: (key, base) -> last time active, at most 64 entries; a report of a base this game played itself
    within `OWN_RECENT` (20 s) is treated as `both` and never started. (Built after review: 20 s when the report's
    first line is past 0; 2 s (`OWN_RECENT_FIRST`) when it began at line 0, which may be the other player's new
    conversation with the same greeting; such an entry blocks talking to the NPC.)
- C (same switch):
  - a started entry becomes `seen_playing` once its talk instance is seen playing that base;
  - `seen_playing` then inactive or another base: `done`, no restart until a report of a new base;
  - a start never seen playing is retried at most 2 times, `START_TAKE` (1 s) apart, then given up with one line
    (built: the start and 2 retries, 3 starts in all);
  - when an entry expires (`REMOTE_STALE`) while its replay still plays, a `replaying` marker (key, base) stops the
    talker path from reporting it; cleared when the replay stops.
- D (`boss_death_line_quiet`): while this player is down (HP 0 or held) and another player is alive in the fight
  (`boss_rules::partner_alive`), a boss talk that starts within 3 s of this player's 0 HP is ended at once with the
  byte-checked end `0x140E9D380`, and logged; at most 3 re-ends per death. When nobody else is alive, left alone.
  (Built after review: the first boss talk that starts from 0.2 s before to 1 s after the 0 HP is this death's line
  and is ended; its restarts (same script and talk id) up to 3 s after the 0 HP are ended again, at most 3 re-ends a
  death, 4 ends in all; any other boss talk in the window plays, so a phase or death line the partner causes is
  heard.)
- `on_update` reads `owner = u64 at ti+0x40` (pointer-checked).

### `crates/unseamless-coop/src/boss_rules.rs`

- `pub(crate) fn is_fight_boss(handle: u64) -> bool`: true if the handle is in a current bar slot (CSFeMan +0x5BF0 +
  slot*0x20 + 8) or in `FIGHT_BOSSES` while `LAST_FIGHT` is within 10 s.
- `partner_alive` (about line 675) and the 0 HP time (`DEAD_AT`) become `pub(crate)` accessors.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `BossTalkLocal` (131), `TalkNoEcho` (132), `BossDeathLineQuiet` (133), `TalkWatch` (134); `LIVE_NAMES`:
  - `("boss_talk_local", "a boss's battle lines play only from each game's own copy of its talk; they are never reported to or played from the other game (talk_sync.rs)")`
  - `("talk_no_echo", "a shared talk line is played once: no report bounces back, a finished line is not started again, a line this game played itself is not started from a report (talk_sync.rs)")`
  - `("boss_death_line_quiet", "while another player still fights, the boss line that starts as this player dies is ended at once (talk_sync.rs)")`
  - `("talk_watch", "log only: every talk report sent or received with the entry's state, the boss classification, boss scripts' talk questions, the time a relayed talk start takes (talk_sync.rs, solo_rules.rs)")`
- `LIVE_ON`: four `true`. Stamp `[defaults 2026-12-06f]`.
- The talk question log (probe 3 below): for talk scripts classified as boss, each (env id, answer) once per load,
  outside the 300-line question budget, at most 100 a session.

### Probes (`talk_watch`)
1. Each talk report sent or received, and each END: kind, base, line, ESD, block, the own record's state and the
   entry's state. At most 200 per load.
2. The boss classification line: the owner handle at +0x40 and the three bar handles, plus `FIGHT_BOSSES` and the
   `LAST_FIGHT` age (proves live that +0x40 matches the bar handle).
3. Boss scripts' talk questions (env 52 / 235 / 19 answered "solo" globally could change boss lines from vanilla
   co-op; if they do, a follow-up plan scopes those answers to grace scripts only).
4. Each D mute: talk id, ms since 0 HP, whether the line restarted.
5. Sweep point 9: the time the relayed talk start call takes (`talk start took {ms} ms`), every start over 20 ms,
   at most 50 a session.

### `docs/PORT-2.7.2.0.md`

- Item 113: talk instance +0x40 = the owner's handle (the call chain above), the four faults, the end call used by D.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `boss_talk_local` | 131 | on | behaviour | boss lines are relayed like conversations (build 21) |
| `talk_no_echo` | 132 | on | behaviour | build 21's echo, restart and expiry behaviour |
| `boss_death_line_quiet` | 133 | on | behaviour | the dying player hears its own boss kill line |
| `talk_watch` | 134 | on | probe | none of the probe lines |

Stamp: `[defaults 2026-12-06f]`. With all three behaviour switches off, the module behaves as build 21
(`live_switches_off_reproduce_build_21`).

## Log lines

- `talk_sync: talk {base} of ESD {esd} block {b:#x} is the boss's (owner {h:#x}; bars {a:#x} {b:#x} {c:#x}; fight bosses {..}, last fight {s:.1} s ago) — kept in this game`
- `talk_sync: a report of talk {base} line {l} absorbed (both games play it)`
- `talk_sync: talk {base} line {l} from a report not started — this game played it {s:.1} s ago`
- `talk_sync: talk {base} line {l} never started here after 2 retries — given up` (built wording: the start and 2
  retries)
- `talk_sync: talk {base} line {l}: the talk instance it was started on is gone — taken over by talk script {s:#x}`
  (added after review)
- `talk_sync: this player's boss line {base} ended ({ms} ms after 0 HP; {n} other player(s) still fight)` (D)
- `talk_sync: {sent|received} {line|END} talk {base} line {l} ESD {esd} block {b:#x} — own {state}, entry {state}` (probe 1, capped)
- `talk_sync: boss talk question env {id} -> {answer} (ESD {esd})` (probe 3)
- `talk_sync: talk start took {ms} ms (talk {base}, ESD {esd})` (probe 5)

## Failure paths (what the player sees)

- The owner handle cannot be read: the talk is treated as a conversation; B and C still prevent any loop.
- A boss without a bar (a story NPC that turns hostile later) more than 10 s after its bar went: treated as normal
  dialogue and shared (owner decision 3).
- D ends a line in its first frame: maybe an audible blip (unknown); the probe line counts re-ends.
- An older build on the other PC: its reports are absorbed or ignored as above; its own replay loop may still run on
  that game.

## Tests

- `a_line_both_games_play_is_reported_once_and_does_not_bounce`: two States, 10-frame latency, both ENDs delivered.
- `a_late_report_of_a_line_played_here_is_not_started`.
- `a_finished_listened_line_is_not_started_again`.
- `a_start_that_never_plays_is_retried_twice`.
- `a_replay_is_not_reported_after_its_entry_expires`.
- `boss_talk_is_neither_reported_nor_played_from_a_report`.
- `a_partners_death_line_is_not_heard`.
- `the_own_death_line_is_quiet_while_a_partner_fights` and `a_wipe_keeps_the_last_death_line` (D).
- `live_switches_off_reproduce_build_21`.
- `solo_rules::live_default_tests`: the four switches at 131-134, on; stamp `[defaults 2026-12-06f]`.

## One-run proof

SEAMLESS-TEST-8, Margit (after spec 01 opens his fog):
1. The phase-2 line is heard once per game; no `playing the other player's talk 2048xxxx` line on either game.
2. 0x55 traffic stays near 18 per 2 s during the line.
3. The classification line names the bar handle (test 7: 0xa00000010000018) as the owner.
4. When one player dies while the other fights: the D line on the dying game; the survivor hears nothing of it.
5. Kale: each conversation line heard once.

Disproven by: a classification line with an owner that matches no bar handle while Margit's bar is up (then +0x40 is
not the boss for this script), or 0x55 rising again during a shared line.

## PORT item

- Item 113 (above).

## Not doing / still unknown

Not doing
- No change to the global env 52 / 235 / 19 answers before probe 3 reports.
- No change to flag_sync writing the Talk-set boss flag 10002703 into the guest's own world (G 43222). The guest's own
  Margit may skip this phase line later: a world-state item for a later plan.

Still unknown
- The exact frame in which the guest's END was lost (no line logged each report; the mechanism is certain from the
  code).
- Whether Margit's talk script asks env 52, 235 or 19 (probe 3).
- The texts of 20480000 and 20480100 (matched from the timing and the owner's words).
- Live proof that the bar handle equals the talk owner at +0x40 (probe 2).
- Whether D's end in the first frame is audible.

## Implementation notes

Built 2026-12-06 on build 21 (1a00456) plus specs 01-02's working tree (re-output/par22/margit); NOT run in any game.
Gates run in that copy: `cargo test --offline --workspace`, both clippy runs with `-D warnings`, `cargo build --offline
--release`, `node scripts/port/check-source.cjs` (exit 0, no failures), Cargo.lock unchanged.

- Research (PORT item NaN; read-only with `scripts/port/peek.cjs`, nothing written but the item): the call chain of
  "What is true today" holds on 2.7.2.0: `mov rcx, [rdi+0x28]` at `0x140EA2BCD`, the call at `0x140EA2BDE` to
  `0x140E9BEB0` (a jump to `0x140E9CDB0`), which loads WorldChrMan `0x143D6D018`, passes the address of the instance's
  +0x40 and tail-jumps to `0x140508CD0` (horse_watch's `LOOKUP_PROLOGUE`). No new hooked or called address, so no new
  `*_PROLOGUE`.
- Parallel build: the four switches sit at indices 124-127 (after `revive_players`, 128 entries), stamp
  `[defaults 2026-12-06b]`; the PORT item is numbered `NaN`, after 108. The merge assigns the final indices (131-134 in
  the batch plan), the letter (`f`) and the number (113). The switch test pins by adjacency to `revive_players`;
  spec 02's test `revive_players_sits_after_forward_priority` no longer pins the table's end and the stamp (its own
  comment asks the next switch's test to take them over).
- Deviation (shape): `step(state, &Update, Switches, now, &mut impl Env, &mut Actions)` instead of precomputed
  `Inputs { down, other_alive, boss, now_ms }`: the boss classification and this player's death are asked through a
  small `Env` trait only when needed (a talk's start, a boss talk's first 0.5 s), so no game read happens per update of
  every loaded talk script; tests use a fake `Env`. Time is an `Instant`. `receive` (the inbox) and `expire` (the 30 s
  drop and the replay marker) are separate pure functions run before `step`; `on_update` carries out the `Actions`
  after the state's lock is let go (build 21 called start/end inside it). With `talk_no_echo` off the listener is build
  21's code unchanged (`listen_old`); with all three behaviour switches off the module is build 21's
  (`live_switches_off_reproduce_build_21`). Spec 06's grace talk poll is not in this tree; it stays outside `step`.
- Deviation (shape): the entry keeps the boss classification in its own field (`boss: Option<bool>`) beside the phase
  (none / both / started / seen_playing / done); the own record became `Own { base, line, boss, reported, muted, since,
  quiet_done }`. An END is sent only for a talk whose line was reported (build 21: whenever an own record existed;
  identical with the switches off, since every own record then reported its line).
- Deviation (C): "retried at most 2 times" = the start plus 2 retries (3 starts), each 1 s after the last; the given-up
  line reads `never started here after 2 retries — given up`. Retries are made only while the instance is not busy with
  another talk (as the first start). Started / seen_playing are judged on the instance the talk was started on; a
  talker's END for a talk started on another instance of the same NPC waits for that instance's own update (otherwise
  that instance would play on and be reported as this game's own), unless that instance is gone (review fix 2 below).
  A start `talk_once` skips (another instance of the
  NPC plays it) becomes `done` under `talk_no_echo`. A `both` entry made from `own_played` (this game no longer plays it)
  is kept until the talker's END, a new base or the expiry; one made while this game plays it ends with that copy.
- Deviation (D): "down (HP 0 or held)" is boss_rules' 0 HP time (`DEAD_AT`, new accessor `dead_since`), which a held
  death always has. As built after review (fix 3 below): the first boss talk that began from 0.2 s before the 0 HP to
  1 s after it (`QUIET_EARLY`, `QUIET_FIRST`) is this death's line; its restarts up to 3 s after (`QUIET_WINDOW`) are
  ended again, at most 3 re-ends (`QUIET_REENDS_MAX`), as the spec says; looked at during the talk's first 0.2 s,
  because the talk script can react in the frame before boss_rules marks the 0 HP. A line D ends is not
  reported either (this matters only with `boss_talk_local` off). The other players are counted by a new
  `boss_rules::others_alive()` (the same test as `partner_alive`, which stays private: the line needs the count).
- Deviation (probe 3): questions come before a boss's line starts, so "talk scripts classified as boss" is decided per
  question from the asking instance's owner (`is_fight_boss`); the ESD is printed when that instance was classified the
  boss's in this load, else the line names the instance and the owner. Questions with number answers (type 1) stay
  skipped, as in build 21's question log. The call sits in solo_rules' talk question hook, the logic in
  `talk_sync::note_boss_question`.
- Addition: `talk_watch` also writes a line when D keeps a wipe's last line and when the 3-ends limit is reached; all
  talk_watch lines share the 200-a-load budget (`LoadCap`, one cap line). Classification lines: a boss's under
  `boss_talk_local` or `talk_watch`, a non-boss's only under `talk_watch` while a bar shows or a fight was within 10 s;
  once per (script, base) among the last 64, at most 100 a session. Absorbed / not started / given-up lines: at most
  200 a session; D lines at most 50.
- Addition: with `talk_watch` on and the behaviour switches off the owner is still classified (for the lines only).
- Tests: `talk_sync::echo_tests` (the spec's nine plus `the_death_line_window`, `only_the_other_players_conversation_is_
  busy`, `the_watch_lines_have_a_budget_per_load`, `boss_questions_and_instances_are_kept_per_load`,
  `the_classification_line_reads_as_specified`, `the_own_played_list_drops_the_oldest`), `boss_rules::tests::a_talk_
  owner_is_the_boss_by_its_bar_or_the_recent_fight`, `solo_rules::live_default_tests::the_boss_talk_switches_sit_after_
  revive_players`. `a_partners_death_line_is_not_heard` runs with nobody else alive on the dying game, so D keeps the
  line there and the test shows A alone keeps it from the partner.

### Review (2026-12-06)

Built in the same copy, NOT run in any game. Each finding was checked against the code first.

Fixed
1. `own_played` (B) took the other player's new conversation for a late echo (important, real): a report of a
   (script, base) this game played within 20 s became `both`, so the host neither heard the guest's greeting with Kale
   nor was blocked from talking to Kale meanwhile (build 21 did both). Build 21's late echo was line 1, just after the
   own copy ended (H 41053), and a new conversation's first report is line 0. Now the entry keeps the line of its
   first report (`first_line`): past line 0 the 20 s stays (`OWN_RECENT`); from line 0 only 2 s (`OWN_RECENT_FIRST`),
   after which the report is played here. A `both` entry this game only played lately (`both_here` false) is busy
   (`entry_busy`), since it may be the other player's real conversation; one both games play now is not. Test
   `a_new_conversation_with_the_same_greeting_is_heard`; `only_the_other_players_conversation_is_busy` updated.
2. An entry started on an instance that a reload replaced waited for it forever (minor, real): `start_ti != u.ti`
   returned "wait" in started / seen_playing / the END branch, so the conversation was not resumed, the talker's END
   not carried out, and this game's own talk with the NPC went unreported until the 30 s expiry. Now `Update` carries
   the world load (`world_load::seq`, an atomic load), the entry its start's load and the last update of its instance
   (`start_seen`, `start_load`); `start_gone`: another instance and the started one not updated for 1 s
   (`START_GONE`; loaded talk scripts update every frame), or the same address in a later load no longer playing it.
   The updating instance then takes the entry over (one `Echo` line): started / seen_playing go back to none (started
   again, as build 21 resumed after a reload), done stays done, the END is carried out there. Two scripts of one NPC
   in the same load keep build 21's rule (the started instance keeps updating). Test
   `a_talk_whose_instance_went_in_a_reload_is_taken_over`.
3. D ended any boss talk in its window (minor, real): a phase or death line the partner caused within 3 s of this
   player's 0 HP was cut in the dying player's game. Now only this death's line (the first boss talk from 0.2 s before
   to 1 s after the 0 HP; build 21 live: the partner started the kill line about 0.1 s after the host's 0 HP, latency
   included: H 41322/41345, G 43606) and its restarts (same script and talk id, up to 3 s) are ended; others play,
   with a `talk_watch` line `boss line {base} kept ({ms} ms after 0 HP; this death's line was {first})`. The look-back
   went from 0.5 s to 0.2 s (one slow frame between the talk script's reaction and the 0 HP mark), which also answers
   the spec finding on the window. Test `only_the_death_line_and_its_restarts_are_quiet`;
   `the_own_death_line_is_quiet_while_a_partner_fights` and `the_death_line_window` updated.
4. Spec wording (minor): "at most 3 re-ends per death" is now built as written (the end plus 3 re-ends, 4 in all;
   the "not ended" line says `3 restarts ended this death already`); the window is recorded in the D bullet above.
   The given-up line keeps `after 2 retries` (the start and 2 retries, 3 starts: "retried at most 2 times"); the
   spec's C bullet and Log lines now say so, and the test greps that wording.

Rejected: none.

Left open (need SEAMLESS-TEST-8 or the merge)
- Live: +0x40 = the bar handle (probe 2), the phase line once per game, D's end and whether it is audible, whether a
  reload's new talk instance is ever at the old address, whether 2 s covers a late line-0 report of a copy both games
  play (probe 1 shows the report's line and the own record).
- Merge: the final switch indices, stamp letter and PORT number; spec 06's grace talk poll stays outside `step`.

### Merge into the repo (2026-12-06)

Merged with specs 03-13 in spec order (static: built and unit-tested, NOT run in game). Final live switch indices:
`boss_talk_local` 132, `talk_no_echo` 133, `boss_death_line_quiet` 134, `talk_watch` 135; stamp letter `f` (the file
carries only the batch's last stamp, `[defaults 2026-12-06m]`, 145 entries). PORT item 113. Switch test:
`the_boss_talk_switches_sit_after_melina_share` (renamed from `..._after_revive_players`; adjacency to spec 06's
`melina_share`; its end and stamp pins removed); the table's end (145 entries) and the stamp `[defaults 2026-12-06m]`
are pinned only by spec 06's `melina_share_guest_first_sits_after_os_check_budget`. The PORT item, written as "NaN.", is
numbered 113. talk_sync.rs merged with spec 06 without a conflict (06's module text and tests come first; its grace talk
poll stays outside `step()`); boss_rules.rs merged with specs 04, 05 and 13 without a conflict.


### Build 22 review fix (2026-12-06, static, NOT run in game)

- Found: a report of a new base reset the entry (`new_talk`) while this game's copy of the old talk, started for the
  other player, still played. The talker's END for the new talk then handed that copy to the talker path as this
  game's own talk and it was reported back (an echo, or the talker hearing the line it skipped again).
- Now `receive` leaves a replay marker (key -> old base, `mark_replaying`, the same one `expire` leaves) when the entry
  of a started talk (phase started / seen playing) gets another base, so the talker path stays quiet while that copy
  plays; the marker goes when it stops. `talk_no_echo` only.
- Test `a_started_talk_left_by_a_new_talks_end_is_not_reported` (it fails without the marker: one line and one END
  reported). PORT item 113.
