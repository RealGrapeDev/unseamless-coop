# 15 - Spectating: a swap on the watched game flashes the spectator's slot the game's own way (226 built)

Date: 2026-12-09 (plan; research 2-3 done the same day, static). Labels and clock as in 01.

Source: open item since build 25 ("no swap highlight while spectating"); build 26 shipped 226
`spectate_swap_highlight` reserved with an own-slot probe (PORT 169). 225 `spectate_ammo` worked (hidden path). Owner,
build 26: "When spectating, the items don't get updated like they're swapping to them, it just instantly updates
without the highlight."

## Goal

When the watched player swaps a weapon, spell or quick item, the spectator's HUD plays the game's own swap flash on that
slot. Our own short cue only where the game's flash cannot be started.

## What is true today

- LIVE b26 (225): version-2 items messages both ways (H 05:02:26, 05:02:51; G 05:02:44), "ammo ... hidden (none)"; the
  guest spectated the host from G 05:02:33 with the host's HP/FP/stamina. Hidden was right (the host had swapped away
  from its bow at 05:00:02). The ammo-shown path is not exercised.
- LIVE b26 (226 probe): 10 own-slot changes on both games; 8 moved none of the slot's 0x150 bytes in the next 1 s; 2
  moved a few (host slot +0x4B0 at 05:00:02: +0x9c x11, +0x9d x6; guest slot +0x600 at 04:45:54: +0x143 x3, +0x44,
  +0x45, +0x128). Spectator side not exercised (the host never swapped while watched).
- STATIC (PORT 169 R5): no change compare or animation start in the HUD step 0x140773DB0 or the slot formatter
  0x140775E40. Still true: the flash is not started there. It is started by one argument they pass along (below).

## What starts the highlight (STATIC, research 2-3, 2026-12-09; read-only, listings not in the repo)

The chain, per frame, on the game thread:

1. The HUD model update 0x140772F00 (the HUD step's only caller) first runs the HUD's own d-pad component 0x1407769E0
   on `hud + 0x4E60`, then the HUD step 0x140773DB0 on `hud` (the same guard: WorldChrMan and its main player).
2. 0x1407769E0 clears its one-frame pulse bytes at the start of every frame, then sets them from THIS game's own pad
   presses (its own gates; spell and quick item only when the player passes three state checks):
   - `hud + 0x4E68` quick item, `hud + 0x4E69` spell: 1 or 2. The component also cycles the selection itself here
     (the player's spell / quick item selection objects at `[[0x143D64FB8] + 8] + 0x530 / + 0x538`); 2 is set on the
     path that calls the selection's helper with -1, 1 on the other two (which press is which: not read).
   - `hud + 0x4E6A` (weapon slot +0x4B0), `hud + 0x4E6D` (weapon slot +0x600): 1 on the press only. The weapon itself
     changes later, through the character's own swap animation.
   - Each press also sets its owner's +0xAF4 (the HUD's wake flag) and plays the HUD switch sound (0x140816200).
   `hud + 0x4E6B / + 0x4E6C` are neither cleared nor set there. Whole-image scan: only the HUD step reads
   0x4E68..0x4E6D; `hud + 0x4E60` appears only in the update, the HUD set-up (0x14076B9E0) and one large function.
3. The HUD step passes that byte as the slot formatter's SECOND argument (the "select byte", dl) for the four slots:
   quick item +0x2C0 <- +0x4E68, spell +0xD0 <- +0x4E69, +0x4B0 <- +0x4E6A, +0x600 <- +0x4E6D (with an item and the
   empty call alike). The two ammo slots and the pouch pass 0.
4. The formatter stores it unchanged at slot +0x143 (next to +0x140 = its third argument, usable, and +0x142 = FP
   short). It keeps no state.
5. The HUD view (0x1408CA1C0 -> 0x1408D1F50, model = `hud + 0x80`) updates each slot's icon view (0x1408D3760 weapons,
   0x1408D3970 spell and quick item, both through 0x1408D37C0). Slot +0x143 == 1 -> it plays the label "Normal" on the
   slot's "Flash" clip (icon view +0x338, set up by 0x1408D3480; the label call 0x14074ACE0 is the movie clip's
   go-to-and-play); == 2 -> "Selected"; 0 or anything else -> no call, the clip plays on. That is the highlight.

