# 11 - While spectating, the skill box shows the watched player's Ash of War

Date: 2026-12-06. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: as in 01.

Source: the spectate-HUD judge (two investigators, one judge; dumpbin read-only, output in the session scratchpad).

Owner: "Spectating works properly. However the Ash of War / Skill still shows at their own, and not the player they
are spectating."

## Goal

- While spectating, the skill (Ash of War) box shows the watched player's skill, greyed and FP-marked as on their
  screen, following their swaps and two-handing.
- Never the spectator's own skill: before the first message the box is empty.

## What is true today

The cause (static, high confidence)
- The skill box is filled by its own block inside the game's HUD step `0x140773DB0` (spectate_hud's hook), and that
  block uses only the main player. The step reads WorldChrMan `[0x143D6D018]+0x1E508` into r12 once
  (`0x140773E4E`/`0x140773E5E`); it reads no camera target.
- The skill block (`0x1407749CD`..`0x140774D8B`) writes CSFeMan +0xF20..+0x106A: +0xF20 = 1, +0xF28 = row present,
  the icon at +0xF30 (row +0x1A), the name at +0x1030 (row +0xC), +0x1068 = greyed (the row's own bit, a stack byte at
  rsp+0x30, or `0x140770F90(PGD, ?, r12)`), +0x106A = FP-short (FP at `[[r12+0x190]]+0x148` below cost / 2). It builds
  these from a {id, row} SwordArtsParam pair at rsp+0x60 / +0x68 taken from r12's own weapons. All three paths
  (two-handed; one-handed left; one-handed "use right" row bit) reach `0x140774BC5` with the chosen pair there (path 2b
  copies it from rbp-0x50 at `0x140774B89`).
- `0x140D54180` zeroes the pair; `0x140D541A0` stores the id at [rcx] and looks the row up in SoloParamRepository
  (`[0x143D88F78]`, param index 0x52); `0x140D54190` is a bare ret.
- Our two spectate features each cover part of the HUD: `spectate_items` swaps only the four descriptors handed to the
  slot formatter `0x140775E40`; `spectate_hud` overwrites only the gauges (+0x84..+0xB8) after the step. Nothing
  touches the skill block.
- The game has no spectate target the HUD could follow: the camera override boss_rules writes (WorldChrManDbg) is read
  by `0x140509040`, called from the HUD sub-updater `0x1407738A0` (at `0x140773BB6`), never from the step. Vanilla co-op
  has no spectating (a dead phantom goes home).
- The remote copy does carry its Ash of War (investigator 1 refuted): packet 0x0C's apply (`0x1403BF6A0`, the call near `0x1403BF750`) calls
  `0x140672FE0` on the global CSGaitemImp `[0x143D70920]` with the weapon and gem ids, which creates and attaches the
  gem gaitem. Not needed by the chosen design.

