# 08 - Kale and Ranni look solid on the guest: the creation-time wander-ghost test drops its "Client" term

Date: 2026-12-06. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: as in 01.

Source: the NPC-ghost judge (two investigators, one judge; static reads with peek.cjs and dumpbin output kept in the
session scratchpad).

Owner: "Merchant Kale and Princess Ranni look like ghosts to the guest. The guest is able to interact and speak with
them, but they are visually ghosts."

## Goal

- In a session, NPCs the game designed as "wander ghosts" (Kale, Ranni and a few others) are created on the guest as
  they are on the host: chr type 5, their NpcParam team, no phantom look.
- A real game ceremony that makes this game an NPC host (PseudoMultiplayer, PMI +0x178) keeps vanilla's ghosts.
- Out of a session nothing changes.

## What is true today

What happened (live)
- The guest has exactly 5 look lines with chr type 4, all "team 5, look 900" with +0x540 -1, effects-module look -2
  and row looks -1 -1 -1 -1 (guest lines 7623, 8345, 8675, 18077, 18079): Kale and Ranni at two spots, plus
  18000701.
- The host has none (156 lines with type 5, 2 with type 7). The same entities on the host read type 5, team 26,
  look -1 (host lines 18135, 18136, 17638, 17639). 18000701 on the host is type 5, team 0, look 340 from the effects
  module.
- Every other NPC and enemy has the same chr type and team on both games.
- During the guest's session loads its pseudo_multi state reads (0,0,0) at lobby (6,6) (guest lines 6496, 7354,
  14036, 31822): PMI +0x178 = 0, so the Client term fired.

Why (static, high confidence)
- The creation-time visitor test `0x140509C30` (21 bytes) calls `0x14067B5D0` (returns `[GameMan]+0xD90`, ignores
  rcx) and jumps to `0x1409FA6D0`. A full E8/E9 scan finds exactly 2 callers: `0x1404CF2E1` (in the constructor
  `0x1404CEF50`) and `0x140404DC3` (in `0x140404CA0`, which writes 4 into the creation data).
- `0x1409FA6D0` (43 callers) is true when `[0x143D81560]+0xC == 6` (this game is a Client), or PMI +0x178 != 0 (an
  NPC host), or `0x14067B2B0` returns true (it is `32 C0 C3`: always false).
- The constructor's branch (`0x1404CF280`..`0x1404CF346`): when the test is true and the NpcParam row has
  wanderGhostPhantomId (+0x240 > -1) or byte +0x149 >= 0x80, the type becomes 4 (`0x1404049F0` writes 4,
  `0x140402C40` writes 5); the +0x149 path also calls `0x1403F6250` with +0x110; the result goes through SetChrType
  `0x1403F62F0`. The second site (`0x140404DC3`..`0x140404E16`) runs the same test and stores 4 into the creation
  data.
- Chr type 4 then: the team code `0x1403F7840` gives it the fixed team 5 (from `0x1403FA1E0`) instead of the
  NpcParam team; the look function `0x1403F0C20` (`0x1403F0C9B`..`0x1403F0CCD`) gives it the row's +0x240 as its
  PhantomParam look once the two explicit looks are unset: look 900.
- The host is lobby 3, so its copies are type 5, team 26, look -1. It is not a SpEffect, a draw param, the event
  scripts or the row-look index.
- Build 21's `npc_solo_look` (index 37) could never fire: it acts only on chr type 0, and map NPCs are type 5. Its doc
  comment wrongly says chr type Local; PORT items 42 and 56 describe it.

## Decisions

From the judge's design, kept (owner decision 1: investigator 2's variant)
- In a session, the creation-time test drops only its "this game is a Client" term. The NPC-host term (PMI +0x178)
  and everything outside a session stay vanilla.
- A `Retn` hook on `0x140509C30`: the original always runs (no side effects); its answer is masked to 0 only when it
  was true, the switch is on, the raw lobby word reads 6 and PMI +0x178 reads 0.
- Raw reads exactly as the original reads them (creation can run in load jobs, so no `sdk::with_instance` and no
  `any_session()`: those carry a main-thread requirement). A null pointer = no change.
- Owner decision 2: friendly NPCs become team 26 on the guest, so the guest can target and hit them as the host can
  (and as in Seamless), under "a guest can do by hand everything the host can". Kale's own other-world event still
  makes him immortal on the guest.
- `npc_solo_look`'s rewrite is retired: the switch keeps its index (37) and name so no index moves; its text becomes
  "log only"; `log_npc_look` stays.

## Research before code

None beyond the byte checks below (all read by the judge; re-read with peek.cjs before writing the constants).

