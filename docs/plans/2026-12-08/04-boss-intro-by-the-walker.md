# 04 - A boss intro belongs to whoever walks in: the walker controls and skips it, a near partner watches, a far one is left alone

Date: 2026-12-08 (plan; revised 2026-12-08 after the plan check and the owner's "Research it"). Game: ELDEN RING
2.7.2.0. Paths relative to the repo root. Nothing built or run. Evidence labels as in 01. Logs and clock as in 01.

Source: the cutscene_rule judge (ruling R1, high confidence on what build 24 does; the new design needs the research
below). This spec replaces 2026-12-07c owner decision 8 ("Pull the host in", built in build 24 spec 03) and the old
standing rule "only the host skips cutscenes".

Owner ruling R1: "If the guest starts the first time cutscene for a boss, it should not pull the host in. The host should
get the cutscene if they are nearby, the guest is in charge of the cutscene and can skip it like normal with the host
watching. If the host is not nearby, the host gets no cutscene and the guest can fight the boss on the hosts world like
its their own while the host chooses to do whatever they want." "The cutscene rule should work the other way around as
well. If the host walks in, the host controls the cutscene, if the guest is nearby they get the cutscene." "Nearby
should be like close ish to the fog wall of the boss that started it. The same area chunk I guess?"

Owner answer (2026-12-08, decision 7, the host in another area): "Research it". The guest's game running that boss is
researched and built (decision 7, research 10-15); the refusal message ships only if that research stops.

## Goal

- The player who walks into a boss's first encounter (the walker) controls its intro and can skip it, host or guest.
- A partner near that fog watches the same intro and follows the walker's skip. A partner far away gets no intro, is
  never warped, and plays on; it can walk in later through its own fog.
- A guest who walks in while the host is far (in the same area or in another one) fights the boss in the host's world as
  if it were its own, and the host does whatever it wants meanwhile: rest, travel, fight elsewhere. Nothing the host does
  ends or freezes the guest's fight, and the guest's fight never stops the host's rest or travel.
- A walker who dies in a fight no other player is in gets that fight's wipe (its own respawn), never a spectator hold on
  an absent partner.

## What is true today

Build 24 (live and static)
- The host walks in: the host's start event runs its owner branch (2009[8], then 2002[11], the scene plus a warp). The
  bank-2002 handler `0x140573960` checks the lobby word; with lobby 3 (host) it plays the scene (`0x140573C60`) and sends
  0x68 (`0x140CA39A0`) to every member at any distance. A guest whose copy of the event reaches 2002[3] stores a wait
  (event +0xE8, `0x140584B20`, `0x140588A20`) and returns 1; the 0x68 resumes it and the scene plays with no warp. Live
  for Margit: H 08:17:25.417, then G 08:17:26.048 / 26.080, the scene end at G 08:17:30.548 and the guest's fog follow.
  No block or distance is measured, so a far guest also gets the scene (against R1).
- A guest walks in first (Godrick-shaped starts, 3[2] Inside on 10000): spec 03's `boss_start` writes the host's verdict
  from the guest's copy; the host takes its own-world branch and 2002[11] warps the host in (decision 8, revoked by R1).
- Skips (static): the prompt check `0x140AAAD50` needs the scene id to match, manager +0x14C bit 1, and the follower test
  `0x1409FA6D0` false; lobby 6 is always a follower, so a session guest never gets a prompt, and a guest's mark is never
  acted on. Its caller `0x140B03A2F` (the key guide) also needs `0x140A9E4F0` false. Live: every in-session guest skip
  line is the map exit (rva 0xafce38); the host's press at 08:17:29.254 logged "only the host's skip counts".
- Margit-type ambush first encounters (3[26] plus 3[3], Margit within 25 m of 10000) cannot be started by a guest at all:
  EcTestDistance (`STORY_DISTANCE_TEST`) is hooked for logging only.
- A far partner's fight: the far partner is never pulled and can walk in later through its own fog (the cave at H
  08:08:34 and the host's fog walk at G 08:08:41.78). The host's start event runs only while the boss's block is loaded
  on the host.
- Block ownership (static and live, PORT item 21, its "seventh" to "eleventh set"): every map block has one owner in the
  game's owner map (`MOM = [SM+0x30]`, pairs at +0x8, own set at +0x20); the owner's game "runs" that block's characters
  ("runs here" `0x1403F4060`: NetChrSync flag bit 1, or the own set) and answers the others' wanted lists (0x16 -> 0x17).
  The host learns owners from the block loader; a guest only from packet 0x36 (read in lobby 6, `0x140C97A40`), sent by
  the host's AddMember (`0x140CB5FE0` -> `0x140C96A20`). The setter `0x140C96BB0(MOM, &block, &owner)` names an owner
  (a member, map below 0x80) and, when the owner is this game's own id, adds the block to the own set. Build 24's
  `solo_rules::claim_own_blocks` makes the host claim every block of its owner map (`claim_blocks`). Live (eleventh run):
  with the host as owner the guest sees and uses the host's characters; own blocks on a guest are 0.
- The wipe rules (07c/05, core `wipe`): a held death is kept while any other player reads alive by this game's copy
  (`boss_rules::partner_alive`, any distance) or by its fresh place message in the same area (`respawn_target`: area =
  block >> 24). A far host is always alive by its copy, so a guest walker who dies alone is held to spectate an absent host
  (plan check concern 2). `wipe_here` needs the others SEEN down, so no wipe is noted either.
- Rests: a rest on either game makes both games reset their worlds (`rest_resets`, solo_rules `world_resets`); a
  follower's reset waits only for its own cutscene, load or map exit (`reset_busy`). So a host rest today resets the world
  under a guest's running fight.
- Not yet in any log: a guest-walker intro, a guest skip in a session, a far partner at an intro, a guest fight with the
  host in another area.
- Log defect: "boss start ... waits ... the host is held" at H 08:23:28.79 was false: `boss_rules::held_known` returns
  None when a lock is busy (try_lock) and core `host_ready` maps None to Held.

## Decisions

1. **The walker.** On the host: the host itself when its own body made the vanilla verdict true; otherwise the peer that
   `boss_start` (3[2]) or the new distance start (3[3]) recorded for (event, slot, load), kept until the event's next wait
   or 10 s; if both in one frame, the host. On a guest: the host for any 0x68, unless the host's `INTRO_NOTICE` names this
   guest.
2. **Near: the batch's one "nearby" rule** (owner: "close ish to the fog wall ... the same area chunk"; shared with spec
   09's grace banner, core `nearby`, this spec's step 0): a player is near an anchor when
   - its map block is in the anchor's chunk: the same map block, or, for open-world tiles (areas 60 and 61, the same
     scale), the same tile or one of its eight neighbours (grid x and z each within 1); and
   - its 3D distance to the anchor, both positions in one frame (block-local inside one block; open-world tiles shifted
     by their grid offset, `TILE_M` = 256 m a small tile, research 6), is at most `NEAR_M` = 50 m.
   - Same chunk with an unreadable position = near (the vanilla scene, never a missing one). Not the same chunk = far.
   - R1's anchor is the fog wall, taken as the walker's position at the event's first 2002 step (the walker has just
     entered the start region at the fog), as this game draws the walker; R2's anchor (spec 09) is the grace.
   Each game judges its own player; the answer is frozen per (event, key, load) at first use. The event not running here
   = far (its block is not loaded here). `NEAR_M` and `TILE_M` ship fixed (no switch); the lines log every distance so
   the next build can calibrate `NEAR_M`.
