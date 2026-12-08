# 07 - Melina at the grace on both screens, and her Roundtable "yes" works for a guest

Date: 2026-12-07 (plan; the session ran 2026-12-08 01:40-02:26 UTC). Game: ELDEN RING 2.7.2.0. All paths are relative
to the repo root. Nothing in this spec was built or run. Evidence labels as in 01.

Logs: H, G1, G2, G4 as in 01. Each PC's own clock.

Source: the melina_visible judge (report 2, high confidence) and the roundtable_yes judge (report 7, high on why yes
did nothing, medium on why the offer came). One spec because both edit talk_sync's talk-command 128 hook and the
grace-talk spawn path. Report 6's link (Melina standing at an in-place switch) is designed out here; the crash itself
is spec 01.

Owner:
- "Melina cutscene played for the guest, but the after part where she sits next to you at the grace, the guest could
  not see or hear her."
- "The guest also got their own Melina to the roundtable cutscene and prompt, but clicking yes did nothing."

## Goal

- When Melina appears at a grace on one player's game (the host's or the guest's), the other player sees her standing
  beside that player and hears her lines, as in Seamless. She is the talking player's: only that game ends her.
- A guest's "yes" to Melina's Roundtable offer takes the guest to the Roundtable Hold, in the host's world; the host is
  offered to follow, never forced (owner decision 3).
- Both saves end in the game's own arrival state, so neither game re-offers the trip or warps at home; trip flags never
  leak into the other world.

## What is true today

Melina at the grace (live, static)
- Melina at a grace is a local dynamic character: the talk instance's CSTalkDynamicChrCtrl (at +0xA8) creates her after
  the grace talk's ESD issues talk command 128, only on the resting player's game. Nothing networks her body.
- Her voice and subtitles come from her own talk script (ESD 3000, block 0xFFFFFFFF), which exists only where her body
  exists. Build 23's talk relay already sends every one of her lines (61 sent from the host, all "own playing"); the
  guest receives them (43 in G1, 18 in G4) but each logs "own none, entry none": no script with that key, nothing plays
  (0 "playing the other player's talk ... ESD 3000" lines in any log).
- The host's 128 lines: H 01:51:32.33 (anim 20006), 01:53:55.79 and 02:01:13.21 (anim 20000), all args [2180,
  21800000, 1, 3000, x, 1, 2.0, 1.047]; the NpcParam 21800000 look line on the host at H 01:51:40.18.
- The same gap the other way: G4 02:11:23.18 the guest's own controller spawned her in the host's world (look line G
  02:11:25.82, lines sent from 02:11:30); the host received them as "own none". That session ran about 14 more minutes:
  a Melina made by a guest's game in the host's world is safe.
- Build 22's premises are disproven: her lines do go through TalkScript::Update, and WorldTalkMan+0x9350 is not the
  grace talk (the poll read garbage; every 128/129 line says "controller ... unknown").
