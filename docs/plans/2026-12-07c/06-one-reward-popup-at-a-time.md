# 06 - One reward pop-up at a time: a boss item never sticks on the guest's screen

Date: 2026-12-07 (plan; the session ran 2026-12-08 01:40-02:26 UTC). Game: ELDEN RING 2.7.2.0. All paths are relative
to the repo root. Nothing in this spec was built or run. Evidence labels as in 01.

Logs: H, G1, G2, G4 as in 01; build 22's test 8 logs (the Scion win). Each PC's own clock. K = the boss kill.

Source: the pouch_popup judge (report 5; certain on when it happens, medium on the mechanism).

Owner: "The guest got the talisman pouch, but was unable to remove it from the screen. They had to teleport to a grace
to get it removed."

## Goal

- Every reward a player gets in a session shows its pop-up, and each pop-up closes with the normal press, on both games.
- No item is dropped or blocked: an award that would open a second pop-up while one is still current waits and is
  given right after the first closes.
- The phantom helper reward the original game gives a co-op helper is kept (owner decision 7).
- The boss-clear guest probe reads the right dialog and names the buttons, so a stuck pop-up names its cause.

## What is true today

When it sticks (live)
- Only when the guest is a co-op phantom (chr type 1) at a boss kill. Both stuck cases (Margit, G2 tonight; the Scion,
  test 8, build 22) had the same sequence:
  - first the boss item: our items_both copy of lot 10000 at K+0.13 (test 8: the guest's own event-script lot 10030 at
    K+0.04);
  - then, at K+5, the original game's white-phantom helper reward: BlockClear2_1's phantom branch `0x1405F0400`, param
    row 20000, seen as flag 710650 via ghost_bypass #2. The host never gets it (its handler ran at K+5 and gave
    nothing);
  - then the phantom-only boss-clear tail: BlockClear2_2's 0xFDF and GDM+0x8C = 1 at K+7, LeaveAction1's local copy at
    K+11;
  - then the go-home load at K+15, which build 23 skips. In the original game that load ends every phantom menu.
- The pop-up stayed drawn while the pad drove the world: the guest jumped with A at K+2.5 and K+4.5 (y +1.1 m) and
  walked K+5..K+20. Only the map-travel load removed it.
- Cases that closed normally had one award each: run 1's field boss (chr type 0, no helper reward, its own K+5 repeat
  skipped as a double; it stood K+3..K+6 and moved right after A at K+6), every Melina lot-2000 copy on a phantom guest.
  On the host the pop-up appeared at about K+8, after the banner, and was modal (it stood still K+8..K+10, menu gate
  0x11).
- Godrick (G4, chr type 0): our remembrance copy and the lot 10010 copy came through award_lot 2 ms apart; outcome
  unknown (the crash of spec 01 came at K+18).

Static (checked in the listings)
- Every call of the give `0x1405618B0` adds to +0xA0 (cap 10), queues `0x14055BF70`, then always opens a new popup-menu
  dialog (`0x140811270`) and overwrites MapItemMan+0x90 with its handle.
- `0x1407F1E80` moves the current dialog (popup +0xB0) onto popup +0xD0 and bumps +0x168.
- MapItemMan's frame `0x140564B00` tracks only +0x90, through the "still current" test `0x14080EAF0` (it compares
  popup+0xB0 with the handle).

Most likely mechanism (medium-low): the K+5 helper reward opened a second dialog while the boss item's dialog was still
current (perhaps not yet drawn: on the host it showed at about K+8). The first went to +0xD0, out of input focus; the new
one took the presses, and nothing ever closed the first. The original game never takes this path (a phantom gets no boss
lot; pickups cannot stack behind a modal pop-up); our copy adds the first dialog and our skip of the go-home removes the
load that would have swept it. Not ruled out: the half-finished "phantom goes home" marks (GDM+0x8C/+0x8D,
GameMan+0xB29/+0xB59, LeaveAction1's local fade) could hold the dialog's input. The two combine.

Probe defects (static, live)
- boss_clear's guest sample uses `travel::popup_up`, which is the yes/no dialog (its only "up" tonight was the map-travel
  confirm at K+22), and counts A only. Menu gate 0x10 is the START menu (it appeared exactly while START was held), not
  the item window.

