# Fix plan, 2026-12-08 (build 24, the second normal playthrough) -> build 25

Build 24 (published, NOT committed: the working tree is build 24; plans `docs/plans/2026-12-07c/` specs 01-11 and
`docs/plans/2026-12-07/` combat specs 01-04, combat 05 `parry_claims` stopped at research, plus crit co-op on every enemy,
PORT 142; live switches up to 184 `crit_every_enemy`, stamp `[defaults 2026-12-07v]`; reserved, probes only: 164
`guest_in_battle`, 168 `grace_gate_clear`, 169 `award_one_at_a_time`, 176 `revive_full`) was played by the owner (host)
and a friend (guest, another PC) as a normal playthrough: the prologue's Grafted Scion (beaten), Limgrave, Melina at a
grace, travel, NPC summon signs, a boss with parries. The owner reported, word for word:

1. "Beating the Scion works, but since we are forced to die to continue, it never respawned the guest. And trying to
   respawn them at a grace never worked. The host was forced to close the world and the guest had to restart their game
   to continue."
2. "The guest at times experienced the host phasing in and out of existence at times. The host also experienced this
   with the guest as well."
3. "The guest could see the yellow summon sign, but it said the host could not summon. The host walked up and summoned
   the NPC just fine though"
4. "The guest saw and heard melina, but experienced them facing and placed in the wrong direction."
5. "The guest dropped connection while travelling, i had to reopen the world for them to rejoin properly."
6. "The guest did not experience the double talisman pouch bug this time in the test run."
7. "The guest appeared to land parries, but they still took the damage from the boss."
8. "The host and guest was also unable to use spirit summons. It was grayed out."

And three new owner rulings, which replace earlier decisions (2026-12-07c owner decision 8 "Pull the host in", built in
build 24 spec 03, and the old standing rule "only the host skips cutscenes"):
- R1: "If the guest starts the first time cutscene for a boss, it should not pull the host in. The host should get the
  cutscene if they are nearby, the guest is in charge of the cutscene and can skip it like normal with the host
  watching. If the host is not nearby, the host gets no cutscene and the guest can fight the boss on the hosts world like
  its their own while the host chooses to do whatever they want." "The cutscene rule should work the other way around as
  well. If the host walks in, the host controls the cutscene, if the guest is nearby they get the cutscene." "Nearby
  should be like close ish to the fog wall of the boss that started it. The same area chunk I guess?"
- R2: "If the guest/host discovers a lost grace, if the host/guest is nearby to the grace I would also like the Lost
  grace discovered game text to appear with the sound that normally comes after it. The current discovered lost grace
  text should only appear if the host/guest is not near and wouldnt be able to hear the other player discovering it."
  (nearby: the same area chunk / map block as the grace, close to it)
- R3: "I also would like to get rid of the defeated great enemy text prompt that we have, since the games own one appears
  with the sound. The other player should not have to be nearby for the regular game prompt boss defeat to appear."

Where this plan came from: both games' build 24 logs, investigators per report, a judge per report and ruling who
re-checked their evidence in the logs, the code and (read-only, with `scripts/port/peek.cjs`, `check-source.cjs` and
the PC's disassembler) the 2.7.2.0 executable, and two sweeps of every log (build 24's own fixes; everything else). The
judges' write-ups and listings stayed in the session scratchpad (`play11/`, not kept in the repo); every fact the specs
use is restated in them in words and addresses. Nothing in these specs has been built or run in the game.

Logs:
- Host (H): one game run 07:53-08:31 UTC on 2026-12-08 (37 min 55 s, closed normally):
  `run/unseamless-coop/logs/unseamless_coop-1796716391-9884.log`; the guest's lines forwarded live, one file per guest run
  (`...-9884-peer-<tag>.log`, `...-L2-peer-...`, `...-L3-peer-...`, `...-L5-peer-...`; samples only); the host's
  `run/unseamless-coop/launcher.log` (its end); the host's upload `dist/session-logs/2026-12-08-08-31-09_Host_<id>/`.
- Guest uploads (complete, names masked), each with `launcher.log`, `message.txt` and `logs/unseamless_coop-*.log`:
  G1 `dist/session-logs/2026-12-08-07-59-27_Partner_<id>/` (5 min 55 s, closed normally), G2
  `dist/session-logs/2026-12-08-08-32-10_Partner_<id>/` (32 min 35 s, closed normally; flags "retried by itself",
  "session request refused").
- **No crash** in any run; all exits code 0; no panic, firewall trip or ERROR line; all 22 features read ok.
- **Clock:** the specs give times on the shared clock (the host's); the guest's own log time reads about 0.6 s ahead. The
  shared clock's probes are coarse (round trips 216-425 ms against Steam's 73-80 ms; offsets jitter about +-60 ms; sweep
  B B7): good enough to align events, not to time a parry.
- Both games ran build 24 from a dirty tree (build_id `-dirty`), against the "publish from a clean commit" gate of
  2026-12-07c. Build 25 must be committed first, then published.

Status (2026-12-08): plan written, checked, and revised after the plan check and the owner's answers (every design
concern resolved, see "Plan check"); nothing built.

## What the session showed, item by item

### 1. The guest was never respawned after the Scion (high confidence; ours, new in build 24) -> spec 01

After the Scion kill the guest stayed in the same load as a phantom that had seen a boss clear (build 24's
`boss_clear_stays`), and the game's boss clear had set a "stop" byte that the guest's death chain reads. At the forced
death the chain sent its first three steps, read that byte, and stopped silently: no YOU DIED, no trip home. In vanilla
the phantom's trip home 15 s after the kill reloads and clears it. Our code had chosen not to hold that death ("a
guest's own story move") and nothing recovers a death that is not held: the watchdog only logged, and the host's rests
only work on held deaths. The host was fine (its chain has no such check). Any guest death in the same load after a boss
kill would stall the same way. Spec 01 clears the byte at the death start and adds a driver that finishes any stalled
death the game's way.

### 5. The travel drop and the refused rejoin (high on the refusal, low on what raised the drop) -> spec 02