- Static: the controller is stepped inside TalkScript::Update `0x140EA2B10` (instance update `0x140E9C470` ->
  controller state machine `0x140E9EB40` through [ti+0xA8]'s vtable +0x48), behind a distance gate, resting or not.
  Command 128 (`0x140E9F080`) acts only in state None (stores +0xB8..+0xD4, sets +0xB0 = 1); command 129 acts only in
  states 2..3. Create passes its own stack locals to the placement `0x140E9F740` as rdx and r8 and copies them into the
  create request after the call (overwriting [rdx] and [r8] at the placement's entry moves her). The getters
  `0x1403F0E20` and `0x1403EEB80` are generic ChrIns getters. The Remove step `0x140EA07B0` takes only rcx (deletes
  through WorldChrMan, clears +0xA8 and +0xB1, state None).

The Roundtable yes (live, static)
- In vanilla, Melina's yes only sets flags 104 (accepted) and 11109786 (the m11_10 "came with Melina" flag); common
  event 945 makes the trip: sync off; a world-type end test; end if 105; wait for "my world" AND 104; WarpPlayer
  m11_10_00_00 start 11100980 popup 61000; set 945 (the same dump on both games).
- On the guest in the host's world the event cannot make the trip: in G4 it had already ended at "end if 105" in the
  pre-join home load (G 02:10:51.80; 105 on in its own save since G2's home load at m11_10); after the join 105 is on
  in the host's view too (groups 0-5 and 9 point at the host's data in mode 1); and a waiting copy reads "my world" = 0
  on a Client (G1 01:42:05.97). Nothing of ours turns a guest's acceptance into a trip, so the yes flipped only
  11109786 and Melina fell through to her grace menu.
- Why it was offered (medium): very probably block flag 10009655, which the talk sets after the invitation lines: the
  host has it on since H 02:01:32, yet in session the guest's talk turned it off -> on (G 02:11:36.53). Map-block flags
  are per-world on a guest in mode 1 and not in packet 0x10, so every guest rest at a Stormveil grace replays the
  invitation (G2 02:09:02, the report-6 moment; G4 02:11:23). Spec 08's world mirror carries 10009655 to the guest.
- Side effects of build 23: (a) the guest's Talk flag 11109786 counts as a story flag: sent to the host (re-armed the
  host's world at H 02:11:48.28) and written into the guest's own save; event 11103775 then skips its one-time message
  branch once. (b) The host's arrival flag 105 (Emevd, 1.1 s after the load) is dropped by LOAD_SETTLE (no flag_sync
  line for it), so a following guest's save gets 104, 945 and 11109786 but not 105, and its own event 945 warped it to
  the Roundtable at home after the instant leave (G1 02:02:22.48 "is my world -> 1", "warp requested, remote world
  false"; G2 starts in m11_10).
- Precedent: a guest's own WarpPlayer at rva 0x5f8e5e (G1 01:50:22) logged "offering the others to follow" and "stays in
  the host's world"; the host answered the follow dialog Yes at H 01:50:24.4.

## Decisions

From the judges, kept
1. **The Melina mirror**, symmetric: whichever game's own grace talk spawns her (NpcParam 21800000 only) tells the
   others (SHOW with the eight 128 args, the talk script's key and a sequence; a heartbeat every 5 s; HIDE on her 129,
   her controller going null, a load or a map exit). The host relays a guest's SHOW/HIDE to the other guests once.
2. The receiver arms its own grace controller with the game's own command 128, inside talk_sync's update hook for the
   script with the same key, only when that controller is idle (state None, +0xA8 null, +0xB0 0); the original update
   then runs the game's own Create / WaitActivate / Active in the same frame. We never build a request and never call
   the WorldChrMan create. Not created within 2 s -> +0xB0 back to 0, logged.
3. Placement: a byte-checked jump-back hook at `0x140E9F740` (single caller) that acts only for our armed controller and
   overwrites [rdx] and [r8] with the two getters called on the sender's character as drawn here (owner decision 1:
   beside the talking player). Sender not drawn -> left at this player, logged.
   **Corrected 2026-12-08 (plan 2026-12-08/08, PORT item 150):** the placement reads the main player itself and writes
   both outputs on every path, so this jump-back write had no effect; build 25 makes it a returning hook that copies
   the resting player's placement result after the game's own.
4. She is listen-only on the receiver: her lines are never reported; a talk start (env 56) on her instance is refused in
   `solo_rules::log_talk_env`; a talk her own ESD starts is ended and logged. The existing listener plays the sender's
   lines on her.
5. The receiver's own 129 (its sit or stand) is skipped only for the mirrored controller (owner decision 2: the watching
   player's sit does not dismiss her). Its own 128 while mirrored: the mirror state is dropped and she becomes this
   game's own (handover); a later HIDE is ignored.
6. Ending the mirror: HIDE, 12 s without a heartbeat, the sender leaving or the session ending -> the game's own 129 from
   that script's update. A load: the instance's destructor deletes her. TEARDOWN or instant_leave's in-place switch:
   the Remove step `0x140EA07B0` on our controller from the game thread, only if that controller's script updated in
   the last 0.5 s of this load; otherwise "not touched (stale)". No character pointers are kept.
7. The +0x9350 poll is retired; the 128/129 lines name the running script's key, whether rcx is [ti+0xA8] and the state.
8. **The Roundtable trip**: a guest's Talk set of 11109786 or 104 (on, tag kind 3, world type != 0, in a session,
   counted even when 104 already reads on) queues a trip; the travel tick makes it within 3 s through the warp entry
   `0x1405F8DD0` (the EMEVD WarpPlayer path, whose return rva 0x5f8e5e the existing hooks treat as a guest script trip:
   solo_rules keeps the guest in the host's world, travel offers the host to follow).
9. **The arrival state**: a guest's completed load into block 0x0B0A0000 (own trip or following) writes 104, 105, 945 on
   and 11109786 off home. The host lets 105 through LOAD_SETTLE when it turns on [Emevd] within the settle after a load
   into m11_10 and was off before (allow-list `ARRIVAL_STORY = [105]`, built like the KIND_MELINA_DONE bypass).
10. **Trip flags are never shared**: 11109786 goes on a never-shared list (not sent, not applied on receive);
    `host_refuses_story` refuses it from older guests.
11. The stale re-offer: nothing built on a guess; spec 08's mirror of group 10009 is expected to end it (the probe line
    confirms), and if it does not, the next plan reads the ESD gate.