## Decisions

From the judge, kept
1. **The hold rule** (A): in a session, on both games, an award whose pop-up would open while an item dialog is current
   waits in a FIFO and is re-issued after that dialog closes. Solo stays the original game.
2. Our own copies (items_both, the gift and remembrance kinds, melina_share's give_lot users) wait the same way, so two
   copies never land in the same frames.
3. Nothing is ever dropped: the FIFO survives loads and session ends; leaving the session re-issues in solo. **And it
   survives a quit or a crash** (plan check concern 6, resolved): every held award is first written as one line to
   `held-awards.txt` beside the logs (the mod's own file, the pattern of `pending-melina.txt`: one line per held award,
   keyed by this character as melina_share keys its file, written and removed by the mod only; testers never touch
   it), and only then held. A line that cannot be written means no hold: the award runs at once (build 23), so a
   held award always has its line. The line goes when its award is re-issued. At the next in-world load of the same
   character (solo or session), the lines found are re-issued, oldest first, through the same hold rule (so they still
   wait for a current dialog), each once, as plain local awards (no copy to other players, no KIND_GIFT: the original
   session is gone; one line each). The award call's arguments are plain values (`0x140564170(MapItemMan, lot, r8d,
   r9d)`, the talk give uses 4 and 2), so a stored line can be replayed after a restart.
   The lot's pickup flag (ItemLotParam `getItemFlagId`, set by the game's own award at pickup) is set by the re-issued
   award, never before it, so the lot stays obtainable until the item is really given; the one exception is the code
   check below, and then the line on disk keeps the item.
4. B (skip BlockClear2_2's result step and LeaveAction1's local copy on a staying guest) only if research R1/R2 names a
   reader of those marks in the menu or input path; C (a safety net that closes a replaced dialog the game's way) only
   if research R3 finds its close request. Otherwise both are log only (probe P3) and the next plan decides.
5. The phantom helper reward is kept (owner decision 7), as its own pop-up after the boss item.
6. **Same-frame awards stay vanilla** (plan check concern 6, resolved): item_popup records the frame (our frame
   counter) in which the current dialog's handle appeared. A game award in that same frame passes straight through,
   as the original game gives several lots in one frame on the host (a boss's lots, a chest with two lots); only an
   award in a later frame while that dialog is still current is held. Our own copies (decision 2) are ordered whatever
   the frame. Research R6 checks what vanilla's same-frame awards do with the dialog; if they also leave a replaced
   dialog listed and yet close normally, the stacked-dialog cause (A) is weaker than stated, B's research (R1/R2)
   becomes the lead, and the PORT item and P3 say so (A still ships: it only delays a pop-up).

## Research before code (read-only, results go in PORT item 131)

- R0 (for A): MapItemMan +0x90 is cleared by `0x140564B00` when the dialog closes ("not current" means closed, not
  "never opened"); the handle is current from creation (a dialog not yet drawn behind the banner counts); byte
  landmarks for every read static.
- R3 (for A's lines and C): the popup menu's +0xD0 list layout (begin/end or count); the sweep `0x1407F0E20` and its
  predicate `0x140793880` (what removes an entry: a close animation done, a close-request flag); whether `0x1407F1E80`
  asks the replaced dialog to close; if a close-request field exists, name it.
- R1 (for B): every reader of GDM+0x8C/+0x8D, GameMan+0xB29/+0xB59 and LeaveAction1's local writes (alpha, ChrCtrl+0xE8
  bit 5, +0x1C7 bit 7, the +0x308 slot), and whether any lies in CSMenuMan / the popup menu's input path or the
  player's input gate; the open gate CSItemGetMenuMan's update reads.
- R2 (for B): what the Lua dispatcher expects BlockClear2_2 and LeaveAction1 to return when skipped, and what else 2_2
  schedules.
- R5: the helper reward's ItemLot row (param 20000 field +0x3C) and its item; canExecByFriendlyGhost there.
- Code check: whether any event script reads a lot's getItemFlagId in the frames right after its award (EMEVD
  conditions on the boss lot flags 60510 / 510030 / 520330). If one does, the pickup flag is marked at hold time (flag
  only; the item at the re-issue, and the held-award line on disk keeps the item across a quit).
- R6 (same-frame awards): from the listings of `0x1405618B0` and `0x1407F1E80`, what a second give in the same frame
  does to the first dialog (replaced onto +0xD0, or merged into the same dialog's item list +0x148); from the host's
  logs (P1 lines of the next session, and tonight's host Margit kill at about K+8: one pop-up, closed normally),
  whether a same-frame replace ever sticks. Recorded in the PORT item; decision 6 holds either way.
- R7 (the file): `held-awards.txt` beside the logs, the character key melina_share's file uses, written before the hold
  and removed at re-issue; at start, lines of another character stay untouched. The award arguments stored (lot, r8d,
  r9d, caller rva, kind) are values (checked: `gate_award_lot` reads rdx, r8, r9 as integers; `award_lot` passes 4 and
  2).
Stop rule: R0 failing (the handle is not a reliable "current") stops A and leaves the probes.

## Changes

### `crates/unseamless-coop/src/item_popup.rs` (new, reads only)

- Statics byte-checked at install: CSMenuMan `[0x143D72840]+0x80` = the popup menu (+0xB0 the current dialog, +0x168 its
  id, +0xD0 the replaced list, R3's count), MapItemMan +0x90 (the handle {ptr, id}) and +0x148 (the item-list count).
- `dialog_current() -> Option<bool>`: the same test as `0x14080EAF0` (ptr non-null, == popup+0xB0, id == +0x168). Any
  unreadable field -> None; None means "do not hold" (the original game's behaviour).
- `opened_this_frame() -> bool`: the current handle first seen in this frame (decision 6).
- `replaced_count() -> Option<u32>`.
- The dialog watch (P2) and the stranding warning (P3).

### `crates/unseamless-coop/src/flag_sync.rs`

- `gate_award_lot`: the double check stays first; then, in a session, not a re-issue (`REISSUE` thread-local set only
  around our own re-call), `item_popup::dialog_current() == Some(true)` and not `opened_this_frame()` (decision 6):
  write the line to `held-awards.txt` (decision 3; a failed write -> no hold), push (lot, r8, r9, caller rva) onto
  `HELD_AWARDS` and return 0 without the original (as `award_is_double` already returns 0).
- The held-award file: `held_path()`, `write_held(..)`, `remove_held(..)` beside the other pending files; at the first
  in-world load after start, `restore_held()` pushes this character's lines onto `HELD_AWARDS` marked `restored` (their
  re-issue runs no after-call report to other players).
- `give_lot` and `award_lot` (our own gives): the same hold, in the same FIFO, so every give is ordered.
- `tick`: pops the oldest entry and calls the hooked entry with `REISSUE` set (so ghost_bypass, the restore and the
  after-call reports run then, keyed on the stored caller rva: an event-script award -> items_both::event_lot_awarded;
  a talk give -> melina_share / KIND_GIFT), when `dialog_current() != Some(true)`, the player is loaded and present, no
  cutscene plays, and 0.5 s have passed since the dialog closed; its file line is removed after the call. A load or
  session end keeps the FIFO; leaving the session re-issues in solo.
- P1 lines in `gate_award_lot` (every award on a session game).

### `crates/unseamless-coop/src/items_both.rs`

- `tick`: a pending copy waits while `dialog_current() == Some(true)` (its own queue order kept); `COPY_GAP` stays.

### `crates/unseamless-coop/src/boss_clear.rs`

- The guest sample (K+0..K+30): `travel::popup_up` replaced by item_popup's fields (current, replaced list, item list);
  GDM+0x8D and GameMan +0xB29/+0xB59 next to +0x8C; Y and START named separately from A (`PAD_A` plus the other
  button masks); `reached` marks the item dialog going not-current.
- B (only after R1/R2 name a reader): a Retn hook on BlockClear2_2's result step, and LeaveAction1's local copy
  skipped for a session guest in another's world (chain_gate's rule), behind the existing `boss_clear_stays` switch,
  each returning what R2 says; or, if one mark alone is the hold, clear it as the map exit `0x140AFD940` does. Not built
  without R1/R2. LeaveAction1 (`0x140598E70`) is already hooked by boss_clear's `gate_leave_action`: B extends that
  hook's body and never adds a second hook at that address; the BlockClear2_2 step is a new address (check it against
  every `*_OFFSET` build 23 hooks).

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `AwardOneAtATime` (169), `ItemDialogWatch` (170); `LIVE_NAMES`:
  - `("award_one_at_a_time", "in a session an award that would open a second item pop-up while one opened in an earlier frame is current waits and is given right after it closes; a held award is kept on disk until given, so nothing is dropped, even by a quit (flag_sync.rs, items_both.rs, item_popup.rs)")`
  - `("item_dialog_watch", "probe: every award's dialog state, each item dialog's open, close and replace with the buttons pressed, and a warning for a replaced dialog left listed (item_popup.rs, boss_clear.rs)")`
  `LIVE_ON` two `true`; `LIVE_FILE_STAMP` -> `"[defaults 2026-12-07m]"`.

### `scripts/port/check-source.cjs`

- Landmarks: the +0x90 store in `0x1405618B0`, `0x14080EAF0`'s reads, the `0x1407F1E80` offsets, CSMenuMan's global
  reference; and, only if B is built, the BlockClear2_2 hook's prologue and its `RETN_ARITY` row.

### `docs/PORT-2.7.2.0.md`

- Item 131: the dialog handle, the replace path, the hold rule, the research answers.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `award_one_at_a_time` | 169 | on | behaviour | every award opens its pop-up at once (build 23); lines already in `held-awards.txt` are still re-issued at the next load (nothing held is lost by switching it off) |
| `item_dialog_watch` | 170 | on | probe | no P1-P3 lines; the boss_clear sample keeps its new fields |

Stamp: `[defaults 2026-12-07m]` (both).

## Log lines

- P1: `items: award lot {lot} mode {r8}/{r9} caller rva {x} - before: dialog current {y/n} (+0xB0 {set/none}, id {n}),
  replaced list {n}, item list {n}; after: current {y/n}, replaced list {n}`
- `items: award lot {lot} (caller rva {x}) held - an item dialog is up (id {n}); {k} waiting (kept on disk)` /
  `items: held award lot {lot} re-issued after {s} s` / `items: award lot {lot} passes - same frame as the current
  dialog (vanilla)` / `items: award lot {lot} not held - the held-award file could not be written ({why})`
- `items: {n} held award(s) found from an earlier run - re-issuing lot {lot} (local only)` (at the first load)
- P2: `items: dialog {opened|closed|replaced} after {s} s - menu gate {hex}, replaced list {n}, pad {A/B/X/Y/START/BACK},
  player moved {m} m in the last second` and `items: the dialog closed {s} s after the press {button}` (from any award
  until 60 s later)
- P3: `items: a replaced dialog is still listed after 10 s (list {n}, current {y/n}, menu gate {hex})`
- P4: boss_clear's guest sample with the fields above.
- Caps: P1 200 a session, P2 300, P3 20.

## Failure paths (what the player sees)

- The dialog read fails (None): no hold, build 23's behaviour; P1 says so.
- A held award waits longer than expected (a dialog the player leaves open): it is given when the dialog closes, or
  after the next load; nothing is lost.
- The game is quit or crashes with an award held: at the next in-world load of that character the award is given (its
  pop-up shows then); the line names it.
- The held-award file cannot be written (a full disk, a read-only folder): no hold, the award opens at once (build 23).
- Cause B holds the input even with one dialog: P2 shows a single dialog that never takes a press while the GDM /
  GameMan marks are set; the guest still has build 23's way out (a load); R1 decides B in the next plan.

## Tests

`flag_sync::tests` / `item_popup::tests` (pure)
- `hold_table` (session, dialog current, not a re-issue -> hold; REISSUE -> pass; None -> pass; solo -> pass).
- `fifo_order_and_nothing_dropped` (three awards, two dialogs; a load between keeps all).
- `dialog_current_predicate` (ptr null / ptr differs / id differs / all match).
- `own_copies_wait_too` (items_both pending copy with a current dialog).
- `same_frame_awards_pass_as_vanilla` (a second game award in the dialog's own frame passes; one frame later it is held;
  our own copies are ordered either way).
- `a_held_award_survives_a_restart` (the line is written before the hold, removed at the re-issue; a restart's lines of
  this character are re-issued once, oldest first, as local awards; another character's lines stay).
- `no_hold_without_its_file_line` (a failed write passes the award through).

`solo_rules::live_default_tests`: 169-170 on, stamp `[defaults 2026-12-07m]`, end pinned at 170.

## Proof from normal play (no test sheet)

The next boss killed with a phantom guest (any remembrance boss):
- P1 shows the helper reward (K+5) held while the boss item's dialog is current, then re-issued;
- P2 shows each dialog close after one press, and the guest's position moving only after it;
- P3 is silent; the owner reports both pop-ups closed with a press.
If P3 fires with no stacked dialog, or P2 shows one dialog that never takes a press while the marks are set, cause B is
confirmed and R1 decides its hook.

## Still unknown

- Which of the two causes held the input (or both); which pop-up stayed on screen.
- What the +0xD0 sweep removes, and whether a close request exists (R3).
- Which button closes an item dialog on the friend's PC; which menu-gate bit is the item window (0x11 on the host is the
  only candidate).
- The helper reward's lot and item (R5).

## Implementation notes

Built 2026-12-07 in a copy (par24/reward_popups), NOT run in game; PORT item 131 has the research answers.

- R0 broke A's design (the spec's stop rule): MapItemMan+0x90 is stored only when the give has a leftover that
  neither the inventory nor storage took; a normal award or pickup opens no +0x90 dialog (its entries go to
  MapItemMan's +0xA0 list and the HUD item log). The hold, `held-awards.txt`, the REISSUE queue, items_both's wait
  and `opened_this_frame` are not built; `dialog_current` / `replaced_count` became `item_popup::read()` and its
  `View` (log only). Tests hold_table, fifo_order_and_nothing_dropped, own_copies_wait_too,
  same_frame_awards_pass_as_vanilla, a_held_award_survives_a_restart and no_hold_without_its_file_line are not written
  (nothing to test). `award_one_at_a_time` ships reserved (on, gates nothing, one install line names PORT item 131).
- R3: the +0xD0 list is released whole every frame by the popup menu's sweep (no close request): C not built; P3
  is kept as a check that should stay silent.
- R1: no reader of GDM+0x8C/+0x8D or GameMan+0xB29/+0xB59 outside the map exit and save code: B not built (R2 moot);
  P4 samples the marks.
- Switch numbers: 158 / 159 with stamp `[defaults 2026-12-07h]` in this copy (the spec's 169 / 170 and `m` apply
  after the merge); the test `rejoin_retry_ends_the_table` became `rejoin_retry_sits_after_link_lifecycle`.
- P2 also watches the popup menu's top job (+0xB0 / +0x168) and MapItemMan's item list, since the +0x90 dialog is
  rare; its pad names come only when input.rs's capture is already on (on a guest boss_clear installs it), otherwise
  `pad unknown (no capture)`.
- P4's `reached` follows the item dialog OR the popup job going away (the item dialog alone would rarely be up); the
  yes/no dialog (travel's read) stays beside it.
- No hook was added, so check-source.cjs needed no edit: the `POPUP_*_PROLOGUE` landmarks are found by name.

Review of the build (2026-12-07, same copy, static only; NOT run in game):

- Part A (the implementer's not_done list): A, its hold tests and C stay unbuilt, for the research reasons above (R0's
  stop rule, R3's whole-list sweep); nothing of them can be done without a signal the game does not have. B stays
  unbuilt, but as UNDECIDED: R1 found no reader of the GDM / GameMan marks, while LeaveAction1's local marks were never
  charted (finding 2 below). The live halves (R6 on the host, which pop-up stayed on screen) wait for the next boss kill
  with a phantom guest.
- Finding 1 (fixed): the probes read only the +0x90 dialog (rare: a give with a leftover) and the popup menu's top job.
  R1's lead was charted (PORT item 131, "R1, the item-get queue"): the object at `[0x143D73440]` keeps a queue of
  item pop-up entries at +8; its frame `0x14077B270` keeps `[CSMenuMan]+0x19C` at 1 while the queue is not empty,
  hands out one entry at a time only while bit 9 of the main player's `[[[chr+0x58]+0xC8]+0x1C]` is clear and
  `0x140A673D0` (id 0x1130) agrees, and clears +0x19C when the queue is empty. `item_popup::View` now carries the queue
  (head set), +0x19C and the hold bit (`read_with_player`, outside the award hook); P1's parts, P2's lines and P4's
  sample end with `item-get queue waiting|empty (menu+0x19C n, hold bit 0|1|?)`; P2 reports `item-get queue filled` /
  `item-get queue emptied` (an emptying counts as a close for the press line); P4's `reached` also follows the queue
  going away. Six new landmarks (`POPUP_GET_*_PROLOGUE`, 17 in all), checked at install and by check-source.cjs.
  Tests `the_item_get_queue_fills_and_empties`, `the_item_get_queue_text_names_the_flag_and_the_hold_bit`, the
  extended landmark, sample and award-line tests. What the handed-out entry opens on screen is still not charted.
- Finding 2 (fixed as log; research left open): R1's LeaveAction1 part is not finished (readers of ChrCtrl+0xE8 bit 5,
  +0x1C7 bit 7 and the +0x308 slot). P4's guest sample now reads those marks on the guest's own player (`own alpha a
  fade speed s fade bit 0/1 ChrCtrl+0xE8 bit 5 0/1`, the same reads as the host's copy samples; the +0x308 slot is not
  read, its layout is not charted). PORT item 131 says B is undecided. Test
  `the_guest_sample_names_its_own_fade_marks`.
- Finding 3 (fixed): P2 named buttons only when the capture was already on (a guest's boss window). The first award
  window on any game in a session now asks for input.rs's read-only XInput capture through boss_clear's
  `start_pad_capture` (made `pub(crate)` with the asker's name in its line; once a process; without the overlay it
  never blanks the pad), so the host's lines and a guest's non-boss awards name buttons and write the press line.
  Presses before the capture is up read `unknown (no capture)`. `item_dialog_watch` off: no capture asked by this probe.

**Merged into build 24 (2026-12-07):** `award_one_at_a_time` 169 (reserved) and `item_dialog_watch` 170, stamp
`[defaults 2026-12-07m]`; `item_dialog_watch_ends_the_table` pins adjacency to `grace_gate_clear` and 170. The table's
end (184 entries) and the final stamp `[defaults 2026-12-07u]` are pinned by the combat batch's
`parry_claim_watch_sits_after_smooth_enemy`; gates run on the merged tree (PORT item 131).