Two faults. The rejoin was refused on purpose by the host's game: every boss kill marks the session "closed to joiners"
and the vanilla boss clear then ends the session 15 s later; we keep the session, so the mark stayed, and the host's game
kicked the returning guest 16 ms after adding it. All three refused rejoins on record followed a boss kill in that
session; a build 21 rejoin with no boss kill held 11 minutes. The drop itself: the guest's own game closed its member for
the host while packets still arrived (21 ms old) and Steam was healthy: the game's transport layer reported the host gone.
Both drops of this kind followed the host's trip out of the Roundtable Hold. What raised it is not known; spec 02 probes
it and makes every drop heal itself (the guest rejoins in about 20 s, no reopen).

### 2. Players blinking in and out (medium) -> spec 03

Two episodes, one each way, each about 25 s until the next load, each starting right after the other player's Torrent
ride ended on the viewing game (at a grace, and entering Stormveil where Torrent is not allowed). The other player's
character flipped between two places about 33 m apart almost every frame. The leading explanation is that the copy's map
frame flips after the ride end; a ride link to the stashed horse copy is not ruled out, and other ride ends did not
flip. Spec 03 researches the mechanism first, corrects it at the ride end, adds a safety net that re-syncs a flickering
partner in about 2.5 s, and takes horse copies off build 24's new enemy sync.

### R1. Boss intros by the walker (high on build 24's behaviour; the new design is research-backed) -> spec 04

Today the host always controls and skips intros, any guest gets the host's intro at any distance, and a guest that walks
in first pulls the host in by a warp (07c decision 8). The game never offers a session guest a skip prompt. Spec 04
makes the walker (host or guest) the controller with the skip, lets a near partner (the batch's one "nearby" rule: the
fog's map block or a neighbouring open-world tile, and within 50 m of the walker at the fog) watch, gives a far partner
nothing and never warps it, and lets a guest start a Margit-type ambush. With the host far (in the same area or in
another one, owner: "Research it"), the walker guest's game runs the boss: the host names the guest the owner of the
fight's blocks, its own start stays held, and its rests and travels never touch the guest's fight. A walker who dies
alone in its fight gets that fight's wipe, not a spectator hold on an absent host.

### 7. Parries that did not count (high) -> spec 05

Each parry was judged twice, once by each game, about a round trip apart, and nothing reconciled the two. The guest's
own game decides the guest's damage; the host's game decides the boss's stagger from its late copy of the guest. Of 15
presses: 3 counted on both (correct), 6 only on the guest's game (no damage, but the boss never staggered and kept
attacking: "appeared to land"), 2 only on the host's game (the guest was hit, then the boss staggered: "took the
damage"), 4 missed. Spec 05 makes the parrier's game the only judge and has the enemy's owner apply the stagger through
the game's own parry step (combat spec 05's design, its stop lifted by live answers).

### 8. Spirit ashes greyed out (high that a monument never opens; medium that the session question is the exact reason) -> spec 06

The bell is usable only after a rebirth monument's talk script opens it. That script asks "is a multiplayer session
on?", which was "yes" on every line; the mod already answers two sibling questions "solo" but missed this one. Since the
host's game starts its session at load, even a host alone had grey ashes. Spec 06 answers "no" to the monuments only,
and fixes spirit sharing so neither game can delete its own spirit or Torrent when both summon; a later summon into a
full set takes the room left, so no spirit fights unseen by the enemies of the other game.

### 3. The guest's sign touch "host could not summon" (high; ours) -> spec 07

The game did not refuse. Our own sign module hooked a game function and then byte-checked the same function, read its
own hook as "the game differs", and switched every gold-sign call off for the session on both PCs. The host then
answered every guest request "busy". The delivery half works live (the NPC the host summoned reached both games). Spec 07
checks before hooking and makes every byte check in the crate read through every hook and patch the mod placed (one
registry, one hook wrapper, one check).

### 4. Melina placed and facing wrong (high) -> spec 08

Our placement hook ran before the game's placement, which then placed her by its own rule around the watching player
(2 m out, facing the watcher) and overwrote our values: on the guest's screen she stood beside the guest, not the seated
host. The log's "0.0 m from the sender's spot" measured the discarded write. Spec 08 copies the resting player's actual
placement after the game's own runs, and fixes two mirrors that were never created at a Stormveil grace.

### 6. No double talisman pouch this time (live) -> no spec

Every kill's item queue filled and emptied 0.1-0.2 s after Y on both PCs; the "replaced dialog" cause never appeared.
One queue on G1 at the Scion kill never emptied (the guest pressed only B, then died and stayed dead: report 1). The
reserved `award_one_at_a_time` (169) stays reserved; the probes keep logging.

### R2 and R3. The game's own banners (high) -> spec 09

The game shows LOST GRACE DISCOVERED only on the player whose own touch found the grace; the other game only lights the
grace. Build 24 showed our text to the host when the guest was beside it, and nothing to the guest beside the host (its
game had already lit the grace silently). The boss felled banner comes from each game's own defeat script, so a player
far away gets nothing from the game; our "defeated a great enemy" text was shown on top of the game's banner at all three
kills. Spec 09 removes that text, raises the game's own felled banner for any player whose game did not show it, and
raises the grace banner (with the place name) for a near partner, keeping our text only for a far one.

### Other findings (the sweeps)

- Taken into specs: world_mirror's memory checks, about 80 % of the host's dropped frames, and its per-world test that
  never passed (spec 10); co-op flags lost on the guest's quit (spec 11); script time-sets forwarded as "pass time" (spec
  12); the missed first wipe at Margit, the grace repair that never takes, fix B on an inactive boss, false "died again",
  repeated "scripted loss" (spec 13); log size up about 15 % instead of down, crit co-op never logged an action, the award
  caller offset, the displaced crash filter (spec 14).
- Not taken (research next, no build-25 change): the world reset left part undone on the guest (B6, 56 cap); our
  condition hooks cost about 1-1.3 ms a frame (B8; a per-frame cache of the 'character type' answer needs a proof it never
  changes within a frame); kill flags coming on after resets (B10); talk differences (Church of Elleh line, Margit's env
  15: B12); grace presses with no rest prompt for 2 s after the rejoin (B13, uncertain); Scion authority flipping 6 times
  in 35 s (combat 01, log only); the revived copy's slide state (07c/09); Melina arrival line (folded into spec 08).
  Checked and fine: no crashes or panics, refusing standup session requests is safe, Y closes the item pop-up on both PCs,
  fast enemy sync at about 17 ms, the guest's Roundtable trip with a declinable follow offer, the guest's freezes of
  358-432 ms are the game's streaming (B11).