So the highlight is a ONE-FRAME pulse of the select byte, driven by this game's own d-pad presses. On the spectator the
pulse is the spectator's own (0 when it presses nothing), so the watched player's swaps only replace the item. It is
not an item-id compare, not a swap request of the character, not PlayerGameData's selected-slot indices.

The b26 probe agrees: the guest's +0x143 x3 are pulses (0 -> 1 -> 0, with a second press); the host's +0x9c/+0x9d sit
in the slot's text block (+0x88) and are not the trigger. Eight probes saw nothing because a weapon's item changes after
its press (the swap animation), so the pulse came before the probe started; the flask 1001 -> 1000 change (the last
charge used) and the quick item added in the menu were no presses.

Side finding (STATIC, medium): the view names slot +0x4B0 "LeftWep" and +0x600 "RightWep" (PlayerHUD set-up
0x1408D0420: model +0x428 -> view +0x2040 "PlayerHUD/ItemPanel/LeftWep", model +0x578 -> view +0x2848 ".../RightWep").
spectate_items' `SLOTS` names them the other way round; the b26 ids fit the view (shields at +0x4B0). Log names only.

Confidence: high that slot +0x143 (the formatter's second argument) starts the flash and that only the d-pad component
sets it (the whole chain read end to end). Medium that one forced frame looks exactly like the game's own (the game's
own pulse is one frame too; not run in game).

## Decisions

1. The game's own flash (226 built): on the spectator, in the formatter hook spectate_items already runs, the swapped
   call for a slot gets select byte 1 on the first HUD step after that slot's kept descriptor was rebuilt for a change
   of the SAME watched character (`slot_changed`), and 0 on every other swapped call of the four slots. 1 ("Normal") for
   all four slots: the weapons' only value and the spell / quick item forward value. No flash when a watch begins, the
   watched character changes, or a message gap refills the same items.
2. The spectator's own presses no longer flash the watched slots (the 0 above): while the watched items are shown, a
   spectator's d-pad press would flash a slot whose item does not change.
3. Fallback, automatic (no owner switch): after the step on a flash frame the hook reads its own HUD byte slot +0x143
   back. 1 -> the game's flash was handed over (logged). Anything else (another call formatted the slot after ours) ->
   our cue for that change: the slot shows empty for 6 frames (an empty descriptor through the same formatter call),
   then the new item; once per change; logged. If the first playthrough shows no flash although the line says it was
   handed over, the next build makes the cue the default (no switch for the owner).
4. Retired: build 26's own-slot byte probe (answered) and the wider probe planned here (not needed).

Guards: switch 226 on; spectating (`Step::Swap`) with a kept descriptor for that slot; the formatter's slot pointer
equal to `hud` + one of the four slot offsets (as today); `FORMAT_PROLOGUE` as today; only the low byte of rdx changes.
Nothing else is written: not the player, its equipment, the d-pad component (`hud + 0x4E60..`), its owner's +0xAF4
or the sound.
The game's own call writes the byte into our own HUD element. The watched game sends nothing new: no message change,
works with a build 26 watched player. Off (226 off): rdx untouched, build 26 behaviour.

Timing: weapons flash when the new item arrives (the message on change), not at the watched player's press (the game's
own flash leads the icon change by the swap animation). Spells and quick items change at the press, so they flash at
about the same moment as on the watched game.

## Research before code (PORT item 184)

1. The wider live probe: dropped (decision 4); the static research answered it.
2. Done (above): the d-pad component 0x1407769E0 is the only source; calling it on the spectator is NOT safe (it reads
   this game's own pad and cycles this player's own spell / quick item selection), so the design hands the byte to the
   formatter call instead.
3. Done (above): slot +0x143 is the select byte; +0x9c/+0x9d are text bytes.
Stop rule: none left for decision 1; decision 3 covers a failed read-back.

## Changes

- `crates/unseamless-coop/src/spectate_items.rs`: `SELECT_AT = 0x143`, `FLASH_SELECT = 1`; in `on_format`'s swap branch
  for the four slots set the low byte of rdx (the flash value or 0) from the pending flash; mark a slot's flash pending
  when its kept descriptor is rebuilt for a change of the same watched character; the read-back after the step and the
  cue fallback; retire the own-slot byte probe; `SLOTS` names: +0x4B0 "left weapon", +0x600 "right weapon".
