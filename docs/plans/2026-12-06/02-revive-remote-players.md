# 02 - A player who died and came back is seen again: the death fade is undone in place

Date: 2026-12-06. Game: ELDEN RING 2.7.2.0. All paths are relative to the repo root.
Nothing in this spec was built or run. Evidence is labelled **live**, **static** or **inferred** as in 01.
Logs: as in 01 (H = host, G = the guest's full log). Clock: the guest reads 13.0-13.4 s ahead (guest L2 end G
00:11:20.85 read by the host at H 00:11:07.81; host L2 end H 00:11:45.33 read at G 00:11:58.70).

Source: the remote-invisible judge (two investigators, one judge; the judge re-read the logs and, read-only, the
executable). This spec is the judge's part (a). Part (b), the horse in a wrong place after a join, is spec 03.

Owner: "Guest spawned in about 5 seconds after the cutscene, however the guest was invisible to the host. The guest
could see the host, but not the other way around. Having the host teleport and reload themselves fixed the issue."

## Goal

- After any in-session death and respawn (the Scion's scripted loss, Margit, a plain death), each game sees the
  player who died again within about 2 s of that player's respawn load, with no reload by the viewer.
- The fix runs in place on the viewing game's existing copy: no copy is removed or rebuilt mid-world (a copy built
  without a load is what spec 03's horse problem needs).
- The same code runs on the host and the guest, for every other player.

## What is true today

What happened (live, host census lines `players status/target/mask`, presence_probe)
- 00:10:20 the guest's copy reads 4/4/0x496; the guest dies at G 00:10:44.5 (= H 00:10:31.4).
- 00:10:40.45 4/2/0x416; from 00:10:45.39 to 00:11:40.65 2/2/0x416 every 5 s; 00:11:46.63 0/0 (the host's own L2);
  00:11:51.72 4/4/0x496.
- The same copy the whole time: chr_ins 0x7ff4a65b2c40 from 00:09:29.9 to 00:11:43.17. New addresses appear only at
  the host's own loads (L2 00:11:45, L3 00:14:21, L4 00:27:16, L5 00:34:56) and at the rejoin (00:24:31.9).
- While held, the copy moved only by the host's own origin shifts (exactly (+56,0,-16) and (+32,-8,-8)): it received
  no updates, while the guest's 0x01 packets kept arriving (x64 in 2 s at 00:11:08.94).
- show_players skipped the guest's L2 (H 6410-6413): the address had been in its `shown` map since 00:09:30.
- The reverse on the guest, the host's copy: G 00:34:50 4/2/0x416, G 00:34:55 2/2 (the guest died 8 s later, so this
  shows the signature, not a long stuck period).

Why (static, judge)
- The target decision `0x140400CF0`, player branch (`0x1404013BF`..`0x14040144F`): the main player skips the gate
  (WorldChrMan +0x1E508), so the host's own 0x416 is normal. For any other player, mask bit 0x80 is set unless bit 0
  at `[[chr+0x58]+0xC8]+0x24` is set AND the product of the tint alphas +0x240, +0x238 and +0x248 is <= 0; the same
  test makes the entry's target 2. ChrIns +0x53A bit 4 forces 0xFFF and target 4. So 0x496 -> 0x416 with target 2 can
  only be this transparency gate: the copy keeps the game's death fade (alpha 0) and is neither drawn nor updated.
- In vanilla a dead remote player leaves the session, so the copy is dropped. Here the player respawns inside the
  session (protocol 7, the 2026-12-05 spec 03 route), so the same PlayerIns stays.
- The game's own restore `0x1403F5790` (vtable +0x5A8; the same entry in the PlayerIns, ChrIns and EnemyIns vtables,
  RTTI `0x142A81CB0`, `0x142A330D8`, `0x142A49090`), in this order: sets +0x240 = 1.0, +0x238 = 1.0 with an 8-byte
  write (so +0x23C = 0), +0x248 = 1.0; calls `0x14049AAA0(chr+0x308)` (finds or makes the slot of kind 0x1B in the
  list at +0x308 and starts it again; what that slot is, is NOT settled); clears bit 0 at `[+0x24]` (at
  `0x1403F58C3`); clears +0x1C5 bit 7 (the SDK's death_flag).
- Its only call site is `0x1404BE170`, in the list walker `0x1404BE0A0` (called from `0x1404B87B0`): most likely the
  enemies' respawn in place. It never runs for a remote player.
- `show_players` does not catch it: it only sets the draw flag, once per address.

Scope (inferred): every in-session death respawn, not only the Scion: whoever survives sees the dead player's copy
invisible and frozen until the survivor reloads. That includes the Margit deaths and the spectating flow.

## Decisions

From the judge's design, kept
- Revive in place, copying the game's own restore order, on the copy only.
- The check is on state ("a candidate copy" + "its player loaded after the death"), so it works whichever comes first:
  the load word or the end of the fade.
- `+0x53A` is not touched: the game's own target decision then gives target 4 by itself.
- `force_players_active` (index 10, off) stays off: it would make the copy update while its alpha is still 0.
- Investigator 1's remove-and-rebuild design is rejected and not kept as a fallback (owner decision 5).

Added by this plan
1. **The candidate lines are written with the switch off too** (as "would revive"), so "off" is a pure probe of
   build 21.
2. **The call to `0x14049AAA0` is decided by the research step**: if it starts the fade-out, the revive leaves it out
   and writes only the alphas and the two bits.
3. **The address leaves show_players' `shown` map** through a new `show_players::forget(addr)`, so its draw-flag step
   runs again for that copy (unless the copy is in the in-area warp fade list, as today).

## Research before code (read-only, results go in PORT item 108)

- What `0x14049AAA0` does with kind 0x1B: if it is the fade-out (or anything that makes alpha go to 0 again), leave
  the call out. If it is the fade-in or a neutral restart, keep it.
- Read the rest of `0x1403F5790` (`0x14050AF40`, vtable +0x480, the `0x1403C8xxx` calls) and `0x1404B87B0`, only to
  record whether the full restore (calling vtable +0x5A8 itself) could be a later fallback. Not used in this build.
- Byte-check material: the prologue of `0x14049AAA0` (first whole instructions, no relative operand) for a
  `*_PROLOGUE` constant, and the byte at `0x1403F58C3` (the bit-0 clear) as a landmark that the restore still reads
  as described.
- Output only in the session scratchpad.

## Changes

### `crates/unseamless-core/src/revive.rs` (new; `pub mod revive;` in lib.rs)

Pure decisions.

```rust
pub struct Copy { pub target: u8, pub mask: u32, pub fade_bit: bool, pub alpha_product: f32 }
pub fn gate_failed(c: &Copy) -> bool  // target 2, mask lacks 0x80, fade_bit, alpha_product <= 0

pub struct Seen { pub death_seen_at: Option<Instant>, pub loaded_at: Option<(Instant, u32)>,
                  pub watching_at: Option<Instant>, pub revived_for_load: Option<u32>, pub tries: u8 }
pub enum Step { Wait, Revive, GiveUp }
pub fn should_revive(c: &Copy, s: &Seen, this_game_loading: bool, now: Instant) -> Step
```

`should_revive`: `Wait` unless all hold: `gate_failed(c)`; `loaded_at` exists and is after `death_seen_at` (a
missing `death_seen_at` counts as "the first time the copy became a candidate"); no `watching_at` within the last 2 s;
`!this_game_loading`; `revived_for_load` differs from the load number or `tries < 2`. `tries >= 2` for this load ->
`GiveUp` (once).

### `crates/unseamless-coop/src/revive_players.rs` (new)

- `pub fn tick()` from the game-thread tick list (after `show_players::tick`), once a second, in a session (lobby Host
  or Client) only.
- For every non-main entry of the player ChrSet with load status 4 (entry +9 = target, mask from the same census read
  presence_probe uses): read `+0x238`, `+0x240`, `+0x248`, bit 0 at `[[chr+0x58]+0xC8]+0x24` (every pointer checked
  for null and < 0x10000), `+0x1C5` bit 7. Keyed by the copy's address and its player's Steam id (the roster).
- `death_seen_at(P)`: the first time the copy shows `+0x1C5` bit 7 or first becomes a candidate.
- `loaded_at(P)`: from `show_players::on_loaded` (KIND_LOADED, with its load number): a new
  `show_players::last_loaded(steam_id) -> Option<(Instant, u32)>`.
- `watching_at(P)`: the last KIND_WATCHING from P (spectate_hud): a new `spectate_hud::last_watching(steam_id)`.
- `this_game_loading`: `join_speed::in_load()` or this game's main player not active.
- On `Step::Revive` with `revive_players` on, on the game thread, in the game's own order:
  1. `+0x240 = 1.0`; `+0x238..+0x240` as one 8-byte write of 1.0f32 and 0 (so +0x23C = 0); `+0x248 = 1.0`;
  2. if the research step kept it and `REVIVE_SLOT_PROLOGUE` matches: call `0x14049AAA0(chr+0x308)`;
  3. clear bit 0 at `[[chr+0x58]+0xC8]+0x24`;
  4. clear `+0x1C5` bit 7;
  5. `show_players::forget(chr)`.
  Then log the "before" line, and schedule the 1 s and 3 s "after" lines. If the target still reads 2 at 3 s, one
  retry; then stop for that load (`GiveUp`).
- Never: the main player, an NPC (not in the player ChrSet), a P with a fresh KIND_WATCHING (dead), during this game's
  own load.
- With the switch off: the same candidate check and the `would revive` line, no writes.
- Every read and write under `catch_unwind`; a panic stops this feature for the session (the firewall's toast).

### `crates/unseamless-coop/src/show_players.rs`

- `pub fn forget(chr: usize)`: removes the address from `shown`.
- `pub fn last_loaded(steam_id: u64) -> Option<(Instant, u32)>`: the time and load number of the last KIND_LOADED
  from that player (stored in `on_loaded`, which already has both).

### `crates/unseamless-coop/src/spectate_hud.rs`

- `pub fn last_watching(steam_id: u64) -> Option<Instant>`: the time of the last KIND_WATCHING from that player
  (stored where it is received today).

### `crates/unseamless-coop/src/solo_rules.rs`

- Append `RevivePlayers` (index 123) to `enum Live`; `LIVE_NAMES`:
  `("revive_players", "a player who died and came back in the session is drawn again on this game: its copy's death fade is undone in place once it has loaded (revive_players.rs)")`;
  `LIVE_ON` gains one `true`; `LIVE_FILE_STAMP` -> `"[defaults 2026-12-06a]"`; `pub fn live_revive_players()`.

### `docs/PORT-2.7.2.0.md`

- Item 108: the target decision's transparency gate, the restore's order and its single call site, the research
  results for `0x14049AAA0` and `0x1404B87B0`, the census signature.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `revive_players` | 123 | on | behaviour | no writes; the `would revive` lines are still written (build 21's picture) |

Stamp: `[defaults 2026-12-06a]`.

## Log lines

- `revive_players: {name}'s copy {chr:#x} is faded out here (target 2, mask {m:#x}, alphas {a} {b} {c}, fade bit 1, death flag {d}) — waiting for its load` (once per copy per death)
- `revive_players: {name} loaded (L{n}) after its death — reviving its copy {chr:#x} here (alphas {a} {b} {c}, HP {hp}, block {blk:#x}, at {pos})` (the before line), or with the switch off `... would revive its copy (revive_players off)`
- `revive_players: {name}'s copy 1 s after: target {t}, mask {m:#x}, alphas {..}, fade bit {f}, death flag {d}, HP {hp}, moved {dist:.2} m` and the same at 3 s
- `log::warn!`: `revive_players: {name}'s copy still faded 3 s after the revive — trying once more` / `— giving up for this load (the viewer's reload still cures it)`
- `revive_players: the slot restart is left out (research: it starts the fade-out)` (once, if so) or `revive_players: the slot restart differs at {rva:#x} — left out` (once)
- Caps: at most 40 lines a session per player, 200 in all.

## Failure paths (what the player sees)

- The revive writes the alphas but the copy stays at target 2 (another gate): one retry, then a warn line; the player
  stays invisible until the viewer reloads, as in build 21, and the 1 s / 3 s lines name what still reads wrong.
- The copy is drawn but not updated (HP 0 or a dead animation state kept): the "moved" field and HP in the after
  lines show it; the next plan handles it.
- The load word never arrives (old build, lost side channel): no revive; build 21's picture.
- A revive while the player is in fact dead again (a fast second death): ruled out by the fresh KIND_WATCHING check;
  if it slipped through, the game's own death fade runs again on the next death.

## Tests

`unseamless_core::revive::tests`
- `gate_failed_needs_all_four` (each of the four conditions false on its own -> false).
- `a_copy_loaded_after_its_death_is_revived`, `a_load_before_the_death_does_not_count`.
- `a_fresh_watching_word_holds_the_revive` (1.9 s -> Wait; 2.1 s -> Revive).
- `nothing_happens_while_this_game_loads`.
- `the_same_load_is_revived_at_most_twice` (two tries, then GiveUp once).
- `bit_0_clear_with_zero_alpha_is_not_a_candidate` (camouflage, judge's case).

`solo_rules::live_default_tests`: `revive_players` at index 123, on; stamp `[defaults 2026-12-06a]`.

## One-run proof

SEAMLESS-TEST-8, owner decision 4 (both short):
1. The Grafted Scion's scripted loss (the guest dies there): on the host, `faded out here` during the guest's death,
   `loaded (L#) after its death — reviving` right after the guest's respawn load, and the census reading 4/4/0x496
   within about 2 s of the guest's load, with no host reload. The owner sees the guest at once.
2. A plain death with the other player alive, in both directions (the guest dies, then the host dies): the same lines
   on the survivor's game; partner_motion resumes (non-zero updates per second for that player).

Disproven by: an after line with alphas 1.0, fade bit 0 and target still 2 (another gate), or the census reading
4/4 while the owner still sees nothing (a draw problem outside the target decision).

## PORT item

- Item 108 (above).

## Not doing / still unknown

Not doing
- No remove-and-rebuild of the copy (it would create spec 03's problem).
- No use of the full restore (vtable +0x5A8) in this build.

Still unknown
- Whether the death fade left anything else on the remote copy (HP 0 kept, a dead animation state, untargetable
  flags) that the health and animation sync does not clear by itself (the after lines answer it).
- What `0x14049AAA0` with kind 0x1B really does (research step). Answered: it stops the fade-out slot (Implementation
  notes).
- What list `0x1404B87B0` walks. Answered in the review fixes: the spirit summon manager's buddy groups (Implementation
  notes, PORT item 108).

## Implementation notes

Built 2026-12-06 on build 21 (1a00456) plus spec 01's working tree; NOT run in any game. Snapshot of crates/ and
scripts/ before the edits: the session scratchpad `impl/snap7-remote_invisible/`.

- Research (PORT item 108; listings only in the scratchpad): `0x14049AAA0` finds or makes the character's
  `CS::ChrFadeOutDeleteSlot` (kind 0x1B, vtable `0x142A44B40`) and sets its step to 4, which in all five of the slot's
  modes only switches the slot off: it STOPS a running fade-out. Kept, behind `REVIVE_SLOT_PROLOGUE` (16 bytes) and a
  check that the slot list's allocator (`[chr+0x308+8]`) is there. The full restore (vtable +0x5A8) also places the
  character (its position goes to the module at `[[chr+0x190]+0x68]`); its caller `0x1404BE0A0` is a respawn-in-place
  list walker. Not used. `0x14050AF40` is not called by `0x1403F5790` on 2.7.2.0 (its last calls are `0x14043B020` and
  `0x140400090`).
- Deviation (code fact): the target decision stores the reason mask at ChrIns **+0x1B0** (`0x14040142E`); the census's
  +0x1B4 is a latch `0x1403F8800` copies from it. The decisions read +0x1B0; the lines also print +0x1B4 as "latched".
- Deviation (code fact): the stuck copy of test 7 read entry status **2** for its whole held time (`2/2/0x416`), so the
  copies read are those at status 2 or 4, not 4 only.
- Deviation (shape): the spec's `Copy` is `CopyRead` (a struct named `Copy` shadows the prelude trait in the module).
  `Seen` has one more field, `tried_at`: the retry and the give-up come 3 s after a try ("if the target still reads 2
  at 3 s"), and the retry tests `still_hidden` (target 2 without bit 0x80) instead of the whole gate, since the alphas
  may read 1.0 again while the copy is still held. A give-up counts as one more try, so it is given once.
- Addition: `revive::death_mark` (pure, tested) sets `death_seen_at`: the first fresh watching word from that player (its
  own time), else the first pass with the death flag or the copy failing the gate; after a revive only a watching word
  later than the revive, or the death flag turning on again, marks a new death (a copy still held keeps the old mark, so
  the retry runs). (Changed by the review fixes below: the mark also moves after the player's load, and a copy first
  seen already dead is dated by the player's last word.)
- Addition: a copy whose player is in the session's in-area warp fade list is not revived that pass (its own fade
  decides, as show_players already does).
- Addition: four landmark guards besides the slot stop, so a game patch that moves the fields turns the feature off at
  install (no reads, no writes): `REVIVE_ALPHAS_PROLOGUE` (`0x1403F57D4`, 38 bytes), `REVIVE_FADE_BIT_PROLOGUE`
  (`0x1403F58B8`, 15), `REVIVE_GATE_PROLOGUE` (`0x1404013E3`, 47), `REVIVE_MASK_PROLOGUE` (`0x14040141D`, 23). The port
  check reads all five as `matches`.
- `spectate_hud::on_watching` now takes the sender (`on_watching(e.from)` in flag_sync's dispatch) and keeps each
  sender's last ask for `last_watching`. `show_players::last_loaded` keeps each player's last load word (cleared with
  the session). `forget` removes the address from `shown`.
- The pass runs at most once a second, sooner only when an after line is due (one clock read and a scan of the few
  records per frame otherwise). With the switch off, a "would revive" line, the same 1 s / 3 s after lines (marked
  "nothing written"), and the same try count, so the off picture reads like the on one. A panic stops the module for
  the run with an error line and a `coop_messages::show` message.
- The switch test checks `LIVE_FILE_STAMP >= "[defaults 2026-12-06a]"` so the batch's later stamps do not break it;
  build 21's `the_session_side_switches_sit_at_their_own_names` no longer pins the table's end (adjacency only).
  (Changed by the review fixes below.)

### Review fixes (2026-12-06; built, NOT run in any game)

Nine reviewer findings, each checked against the code first.

- **Fixed: the retry and give-up follow "the target still reads 2".** `should_revive` used `still_hidden` (target 2
  AND no 0x80) for tries > 0, so a copy held by another gate after the alphas were written (mask back to 0x496, target
  2) got neither the retry nor a warn line: the failure path this spec names. Now tries > 0 tests `c.target ==
  TARGET_HELD`; both warn lines name target, mask, alphas and fade bit. Test: `the_same_load_is_revived_at_most_twice`
  (the `other_gate` cases).
- **Fixed: the death mark follows the spec's "whichever comes first", and a second death is never judged against the
  older load** (two findings, one change). `death_mark` now takes the player's last load word: a mark older than the
  later of the last revive and that load moves on a new death (a watching word after it, or the death flag turning on);
  before, a first death that was never revived (the switch off, or the copy never failing the gate after the load) kept
  its mark, and a second death of the same player was revived 2 s into its own respawn load. A copy first looked at when
  it already looks dead (the death flag, or a candidate) is dated by the player's last watching word within 120 s
  (`WORD_MEMORY`; its words stop when its own load begins), else now; the death flag turning on is now. In
  revive_players.rs a record whose copy is missing from the set (or at another status) is kept 5 s (`KEEP_UNSEEN`)
  instead of being dropped on one pass; a copy that changed hands is still dropped at once; a word or load lookup that
  meets a busy lock keeps the last answer. Tests: `a_second_death_is_not_judged_against_the_older_load`,
  `a_copy_first_seen_dead_is_dated_by_the_last_word`; the older death-mark tests pass the load too. Left as is: a player
  whose game sends no watching words at all (spectate_hud and reload_at_host both off there) and who dies again with no
  word within 120 s of an older one: its copy may be dated by that older word (bounded by `WORD_MEMORY`).
- **Fixed: with the switch off the warn lines say nothing was written.** Both end `(revive_players off: nothing was
  written)` when the try they judge was dry. Test `the_warn_lines_say_when_nothing_was_written`.
- **Fixed: the slot lines go through the caps.** `revive_copy` returns what became of the slot stop; the caller writes
  `the slot restart differs at {rva:#x} — left out` once a session and `{name}'s copy's slot list has no allocator — the
  slot restart is left out` once per copy, both through `take_line`. The address printed is the rva (0x49aaa0), as this
  spec's line says.
- **Partly fixed, partly rejected: the panic.** Fixed: it stops the feature for the session, not the run; once the
  session has ended the state (lock poison included) is cleared and the feature runs again. Rejected: the firewall's
  toast. It goes to the overlay, which is off on both PCs, and the standing rule says player-visible messages go through
  `coop_messages::show`; the message stays there (this spec's "the firewall's toast" is superseded by that rule).
- **Fixed: the switch test pins the table's end and the exact stamp again.** `revive_players_sits_after_forward_priority`
  asserts 124 entries, `revive_players` last, stamp `== "[defaults 2026-12-06a]"`; the next spec that appends a switch
  moves these pins to its own test, as build 21's batch did.
- **Done: the research on `0x1404B87B0`** (read-only; listings only in the scratchpad `impl/r02/`). Its only caller is
  the WorldChrMan per-frame update `0x140512180` (call at `0x1405123B6`), which runs it every frame on WorldChrMan
  +0x1E538 (the SDK's `summon_buddy_manager`) when that is set. So the walker `0x1404BE0A0` respawns spirit summons in
  place: it asks the manager for a place near the summoner, calls the full restore (vtable +0x5A8) with it, then calls
  `0x1403E8DC0` with ids from the group's entry. As a later fallback for a player's copy the full restore could only be
  called with the copy's own current place and orientation, without the walker's follow-up calls. Recorded in PORT item
  108; not used.
- **Fixed: the pass no longer runs every frame through a load.** "After" lines that came due while their copy was not
  read (this game loading or its main player inactive, the copy missing) are dropped at the end of the pass, so the
  once-a-second limit holds and no stale line fires after the load; the records are cleared at this game's own load
  (`join_speed::in_load()`), since that load builds every copy anew, possibly at an old address.
- Still needs a live run (SEAMLESS-TEST-8): everything above, and the two open questions (whether the death fade left
  anything else on the copy; whether another gate holds a copy after the alphas, which the warn lines now name).