## Research before code (read-only, results go in PORT item 132)

1. Byte-check the prologues of the placement `0x140E9F740` (new jump-back hook) and of command 129 `0x140E9F120` (now a
   returning hook: add its RETN_ARITY row; keep the existing log line).
2. The distance gate in TalkScript::Update (the field compared before the instance update): the range in which a grace
   controller steps.
3. WaitActivate (`0x140EA0830`) and Active (`0x140EA02F0`): any dependence on the main player beyond the look-at (a
   dismiss when the main player is far).
4. Melina's talk ESD 3000 conditions with 4651 and 4653 off: does she start a talk or offer "Talk"?
5. The Remove step is safe outside a controller update (WorldChrMan delete `0x14050B5C0` has non-update callers).
6. The ESD executor `0x140EA87F0` (where 128 is called) runs inside TalkScript::Update, so `LAST_SCRIPT` is the spawning
   script.
7. `0x1405F8DD0`: its argument layout (map bytes in ecx, edx, r8d, r9d; the fifth a pointer to the entity; -1
   replaced), the globals it reads, and that it needs nothing the EMEVD executor's context provides (the travel tick
   runs in our own frame task on the game thread, not inside the executor; the same check as spec 04's R3); what
   `0x14067BCE0(61000)` does (skip that call if unclear).
8. Which event sets 105 at the m11_10 arrival (host log around H 02:01:48.14, door_watch lines) and whether it ends on
   world type 1.
9. solo_rules, travel and follow handling of m11_10 (a no-multiplayer area in vanilla) for a guest-led trip while the
   host is elsewhere; the plan notes on the Roundtable (plans 2026-12-04..07b, PLAYTHROUGH-RISKS P11).
10. door_watch keeps event 945's WarpPlayer bytes for argument reading; 11109786's only reader is event 11103775.
11. Progress kinds: 52 and 53, checked against every KIND_ constant (48-50 are claimed by the unbuilt combat plan).