Live: guest log 5964-5970 (spectating at G 00:10:50.52: items and gauges from the host's message) and host log
41345-41351 (H 00:34:32.58: the same the other way); no line about the skill on either PC. In both episodes the
watched game's items message was there on the first spectating frame.

## Decisions

From the judge's design, kept (owner decisions: show the watched skill; empty before the first message)
- **The data path**: the watched game sends its own skill id and its two HUD bytes; the spectator hands the id to the
  game's own row lookup at one hook, and the game builds the icon and name itself.
- **Rejected**: swapping r12 to the watched character (virtual calls on another character's object inside the HUD
  step with a possibly frame-old pointer, since `boss_rules::spectating()` returns its last answer when its lock is
  busy; a second hook whose stolen bytes include `call [rax+0x250]`; its grey byte would be judged by the dead
  spectator's own state).
- **Progress kind 34** (`KIND_SKILL`), text "id grey short".
- Own switch `spectate_skill`.

## Research before code (read-only; results in PORT item 117)

- A whole-image scan for branches into `0x140774BC6`..`0x140774BD2` (the function-local scan found none).
- Re-read with peek.cjs the 16 bytes at `0x140774BC5` (`49 8B 84 24 90 01 00 00 48 8B 08 8B C7 99 2B C2`), the
  prologue of `0x140D541A0` and the bare ret at `0x140D54190`.

## Changes

### `crates/unseamless-core/src/spectate.rs` (or the existing core module the items message uses)

- `pub struct Skill { pub id: i32, pub grey: u8, pub short: u8 }`; `encode` -> "id grey short"; `decode` accepts
  exactly three integers.
- `pub fn shown_skill(watched: Option<Skill>, last_shown: Option<Skill>) -> ShownSkill { Id(i32, u8, u8), Empty }`:
  a message -> it; none but one shown before for this watch -> keep it; none -> Empty. Never the own.

### `crates/unseamless-coop/src/spectate_items.rs`

- `SKILL_SITE_OFFSET = 0x140774BC5 - base`, `SKILL_SITE_PROLOGUE` = the 16 bytes above (14 stolen: four whole,
  position-independent instructions with no call; the hook's own return-address site is the return of a bare-ret
  call). `SKILL_LOOKUP_PROLOGUE` (`0x140D541A0`) and `SKILL_RELEASE_PROLOGUE` (`0x140D54190`, `C3`). A mismatch: no
  hook, one line, the box stays the player's own.
- The ilhook jmp-back callback acts only inside `around_hud_step` on the same thread (its own thread-local state, so it
  does not depend on `prepare()` succeeding for the items). `Registers.rsp` is the site's rsp (ilhook's trampoline
  starts with push rsp), as `on_format` already relies on.
  - **Capture** (alive, not spectating): read the dword at rsp+0x60 and the row at rsp+0x68 (id = -1 when the row is
    null); after the step read CSFeMan +0x1068 and +0x106A. Keep `OWN_SKILL`; update only on a change.
  - **Swap** (spectating): take the skill from the sender `Cache` picked for the watched character.
    - id >= 0: call `0x140D541A0(rsp+0x60, id)` (the game's own call on the same pair; its release is a no-op);
    - id < 0 or no message: write a null row at rsp+0x68 (the game's own empty-skill path);
    - after the step write +0x1068 and +0x106A with the watched game's bytes, or 0 with no message;
    - a shown skill is kept through a late or missing message.
- Sending: from `spectate_hud::tick` next to `spectate_items::send_due(started)`: once when a watch begins
  (`LAST_SENT` reset), then only on a change, at most 4 a second.

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `SpectateSkill` (139); `LIVE_NAMES`:
  `("spectate_skill", "while spectating, the skill box shows the watched player's Ash of War, greyed and FP-marked as theirs; empty before their first message, never your own (spectate_items.rs)")`;
  `LIVE_ON` one `true`; stamp `[defaults 2026-12-06j]`.

### `scripts/port/check-source.cjs` and the port anchors

- The three new `*_PROLOGUE` arrays.

### `docs/PORT-2.7.2.0.md`

- Item 117: the skill block, the pair, the lookup, the site and its checks, the CSFeMan fields.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `spectate_skill` | 139 | on | behaviour | the skill box shows the spectator's own skill (build 21); the message is still sent |

Stamp: `[defaults 2026-12-06j]`.

## Log lines

- `spectate_items: skill box hooked at {site:#x}` / `log::warn!` `spectate_items: the skill box reads differently at {rva:#x} — not hooked (the box stays this player's own)`
- Sender, once: `spectate_items: skill read from its own HUD step (id {id})`
- Spectator, per change: `spectate_items: sword art {id} (row found {yes|no}), grey {g}, FP mark {s}`, or `spectate_items: no skill message yet - shown empty`
- Caps: 50 lines a session.

## Failure paths (what the player sees)

- A byte check fails: the box shows the spectator's own skill, as in build 21.
- The other PC's regulation lacks the row: the game's own empty skill, logged `row found no`.
- An older build on the other PC: it logs "unknown progress kind"; this game shows an empty box while spectating.
- The pair is written only through the game's lookup or a null row, so no invented pointer reaches the HUD.

## Tests

- `spectate::tests::skill_text_round_trips`; `decode_rejects_two_and_four_numbers`.
- `spectate::tests::a_shown_skill_is_kept_through_a_missing_message`; `no_message_gives_the_empty_box_never_the_own`.
- `spectate_items::tests::a_new_watch_resends_and_an_unchanged_skill_is_not_resent` (pure send step).
- `solo_rules::live_default_tests`: `spectate_skill` at 139, on; stamp `[defaults 2026-12-06j]`.

## One-run proof

SEAMLESS-TEST-8 line: "while spectating, the skill box shows the watched player's Ash of War, greys like theirs,
follows their swap or two-handing".
1. One player dies while the other fights with a weapon whose Ash of War differs from the dead player's: the dead
   player's box shows the living player's skill; the spectator line names its id with `row found yes`.
2. The living player two-hands or swaps: the box follows within a second.
3. After the respawn the box shows the player's own skill again.

## PORT item

- Item 117 (above).

## Not doing / still unknown

Not doing
- No r12 swap; no hiding of the box (+0xF28 = 0; the simpler alternative, not chosen).

Still unknown
- What the original Seamless Co-op shows in this box while spectating (Themida-packed).
- What `0x140770F90` / `0x1403F2F20` and the stack byte at rsp+0x30 mean (the design copies the watched game's own
  byte, so it does not matter).
- Whether any branch from outside the function lands inside the site (research scan).

## Implementation notes

Built 2026-12-06 in the parallel copy `re-output/par22/spectate_hud` (built, NOT run in game; nothing here was run in a
game). Gates in that copy: `cargo test --offline --workspace`, both clippy runs with `-D warnings`, the release build,
`check-source.cjs` exit 0 with empty failures (the three new guards `matches`, `arity ok`), Cargo.lock unchanged.

Research results (static, read-only; PORT item 117):
- The whole-image scan for branches into `0x140774BC6`..`0x140774BD2` found none: its only byte-pattern hit
  (`0x140774B8B`) lies inside the 6-byte store at `0x140774B89`; no 32-bit image offset, absolute address or function
  start points into the range.
- peek.cjs: the 16 bytes at `0x140774BC5` are as the spec gives them; `0x140D541A0` starts as expected and its read of
  `[0x143D88F78]` is a rip-relative load at `0x140D541C3`; `0x140D54190` is NOT a one-byte `C3` but `C2 00 00`
  (`ret 0`), equally a bare return.

Deviations (the code's facts win; the spec's intent kept):
- `SKILL_RELEASE_PROLOGUE` is `[0xC2, 0x00, 0x00]` (the spec said `C3`).
- `SKILL_LOOKUP_PROLOGUE` covers 42 bytes, up to and with the lookup's read of the repository global, and a new data
  constant `SKILL_PARAMS_OFFSET` (`0x143D88F78`) is read before the call: with a null repository the game's lookup
  would run its own error path, so the hook does not call it (a test pins that the guard's displacement lands on that
  constant). The hook also stores the game's empty pair (id 0, null row: what `0x140D54180` stores) before the lookup,
  because the lookup leaves the row as it was when the param table is missing (the spectator's own row would stay).
- Switch index and stamp: this copy appends `spectate_skill` right after `revive_players` (index 124, 125 entries,
  stamp `[defaults 2026-12-06b]`), as the parallel build asked; the merge assigns the final index (139 in the plan)
  and stamp letter. The table's end and stamp pins moved from revive_players' test to `spectate_skill_sits_after_
  revive_players`.
- `Skill::decode` also refuses grey or short bytes other than 0 or 1 (they are written into the HUD's flags), and the
  writer writes 0 or 1 only.
- The spectator's choice of the sending game: the items' pick (`Cache.sender`) is taken from the PREVIOUS HUD step
  (the skill step is decided before the step runs, the items prepare inside the same wrapper); when the items name a
  game that has not sent a skill, the box stays empty rather than showing another game's; with no items pick, the only
  game that sent a skill. On the first spectating frame of a 3+ player session this can be one frame empty.
- The skill swap depends on the spectate target and `spectate_skill` only (review fix 1 below); capture runs whenever
  this game is not spectating (also while dead before spectating: it is still this player's own box). Spectating with
  `spectate_skill` off does neither (build 21's box). The watched game sends only while its own `spectate_hud` is on
  (spectate_hud's tick decides when it is watched), as for the items.
- The progress kind 34 is dispatched in `flag_sync::apply` next to `KIND_ITEMS`; `around_hud_step` is now a wrapper
  (skill before and after) around the unchanged item code (`items_around_hud_step`, which takes `watched` from it).
- PORT item number: the task text named it "NaN"; written as 117, the number the plan's README assigns this spec.

Review follow-up (2026-12-06, same copy; built, NOT run in game):
- Fixed (spec reviewer): the skill swap was keyed on `spectate_hud` (`watched` was None with it off, so a spectator
  with `spectate_hud` off and `spectate_skill` on captured its own box and never swapped, against the switch row).
  `around_hud_step` now hands `skill_begin` the spectate target itself, and the pure `skill_mode(spectating,
  skill_on)` decides capture / swap / leave alone by it and `spectate_skill` alone. Test
  `the_skill_box_follows_its_own_switch_not_the_hud_one`.
- Fixed (spec reviewer): the empty pair. peek.cjs reads `0x140D54180` as clearing eax and storing it at [pair] and
  [pair+8]: the game's empty pair is (0, null), not (-1, null). The swap now stores `SKILL_EMPTY_ID` = 0 and a null
  row, and a read-only guard `SKILL_EMPTY_PROLOGUE` (12 bytes at `0x140D54180`, checked at install and by
  check-source.cjs; not hooked, not called) pins that fact. Test `the_swap_stores_the_games_own_empty_pair`. The
  comment and PORT item 117 are corrected. (Capture still reports a null row as id -1: our own message encoding, not
  the game's.)
- Accepted and documented (regression reviewer): a build 21 peer logs one uncapped `unknown progress kind 34` warn per
  skill message (once per watch begin and per change of the sender's box, at most 4 a second, only while a player is
  dead or spectating), forwarded with the guest's log; its game is unchanged. Not narrowed to `asked_recently()`: a
  build 21 spectator asks too, so the noise would stay, and the first message would come later than the items'. Noted
  at `KIND_SKILL` and in PORT item 117.
- Left open (needs a live run): whether the HUD reads +0x1068 / +0x106A only after the step (the SEAMLESS-TEST-8 steps
  in PORT item 117); the SEAMLESS-TEST-8 line is written when build 22 is published (plan README).

### Merge into the repo (2026-12-06)

Merged with specs 03-13 in spec order (static: built and unit-tested, NOT run in game). Final live switch indices:
`spectate_skill` 140; stamp letter `j` (the file carries only the batch's last stamp, `[defaults 2026-12-06m]`, 145
entries). PORT item 117. Switch test: `spectate_skill_sits_after_horse_sync_nudge` (renamed from
`..._after_revive_players`; adjacency to spec 10's `horse_sync_nudge`; its end and stamp pins removed); the table's end
(145 entries) and the stamp `[defaults 2026-12-06m]` are pinned only by spec 06's
`melina_share_guest_first_sits_after_os_check_budget`. flag_sync.rs merged without a conflict (KIND_SKILL 34 is this spec's
alone).


### Build 22 review fix (2026-12-06, static, NOT run in game)

- Found: on a watch's first step the items pick is always empty (their cache is released while not spectating), so the
  "only sender" rule ran on every skill message of the run (never cleared): a third player watched earlier, a player
  who left, another session's partner. That skill was then kept for the watched character until the right message came,
  or for the whole watch.
- Now each skill message keeps when it arrived, and a HUD step with this player alive marks the time
  (`ALIVE_AT_MS`). Without an items pick only messages that arrived after that mark count (`skill_candidates`): the
  watched game sends its skill when it learns of this death. With an items pick its game's latest message counts
  whatever its age. A skill kept from one game is dropped when the items pick another (`kept_skill`; the shown skill
  keeps its sender). The items' own pick (`pick_sender`, build 21) is unchanged.
- Test `an_old_skill_message_is_never_the_watched_players`. PORT item 117.