## What gets built

Build 25 = these specs, in order. Each spec's "Research before code" is done first, read-only, and its answer recorded
in its PORT item. Probes ship in the same build as the behaviour they support. A research-gated fix stopped by its stop
rule keeps its switch index (later indices never move): its `LIVE_NAMES` text becomes `"reserved: not built in build 25
(see PORT item N)"`, its `LIVE_ON` stays `true`, one install line names why, its probes ship. The research-gated switches
are 190 `ride_end_resync`, 191 `copy_flip_rebuild`, 196 `far_boss_on_guest`, 197 `parry_claims` and 200 `melina_spot`;
each has a fallback design in its spec (research, then the fallback, then a stop only as the last resort). 194
`intro_far_none` is no longer research-gated: its far-guest 0x68 drop needs no research, and its host-far part falls back
to the host as a viewer.

| spec | key | reports | what | switches |
| --- | --- | --- | --- | --- |
| [01](01-guest-death-after-a-boss-kill.md) | `scion_forced_death` | 1 | the guest death chain's stop byte cleared at the death start; a respawn driver finishes any unheld death whose chain stops | 185-186 |
| [02](02-rejoin-after-a-boss-kill-and-travel-drops.md) | `travel_drop` | 5 | a boss kill no longer closes the kept session to joiners; a kicked rejoin reopens the world automatically; a refused guest waits for it; the member state machine probed | 187-188 |
| [03](03-partners-never-blink-after-a-ride.md) | `phasing` | 2 | research the flip; ride-end resync; a flip safety net (correct, then rebuild); horse copies off the enemy floor | 189-192 |
| [04](04-boss-intro-by-the-walker.md) | `cutscene_rule` | R1 | the batch's one "nearby" rule; the walker controls and skips the intro; near partners watch, far ones get nothing and are never warped; with the host far the guest's game runs the boss (block grant), the host free to rest and travel; a lone walker's death is that fight's wipe; Margit-type starts by a guest; mixed builds by a hello bit | 193-196 |
| [05](05-one-parry-verdict.md) | `parry_damage` | 7 | the parrier's game is the only judge; the owner applies the claimed stagger (fallback: the owner's own parry test answers a pending claim); faster claim words | 197 |
| [06](06-spirit-ashes-in-co-op.md) | `spirit_ashes` | 8 | the rebirth monuments see "not multiplayer"; the stateInfo-373 input; sharing never deletes own spirits; a later summon takes the room left (no spirit hidden) | 198-199 |
| [07](07-guest-sign-summons-work.md) | `npc_sign_guest` | 3 | the sign calls checked before our hooks; every byte check reads through every hook and patch the mod placed | none |
| [08](08-melina-where-she-stands.md) | `melina_facing` | 4 | Melina's placement copied from the resting player's game after the game's own (fallback: the game's NPC warp); arming retries and heartbeat re-arms; the Roundtable arrival line | 200-202 |
| [09](09-the-games-own-banners.md) | `game_banners` | R2, R3 | our boss text removed; the game's felled banner for every player; the grace banner for a near partner (the one "nearby" rule), our text for a far one; no grace echo | 203-204 |
| [10](10-world-mirror-without-hitches.md) | `world_mirror_hitches` | sweep | no per-read OS query in world_mirror; its per-world test proven or it stands down | 205 |
| [11](11-co-op-progress-survives-a-quit.md) | `coop_writes_saved` | sweep (1) | a save after co-op writes into the guest's own world; a pending file re-applies lost flags newer than the last save and not changed since | 206 |
| [12](12-only-the-grace-menu-passes-time.md) | `pass_time_menu_only` | sweep | only the guest's grace menu passes the host's time | 207 |
| [13](13-the-first-wipe-and-small-fixes.md) | `first_wipe_and_small_fixes` | sweep | a held death sends its place at once; the grace repair off; fix B only for an active boss; the peer-copy retarget; log fixes | 208 (and 87 off) |
| [14](14-smaller-logs-and-missing-probes.md) | `smaller_logs` | sweep | log caps without losing a proof line; a crit co-op probe; the award caller; the crash filter | none |

Build order: step 0 first, then specs 01-14 in order. Step 0 is built into the base every spec copy starts from, and
holds what other specs call:
- spec 04's core pure part: `unseamless_core::nearby` (new; used by 04 and 09) and the `wipe` additions (`PlaceView`,
  `counts_for_hold`, `down_or_out`, `host_confirms_absent_fight`; called by 01's `gate_start` and `run_step_from_here`,
  and by 04's `absent_fight_notice`), with their tests. Spec 04's coop part is built in its own place.
- spec 07's registry and wrappers: `patch::OURS`, `patch::record_write`, the overlay in `patch::code_matches`,
  `overwrite_landmark` / `nop_landmark` recording, and `hook::place_retn` / `place_jmp_back` / `place_jmp`, with their
  `patch::tests` and `hook::tests` (not the source-scan test). Every spec writes its new hooks and byte checks with them
  (a parallel copy of spec 01-06 has no other way to get them). Spec 07 in its own place does its sign_watch changes,
  the mechanical switch of build 24's call sites and the source-scan test, which then holds for every spec merged after.
Switch accessors: a spec may not call another spec's `live_*` accessor before that spec appends it (indices go in spec
order). Spec 01 therefore reads the `intro_by_walker` rule through `boss_rules::walker_rule()`, a one-line function it
adds returning `true`; spec 04, when it appends 193, changes that body to `solo_rules::live_intro_by_walker()`.

