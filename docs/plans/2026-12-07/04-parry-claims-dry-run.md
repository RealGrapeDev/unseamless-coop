# 04 - Parry Claim Logging: Every Claim Sent, Received, Applied or Refused, on Both Games (Log Only)

Date: 2026-12-07. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence labels as in 01.

**Renamed in purpose** (the file name is kept from the dry-run draft so the links stay): this spec is no longer a dry
run and no longer a gate (owner ruling 5). Its window, its "stamped" and "on arrival" verdicts, `TooOld`, the lead as
a verdict, the look-back and the owner decisions that depended on them are gone. What stays is logging: each claim
sent, received, applied or refused with the state reason, the lead (a number in a line, never a decision), whether the
owner's own game also parried it, and the parrier's copy around it, under the probe switch `parry_claim_watch`.

Source: the combat judge (B's detect half: the parrier logs "parried a copy", the owner logs what happened to its real
enemy), this plan's delay budget, and the owner's rulings.

Owner (ruling 5, in the README's words): "Spec 04's dry run is no longer a gate: fold what is still useful into
logging (each claim: sent, received, applied or refused with the state reason, the lead, and whether the host's own
game also parried it) under the probe switch".

## Goal

- Both logs carry, on the shared clock, every parry claim: the parrier's send, the owner's receipt, the owner's
  outcome (spec 05's `applied`, `already staggered` or refusal with its state reason), and the answer back on the
  parrier.
- For each claim, logged numbers only: the **lead** (how far behind the parrier's view of the swing was: the claim's
  T minus the time the owner's real enemy was at the same point of the same animation), whether the owner's own game
  also parried that swing (and when), the hits that enemy landed on the owner's game since its animation began, and
  the parrier's copy's animations around the claim (a hitch, README D4).
- When spec 05's fast claim is not in use with a peer (05 stopped at its research, rolled back by a patch, or the
  peer offers claim logging only), the parrier sends a **side-channel claim word** instead (log only), and the owner
  logs what spec 05's state checks **would** have done with it. Nothing in any fight changes through this spec.

## What Is True Today

- Every game runs the parry test on its own copies, and nothing tells another game about a parry (static, verified by
  the judge; 01's "What Is True Today").
- The parry window is an animation (TAE) event, so how late the parrier's view is depends on how late a swing starts
  on its copy: about 65-100 ms after the owner (inferred, medium), and a claim sent at once arrives about one way
  later (74 ms median guest to host, live). The lead is expected around 65-150 ms (inferred); the logs measure it.
- Our side channel (`progress::report`) reaches the partner in about 100-200 ms and resends 4 times (static, coop.rs):
  fine for a log-only word, since every word carries its own shared-clock time.
- Build 22's shared clock (B2): the host's clock; a guest's own plus its best offset; error a few ms typically, at
  most about half the leg asymmetry (static, build 22 spec 04).

## Decisions

- **One claim, two carriers.** With spec 05 in use with that peer (both hellos offer `PARRY_APPLY`), the fast claim is
  the claim; this spec logs it on both sides and sends no side-channel claim word. Otherwise, with the peer's hello
  offering `CLAIM_LOG`, the parrier sends the side-channel claim word (`KIND_PARRY_CLAIM`, 49) with the same values;
  the owner runs spec 05's `state_check` on it as a **would**, applies nothing, and logs `would apply` or `would
  refuse ({reason})`. If spec 05 stopped at its research, `state_check` still exists in the pure crate (its reads that
  research could not settle are logged as `unknown`).
- **The answer word** (`KIND_PARRY_ANSWER`, 50, side channel): the owner's outcome and logged numbers for each seq
  (applied, already staggered, refused with the reason, or would), so the parrier's log carries it. Log only: nothing
  acts on it.
- **The owner's record, for the lead only.** For the fight's bosses and the combat-set enemies this game runs (at most
  16, research 3), one entry a frame for two seconds: shared ms, animation id, time into it, `parryable`, the latch.
  The lead = T minus the entry where the real enemy was in the claim's animation at the claim's time into it (nearest
  entry, within one frame); `lead unknown` when no entry matches (another animation, or older than two seconds). **No
  outcome depends on it** (ruling 5).
- **The owner's own parry**: this game's own parries of that enemy (01's P1 with the parried run here) kept two
  seconds per handle; the claim line says `own parry none` or its time against T.
- **The boss's target at arrival** (the fix batch's spec 04, report 10): for a fight boss, the claim line names the
  boss's AI target as fix 04's `boss_watch` last read it (once a second), through a read-only
  `boss_watch::target_now(handle)` this spec adds to fix 04's file: it returns the value `boss_watch`'s own read
  stored, with its age; no new read of the AI chain, no call, no change to `boss_watch`'s functions. `not read` for a
  field enemy, with `boss_target_watch` off, or when fix 04's research left the target `unknown`. Log only: no outcome
  depends on it (a claim needs no target; README "Fitting After the Fix Batch").
- **Hits since the animation began**: the hits that enemy landed on this game (01's P2, the enemy as attacker, any
  victim) since its current animation began, counted with their victims (own player, spirit, summon): the "both
  stand" cases of ruling 2.
- **The parrier's copy around a claim**: the parrier's game keeps its copy's animation changes for 500 ms and logs
  them with the next 500 ms after each claim (one line), so a hitch shows (the copy snapping back into the swing, then
  restarting the stagger when the owner's start arrives).
- **Ripostes after a claim**: a throw start (0x12) the parrier sends within 3 s after its claim, and on the owner the
  0x12 read and the enemy's next animation, one line each (from P3 and P4; logging for ruling 6's later build). Two
  numbers on each (spec 05 research 5b): on the owner, the 0x12's **lead against the stagger's age** (how far into
  its parried stagger the owner's real enemy was when the 0x12 was read, against how far into its stagger the
  parrier's copy was when the riposte was pressed: positive = the riposte arrived early for the owner's stagger), and
  on the parrier, the riposte press's time into its copy's stagger and whether that stagger was restarted by the
  owner's start before the press (README D4). Whether the owner's enemy was then thrown (its next animation).
- **Lost claims**: the parrier logs `no answer in 3 s`; the owner counts fast-claim repeats per seq (spec 05). The
  two logs' seq numbers give the loss.
- **Symmetric**: any game that parries a copy it does not run logs its claim; any game that receives one logs it for
  enemies it runs (the host for almost all; a guest for field enemies its game runs). The main player only as parrier.
- Lines at most 4 a second and 300 a scope (a boss fight, else a load; spec 01's `LineBudget`, the fix batch's spec 11
  rule) per game for claims, the same for answers, with spec 01's session safety cap.

## Research Before Code (read-only; PORT item 140)

1. **The owner's record.** `CSChrActionFlagModule::action_modifiers_flags` (`parryable`, bit 10) and the latch (01's
   research 10) read per frame; the animation id and time from the time-act module as B3 reads them. Whether
   `parryable` is set for the whole window by the TAE event (not one frame) on enemies (logged per entry either way).
2. **The same animation on both games.** Whether a copy's animation id equals the owner's for the same swing (01's P4
   shows it live too). If ids differ by a known rule, the lead uses the rule; if not, the lead matches by time only
   and the line says so.
3. **Candidates.** A cheap way to list the active non-player characters this game runs within 20 m of any player (the
   character sets as `before_omission` walks the player set; at most every 0.5 s), so a swing's start is in the record.
4. **Kinds 49 and 50** still free when built (take the next free ones if not; the README lists them). The fix batch
   takes 51-61 only and reserves 48-50 for this plan.

## Changes

### `crates/unseamless-core/src/combat.rs`

Build order: this spec is built before spec 05 but uses its claim values and state checks. So this spec writes the pure
parts of spec 05's `combat.rs` block that it needs, exactly as spec 05 lists them: `FastClaim`, `EnemyState`, `Refuse`
and `state_check` (pure, no game call; they exist whether or not spec 05's research lets its apply be built, which is
what "state_check still exists in the pure crate" above relies on). Spec 05 then adds only `FastAck`, `Fast`,
`fast_bytes` / `parse_fast`, `Resend` and `SeenClaims`, and uses these four.

```rust
pub const RING_MS: u64 = 2000;  pub const CLAIM_LINES_PER_SECOND: u32 = 4;  pub const CLAIM_LINES_MAX: u32 = 300;
/// The side-channel claim word (the fast claim's values): text, round trip, junk refused.
pub fn claim_text(c: &FastClaim) -> String;  pub fn parse_claim(who: &str) -> Option<FastClaim>
/// The owner's outcome for one claim, for the answer word and the lines.
pub enum Outcome { Applied, AlreadyStaggered, Refused(Refuse), WouldApply, WouldRefuse(Refuse) }
pub fn answer_text(seq: u32, o: &Outcome, lead_ms: Option<u64>) -> String;  pub fn parse_answer(..)
/// One enemy's last two seconds, one entry a frame (shared ms, anim, ms into it, parryable, latched), plus the hits it
/// landed (time, victim kind). For the lead and the counts only.
pub struct Ring { .. }  // push(..); hit(at_ms, victim); lead(anim, into_ms, at_ms) -> Option<u64>; hits_since(..)
```

### `crates/unseamless-coop/src/combat_watch.rs` (01's file)

- **The parrier**: at a parry return site (01's P1) with the parrier = this game's main player and the parried = a
  character that is not a player and that this game does not run: the claim line (with spec 05's fast claim when in
  use, else the side-channel word to a peer offering `CLAIM_LOG`); the copy-animation line 500 ms later; the 3 s wait
  for the answer; the riposte line.
- **The owner**: the record (research 1-3), the own parries and hits per handle; on each claim (fast, from spec 05's
  queue, or a side-channel word): the outcome (spec 05's, or `state_check` as a would), the lead, the own parry, the
  hits since, one line; the answer word.

### `crates/unseamless-coop/src/boss_watch.rs` (the fix batch's spec 04 owns it)

- One read-only accessor added: `pub(crate) fn target_now(handle: u64) -> Option<(Target, Duration)>` (the target and
  the age of `boss_watch`'s last once-a-second read of that boss; `None` when it has none). Nothing else in the file
  changes.

### `crates/unseamless-coop/src/combat_caps.rs` (spec 02)

- The hello carries `CLAIM_LOG` with `parry_claim_watch` on and the hit hook in (01).

### `crates/unseamless-coop/src/flag_sync.rs` (the progress dispatch)

- Kinds 49 and 50 to `combat_watch`: arms appended after the fix batch's arms for 51-61 (and spec 02's 48), before
  the unknown-kind arm.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `ParryClaimWatch` (183); `LIVE_NAMES`: `("parry_claim_watch", "log only: every parry claim on both games
  (sent, received, applied or refused with the reason, the lead, whether the owner's own game also parried it, the
  parrier's copy around it); without parry_claims, the claim goes as a side-channel word and the owner logs what it
  would have done (combat_watch.rs)")`. `LIVE_ON`: `true`. Stamp `[defaults 2026-12-07u]`. `pub fn
  live_parry_claim_watch()`; counted by 01's at-start rule for the hit hook.

### `docs/PORT-2.7.2.0.md`

- Item 140: the words, the record, the lead, the research answers.

## Live Switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `parry_claim_watch` | 183 | on | probe | no claim lines, no side-channel claim words, no record kept; spec 05 still applies claims, logs its own lines and sends its answer word |

Stamp `[defaults 2026-12-07u]`. Nobody toggles it (ruling 1).

## Log Lines

- parrier: `combat: claim {seq} {t} ms ({clock}) - parried enemy {h:#x} (a copy) in anim {id} ({e} ms in); {fast
  claim|side-channel word} to {tag}`
- owner: `combat: claim {seq} from {tag} ({fast|word}) for enemy {h:#x} - {applied|already staggered|refused
  ({why})|would apply|would refuse ({why})}; lead {l} ms|lead unknown; anim at arrival {id} ({e} ms in); own parry
  {none|at {t2} ms ({d} ms before|after T)}; hits since its anim began {n} ({victims}); boss target {this player|peer
  copy {tag}|none|other|unknown|not read}`
- parrier: `combat: claim {seq} - copy anims around it: {id}@{-ms} ... {id}@{+ms}`
- parrier: `combat: claim {seq} - {tag} says {outcome} (lead {l} ms)` / `combat: claim {seq} - no answer from {tag} in
  3 s`
- both: `combat: claim {seq} riposte: {sent|read} 0x12 {d} ms after the claim; {own|real} stagger {s} ms in{; copy
  stagger restarted|}; lead against the stagger's age {l} ms; enemy anim next {id} ({thrown|not thrown})`
- `combat: claim lines: cap reached ({n}); nothing more this {fight|load}` (once per scope)

## Failure Paths (what the players see)

Nothing: log only. A build 23 partner: no claim word (no hello). A side-channel word lost after its resends: no
owner line, `no answer` on the parrier. The record misses an enemy (more than 16 near, or not yet listed): `lead
unknown`, counted.

## Tests

`unseamless_core::combat::tests`
- `claim_and_answer_words_round_trip_and_reject_junk`
- `the_lead_is_to_the_entry_in_the_same_animation_at_the_claims_time_into_it` (a two-swing animation matches the
  right swing)
- `no_matching_entry_gives_lead_unknown_and_changes_no_outcome`
- `the_ring_forgets_entries_older_than_two_seconds`
- `hits_landed_since_the_animation_began_are_counted_with_their_victims`
- `the_boss_target_is_named_as_boss_watch_last_read_it_and_changes_no_outcome` (this player, a peer copy, none, not
  read)
- `a_word_gets_the_same_state_check_as_a_fast_claim_but_only_as_a_would`
- `claim_lines_cap_per_second_and_per_scope_with_one_cap_line` (300 a scope, then spec 01's session safety cap)

`solo_rules::live_default_tests`: `parry_claim_watch_sits_after_smooth_enemy` (183, on; the stamp is pinned by the
batch's last switch test).

## One-Run Proof

Normal play, no test sheet (nothing toggled; the guest parries on its own timing):
- Every guest parry of a host enemy: a claim line on the guest, the outcome line on the host, the answer line back on
  the guest, matched by seq on the shared clock; `no answer` rare.
- The lead's p50 and p90 (expected about 65-150 ms, inferred); the share of claims where the host's own game also
  parried (the old early-press case); the hits-since counts (how often "both stand" happened).
- The copy-animation lines show whether the guest's copy hitches after an applied claim (README D4: the owner
  decided "We will test it with the hitch").
- The boss-target field: how many claims staggered a boss whose AI was not targeting the parrier (report 10's
  question, from the claim side).
- If spec 05 stopped at its research: the same lines with `would apply` / `would refuse`.

Disproven (the logging) by: claims on the guest with no owner line while the side channel works, or `lead unknown`
for most claims while the enemy is in the record (research 2: the ids differ by no rule).

## PORT Item

- Item 140 (above).

## Not Doing / Still Unknown

Not doing
- No window, no verdict from timing, no look-back, no "same attack only" (ruling 5); the lead is a logged number.
- No change to any enemy; the side-channel word is never applied.
- No claim lines to or from a third player in build 24 (the side channel is one link).

Still unknown
- Whether the copy's animation ids equal the owner's (research 2, P4).
- How often the owner's own game also parries the same swing once the guest parries on its own timing.
- Guard recoil and deflects (probably the same owner-side shape; 01's P7 logs them, ruling 6).

## Implementation Notes

Built 2026-12-07 in the par24 combat copy (PORT item 140, built, NOT run in game). Where this spec and the code
disagreed, the code's facts won:

- **Spec 01 and fix 04 are not in this copy.** The work is a new module `claim_watch.rs` (not code inside
  `combat_watch.rs`). Spec 01's parry and hit reads come in through `claim_watch::on_parry(ParrySeen)` and
  `claim_watch::on_hit(at, attacker, victim)`; `runs_here` (spec 01's own-run read) and `boss_target` (fix 04's
  `boss_watch::target_now`) are stubs that answer unknown. The merge wires the three inputs and replaces both stubs.
  Fix 04's `Boss` keeps no read time, so the boss target's age may be absent from the line.
- **Inert until the merge.** `CLAIM_LOG` is offered only with `claim_watch && hit_hook` (spec 02), and `hit_hook` is
  false in this copy, so no peer gets claims here and nothing is sent or logged. The gates prove the code, not the
  feature.
- **`LineBudget`** is a copy of spec 01's (same API: per second, per boss fight or load, 10 scopes a session, one cap
  line); the merge keeps one.
- **The lead is an i64** (the copy can run ahead of the owner's record), matched by animation id and time into it
  within 34 ms, interpolated; research 2 showed ids equal on both games, so no id rule.
- **The answer word carries the boot id** (`answer1 boot seq code lead|-`) so a restarted parrier ignores stale answers.
- **The riposte goes as a kind 49 sub-form** (`riposte1 boot seq age restarted`) carrying the copy's stagger age, so
  the owner computes the lead against the real stagger's age; the parrier's riposte line has no lead.
- **The record also holds copies** (the parrier's "copy anims around it" line needs them) and runs only while some
  peer offers claims or parry apply; at most 16 enemies, 2 s each, one entry a frame (capped at 256 a ring).
- **Unread state reads** are named only on `would apply` (a refusal already names its reason): run here, dying, boss
  script, pending reaction, parried anim, session.
- **`parryable`**: the owner line gives the matched entry's flag and how many entries of that play had it set, which
  answers research 1's open question (whole window or one frame) in the logs.
- **"Thrown"** comes from the throw node's state (3-6), and the riposte is seen from the 0x12 throw message in
  net_trace's send hook and gate read (only while a claim waits).
- **The switch is index 160** (this copy's table end, not 183) and the stamp stays `[defaults 2026-12-07h]`.
- **No check-source rows**: no new hook.

### Review fixes (2026-12-07)

A review of the build found six things; all six were real and fixed (static and unit tests only, NOT run in game):

- **Own parries kept 2 s per enemy**, as this spec says. Core `OwnParries` (add, forget, nearest) drops parries not
  within 2 s of now and enemies left with none, so the 32-enemy cap counts only enemies parried lately;
  `nearest_own_parry` takes only parries within 2 s of T. Before: the last 8 per enemy were kept all session, so a
  parry a minute earlier showed as `own parry`, and after 32 enemies no new enemy's parry was kept. Test
  `own_parries_are_kept_two_seconds_per_enemy_and_the_cap_counts_only_recent_enemies`.
- **Unread checks named in full.** `unread_words` names, in spec 05's table order, every check a word's would does not
  read: the apply task, the parrier copy's hostility (`parrier hostile`) and the parried reaction joined run here,
  dying, boss script, pending reaction, parried anim and session. Test `a_would_apply_names_every_check_it_did_not_read`.
- **The boss target names the peer**: `BossSeen::PeerCopy(steam id)`, logged as `peer copy {tag}` (no Steam ID in the
  line). At the merge, fix 04's `target_now` value maps to it with the peer whose copy the boss targets. The boss-target
  test checks two peers' tags differ.
- **Record misses counted** (Failure Paths: "lead unknown, counted"). Core `RecordCounts`, per scope (a boss fight, else
  a load): claims received, lead known, lead unknown with the enemy in the record, not in the record, and the most
  enemies near that the 16-enemy cap left out of one walk. One line when the scope ends (only if a claim came in):
  `combat: claim record this {fight|load}: {n} claims received; lead known {a}, lead unknown with the enemy in the
  record {b}, not in the record {c}; most enemies near past the 16 in one walk {d}`. A candidate also takes a ring
  kept only for an enemy's hits when the 32 rings are full, so the ring cap never cuts a candidate. Test
  `record_misses_are_counted_per_scope_and_summed_in_one_line`.
- **PORT item 140's research 3** now says "within 20 m of any player (the player set: this game's player and the
  copies)", as the code measures.
- **The record is load-guarded**: it (the character-set walk included) runs only with `horse_watch::lookup_ready()` (the
  main player active) and no load of this game (`join_speed::in_load`); otherwise its rings and candidates are cleared
  and the walk restarts at once afterwards. Test `the_record_runs_only_outside_a_load_with_the_main_player_active`.

Still open after the review (need the merge or a live run): the merge wiring of spec 01's `on_parry` / `on_hit` /
`runs_here` and fix 04's `target_now` (stubs here; the feature is inert in this copy); whether handles match across
games and whether `parryable` covers the whole window (the first run's logs answer both).

**Merged into build 24 (2026-12-07):** `parry_claim_watch` 183, the last switch, stamp `[defaults 2026-12-07u]` (184
entries), pinned by `parry_claim_watch_sits_after_smooth_enemy`. Wired: `combat_watch`'s P1 parry branch calls
`on_parry` (parrier main, parried handle / player / runs / anim), its hits by a non-player attacker call `on_hit` (own
player / player / other), `runs_here` is `combat_watch::runs_here_now`, `boss_target` maps fix 04's
`boss_watch::target_now` (a peer copy is named by the Steam ID of the copy with that handle, `unknown` when none; no
age). `CLAIM_LOG` is offered with this switch, the hit hooks in and `combat_watch` on; the hooks still install on
`combat_watch` alone, so with `combat_watch` off the feature stays inert. Core keeps one `LineBudget`. The table's end
(184 entries) and the final stamp `[defaults 2026-12-07u]` are pinned by the combat batch's
`parry_claim_watch_sits_after_smooth_enemy`; gates run on the merged tree (PORT item 140).

**Cross review of build 24 (2026-12-07; log only, no outcome changed):**
- **The fight through the host's death.** The owner line's "is the claimed enemy a fight boss" (so whether
  `boss_watch::target_now` is asked), the record's boss-first candidates and the budgets' fight scope read the fix
  batch's latch `boss_watch::fight_bosses()`. boss_rules' `fight_boss_handles()` / `fight_on()` go off on the frame the
  host's HP reaches 0 and stay off while it is held, so every claim on the boss in that stretch logged `boss target not
  read` although boss_watch had the target stored. Test `the_combat_lines_keep_the_fight_through_this_players_death`.
- **Hits counted from the claimed play.** The word reaches the owner one side-channel trip after the parry, often after
  its enemy began the combo's next animation, so "hits since its anim began" left out the hit the parried swing landed
  (ruling 2's "both stand" cases undercounted, silently). Now core `Ring::claim_hits` counts from the start of the play
  the lead matched (`Ring::play_start`, the same entry as `lead` / `parryable_at`): `hits since the claimed play began
  {n}`; with no matching entry it falls back to the animation at arrival and says so: `hits since its anim at arrival
  began {n} (claimed play not in the record)`. Test `combat::tests::the_owners_hit_count_starts_at_the_claimed_play_not_
  the_animation_at_arrival`.
- **A late answer is logged.** A claim whose `no answer from {who} in 3 s` line was written stays findable for
  `LATE_ANSWER_MS` (15 s after the parry); an answer that still comes writes `combat: claim {seq} - {who} says
  {outcome} ({lead}), late: {ms} ms after the claim (after its no-answer line)` once (answer budget), so the parrier's
  log tells a slow answer (an owner in a load, a link hitch) from a lost claim. Test
  `a_late_answer_after_the_no_answer_line_is_still_found_and_named_late`.
- **Rides on `combat_watch`.** `solo_rules::parry_claim_watch_off_at_start` (dead code whose comment said the hit hook
  also installs for this switch) was removed; `live_parry_claim_watch`'s doc and combat_watch's "not hooked" install
  line say that claim logging rides on `combat_watch`'s hooks (the merge's choice above).