Stop rules (each part alone; a switch left gating nothing keeps its index as a reserved entry, as the README says)
- The mirror (`melina_mirror`) is not built if research 3 or 4 shows the receiver's own controller or ESD 3000 acts on
  the receiving game's player or flags in a way listen-only (decision 4) cannot hold off, or research 5 shows the Remove
  step unsafe outside a controller update (no safe teardown before an in-place switch). A placement prologue that
  differs (research 1) only leaves her beside the receiver (decision 3's fallback), it does not stop the mirror.
- The trip (`roundtable_trip`) is not built if research 7 shows `0x1405F8DD0` needs the EMEVD executor's context or a
  lock our frame task does not hold, or research 9 shows a guest-led load into m11_10 inside the host's world is
  refused or breaks the session. Decisions 9-10 (the arrival rule, the never-shared list) do not depend on the trip
  call: they still ship under `roundtable_trip`, whose `LIVE_NAMES` text then names only them, with one install line
  saying why the trip was not built.

## Changes

### `crates/unseamless-core/src/melina_mirror.rs` (new, pure)

```rust
pub enum Arm { Arm, NotShown(&'static str) }
pub fn arm(ready: Ready, controller_idle: bool, own_melina: bool, seq_seen: bool) -> Arm
pub fn on_own_128(mirrored: bool) -> Handover            // drop the mirror, she is ours
pub fn skip_own_129(mirrored: bool) -> bool
pub fn hide_due(last_beat: Instant, now: Instant, hide_seen: bool, sender_gone: bool) -> bool   // 12 s
pub fn relay(host: bool, from_guest: bool, already: bool) -> bool
pub fn mirrored_npc(npc_param: u32) -> bool               // 21800000
```

### `crates/unseamless-core/src/roundtable.rs` (new, pure)

```rust
pub enum Yes { Trip, Refuse(&'static str), Ignore }
pub fn guest_yes(world_type: u8, in_session: bool, alive: bool, loading: bool, cutscene: bool, queued_this_talk: bool) -> Yes
pub fn arrival_story(id: u32, class_emevd: bool, after_load_into_m11_10: bool, was_off: bool) -> bool
pub const NEVER_SHARED: [u32; 1] = [11109786];
```

### `crates/unseamless-coop/src/talk_sync.rs`

- The 128 hook (`on_spawn`) acts: with `melina_mirror` on and `mirrored_npc`, the spawner is `LAST_SCRIPT` (checked
  [[script+0x28]+0xA8] == rcx); send SHOW (kind 52: id = sequence, who = the eight args and the key); after +0xA8 is
  set (within 3 s), a heartbeat (the same SHOW again) every 5 s. Other NPCs: "not mirrored: NpcParam N".
- The 129 hook (`on_dismiss`) becomes returning (RETN_ARITY row): on the sender, a 129 in states 2..3 on that controller
  sends HIDE (kind 53); on a receiver, the original is skipped for the mirrored controller.
- `on_update`: the pending SHOW is armed for the script with the same key (decision 2); the 2 s create check; the hide
  (129 from that script's update); the handover on an own 128.
- `on_progress`: the new kinds (the host relays once).
- The +0x9350 poll (`GRACE_POLL`, `read_grace`, `poll_wanted`) is removed; the 128/129 lines gain the running script's
  key, "controller of that script: yes/no" and the state.
- The invitation probe: on a grace-talk 128 and on the first 10010500 or 10010600 line, once per talk.

### `crates/unseamless-coop/src/melina_mirror.rs` (new)

- The placement hook at `0x140E9F740` (decision 3), the teardown entry `remove_before_switch()` (decision 6), the
  mirror state (no character pointers).

### `crates/unseamless-coop/src/solo_rules.rs`

- `log_talk_env`: env 56 (a talk start) on the mirrored Melina's talk instance is refused, one line; her own ESD's talk
  start is ended (the talk end path talk_sync already uses), one line.
- Append `MelinaMirror` (171), `RoundtableTrip` (172); `LIVE_NAMES`:
  - `("melina_mirror", "Melina at a grace is shown on the other players' screens beside the player she talks to, listen-only, by their own grace controller; only the talking player's game ends her (talk_sync.rs, melina_mirror.rs, solo_rules.rs)")`
  - `("roundtable_trip", "a guest's yes to Melina's Roundtable offer takes the guest there in the host's world (the host may follow); the arrival flags go into both saves; trip flags are never shared (travel.rs, flag_sync.rs)")`
  `LIVE_ON` two `true`; `LIVE_FILE_STAMP` -> `"[defaults 2026-12-07n]"`.

### `crates/unseamless-coop/src/instant_leave.rs`

- Before the in-place switch (`switch_home`) and at TEARDOWN: `melina_mirror::remove_before_switch()`.

### `crates/unseamless-coop/src/flag_sync.rs`

- `after_set`: before the `id == 0 || state == old` early return, a cheap id test: 11109786 or 104 on, Talk class, world
  type != 0, in a session, `roundtable_trip` on -> `travel::queue_roundtable_trip()` (never a warp inside the setter).
- `after_set` / `story_flag`: `NEVER_SHARED` ids are not sent; `ARRIVAL_STORY` (105) passes LOAD_SETTLE per
  `arrival_story`; a line for every other Emevd flag held by the settle after a load (cap 200).
- `host_refuses_story`: refuses 11109786.
- `home_write` becomes `pub(crate)` (travel.rs writes the arrival state through it; today it is private).
- The KIND_STORY receive: `NEVER_SHARED` ids are refused (one line each).
- The progress dispatch gains the arms for kinds 52 and 53 (append-only table).

### `crates/unseamless-coop/src/travel.rs`

- `queue_roundtable_trip()` and its tick: within 3 s, when `guest_yes` says Trip (alive, in the world, not loading, no
  cutscene, no warp pending, not FOLLOWING, no follow dialog up): byte-check `0x1405F8DD0` and the warp core, call it
  with event 945's own WarpPlayer arguments (door_watch's dump), else the constants seen identically on both games
  (0x0B0A0000, 11100980); `0x14067BCE0(61000)` only if research 7 settles it. Refusal: one
  `coop_messages::show` line, "Melina's trip: can't travel right now ({why})".
- After a completed load into 0x0B0A0000 with world type != 0: `flag_sync::home_write` 104, 105, 945 on and 11109786
  off; one line.

### `scripts/port/check-source.cjs`

- The placement hook's prologue, command 129's prologue and arity row, `0x1405F8DD0` and the warp core's entries.

### `docs/PORT-2.7.2.0.md`

- Item 132: the controller facts, the mirror, the trip call, the arrival rule; item 112's +0x9350 premise marked
  disproven.

## Live switches

| name | index | default | kind | off means |
| --- | --- | --- | --- | --- |
| `melina_mirror` | 171 | on | behaviour | Melina only on the resting player's game (build 23); the new 128/129 lines are written anyway |
| `roundtable_trip` | 172 | on | behaviour | a guest's yes does nothing (build 23); 105 dropped by the settle; 11109786 shared |

Stamp: `[defaults 2026-12-07n]` (both). Progress kinds 52 `KIND_MELINA_SHOW`, 53 `KIND_MELINA_HIDE`.

## Log lines

Sender
- `melina_mirror: Melina shown here by talk script {s} (ESD {e} block {b}) args [..] - told the other players`
- `melina_mirror: created after {n} frames` / `melina_mirror: dismissed ({anim}, {t} s, {why}) - told`
- `melina_mirror: not mirrored: NpcParam {n}`
Receiver
- `melina_mirror: {who} has Melina (ESD {e} block {b}) - armed this game's controller (state None)` / `... not shown:
  {no such talk script updating here|controller busy {state}|own Melina|sender not drawn|loading|cutscene|waiting for the
  world reset|switch off}`
- `melina_mirror: placement moved to {who} as drawn here ({x},{y},{z}); {d} m from the sender's spot` / `... sender not
  drawn: left at this player`
- `melina_mirror: created after {n} frames; her talk script ESD 3000 seen after {n} frames` / `... not created within
  2 s: state {s} - unarmed`
- `melina_mirror: own grace talk's dismiss skipped (mirror stands)` / `own 128 while mirrored - handed over` /
  `talk start on the mirror refused` / `her own talk {t} ended (listen-only)` / `hidden ({why})` / `removed before the
  in-place switch` / `not touched (stale)`
Roundtable
- `roundtable: invitation on {host|guest} world {t} lobby {l} - view 104/105/945/11109786/10009655 = {a}/{b}/{c}/{d}/{e};
  own save = {..}`
- `roundtable: Melina's yes on this guest - trip queued` / `... trip made (block 0x0b0a0000 entity 11100980)` / `...
  refused: {why}`
- `roundtable: arrived at m11_10 ({own trip|following}) - own save 104/105/945 on, 11109786 off written`
- `flag_sync: Emevd flag {id} on {s} after a load - held by load settle, not shared` (cap 200) / `flag_sync: arrival flag
  105 shared past load settle` / `flag_sync: trip flag 11109786 from {peer} refused`
The existing "playing the other player's talk ... ESD 3000" line proves she is heard; the NpcParam 21800000 look line
proves she is seen.

## Failure paths (what the player sees)

- No grace talk script with that key updating on the receiver (far away): she is not shown (she would be far anyway).
- Not created in 2 s: unarmed, logged; build 23 for that sit.
- Sender not drawn: she stands by the receiver.
- The trip cannot run (dead, loading, a cutscene): the guest sees "Melina's trip: can't travel right now (...)"; the
  talk continues as today. A byte-check failure: one line, the same message.
- An older peer: build 23 logs the new kinds as unknown (one warn per message) and ignores them; the build-mismatch
  message tells both players.

## Tests

`unseamless_core::melina_mirror::tests`: `armed_only_when_ready_and_idle`, `own_melina_wins_and_handover`,
`one_arm_per_sequence`, `hide_for_one_never_shown_is_a_noop`, `a_stale_heartbeat_hides_her`,
`own_129_skipped_only_while_mirrored`, `listen_only`, `teardown_removes_before_the_switch`, `host_relays_once`,
`npc_param_filter`.
`unseamless_core::roundtable::tests`: `a_guest_in_another_world_gets_a_trip`, `the_host_is_ignored`,
`dead_loading_or_cutscene_refuse`, `one_trip_per_talk`, `flag_105_passes_only_on_a_real_arrival`,
`other_emevd_flags_in_the_settle_are_held`, `flag_11109786_never_shared` (a Rust test name cannot start with a digit).
`solo_rules::live_default_tests`: 171-172 on, stamp `[defaults 2026-12-07n]`, end pinned at 172.

## Proof from normal play (no test sheet)

- Any grace rest that brings Melina (the first rest in a new region, or a talk with her): the other game's
  `armed this game's controller`, `placement moved to ...`, `created after n frames`, the NpcParam 21800000 look line
  and "playing the other player's talk ... ESD 3000" lines; the owner reports both saw and heard her.
- A guest offered the Roundtable again (or a new character's first offer): `Melina's yes on this guest - trip
  queued`, `trip made`, the host's follow offer, `arrived at m11_10 ... written`; the guest's next home load does not
  warp it.
Disproven by: SHOW sent with no `armed` or `not shown` line on the receiver, or a yes with no trip line.

## Still unknown

- What ESD 3000 does with the receiver's flags (designed out by listen-only; probed by "her own talk ended").
- The range of the distance gate (probed by "not created within 2 s").
- Whether the mirror ends the stale re-offer (spec 08's 10009655).
- Whether a guest alone in m11_10 inside the host's world loads and plays well (so far only by following the host).
- How Seamless shows her (Themida-packed); the owner's account is that both players see her.

## Implementation notes

Built 2026-12-07 in the par24 copy `melina_both_screens`, NOT run in game. Research answers: PORT item 132. No stop rule
applied: the mirror and the trip are both built. Where the code and this spec differ, the code won:

- Indices and stamp: `melina_mirror` 158 and `roundtable_trip` 159, stamp `[defaults 2026-12-07h]`, 160 entries in this
  copy (the spec's 171 / 172 and `07n` are assigned by the merge). The end and stamp pins moved to
  `roundtable_trip_ends_the_table`; the old end test is renamed `rejoin_retry_follows_link_lifecycle` (the merge kept `rejoin_retry_sits_after_link_lifecycle`, the other copies' name).
- door_watch keeps no WarpPlayer bytes (text lines only), so the trip always uses the constants both games' event 945
  dumps showed: [11, 10, 0, 0], entity 11100980, popup 61000 (research 7 settled the popup setter: it only stores the
  popup id). `TRIP_CORE_RET_RVA` is checked by check-source as the warp core's call site in the WarpPlayer entry.
- The trip's "busy" checks are this build's own state: a follow under way (`FOLLOWING`), a host trip being taken along
  (`AUTO`) and our follow dialog up. There is no separate "warp pending" flag; a trip already made in this talk is the
  30 s one-trip-per-talk rule.
- The 128 and 129 hooks are installed whenever `melina_mirror` is not off in the switch file at start (the mirror needs
  them with `melina_watch` off); only the talk start probe still follows `melina_watch` at start. (Review fix below:
  `melina_mirror` off at start gives build 23's hook set.) talk_sync's old session tick (the poll) is gone; `melina_mirror::tick` takes
  its place in session_actions.
- Hide carries the anim and seconds of the sender's 129 (default 20010, 1.4 s, the only values seen in the logs), so the
  receiver's own 129 plays the same dismiss.
- `Arm::NotShown` also covers "already armed for this sequence" (a heartbeat of the same sequence): no line, nothing
  done.
- TEARDOWN: this copy has no game-thread TEARDOWN hook to call from. The session end hides a mirror through the game's
  own 129 from her script's next update (decision 6's first path); the Remove step runs only from instant_leave, before
  `switch_home` (review fix below: no Remove from the frame tick).
- The refused env 56 is the one on her ESD 3000 script's talk instance (`HER_TI`, learned when talk_sync's update hook
  sees that script), the instance whose talk the listener plays; `refuse_talk_start` takes it as an `Option`.
- Research 4 (ESD 3000 not readable statically) added a listen-only probe: each flag her script sets on the receiving
  game is logged (capped), so "what ESD 3000 does with the receiver's flags" is answered by normal play.
- The controller (ti+0xA8) is read only for talk instances the mirror follows (her grace script or our armed one),
  never for every script, so no other script's fields are read as a controller.
- The invitation probe runs inside talk_sync's update hook, so it is written only while `talk_sync` is on.
- An arrival write also runs for a guest whose load into m11_10 is not a trip (an instant join inside the Roundtable);
  it says "following" then. The write is idempotent.
- `flag_sync/melina_share.rs` (not listed by the spec) changed: build 22's `melina_news` call and `is_melina_flag`
  (which only woke the retired poll) are removed, with that test assertion.
- Every new `*_PROLOGUE` is paired with its `*_OFFSET` (check-source finds and checks each): `MELINA_PLACE`, `CHR_POS_GETTER`,
  `CHR_ROT_GETTER`, `TALK_CHR_REMOVE`, `TRIP_WARP`, `TRIP_POPUP`.

### Review fixes (2026-12-07, static, NOT run in game)

Eight review findings (three lenses) were checked against the code and the static facts above (research 2: the
controller steps only behind its script's distance gate, inside TalkScript::Update, after talk_sync's entry hook; the
Remove step skips its delete when +0xA8 is null and never clears +0xB0).

- **Fixed: the handover never happened once she stood** (three findings, one defect). `on_128` returned for every state
  but None before it tested the mirror, so this game's own grace talk asking for her while the mirror stood (state 2
  or 3: its sit, "Talk to Melina", her Roundtable invitation) stayed listen-only (env 56 refused, her own talk ended,
  its own 129 skipped) until the sender stood up. Now `unseamless_core::melina_mirror::own_128(is_script_ctrl, state,
  mirrored)` decides: on this game's grace controller a mirrored one is handed over in any state (`Own128::HandOver`:
  the mirror, `MIRROR_CTRL`, `HER_TI` and `LISTEN_ONLY` dropped, line `own 128 while mirrored (state {s}) - handed
  over`); without a mirror only state None is a spawn (`Show`); else `Ignore`. After a handover this game is her
  sender: SHOW with its own 128's arguments (`created` already true when she stands, so the heartbeat starts at once and
  its own later 129 sends the HIDE); the other game, which has its own Melina, logs `not shown: own Melina` until its
  own goes and then mirrors this one. Test `own_128_hands_over_in_any_state`.
- **Fixed: a hide left out of range held every later SHOW back silently until a load.** A hidden mirror whose dismiss
  has not finished within `HIDE_WAIT` (5 s, longer for a dismiss longer than 3 s: `hide_waited_out`) is let go from
  the frame tick (`hidden ({why}) - out of range: her dismiss waits for this player to come back in range | left for
  the load to delete`) and kept as a `Leftover` (no skip, not listen-only) only so that instant_leave's in-place switch
  can still take her down; the leftover is forgotten when her controller is idle again (`the let-go mirror is gone
  (her dismiss ran)`) or at a load. A pending SHOW that waits behind a mirror now logs why after 2 s (`not shown: an
  earlier mirror is still being hidden` / `another player's Melina is mirrored here`, `unseen_reason`), and the "no
  such talk script updating here" line is no longer written for a SHOW whose script was seen (its arm already logged
  its reason; `Pending.seen`). Hide time kept by `Mirror::ask_hide`. Tests `a_hide_out_of_range_is_let_go`,
  `a_new_sequence_hides_the_old_mirror_and_waits`.
- **Fixed: no Remove from the frame tick at the session end.** The tick's only liveness proof was an update in the last
  0.5 s, and a quit to title can free the talk instances in that window. The session end now asks the hide (the
  game's own 129 from her script's next update, where the instance is alive); the synchronous Remove stays only in
  instant_leave's in-place switch (in-world).
- **Fixed: an armed but not yet created mirror at the switch.** `remove_before_switch` reads the controller and
  follows `remove_step(state, spawned, asked)`: a created character goes through the Remove step; armed, not created
  (state None, +0xB0 set): the request byte is written back to 0 (`spawn request taken back before the in-place
  switch (armed, not created)`), so the controller can never create her later, unmirrored, from the sender's
  arguments; else nothing. Test `teardown_takes_back_an_armed_spawn`.
- **Fixed: no switch value restored build 23's hooks.** `solo_rules::melina_mirror_off_at_start()` (as
  `melina_watch_off_at_start`): with `melina_mirror` off in the switch file at start the placement hook is not
  installed and talk commands 128 / 129 get build 23's jump-back log probes (none at all with `melina_watch` off too);
  the mirror then never arms in that run. `LIVE_NAMES` says so. Test
  `melina_mirror_off_at_start_reads_only_an_explicit_off`.