Files edited by more than one spec (build in spec order; each spec keeps to its own functions):
- `solo_rules.rs`: every spec's switches (`enum Live`, `LIVE_NAMES`, `LIVE_ON`, `LIVE_FILE_STAMP`: append in spec
  order); 04 (`log_my_world_now`, `claim_own_blocks`' skip of granted blocks, `reset_busy`'s own-fight wait, the
  existing `STORY_DISTANCE_TEST` retn hook's (`log_story_distance`) call into `boss_start`'s distance-start callback, and the
  CanWarp / grace-usable answers if its research 15 finds such terms); 06 (`log_talk_env`); 07 (its hook sites and
  `code_reads` switched mechanically to the wrappers); 13 (`grace_list_repair`'s default); 14 (`log_talk_line`,
  `log_condition`, the SpEffect log's caps).
- `boss_rules.rs`: 01 (`gate_start`'s own-death branch, `death_watchdog` -> `death_driver`, `release_early` ->
  `run_step_from_here`, `gate_step`, the new `walker_rule()`; they call step 0's `wipe` rules for spec 04 decision 9);
  04 (`boss_bar_here`'s far fight bar, the new `absent_fight_notice` and its one call in `frame()`, `walker_rule()`'s
  body; reads `held_known`); 07 (its `code_reads`
  switched to `patch::code_matches`, mechanical); 13 adds only a log line in `gate_start`'s existing exits and the
  scripted-loss line.
- Core `wipe`: 04 (step 0, additions only). Core `nearby`: 04 (step 0); 09 calls it. Core `combat::caps`: 04
  (`INTRO_WALKER` = 32), 05 (`PARRY_SOLE` = 16). `combat_caps.rs`: 04 (offers 32), 05 (offers 16).
- `follow_host.rs`: 04 only (the offer waits during the own fight). `patch.rs`, `hook.rs`: 07 (the registry and the
  wrappers, built in step 0); `hook::RETN_ARITY` rows appended in spec order by 04 (the bank-2002 handler and
  `0x140A9E190` retn hooks), 05 (slot 9 or the may-hit test) and 08 (the Melina placement). Every module with a build 24
  hook or byte check gets 07's mechanical switch; every spec writes its new ones with step 0's wrappers.
- `cutscene_watch.rs`: 04 (its bank-2002 handler and skip `0x140A9E5D0` log hooks handed to `boss_intro`, its lines kept
  through a call into boss_intro); 07 (mechanical). `enemy_sync.rs`: 03 only (F4, its timer hook, if research 4 says
  so). `combat_watch.rs`: 05 (the slot-7 parry marks), 14 (its caps). `net_watch.rs`: 10 (the slow-frame line), 14 (its
  caps).
- Module lists: core `lib.rs` gains `pub mod` lines for 02, 04 (step 0 and its own), 06, 09, 11, 12 and 14's new
  modules; the coop crate's module list (and feature registration where a module installs hooks) gains `boss_intro`
  (04), `parry_sole` (05) and `game_banner` (09). Each spec adds only its own lines.
- `boss_clear.rs`: 01 (probes P2 and P5 at the guest's skips and after a load); 02 (the new hook on `0x140CB16C0` and
  the static notes).
- `flag_sync.rs`: the progress dispatch (append-only: 04 kinds 62-66, 06 kinds 67 and 69, 09 kind 68); 06 (stone flags local);
  09 (`apply`'s GRACE and KIND_BOSS arms, the Grace setter arm, `tick`); 11 (`home_write`, the setter's superseded
  line, the save completion line, the first-load check); 14 (flag line caps).
- `net_trace.rs`: 04 (the 0x68 drop in the per-member read hook); 09 (4079 and 0xFD2 records, the 16-byte read); 14 (the
  trace window caps).
- `session_probe.rs`: 02 only. `coop.rs` / `progress.rs`: 05 only. `door_watch.rs`: 07 (`code_matches`,
  `install_probe_retn`); 14 (the dump key). `partner_motion.rs`: 03 only. `horse_watch.rs`: 03 only.
- `boss_start.rs` (04) and `boss_watch.rs` (04 reads, 13 edits fix B and the peer arm). `solo_feel.rs`: 04 (one arm in
  the world-test hook for a far fight's events), 11 (save request made `pub(crate)`), 12 (`pass_time_request`,
  `host_pass_time`).
- `scripts/port/check-source.cjs`: 01-06, 08-10, 12 (every new prologue, landmark and arity row); 07 only if it scans
  sign_watch's tables (its research 4).
- `docs/PORT-2.7.2.0.md`: items 143-156 and the corrections each spec names (items 23, 69, 75, 77, 87, 109, 112, 121,
  129, 130, 132, 133, 135, 141, 142; pointers in items 21, 29, 101, 127 and 128 from spec 04).
- New modules: `boss_intro.rs` (04), `parry_sole.rs` (05), `game_banner.rs` (09); core `session_join` (02), `nearby`
  (04, step 0), `boss_intro` (04), `spirits` (06), `banners` (09), `home_flags` (11), `pass_time` (12), `log_budget`
  (14); edited core `death_restart` (01), `motion` (03), `wipe` (04, step 0), `combat` (04 caps bit, 05),
  `melina_mirror` (08), `boss_start` and `fog_rules` (04), `world_mirror` (10), `boss_target` (13).

New hooks of this batch, one owner each: `0x140CB16C0`, `0x1423FA3D0` and the member-state probes (02); the ride-end
after-hook on `0x140478580` (03); the bank-2002 handler `0x140573960` (04, taken over from cutscene_watch's log hook),
`0x140A9E190`, `0x140A9E5D0` (04, taken over from cutscene_watch's skip log hook), and research 15's terms inside existing hooks only; enemy slot 9 `0x140444E30` or the
may-hit test (05) and its apply point (05, R2); `0x1404B8130`, `0x1404B744D`, `0x1404B8690`, `0x1404937DD` (06); the
Melina placement `0x140E9F740` becomes a returning hook (08, same owner); `0x1407676A0` observe hook (09, one hook for both
banners). Every hook goes through 07's wrappers (`hook::place_*`), which record what they wrote. Game calls (no hook): 01
the guest and host death steps, 02 the create driver, 04 `0x140CA39A0` / `0x140CB2450` / `0x140A9E5D0` /
`0x140C96BB0` / `0x140C96A20`, 05 the parry constructor and slot 7, 07 the sign summon, 08 the NPC warp (fallback C
only), 09 `0x1407676A0` and `0x14080EBB0`, 11 the save request.

Shared numbers (the implementer takes the next free one if the tree moved on):
- PORT items: 143 (01), 144 (02), 145 (03), 146 (04), 147 (05), 148 (06), 149 (07), 150 (08), 151 (09), 152 (10), 153
  (11), 154 (12), 155 (13), 156 (14).
- Progress kinds (the highest in use is 61): 62 `KIND_INTRO_NOTICE`, 63 `KIND_SCENE_SKIP`, 64 `KIND_SCENE_PHASE`, 65
  `KIND_BOSS_STARTS`, 66 `KIND_FAR_FIGHT` (04); 67 `KIND_SPIRIT_ROOM` (06); 68 `KIND_BOSS_BANNER` (09); 69
  `KIND_SPIRIT_SLOT` (06, added at its review). The next free kind is 70. Build 24 logs an
  unknown kind as one warn and ignores it. Hello capability bits (combat hello, kind 48; 1, 2, 4, 8 in use): 04 adds
  `INTRO_WALKER` = 32, 05 adds `PARRY_SOLE` = 16 (no kind). Spec 08 appends a field to kind 52 (build 24 ignores trailing
  fields); spec 02 adds the lobby value `usc_reopen`.

## Owner decisions (the defaults the specs use)

The judges' recommendations; only real choices are listed. Nothing here needs an answer before the build.

| choice | default used |
| --- | --- |
| 1. The phasing safety net may remove and rebuild a flickering partner's character (one blink of about 1 s instead of about 25 s of flicker), with "<name> was re-synced" (spec 03) | yes; once per copy per 30 s, at most 3 a session |
| 2. A kept co-op session stays open to joiners after a boss kill, as in Seamless (spec 02) | yes |
| 3. 07c decision 12 (automatic world reopen, "Reopening your world so your partner can rejoin...") | built, but only as the safety net for a kick from another branch; the side lobby is kept |
| 4. The host's game stops judging a claiming partner's parries (replaces combat ruling 2's "apply once"); the scripted refusal is an animation check, not a time window; the force-parry path stays vanilla (spec 05) | yes, yes, yes |
| 5. Which talk scripts are told "not in multiplayer" (env 234); when both players' spirits would overflow the 6-entry set (spec 06) | the rebirth monuments only (others logged); revised by the plan check: the later summon takes the room left and nobody's spirit is hidden (a hidden spirit would fight unseen by the other game's enemies); "own wins" only as the fallback if the game fails a whole group that does not fit, and never on the game that runs a fight's boss |
| 6. A guest's sign request when the host, far from the boss, has no sign for it (spec 07) | not built; a later spec lets the host's game add its own copy of that sign, if the logs show the case |
| 7. R1 details (spec 04): what "near" is; the host in another area (boss block not loaded on the host); a far host's boss bar; the walker dies in a fight the host is not in | near = the batch's one rule (the fog's map block or a neighbouring open-world tile, and within 50 m of the walker at the fog); the host in another area: OWNER ANSWERED "Research it": the guest's game runs the boss (block grant, spec 04 decision 7, research 10-15), the refusal "This boss wakes only while the host is in this area" only as the last-resort fallback; a far host shows no bar (its start is held; in the fallback its bar never counts as its fight); it is that fight's wipe (spec 04 decision 9, called from spec 01) |
| 8. R2 details (spec 09): the near radius; a grace already lit here before the partner found it; "Site of grace added to your own world" from the partner's touch; the place-name popup | the same one rule (the grace's map block or a neighbouring open-world tile, and within 50 m of the grace); no banner and no text (as in solo); hidden (log only) when it comes from the partner's touch or R2 announced it; yes, with the banner |
| 9. R3 details (spec 09): a far player dead or loading at the kill; a third player | the banner late, as soon as it can be seen, up to 60 s; everyone not near gets it |
| 10. A mirrored Melina placed exactly on the watching player's spot (spec 08) | placed there anyway (the game's push separates them) |
| 11. If world_mirror's per-world layout cannot be proven (spec 10) | the mirror's apply stands down for the build (probes only); its hitches go either way |
| 12. The grace-list repair that never takes (spec 13) | switched off (`grace_list_repair` 87 off); its "missing" probe stays |

The owner's standing rules hold throughout: no item is blocked; nothing is blocked because it is multiplayer; a guest can
do by hand everything the host can; what happens to the host happens to the guest; the player who walks in controls and
skips a boss cutscene (R1, replacing "only the host skips"); player-visible messages go through `coop_messages::show`.

## Live switches of this batch

Appended after build 24's last switch (184 `crit_every_enemy`, stamp `[defaults 2026-12-07v]`). All default on. Testers
never edit the switch file: the build ships these values. Each switch's off gives build 24's behaviour.

| index | name | spec | kind | default | stamp |
| --- | --- | --- | --- | --- | --- |
| 185 | `death_gate_clear` | 01 | behaviour | on | `[defaults 2026-12-08a]` |
| 186 | `death_restart_driver` | 01 | behaviour | on | a |
| 187 | `boss_clear_joinable` | 02 | behaviour | on | `[defaults 2026-12-08b]` |
| 188 | `kick_reopen` | 02 | behaviour | on | b |
| 189 | `copy_flip_watch` | 03 | probe | on | `[defaults 2026-12-08c]` |
| 190 | `ride_end_resync` | 03 | behaviour (research-gated) | on | c |
| 191 | `copy_flip_rebuild` | 03 | behaviour (research-gated; drives the rebuild or its F3b fallback) | on | c |
| 192 | `horse_copy_vanilla_sync` | 03 | behaviour | on | c |
| 193 | `intro_by_walker` | 04 | behaviour (also decision 9's hold and wipe inputs) | on | `[defaults 2026-12-08d]` |
| 194 | `intro_far_none` | 04 | behaviour | on | d |
| 195 | `boss_start_distance` | 04 | behaviour | on | d |
| 196 | `far_boss_on_guest` | 04 | behaviour (research-gated) | on | d |
| 197 | `parry_claims` | 05 | behaviour (research-gated) | on | `[defaults 2026-12-08e]` |
| 198 | `spirit_stones` | 06 | behaviour | on | `[defaults 2026-12-08f]` |
| 199 | `spirit_slots` | 06 | behaviour | on | f |
| 200 | `melina_spot` | 08 | behaviour (research-gated) | on | `[defaults 2026-12-08g]` |
| 201 | `melina_rearm` | 08 | behaviour | on | g |
| 202 | `roundtable_arrival_wait` | 08 | behaviour (added by spec 08's build) | on | g |
| 203 | `grace_banner_near` | 09 | behaviour | on | `[defaults 2026-12-08h]` |
| 204 | `boss_banner_far` | 09 | behaviour | on | h |
| 205 | `mirror_cheap_reads` | 10 | behaviour | on | `[defaults 2026-12-08i]` |
| 206 | `coop_write_saves` | 11 | behaviour | on | `[defaults 2026-12-08j]` |
| 207 | `pass_time_menu_only` | 12 | behaviour | on | `[defaults 2026-12-08k]` |
| 208 | `held_death_place` | 13 | behaviour | on | `[defaults 2026-12-08l]` |

Changed existing switches:
- 87 `grace_list_repair`: default **off** from stamp `l` (spec 13; owner decision 12). On = build 24.
- 161 `boss_start_any_player`: unchanged (still lets a guest's body start the fight). R1 replaces its decision-8 warp
  through 193 `intro_by_walker`; with 193 off the warp comes back, so 161 plus 193 off is the old behaviour's fallback.
- 173 `world_mirror`: unchanged as a switch; spec 10's stand-down acts inside it.
- 177 `guest_npc_signs`: unchanged; spec 07 makes it effective.

The final `LIVE_FILE_STAMP` is `[defaults 2026-12-08l]`; `LIVE_NAMES` and `LIVE_ON` grow from 185 to 209 entries
(indices 185-208) whatever the research finds (reserved entries included). Each spec's last-switch test pins its own last
index (01: 186, 02: 188, 03: 192, 04: 196, 05: 197, 06: 199, 08: 202, 09: 204, 10: 205, 11: 206, 12: 207, 13: 208).
Spec 09's removal of our boss text has no switch (ruling R3); specs 07 and 14 have none. Parallel copies: a copy made
from the step 0 base has no switches of the specs before it, so its own entries land at positional indices below the
table's; the merge (in spec order) puts every entry at exactly the table's index and stamp, and each spec's last-index
pin and stamp test is checked on the merged tree, not in its copy. (The plan check added 196
`far_boss_on_guest` to spec 04; every later index moved up by one before anything was built.)

Build 25 merge (final numbers, 2026-12-08): spec 08's build added a third switch, `roundtable_arrival_wait` (202, stamp
`g`, on; off restores build 24's Roundtable arrival path), so every index from spec 09 on is one above the plan's first
table: 203-204 (09), 205 (10), 206 (11), 207 (12), 208 (13). The stamp letters are unchanged (a-l, one per spec that adds
a switch or changes a default; 07 and 14 none). The merged tree has 209 entries; `held_death_place_ends_the_table` pins the
table's end (208, 209 entries) and `[defaults 2026-12-08l]`; every other spec's test pins its own last index and its
first switch's adjacency to the previous spec's last. Research-gated entries built as reserved: 191 `copy_flip_rebuild`,
195 `boss_start_distance` and 196 `far_boss_on_guest` (`LIVE_ON` true). PORT items 143-156, one per spec, in number
order. Progress kinds: 62-66 (04), 67 and 69 (06), 68 (09); hello bits: 16 `PARRY_SOLE` (05), 32 `INTRO_WALKER` (04).

## What normal play will show (no test sheet)

The owner and the friend just play; nobody edits a file or switches anything. In short:
- any guest death after a boss kill: P1 "cleared" and a go-home; a stall shows the driver and the player back up (01);
- every boss kill: the "closed ... opened again" line; any rejoin: no kick; a drop: the member state lines name it (02);
- any ride end: the ride-end line and, if a flip starts, its correction (03);
- the next first-encounter intro: walker, near/far and distance on both games; a guest walker gets the skip; a guest
  fight with the host far: the grant, "runs here", the end and the hand-back, and any host rest or travel meanwhile
  leaving it alone; a lone walker's death: "out" in the hold check and the host's confirmation (04);
- the next parries: "applied ... stagger" per claim, "copy parry left to" for late copies (05);
- the next rebirth monument: the stone-set line and a summon (06);
- every start: "read as charted (13 sites)"; a guest sign touch: "summoned ... joined" (07);
- the next Melina: "placed as on {who}'s game via block" (08);
- graces and boss kills: banner / text / skip lines, no boss text (09);
- the whole session: world_mirror at one OS query a load, a log under half the size, crit lines (10, 14).

Still unknown after this batch, by design answered by lines: what raises the guest's transport "disconnected" (02);
which game code moves a flipping copy (03); `NEAR_M`'s calibration and how the far fight's grant behaves live (04); the
parry apply point and multi-hit swings (05); ESD 2000's logic, the stateInfo-373 source and whether a group spawns what
fits (06); whether the host's tick summon joins (07); the grace banner's sound (09); why crit co-op never acts (14).

## Gates for the whole batch

`cargo test --workspace`, `cargo clippy --release -- -D warnings`, the release build, `node scripts/port/check-source.cjs
"<eldenring.exe>"` exiting 0 with every new prologue and landmark listed as `matches` (and `arity ok` for every new
returning hook), no Cargo.lock change. Each spec's research first (read-only, listings only in the session scratchpad),
its answer in its PORT item. A research answer that breaks a spec's design stops that part (each spec names its stop rule
and fallback) and is reported. Before the owner publishes: reviewers per spec, a fixer, an independent second review, and
a clean `git status` with build 24's tree and build 25 committed (build 24 shipped as `-dirty`).

## Plan check

Independent check, 2026-12-08 (read-only: the specs against the judges' notes, the sweeps and the build 24 code; no code
edited, no cargo, no game).

Checked and consistent: build 24 ends at switch 184 `crit_every_enemy` (`LIVE_NAMES` 185 entries, stamp
`[defaults 2026-12-07v]`); the batch's 185-206 (185-207 after the revision added 196) and stamps a-l agree in every spec; the existing switches named (60, 87,
158, 161, 163, 173, 177, 178) are the right ones; PORT ends at 142, so 143-156 are free; the highest progress kind in use
is 61, so 62-67 are free (62-68 after the revision, 69 taken by spec 06's review); the combat caps use 1, 2, 4 and 8, so `PARRY_SOLE` = 16 is free; every build 24 function the
specs name exists.

Changed in these docs (plain errors):
- README item 7 and spec 05 (three places): "11 presses" -> 15 (3 both + 6 guest only + 2 host only + 4 missed, as the
  judge's own list counts: 9 claims, 2 early presses, 4 misses).
- Spec 01: the driver's "set the stop byte to 1" is on a Client only (decision 1 says the host is never written).
- Spec 03: the F4 heading named no file; `on_enemy_apply` is in `partner_motion.rs`, the timer hook in `enemy_sync.rs`.
- Spec 04: the skip's stop rule named research 4 and 6; research 6 is the near-distance read, the skip depends on 3 and 4.
- Spec 06: `summons.rs` is `crates/unseamless-coop/src/features/summons.rs`.
- Spec 14: its tests named `unseamless_core::log_budget`, which does not exist; the new pure module is added to its
  Changes and to the new-modules list above.
- README: the PORT list gains spec 04's pointers (items 29, 101, 127, 128); the progress-kind note made exact.

Design concerns found by the check (all RESOLVED in these docs on 2026-12-08, after the owner's answers; each
resolution is listed under the concern):
1. Spec 04 decision 7 (owner decision 7): with the boss's block not loaded on the host, a guest walker is refused ("This
   boss wakes only while the host is in this area"). R1 says a guest whose host is not nearby fights the boss in the
   host's world, and nothing may be blocked because it is multiplayer; for a legacy dungeon boss with the host in the
   open world this is the usual far case. It needs the owner's answer (or the block-authority research), not a default.
   RESOLVED (owner: "Research it"): spec 04 decision 7 and research 10-15. The guest walker asks the host for the
   fight's blocks; the host names the guest their owner through the game's own owner map (`0x140C96BB0`, table resend
   `0x140C96A20`), the guest's game answers the fight's world tests as in solo and runs the boss (AI, bar, music, defeat
   script, its own skip); the kill's flags reach the host through KIND_BOSS (written with the block unloaded, research
   12); the host's own events for those blocks stay held and are rebuilt at its next load (research 13); a host load,
   travel or rest leaves the grant alone (research 14). The blocks return to the host at the fight's end. Fallbacks: the
   guest-only owner set; then decision 4's host hold for a loaded block; the refusal message only as the last resort for
   a block the host has not loaded. New switch 196 `far_boss_on_guest` (research-gated), new kind 66 `KIND_FAR_FIGHT`.
2. Spec 04 decision 9 (the walker dies in a fight the host is not in = that fight's wipe) has no change behind it: core
   `wipe::wipe_here` needs no other player alive, so with the far host alive the guest's death is held to spectate an
   absent host; spec 04 changes nothing in `boss_rules` or `wipe`, and spec 01 owns those functions.
   RESOLVED: spec 04 decision 9 with an owner for each part. Step 0 (built before spec 01) adds core
   `wipe::counts_for_hold` (another player holds a death only when alive AND in this fight: its fresh place says fight in
   this area, or with no place its copy stands in the fight's chunk; unknown keeps build 24), `wipe::down_or_out` (alive
   but out of the fight counts as seen for `wipe_here`) and `wipe::host_confirms_absent_fight`. Spec 01 (decision 7)
   calls the first two in `gate_start`'s own-death branch and `run_step_from_here`; spec 04 adds
   `boss_rules::absent_fight_notice` (the host's kind 51 notice for a guest that died in a fight the host is not in) and
   makes a far fight's bar never count as the host's fight (`boss_bar_here`), so a far host's place never says "fight".
3. Spec 04 case B with a far host: the host's own fight is on (event released, bar shown). Not researched: whether the
   game's boss-fight state then stops the host's grace rest or fast travel, and what a host travel or rest (world reset,
   block unload, follow offer) does to the guest's fight. R1 says the host "chooses to do whatever they want".
   RESOLVED: spec 04 decision 11 and research 13-15. In the far fight the host's events are held, so it has no fight
   state at all; in the fallback every term research 15 finds in `CanWarp` (`0x1407C6040`), the grace's usable test
   (`0x1405AB070`) or the rest command is answered "not in a fight" while the host was judged far and has not entered
   (`boss_intro::far_fight_term`). A host rest resets the host's world; the guest's follow of it waits until the guest's
   fight ends (`reset_busy` + `boss_intro::reset_waits`). A host travel or load: the granted blocks stay the guest's
   (research 14; the host's claim skips them); in the fallback a host load that unloads the block ends the guest's fight
   as a leave, with a message, never a pull or a refusal. The follow offer reaches a fighting guest after its fight
   (`follow_host`, `offer_waits`). The host's rest and travel are never refused.
4. Spec 04's stop rule for research 2 reserves `intro_far_none`, which would also drop case A's far-guest 0x68 drop
   (independent of research 2): the stop should keep the far-guest part.
   RESOLVED: `intro_far_none` (194) is no longer research-gated: case A's far-guest 0x68 drop ships whatever research 2
   finds (spec 04 decision 3); research 2's stop now only turns the host-far hold into "the host plays it as a viewer"
   when the block cannot be granted either. The research-gated list above names 196, not 194.
5. "Nearby" differs between spec 04 (the event's block equal and 40 m of the walker) and spec 09 (the same frame, so
   neighbouring open-world tiles count, and 50 m of the grace). The owner said "the same area chunk" for both; one rule
   should be chosen and named.
   RESOLVED: one rule, core `nearby` (spec 04 step 0): the anchor's map block or, for open-world tiles, the same or a
   neighbouring tile (grid x and z each within 1), AND within `NEAR_M` = 50 m of the anchor in one frame (same chunk
   with an unreadable position = near). R1's anchor is the fog (the walker at the first 2002 step), R2's the grace.
   Spec 04 decision 2 and spec 09 decision 2 both call it; the 40 m and "same frame" variants are gone.
6. Spec 03 F3 removes a remote PlayerIns in-world. It needs explicit guards: never while this game spectates that copy
   (spectate re-writes `death_cam_target` to it each frame), during a held death, boss fight, cutscene, load, ride or
   sign summon. Research 3 should cover these, not only "a safe removal".
   RESOLVED: spec 03 decision 4 lists the guards (spectated copy or death camera target, own held death or death
   restart, a boss fight here or the copy fighting or a boss target, a cutscene or under 1 s after, a load or world
   reset, the copy mounted or its ride just ended with the horse copy not yet away, a sign summon, talk, pop-up, follow
   offer or travel wait); pure `motion::rebuild_guard`, a rebuild waits and gives up after 30 s. Research 3 now lists
   every holder of the copy's address or handle, the game's and ours, and the guard for each. Its fallback F3b asks the
   owner for a fresh full state instead of removing the copy.
7. Spec 07 decision 2 does not cover the whole bug class: the overlay reads only `door_watch::code_matches` against hooks
   placed by `install_probe_retn`; about 21 `patch::code_matches` checks and the hooks other modules place directly with
   `hook_closure_*` are not recorded. Research 1's audit must list those, or the goal line must be narrowed.
   RESOLVED (goal kept, not narrowed): spec 07 decision 2 is crate-wide: one registry of the mod's own code writes
   (`patch::OURS`), every hook through `hook::place_*` wrappers that record exactly the changed bytes (the 78 direct
   `hook_closure_*` calls and `install_probe_retn` switched), every byte patch recorded, and every byte check
   (`patch::code_matches`, `door_watch::code_matches`, the 17 local `code_reads`) reading through the registry; a source
   test keeps it so. Research 1's audit lists every check and every write in install order.
8. Spec 01 trigger (c) can act 2 s after a death whose chain is still running normally (about 8.3 s): a host rest then
   calls the step early. `gate_step` refuses the game's own later step, so it should be safe, but the YOU DIED screen
   can be cut short; consider (c) only after the 4042 send.
   RESOLVED: spec 01 decision 5: trigger (c) acts only at the chain's 4042 send plus 3.5 s (the normal 4042 -> 0x1B
   gap is 3.3 s); earlier (c) events are remembered and wait. Decision 6: the driver's stop-byte write follows research 2
   as decision 1 does (no write if a reader outside the death chains exists; `gate_step`'s refusal then stops a late
   step).
9. Spec 04 mixed builds: with a build 24 guest walker and a far build 25 host, the hold ends after 5 s and sends 0x66,
   which may end that guest's intro early (research 3 should say).
   RESOLVED (safe by design): spec 04 decision 12. The combat hello gains `INTRO_WALKER` = 32; a build 25 host uses the
   host-far hold, the far fight and its kinds only toward a guest offering 32, and with a build 24 guest it plays the
   intro as a viewer with no warp (the original handler; vanilla on both), so no 0x66 is ever sent to a guest that does
   not send `SCENE_PHASE`. A build 25 guest is vanilla toward a host without 32. Research 3 still records what a 0x66
   does to a playing scene, for the logs.
10. Spec 11: a pending line re-applied in a later run could set again a flag the player's own later progress turned
    off; re-apply only lines newer than the last confirmed save whose flag was not seen changed since.
    RESOLVED: spec 11 decision 2: the pending file is a journal; a confirmed save drops the lines before it, a change of
    the flag by anything but our re-apply writes a "superseded" line at once, and the first load re-applies only lines
    newer than the last confirmed save, not superseded, and whose flag does not already read as the line's value.

Also resolved with the concerns (the computed revision task, 2026-12-08):
- Spec 06 decision 5 (a partner spirit hidden on one game, and boss targeting): designed out. A later summon into a full
  set takes the room left (the game's own per-member spawn), nobody's spirit is hidden, so every spirit is on both games
  and every enemy can see and target it on the game that runs it. "Own wins" stays only as the fallback if the game fails
  a whole group that does not fit, and never on the game that runs a fight's boss. Research 2 and new research 8.
- Research-gated fixes without a fallback got one: spec 05 R2 (fallback C: the owner's own parry test answers a pending
  claim through the slot-9 hook; the stop only if R1 fails too), spec 08 R-b (fallback C: the game's own NPC warp on her
  first frame, research R-e; the stop only if both fail), spec 03 research 3 (F3b: a fresh full state instead of a
  removal), spec 04 research 10-15 (above). Specs 01 and 07 already had theirs; spec 07's research 3 stop stays the last
  resort after its replay fallback.
- Owner answer: the time of day keeps cycling normally; spec 12 stops only script and load time jumps (unchanged).

## Owner answers (2026-12-08, after the plan)

- Decision 7 (spec 04, the host in another area): "Research it". Build 25 researches the guest's game running a boss
  whose block the host has not loaded and builds it if safe; the refusal message is only the fallback (spec 04 decision
  7, research 10-15; it also covers the host far in the same area).
- The time of day keeps cycling normally; spec 12 stops only script and load time jumps.
- Every other default in "Owner decisions" stands (decision 5 revised by the plan check, decisions 7 and 8 by the one
  "nearby" rule and the owner's answer).

## Second plan check (before the build, 2026-12-08)

Independent, docs only (no code, no cargo, no game). Numbering re-checked against the build 24 tree: switches 185-207
continuous and unique with stamps `2026-12-08a`-`l` (07 and 14 none), PORT items 143-156 one per spec, progress kinds
62-68 unique, caps 16 and 32 free, the existing indices 60, 87, 158, 161, 163, 173, 177 and 178 named right.

Fixed in these docs (plain errors):
- Build order: step 0 now also holds spec 07's registry and hook wrappers (specs 08-14 were told to use wrappers their
  parallel copies could not have); spec 01 reads switch 193 through `boss_rules::walker_rule()` (193 is appended only
  by spec 04, after spec 01's copy); a note on positional switch indices in parallel copies.
- Hook ownership: `0x140A9E5D0` is already hooked by cutscene_watch (log); spec 04 takes it over as it does the
  bank-2002 handler. The EcTestDistance hook is solo_rules' (`log_story_distance`), which calls boss_start's callback.
- Shared files added: `cutscene_watch.rs` (04, 07), `enemy_sync.rs` (03), `combat_watch.rs` (05, 14), `net_watch.rs`
  (10, 14), `hook::RETN_ARITY` rows (04, 05, 08), the core and coop module lists; edited core `world_mirror` (10) and
  `boss_target` (13), each now also in its spec's Changes; check-source owners corrected (07 only if it scans tables).
- Spec 05: the reserve text said "stopped by R2" (R2 has fallback C; the stop is R1 failing too); `combat_caps.rs`
  offers 16. Spec 08: its hook through `hook::place_retn`; R-d given a fallback. Spec 09 R-e: "kind 67" (spirit room)
  -> kind 68. Spec 04 research 9 and spec 10 research 3 given stop rules. The first check's numbers annotated.
