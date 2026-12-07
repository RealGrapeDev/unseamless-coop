# 09 - Golden summon signs for the guest: probe only in build 22

Date: 2026-12-06. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: as in 01. Clock: the guest reads about 13.1 s ahead (host "read 0x65 warping" 00:14:20.24, H:13035, vs the
guest's "sent" 00:14:33.33, G:12986).

Source: the summon-sign judge (two investigators, one judge; dumpbin output in the session scratchpad). The judge
said: not build now. This spec adds log lines only.

Owner: "The guest is unable to see the golden summon signs."

## Goal

- The next run shows which NPC signs each game placed, whether the host saw and used them, and what a touch writes,
  so build 23 can let the guest see the host's signs and touch them (the host's game then does the summon).
- Nothing in play changes in build 22.

## What is true today

Why the guest sees none (high confidence)
- The golden signs are NPC summon signs. The game's own map scripts create them with PlaceNPCSummonSign (2003[25]):
  90005780 places the boss signs (m10_00 near Margit, m60_43_36), 90005790 the field signs (m60_43_37, Stormhill
  m60_42_39).
- Both create a sign only when this game's player is in its own world: 90005780 waits on a condition group that
  includes 3[26] "world type 0" (instruction [7]); 90005790 starts with 1003[14] "end if world type 1" (instruction
  [1]). A session guest is world type 1, as a vanilla white phantom is, so on the guest 90005780 waits forever and
  90005790 ends at once: nothing to draw and nothing to touch.
- This is vanilla's phantom rule; our code neither adds nor removes it. No own-world rule (solo_feel) matched these
  scripts (both contain 2004[28], which marks a script owner-only); `no_multiplay_walls`, `solo_items_spells` and
  `guest_solo_state` do not reach them.
- The sign code has no multiplayer test for this sign type (static): the add (`0x14060BA50` -> `0x1406FACA0` ->
  `0x1406FD3A0`) has no lobby or world-type test for category 0; the summon on touch `0x1406F8DB0` checks only the
  party count (PartyMemberInfo +0x1C against `[0x143D81560]+0x170`, the session player limit, 6 in our session), a
  duplicate list at the manager's +0x60, and for an NPC sign (+0x234 non-zero) calls `0x1406FE9D0`, looks the
  character up (`0x140508D80`) and adds it to the party (`0x1409FC690`). No call to `0x1409FC780`.
- PORT item 59's `0x1409FC780` is the Tanith / Millicent pseudo-multiplayer ceremony, not the NPC-sign path: the PORT
  note that ties NPC signs to it (item 87 / the "not built" list) is wrong.

Log evidence (live)
- Host: 90005780 and 90005790 read world-type-1 test = 0, own world = 1 (host lines 2007-2009 at m10_00 L1, 7683-
  7684, 7751-7754, 37228-37229 at Stormhill L4).
- Guest after joining: 90005780 own world = 0 at guest 2878 (00:09:43, m10_00) and 8558; its skip-if-other-world = 1
  at 8557 and 40041; 90005790's end-if-other-world = 1 at 8647, 31737 and 38686. Alone at home: own world = 1 at
  1010, 24771, 25490.
- Neither game has a `pseudo_multi: start` line; nothing logs 2003[25] or a touch.
- Instruction indexes (host 2008, 7752-7753): 90005780 [0] 1003[12], [1] 2004[28], [7] 3[26], [11] 2003[25];
  90005790 [1] 1003[14], [5] 1003[12], [6] 2004[28], [8] 3[26], [18] 2003[25].

## Decisions

- Log only in build 22 (judge: not build now), under a new probe switch `sign_watch`.
- Owner decision 1, default for build 23: (B) the guest sees the host's signs and can touch them, and the host's
  game does the summon (rule: "a guest must be able to do by hand everything the host can"). The alternative (A,
  vanilla: only the host touches a sign) is what SEAMLESS-PLAN section 6 kept on purpose.
- Owner decision 2, default: a guest touch while the host is far from the sign also works, as a second step after the
  probe and the research.
- Owner decision 3, default assumption: the signs meant were Rogier at Margit's fog and a Stormhill field sign, and the
  host saw them.
- The PORT note on item 87 / the "not built" list is corrected now (docs only).

## Research before code (read-only; results in PORT item 115)