3. **Case A, the host walks in:** the host is vanilla. The host sends its recognised boss-start ids to each guest
   (`BOSS_STARTS`, on change). A far guest answers the host's 0x68 for a known boss start with 0 in our per-member read
   hook (`net_trace`), so the game never queues or plays it; its own 2002 handler then returns 1 with no wait for that
   event (an orphan wait would block the single wait slot). A near guest is vanilla (watches, follows the host's skip).
   This part needs no research-gated piece: it ships under `intro_far_none` whatever research 2 and 10-15 find.
4. **Case B, a guest walks in:** the host answers "another world" only for the 1003[12/13/14] test whose covered range
   holds 2002[11] or [12] (`fog_rules::covers_cutscene`); 2009[8] stays vanilla; the host takes 2002[3]: no warp, no pull.
   - Host near: the original handler runs (the host plays the scene with no warp and sends the 0x68; the walker's wait
     resumes). The host's game runs the fight as today (the block's owner), both players in it. The walker controls the
     skip (decision 6).
   - Host far, block loaded on the host (same area, far from the fog): the far fight (decision 7) when research 10-15
     hold; the guest's game runs the boss and the host's start event stays held at 2002 for the whole fight (no scene, no
     bar, no AI, no fight state on the host). Before the scene: the host sends the 0x68 through `0x140CA39A0` with the
     handler's own layout (event +0x30, +0x38 key, the cutscene id), so the walker's wait resumes and its scene plays.
   - Host far, research 10-15 stopped (fallback, decision 4 of the first plan): the host holds the start (al=0 each step)
     only until the walker's `SCENE_PHASE` ended, no `SCENE_PHASE` started within 5 s, the walker died, left or unloaded,
     or 180 s; then it releases (al=1) and sends 0x66 {id} (`0x140CB2450`) so the guest's follower end is freed; the
     host's game then runs the boss for the guest (decision 11's fallback rules apply).
5. **The distance start (Margit-type):** the existing EcTestDistance retn hook gets a `boss_start` callback: session host,
   a recognised start, an inside test with 10000 as one entity, a vanilla false -> true if a living guest copy is within
   the radius of the other entity. Same `host_ready` waits and budgets as 3[2].
6. **Skip by the walker:** a retn hook on the key guide's prompt check `0x140A9E190`: on the walker guest, while a notice
   names it controller for the playing id, return true when the only failing term was the follower test (the id match
   and bit 1 re-read in the hook); on the host, while a guest controls the current id, return false. The walker guest's
   press (`0x140A9E5D0`, caller rva 0x8bdce7) sends `SCENE_SKIP {id}`; the host accepts it only from that walker during
   that intro: playing that id -> it calls its own `0x140A9E5D0(manager, &id)` on the game thread (its master sync sets
   0x200 and sends 0x39, the guest skips); not playing -> it sends 0x39 {id}. Fallback: no state 0x2a3 within 0.5 s -> the
   guest sets its own manager +0x14C |= 0x200. The host's prompt comes back when the walker leaves or dies, the scene
   ends, or no ack in 2 s. In a far fight (decision 7) the walker's game is the scene's master: its own vanilla prompt
   and skip work with nothing from the host.
