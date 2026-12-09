# 16 - Spectating: the watched player's pouch shows while they hold its button (236)

Date: 2026-12-09 (plan; research done the same day, static). Labels and clock as in 01.

Source: owner, 2026-12-09: "when the spectated player holds their pouch button, the [spectating] player should be able
to see their pouch". Today `spectate_items.rs` says "The pouch shows only while its button is held; it keeps this
player's own items." Closest neighbour: spec 15 (the same HUD step, formatter and view chain).

## Goal

While spectating, the HUD's pouch panel opens and closes with the watched player's own pouch button and shows the
watched player's four pouch items, drawn by the game's own panel and slot formatter. The spectator's own pouch,
equipment, inventory and pad are never changed; its own pouch button opens nothing while it spectates.

## What is true today

- LIVE b26: the four bottom-left slots, the ammo element (225) and the skill box show the watched player; the pouch is
  this player's own and opens only with this player's own button (nothing logs it).
- Another player's pouch never reaches this game (no game packet carries it; `spectate_items` header), so the watched
  game has to send it, like the four slots (kind 28) and the skill box (kind 34).

## What shows the pouch (STATIC, 2026-12-09; read-only, listings not in the repo)

1. The shown state is ONE byte, `hud + 0xC0`, written by the HUD step 0x140773DB0 every frame (its pouch block,
   0x140774F89..0x14077523E):
   - first a gate, 0x140E581D0() (an Arxan-wrapped function: not readable statically). False -> `hud + 0xC0 = 0` and
     the whole pouch block is skipped (the four pouch slots are not formatted that frame).
   - the hold: this game's own pad (an input object on pad 0) asked whether input action 11 is held (0x140E2CA20; 11 is
     `EventAction` in the SDK's pad enum: the pouch button), and only when the menu state at `[0x143D72840] + 0x1C`
     (bit 1 ignored) and `+ 0x32C` are 0, 0x140552BA0 on `[0x143D6E650]` is false and the player's own 0x1403F4A90 /
     0x1403F2F20 are false (the d-pad component asks the same). Held: the timer `hud + 0x59A0` += frame time; else it
     is set to 0.
   - `hud + 0xC0 = (timer > 0)` (seta: exactly 0 or 1). No threshold: the panel opens on the first held frame.
2. The pouch's four slots: `hud + 0x9E8 + i * 0x150`, i = 0..3 (the loop sets r14 = `hud + 0xB29`, slot = r14 - 0x141).
   Each frame the gate passes (held or not) the step builds each slot's descriptor with the slot-item helper
   0x1407C6530 (already guarded as `SLOT_ITEM_OFFSET`) for equipment index 0x20 + i (32..35 = EquipItemData
   `pouch_slots[0..3]`; the quick slots are 0x16..0x1F), and formats it with the SAME slot formatter 0x140775E40:
   select byte 0 (xor edx, edx: never a flash), usable from 0x140771080 (the quick item's check), the player's FP,
   the same PlayerGameData sixth argument. After each call it writes slot + 0x141 ("not in the inventory") =
   !0x1407C7330(view, descriptor). Pouch slots 4 and 5 are never on the HUD.
3. The view (0x1408CA1C0 -> 0x1408D1F50, model = `hud + 0x80`, so `hud + 0xC0` is model + 0x40) shows
   "PlayerHUD/ItemPanel" (the four normal slots, view + 0xAA0) when the byte is 0 and "PlayerHUD/ItemPanel2" (the
   pouch, view + 0x4800, fade at + 0x4868) when it is 1, and updates "ItemPanel2/Item_%d" (view + 0x48D0 + i * 0x808)
   from model + 0x960 + i * 0x150 = the four pouch slots (names from the PlayerHUD set-up 0x1408D0420).
4. Writers and readers: in the HUD model update 0x140772F00, the step and 15 other functions it calls (0x1407768C0
   not read), only the step's pouch block touches `hud + 0xC0` and `hud + 0x59A0`. The HUD d-pad component
   0x1407769E0 reads only its own fields and the pad (no access below `hud + 0x4E60`), so the pouch's item use on
   d-pad presses does not depend on the HUD byte.

So: the panel is the view's reaction to one 0/1 byte the step recomputes each frame from this game's pad, and its four
slots are formatted by the formatter spectate_items already hooks. Nothing in it is item-id compares or player state.

Confidence: high on the byte, the four slots, the indexes and the formatter call (read end to end). Medium-high that
writing the byte after the step opens the panel exactly as the game's own hold (the view reads only that byte; the
step overwrites it next frame, so nothing sticks). Unknown: the gate 0x140E581D0 (covered by decision 4).