- R1, for build 23 (not needed for the probe): whether a guest-side add passes the NPC tests (+0x118 / +0x130) for an
  NPC whose network authority is the host's; what `0x1406FE9D0` does (most likely: sets the summon flag and consumes
  the sign); where the 2003[82] delete code is; whether the send-home scripts 90005783 / 85 / 93 dismiss an NPC the
  guest summoned while the host is far away; how a host's summon reaches a phantom's game in vanilla.
- For the probe: the prologues of `0x14060BA50` and `0x1406F8DB0` (whole instructions, no relative operand), and the
  touch return address `0x1405B20C1` and the add-time path via `0x1406FEDB0` as landmarks.

## Changes

### `crates/unseamless-coop/src/sign_watch.rs` (new; log only; installed when `sign_watch` is on at start)

Both games, byte-checked jmp-back or `Retn` hooks that only read (a mismatch: no hook, one line):
1. Entry of `0x14060BA50` (the 2003[25] add): the event id, block, L-seq and the resolved arguments (sign type, NPC
   entity, region, summon flag, dismiss flag, byte) through draw_watch's argument reader; after the original, whether
   the sign manager's sign count rose (the add passed the NPC tests). Once per (entity, load).
2. Entry of `0x1406F8DB0` (the summon): the return address (touch `0x1405B20C1` or the add-time path via
   `0x1406FEDB0`), the sign type, sign +0x234, PartyMemberInfo +0x1C against `[0x143D81560]+0x170`, and the result.
3. Flag edges: `flag_sync` logs every edge of the summon and dismiss flags item 1 logged (a small set filled by
   sign_watch), with which game set them.
- Caps: 100 lines a session in all, through `door_watch::take_line`.

### `crates/unseamless-coop/src/flag_sync.rs`

- `pub(crate) fn watch_flag(id: u32)` (a set of at most 32 ids) and the edge line for them, under `sign_watch`.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `SignWatch` at the end of the table (the batch's merge assigns the final index and stamp letter; this
  plan's draft said 136 / `h`; the build copy has it right after `revive_players`, index 124 of 125, stamp
  `[defaults 2026-12-06b]`); `LIVE_NAMES`:
  `("sign_watch", "log only: each NPC summon sign placed (event, NPC, flags), each summon from a sign with its caller and party count, the sign flags' edges (sign_watch.rs, flag_sync.rs)")`;
  `LIVE_ON` one `true`.

### `docs/PORT-2.7.2.0.md`

- Item 115: the two scripts' world-type tests and indexes, the sign add and summon paths, the probe; item 87's note
  and the "not built" list corrected (NPC signs are not on `0x1409FC780`). PLAYTHROUGH-RISKS B6 and B7 corrected the
  same way.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `sign_watch` | last (124 in the build copy; the merge assigns it) | on | probe | no sign hooks at start, no sign lines |

Stamp: the batch's next letter (`[defaults 2026-12-06b]` in the build copy; the merge assigns it).

## Log lines

- `sign_watch: L{seq} event {ev} placed an NPC sign — type {t}, NPC {entity}, region {r}, summon flag {f}, dismiss flag {d}, byte {b}; signs {n0} -> {n1}`
- `sign_watch: a summon from a sign ({touch | at the add | other}) — type {t}, npc sign {yes|no}, party {p}/{limit}, result {r} (NPC {e}, caller rva {rva}, party then {p1}, signs {n0} -> {n1}, summon flag {f}, dismiss flag {d}, world type {w}, lobby {l})`
  (`other`: a caller the landmarks do not know; its rva names it.)
- `flag_sync: sign flag {id} {on|off} ({this game | from the other game})`: only for flag ids this game's own sign
  add or summon saw (so on the game that placed or touched the sign).
- The guest places no sign and learns no sign flag ids: its evidence for the host's summon flag is flag_sync's
  existing general line `flag: {id} on [NetSynced] ...` under the id the host's placed line names.
- `sign_watch: {name} not hooked (the code differs at {site:#x})`

## Failure paths (what the player sees)

- Nothing changes in play. The guest still sees no NPC signs; the host can summon as in vanilla.

## Tests