## Changes

### `crates/unseamless-core/src/npc_look.rs` (new; `pub mod npc_look;`)

```rust
/// The creation-time wander-ghost test's answer here (pure): the original's answer, except that in a session
/// (lobby word 6) with no NPC-host ceremony (PMI+0x178 == 0) and the switch on, a "yes" becomes "no".
pub fn wander_ghost_answer(original: bool, switch_on: bool, lobby: Option<u32>, npc_host: Option<u32>) -> bool
```

Any `None` read -> the original answer.

### `crates/unseamless-coop/src/solo_rules.rs`

- Next to `install_retn("phantom look", ...)` in `install()`:
  - `WANDER_GHOST_TEST_OFFSET = 0x1_4050_9c30 - base`; `WANDER_GHOST_TEST_PROLOGUE` = the exact 21 bytes `48 83 EC 28
    E8 97 19 17 00 48 8B C8 48 83 C4 28 E9 8B 0A 4F 00` (the stolen bytes hold relative call/jmp; install_retn
    compares bytes exactly and the executable is hash-admitted; the STORY_DISTANCE_TEST precedent, a relative call
    inside the stolen bytes, hooked fine live, host log line 252).
  - Landmarks, byte-checked before hooking (any mismatch: a warn line, no hook): `0x1404CF2E1` `E8 4A A9 03 00 84 C0
    74 57`, `0x140404DC3` `E8 68 4E 10 00 84 C0 74 4E`, `0x14067B2B0` `32 C0 C3`. Named `*_PROLOGUE` so
    check-source.cjs lists them.
- `gate_wander_ghost(regs, ori)`: call the original through the trampoline; if its result is true and
  `live(Live::NpcPlainLook)`, read `[[0x143D81560]+0xC]` and `[[[0x143D709A8]+0xD90]+0x178]` raw (null-checked) and
  return `wander_ghost_answer(...) as usize`. Body in `catch_unwind`; a panic returns the original value. Count the
  masked answers; log the first 20, then every 1000th, with the return-address rva at entry `[rsp]`
  (`0x1404CF2E6` = the constructor, `0x140404DC8` = the creation-data path).
- `log_npc_look` (about line 365) also prints the NpcParam row's wander fields: +0x240 (wanderGhostPhantomId), +0x149
  bit 7 (isChangeWanderGhost), +0x110 (ghostModelId, s16), read through the character's vtable +0x178 holder (the
  same call `0x1403F0C20` and `0x1403F7840` make in this hook context).
- `npc_solo_look`: remove the rewrite at about line 470; the switch stays and now gates only the extra look log
  fields; fix its doc comment and its `LIVE_NAMES` text (`"log only: each NPC's look, team and wander-ghost fields
  (solo_rules.rs)"`).
- Append `NpcPlainLook` (135); `LIVE_NAMES`:
  `("npc_plain_look", "in a session, NPCs the game makes wander ghosts for a visitor (Kale, Ranni) are created solid on the guest, as on the host; an NPC-host ceremony keeps its ghosts (solo_rules.rs)")`;
  `LIVE_ON` one `true`; stamp `[defaults 2026-12-06g]`.

### `scripts/port/check-source.cjs` and the port anchors

- `WANDER_GHOST_TEST_PROLOGUE` and the three landmarks.

### `docs/PORT-2.7.2.0.md`

- Item 114: the test, its two callers, the type-4 consequences (team, look), the rule; items 42 and 56 corrected
  (`npc_solo_look` never fired: map NPCs are type 5).

### `docs/SEAMLESS-TEST-7.md`

- A follow-up line under the ghost item: fixed in build 22 (spec 08), to retest.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `npc_plain_look` | 135 | on | behaviour | build 21: the guest's wander-ghost NPCs are type 4, team 5, look 900 |

Stamp: `[defaults 2026-12-06g]`. Characters that already exist keep their type until they are next created (the next
load or world reset); the guest's death reloads and followed world resets re-create them.

## Log lines

- `solo_rules: wander-ghost test hooked at {site:#x}` / `log::warn!` `solo_rules: the wander-ghost test or its callers differ at {rva:#x} — not hooked (NPCs as the game makes them)`
- `solo_rules: an NPC created as a visitor's wander ghost is made solid here (#{n}, caller {rva:#x} {constructor|creation data})` (first 20, then every 1000th)
- `log_npc_look` lines gain `wander ghost {id} change {0|1} ghost model {m}`

## Failure paths (what the player sees)

- A byte check fails: no hook; NPCs look as in build 21 (one warn line).
- An NPC that should look like a spirit for another reason (18000701: SpEffects 7800 / 9624 on the host, not applied
  by event scripts) may look solid on the guest now: the look log's SpEffect list shows it; a separate
  SpEffect-parity item if so (not patched here).
