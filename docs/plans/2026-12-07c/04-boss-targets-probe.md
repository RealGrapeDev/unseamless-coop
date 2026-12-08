# 04 - Who the boss is fighting: research first, then a boss that keeps fighting every living player, the guest counted in battle, and fight lines that are never cut

Date: 2026-12-07 (plan; the session ran 2026-12-08 01:40-02:26 UTC; revised 2026-12-07 from probe-only to
research-then-fix). Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root. Nothing in this spec was built or
run. Evidence labels as in 01. (The file keeps its name `04-boss-targets-probe.md`; the spec is no longer probe-only.)

Logs: H, G1, G2, G4 as in 01. Each PC's own clock.

Source: the boss_fog judge's F3 and F4 (reports 10b/10c, NOT settled, low confidence on the cause), the
godrick_cutscene judge's part 3 (report 9's stamina and targeting), sweep B finding B2 (the shared-clock event lines
ran out at H 02:21:38 / G 02:21:31, in report 10's window), owner decision 9 (README), and this revision's static leads
(read-only, listed under "What is true today").

Owner:
- "The guest walking in first started the boss fight, but it did not attack the guest. When the host died, the boss
  simply stopped moving and attacking."
- "... godrick did not interact with them and the guest had infinite stamina due to not being in combat."

This spec is research, then a fix, each with a stop rule. If a research step does not settle its fix, that fix is not
built (its switch stays in the table, reserved, gating nothing), the probes ship as written, and the reason goes in
PORT item 129. The probes ship in every case.

## Goal

- While any player lives in a boss fight, the host's boss keeps fighting: it never stays fixed on a dead, held host,
  and it does not stand idle without a target after a cutscene. A living host the boss prefers is not a defect (no
  change there).
- During the host's boss fight the guest's game counts its own player in battle, as the host's does, so the guest's
  sprint costs stamina as the host's does ("if it happens to the host, it happens to the guest").
- One normal boss fight with both players answers, from the logs alone: who the boss's AI targets each second, what the
  host's game sees for the guest's copy, whether the guest's game counts itself in battle, and what the fixes did.
- The fight lines (boss animations, boss HP, player HP) are never cut by the session cap again.

## What is true today

Targeting (live; the judge's re-check)
- Margit 1 (guest chr type 0, a copy rebuilt at H 01:56:21, no fog, first encounter): the guest took 11 hits, the host
  6. Margit 2 (type 1, the guest went first by the forged path): the guest took 11 hits. So chr type 0, a rebuilt copy
  and the guest-first path do not by themselves stop a boss targeting the guest.
- Godrick 1 (type 1, the guest warped in by its own intro, spec 02): the host at 0 HP at H 02:19:03.03; the guest took
  -268 at H 02:19:09.2 and -70 at H 02:19:10.65, then died. One earlier hit landed with the same swing as a hit on the
  host.
- Godrick 3 (type 0): the host at 0 HP at H 02:22:31.06, held from H 02:22:37; the spectate HUD shows the guest at HP
  585 (H 02:22:37), 338 (H 02:22:42: a 247 hit 6-11 s after the host's death), healed to 588 by H 02:23:02, then 588
  and stamina 96/96 in all 22 samples from H 02:23:32 to 02:25:17. Between H 02:22:47 and 02:23:27 the guest's stamina
  moved (43, 42, 76, 21, -9). The phase-2 cutscene 10000030 played on the host (its player dead and held) H
  02:23:23-02:23:27; the host skipped it. The guest killed the boss at H 02:25:19.64.
- The host's Godrick-only flags 10009201/02/04 kept toggling every 20-40 s after the host's death (H 02:22:57, 02:23:43,
  02:24:05, 02:24:30, 02:24:58) as during the live fight; their meaning is unknown (the setter event was never dumped).
- No line names a boss's AI target. The boss animation and HP lines stop at H 02:21:38 (host) and G 02:21:31 (guest):
  "net: event lines: line cap reached (600 lines)" (`motion::EVENTS_MAX`, one cap a session).
- presence-probe: every guest copy on the host was status 4 / update 4 in every fight.

Candidates for the quiet in Godrick 3, in the judge's order: (1) the boss's AI target stays on the held-dead host (a
0-HP PlayerIns that vanilla never keeps in the world), most of all after the phase-2 cutscene; (2) the cutscene's end
leaves the AI with no target; (3) the boss simply preferred the host while it lived (not a defect); (4) the guest's
copy is not a target candidate (weakened by Margit 1/2 and the hits after the host's death).

Static leads read for this revision (read-only; listings in the session scratchpad, `play10/rev24/`)
- The AI's current target is readable. EcTestChrTargetState's test (`0x14057A1C0`, the EMEVD "is X targeting Y")
  resolves the asking character by entity id (`0x1405EF480`) and calls `0x1402CA600(out, chr)`: chr vtable +0x1D0
  (the AI holder), its +0xC0 (the AI object), +0xC950 (the target system), `0x14033E830(target system)` (the current
  target object) and that object's vtable +0xE0 (the target's entity id). An entity id, not a handle: how a remote
  player's copy is named there is research R1.
- The game's own target clear and replan are EMEVD instructions with plain helpers: 2004[16] ClearCharactersAITarget
  and 2004[20] RequestCharacterAIReplan (emedf names). In the bank-2004 handler `0x140569740` (found through the bank
  dispatch `0x140569040`, whose 2005/2006/2012 entries match draw_watch's hooks), case 16 calls `0x1405E1D40` (one
  entity: `0x1405ED740` -> `0x1402CA4F0(chr)`) and then falls into case 20's call `0x1405E2A10` (one entity:
  `0x1405F5290` -> `0x1402CA830(chr)`): a clear is always followed by a replan.
  - `0x1402CA4F0(chr)`: the same AI holder chain to +0xC950, then that object's vtable +0x18; nothing else.
  - `0x1402CA830(chr)`: AI object +0xDEE8 -> `0x1402D67B0`; then, only when `0x1403F2C10(chr)` is true (the chr's
    +0x58 object's kind, vtable +0x10, equals 5), a byte at [chr+0x18]+0x1A is set. What kind 5 and that byte are is
    research R3 (most likely "controlled from another game" and a replan request for the owner; the host's own boss
    should read another kind).
- emedf also names 4[04] IfCharacterTargetedBy, 4[28] IfPlayerTargeted and 2004[02] SetCharacterTeamType.

Stamina (inferred)
- The free sprint outside battle is the exe's option PlayerNoStaminaConsume_onNonBattle (one RIP-relative reference to
  its UTF-16 string, in a region with no function-table entry; not traced further). Strings IsBattleState and
  FieldBattleState exist. The guest's game did not count itself in battle during the fight. The guest does not run
  Godrick's AI; what sets a player's battle state for an enemy another game runs is unknown. The absence of stamina
  lines is weak evidence (RegenTrace logs at most once per 10 s, only for a clean 1 s rise).

## Decisions

From the judges, kept
1. The probes ship in this build in every case; the fight lines get their own caps per fight, reset at each fight on.
2. Owner decision 9 (README), now built: while another player lives in the fight, the host's game may clear a boss's
   AI target by the game's own function when that target is the dead, held host, and may ask the boss to replan when
   it has no target. Built in this build behind `boss_retarget` only if research R1-R3 settle it (stop rule below).

Changed by this revision (the probe-only parts become research-then-fix)
3. **Fix A, the dead host as target** (`boss_retarget`, host only): in a boss fight on a host in a session, a boss
   (one of boss_rules' `FIGHT_BOSSES`) whose current target is this game's own player while that player is dead (HP 0)
   or held (`boss_rules::held()`), while another player lives in the fight, gets the game's own 2004[16] pair: the
   clear `0x1402CA4F0` and then the replan `0x1402CA830`, on that boss, in the same frame, on the game thread. Limits:
   at most once every 2 s per boss; if the boss picks the dead host again within 1 s of a clear three times in one
   death, A stops for that death with one warn (the AI's own search keeps choosing the dead player; the next plan
   decides). "Another player lives in the fight": `boss_rules::others_alive() > 0` or
   `respawn_target::living_in_fight()` (both exist).
4. **Fix B, no target** (`boss_retarget`): a boss with no target for 3 s while the fight is on, no cutscene for 1 s
   (`cutscene_watch::playing()`), and any player alive in the fight gets the game's 2004[20] replan alone
   (`0x1402CA830`). At most once every 3 s per boss, 10 times a fight. This covers the end of a phase cutscene.
5. Never: on a guest (its bosses are copies another game runs); on a target that is a living player (candidate 3 is
   the AI's own choice); on anything not in `FIGHT_BOSSES`; with any read unreadable. No target is ever written; only
   the game's clear and replan run, so the AI chooses the next target by its own rules.
6. **Fix D, the guest in battle** (`guest_in_battle`, guest only): while boss_rules' fight is on for this guest (a bar
   of this area counts) and this guest is alive in the fight's map, its own player's battle state is kept on by the
   game's own setter that marks a player in battle (research R2 names it), refreshed once a second, with the same
   value and timer the game writes; at fight off nothing is written and the game's own timer lets it lapse. Local
   player only.
7. Candidate 4 (the copy not a candidate) gets no fix: Margit 1/2 and the hits after the host's deaths show the copy is
   targeted. R4 records whether a copy is ever left out (chr type 0 after a death reload, the team type); if it is,
   the next plan.
8. Every boss and copy is resolved by handle through WorldChrMan with the entry-status check on every read; no pointer
   is kept across frames or loads (plan check concern 9, resolved), as door_watch and boss_rules do.

Stop rules
- A and B are not built if R1 gives no readable target that can be told apart as "this player / a peer copy / none",
  or if R3 finds that the clear or the replan sends anything, writes the main player, places a character, needs the
  event executor's context or a lock our frame task does not hold. A alone is not built if R1b shows the AI's target
  search keeps a dead character as a candidate (a clear would be undone in the same frame).
- D is not built if R2 finds no game setter for the battle state (only a raw field), or if any reader of that state
  does more than battle-only things the host's game also does in its fight (anything saved, sent, or a rule that would
  make the guest's game differ from the host's).
- A stopped fix: its switch stays in the table (reserved, its `LIVE_NAMES` text is `"reserved: not built in build 24
  (see PORT item 129)"`), one install line says why, and the probes ship.

## Research before code (read-only, results go in PORT item 129)

1. R1, the target: from `0x1402CA600`'s chain, the target object (`0x14033E830`) and what its vtable +0xE0 returns
   for this game's main player, for a remote player's copy and for nothing; whether the target object also holds the
   target's handle (another slot or a field), so a copy is named by handle. Read for every boss in `FIGHT_BOSSES`.
2. R1b, the search: the AI's target search (the replan `0x1402D67B0` on AI +0xDEE8 and what it schedules): whether it
   skips a character with HP 0, the death flag, the death-done latch (spec 09) or a not-targetable flag, and whether it
   walks remote PlayerIns copies.
3. R3, the two calls: `0x1402CA4F0` (the target system's vtable +0x18) and `0x1402CA830` (`0x1402D67B0`; the kind-5
   test `0x1403F2C10` and the byte [chr+0x18]+0x1A): local AI state only; no packet; no write to the main player; no
   position; callable from our frame task on the game thread (their EMEVD callers run on the event executor: check no
   executor or event context is read); the host's own boss reads a kind other than 5. Prologues for check-source.
4. R2, the battle state: the reader of PlayerNoStaminaConsume_onNonBattle (the stamina spend path), the battle-state
   field it tests, every function that sets it (being targeted by, hitting or being hit by an enemy, a timer) and every
   reader (stamina, the FieldBattleState BGM, the grace "enemies nearby" rule, item use, anything saved or sent).
5. R4, the copy: the guest copy's chr type and team type fields as the host's game holds them (ChrIns fields the SDK
   names), before and after a guest death reload.
6. R5, Godrick's 10009201/02/04: search the logged `door_watch: event N instructions` dumps of m10_00 for a 2003[66] on
   those ids; if none is logged, read the map's event script from the research folders. Written in the PORT item only
   (no hook for it).
7. Even if R1 fails, the probe lines are built with `target unknown` and the reads of R2, R4 and R5.

## Changes

### `crates/unseamless-coop/src/boss_watch.rs` (new; `mod boss_watch;` in `lib.rs`, its `tick()` appended to `features/session_actions.rs` `module_ticks` with the other watchers; it hooks nothing)

Probes (switch `boss_target_watch`)
- Host, while boss_rules' fight is on (read through boss_rules' public `fight_on()` / `fight_boss_handles()`; no
  boss_rules edit), once a second and on every target change: each boss handle in `FIGHT_BOSSES`, resolved by handle
  with the entry-status check, its animation id, HP/max, its target named `this player | peer copy {tag} | none |
  other | unknown`, the target's HP, and whether the target is dead or held.
- At the host's own death (own HP reaching 0 in a fight): the same line at 0 HP, +1 s, +6 s, +10 s, and at every
  cutscene end during the fight.
- Per guest copy at fight on and every 5 s: chr type, team type, HP, made by join or rebuild, entry status / update.
- While the fight is on: the boss's own world flags named by R5 (10009201/02/04 at Godrick) read once a second, one line
  per change.
- Guest, at every load and at each fight on: its own chr type and team type; while the fight is on, its battle state
  on change (R2) and one stamina line per 5 s of sprinting: stamina spent per second over the sprint, with the battle
  state.

Fixes A and B (switch `boss_retarget`, host only; built only past the stop rules)
- In the same once-a-frame pass (no extra walk): the decision from `unseamless_core::boss_target` (below); on "clear":
  `0x1402CA4F0(boss)` then `0x1402CA830(boss)`; on "replan": `0x1402CA830(boss)`. Both byte-checked at install (R3's
  prologues); a mismatch leaves the fix off with one warn. The boss pointer comes from the handle lookup of this frame
  and is dropped after the call.
- The result is read back 1 s later (one line: the new target).

Fix D (switch `guest_in_battle`, guest only; built only past its stop rule)
- Once a second while the conditions of decision 6 hold: the game's own battle-state setter on this guest's main
  player (R2), byte-checked at install; one line at the first set of a fight and one at fight off.

### `crates/unseamless-core/src/boss_target.rs` (new, pure)

```rust
pub enum Target { ThisPlayer, PeerCopy, Nothing, Other, Unknown }
pub enum Act { Clear, Replan, Leave }
pub fn retarget(host: bool, in_session: bool, switch: bool, fight_on: bool, in_fight_bosses: bool, target: Target,
                this_dead_or_held: bool, other_alive_in_fight: bool, cutscene_quiet_1s: bool,
                no_target_for: Duration, since_last_act: Option<Duration>, repicks_this_death: u32,
                replans_this_fight: u32) -> Act
pub fn keep_in_battle(guest: bool, in_session: bool, switch: bool, fight_on: bool, alive: bool, in_fight_map: bool) -> bool
```

### `crates/unseamless-core/src/motion.rs`

- `EventBudget` gets per-fight caps for its kinds in a fight: `FIGHT_ANIMS_MAX` (animations, exists), new
  `FIGHT_HP_MAX` 300 (boss and player HP drops in a fight) and a per-fight total `FIGHT_LINES_MAX` 800, all reset by
  `fight_started()`; outside fights the session cap `EVENTS_MAX` stays. One cap line per fight per kind. New
  `EventKind::FightHp`.
- The combat plan (docs/plans/2026-12-07/, built after this batch in build 24) adds `EventKind::Hp` (its P6: HP lines
  with their own session allowance). When it is built on top of this: an HP line in a boss fight uses `FightHp` (this
  spec's per-fight cap), outside a fight its `Hp` allowance; one kind per line, no second fight cap.

### `crates/unseamless-coop/src/partner_motion.rs`

- `events_tick`: the own and partner HP-drop lines pass `EventKind::FightHp` while a boss fight is on (`Plain`
  otherwise). Spec 04 is the only spec of this batch that edits this function (spec 09 keeps its revived window in
  revive_players); the combat plan's spec 01 edits it after this batch (see motion.rs above).

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `BossTargetWatch` (162), `BossRetarget` (163), `GuestInBattle` (164); `LIVE_NAMES`:
  - `("boss_target_watch", "probe: who each boss targets once a second in a fight, the guest copy's type and team as the host sees it, the guest's battle state and sprint stamina; fight lines get their own caps per fight (boss_watch.rs, motion.rs)")`
  - `("boss_retarget", "on the host, a boss whose target is the dead or held host while another player lives in the fight gets the game's own target clear and replan; a boss with no target for 3 s gets the game's replan (boss_watch.rs)")`
  - `("guest_in_battle", "on a guest, during the host's boss fight its own player is kept in battle by the game's own setter, so its sprint costs stamina as the host's does (boss_watch.rs)")`
  A fix stopped by its research keeps its entry with the text `"reserved: not built in build 24 (see PORT item 129)"`.
  `LIVE_ON` three `true`; `LIVE_FILE_STAMP` -> `"[defaults 2026-12-07k]"`.

### `scripts/port/check-source.cjs`

- The prologues of `0x1402CA4F0`, `0x1402CA830`, `0x1402CA600` (the target read) and R2's setter, each only if its
  fix is built.

### `docs/PORT-2.7.2.0.md`

- Item 129: the target chain, the clear and replan helpers, the search's filter, the battle-state field and setter, the
  copy fields, the 100092xx setter (research answers), and which fixes were built or stopped (and why).

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `boss_target_watch` | 162 | on | probe | no boss_watch lines; the per-fight caps stay (they only add lines that build 23 cut) |
| `boss_retarget` | 163 | on | behaviour (research-gated) | the boss's AI is never touched (build 23); the target lines are still written |
| `guest_in_battle` | 164 | on | behaviour (research-gated) | the guest's battle state is the game's alone (build 23); the battle-state lines are still written |

Stamp: `[defaults 2026-12-07k]` (all three).

## Log lines

- `boss_watch: boss {h} anim {a} hp {n}/{m} target {this player|peer copy {tag}|none|other|unknown} (target hp {x},
  {alive|dead|held})` (host; 1 a second and on change; cap 600 a fight)
- `boss_watch: host death +{s} s: boss {h} target {..}` (0, 1, 6, 10 s and each cutscene end)
- `boss_watch: copy {tag} chr type {c} team {t} hp {x} made by {join|rebuild} status {s}/{u}` (fight on, every 5 s)
- `boss_watch: fight flag {id} {on|off}` (host, on change, cap 100 a fight)
- `boss_watch: own chr type {c} team {t} ({load|fight on})` (guest)
- `boss_watch: own battle state {a} -> {b}` (guest, in a fight)
- `boss_watch: sprint stamina: spent {x}/s over {y} s of sprinting (battle state {b})` (guest, 1 per 5 s of sprint)
- `boss_retarget: boss {h} targets this player ({dead|held}) while {peer tag|a living player} is in the fight - target
  cleared and replanned (#{n} this death)` / `boss_retarget: boss {h} without a target for {s} s - replan requested
  (#{n} this fight)` / `boss_retarget: boss {h} 1 s later: target {..}`
- warn: `boss_retarget: boss {h} chose the dead host again {ms} ms after a clear (3 of 3) - stopped for this death`
- `boss_retarget: reserved, not built ({why})` / `guest_in_battle: reserved, not built ({why})` (once at install)
- `guest_in_battle: kept in battle during the host's fight (state {a} -> {b})` (first set per fight) / `... fight off:
  left to the game's timer`
- `net: event lines: {kind} cap reached for this fight ({n} lines)` (once per fight per kind)
- Caps: boss_retarget 60 lines a fight; guest_in_battle 4 lines a fight.

## Failure paths (what the player sees)

- A research step stops a fix: that part plays as build 23 (the boss may stay idle on a dead host; the guest may sprint
  for free); the probe lines name what happened, the PORT item why.
- The AI chooses the dead host again after a clear: three tries, then the boss is left alone for that death (build 23);
  the warn line names it.
- A landmark mismatch at install: that fix is off with one warn line.
- Nothing is written when a read fails; an unreadable target logs `unknown` and nothing acts.

## Tests

`unseamless_core::boss_target::tests`
- `retarget_table` (host/guest x target this player/peer copy/none/other x this player alive/dead/held x another
  alive yes/no x cutscene quiet yes/no).
- `never_on_a_living_hosts_own_target` (the AI preferring a living host is left alone).
- `a_clear_waits_2_s_and_stops_after_three_repicks`.
- `replan_after_3_s_without_target_at_most_10_a_fight`.
- `keep_in_battle_table` (guest/host x fight on/off x alive/dead x in the fight's map or not).

`unseamless_core::motion::tests`
- `fight_lines_have_their_own_caps` (a fight's HP lines do not use the session cap; a new fight starts again).
- `the_session_cap_still_holds_outside_fights`.
- `one_cap_line_per_kind_per_fight`.

`boss_watch::tests` (pure parts): `target_naming` (this player / copy / none / other from handles),
`death_marks_at_0_1_6_10`, `nothing_kept_across_frames` (the per-frame lookup is by handle).

`solo_rules::live_default_tests`: 162-164 on, stamp `[defaults 2026-12-07k]`, end pinned at 164.

## Proof from normal play (no test sheet)

The next boss fight both players are in (Rennala, Radahn, or a field boss):
- the host's target lines show the boss switching between the host and the guest's copy while both live (or keeping
  the host: no defect);
- after a host death: a `boss_retarget ... cleared and replanned` line, then `1 s later: target peer copy`, and the
  guest reports the boss kept fighting; after a phase cutscene with no target, a `replan requested` line and a target
  within a second;
- the guest's `guest_in_battle: kept in battle` line at fight on, battle-state lines, and stamina lines showing a cost
  while sprinting;
- no event-line cap before the fight's end.
Disproven by: a target line naming the dead held host for more than 2 s while another player lives with no
`boss_retarget` line (and the switch built), or a stamina line with no cost during the fight after `kept in battle`.

## Still unknown

- Whether the owner's "did not attack the guest" while the host lived is only the AI preferring the host (the target
  lines answer it; nothing is changed there).
- The 100092xx flags' meaning (R5).
- Whether the AI's search ever leaves the guest's copy out (R4 and the lines).

## Implementation notes

Built 2026-12-07 in the parallel copy par24/boss_target_watch (built, NOT run in game; PORT item 129).

- Built: the probes (`boss_target_watch`), fixes A and B (`boss_retarget`). Stopped: fix D (R2 found no game setter
  for the player's battle state); `guest_in_battle` is reserved with the stop rule's text and one install line, and
  the sprint line reads "battle state unknown" (no battle-state line, no `kept in battle` line).
- Switch indices and stamp: 158-160 and `[defaults 2026-12-07h]` in this copy (the merge renumbers to the table's end
  and sets the merged stamp). The position test checks adjacency (`guest_in_battle_ends_the_table`); the old end test
  became `rejoin_retry_sits_after_link_lifecycle`. The `GuestInBattle` variant carries `allow(dead_code)` (nothing
  reads a reserved switch).
- `boss_target::retarget` takes a `Facts` struct instead of 13 arguments (clippy's too_many_arguments). Every act
  waits for 1 s without a cutscene, the clear (A) too, not only the replan.
- The target is read through `0x14033E830` and its accessor's class (vtable) and handle (+8), not `0x1402CA600`'s
  entity id through vtable +0xE0: the handle names a peer copy directly (R1).
- "Kind 5" is Com, this game's own AI, not a remote character: the host's own boss is kind 5 (the replan's
  [chr+0x18]+0x1A write does happen; R3 found it a local replan mark only). A character another game runs returns
  null from the AI getter and is never acted on.
- A boss is read and acted on only while its set entry points back at it with status 2 or 4 (the players' "built"
  values; the enemies' are not known): an unreadable boss gets one line a fight naming its status.
- R1b is not settled statically; A is built with the runtime guard (3 re-picks within 1 s of a clear -> left alone for
  that death, warn) and the 1 s read-back line, as the stop rule stops A only if R1b *shows* the search keeps the dead.
- `boss_watch::install(base)` is added to solo_rules' install list (the README listed none for spec 04): the
  byte checks run at install.
- The sprint stamina line runs on both roles (the host's is the baseline); a sprint is on foot (not mounted), at least
  6 m/s across the ground, frames over 0.25 s apart or over 30 m/s skipped.
- `scripts/port/check-source.cjs` needed no edit: the six `_PROLOGUE`s (whole functions) and five `*_VTABLE`
  constants are picked up by name.
- README design concern 1 (no peer-copy arm in the rule) is left as written: the AI preferring a living player is never
  touched.
- Copy tags are the player-set slot (`peer copy #i`); copy lines say `made by join|rebuild` by rebuild_players' last
  rebuild within 5 s of the copy first appearing.

Review fixes (2026-12-07, same copy; PORT item 129 "Review fixes"):

- The fight through the host's death: boss_rules drops its fight mark on the frame this player's HP reaches 0 and ticks
  before boss_watch, so the first build's host pass (death marks, fix A, fix B after a death) could never run for a dead
  or held host. `boss_watch::fight_bosses` now keeps the fight through this player's death in it (a latch stepped every
  frame, whatever the switches: on in a load, then dead or held in the same load; ended by a load, being alive with the
  fight off, or 15 min), its bosses from `boss_rules::boss_view().fight`; no boss_rules edit. partner_motion's fight
  lines use the same view (HP lines keep `FightHp` after the host's death, the boss animation lines go on).
- `Facts` carries `since_last_clear` and `since_last_replan` (each act its own limit: a fix B replan never holds back a
  clear) and `boss_alive` (a killed boss is never acted on).
- Copies are noted on the frame they appear (every host frame in a session; forgotten when they leave the player set,
  so a rebuild after a load is noted again), labelled by rebuild_players' last rebuild then; the first-seen line names
  that rebuild's age.
- Every character field is read through `patch::field` (a status-2 copy's modules included; unwired reads `hp ?`).
- `boss_target_watch`'s switch text: sprint stamina on both roles, battle state unknown (R2 stopped).
- Kept: fix A stays built. R1b is governed by its own stop clause (A is stopped only if R1b *shows* the search keeps the
  dead; the re-pick guard bounds the other case to 3 calls a death). R3's "callable from our frame task" is settled on
  the mod's frame-task contract and earlier live FrameBegin calls into the game (PORT item 129, Threading); the task
  scheduler's concurrency slots were not disassembled. "Another player lives in the fight" stays decision 3's
  `others_alive() > 0 || living_in_fight()`.

**Merged into build 24 (2026-12-07):** `boss_target_watch` 162, `boss_retarget` 163 (behaviour, built: fixes A and B,
on by default; the first merge note called it reserved, corrected by the cross review of build 24), `guest_in_battle`
164 (reserved), stamp `[defaults 2026-12-07k]`; `guest_in_battle_ends_the_table` pins adjacency to `boss_start_any_player`
and 164. `boss_watch::install` runs after `boss_start::install`. The combat batch's spec 04 added the read-only
`boss_watch::target_now(handle)` (the stored target and its target handle; no age, `Boss` keeps no read time); nothing
else here changed. Its `EventKind::FightHp` now also carries the combat probes' HP lines in a fight
(`motion::hp_kind(true)`); outside a fight they use the combat batch's `EventKind::Hp`. The table's end (184 entries)
and the final stamp `[defaults 2026-12-07u]` are pinned by the combat batch's
`parry_claim_watch_sits_after_smooth_enemy`; gates run on the merged tree (PORT item 129).

**Cross review of build 24 (2026-12-07):** the combat lines now use this spec's fight latch. claim_watch's owner line
(whether the claimed enemy is a fight boss, so whether `target_now` is asked), its record's boss order and its budget
scope, combat_watch's fight and boss handles, and enemy_sync's budget refill take the fight from
`boss_watch::fight_bosses()` instead of boss_rules' `fight_on` / `fight_boss_handles`, which go off at the host's 0 HP.
So a dead or held host's owner lines name the boss's stored target (`target_now` already answered there). Test
`claim_watch::tests::the_combat_lines_keep_the_fight_through_this_players_death` (the latch's steps stay tested by
`the_fight_outlives_this_players_death_in_it`). Log only; no outcome reads it.
