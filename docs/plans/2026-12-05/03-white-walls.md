# 03 - The white multiplayer walls (P2): keep them down in a session

Date: 2026-12-05. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.

## What the owner saw

Build 19 (and test 3, build 16): white walls in doorways of the Stranded Graveyard. The owner's answer to the
judge's questions (2026-12-05, word for word): "there was not a statue next to it, it wasn't one of the stonesword
key fogwalls. It was on both of our screens. It appeared to the fogwall that prevents multiplayer from exploring
the map together." Test 3: it appeared "as soon as they spawned in".

So it is not the imp-statue seal and not a boss fog. It is the game's own multiplayer area wall, the one ELDEN RING
raises in co-op where players may not go on together. Owner rule: "Nothing should be blocked because it's
multiplayer."

## What is true today

What raises the walls (static, high confidence on the code path)
- No event script raises them. They are assets whose `AssetEnvironmentGeometryParam` row (param index `0x45`,
  looked up at `0x140D256F0`) has byte `0x102` bit `0x04` set: the paramdef field `isCreateMultiPlayOnly` (behavior
  type `+0x0D` must not be 1).
- The asset info builder `0x1406C6120` (at `0x1406C66A6`) turns that bit into a `1` at the asset's `+0x19C`.
- The enable decision `0x1406CAF30` (`0x1406CAFC5`..`0x1406CAFDB`) turns such an asset off whenever its block's
  multiplay mode byte (`+0x18E`) is 0. So these walls, and their collision, exist only while the block is in
  multiplay mode.
- The mode is decided every update by `CSWorldGeomManImp` (instance pointer at `0x143D70C38`) in `0x1406D8560`
  (called from `0x1406D44F0`, from `0x140624710`). It is 1 unless the party's player count is exactly 1, the
  region-multiplay predicate `0x1409FAAB0` is false and no Colosseum quick match runs (`[CSNetMan]+0xB0`, states
  1-5 and 8-11). A change is stored at `+0x194` and pushed to every loaded block (`0x1406A7170`, applied by
  `0x1406B11E0`), which re-runs the enable decision for every asset. New blocks copy the manager's mode
  (`0x1406A38B1`).

Why it fits everything seen (inferred)
- Both screens: each game computes its own mode from its own player count.
- "As soon as they spawned in": a game's count becomes 2 when the other player's entry is added.
- No prompt, no statue: it is an asset, not an event.
- No host script answer changed when the guest arrived (judge, live: the host's last world-condition line is
  18:56:33; test 3 the same): no script is involved.
- What is not proven: that the walls the owner saw are assets with this param bit. The regulation file was not
  read (and the mod must not touch it). ELDEN RING's co-op boundary walls are, by general game knowledge, such
  assets. Medium confidence. `wall_watch` (02) proves or disproves it in one run.

What the mod touches nearby, and why none of it helped (static)
- solo_feel's "areas: no multiplayer item restriction" (`0x1406F38A0` returns 0) removes only the area-flag arm of
  `0x1409FAAB0`; the player-count arms still make the mode 1 with two players.
- `gate_multiplay_state` answers the event scripts' multiplayer tests as solo; the walls are not scripts.
- The build-17 `guest_world_drawing` rule and the planned `draw_watch` work on event instructions (2005/2006); they
  cannot see or change this path.
- No code in the crates touches `CSWorldGeomManImp +0x194`, a block's `+0x18E` or an asset's `+0x19C`.

## The fix

One 2-byte code patch through the existing `live_patch` helper, on both games, from install.

The mode decision in `0x1406D8560` first jumps to "mode 1" when the player count is not 1, then when the area is
multiplayer, then tests the arena match. The patch turns the first jump (`0x1406D85DA`, a short conditional jump
over 9 bytes) into a short unconditional jump over 5 bytes, straight to the arena test at `0x1406D85E1`. The mode
is then 1 only while a Colosseum quick match runs.

