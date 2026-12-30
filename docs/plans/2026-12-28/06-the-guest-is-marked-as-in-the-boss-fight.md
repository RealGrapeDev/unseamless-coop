# 06 - The guest is marked as "in this boss fight", so Godrick sees it

Date: 2026-12-28 (plan). Labels and clocks as in 01.

Source: owner 9 "Godrick still ignored the guest."

## Goal

Every boss picks its target among all players in its room, however they got in, in both phases, also while the host is
dead.

## What is true today

- LIVE: all 179 target reads on the host during Godrick (H 23:07:44-23:10:43) say "this player", with 46 hits by the guest's
  copy. At Margit, with the same copy state and the same guest-first fog path, 175 of 263 reads name the copy.
- STATIC, the chain:
  1. The exe holds a list of 20 boss entities at `0x142A055C0` (the same at `0x142A28940`): 10000800 (Godrick), 11000800,
     11050800, 11050801, 12040800, 12050800, 13000800, 13000801, 15000800, 16000800, 16000801, 20000800, 20010800,
     20010801, 21010800, 21010801, 28000800, 2044450800, 2048440800, 2054390800. Margit (10000850) is not in it.
  2. AI set-up (`0x1402C2D80`) of a listed boss sets AI+0xD9C1: only marked visitors count.
  3. Every update of every target entry (`0x14033997E`-`0x1403399FC`) erases an entry (`0x140339F90`) that is another
     player's character (`0x140658570`) without SpEffect 4260. A hit adds the copy; the next update removes it.
  4. 4260 is given in one place (`0x14037ED9A`-`0x14037EECB`): each visitor's game gives it to its OWN player when event
     flag `(boss / 10) * 10 + 2006` is on (Godrick 10002806), and it is then sent to the others (0x26).
  5. That flag is set only by common event 9005801, instruction 16 (argument X16), after the visitor pressed the button at
     the fog (instruction 5), walked in and is inside region X8.
- STATIC + LIVE, our gap: `guest_boss_fog_first` sends the guest through the OWNER's fog script 9005800, which never sets
  X16. The guest is then inside and 9005801 waits for a press that never comes; a scene's pull-in or a warp skips it the
  same way. No log of any session holds a "...2806 on" line. The game's own path does set its flag: G 2026-12-09 01:06:23
  "10002856 on" when the guest followed the host by the button.

## Why earlier fixes missed it