7. **The far fight: the walker guest's game runs the boss** (owner: "Research it"; it replaces the first plan's refusal
   and covers both "host far, block loaded" and "host in another area, block not loaded on the host"). Built only when
   research 10-15 hold; each research names its fallback.
   - Start: a guest walker whose host is far (the host's `INTRO_NOTICE` says host_sees = no, or no notice within 0.5 s
     because the host has not loaded the block) asks the host for the fight's blocks (`FAR_FIGHT` {start, event, blocks,
     walker}). The host names the walker the owner of exactly those blocks through the game's own setter `0x140C96BB0`
     on its own owner map and re-sends the owner table to that guest (`0x140C96A20`, the AddMember path); the guest's game
     sets the same pair with its own id (adding the blocks to its own set, research 10). The host answers `FAR_FIGHT`
     {granted|refused(why)}. Until granted (at most 2 s) the walker's start event waits at its 2002 like a follower.
   - Run: on the walker guest, every world test ("my world", "may update this map", boss authority 2009[6] / 2004[28])
     of the fight's events (the events whose block is a granted block) answers as in solo, the way `guest_interactions`
     and `guest_boss_fog_first` already answer for doors and fogs: its game plays the intro as master (its own skip), runs
     the boss's AI, bar, music and defeat script, and its 0x0e copies go to the host as today.
   - The host while the fight runs: its own events for those blocks (only if loaded there) are held at 2002 or at their
     first authority test (the hold of decision 4, never released during the fight). The host's copies of the boss follow
     the walker's game (the walker is the block's owner). `solo_rules::claim_own_blocks` skips granted blocks.
   - Kill: the walker's game runs the defeat script (its own banner, reward, flags). The boss flags reach the host through
     `flag_sync`'s existing KIND_BOSS report, written into the host's world flags even with the block not loaded (research
     12); the host's banner comes from spec 09's far path. The host's held events are left held until the host's next load
     of that block, which rebuilds them and ends them at their "defeated" check (research 13).
   - Wipe or leave: the walker's death reload (or its leaving the blocks: no granted block loaded on its game for 5 s, a
     travel, a session end) returns the blocks: the host claims them back with its own id (`claim_own_blocks`' normal
     path) and the guest drops them from its own set (setter with the host's id). The host's held events stay held until
     its next load of that block (research 13); a new walk-in by the guest repeats the grant on its rebuilt events.
   - Fallback when research 10, 11 or 14 stops: decision 4's host-far fallback (the host's game runs the boss after its
     hold) for a block loaded on the host; for a block not loaded on the host the guest's first walk is refused as the
     last resort, with `coop_messages::show("This boss wakes only while the host is in this area")` and the vanilla
     phantom fog. The refusal is only this fallback.
8. **The far host's boss bar:** in a far fight the host's events are held, so the host shows no bar. In decision 4's
   fallback the host's event shows the game's bar (kept; no new hiding code), but `boss_rules::boss_bar_here` counts a
   bar of a fight this player was judged far from and has not entered by its own fog as elsewhere: it never makes this
   player's `fight_on`, its place message's fight bit, a held death or a wipe.
9. **The walker dies in a fight no other player is in: that fight's wipe** (07c/05 wipe rules), not a spectator hold.
   - Core `wipe` (this spec, step 0) gains `counts_for_hold`: another player counts as alive for a held death only when
     it is alive AND in this fight: its fresh place message says fight and is in this fight's area, or (no fresh place)
     its copy stands in the fight's chunk (decision 2's chunk test, no distance: an arena is larger than 50 m). An
     unreadable copy with no place keeps build 24's answer (counts), so a lost message never ends a live partner's fight.
   - Core `wipe` gains `down_or_out`: a player that is alive but not in this fight counts as "seen out" for `wipe_here`'s
     `down_seen`, so a walker alone in its fight owes the wipe.
   - Spec 01 owns `gate_start`'s own-death branch and `run_step_from_here`: they call `counts_for_hold` and `down_or_out`
     in place of `partner_alive()` / `place_says_alive()` and `others_seen_down() || place_says_dead()`. With
     `intro_by_walker` off they pass the build 24 inputs.
   - The host confirms such a wipe: core `wipe::host_confirms_absent_fight` (in a session, the host not in that fight,
     the guest's fresh place says dead in a fight) -> the host sends the kind 51 notice (07c/05's "death reset pending")
     for that guest, so the guest's `guest_acts` gate opens. New `boss_rules::absent_fight_notice()` (this spec's own
     function, called from `boss_rules::frame` on the host) does it, once per guest death.
10. **Small fix:** core `host_ready` gets `HostWait::HoldUnknown` for a None hold read: still waits, logged "hold state
    unreadable".
