# 08 - Melina stands and faces exactly as on the resting player's screen, and every grace's mirror arms

Date: 2026-12-08 (plan). Game: ELDEN RING 2.7.2.0. Paths relative to the repo root. Nothing built or run. Evidence
labels as in 01. Logs and clock as in 01.

Source: the melina_facing judge (report 4, high confidence), sweep A (spec 07: two mirrors never created; the
Roundtable arrival line).

Owner: "The guest saw and heard melina, but experienced them facing and placed in the wrong direction."

## Goal

- The mirrored Melina stands where she stands on the resting player's game and faces the same way.
- A mirror is created at every grace where the resting player's Melina appears, also in blocks with several graces and
  when the watcher walks into range later.

## What is true today

The placement hook has no effect (static; live)
- `melina_mirror::on_place` is a jump-back hook: it runs BEFORE the original placement `0x140E9F740` and writes the
  drawn host's position and orientation into [rdx] and [r8].
- The placement keeps rdx and r8 only as store targets. It reads the main player itself (WorldChrMan +0x1E508) with the
  position getter `0x1403F0E20` and the forward getter `0x1403EE860`, builds candidates 2 m out at +-60 degrees (args
  +0xD0 = 2.0, +0xD4 = 1.047, +0xCC picks the side tried first), snaps them to the ground, checks line of sight, then
  STORES the chosen spot into [rdx] and (0, yaw, 0, 0) into [r8], the yaw turning her toward the main player. It writes
  both on the accepted and the fallback path; only the no-main-player exit leaves them, and Create (`0x140EA0390`) has
  already required a main player. Create then copies its two locals into the create request (`0x140507F80`); nothing
  writes them in between. WaitActivate and Active do not re-read the main player.
- So on the guest's game Melina was placed around the GUEST (live: guest (4.5,-1.2,21.9), host seated at (5.3,-1.3,23.9),
  2.15 m apart at another bearing, both in block 0x3c2a2500): the wrong spot, facing the guest.
- The line "placement moved ... 0.0 m from the sender's spot" (G 08:11:15.6391) measures the discarded write: a false
  proof. It shows only that both games' Havok frames agreed in that block. Neither game logged her real spot or yaw.
- Wrong records: PORT item 112 research (3) ("reads through them near its end": those are stores); PORT item 132
  research 3 ("Only Create reads the main player"); plan 2026-12-07c/07 decision 3.

The two mirrors never created (live; inferred cause)
- Mirror 2: G 08:20:09.035 armed, G 08:20:11.039 not created; mirror 3: H 08:22:36.70 armed, H 08:22:38.70 not
  created, both "state 0 - unarmed" at the same Castleward grace; the working spawn had args 20006, the failed ones
  20000. Not distance. Arming by the (ESD 1000, block) key is ambiguous where one block holds several graces (Stormveil
  0x0a000000): inferred, a far grace's script was armed. A receiver past the 17 m talk gate is unarmed after 2 s and its
  sequence goes into `done`, so a later heartbeat never re-arms it.
- The Roundtable "arrived at m11_10" line never logged across three arrivals: `arrival_tick` checks once per load, on the
  first active frame, probably before the block id updates.

## Decisions

1. **Copy the resting player's placement RESULT, after the receiver's own placement has run.** The hook becomes a
   returning hook; the sender records where its game placed her; the receiver overwrites the outputs after the original.
2. **Frame bridge:** the block bridge first (same map), the drawn sender second, the game's own pick last (logged).
3. **She is placed exactly even if the watcher stands on the spot** (owner decision 10, default): the game's character
   push separates them. Moving her aside would break "exactly as on the resting player's game".
4. **Arming:** if a script is not created within 2 s, try the next script with the same key; a SHOW for a receiver
   outside the talk gate stays pending and heartbeats re-arm it.
5. **Each heartbeat carries her live spot**, so a heartbeat-armed or late receiver gets where she stands now.

## Research before code (read-only, results go in PORT item 150)

- R-a: the per-frame block_position refresh `0x14065B1B0` (PORT 16): block_position = Havok position minus the block
  origin (a pure translation), yaw copied.
  - Not a pure translation: the drawn-sender path becomes primary and the block fields leave the wire; heartbeats carry
    the sender's live P and its own Havok yaw; the receiver adds (drawn sender yaw - sent sender yaw) to her yaw.