- `crates/unseamless-core/src/spectate.rs` (pure): `swap_flash(same_watch, changed, flash_pending) -> FlashState`
  (Flash / Quiet), `swap_cue(frame, changed_at) -> CueState` (the fallback).
- `crates/unseamless-coop/src/solo_rules.rs`: 226 reserved -> built, its install line.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `spectate_swap_highlight` | 226 (reserved -> built) | on | behaviour | build 26: a watched swap just replaces the item |

No stamp (reserved -> built, same default).

## Log lines

- `spectate_items: watched slot {name} changed ({a} -> {b}) -> game flash (select 1 handed over, read back 1) | our cue
  (6 frames, read back {v})` (40 a session).
- `spectate_items: own d-pad flash masked on the watched slots` (once a session, the first masked frame with a byte the
  game set).

## Failure paths

- The read-back fails: our cue for that change (decision 3).
- A one-frame flash too short to see: the game's own is one frame of the same byte; the playthrough answers it.
- The cue hides an item the spectator wants to read: 6 frames (0.1 s) only, and only in the fallback.

## Tests

`spectate::tests`: `a_change_of_the_same_watch_flashes_once`, `a_new_watch_does_not_flash`, `no_change_no_flash`,
`a_second_change_flashes_again`, `a_failed_read_back_cues_six_frames`;
`spectate_items::tests::the_select_byte_sits_at_0x143` (with the four slots' offsets);
`solo_rules::live_default_tests::spectate_swap_highlight_is_built`.

## Proof from normal play

Any spectating while the watched player swaps: the slot flashes as on the watched game; the watched-slot line says
"game flash" (or names the cue and the byte read back).

## Still unknown

- Whether one forced frame of the byte looks the same as the game's own pulse (the playthrough); the ammo-shown path of
  225 (watching a player who holds a bow).

## Implementation notes

Built 2026-12-09 (build 27), NOT run in game. PORT item 184. Switch 226 `spectate_swap_highlight`: reserved -> built,
same index, name and default (on), no stamp; its enum doc and LIVE_NAMES text name the built behaviour, its
`#[allow(dead_code)]` is gone, `live_spectate_swap_highlight()` is new, the install line says on/off.

- Research: the plan's static reading re-checked at build time (the formatter keeps dl in r15b and stores it at +0x143;
  the step passes 0x4E68..0x4E6D as dl). No stop rule.
- spectate_items: `SELECT_AT = 0x143`, `FLASH_SELECT = 1`, `EMPTY_DESC = 6` (the cache room grows to 7: the empty
  descriptor for the cue is built with each rebuild). `prepare` marks a slot's flash pending when its kept descriptor
  is rebuilt for a change of the same watch (same character, same sending game, both from its message) through
  `swap_flash`; a pending flash or cue of the same character is carried through rebuilds. `flash_plan` (before the
  step: the flash and cue bits, its own frame count) and `flash_after_step` (the read-back, the cue start, the lines).
  `on_format` sets only the low byte of rdx for the four slots: 1 for a flash, else 0 (masking the spectator's own
  pulse; `own d-pad flash masked` once a session). The ammo slots keep 0; changes there, with the switch off or
  outside the same watch, keep a "no flash (why)" line. Build 26's own-slot byte probe is removed. `SLOTS` names follow
  the view (log names only).
- Core: `FlashState`, `swap_flash`, `CueState`, `swap_cue`, `CUE_FRAMES`.
- Deviation: the core functions take the slot's pending flag and a cue start frame as the spec names them; the frame
  count is the spectating HUD steps counted in spectate_items (not a game frame counter).
- Tests: `spectate::tests::a_change_of_the_same_watch_flashes_once`, `a_new_watch_does_not_flash`, `no_change_no_flash`,
  `a_second_change_flashes_again`, `a_failed_read_back_cues_six_frames`;
  `spectate_items::tests::the_select_byte_sits_at_0x143`; `solo_rules::live_default_tests::spectate_swap_highlight_is_built`
  (and `spectate_swap_highlight_sits_after_spectate_ammo` now checks the built text).