## Decisions

1. The watched game sends its pouch (switch 236 on, the same watch as the items: `send_due`): the four pouch slots'
   (item id, count) captured in the formatter hook's Capture branch (descriptor +0x4C / +0x54, as the four slots), and
   its own `hud + 0xC0` read after its own step (held). Without a HUD capture for 2 s: the items through 0x1407C6530
   (index 32..35, as `own_quick`), held 0.
2. Message: the items family's version 3, carried as its own progress kind 76 `KIND_POUCH` (`3 held id n id n id n id
   n`, 10 integers). Kind 28 stays byte-identical (version 1/2): build 26's decoder accepts exactly 8 or 14 integers and
   logs every other shape as unreadable (uncapped) and drops the four slots with it, so the pouch cannot ride inside
   kind 28. A build 26 game logs `unknown progress kind 76` at most 3 lines a session (UNKNOWN_KIND_MAX) and ignores it.
   Build 27's pouch decoder takes 10 integers with marker 3, or more with a marker above 3 (a later build's tail
   ignored). Sent when a watch begins, on any change of held or the four pairs, at most 10 a second (a change inside
   100 ms goes out at the next tick: the last state is never lost), and once a second while held (the refresh).
   `progress::wakes_driver` also for kind 76 (a pouch use is short).
3. The spectator (switch 236 on, `Step::Swap`, the pouch message from the SAME sender the items cache picked for this
   watched character):
   - in the formatter hook, each of the four pouch calls (rcx = `hud + 0x9E8 + i * 0x150`) gets our kept descriptor
     (built once per change of the four pairs by the game's builder 0x140848B70 / empty 0x14076F470, as the four
     slots; its own small cache, so pouch changes never count as a swap for spec 15), usable 1, the watched FP;
     rdx stays 0;
   - after the step: the four pouch slots' +0x141 = 0, and `hud + 0xC0` = 1 when the message says held and its last
     held message is under 2.5 s old (HELD_STALE), else 0.
   - Writing 0 also masks the spectator's own pouch button (its own items would show as if they were the watched
     player's). The timer `hud + 0x59A0` is not written.
4. The step skipped the pouch block (its gate) on a frame where held is to be shown: we format the four pouch slots
   after the step ourselves, with the PlayerGameData the step passed the other slots this frame (as `ammo_after_step`
   does for ammo), then write the byte. No PlayerGameData captured this frame -> byte 0 (nothing shown).
5. No pouch message from the picked sender (a build 26 watched game, 236 off there, none yet), or items from this
   game's copy only (`from_here`): pouch hidden, byte 0, slots untouched. A new watch, another watched character or
   another sender forgets the pouch.
6. Fallback B (decision of the stop rule below, or automatic when the view landmark fails at install): no shown-byte
   write at all; while the watched player holds, the four normal slots' calls get the four pouch descriptors instead
   (Item_i -> the normal slot of the same d-pad direction, research 3), select byte 0, no spec 15 flash; on release the
   normal items return.

Rule: the game's own panel and formatter draw the watched pouch; this game's own pouch, equipment, inventory, pad, the
d-pad component and its selection objects are never touched; the only writes are our arguments to the game's own
formatter calls and two kinds of HUD bytes after the step (slot +0x141, `hud + 0xC0`), every frame, overwritten by the
step's own values the next frame.

Guards: 236 on and `spectate_items` on with the formatter hooked (`FORMAT_PROLOGUE`, as today); install-time read-only
landmarks: the step's pouch block (`STEP_POUCH_LANDMARK` at 0x1407750F0, 32 bytes: the timer read, the compare, the
store to +0xC0, r14 = +0xB29, index 0x20) and the view's shown test (`VIEW_POUCH_LANDMARK` at 0x1408D2332, 11 bytes:
model + 0x40 == 1 -> view + 0x4800). Step landmark mismatch -> no pouch at all (logged). Only the view landmark
mismatches -> fallback B. Slot pointer equal to one of the four pouch offsets; `Step::Swap`; the message sender equal
to the items cache's sender; the byte written only as 0 or 1. Off (236 off): no capture, no send, no swap, no write:
build 26 (the spectator's own pouch with its own button).

Timing: the panel opens on the spectator about 0.1-0.25 s after the watched player's press (one driver tick plus the
link) and closes the same after release; a stale hold closes after 2.5 s.

## Research before code (PORT item 185)

1. Other readers of the shown byte: a whole-image scan for functions that load the PlayerHUD view's model pointer
   (view + 0x60) or `hud + 0x80` and read byte +0x40 / +0xC0, beyond 0x1408D1F50. Stop: a reader that changes play
   (input routing, item use, the camera) -> fallback B (decision 6) by default, logged at install.
2. Done (above): the byte, the timer, the four slots and their indexes, the formatter call, the view panels, the
   d-pad component's independence.
3. Which ItemPanel2/Item_i is which d-pad direction (only for fallback B): from the PlayerHUD set-up's layout or the
   d-pad component's pouch-use path (0x1407769E0, the index it uses per direction). Stop: not found -> B maps i = 0..3
   to spell, right weapon, quick item, left weapon (up, right, down, left), and its log line names the guess.
4. The gate 0x140E581D0: not readable statically (Arxan). Decision 4 covers it; the frame counts in the log answer how
   often it skips.
Stop rule for the main path: research 1. No answer needed from the owner.

## Changes

- `crates/unseamless-core/src/spectate.rs` (pure): `PouchMsg { held, slots: [(i32, i32); 4] }` with `encode` /
  `decode` (`POUCH_V3 = 3`); `pouch_send(started, now_ms, last: Option<(PouchMsg, sent_ms)>, msg) -> bool` (change,
  100 ms cap, 1 s refresh while held); `pouch_show(switch_on, msg: Option<(PouchMsg, held_age_ms)>) -> PouchShow`
  (`Own` = switch off, `Hidden` = no message, `Watched { held, slots }`), `HELD_STALE_MS = 2500`.
- `crates/unseamless-coop/src/spectate_items.rs`: `KIND_POUCH = 76`; `POUCH_SHOWN = 0xC0`, `POUCH_SLOTS = [0x9E8,
  0xB38, 0xC88, 0xDD8]`, `POUCH_INDEX = 0x20`; the two landmarks and the install line; Capture: the four pouch pairs and
  the shown byte after the step (`finish_capture`), the 2 s poll path through `SLOT_ITEM_OFFSET`; `send_pouch_due`;
  `on_pouch` (received by sender with arrival time); `PouchCache` (chr, sender, pairs, four descriptors; released with
  the items cache); `Step::Swap` gains the pouch show; `on_format` swaps the four pouch calls; after the step the +0x141
  bytes and `hud + 0xC0`, the after-step format of decision 4, fallback B; the header line about the pouch rewritten.
- `crates/unseamless-coop/src/spectate_hud.rs`: `send_pouch_due(started)` next to `send_due` / `send_skill_due`.
- `crates/unseamless-coop/src/flag_sync.rs`: dispatch kind 76 to `spectate_items::on_pouch`; `kind_name` "pouch".
- `crates/unseamless-coop/src/progress.rs`: `wakes_driver` also for kind 76.
- `crates/unseamless-coop/src/solo_rules.rs`: `SpectatePouch` (236), `live_spectate_pouch()`, its `LIVE_NAMES` text,
  the end pin and the stamp `[defaults 2026-12-09r]`.
- `docs/PORT-2.7.2.0.md`: item 185 (the landmarks, research 1 and 3 answers).

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `spectate_pouch` | 236 | on | behaviour | build 26: no pouch sent; the spectator's own pouch, its own button |

Stamp `[defaults 2026-12-09r]`.

## Log lines

- `spectate_items: pouch landmarks step {ok|mismatch}, view {ok|mismatch} -> pouch panel | pouch in the four slots
  (fallback B) | no pouch` (install, once).
- `spectate_items: pouch sent to the watching player: held {0|1}, {id x n, ...} (kind 76, items version 3)` (on held
  changes and item changes, not the refreshes; 40 a session).
- `spectate_items: the watched player's pouch {shown|hidden} ({held, message {age} ms old | released | stale after
  2.5 s | no pouch message: its game sends none (build 26 or 236 off)}): {id x n, ...}` (each change; 40 a session).
- `spectate_items: own pouch button masked while spectating` (once a session, the first frame the step wrote 1 and we
  wrote 0).
- `spectate_items: the HUD step skipped the pouch slots (its own gate); the watched pouch formatted after the step
  ({n} of {m} shown frames so far)` (once, then a count line at watch end).
- On a build 26 peer: `flag_sync: unknown progress kind 76` (at most 3 a session; expected).

## Failure paths

- A late or lost release: the 1 s refresh stops, the panel closes 2.5 s after the last held message.
- The gate skips the block: decision 4; no PlayerGameData this frame -> nothing shown that frame.
- The panel does not open although the line says shown (research 1 missed a condition, or the HUD's "Auto" display
  hid it): the playthrough answers; the next build takes fallback B (no owner switch).
- A build 26 player on either side: decision 2 and 5; kind 28 unchanged, the four slots keep working.
- The spectator holds its own pouch button: masked (0); its own d-pad use of pouch items is the game's, untouched.

## Tests

`spectate::tests`: `a_pouch_message_round_trips`, `the_items_message_is_unchanged_by_the_pouch` (kind 28 encodings
byte-identical to build 26's), `a_pouch_message_needs_marker_3_and_a_held_of_0_or_1`, `a_later_pouch_tail_is_ignored`,
`the_pouch_is_sent_on_change_capped_and_refreshed_while_held`, `a_stale_hold_hides_the_pouch`,
`no_pouch_message_masks_the_own_button`, `the_switch_off_is_build_26`;
`spectate_items::tests`: `the_pouch_slots_are_the_steps_loop` (0xB29 - 0x141 = 0x9E8, stride 0x150; the view's
model + 0x960 + 8 with model = `hud + 0x80`), `the_pouch_progress_kind_is_free` (with 73-75),
`the_pouch_landmarks_cover_the_shown_byte`;
`solo_rules::live_default_tests::spectate_pouch_is_on`.

## Proof from normal play

Any spectating while the watched player holds the pouch button: the pouch panel opens on the spectator with the
watched player's four items and closes on release; the lines "pouch sent ... held 1" (watched game) and "pouch shown
(held ...)" (spectator) pair up.

## Still unknown

- The gate 0x140E581D0's meaning (decision 4 covers it); whether the HUD's "Auto" display mode keeps the panel faded
  (the game's own hold sets no wake flag in the step); which Item_i is which d-pad direction (fallback B only).

## Implementation notes

Built 2026-12-09 (build 27), NOT run in game. PORT item 185. Switch 236 `spectate_pouch` (on), appended at the end of
Live, LIVE_NAMES and LIVE_ON (237 entries), stamp `[defaults 2026-12-09r]`. The end pin is
`spectate_pouch_ends_the_table` (the spec's `spectate_pouch_is_on`, named by the table's convention); the old pin
`melina_face_here_ends_the_table` was renamed `melina_face_here_sits_after_crit_hit_no_release`, and every doc
reference in solo_rules.rs now names the new pin. `live_spectate_pouch()` and an install line are new.

- Research 1 (static): the only functions using the pouch's own fields are the step, the HUD set-up, the view's
  set-up, constructor and update, and one large zero-filling function; no reader that changes play -> the main path.
  Research 3: not found -> fallback B's guess (up, right, down, left = spell, +0x600, quick item, +0x4B0), named in its
  lines. Both landmarks match (check-source).
- Message: kind 76 `3 held id n id n id n id n` (`PouchMsg`, `POUCH_V3`); a later marker above 3 with 10 or more
  integers is read, its tail ignored. Kind 28 unchanged. Note: a kind 28 version 2 text would also parse as a "later"
  pouch shape; the two never meet (each has its own progress kind).
- Watched game: capture in the formatter hook (the four pouch calls) and the shown byte after its own step
  (`finish_pouch_capture`; a skipped block keeps the last pairs with held 0); the 2 s fallback reads the pouch slots
  through `SLOT_ITEM_OFFSET` (index 0x20 + i; `own_quick` now shares `slot_item`). `send_pouch_due` from spectate_hud's
  tick (`pouch_send`: new watch, change, 100 ms cap, 1 s refresh while held). `progress::wakes_driver` takes kind 76.
- Spectator: `pouch_plan` (before the step: the items cache's sender for this character, `pouch_show`, its own
  `PouchCache` built per change of the pairs, released with the items cache or on another character / sender),
  `on_format_pouch` (our descriptor, usable 1, watched FP, select 0), `pouch_after_step` (slots' +0x141 = 0, the
  after-step format when the step's gate skipped a held frame, the byte 0/1). Fallback B in `on_format`'s normal-slot
  branch. flag_sync dispatches kind 76 to `on_pouch`; `kind_name` "pouch".
- Deviation: the "skipped" count line is written when the watch ends (the items cache released), not per frame.
- Tests: as listed in the spec, with the end pin named `spectate_pouch_ends_the_table`.