- R-b: the retn-hook arity of `0x140E9F740`: rcx, rdx, r8 at entry, no stack or xmm arguments, al ignored by its single
  caller (check-source's arity scan should agree).
  - ilhook's retn wrapper cannot take this entry: a jump-back hook INSIDE Create at its copy of the locals
    (`0x140EA0599`; the first 14 bytes are three whole frame-relative instructions with no rip-relative operand; a new
    `*_PROLOGUE` guard); rsi = the controller, [rbp+30h] / [rbp+40h] the final position and Euler locals; the same sender
    and receiver branches there.
- R-c (done by the judge): nothing in Create writes the locals between the placement call and the copy.
- R-d: the receiving controller's state when a create fails (the "state 0 - unarmed" case): which field says "this
  script is not the one at this grace".
  - Not found: the 2 s line logs the raw state word; decision 4's next-script retry does not depend on it.
- R-e (only if R-b finds neither hook possible): the game's own character warp that the event system uses for an NPC
  (the EMEVD 2004 warp instruction's handler, landmark-checked), callable on the game thread for her ChrIns.
- Fallback C (R-b with neither hook possible): on the first frame her character exists on the receiver (her ChrIns
  found by the controller's character handle), move her once to the sender's placement result through R-e's warp, yaw
  included; heartbeats re-apply it only while she has not moved by herself (her position unchanged since our move).
- Stop rule, last resort: R-b and R-e both fail -> decisions 1-2 not built (`melina_spot` reserved), today's behaviour
  stays and the probe lines ship (they still log her real spot on both games).

## Changes

### `crates/unseamless-coop/src/melina_mirror.rs`

- `hook::place_retn` (step 0's wrapper over ilhook's `hook_closure_retn`, spec 07) on `0x140E9F740` (the same 21-byte `MELINA_PLACE_PROLOGUE` guard); the body always calls the
  original first. Not installed if the switch is off at start (today's rule).
- Sender (rcx == this game's `Sent.ctrl`, kept in a `SENT_CTRL` atomic), after the original: H = [rdx].xyz, yaw =
  [r8].y; in the same call this player's Havok position P and its PlayerIns current_block_id / block_position B (as
  `follow_host::live_place` reads them); store `Spot { block, local L = B + (H - P), havok H, yaw, sender P }` in a small
  static Mutex (not the ST lock). `on_128` records Sent but does not send; `sender_update` sends the first SHOW as soon as
  the Spot exists (Create runs 1-2 frames after 128); no placement within 1 s -> send without a spot and log why. Each
  heartbeat carries her live spot (the byte-checked getters on her ChrIns, controller +0xA8, only when non-null and
  active, plus this player's live P and B), else the creation Spot.
- Receiver (rcx == `ARMED_CTRL` and `live_melina_mirror`), after the original: `place_here` picks (a) the block bridge
  (here = own P + (grid(spot.block, L) - grid(own block, own B)); same block or neighbouring m60/m61 tiles), (b) the
  drawn sender (`sender_chr(steam)` -> P_d at load state 4, no pointer kept; here = P_d + (H - show.pos)), (c) the game's
  pick, logged. Write [rdx].xyz (keep the game's w) and [r8].y = the sender's yaw (keep x, z, w).
- Arming: decision 4 (`arm_update` tries the next script with the same key after 2 s; `done` no longer swallows an
  unarmed SHOW; the 2 s line logs the armed script's talk distance and R-d's state).
- The false "placement moved ... 0.0 m" line removed.

### `crates/unseamless-core/src/melina_mirror.rs`

```rust
pub struct Spot { pub block: u32, pub local: [f32; 3], pub havok: [f32; 3], pub yaw: f32 }
pub fn place_here(own: Own, spot: Option<Spot>, show_pos: [f32; 3], drawn_sender: Option<[f32; 3]>,
                  game_pos: [f32; 4], game_rot: [f32; 4]) -> ([f32; 4], [f32; 4], Via)    // Block | Drawn | Own
```

- `Show` gains `spot: Option<Spot>`, encoded as one appended field `|blk,lx,ly,lz,hx,hy,hz,yaw` (cm and mrad); `pos`
  becomes the sender's P captured with the spot. The encoder shortens the name, never the spot, so the text always fits
  `MAX_PROGRESS_NAME` (256). Kind 52 unchanged. `follow_host::grid` / `apart` move into core and are reused.

### `crates/unseamless-coop/src/travel.rs`

- `arrival_tick` retries for up to 5 s after the load and logs the block it saw ("arrived at m11_10" or "no arrival:
  block {b}").

### `crates/unseamless-coop/src/hook.rs`, `scripts/port/check-source.cjs`, `crates/unseamless-coop/src/solo_rules.rs`

- `RETN_ARITY` row "melina_mirror: grace talk character placement": 3 forwarded (rcx, rdx, r8); matching check-source
  `ARITY_TARGETS` entry (site `MELINA_PLACE_OFFSET`).
- Append `MelinaSpot` (200), `MelinaRearm` (201); `LIVE_ON` `true`; stamp `"[defaults 2026-12-08g]"`.

### `docs/PORT-2.7.2.0.md`

- Item 150; items 112 (3) and 132 research 1/3 and plan 2026-12-07c/07 decision 3 corrected: the placement re-reads the
  main player and writes its outputs.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `melina_spot` | 200 | on | behaviour (research-gated) | the game's own placement beside the watching player (build 24 in effect) |
| `melina_rearm` | 201 | on | behaviour | one arm try per SHOW, an unarmed SHOW is dropped (build 24) |
| `roundtable_arrival_wait` | 202 (review) | on | behaviour | one Roundtable arrival check on the first in-world frame, the arrival writes never run in play (build 24) |

Stamp `[defaults 2026-12-08g]`. Mixed builds: a build 24 receiver ignores the extra field (the game's pick beside that
player); a build 24 sender sends no spot: this build keeps the game's pick and logs "no spot from the sender (older
build)".

## Log lines

Capped, once per sequence or mirror unless noted.
- Sender: `melina_mirror: placed here by the game: block {B:#x} local ({x},{y},{z}) havok ({x},{y},{z}) yaw {deg}, {d}
  m from this player at bearing {b} deg (side {+|-})`; or `SHOW sent without her spot: the placement did not run within
  1 s (state {s}, +0xA8 {null|set})`.
- Receiver: `melina_mirror: placed as on {who}'s game via {block|drawn|own}: ({x},{y},{z}) yaw {deg}; the game's own
  pick ({x},{y},{z}) yaw {deg} was {d} m / {dyaw} deg away; block bridge vs drawn sender {e} m; this player {f} m from
  her` (the bridge-vs-drawn value checks R-a live; a few cm expected).
- Receiver, at +2 s and on each heartbeat (at most 10 per mirror): `her spot here vs {who}'s live spot: {d} m, {dyaw}
  deg` (does her talk ESD turn her toward the talker on the sender's game?).
- `melina_mirror: no spot from the sender (older build): the game's own placement beside this player`.
- `melina_mirror: script {s} at {d} m not created in 2 s (controller state {st}) - trying the next script with key
  {k}` / `SHOW kept pending for a heartbeat re-arm`.

## Failure paths (what the player sees)

- No spot (an older sender, or the placement did not run): Melina beside the watching player, as build 24.
- No script can be armed: no mirror at that grace; her lines are still heard (talk relay).

## Tests

`unseamless_core::melina_mirror::tests`: `place_here_same_block`, `place_here_neighbouring_tiles`,
`place_here_other_map_uses_the_drawn_sender`, `place_here_without_a_sender_keeps_the_games_pick`,
`place_here_keeps_w_and_x_z`, `show_round_trips_with_and_without_a_spot`, `a_build24_show_decodes_with_no_spot`,
`worst_case_encode_fits_256_with_the_spot_intact`, `the_sender_waits_for_its_spot_or_1_s`.
`solo_rules::live_default_tests`: 200-201 on, stamp `[defaults 2026-12-08g]`, end pinned at 201.

## Proof from normal play (no test sheet)

The next Melina at a grace: the sender's "placed here by the game" and the receiver's "placed as on {who}'s game via
block" with the game's own pick some metres away; the +2 s drift line near 0. At a Stormveil grace: either created, or
the next-script line followed by created.

## Still unknown

- Her real spot and yaw on either game (the new lines record them); whether block_position is a pure translation (R-a);
  whether her talk ESD turns her toward the talker after creation (the drift line); mirror 2's exact cause.

## Implementation notes

Built 2026-12-08 in a parallel copy (NOT run in game; PORT item 150 holds the research answers).

- Research: R-a: the transform `0x14061F570` is a pure translation, but the per-frame refresh feeds it the mount's
  position while riding and a stored height in a special-height state, once a frame (see the review fixes: this
  player's place is its own Havok position put through the same transform, so the block bridge stays primary). R-b holds: a returning hook takes the entry, so neither the hook inside Create nor fallback C (R-e) was
  built. R-d not answered statically; the 2 s line logs the raw state word, the spawn-asked byte and the script's own
  talk range (+0x84, item 132 research 2) instead of a talk distance (the owner character's distance field is not
  charted): "at {d} m" is this player's distance to her expected spot.
- Step 0's `hook::place_retn` wrapper is not in this copy's base: the hook uses ilhook's `hook_closure_retn` directly
  (the same pattern as talk_sync's 129 hook); spec 07's mechanical switch converts it at the merge.
- The hook forwards the four registers (rcx, rdx, r8 and r9 inert), RETN_ARITY row 4 forwarded / 3 passed: the port
  script's arity scan counts the four register slots for every caller, so a row forwarding 3 fails it (every
  register-only returning hook forwards 4).
- `place_here` takes `own: Option<Own>` (this player's place may be unreadable mid-load); the drawn sender still
  serves then.
- `grid` / `apart` moved into core `melina_mirror` (no shared places module exists; step 0's `nearby` is not in this
  base); follow_host's `apart` calls it.
- Every SHOW's `pos` goes with two decimals (clamped to +-100 km) and the spot's numbers are clamped, so the worst
  case fits 256 bytes with the name shortened; a real name is never cut.
- A handover (she already stands at this game's 128) sends her live spot at once (`FirstShow::Live`); a sender
  dismissed before its first SHOW tells nobody.
- Switch indices and stamp in this copy: 185-186 and `[defaults 2026-12-08a]` (the task's rule for a parallel copy);
  the merge assigns 200-201 and `g`. The test is `melina_spot_and_rearm_sit_after_spirit_slots`; the end and
  stamp pins moved from `crit_every_enemy`'s test to it.
- The re-arm lines (unarm and later arms) have their own cap of 40, the drift lines 60 a session (10 per mirror), the
  "no arrival" lines 30.

### Review fixes (2026-12-08, parallel copy; NOT run in game)

- Fixed (R-a, two findings): `own_place` paired `block_position` (the refresh's source: the mount while riding, a
  stored height in a special-height state, refreshed once a frame) with the rider's own live Havok position, so a
  mounted (or moving) watcher's block bridge was off by the rider-to-mount offset (or a frame's motion). Now this
  player's own Havok position goes through the game's own block-local transform `0x14061F570` (byte guard
  `BLOCK_LOCAL_PROLOGUE`, 12 bytes, listed by check-source) with the refresh's origin block (ChrIns `+0x38`, else
  `+0x3C`) in the same call: local and Havok are one translation apart for every body and frame. Transform refused or
  its bytes differ: no `Own`, the drawn sender places her. Test `a_consistent_place_bridges_exactly_wherever_the_watcher_stands`.
- Fixed (decision 5): the heartbeat goes from the frame tick, which runs before the talk scripts' update, so a live
  read made only once the beat was due rarely reached it. Every sender script update in the `LIVE_LEAD` 0.5 s before a
  beat reads her live spot again; the beat takes the newest read if it is at most `LIVE_FRESH` 1 s old, else the
  creation spot. Test `the_live_spot_is_read_before_each_beat`.
- Fixed (safety): `her_spot` called the getters in WaitActivate on a character that may not be active yet. It now also
  needs the character's active flag (chr `+0x1C8` bit 4, the game's own WaitActivate test) and a non-null `+0x58`;
  otherwise None (the drift line waits for the next heartbeat; the sender's first SHOW falls back as before).
- Fixed (two findings): `SENT_CTRL` stayed set when the session ended while the first SHOW waited for its spot.
  `drop_sent` clears it and the recorded spot wherever the Sent is dropped without a HIDE (both lobby-none paths), and
  the placement checks the armed controller before the sent one. Test `a_dropped_sent_leaves_no_sender_controller`.
- Fixed (regression): the 5 s arrival retry is what first lets plan 2026-12-07c/07 decision 9's arrival writes (104,
  105, 945 on, 11109786 off in the guest's own save) run in play. It is now behind live switch
  `roundtable_arrival_wait` (default on, appended after `melina_rearm`, copy index 187; off = build 24's single check
  on the first in-world frame). The writes themselves are 07c's owner-approved design (own trip or following).
- Fixed (log cap): "roundtable: no arrival" is logged only for a load meant to reach the Roundtable (this guest's
  own trip, or a follow whose target block is m11_10, within `TRIP_ARRIVAL` 120 s), so ordinary loads never use up
  its cap of 30. Tests `the_arrival_is_checked_for_five_seconds` (switch off added),
  `no_arrival_is_logged_only_for_a_trip_there`.
- Rejected: none (every finding was real; the two R-a and the two `SENT_CTRL` findings were the same defects).
- Left open: everything above is unverified until normal play logs it (the bridge-vs-drawn value checks R-a live);
  R-d (which controller field means "not this grace's script") stays unanswered statically, only the probe lines
  cover it; step 0's `hook::place_retn` conversion belongs to the merge (not in this copy's base).

## Build 25 merge

- Build 25 merge (2026-12-08): final switches 200 `melina_spot`, 201 `melina_rearm` and 202 `roundtable_arrival_wait`
  (this build's third switch: every later spec's index is one above the plan's first table), stamp
  `[defaults 2026-12-08g]`, PORT item 150. Combination fix: the placement hook goes through spec 07's
  `hook::place_retn` ("melina_mirror: grace talk character placement").