"The copy is not a candidate" was ruled out with Margit, who is not in the list. `boss_retarget` clears the target and
asks the AI to choose again: the entry is erased at the next update every time. The fog work followed X12 ("someone
passed"); nobody read what 9005801 does at its end, and the list is data in the exe, not in the scripts.

## Decisions

1. **Do the skipped script step (the cause).** On a guest, per boss fog gate: set X16 once when X0 (boss dead) is off,
   X12 (started) is on, X16 is off and this player is alive, loaded, not held and inside X8 (the game's own test). This
   game only, nothing sent (9005801 itself runs with sync off). The game then does the rest: gives 4260, sends 0x26,
   starts the visitor's boss music (9005822) and passes the visitor branches of 11052830, 15002848, 16002836, 16002838
   and 21012843.
2. X16 goes off when this player dies, or is alive and loaded OUTSIDE X8 after a load. Walking in by the button sets it
   the game's way.
3. **Keep the mark true on the copies, on both games.** Once a second while a fight is on: for each living fight boss with
   AI+0xD9C1 = 1, every other player's living copy inside X8 of the gate whose X16 is that boss's flag, lacking 4260 for 1
   s, gets the game's own apply (`0x1403E8DC0`, 4260, not sent). It covers a copy rebuilt mid-fight (the rebuild
   `0x14065E2E0` restores 13 saved slots only), a lost packet and a partner on an older build. Also on the guest: Godrick
   ran on the guest's game for the first 6 s, and there the HOST's copy is the unmarked one.
4. The gates are learned from the running script, never listed: 9005801 asks "is 10000 a co-op phantom" through
   `gate_chr_type` on every game (LIVE: host condition #1017, H 22:41:32.30), and its pinned shape
   (`fog_rules::coop_fog_shape`) gives X0, X4, X8, X12, X16 per load and block.

## Changes

- `crates/unseamless-core/src/fight_mark.rs` (new, pure): `gate(words)`, `mark_flag(boss)`, `entered_step(view) ->
  Option<bool>`, `copy_due(view)`, the retry limit.
- `crates/unseamless-coop/src/fight_mark.rs` (new), called from features/session_actions.rs just before `boss_watch::tick`:
  the gates, decisions 1-3. The effect list is `[chr+0x178]+8`, id at +8, next at +0x30.
- `crates/unseamless-coop/src/solo_feel.rs`: the "9005801 params" read moves into a shared helper called on host and guest,
  before the guest-only return.
- `crates/unseamless-coop/src/solo_rules.rs`: one call in `gate_chr_type`; switches.
- `crates/unseamless-coop/src/boss_start.rs`: `in_region` pub(crate) with a memory slot for this game's own player.
- `crates/unseamless-coop/src/boss_watch.rs`: the target line's suffix.

No new hook. Bytes checked at install: `0x1402C2EA4` = `C6 87 C1 D9 00 00 01`; `0x1402C4970` = `0F B6 81 C1 D9 00 00 C3`;
`0x1403399E3` = `84 C0 74 1A 48 8B 07 BA A4 10 00 00 48 8B CF FF 50 48`; `0x14037EEC0` = `45 33 C0 BA A4 10 00 00 49 8B
CE`; `0x1403E8DC0` = `48 8B C4 48 89 58 08 48 89 70 10 57 48 81 EC C0`.

Rejected: making `0x1402C4970` answer 0 (bosses would chase a player still outside the room, and the music and visitor
branches would stay broken).

## Live switches

| name | index | default | off means |
| --- | --- | --- | --- |
| `fight_entered_step` | 247 | on | a guest let in first is never marked by its own game |
| `fight_copy_mark` | 248 | on | a copy that lost the mark stays without it |

`boss_retarget` (163) stays: with a dead host these bosses now have a legal target. Stamp
`[defaults 2026-12-28f]`.

## State, lifecycle, failure paths

- Gates dropped at each load; no pointer kept across frames. Runs only in a session.
- Wipe: the reset clears the block's temporary flags, and decision 2 clears X16 as a second guard. X16 is a digit-2 flag of
  the fight's own block, so spec 03 leaves it alone while the block is loaded.
- A leftover 4260 on the own player is harmless: only other players' characters are tested for it.
- Bytes differ: that part off, one warning. A gate or region unreadable: nothing set, asked again next tick. At most 3
  applies per copy object, then one warning.
- Guest leaves, link lost: its copy goes, nothing to undo.
- Mixed builds: a 29 host marks a 27 guest's copy (targeting fixed); a 29 guest on a 27 host marks itself and the game
  sends it (fixed too).

## Log lines

- `fight_mark: inside fight {boss} (region {r}) - entered flag {f} set`; `own effect 4260 on after {ms}`.
- `fight_mark: copy {n} marked (by us, try {k})`; the warning after 3.
- boss_watch: `... target peer copy #1 | marked players only: {yes|no}; copy #1 marked {yes|no} (by the game | by us)`.

## Tests

`fight_mark::tests`: `the_flag_formula_gives_the_exes_flags` (all 20), `the_gate_words_come_from_the_pinned_shape`,
`set_once_inside_a_started_fight`, `cleared_on_death_and_outside_after_a_load`, `a_copy_is_marked_after_a_second_and_at_most_
three_times`, `only_a_marked_only_boss_needs_it`.

## Research before code (PORT item 191)

- R1: that a quiet set of X16 does not enter the shared-flag list (harmless if it does: its readers test for a visitor
  first).
- R2: `apply_speffect` on a remote copy with "do not send" applies at once (`0x1403E8E70` read statically). Fallback: the
  copy's owner is on our build: ask it to re-send its own effect by re-applying on its side (decision 1 again).

## Still unknown

- That a marked copy makes Godrick switch as Margit does: everything points to it, one fight proves it. If "marked yes"
  and still never named, something else is wrong.

## Implementation notes

Built 2026-12-28 (PORT item 191). Nothing has run in the game.

- **R1.** The quiet set stays off the game's own list. But the flag did travel, through our flag_sync: 10002856 set by the
  button on 2026-12-09 reached the host as a map block flag and the guest's own save. It is each game's own now: the flags of the
  gates learned in a session are not sent, not taken, not mirrored, not written home. A networked set by a script (19002810)
  stays as it is.
- **R2.** Yes: with "do not send" `0x1403E8E70` goes straight to the insert for any character and skips the packet. No fallback.
- **X8 is a strip, not the room.** The map files of all 128 gates: 1 to 7 m deep, just inside the fog, the boss 28 to 105 m
  further in. "A copy inside X8 lacking 4260 for 1 s" would never have been true in a fight, and a guest let in by a scene is not
  in X8 either. So decisions 1 to 3 ask "in this fight" (`fight_mark::Presence`): in the strip in the 10 s before the start or
  since, or for 1 s past the fog and near the boss (40 m across, 10 m of height); over when the player is seen outside the fog
  (15 m), dies, or its copy is gone for 5 s. Copies are followed by Steam id, so a copy built again keeps its place.
- **Decision 2.** "After a load" is: the flag was on for a gate of the load before and is still on. A restart of the fight with
  no load (X12 off again, boss not beaten) counts the same. A flag the game's own script set is not taken away otherwise.
- **Decision 1** sets the flag at most three times a stay (something may end it again), and only while it reads off.
- **Bosses** are found by entity id: X0's own number, and those of the exe's list (read from the exe at `0x142A28940` through the
  giver's own `lea`, checked) that ask for this gate's flag: the second phases 11050801, 13000801, 16000801, 20010801, 21010801.
- **Changed names.** `copy_due` takes `needed` (such a boss runs here, alive, and the copy is in its fight). Copies are named by
  their peer tag in our lines, by `#index` in boss_watch's. `in_region`'s slot for the own player is `boss_start::OWN`.
- **Bytes.** Checked as in the spec, plus the giver's list load `0x14037EE21`. A difference at the giver only warns: the flag is
  set all the same (music, script branches), and the copies' part does not need it.
- **Tests.** The six of the spec and four more: the strip, a start further in, past the fog beside the boss, second phases.

### Review (2026-12-28)

- `Presence` also answers the boss starts of spec 04 (`in_fight`), so a host follows its guests' copies with 248 off as well.