11. **The host does whatever it wants during a guest's fight** (R1: "while the host chooses to do whatever they want";
    research 14 and 15):
    - The host's rest and travel are never refused for a guest's fight: in a far fight the host has no fight state (its
      events are held); in decision 4's fallback every term research 15 finds that a far fight sets on the host (for
      example a boss-battle state read by `CanWarp` `0x1407C6040` or the grace's usable test `0x1405AB070`) is answered
      "not in a fight" while this player was judged far from that fight and has not entered it (pure
      `boss_intro::far_fight_term`).
    - The host's rest still resets the host's world. A guest's game whose own fight is on defers following that reset
      until its fight ends (kill, wipe, leave): `solo_rules::reset_busy` gains "this game's own boss fight is on" (pure
      `boss_intro::reset_waits`); the deferred reset then runs as today's deferred resets do.
    - The host's travel or load: in a far fight the granted blocks stay the guest's (the host's claim skips them), so the
      host's load changes nothing in the guest's fight. In decision 4's fallback a host load that unloads the block ends
      the guest's fight as a leave (the boss goes with the block on the guest, as a fog exit): the guest is told
      "The host left this area - the boss fight ended" and the boss is whole again at the guest's next walk-in. Never a
      pull, never a refusal.
    - The host's follow offer (a declinable trip offer) reaches a guest whose own fight is on only after that fight ends;
      `follow_host` holds it (pure `boss_intro::offer_waits`) and logs it.
12. **Mixed builds are safe by design.** The intro capability is the combat hello's new bit `caps::INTRO_WALKER` = 32
    (core `combat::caps`, this spec; spec 05 adds 16). A build 25 host uses decision 4's host-far hold and decision 7's
    far fight only toward a guest whose fresh hello offers 32; toward any other guest (build 24) it plays a guest-walker
    intro as a viewer with no warp: the original handler runs (the host plays the scene and sends the 0x68, the guest's
    wait resumes, vanilla on both), so no hold ends with a 0x66 into a guest that never sent `SCENE_PHASE`. A build 25
    guest uses `SCENE_SKIP`, `FAR_FIGHT` and the 0x68 drop's `BOSS_STARTS` only toward a host that offers 32; toward a
    build 24 host it is vanilla (that host may still warp itself in by its own decision 8; `build_info` warns of
    different builds). Research 3 still records what a 0x66 does to a guest's scene, for the logs.

## Research before code (read-only, results go in PORT item 146)

1. `0x140573C60`'s output id equals the instruction's first argument (the logs agree for 10000010, 60430000, 60420005,
   10000040). Fallback: take the id from the host's own play-request hook (`0x1405F4CD0`).
2. The EMEVD dispatcher (`0x1405692D5` / `0x140585480`): al=0 leaves the event on the same instruction, re-asked each
   step, with no timeout or side effect. Fallback: the far host puts the event into the game's own guest-style wait
   (event +0xE8 = 1, `0x140584B20`, `0x140588A20`, as the lobby-6 path) and at release resumes it as the consumer does
   (vtable +0x60 with the stored index, then `0x140584E20`).
3. The guest's 0x39 and 0x66 reads (update `0x140AADDA0`, `0x140AA7FE0`) match by id only and need no master-side scene;
   and what a 0x66 does to a guest whose scene is still playing (decision 12 avoids sending one to a build 24 guest).
   Fallback if 0x66 needs one: the guest calls `0x140AA7FE0(scene)` itself when the notice says host_sees = no.
4. `0x140A9E5D0` called from the tick only matches the id and sets the +0x134 mark (via `0x140AABC90`). Fallback: the
   host sets manager +0x14C |= 0x200 and sends 0x39 itself, as its update does.
5. The key guide (`0x140B03A2F`) is the only caller of `0x140A9E190`. Fallback: gate the hook on return `0x140B03A34`.
6. The ChrCtrl position chain reads the host's 4/4 copy on a guest; and the open-world frame: two logged positions of one
   player on neighbouring tiles (partner_motion's chunk_position lines) give `TILE_M` and the axis order. Fallback: the
   host's pose already sent for partner_motion; else the chunk test alone (same chunk = near).
7. What Lua 4111 / 2009[8] does (the host keeps it in case B either way; named in the item).
8. Every logged dump scanned for boss intros outside the recognised start events: those stay vanilla and are listed.
9. When the walker is a guest and the host's 0x68 arrives before the guest's own event stores its wait, the message sits
   at the head of the guest's queue (normally about 30 ms). If it can block longer: after 2 s rewrite the queued head
   entry's key so it plays directly (needs the consumer's entry layout from `0x14058A4B0`), and the orphan guard returns 1
   when the event reaches 2002 later. Stop rule: the entry layout not proven -> no rewrite; the queued 0x68 waits for the
   guest's own wait as vanilla does and the line logs how long (the orphan guard still stands).
10. **Block authority: can a guest own a block.** `0x140C96BB0` with a guest's id on the host (and with its own id on the
    guest): the guest's own set gains the block, the guest's characters there "run here" (`0x1403F4060` step 6: the
    NetChrSync flag bit 1, set by `0x1404DB980` on 0x17 or by the own set), wanted lists (0x16) go to the guest and it
    answers 0x17, and the host's copies stop running. Also: the owner table resend (`0x140C96A20`) carries a guest owner
    to that guest; nothing in the host's block loader or `0x1404E3120` re-claims the block behind our back (the claim
    sites listed). Fallback if the host-side setter refuses a guest owner: the guest-only alternative named in PORT
    (`0x140C96BB0(MOM, &block, &own_id)` on the guest alone) plus the host's `claim_own_blocks` skipping the block. If
    neither gives the guest's characters "runs here": decision 7 stops (its fallback ships).
11. **The boss's events on the guest:** which world tests the fight's events ask (2009[6], 2004[28], 1003[12..14],
    3[26]) and that answering them "own world" on the walker runs the AI, bar, music and defeat script there (the
    instruction ids read once per event with `door_watch::instruction_ids`, as `guest_interactions`). Includes what the
    defeat script's network parts (0x0e, 0xFD6, BlockClear2Start) do on a guest owner. Fallback: if a test cannot be
    answered without the host's game, decision 7 stops for that event only (listed), the rest stands.