- **Kept, documented: the settle-held line is for flags under 10,000,000 only.** The host's m11_10 arrival (H 02:01:48)
  turned on about 25 map-block Emevd flags (8 and 10 digits) in the same second as 105 against about 10 global ones;
  logging every one would spend the 200-line cap within a few loads, and map-block flags are per world (spec 08's world
  mirror carries them). The question the line answers is whether a global (story-range) arrival flag besides 105 was
  lost, so it stays on ids under 10,000,000; PORT item 132 now says so.

Left open (need a live run): whether a receiver's own grace talk issues 128 while the mirror stands (the handover's
trigger; probed by its line), and how long a dismiss waits out of range in practice (probed by the `out of range`
line).

**Merged into build 24 (2026-12-07):** `melina_mirror` 171 and `roundtable_trip` 172, stamp `[defaults 2026-12-07n]`;
`roundtable_trip_ends_the_table` pins adjacency to `item_dialog_watch` and 172. The old end test is
`rejoin_retry_sits_after_link_lifecycle` in the merged tree (the name the other copies gave it; this copy's
`rejoin_retry_follows_link_lifecycle` was not kept). Kinds 52-53 unchanged. The table's end (184 entries) and the final
stamp `[defaults 2026-12-07u]` are pinned by the combat batch's `parry_claim_watch_sits_after_smooth_enemy`; gates run
on the merged tree (PORT item 132).