- The guest hits a friendly NPC by accident: the same as the host can (owner decision 2); flag_sync's lines show any
  hostility flag reaching the host.

## Tests

`unseamless_core::npc_look::tests` (`wander_ghost_answer` table)
- (true, on, 6, 0) -> false
- (true, on, 6, 77) -> true (an NPC-host ceremony)
- (true, off, 6, 0) -> true
- (true, on, 3, 0) -> true (the host)
- (false, any) -> false
- (true, on, None, 0) and (true, on, 6, None) -> true

`solo_rules::live_default_tests`: `npc_plain_look` at 135, on; `npc_solo_look`'s text says log only; stamp
`[defaults 2026-12-06g]`.

## One-run proof

SEAMLESS-TEST-8:
1. In the guest's log, Kale (1042360710 / 711) and Ranni (1041360700 / 701) read "chr type 5, team 26, look -1"; no
   chr type 4 look lines.
2. The masked-answer lines appear, with the caller named.
3. The owner sees Kale and Ranni solid on the guest; talk and Kale's shop still work.
4. A golden NPC summoned by the host (Rogier at Margit, if spec 09's test runs) still looks like a summon on the guest
   (summoned NPCs are not wander ghosts; a check, since the summon path was not traced).

Disproven by: type 4 lines still on the guest with masked-answer lines present (another creation path), or no masked
lines at all at Kale's spot (the test was not reached: another path decides).

## PORT item

- Item 114 (above).

## Not doing / still unknown

Not doing
- No change to SpEffect parity for spirit-look NPCs (18000701); a separate item if the probe shows a gap.
- No answer "no" always in a session (owner decision 1's alternative: it would make ceremony NPCs solid).

Still unknown
- Which creation site made Kale and Ranni (the masked-answer line will say).
- Whether type 5 instead of 4 changes anything else on a Client: lock-on, hostility flags reaching the host.
- That talk and shop still work with type 5 (should: talk is gated by TALK_JE and the talk range, not chr type).
- The NpcParam values (900 at +0x240) are inferred from the code path, not read from regulation.bin.

## Implementation notes

Built 2026-12-06 in the build 22 batch (copy `re-output/par22/npc_ghosts`); NOT run in game. Static facts re-read with
`scripts/port/peek.cjs` before the constants were written: the 21 bytes at `0x140509C30`, the two callers' landmarks,
`0x14067B2B0` = "al = 0; ret", `0x14067B5D0` = "[GameMan]+0xD90", and the terms at `0x1409FA710` (lobby word
`[[0x143D81560]+0xC]` == 6, `[pmi+0x178]` != 0, the always-false call) all as the spec says. Both callers load rcx from a
global and branch on al (the arity row passes 1).

Deviations (the code's facts or the batch's rules win):
- **Switch index and stamp.** `npc_plain_look` is appended right after `revive_players` (index 124 in this copy, the
  125th entry), stamp `[defaults 2026-12-06b]`, as the batch's build instructions say for parallel copies; the merge
  assigns the final index (135 in the README's table) and letter (`g`). The pins of the table's end and the exact stamp
  moved from `revive_players_sits_after_forward_priority` to `npc_plain_look_sits_after_revive_players`, which checks
  adjacency to `revive_players`.
- **PORT item number.** The batch instructions gave no usable number; the item is 114 as in this spec and the README,
  placed after 108.
- **check-source.cjs and the port anchors: no edit needed.** check-source.cjs finds every `*_PROLOGUE` with its
  `*_OFFSET` by itself (all seven report `matches`); `anchors-2.7.2.0.json` holds only the 2.6.2.0 -> 2.7.2.0 data map's
  fixed points, which these new addresses are not.
- **Two more landmarks than the spec lists**, so the mask rests on the test being exactly the three terms:
  `WANDER_GHOST_PMI_GET_PROLOGUE` (`0x14067B5D0`, 15 bytes) and `WANDER_GHOST_TERMS_PROLOGUE` (`0x1409FA710`, 34 bytes).
  And `WANDER_LOOK_ROW_PROLOGUE` (`0x1403F0C5F`, 72 bytes: the look choice's vtable +0x178 call, the row pointer and its
  +0x240 compare) guards the new log fields: they are read only when it matched, through a virtual whose address lies
  in the game image, and print `?` otherwise.
- **`npc_solo_look`.** The rewrite function became `npc_look_log` (log only); the look line itself is unchanged and
  still written for every non-player character in a session, as in build 21; the switch only adds the wander fields.
  The unused counter of the rewrite's lines is gone.
- **SEAMLESS-TEST-7 has no ghost item** (its steps never named Kale or Ranni): the follow-up line went into a new
  "Follow-ups (after the session)" section at its end.
- **Masked answer value.** The hook returns 0 (al = 0) for a masked answer, the original's rax otherwise.
- **Log cap.** The 20th masked-answer line says further ones come every 1000th (the batch's "one cap line" rule).
- `file` note: the new code sits below solo_rules.rs's stray lone CR, so plain `file` (which samples the first 64 KB)
  still reports "CRLF, CR"; the lone CR is unchanged.

Review fixes (build 22 batch, same copy; static checks only, NOT run in game):
- **SAFETY comment.** `log_npc_look`'s comment on its two row calls pointed at the removed `npc_solo_look`; it now
  names the real guard: `code_ok` (`CHR_ROW_PROLOGUE`, `ROW_LOOK_HEAD`, `ROW_LOOK_TAIL` byte-checked in
  `npc_look_log`) and the look choice's own call shapes.
- **`npc_solo_look`'s text.** The spec asked for "log only: each NPC's look, team and wander-ghost fields" and also
  said the switch gates only the extra fields; the code does the latter (the look line is written in a session
  whatever the switch says), so the text now reads "log only: adds the NpcParam row's wander-ghost fields to each
  NPC's look line (the line itself is written in a session either way)". The test still pins the "log only" prefix
  and now the wording too.
- **The masked-answer line could not name Kale or Ranni.** Checked read-only with dumpbin (output in the session
  scratchpad only): the constructor calls the test for every character whose creation type is 5 (it compares the
  creation data's +0x30 with the value `0x140402C40` returns), i.e. enemies and NPCs alike, and only after a true
  answer reads the row `[[chr+0x598]]` +0x240 / +0x149; the creation-data path likewise reads `[[r14+0x68]+0xC]` and
  looks the row up (`0x140D44440`, the constructor's own lookup) only after the test. So the first 20 lines went to
  the guest's first enemies and none carried an id. The mask itself is unchanged (masking an ordinary row changes
  nothing: its caller's row test fails anyway). New: `npc_look::Masked` / `masked_kind` (pure, tested:
  `only_a_wander_row_counts_as_made_solid`) sorts each masked answer by its caller's row, read in
  `wander_caller_row` from the caller's callee-saved registers as the caller itself reads them around the call
  (constructor: rdi = the character, `[[rdi+0x598]]` = the row, r15 = the creation data whose +0x4C is the NpcParam
  id the row was looked up by at `0x1404CF014`; creation-data path: the id `[[r14+0x68]+0xC]`, no row). A wander row
  (+0x240 > -1 or +0x149 >= 0x80) gets "an NPC created as a visitor's wander ghost is made solid here (#n, caller
  ..., NpcParam id, wander ghost p change c; all dropped in all)"; a row not read (creation-data path, another
  caller, a landmark differed) gets its own line with the id; an ordinary row is only counted. Each kind: the first
  20, the 20th with its cap note, then every 1000th. Three log-only landmarks pin those reads:
  `WANDER_CTOR_ID_PROLOGUE` (`0x1404CF014`, 34 bytes), `WANDER_CTOR_ROW_PROLOGUE` (`0x1404CF2EA`, 49 bytes),
  `WANDER_DATA_ID_PROLOGUE` (`0x140404DCC`, 34 bytes); if any differs the line loses its id and row (kind unread)
  and the hook still installs. The look line's chr type 5 / team 26 for Kale's and Ranni's entities stays the main
  evidence for TEST-8; the made-solid lines now name their NpcParam and caller.
- Left open (needs a live run): everything under "One-run proof"; whether the creation-data path ever carries a
  wander row (its lines will show ids); SpEffect parity for 18000701.

### Merge into the repo (2026-12-06)

Merged with specs 03-13 in spec order (static: built and unit-tested, NOT run in game). Final live switch indices:
`npc_plain_look` 136; stamp letter `g` (the file carries only the batch's last stamp, `[defaults 2026-12-06m]`, 145
entries). PORT item 114. Switch test: `npc_plain_look_sits_after_talk_watch` (renamed from `..._after_revive_players`;
adjacency to spec 07's `talk_watch`; its end and stamp pins removed; the `npc_solo_look` checks kept); the table's end
(145 entries) and the stamp `[defaults 2026-12-06m]` are pinned only by spec 06's
`melina_share_guest_first_sits_after_os_check_budget`. hook.rs and the core lib.rs are shared with spec 09 / specs 04 and 06;
merged without conflicts.