12. **The kill reaches the host:** a boss flag of a block the host has not loaded is written by the host's flag setter
    into its world flags (the flag bank holds every block's flags whatever is loaded) and is on disk at the host's next
    save; the host's world reads it at its next load of that block (the boss stays dead). Fallback: the host queues the
    flag and writes it at its next load of that block (flag_sync's pending path), logged.
13. **The host's held events:** an event held at 2002 (or at its first authority test) for the whole fight costs nothing
    and is rebuilt at the host's next load of its block; a held event never resumes by itself (no timeout in the
    dispatcher, research 2). Also what the host's held events do when the host itself walks into that fog later in the
    same load: the walk is the host's own start; the hold is then released into the fight only if the guest's fight is
    over (else the host joins the guest's fight as a second player: its walk sets its own fight on, the block stays the
    guest's until the fight ends). Fallback: the host's events stay held until its next load; a host walk-in meanwhile
    gets the phantom fog (it can still walk through) and a log line.
14. **A host load, travel or rest during a far fight:** the host's load unloads its copies of the granted blocks without
    touching the owner pairs of blocks it does not load; its world reset (`0x1405F48C0`) on its own characters does not
    reset characters it does not run. Fallback: the host re-grants the blocks right after each of its loads (the grant
    step again) and logs the gap; if a host reset re-creates the guest's boss mid-fight, the guest's deferred reset rule
    still keeps the guest's own game untouched and the line names it.
15. **The host's fight state when its released event runs (decision 4's fallback):** every term of `CanWarp`
    (`0x1407C6040`), the grace's usable test (`0x1405AB070`, "+0x3E enemy near" via `0x1405AB640`) and the rest command
    that a running far boss fight sets on the host (a boss-battle flag, the bar slot, the boss music state, an enemy whose
    target is a player). Each such term gets an answer in our existing hooks (CanWarp's caller is already hooked by
    solo_rules item 1; the grace check by `check_condition`) while `far_fight_term` says far. A term outside a hookable
    function: the host's hold is kept until the walker's fight ends for that event (the boss then runs for the guest only
    if research 10 passed; otherwise that event is listed as "far host keeps the fight state").

Stop rules: research 2 with no safe fallback -> the host-far hold of decision 4's fallback is not built: a far host whose
blocks cannot be granted plays the intro as a viewer (no warp); `intro_far_none` still ships its case A part (the far
guest's 0x68 drop, independent of research 2). Research 3 or 4 with no working fallback -> the walker-guest skip in case B
"host near" is not built: the host keeps that skip (the old rule) and `intro_by_walker` still removes the warp (a far
fight's skip is the guest's own and stands). Research 10, 11 or 14 with no fallback -> `far_boss_on_guest` (196) is
reserved and decision 7's fallback ships (decision 4's host-far hold for a loaded block, the refusal message only for a
block the host has not loaded). Research 12, 13 or 15 failing only narrows (their fallbacks). Every other part stands
alone.

## Changes

Step 0 (built first, before spec 01, because spec 01's `gate_start` calls it): the core pure modules `nearby` and the
`wipe` additions. The rest of this spec in its place in the build order.

### `crates/unseamless-core/src/nearby.rs` (new, pure; step 0; used by this spec and spec 09)

```rust
pub const NEAR_M: f32 = 50.0;
pub const TILE_M: f32 = 256.0;
pub fn same_chunk(a: u32, b: u32) -> bool                  // the same block, or open-world tiles (60/61, one scale) within one
pub fn in_one_frame(from: (u32, [f32; 3]), to: (u32, [f32; 3])) -> Option<[f32; 3]>   // `to` shifted into `from`'s frame
pub fn near(this: (u32, Option<[f32; 3]>), anchor: (u32, Option<[f32; 3]>)) -> Near   // Near { near, dist_m, why }
```

### `crates/unseamless-core/src/wipe.rs` (step 0, additions only)

```rust
pub struct PlaceView { pub alive: bool, pub fresh: bool, pub fight: bool, pub this_area: bool }
pub fn counts_for_hold(rule: bool, copy_alive: bool, copy_in_chunk: Option<bool>, place: Option<PlaceView>) -> bool
pub fn down_or_out(rule: bool, seen_down: bool, others_out: bool) -> bool
pub fn host_confirms_absent_fight(host: bool, in_session: bool, host_in_that_fight: bool, guest_dead_in_fight: bool) -> bool
```

`rule` is `intro_by_walker`; off gives build 24's answers.

### `crates/unseamless-core/src/boss_intro.rs` (new, pure)

```rust
pub fn walker(host_body: bool, recorded_peer: Option<u64>, same_frame: bool) -> Walker
pub fn on_0x68(known_start: bool, near: bool, running: bool) -> Answer68            // Vanilla | Drop
pub fn orphan_guard(dropped_or_played: bool) -> bool
pub fn prompt(role: Role, controller_here: bool, only_follower_failed: bool) -> Option<bool>
pub fn release(ended: bool, phase_started_within_5s: bool, walker_gone: bool, held_for: Duration) -> Option<Why>
pub fn distance_start(host: bool, recognised: bool, inside_10000: bool, vanilla: bool, copy_in_radius: bool) -> bool
pub fn host_far_plan(peer_caps: u8, grant_ok: Option<bool>, block_loaded_here: bool) -> HostFar  // Viewer | Hold | FarFight | Refuse
pub fn grant_ends(walker_dead_reload: bool, blocks_unloaded_for: Duration, travel: bool, session_end: bool) -> Option<Why>
pub fn far_fight_term(judged_far: bool, entered: bool) -> bool                    // answer "not in a fight"
pub fn reset_waits(own_fight_on: bool) -> bool
pub fn offer_waits(own_fight_on: bool) -> bool
```

`fog_rules` gains `covers_cutscene(dump, index)`; `boss_start::host_ready` gains `HoldUnknown`; `combat::caps` gains
`INTRO_WALKER` = 32 (in `ALL` and its log word).

### `crates/unseamless-coop/src/boss_intro.rs` (new)

- Owns the bank-2002 handler hook, as a retn hook taken over from `cutscene_watch`'s log hook (cutscene_watch keeps its
  lines through a call into boss_intro), and the skip `0x140A9E5D0` hook (the walker guest's press, decision 6), taken
  over the same way from cutscene_watch's "cutscene skip request" log hook (one hook per site). The host-far hold and release, the orphan guard, the skip hooks and
  `SCENE_SKIP` / `SCENE_PHASE` handling, the notices; the far fight's grant (both sides), its world-test answers on the
  walker (through solo_feel's existing world-test hook: one new arm that asks `boss_intro::far_fight_event(event)`), its
  end and hand-back; the near/far record per (event, key, load) that `boss_bar_here` and `far_fight_term` read.

### Other files

- `solo_rules.rs` `log_my_world_now`: decision 4's covered-range answer. `claim_own_blocks`: skips granted blocks.
  `reset_busy`: decision 11's own-fight wait. The CanWarp and grace-usable answers of research 15 (inside the existing
  hooks, only if research 15 finds such terms).
- `solo_feel.rs`: the far fight's world-test arm (one call into boss_intro).
- `boss_start.rs`: the distance start callback, called from solo_rules' existing `STORY_DISTANCE_TEST` retn hook
  (`log_story_distance`, one added call); the walker record.
- `net_trace.rs`: the per-member read hook's 0x68 drop (answered_len 0).
- `boss_rules.rs`: `boss_bar_here` (decision 8: a far fight's bar is elsewhere) and the new `absent_fight_notice`
  (decision 9) with its call in `frame()`; `walker_rule()`'s body becomes `solo_rules::live_intro_by_walker()` (spec
  01 adds it returning `true`); `held_known` is only read. Spec 01 owns `gate_start`'s own-death branch,
  `death_driver`, `run_step_from_here` and `gate_step`; they call this spec's step 0 functions (decision 9).
- `follow_host.rs`: the offer waits during this game's own fight (decision 11).
- `combat_caps.rs`: offers `INTRO_WALKER` when `intro_by_walker` is on and boss_intro's hooks installed.
- `flag_sync.rs`: dispatch arms for kinds 62-66.
- `solo_rules.rs`: append `IntroByWalker` (193), `IntroFarNone` (194), `BossStartDistance` (195), `FarBossOnGuest`
  (196); `LIVE_ON` `true`; stamp `"[defaults 2026-12-08d]"`. `boss_start_any_player` (161) stays as is: it still lets a
  guest's body start the fight; with `intro_by_walker` off, build 24's decision-8 warp comes back (161 is the old
  behaviour's fallback).
- `check-source.cjs`: `0x140573960`, `0x140A9E190`, `0x140A9E5D0`, the EcTestDistance callback site, the return sites,
  `0x140C96BB0` and `0x140C96A20` (called), the research 15 sites if hooked; `hook::RETN_ARITY` rows (with matching
  `ARITY_TARGETS`) for the bank-2002 handler and `0x140A9E190` retn hooks. PORT item 146; items 29, 101, 127 and 128 get
  pointers; item 21's owner-map notes (the seventh to eleventh sets) get a pointer to the grant.

## Live switches and kinds

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `intro_by_walker` | 193 | on | behaviour | build 24: the host controls and skips every intro, a guest-walker start pulls the host in; the hold and wipe inputs of decision 9 are build 24's |
| `intro_far_none` | 194 | on | behaviour | everyone sees every intro (no near test, no 0x68 drop, no host-far hold) |
| `boss_start_distance` | 195 | on | behaviour | a guest cannot start a 3[3] (Margit-type) first encounter |
| `far_boss_on_guest` | 196 | on | behaviour (research-gated) | no block grant: decision 4's host-far hold (block loaded on the host), the refusal message (not loaded) |

Stamp `[defaults 2026-12-08d]`. Progress kinds: 62 `KIND_INTRO_NOTICE` {event, key, cutscene, walker, host_sees} host
-> guest before the 0x68; 63 `KIND_SCENE_SKIP` guest -> host; 64 `KIND_SCENE_PHASE` {started|ended, natural|skipped}
guest -> host; 65 `KIND_BOSS_STARTS` host -> guest; 66 `KIND_FAR_FIGHT` {ask|granted|refused(why)|ended(kill|wipe|left)
, event, blocks, walker} both ways. Hello capability `INTRO_WALKER` = 32 (decision 12). A build 24 peer offers no 32, so
none of these kinds is sent to it; if one arrives anyway it logs one unknown-kind warn and ignores it.

## Log lines

Budgets as `boss_start` (20 a load, 100 a session, each cap said once).
- `boss_intro: event {E} 2002[{i}] cutscene {C}: walker {host|peer-x} ({own body|guest start|distance start}); here
  {near|far} ({d} m to the fog, block {same|neighbour|B}, pos {read|unread}) - {played|dropped|held, sent by the
  mod|far fight|vanilla}`
- `boss_intro: event {E} index {i}: world test answered another world (walker {peer}) - no warp` or `... warp branch
  kept (test shape not found)`
- `boss_intro: 0x68 {E} key {K} cutscene {C}: {near - vanilla|far - dropped|not running, known boss start -
  dropped|unknown - vanilla}`; `boss_intro: {E} 2002[{i}] done with no wait ({dropped here|already played})`
- `boss_intro: host far - {C} sent to {peer}, not played; start held` / `start released after {s} s ({why}); 0x66 sent`
  / `peer {p} offers no intro capability - viewer, no warp`
- `boss_intro: far fight {E} blocks {list}: {asked|granted to {peer}|refused ({why})|own set +{n}|runs here {y|n} for
  {k} characters|ended ({kill|wipe|left}) after {s} s, blocks back to the host}`; `boss_intro: host claim skipped granted
  block {B}`; `boss_intro: host load during far fight {E} - owner pairs {kept|re-granted}`
- `boss_intro: skip prompt {given to this walker|withheld from the host|given back ({why})} for {C}`; `boss_intro: skip
  from {peer} for {C} - {host skip called|0x39 sent|refused ({why})}`; guest: `this player skipped {C} - host told; state
  0x2a3 after {t} ms`
- `boss_intro: 0x68 for {E} queued with no wait - resumed after {t} ms`; `boss_start: distance start by another player:
  event {E} entity {A} r {r} m, copy {peer} {d} m - started`; `boss_start: ... waits - hold state unreadable`
- `boss_rules: hold check - {peer} alive {y|n}, in this fight {y|n} (place {fight|no fight|none} {age} ms, copy chunk
  {same|other|?}) - {counts|out}`; `boss_rules: absent-fight wipe confirmed for {peer} (host not in fight {E}) - notice
  sent`; `boss_rules: bar of far fight {E} counted elsewhere`
- `solo_rules: world reset deferred (following the host's rest) - this game's own boss fight is on`; `follow_host: offer
  held - own boss fight on`; `boss_intro: far fight term {name} answered not in a fight` (research 15)
- On a host after a guest start (any case): boss_watch's target and anim line once a second for 10 s (does the boss act
  for the guest; who runs it).

## Failure paths (what the player sees)

- A hook byte check fails: that part stays build 24, one warning.
- The covered-range test not found: the warp branch is kept, with a line naming the event and index.
- The walker gone mid-scene: release, the host's prompt returns, 0x66 sent (only to a peer offering 32).
- The grant refused or not answered in 2 s: decision 4's fallback for a loaded block; for an unloaded block the refusal
  message and the vanilla phantom fog (the last resort only).
- 3 or more players: one walker; each partner judges itself; a far fight's blocks are granted to the walker only.

## Tests

`unseamless_core::nearby::tests`: `same_block_and_50_m_is_near`, `a_neighbouring_tile_counts`,
`two_tiles_apart_is_far`, `an_unreadable_position_in_the_chunk_is_near`, `positions_shift_by_the_tile_offset`.
`unseamless_core::wipe::tests`: `a_far_alive_partner_does_not_hold_the_walker`, `a_partner_in_the_fight_still_holds`,
`no_place_and_an_unreadable_copy_keeps_build_24`, `out_of_the_fight_counts_as_seen_for_the_wipe`,
`the_host_confirms_only_a_fight_it_is_not_in`, `rule_off_gives_build_24`.
`unseamless_core::boss_intro::tests`: `walker_choice`, `covers_cutscene_on_10002810_and_10002860` (Margit: index 29, not
27), `the_0x68_decision_table`, `orphan_guard`, `prompt_table`, `release_table`, `distance_start_table`,
`host_far_plan_needs_the_capability`, `grant_ends_table`, `reset_and_offer_wait_for_own_fight`, `far_fight_term_table`;
`boss_start::tests::host_ready_with_a_none_hold_waits_unknown`. `solo_rules::live_default_tests`: 193-196 on, stamp
`[defaults 2026-12-08d]`, end pinned at 196.

## Proof from normal play (no test sheet)

- The next first-encounter intro: the walker and near/far line with a distance on both games.
- A guest-walker intro with the host near: "no warp", "skip prompt given", "played".
- A guest-walker intro with the host far or in another area: "far fight ... granted", "runs here y", and at the end
  "ended (kill|wipe|left) ... blocks back to the host"; on a kill the host's boss flag line and spec 09's far banner; any
  host rest or travel meanwhile: "world reset deferred" on the guest and "owner pairs kept" on the host.
- A walker's lone death: "hold check ... out", the wipe line on the guest and "absent-fight wipe confirmed" on the host.
- The owner's report of who saw and skipped each intro.

## Still unknown

- How the guest's own start event reaches 2002[3] (about 30 ms after the host's, live; inferred to be the game's event
  sync), and whether it does so the same way when a guest walked in or for Margit's 3[26]-gated encounter.
- `NEAR_M` calibration (the lines log every distance); intros outside the recognised start events (research 8).
- How long the host's held events stay harmless in a long session (research 13 says rebuilt at the next load; the lines
  count them).