- `sign_watch::tests::the_caller_is_named` (pure: rva -> touch / add-time / other).
- `solo_rules::live_default_tests::sign_watch_sits_after_revive_players`: `sign_watch` right after `revive_players`
  (by adjacency), on, the last entry of the table, and the stamp (the merge sets the final letter and keeps exactly one
  newest-switch test pinning the table's end and the stamp).

## One-run proof

SEAMLESS-TEST-8 (after Margit's fog works):
1. At Margit's fog (Rogier) and one Stormhill field sign: the host's log shows the placed line; the guest's none (as
   predicted).
2. The host touches Rogier's sign: the summon line with caller `touch`, the party count, and the summon flag's edge
   on both games: on the host `flag_sync: sign flag {f} on (this game)`; on the guest (which learns no sign flag ids)
   `flag: {f} on [NetSynced] ...` with the {f} of the host's placed line.
3. The NPC appears for both.

## PORT item

- Item 115 (above).

## Not doing / still unknown

Not doing (designed, for build 23 after the probe and R1; full design in the judge's write-up)
- Step 1 (`guest_npc_signs`): a new `solo_feel::npc_sign_own_world(id, event, immediate)`, built like
  `boss_fog_own_world`, answers "own world" on a guest to every 3[26] in 90005780 / 90005790 and to 90005790's
  instruction-[1] end-if, but keeps the true answer at the 1003[12] authority skips (90005780 [0], 90005790 [5]), so
  the guest never runs 2004[28] and the host stays the NPC's authority. Gate: only while the host's placed-sign list
  (from its add hook and 2003[82] deletes, sent to the guests) holds that (block, NPC).
- Step 2 (same switch, never without it): a guest touch is a request. On the guest, a hook on `0x1406F8DB0` that acts
  only for a touch (return `0x1405B20C1`) of an NPC sign in a session: no original call, a new coop message
  SignSummon{block, NPC}, its own sign removed through the 2003[82] code, "summoning" on the message line. On the host,
  on the game thread (alive, not loading, no cutscene, its own sign for that NPC in its list): call `0x1406F8DB0` on
  its own sign, reply SignResult{ok or reason}, set the summon flag through the game's networked flag set. Failure
  paths: shape mismatch (nothing changes), host gone or no reply in 3 s (nothing summoned, a note), party full or sign
  gone (the reason), both touch at once (the first wins through the duplicate list).
- Step 3 (`npc_signs_any_player`): the guest near, the host far (the 3[3] / 3[2] player tests pass on a fresh guest
  report); the send-home scripts need research first.
- Interaction to respect then: a summoned golden NPC must keep its phantom look on the guest (spec 08 changes only
  wander ghosts); a summoned NPC changes the fight's party and scaling, so test signs after the Margit fixes.

Still unknown
- Which signs the owner meant, and whether the host saw or used one.
- R1's questions above.
- What original Seamless Co-op does with NPC signs for guests (no source).

## Implementation notes

2026-12-06, built in the copy `re-output/par22/summon_signs`, NOT run in game (nothing here was run in a game). Gates
in the copy, all passed: `cargo test --offline --workspace` (unseamless-coop 291, unseamless-core 553 + 1 ignored, the
rest green), both clippy runs with `-D warnings`, `cargo build --offline --release`, `check-source.cjs` exit 0 with no
failures (the 11 `SIGN_*_PROLOGUE` guards match; `sign_watch: the NPC sign add ... forwards 8; 1 direct callers, the
most passed 8`, `arity ok`), Cargo.lock unchanged.

What was built
- `crates/unseamless-coop/src/sign_watch.rs` (new, CRLF): the two log-only `Retn` hooks, the placed and summon lines,
  the once-per-(NPC, load) rule, the 100-line cap (`sign_watch::take_line`, shared with flag_sync's edge lines).
- `flag_sync.rs`: `watch_flag(id)` (at most 32 ids, lock-free for the setter hook), the edge line in the setter hook.
- `draw_watch.rs`: its argument reader split into `current_instruction` / `instruction_args` and the new
  `script_args(event, max_words)` (draw_watch's own lines unchanged).
- `solo_rules.rs`: `SignWatch`, `live_sign_watch()`, `sign_watch_off_at_start()`, the install line, the test.
- `hook.rs`: RETN_ARITY rows `sign_watch: the NPC sign add` (8, 8; tied to `ADD_STACK_SLOTS`) and `sign_watch: the
  summon from a sign` (4, 2); `scripts/port/check-source.cjs`: the add in ARITY_TARGETS (its one caller passes 8).
- Docs: PORT item 115, item 87's note, PLAYTHROUGH-RISKS B6 / B7.

Deviations (the code's facts win)
- The summon `0x1406F8DB0` starts with `test rdx,rdx; je rel32`: a relative jump inside the bytes the hook library would
  move. The hook sits at `0x1406F8DB9`, right after it (15 moved bytes, no relative operand; the stack there is still
  the entry's, so the return address is `[rsp]`); the entry's 9 bytes are a guarded landmark. A null sign (the game
  returns at once) is never logged.
- The add `0x14060BA50` takes eight arguments (four on the stack: summon flag, block, dismiss flag, byte): the hook
  forwards all eight (`hook::forward_with_stack`), with a tied arity row and a port-script arity target.
- The add's values come from the call itself (registers and stack slots, the same values the 2003[25] handler resolved);
  draw_watch's reader adds the instruction's own argument words to the line (`script args`), read only when the
  return address is the handler's (`0x14056E385`, rsi = the running event, checked by its vtable).
- "The result" of the summon: the function returns nothing. The line gives the outcome the game's own order gives from
  the reads before the call (party full / already asked / NPC summoned / player summon asked) and the party and sign
  counts after.
- The sign count is the SosSignMan map size at +0x18 (the SDK layout; inferred, not read in the code); the sign's
  +0x234 / +0x238 / +0x23C / +0x2E are written by the add `0x1406FD3A0` (static).
- `0x1406FE9D0` (R1, read while building): it records a join request for the sign (a 0x78-byte join record in the
  manager's list at +0x58/+0x60, replacing one with the same id text), not a flag write.
- Batch numbering in this copy (the merge assigns the final values): `sign_watch` is index 124 (right after
  `revive_players`), 125 entries, stamp `[defaults 2026-12-06b]` (the spec's table: index 136, stamp h). The PORT
  item is 115 (the README's number; the computed task text said "NaN"), placed after 108.
- A guest places no sign, so its game knows no sign flag ids: its `flag_sync: sign flag` lines come only for a sign it
  summoned from. The host's summon flag reaching the guest shows in the guest's general `flag: {id} on [NetSynced]`
  line, under the id the host's placed line names (proof step 2, "the summon flag's edge on both games").
- R1's other questions (the +0x118 / +0x130 tests for an NPC whose authority is the host's, the 2003[82] delete code,
  the send-home scripts, how a host's summon reaches a phantom in vanilla) stay open for build 23.

Second pass (2026-12-06, the reviewers' findings and the implementer's open items; still NOT run in game)
- Fixed (safety): the summon hook asked `door_watch::readable` (an OS question, 6 to 17 ms each in this game, for any
  region not seen in the last second) for GameMan, PartyMemberInfo, CSSessionManager, the sign manager, the sign and
  every asked-list node before the original ran: a possible one-time hitch of tens of ms at a touch. Now the reads the
  game's own code makes in the same call (by the landmarks checked at install) go without the check: GameMan's static
  pointer (exe data) -> +0xD90 -> +0x1C, `[0x143D81560]+0x170` (None while null; the game then makes it), the asked
  list only below the limit (where the game walks it), and the sign of a touch or of the add-time path (those callers
  just looked it up or added it; +0x238 / +0x23C lie in the same sign as +0x234). An unknown caller is still checked.
  The add hook reads the ctrl's +0x48 and the manager's count directly (the add reads +0x48 itself and hands a
  non-null manager to the manager's add), and the NPC entity / region directly when r8 / r9 are the 2003[25] handler's
  own stack locals (entry rsp +0x84 / +0x68, from its `lea r8, [rsp+0x7C]` / `lea r9, [rsp+0x60]`; `handler_locals`).
  GameMan's world type is read as flag_sync and grace_watch read it. What still asks `readable`: an unknown caller's
  reads, and the event and script words of a placed line, only after the line is granted (at most once per NPC and
  load, on the game that places the sign). Test `known_callers_and_the_handlers_locals_are_read_without_asking_the_os`
  (the trust rule, the asked-list rule, the handler locals tied to the landmark's `lea` bytes, null objects never read).
- Fixed (spec form): the summon line writes `npc sign yes` / `npc sign no` exactly; the NPC entity and the caller rva
  moved into the trailing parenthesis; the caller slot is `touch`, `at the add` or `other` (Log lines updated; test
  `the_lines_read_as_the_spec_says`).
- Fixed (spec text): proof step 2 and Log lines name the guest's evidence (`flag: {id} on [NetSynced]`); the switch
  table, the solo_rules change and Tests give the build copy's values and say the merge assigns the final index and
  stamp (the code's 124 / `b` follow the batch rule; not changed).
- R1, answered now (static, read-only): the 2003[82] delete. The bank 2003 switch (index - 3, table at rva `0x56F230`)
  sends 82 to `0x14056E3BA`: it reads one argument (the NPC entity; -1 read as 0) and calls `0x14060BF20` on the same
  sign ctrl (`[0x143D6F788]+0x60`), which jumps to the manager's delete `0x1406FD8A0` when the ctrl's +0x48 holds a
  manager. That walks the sign map (head at manager +0x10) for the first sign whose +0x234 is the entity, then calls
  out with the sign's id (`0x1401D3510` on `[0x143D61EE0]+0x68`, then `0x1406FD9D0` on the manager), frees the sign
  (`0x1406FAE70`), erases the node from the map object at +0x8 (`0x1407018D0`) and calls `0x140700140`. So the map's
  head is at +0x10 and its size at +0x18 follows it (MSVC tree layout): the sign count at +0x18 is static evidence now
  (layout inferred from the head, not seen read). Not hooked in build 22 (the probe's lines do not need it; build 23's
  placed-sign list does).
- Still open (need a live run or more research): the probe itself (SEAMLESS-TEST-8); whether a guest-side add passes
  the NPC's vtable +0x118 / +0x130 tests when the host is its network authority (a live guest add, or the NPC class's
  two vtable functions read statically); whether the send-home scripts 90005783 / 85 / 93 dismiss an NPC the guest
  summoned while the host is far away (their EMEVD instructions); how a host's summon reaches a phantom's game in
  vanilla (the summon's party add `0x1409FC690` and its network send, or a vanilla co-op log).
- Gates after the second pass, in the copy: `cargo test --offline --workspace` (unseamless-coop 292, unseamless-core
  553 + 1 ignored, the rest green), both clippy runs with `-D warnings`, `cargo build --offline --release`,
  `check-source.cjs` exit 0 with no failures (the 11 `SIGN_*_PROLOGUE` guards match; the add forwards 8, `arity ok`),
  Cargo.lock unchanged.

### Merge into the repo (2026-12-06)

Merged with specs 03-13 in spec order (static: built and unit-tested, NOT run in game). Final live switch indices:
`sign_watch` 137; stamp letter `h` (the file carries only the batch's last stamp, `[defaults 2026-12-06m]`, 145
entries). PORT item 115. Switch test: `sign_watch_sits_after_npc_plain_look` (renamed from `..._after_revive_players`;
adjacency to spec 08's `npc_plain_look`; its end and stamp pins removed; the switch-file checks kept); the table's end
(145 entries) and the stamp `[defaults 2026-12-06m]` are pinned only by spec 06's
`melina_share_guest_first_sits_after_os_check_budget`. flag_sync.rs, hook.rs and lib.rs merged without conflicts;
check-source.cjs is this spec's alone. The revive test's doc comment keeps this spec's wording (spec 12 had reworded the
same lines).


### Cross review of the merged build (2026-12-06)

Static: built and unit-tested, NOT run in game. The cross review of the merged build 22 reported the same three
interactions with spec 13's `os_check_budget` eight times (merge, interaction and safety lenses). All three are real:
with the switch on, `door_watch::readable` answers "no" for a question the shared budget refused (another probe asked
the OS within 0.5 s), and these callers kept that "no" or wrote a one-shot line with it. Spec 13's own review had fixed
the same pattern in its callers; these were built apart and not converted at the merge.

- The placed line is granted once per NPC and load before its event and argument reads, and those went through the
  budgeted `readable` (the rsi event check here, and `draw_watch::current_instruction` / `instruction_args` through
  `script_args`): after the first question the rest were refused in the same call, so the one line of that load had no
  event and no `2003[25]` words. Fix: the event check and `script_args` use `door_watch::readable_always` (once per NPC
  and load, capped by `LOG_MAX`; spec 13 did the same for `dump_event`). draw_watch's two readers take the memory check
  as a parameter; draw_watch's own lines keep the budgeted `readable` (a refusal there keeps no key and the next call
  tries again).
- The add's entity (r8) and region (r9) from a caller other than the 2003[25] handler (whose stack locals are read
  directly) were read with the budgeted check before the slot was taken: a refusal gave `?` and keyed the slot under
  entity 0. Fix: `add_ids` checks them with `door_watch::readable_now`; a refused check puts the line off to the next add
  without taking the slot (the flag watches still run). Test `a_placement_read_the_budget_refused_is_put_off`.
- Left open (live): an add from another caller that never comes again loses its line if the budget refused it (no
  `?` line instead); the 2003[25] handler's adds, the ones plan 09 needs, never ask.