- In vanilla single play the count is 1 and the mode is already 0 unless the area flag says multiplayer. On this mod
  that area flag already reads 0 (solo_feel's item patch, applied at install), so solo play does not change while
  `solo_items_spells` is on. The jump skips the region-multiplay test too (it has to: the predicate `0x1409FAAB0`
  has its own player-count arm, see note 8), so with `solo_items_spells` off and this switch on a player alone in an
  area flagged multiplayer also sees no multiplayer-only assets; the game's own solo mode needs both switches off.
- In a session the multiplayer-only assets stay disabled. If the patch lands mid-session, the game's own toggle
  removes the walls on its next update. With the switch off, the patch is reverted by `live_patch`'s own switch
  handling and the next update brings the walls back the same way.

Why not another place (static)
- Writing `+0x194` directly: the game recomputes it every update and would toggle all blocks every frame.
- Clearing the param bit: that would make the walls ordinary assets present always, the wrong direction, and the
  mod must not touch `regulation.bin`.
- Patching the predicates `0x1409FAAB0` or `0x1409FA7E0`: they have other callers (the event multiplayer test
  `0x1405807B8`, SpEffect 4271 at `0x140661252`, `0x1409135C5`, spirit leaders, items).

What else reads the patched result (static)
- The decision feeds only `CSWorldGeomManImp +0x194`. Its readers are the compare-and-store in `0x1406D8560` and the
  block-creation copy at `0x1406A38B1`. A block's `+0x18E` is read only by the asset enable test (`0x1406CAFD2`),
  the toggle (`0x1406A7176`) and the apply (`0x1406B121A`). Other `+0x194` reads nearby are a different object's
  field.
- So spell and item rules, summon and sign rules (PlayRegionParam), summon range, the "too far from the host" rule,
  grace rules, rune and flask rules and the Colosseum stay as they are. Only assets with `isCreateMultiPlayOnly`
  are affected. Boss fogs (scripts 9005800 and family) and imp-statue seals (90005620 / 90005621) are ordinary
  assets and keep working.

## What happens at the old boundary

The wall is only a drawn asset with collision; removing it lets both players walk on. Nothing found sends a guest
home for crossing it (static):
- The stay-in-multiplay-area tether (`CSStayInMultiplayAreaWarpStep`, step `0x140CBB110`) arms only when
  `CSStayInMultiplayAreaWarpData +0x20` (start area id) is non-zero (`0x140CBB1D8`), the global `0x143D778D1` is set
  and `+0x104` is 0 (`0x140CBB248`). This mod joins instantly with start area id 0 (live: `tether:
  restriction_disabled=true start_area_id=0` on both games) and holds `+0x104` at 1 (seamless.rs). It never warps.
- The "too far from the host" countdown (`0x1405AF2CE`) is patched on both games (`no_distance_limit`, live).
- The go-home wrapper `0x140596450` is skipped while alive (solo_rules' hook).
- `CSMultiForbiddenRegion` (MSB region type 47, update `0x140A7A020`) only sets a per-character flag (`+0x1CA` bit
  `0x04`, through `0x1403FBF00`); what reads that flag is not known. `wall_watch` logs the flag at each change, so a
  crossing shows whether it fires and what follows.

What lies beyond: maps the two players already reach elsewhere in this mod (no distance limit, seamless roam).
Block ownership beyond the old wall follows the existing owner rules (`solo_rules` block owners).

## Changes

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `Live::NoMultiplayWalls` at the END of `enum Live` (index 111 after 01 and 02; the next free index if not).
- `LIVE_NAMES`: `("no_multiplay_walls", "no multiplayer-only walls: the asset manager stays in single-player mode in a session, except in Colosseum matches (0x1406D85DA; solo_feel.rs)")`.
- `LIVE_ON`: `const { AtomicBool::new(true) }`. Both arrays grow by 1.
- `LIVE_FILE_STAMP` -> `"[defaults 2026-12-05c]"` (or the next free letter).
- Extend the switch-table test (below).

### `crates/unseamless-coop/src/solo_feel.rs` (`install_patches`, next to the area patches)

```rust
// 2026-12-05 (owner: "It appeared to the fogwall that prevents multiplayer from exploring the map together"; static,
// docs/plans/2026-12-05/03-white-walls.md): the co-op boundary walls are assets whose AssetEnvironmentGeometryParam
// row has isCreateMultiPlayOnly (byte 0x102 bit 0x04, asset +0x19C). They are enabled only while the asset
// manager's multiplay mode (CSWorldGeomManImp +0x194, copied to each block's +0x18E) is 1. Its update 0x1406D8560
// sets the mode when the player count is not 1, the area is multiplayer, or a Colosseum match runs. The first
// jump becomes a jump to the Colosseum test (0x1406D85E1): the mode is 1 only in a match. The landmark is unique at
// 0x1406D85D7 and holds no relocated byte (scripts/port/check-source.cjs).
live_patch(Live::NoMultiplayWalls, "assets: no multiplayer-only walls", pelite::pattern!("83 FD 01 75 09 40 84 FF 75 04 84 C0 74 02 B3 01 38 9E 94 01 00 00"), 3, 0x75, &[0xEB, 0x05]);
```

Pattern, offset, expected byte and new bytes were read with `peek.cjs` on 2026-12-05: `0x1406D85D7` holds exactly
these 22 bytes, inside `0x1406D8560..0x1406D8680`; the function sets its mode result to 0 before these tests, so
skipping both player tests leaves 0 unless the arena test sets 1.

Plus one read-only boot line after the patch (the same idea as the area-getter padding line):
`solo_feel: the asset manager's multiplay mode reads {m} at install (0x143D70C38 -> +0x194; it is recomputed every update)`.
Skip it if the manager pointer is below `0x10000` (at install the world may not exist yet; then nothing is logged).

### `docs/PORT-2.7.2.0.md`

- A new item (the next free number): the param bit, the builder, the enable decision, the mode decision and its
  three inputs, the patch and the landmark, what else reads the mode, the tether's arming conditions and the
  multiplayer-forbidden region. Words and addresses only.

## Live switch

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `no_multiplay_walls` | 111 | on | behaviour | the game's mode decision as shipped: multiplayer-only walls appear with two players (alone, the area arm also needs `solo_items_spells` off) |

Stamp: `[defaults 2026-12-05c]`.

## Log lines

- `patched 'solo_rules: assets: no multiplayer-only walls' (live switch no_multiplay_walls): [75, 09] -> [EB, 05]` (the existing `live_patch` line; on both games at install).
- The existing `live_patch` lines for a switch flip (both directions).
- The boot line above.
- From 02's `wall_watch`: `multiplay mode {old} -> {new} ...`, the per-block asset lines and the forbidden-flag lines.

## Failure paths

- Landmark mismatch: `resolve_landmark` logs it and nothing is written; the walls stay (today's behaviour).
- Patch error: the existing warn line; the walls stay.
- The game's code protection restores the bytes: `wall_watch`'s mode line goes back to 1 mid-session with the
  switch still on, and the walls return. No other 0x1406xxxxx patch of this mod has been restored live; this site is
  untested.
- A multiplayer-only asset did a needed job (for example an arena barrier outside a match). The regulation rows were
  not read. `wall_watch`'s asset lines name every such asset per block; switching `no_multiplay_walls` off brings
  them back at once.

## Tests

`solo_rules::live_default_tests`
- `the_wall_switch_sits_at_its_own_name`: `LIVE_NAMES[Live::NoMultiplayWalls as usize].0 == "no_multiplay_walls"`, on
  by default.
- `only_the_switches_that_say_they_start_off_are_off` passes unchanged.

`solo_feel::tests` (pure arithmetic, no game)
- `the_wall_patch_lands_on_the_colosseum_test`: the short jump written at `0x1406D85DA` (`EB 05`) lands at
  `0x1406D85DA + 2 + 5 == 0x1406D85E1`, and the original (`75 09`) at `0x1406D85E5`.

Script: `node scripts/port/check-source.cjs "<eldenring.exe>"` exits 0 and lists the new landmark as one match with
no relocated byte.

## One-run proof

Scene: the Stranded Graveyard (or any legacy dungeon with a co-op boundary), host and guest. 02's choreography
step 6: both walk through the doorway where the white wall stood.

Proven by:
- both players see no white wall, and walk through;
- both logs: the `patched 'solo_rules: assets: no multiplayer-only walls'` line at install;
- both logs: no `wall_watch: multiplay mode 0 -> 1` while the guest joins and stays (the mode stays 0 with two
  players);
- optional: the owner flips `no_multiplay_walls` off in the live-switch file mid-session; within about 2 s both
  logs show `multiplay mode 0 -> 1` and the per-block lines naming the wall assets, and the wall is back; flipping
  it on again removes it. That proves the cause and the fix in one run.

Disproven by:
- a wall still seen with the mode line at 0: the wall is something else. Then 02's `draw_watch` and `wall_watch`
  lines at that spot decide what (a script-drawn asset, a boss fog, a seal), and the P2 judge's Phase B table
  applies.
- a guest sent home after crossing the old boundary: the session lines name the path (go-home, tether, distance).

## Not doing / still unknown

Not doing
- The P2 judge's Phase B (host-to-guest wall parity, widening the build-17 drawing rule): not needed for these
  walls. The `guest_world_drawing` switch stays as it is (owner decision in the README).
- No change to the Colosseum (its quick-match arm is kept).
- No reading or change of the regulation file.

Still unknown
- Which param rows carry `isCreateMultiPlayOnly` (`wall_watch` lists the assets that do, per block, as loaded).
- Whether the game's code protection guards bytes in `0x1406D85xx`.
- What the multiplayer-forbidden flag (`+0x1CA` bit `0x04`) does once set.

## Implementation notes

Built 2026-12-05 (NOT run in a game). Switch `no_multiplay_walls` at index 111 as planned (appended after
`script_watch`), stamp `[defaults 2026-12-05c]`. Snapshot of `crates/` and `scripts/` before the change: the
implementer's scratchpad `impl/snap5-walls/`. The patch site was re-read with `peek.cjs` before the edit: the 22
landmark bytes are at `0x1406D85D7` as the spec says, the function clears its result byte at its start (so a skipped
test leaves 0), and the call just before the landmark is the Colosseum match query (`0x140A4E710` on
`[CSNetMan]+0xB0`), whose answer the kept test reads. check-source: one match at `0x1406D85D7`, no failures.
Where the build differs from the spec, or something was added:

1. **Named constants.** The `live_patch` call is the spec's, but its offset (3), expected byte (`0x75`) and new bytes
   (`EB 05`) come from named constants (`WALL_JUMP_SITE - WALL_LANDMARK_AT`, `WALL_JUMP_ORIGINAL[0]`,
   `WALL_JUMP_PATCHED`) so the unit test checks the same numbers the patch uses. Same bytes written.
2. **The boot line also asks whether the field is readable** (`door_watch::readable`, cached, once at install), not
   only whether the pointer is above `0x10000`. Nothing is logged when the manager does not exist yet, as the spec
   says; in practice the install runs before the world, so the line will usually be absent.
3. **wall_watch's mode line names the switch.** 02's `wall_watch` printed `live switch no_multiplay_walls not built
   yet`; it now prints `on` or `off` (`switch_text`, unit-tested). That is what the one-run proof reads.
4. **The jump arithmetic helper is test-only.** There is no run-time decision in this change (fixed bytes); the pure
   function `short_jump_target` and `WALL_ARENA_TEST` exist under `cfg(test)` for `the_wall_patch_lands_on_the_
   colosseum_test`, which also checks the original `jne` lands on "mode 1" (`0x1406D85E5`).
5. **The switch-table test checks adjacency** (`NoMultiplayWalls == ScriptWatch + 1`), not "is the last entry", and
   does not pin the stamp (05 bumps it to `d`).
6. **Alone, one more arm is skipped.** The patch skips the region-multiplay test as well as the player count. With
   `solo_items_spells` on (its area patch makes that arm 0) nothing changes alone. With `solo_items_spells` off and
   `no_multiplay_walls` on, a player alone in an area whose row says multiplayer would also see no multiplayer-only
   assets; the region predicate is still called (no side effect lost), only its answer is not used here.
7. **PORT doc item 99** records the static reading and the build.
8. **Review (2026-12-05): the coupling with `solo_items_spells` is written down, the bytes stay.** A reviewer found
   that `EB 05` skips the region-multiplay test (`0x1406D85DC`) as well as the player count, so with
   `solo_items_spells` off the game's solo behaviour does not fully come back (note 6), and nothing said so. Real;
   the bytes are kept. The reviewer's alternative (`EB 00` or two NOPs, keeping the region test) was checked against
   the predicate (read-only, 2026-12-05) and rejected: `0x1409FAAB0` answers yes when the count at its argument's
   `+0x1C` (the same object whose `+0x14` is the decision's player count) is above 1, as well as on the area flag,
   so in a session it would keep the mode at 1 and the walls up. Fixed in words: the switch's `LIVE_NAMES` text and
   `live_no_multiplay_walls`'s doc name the coupling ("the game's own mode for a player alone needs this and
   solo_items_spells both off"); the spec's fix text and switch table say it. Tests: `the_wall_switch_sits_at_its_
   own_name` checks the text names `solo_items_spells`; `the_wall_patch_lands_on_the_colosseum_test` checks that the
   region test (`WALL_REGION_TEST`, test-only) sits between the site and our landing. The stamp was not bumped (no
   default changed): a live-switch file already written keeps the old text until the next stamp (05's).