## Implementation notes

**Owner decision 7 (2026-12-08):** the owner chose "Research it": decision 7 and research 10-15 replace the first plan's
refusal. Only if that research stops does the refusal with "This boss wakes only while the host is in this area" ship,
and only for a block the host has not loaded.

**Build notes (2026-12-08, built in the copy, NOT run in game; PORT item 146). Where the code differs from this spec:**
- Research 11 stopped decision 7 (a guest's 2002 always waits; the warp branch is chosen by the 1003 test before any
  2002, so a grant asked at the intro comes too late; a guest owner running the boss cannot be shown read-only):
  `far_boss_on_guest` is reserved ("reserved: not built in build 25 (see PORT item 146)") and the fallback ships:
  decision 4's host-far hold for a block loaded on the host, the refusal for a block the host has not loaded. No
  `FAR_FIGHT` word is sent (kind 66 is read and logged only); `claim_own_blocks` is unchanged (no granted blocks).
- Decision 5: no game lookup of a distance test's other entity was found, so `boss_start_distance` is reserved too; its
  probe line ships (`boss_start::distance_probe`, once per event and load). Margit's first encounter therefore stays
  the host's body's start (its 3[3] runs before its 3[2]).
- Switch numbers in this copy: 185-188 after `crit_every_enemy` (184), stamp `[defaults 2026-12-08a]`; the merge
  renumbers them to 193-196 and the batch's stamp. The position test is `intro_switches_sit_after_horse_copy_vanilla_sync`.
- `fog_rules` gains `covers_intro(ids, at, first_arg)` (the existing `covers_cutscene` keeps its signature for spec
  2026-12-07c/02): a 1003[12/13/14] whose covered range holds 2002[11]/[12] with no other world test before that intro.
- The skip hook (`0x140A9E5D0`) is a `Retn` hook in boss_intro (row "boss_intro: the skip request"); its guards are 18
  bytes (the hook library moves 14 or more: three instructions), cutscene_watch's 13-byte guard is gone with its hook.
- The refusal decides "not loaded on the host" from the host's place and its kind 65 start list: the same chunk or the
  same legacy area is loaded, an open-world tile beside a legacy fog is unknown (not refused), anything unknown keeps
  build 24's guest-first fog.
- Decision 12: the progress words are broadcasts, so notices, start lists and phases are used only while every other
  game in the session offers `INTRO_WALKER` (a 3-player session with a build 24 game makes every guest-walker intro a
  viewer's).
- Decision 9: spec 01 (`gate_start`, `run_step_from_here`) is not in this copy, so `counts_for_hold` / `down_or_out` are
  built and tested but not yet called; the host's absent-fight notice (kind 51) ships and already lets a lone walker's
  guest act on its wipe.
- Decision 11: the "follow offer" is follow_host's pending move (`follow_pending`), held while this game's fight is on.
- Research 9: no queue rewrite (the consumer's entry layout is not proven); a 0x68 whose event already holds the
  guest's stored wait is never dropped.

**Review of the build (2026-12-08, 21 findings; fixed in the copy, NOT run in game; PORT item 146 "Review fixes"):**
- Fixed:
  - The walker guest dropped its own 0x68 when it came before the host's notice: a guest's own body making a test of
    one of the host's listed boss starts true is kept for the load (`boss_intro::record_own_walk`, from boss_start's
    vanilla-true path), and the 0x68's anchor is core `anchor_for_0x68`: this guest walked in (own test or notice) ->
    never dropped; a notice naming another walker -> that walker's copy (the third-player finding); else the host's copy.
  - A drop record lived 60 s: it now lives for its whole load (`keep_drop`), used up only by its own 2002.
  - `entered` was never set after the release: boss_rules passes the bar's boss character to `bar_elsewhere`; the host
    counts as entered once its block is in the fight's chunk and its body within `ENTER_M` (50 m) of the boss
    (`entered_by`, kept for the load; line "host entered far fight ...").
  - The early end: the far host sends 0x66 {id} once the walker reports its scene started (`end_early`; research 3: an
    early 0x66 only sets the bit the end step reads), so the walker's follower end never waits for the release; the
    release's 0x66 still goes.
  - "No scene within 5 s" counts from the host's own 0x68 send and never fires once a start was reported (`release` takes
    `started` and `since_sent`); the start line logs its lag after the 0x68.
  - During a hold a busy lock or an unreadable event answers 0 (a lock-free hold word, `held_event`), never the game's
    handler; the hold and decision records are written with the waiting lock.
  - The host's absent-fight confirmation could never fire (a dead guest's place says alive with fight off): the host now
    confirms by its own reads for a fight it was judged far from (`absent_walker_wipe`: its far record, not entered, no
    fight of its own, the walker's copy dead, that fight's bar seen within 15 s, no other living player). Kind 51 then
    names its target (`absent_text`: blocks `|p` + `player_word`); `death_reset_pending` ignores a notice naming another
    player (a build 24 game cannot read those blocks and ignores it). boss_rules' place-based notice is kept, targeted.
  - follow_host's held move and solo_rules' deferred reset applied to any own fight (the Grafted Scion's scripted loss):
    now only to a fight this guest walked into (`walked_here`: the host's notice named it this load), the move held at
    most `OFFER_HOLD_MAX` (20 min).
  - `INTRO_WALKER` is offered only with all three hooks and the id match in (`offers_walker`).
  - Switch off = build 24's path: `intro_by_walker` off in the switch file at start installs none of boss_intro's hooks
    (`solo_rules::intro_by_walker_off_at_start`); cutscene_watch puts back build 24's log-only hooks on any site
    boss_intro did not take (the bank-2002 one gated by `melina_watch` as in build 24; boss_intro's guards).
  - Research 9's line: "0x68 for {E} queued with no wait - resumed after {t} ms" (and "- no wait stored within 60 s").
  - boss_watch's line after a guest start (`boss_watch::guest_start_line`, once a second for 10 s on the host, with
    `boss_target_watch`): each bar boss's anim, HP and AI target, "no AI of this game" when its AI does not run there.
  - Decision 11's fallback message: the walker guest whose host was far is told "The host left this area - the boss
    fight ended" once when the host's fresh block no longer holds the fight's block (`host_left`); logged. Nothing is
    forced: the boss goes with the block by the game's own unload.
  - Found while fixing it: the refusal and that message read the host's block from its place message, which is sent only
    around deaths, so the refusal almost never fired. Kind 65 now carries the host's own block (`starts1 ... @{block}`,
    sent on change and every 30 s; kind 65 is new in build 25).
- Rejected: none outright. The research 11 finding is right that two of the three reasons were not stops (a guest's
  2002 waiting is in decision 7's design; the grant could be asked at the walker record); PORT 146 now says so. The
  stop stands on the third: no event's world tests could be shown to run the boss on a guest owner read-only, so no
  per-event list could be made, and an unproven owner grant in the owner's normal play risks a boss broken on both games.
- Left open (owner decision or a live run):
  - Decision 7 (far fight on the guest): stays reserved; building the grant behind `far_boss_on_guest` with its "runs
    here" lines needs the owner's OK to ship an unproven grant. boss_watch's new guest-start line answers "who runs the
    boss" for the fallback in normal play.
  - Decision 5 (distance start): the test's own routine resolves both ids through the game's generic entity-distance
    routine, which handles several entity kinds; no lookup of the other entity alone is proven. Reserved; the owner
    should agree to the reservation or ask for that research.
  - Research 15: whether the released boss event puts SpEffect state 0x116 on a far host (CanWarp) and the rest
    command's terms are not read; no line yet names a refused travel.
  - A lone walker's hold when the host was NEAR (watched, stayed out): needs spec 01's `counts_for_hold` /
    `down_or_out` wiring at the merge; the host's own confirmation covers only fights it was judged far from.

## Build 25 merge

- Build 25 merge (2026-12-08): final switches 193 `intro_by_walker`, 194 `intro_far_none`, 195 `boss_start_distance`
  (reserved), 196 `far_boss_on_guest` (reserved), stamp `[defaults 2026-12-08d]`, PORT item 146; progress kinds 62-66;
  hello bit 32 beside spec 05's 16 (`caps::ALL` 63, names in bit order). Decision 9 is now called by spec 01's
  `gate_start` and death driver (`counts_for_hold_here` / `down_or_out_here`, `walker_rule()` = this switch), so a lone
  walker's hold with the host near is a wipe too (NOT run in game). Combination fixes: core `nearby` is this spec's
  file (spec 09 had built its own copy; its non-finite-distance guard is kept here, test
  `a_distance_that_is_not_a_number_is_unread`); boss_intro's three `Retn` hooks go through `hook::place_retn`.

## Cross review of build 25 (2026-12-08; static and unit tests only, NOT run in game)

- Decision 9 at spec 01's call sites now applies only to a death in a boss fight (spec 01's cross review notes,
  `rule_here()`); the place view folds every sender (3+ players).
- Absent-fight notice after a kill: a guest dead after (or held through) a boss the host killed still says "dead, fight"
  for its fight's 15 s tail, which can outlast the host's own fight mark, so the host confirmed a wipe and the guest
  reset the beaten arena's flags. `absent_fight_notice` now tracks `BOSS_DEFEATS` every frame and sends no notice within
  core `wipe::ABSENT_AFTER_DEFEAT` (30 s) of a defeat seen on the host (line "absent-fight wipe not confirmed ... a
  boss was defeated N s ago: a kill, not a wipe", once per defeat). Test `wipe::tests::a_kill_holds_the_absent_fight_notice_back`.
- A second far hold (3+ players: two guests entering two intros in one load while the host is far) overwrote the first
  hold: the first walker never got its 0x66 and the live hold's marker was cleared. Now one hold at a time: a second
  far intro while another is held in the same load runs as build 24 did (vanilla on the host, decision line "event N is
  held; one hold at a time"), and the "hold is gone" branch clears the marker only while it names that hold. Test
  `boss_intro::tests::a_second_far_hold_waits_for_the_first`.
- Still open (unchanged): decision 5 (`boss_start_distance`, reserved). A guest alone cannot start a Margit-type distance
  start with the host far, and nothing tells the guest why; it needs the research named above (the test's other
  entity, or the test's own routine with the guest copy) and the owner's word on the reservation.
- PORT item 146.
