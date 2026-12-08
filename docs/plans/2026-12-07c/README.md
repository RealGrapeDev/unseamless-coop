# Fix plan, 2026-12-07c (build 23, the first normal playthrough)

Build 23 (commit 16c8ac9, published; plans `docs/plans/2026-12-07b/`, PORT items 120-125, live switches up to 157
`rejoin_retry`, stamp `[defaults 2026-12-07g]`) was played by the owner (host) and a friend (guest, another PC) as a
normal playthrough, with no test sheet: the prologue's Grafted Scion loss, Limgrave, Melina, Margit, Stormveil (Gostoc),
Godrick. The owner reported, word for word:

1. "After the Scion loss and the cutscene was over, the host experienced hearing the guest die, and then they were
   instantly alive behind them, but their animations were broken. They were sliding on the ground instead of walking
   properly. Reloading at a grace fixed this."
2. "Melina cutscene played for the guest, but the after part where she sits next to you at the grace, the guest could
   not see or hear her."
3. "The guest still cannot see the gold summon signs."
4. "After being defeated by Margit, I was unable to rest at the grace, the prompt never appeared. Opening the map and
   teleporting to the grace allowed me to rest and the prompt reappeared. The guest experienced still having a boss bar
   until I was able to rest at the grace."
5. "The guest got the talisman pouch, but was unable to remove it from the screen. They had to teleport to a grace to
   get it removed."
6. "The guest experienced a game crash after sitting a grace when Melina appeared on their screen. Attempting to rejoin
   caused further crashes until the host Closed and Reopened the world."
7. "The guest also got their own Melina to the roundtable cutscene and prompt, but clicking yes did nothing."
8. "Gostoc NPC never appeared for the guest at Stormveil. The host was forced to do the talking."
9. "The Godrick Cutscene instantly teleported the guest into the Boss fight, not allowing them to go through the fog
   wall, godrick did not interact with them and the guest had infinite stamina due to not being in combat."
10. "The Guest was unable to walk through the Fog wall if the host went in first. The guest walking in first started the
    boss fight, but it did not attack the guest. When the host died, the boss simply stopped moving and attacking."
11. "The guest walked into a fogwall earlier in the run and the fight script never started until the host walked in as
    well."

Where this plan came from: both games' build 23 logs, two investigators per report, a judge per report who re-checked
their evidence in the logs, the code and (read-only, with `scripts/port/peek.cjs` and the PC's disassembler) the
2.7.2.0 executable, and two sweeps of every log (build 23's own fixes; everything else). The judges' write-ups and
listings stayed in the session scratchpad (`play10/`, not kept in the repo); every fact the specs use is restated in
them, in words and addresses. Nothing in these specs has been built or run in the game.

This folder is separate from `docs/plans/2026-12-07/` (the unbuilt combat plan, written by another workflow). This
batch comes first; that plan was fitted after it on 2026-12-07 (its README's "Fitting After the Fix Batch"; see "Live
switches" below for its numbers).

Logs (H = host, G1-G4 = the guest's four game runs):
- H: one game run 01:40:12-02:26:09 UTC (45 min 57 s, closed normally):
  `run/unseamless-coop/logs/unseamless_coop-1796694012-3364.log`; the guest's lines forwarded live to the host, one file
  per guest run: `run/unseamless-coop/logs/unseamless_coop-forwarded-1796694012-3364-peer-k84fd21a4.log` (G1),
  `...-3364-L2-peer-k84fd21a4.log` (G2), `...-3364-L3-...` (G3), `...-3364-L4-...` (G4) (samples: G1 held back 4,968
  lines); the host's `run/unseamless-coop/launcher.log` (its end); the host's upload
  `dist/session-logs/2026-12-08-02-26-11_Host_<id>/`.
- The guest's own uploads (complete, names masked), each with `launcher.log`, `message.txt` and
  `logs/unseamless_coop-*.log`: G1 `dist/session-logs/2026-12-08-02-02-32_Partner_<id>/` (21 min 43 s),
  G2 `2026-12-08-02-09-05_Partner_<id>/` (6 min 22 s), G3 `2026-12-08-02-10-14_Partner_<id>/` (43 s),
  G4 `2026-12-08-02-25-46_Partner_<id>/` (15 min 19 s). **All four ended in a crash** (exit 0xc0000005; G1 and G4
  wrote a Windows dump on the friend's PC that we do not have).
- A later eldenring.exe on this PC (started 02:32 UTC) has no mod log and is not part of this.
- **Clock**: the guest's clock read about 1.1-1.3 s ahead of the host's (build 23's shared clock lines: +1112..+1195 ms
  in the host's lines, -1167..-1296 ms in the guest's, all night: the same offset seen from each side). The specs give
  each line in its own PC's clock (H / G).
- Both games ran release 23, build id `f5bfbff-dirty-44f71665`: the publish was made from a dirty tree before commit
  16c8ac9 (sweep A F12), so the shipped source may not match a commit exactly. Build 24 is published from a clean commit
  (see "Gates").

Status (2026-12-07): plan written, checked, and revised after the check (every design concern resolved, owner decision
8 answered, the probe-only parts of specs 04, 05 and 09 upgraded to research-then-fix; see "Plan check"); nothing
built. Build 24 = this batch, then the combat plan on top of it.

## What the session showed, report by report

### Crashes (reports 6 and the rejoin crashes; high confidence; ours, new in build 23) -> spec 01

All four guest runs ended in the same crash: the game tried to execute address 1 inside its Steam callback dispatch.
Our transport setup hands the game's connection manager the value 1 where the game keeps a function (the manager's
"may this player connect" callback). Nothing ever called it until build 23, which closes the old game channel when a
link ends; the host's next probe ping then reaches a closed session, Steam asks "may this player connect", and the game
calls address 1. Every crash came 0.3 s after that ping. The same flaw sits on the host's side. Melina, the grace, and
the rest at the moment of report 6 were only what the guest was doing when its session dropped.

What dropped the sessions is older than build 23 and not understood: the game's own "host timed out" leave came right
after a guest rest that followed a boss clear (G2 Margit, G4 Godrick) or during a follow load (G1). The failed rejoin
(G3) went into the host session that stay_connected had kept alive after suppressed leaves; F10/F9 on the host made the
next joins work (medium confidence on why). Spec 01 fixes the crash and probes the drops.

### 9. The Godrick cutscene teleported the guest (high; ours) -> spec 02

Our rule that lets a guest work doors and levers by hand classed Godrick's intro script as a hand interaction (it holds
an ObjAct step), so the guest's game answered "this is my world" and ran the owner's branch: the cutscene with a warp
into the arena. The game's own phantom branch plays the same scene without a warp. "Did not interact with them": in the
first attempt Godrick did hit the guest, including twice after the host died; whether it picked the guest while the
host lived is not logged (spec 04). "Infinite stamina" is the game's free sprint outside battle: the guest's game did
not count itself in battle (inferred; spec 04 researches it and, if safe, keeps the guest in battle by the game's own
setter during the host's fight).

### 10 and 11. Fog walls and boss scripts (high on the cause of 11 and 10's entry halves; low on the boss's behaviour) -> specs 02, 03, 04, 05

- The host's game runs every boss, and every boss start waits for "this game's own player inside the start region". On
  the host only the host's body can start the real fight; the guest's walk through the fog only sets the "traversed"
  flag. That is report 11 (the cave boss started only when the host walked in) and the "guest walked in first" half of
  10 (at Godrick and Margit the host happened to stand inside the start region at the fog). Spec 03.
- Once the host was through, the guest had no way in: the game's own summon walk asks "is this player a co-op
  phantom", and our rule that hides the co-op phantom look answers no; and our guest-first path ends itself as soon as
  the host's flag arrives. Spec 02.
- "The boss did not attack the guest" and "stopped when the host died" are not settled: in the Margit fights the boss
  hit the guest as often as the host, and in both Godrick fights it hit the guest 6-11 s after the host died. The long
  quiet in the last fight followed the phase-2 cutscene, played on the host while its player lay dead and held. No log
  line names a boss's target, and the fight lines ran out at H 02:21:38. Spec 04 researches the target first, then (if
  research makes it safe) has the game's own clear and replan turn a boss away from a dead, held host while another
  player lives; its probes ship either way.
- The host's second Godrick death (H 02:20:27) was not held while the guest fought on (it got YOU DIED and a grace
  respawn): the hold reads the host's copy of the guest, which had not been revived after the first wipe. Spec 05.

### 4. Margit: no grace prompt for the host, a boss bar left on the guest (medium) -> spec 05

- The guest's bar (understood): the guest's reload after the wipe kept the host's fight flag on, so Margit's own event
  put the bar back 2.7 s after the reload; the host's reset notice came later, and clearing a flag does not take a bar
  down. In vanilla the phantom is sent home at a wipe, so this never happens there.
- The host's missing prompt (the gate is unknown): it followed the host's own death respawn at the grace in a session,
  in both lost fights, and a map-travel load cleared it; the grace's own data was fine. The talk log had hit its
  session cap 2 s after the respawn load (H 02:00:53.7), so the decisive lines are missing. Spec 05 fixes the bar, names the prompt's gate statically and clears
  it the game's way after a death restart if research names it; the probe ships either way.

### 5. The talisman pouch stuck on the guest's screen (certain on when, medium on how) -> spec 06

It sticks only on a co-op-phantom guest at a boss kill: our copy of the boss item opens one pop-up, and 5 s later the
original game's helper reward opens a second one while the first is still current; most likely the first is pushed out
of input focus and never closed. The original game's go-home load, which we skip so the session stays, would have swept
it. The probe in build 23 read the wrong dialog.

### 2. Melina at the grace unseen and unheard (high) -> spec 07

Melina at a grace is a character only the resting player's game creates; nothing sends her body. Her lines already
reach the other game, but there is no Melina there to speak them. The same gap goes both ways (the guest's own Melina
was invisible to the host). Spec 07 has the other game create her through its own grace controller, beside the talking
player, listen-only.

### 7. The guest's Roundtable "yes" did nothing (high on why yes did nothing, medium on why it was offered) -> spec 07

The yes only sets flags; the game's own trip event cannot make the trip for a guest in the host's world, and nothing of
ours turned the acceptance into a trip. The offer itself was most likely replayed because a Stormveil block flag the
host has on never reaches the guest (spec 08). Build 23 also leaked the trip flag into the host's world and dropped the
host's arrival flag, so a guest's own save later warped it to the Roundtable at home.

### 8. Gostoc never appeared for the guest (high) -> spec 08

Gostoc was in the guest's game but hidden: his setup event shows him only when a "spot" flag of the Stormveil block is
on in the host's world, and that family of flags (block flags whose thousands digit is 9) is never sent by the game's
own flag sync, nor by the join, nor (by a learner bug) by ours. The guest heard his lines (our talk relay) but could not
see him. The gap is general: most NPC spot flags are in that family.

### 1. The revived guest slid instead of walking (medium) -> spec 09

Build 23's revive woke the host's existing copy of the dead guest with four writes and skipped the rest of the game's
own revive; within a second the copy's death handler ran again, so the host drew a character in its death state moved by
the guest's live positions: the slide. The grace reload made a fresh copy. Spec 09 researches the game's own in-place revive
and uses it if the research makes it safe (owner decision 13; build 23's revive as the fallback); its probes log which
leftover state slid either way.

### 3. The guest cannot see gold summon signs (high) -> spec 10

The guest's game does have the gold sign (placed by the game's own sync), but its per-frame sign rule hides it: a co-op
client has no open co-op slots, which is vanilla's rule for phantoms. Spec 10 has the guest show exactly the signs the
host's game shows, and a guest's touch summons through the host's game. (Build 22's spec named the Furlcalling remedy;
that gates white signs, not gold ones.)

### Other findings (the sweeps)

- Taken into specs: the session-end defects F4 and F8 (spec 01), the unheld host death and the death-restart stuck
  near-miss (spec 05), the grace-list repair that took 0 of 95 times (spec 05, probe), the log budgets that ran out and
  the log's size (spec 11; the fight lines in spec 04), the OS memory-query hitches (spec 11).
- Not taken: boss_clear's guest-side model of what it sends is wrong while the host's backstop works (sweep A F5, low);
  brief invisible copies after joins that the mod's own fix-ups catch (B9, low); the forwarded log copies are samples
  (B11, info). Checked and fine: no panics, links in under 1 s, sessions survive the boss kill itself, death holds and
  spectating work, the foreign veto lever works, the 280-470 ms frames are not our hooks.

## What gets built

Build 24 = this batch, then the combat plan (`docs/plans/2026-12-07/`) built on top of it (see "Files shared with the
combat plan" and "Live switches").

Build order = spec order: crashes first (01), then the guest in boss fights (02 the fog and the intro, 03 the start, 04
the boss's target and the guest's battle state, 05 the wipe, the hold and the grace prompt), then rewards (06), then NPCs
(07, 08), the Scion slide (09), summon signs (10), then the sweep's worthwhile items (11). Each spec's "Research before
code" is done first, read-only. Probes ship in the same build as the behaviour they support. Every spec is built (a
probe spec is built too).

Research-then-fix (revised 2026-12-07): spec 04's boss targeting and battle state, spec 05's grace-prompt gate and spec
09's in-place revive were probe-only in the first draft. Each is now a fix built in this build if its research makes it
safe, each with a written stop rule. A fix stopped by its research keeps its switch index (so later indices never
move): its `LIVE_NAMES` text becomes `"reserved: not built in build 24 (see PORT item N)"`, its `LIVE_ON` stays `true`
(it gates nothing), one install line names why, the probes of that spec ship as written, and the reason goes in the
spec's PORT item. The research-gated switches are 163 `boss_retarget`, 164 `guest_in_battle`, 168 `grace_gate_clear`
and 176 `revive_full`. The same reserved form is used for any other switch whose whole behaviour a spec's stop rule
removes (spec 03's hook, spec 07's mirror or trip, spec 08's mirror), so the indices below never move whatever the
research finds.

| spec | reports | what | switches |
| --- | --- | --- | --- |
| [01](01-session-end-never-crashes.md) | 6, crashes | the standup manager gets a real "may this player connect" callback that refuses (no switch); the crash block names registers, caller, thread and our last game call; probes for the session drops and the refused rejoin, with an in-memory ring of the last 5 s of probe pings flushed around every link end, close, refusal and leave; the fix verdict kept per link; "retried by itself" needs a real try | `session_drop_watch` |
| [02](02-guest-fog-and-boss-intro.md) | 9, 10 | a boss intro keeps the game's own world answers on the guest (no warp, both see the scene, only the host skips); the owner-only instruction list names 2009[4], [6], [8], [11], [12] (ladders 2009[0] and graces 2009[3] stay hand interactions); the summon walk sees the guest as a co-op phantom so it can follow the host in; the guest-first path only while the host is not through | `intro_keeps_world`, `guest_fog_follow` |
| [03](03-boss-starts-for-either-player.md) | 11, 10 | on the host, a boss start counts a living guest's body in the start region, so a guest that walks in first starts the real boss and pulls the host in (owner decision 8); the start waits, never refuses, while the host is loading, in a cutscene, dead or held, and runs the first frame the host is ready; each wait logged | `boss_start_any_player` |
| [04](04-boss-targets-probe.md) | 10, 9 | research first; probes: each boss's target once a second, the guest copy as the host sees it, the guest's battle state and sprint stamina, fight lines with their own caps per fight; fixes if research makes them safe: a boss targeting the dead or held host while another player lives gets the game's own target clear and replan, a boss with no target for 3 s the replan; the guest kept in battle by the game's own setter during the host's fight | `boss_target_watch`, `boss_retarget`, `guest_in_battle` |
| [05](05-boss-wipe-and-grace.md) | 4, 10 | a wipe clears the fight's flags before the guest's reload and a stale bar is taken down (only when a wipe is owed); the host's death notice only after a wipe, ignored by a living guest; a death is held, kept held and spectated while the other player's fresh place says alive; the grace prompt's gate named statically and cleared the game's way after a death restart if research names it, probed after every load in a session either way; the repair and hold-skip reasons logged | `wipe_reset_first`, `grace_gate_watch`, `hold_by_place`, `grace_gate_clear` |
| [06](06-one-reward-popup-at-a-time.md) | 5 | an award that would open a second item pop-up waits until the first closes; a held award is kept on disk until given (it survives a quit or a crash; its pickup flag is set only by the award itself); awards in the frame the dialog opened stay vanilla; the dialog probes | `award_one_at_a_time`, `item_dialog_watch` |
| [07](07-melina-on-both-screens.md) | 2, 7 | Melina mirrored onto the other game by its own grace controller, beside the talking player, listen-only; a guest's Roundtable yes makes the trip, the arrival flags reach both saves, trip flags are never shared | `melina_mirror`, `roundtable_trip` |
| [08](08-world-mirror-npcs.md) | 8 | the guest's view of the host's world gets the NPC spot flags and quest blocks the game never sends (Gostoc appears); the learner's re-assert fix; a presence diff | `world_mirror`, `presence_diff` |
| [09](09-revived-copy-slides.md) | 1 | research first; if safe, a revived copy goes through the game's own in-place revive (gated on its synced HP above 0, with a re-death guard), build 23's revive as the fallback; probes on every revive (the death-done latch, ragdoll, animation at +1/+3/+10 s, a re-death warning) either way | `revive_watch`, `revive_full` |
| [10](10-gold-signs-for-the-guest.md) | 3 | the guest shows exactly the gold signs the host shows; a guest touch summons through the host; field signs mirrored | `guest_npc_signs` |
| [11](11-logs-that-last-and-fewer-hitches.md) | (sweep) | log budgets per load / talk / trace window; a smaller log (the steady heartbeat lines go, spec 01's ping ring stays); OS memory queries limited to 2 ms a frame for budgeted callers (never a decision's caller); a load-long region cache only on a complete static proof, else no cache | `log_budgets`, `os_query_budget` |

Files edited by more than one spec (build in spec order; each spec keeps to its own functions):
- `solo_rules.rs`: every spec's switches (`enum Live`, `LIVE_NAMES`, `LIVE_ON`, `LIVE_FILE_STAMP`: append in spec order);
  02 (`gate_chr_type`, `log_my_world_now`); 05 (`gate_go_home`, the dead-guest reload path, `grace_repair_before` /
  `grace_repair_after`); 07 (`log_talk_env`); 11 (`log_condition`, `log_talk_line`, the SpEffect log's cap).
- `flag_sync.rs`: the progress dispatch match is an append-only table (05 kind 51, 07 kinds 52-53, 08 kinds 54-56, 10
  kinds 57-61; 07 also changes what the KIND_STORY receive does with never-shared ids); 05 (`follow_reset`, new
  `wipe_reset`); 06 (`gate_award_lot`, `give_lot`, `award_lot`, `tick`, new `held_path` / `write_held` / `remove_held` /
  `restore_held`); 07 (`after_set`, `story_flag`, `host_refuses_story`, `home_write` made `pub(crate)`); 08
  (`note_on`, the transient file, a quiet view setter, new `own_script_set_since_load`, `changed_here_lately` made
  `pub(crate)`).
- `boss_rules.rs`: 05 only (`WIPE_OWED`, `wipe_owed`, `wiped_here`, the load-end guard in `frame`,
  `alive_by_copy_or_place`, `gate_start`, `early_frame`, `spectate_early`, `on_death_reset_pending`, `death_watchdog`).
  03 and 04 read its existing public functions only (`held`, `own_death_restart`, `fight_on`, `fight_boss_handles`,
  `others_alive`, `FIGHT_BOSSES`).
- `respawn_target.rs`: 05 (new `fresh_place_alive`); 04 reads `living_in_fight` only.
- `talk_sync.rs`: 07; 11 adds only the read-only `last_spawn_age()`.
- `solo_feel.rs`: 02 (`OWNER_ONLY_INSTRUCTIONS`, `keeps_true_answer`, `boss_fog_own_world`); 03 corrects only the design
  comment on `boss_fog_own_world`.
- `session_probe.rs`: 01 (the callback, the probes, `PING_RING`); 11 removes only the steady "SendP2PPacket #N" / "SYN
  SUPPRESSED" lines and never touches `PING_RING` or its blocks.
- `door_watch.rs`: 11 (`readable_with`); 02, 03 and 08 use it read-only.
- `partner_motion.rs`: 04 only in this batch (`events_tick`); 09 keeps its revived-animation window in
  `revive_players.rs`.
- Registration (re-checked in build 23's code; `app.rs` is not edited by this batch): `mod` lines in `lib.rs` (03
  `boss_start`, 04 `boss_watch`, 06 `item_popup`, 07 `melina_mirror`, 08 `world_mirror`); hook installs appended to
  `solo_rules::install`'s list (03 `boss_start::install`, 06 `item_popup::install` for its byte checks, 07
  `melina_mirror::install`; 08's new hook goes inside the existing `draw_watch::install`, 10's inside
  `sign_watch::install`); per-frame ticks appended to `features/session_actions.rs` `module_ticks` (04
  `boss_watch::tick`, 08 `world_mirror::tick`, and any tick 03, 06 or 07 needs), in spec order.
- `scripts/port/check-source.cjs`: 01, 03, 04, 05, 06, 07, 08, 09, 10 (every new prologue and landmark; 04, 05 and 09
  add theirs only for the fixes their research lets through; 02 and 11 add none).
- `docs/PORT-2.7.2.0.md`: every spec's item; 09 renames item 108's "fade bit"; 10 corrects item 115; 07 marks item
  112's +0x9350 premise disproven.
- Edited by one spec only: `crashdump.rs`, `coop.rs`, `crates/launcher/src/logsend.rs` (01); new `boss_start.rs` (03);
  new `boss_watch.rs` (04); `leave_watch.rs` (05); `items_both.rs`, `boss_clear.rs`, new `item_popup.rs` (06);
  `travel.rs`, `instant_leave.rs`, new `melina_mirror.rs` (07); `draw_watch.rs`, new `world_mirror.rs` (08);
  `revive_players.rs` (09); `sign_watch.rs` (10); `net_trace.rs`, `net_watch.rs`, `features/presence_probe.rs` (11).
  New core modules: `fog_rules` (02), `boss_start` (03), `boss_target` (04), `wipe` (05), `melina_mirror` and
  `roundtable` (07), `world_mirror` (08), `npc_signs` (10); edited core: `motion` (04), `death_restart` (05),
  `revive` (09; it exists since build 22 and gains `Path`, `choose`, `Guard`, `re_death`).

New hooks of this batch (one owner each; checked against every `*_OFFSET` build 23 hooks; the combat plan's are in its
README's "One owner per hook and per game function"):

| hook | owner | note |
| --- | --- | --- |
| EcTestRegionSide's test (RTTI vtable slot 2, address from research 1) | 03 `boss_start.rs` | not door_watch's condition test `0x140577F90` nor its region function `0x140A67800` |
| the grace controller's placement `0x140E9F740` (jump-back) | 07 `melina_mirror.rs` | command 129 `0x140E9F120` stays talk_sync's hook (made returning by 07) |
| the bank-2004 instruction handler `0x140569740` | 08 `draw_watch.rs` | 04 calls only the helpers `0x1402CA4F0` / `0x1402CA830`, never the handler |
| the sign test `0x1406F3440` (Retn) and the sign delete `0x14060BF20` | 10 `sign_watch.rs` | the summon `0x1406F8DB9` stays build 23's sign_watch hook |
| B only (research-gated): BlockClear2_2's result step | 06 `boss_clear.rs` | LeaveAction1 (`0x140598E70`) is already boss_clear's `gate_leave_action`: B extends that hook, never a second one |

Game calls (no hook): 01 the creator once, 04 the clear and replan and R2's setter, 05 the bar-off and the gate
clearer, 07 `0x1405F8DD0` and the Remove step, 09 the revive wrapper `0x1403EDA10`, 10 the summon `0x1406F8DB0` and
the sign add `0x14060BA50`.

Files shared with the combat plan (it is built after this batch, on top of it; neither plan edits the other's
functions; the combat folder was renumbered to 180-184, stamps `s`-`v`, PORT items 137-141 on 2026-12-07, and its
README's "Fitting After the Fix Batch" lists every overlap and hook owner):
- `solo_rules.rs`: its switches are appended after this batch's (see "Live switches").
- `flag_sync.rs`: its dispatch arms for kinds 48-50 sit in the same append-only table as this batch's 51-61.
- `unseamless-core/src/motion.rs` and `partner_motion.rs` `events_tick`: this batch's spec 04 adds
  `EventKind::FightHp` and the per-fight caps (`FIGHT_HP_MAX`, `FIGHT_LINES_MAX`, reset by `fight_started()`); the
  combat plan's spec 01 (P6) then adds `EventKind::Hp` and its boss HP lines. Rule for the merge: an HP line in a boss
  fight uses `FightHp`, outside a fight `Hp`; one kind per line, no second fight cap. The combat plan's spec 03 edits
  `on_chase`, a different function.
- `net_trace.rs`: spec 11 budgets the trace window's existing lines (`DETAIL_MAX`, self-addressed and 0x26 counting);
  the combat plan's fight trace (its 01) and carrier read (its 05) are new functions with the caps their own specs give
  them; its P3 branch sits in `on_message` before the `net_watch` gate and outside spec 11's window budget.
- `net_watch.rs`: spec 11 edits the stats line and the hook-timing caps; the combat plan reads the Steam-id roster
  reader `other_members()` and the partner-load state (made `pub(crate)` by its 02 and 03) and appends `HookSlot`
  entries for its new hooks after any of this batch's.
- `boss_watch.rs` (new in spec 04): the combat plan's spec 04 adds one read-only accessor, `target_now(handle)` (the
  target `boss_watch`'s own once-a-second read stored, for its claim line); no other change.
- Registration: both plans append to `solo_rules::install`'s hook list, `features/session_actions.rs` `module_ticks`
  (where build 23 ticks its per-frame modules) and `lib.rs`; the combat entries come after this batch's.
- `boss_rules.rs`: the combat plan's spec 05 reads the held death only; spec 05 here owns the file.
- `scripts/port/check-source.cjs` and `docs/PORT-2.7.2.0.md`: rows and items appended (combat PORT items 137-141).

Shared numbers (assigned here; the implementer takes the next free one if the tree moved on)
- PORT items: 126 (01), 127 (02), 128 (03), 129 (04), 130 (05), 131 (06), 132 (07), 133 (08), 134 (09), 135 (10), 136
  (11), in docs/PORT-2.7.2.0.md. A research-gated fix that was not built says so, and why, in its spec's item.
- Progress kinds: 51 `KIND_DEATH_RESET` (05; the host sends it only after a wipe, a living guest ignores it); 52
  `KIND_MELINA_SHOW`, 53 `KIND_MELINA_HIDE` (07); 54 `KIND_MIRROR_ASK`, 55 `KIND_MIRROR_IS`, 56 `KIND_PRESENCE` (08);
  57-61 `KIND_SIGN_SHOWN`, `_SUMMON`, `_RESULT`, `_PLACED`, `_GONE` (10). 48-50 stay reserved for the combat plan
  (`KIND_COMBAT_HELLO`, `KIND_PARRY_CLAIM`, `KIND_PARRY_ANSWER`). Build 23 logs an unknown kind as one warn per message
  and ignores it.

## Owner decisions (the defaults the specs use)

All defaults are the judges' recommendations unless marked as the owner's answer. Only real choices are listed.

| choice | default used |
| --- | --- |
| 1. Where the mirrored Melina stands on the other screen | beside the player she talks to, as drawn there (spec 07's placement hook) |
| 2. Whether the watching player's own sit or stand dismisses the mirrored Melina | no: the talking player's game decides when she leaves |
| 3. A guest's yes to Melina's Roundtable offer | only the guest goes, staying in the host's world; the host gets the usual follow offer (as for a guest's fast travel) |
| 4. A guest who has already been to the Roundtable and is offered again | yes still takes it there (harmless) |
| 5. A guest touching a gold sign | summons the NPC into the host's world through the host's game, counted against the host's party limit |
| 6. Field gold signs (Stormhill and the like) | mirrored onto the guest, so every gold sign the host sees, the guest sees |
| 7. The original game's white-phantom helper reward at a boss kill (flag 710650; the host never gets it) | kept, shown as its own pop-up after the boss item ("No item should be blocked") |
| 8. A guest enters a boss fog first while the host is elsewhere | **owner's answer 2026-12-07: "Pull the host in".** The host's start runs its first-encounter branch (the intro, with the warp on the host), so the boss fights both. Safety-only deferrals: while the host is loading, in a cutscene, dead or held, the start waits (the game's own false verdict, re-asked every frame; never refused for good, nothing queued) and runs the first frame the host is ready; each wait is logged. No alternative variant (spec 03 decisions 4-6) |
| 9. A boss keeping a dead, held host as its target: may the mod clear that boss's target by the game's own function while another player lives in the fight? | yes, **built in this build** behind `boss_retarget` if spec 04's research makes it safe (the game's own clear then replan; a boss with no target for 3 s gets the replan alone); stopped by research -> reserved switch, the target lines ship |
| 10. An automatic workaround for the host's missing grace prompt | no automatic travel. **Revised**: if spec 05's research names the gate and the game's own clearer statically, the build clears it once after a death restart in a session (`grace_gate_clear`; not a travel, no load); otherwise map travel stays the workaround and the probe names the gate |
| 11. What counts as a wipe that ends the fight for everyone | only "every player is down" |
| 12. A guest's rejoin refused by a host session kept alive after suppressed leaves (G3) | the host closes and reopens its world automatically with a notice ("Reopening your world so your partner can rejoin..."), planned in the next batch once spec 01's lines confirm the cause; not built now |
| 13. The revive (report 1) | **built in this build** behind `revive_full` if spec 09's research makes it safe: the game's own in-place revive wrapper, after the copy's synced HP is above 0 (up to 10 s), with a re-death guard (one more call, then give up for that load); build 23's revive as the fallback; no message on a repeat re-death (log only); remove-and-rebuild stays rejected |
| 14. The world mirror's scope | the NPC spot groups and quest blocks only; the global groups the join packet carries stay as they are; presence_diff shows whether more is needed |

The owner's standing rules hold throughout: no item is blocked; nothing is blocked because it is multiplayer; a guest can
do by hand everything the host can; what happens to the host happens to the guest; only the host skips cutscenes;
player-visible messages go through `coop_messages::show`. Combat ruling D4 ("We will test it with the hitch") is the
combat plan's and is not touched here.

## What normal play will show (no test sheet)

The owner and the friend just play; nobody edits a file or switches anything. Every spec's "Proof from normal play"
names the lines that settle it. In short:
- any session end: a refusal line instead of a crash, and the flushed ping block around it (01);
- the next boss: the guest follows the host through the fog, or starts the fight first and the host is pulled in (or
  the wait lines while the host loads, watches a cutscene, is dead or held); no warp on the guest at an intro; each
  boss's target every second; after the host dies with the guest alive, the boss turns to the guest (the clear and
  replan lines, if built); the guest's sprint costs stamina in the fight (if built); after a wipe, no bar on the guest;
  a host death while the guest fights is held and spectated (02-05);
- after a death restart at a grace in a session: the prompt there without a travel (the clear line, if built) or the
  gate named by the probe (05);
- the next boss kill with a phantom guest: each pop-up closes with one press; a quit with an award held gives it at the
  next load (06);
- the next Melina at a grace: both see and hear her; a guest's Roundtable yes travels (07);
- the next NPC in a legacy dungeon: the mirror lines and the NPC on the guest (08);
- the next in-session respawn: the revive line naming its path (`full`, `deferred` or `partial`) and no slide (09);
- the next gold sign: the guest's sign_view line and, if touched, the summon (10);
- the whole session: no cap line before the end, a smaller log, budgeted OS queries stopped for the frame once 2 ms
  is spent (one slow ask can still pass the budget; only a proven load-long cache removes it) (11).

Still unknown after this batch, by design answered by the lines (or by the research before code): what drops a session
after a rest; the host's grace prompt gate if research does not name it; whether "did not attack the guest" while the
host lived is only the AI's choice; the boss's 100092xx flags; whether the AI ever leaves the guest's copy out; the
revived copy's leftover state if the game's revive is not built; which NPCs (if any) stay missing.

## Live switches of this batch

Appended after build 23's last switch (`rejoin_retry`, index 157, stamp `[defaults 2026-12-07g]`). All default on.
Testers never edit the switch file: the build ships these values. Each switch's off gives build 23's behaviour. A
research-gated switch whose fix was stopped is reserved (see "What gets built"): it keeps its index and stamp.

| index | name | spec | kind | default | stamp |
| --- | --- | --- | --- | --- | --- |
| 158 | `session_drop_watch` | 01 | probe | on | `[defaults 2026-12-07h]` |
| 159 | `intro_keeps_world` | 02 | behaviour | on | `[defaults 2026-12-07i]` |
| 160 | `guest_fog_follow` | 02 | behaviour | on | i |
| 161 | `boss_start_any_player` | 03 | behaviour | on | `[defaults 2026-12-07j]` |
| 162 | `boss_target_watch` | 04 | probe | on | `[defaults 2026-12-07k]` |
| 163 | `boss_retarget` | 04 | behaviour (research-gated) | on | k |
| 164 | `guest_in_battle` | 04 | behaviour (research-gated) | on | k |
| 165 | `wipe_reset_first` | 05 | behaviour | on | `[defaults 2026-12-07l]` |
| 166 | `grace_gate_watch` | 05 | probe | on | l |
| 167 | `hold_by_place` | 05 | behaviour | on | l |
| 168 | `grace_gate_clear` | 05 | behaviour (research-gated) | on | l |
| 169 | `award_one_at_a_time` | 06 | behaviour | on | `[defaults 2026-12-07m]` |
| 170 | `item_dialog_watch` | 06 | probe | on | m |
| 171 | `melina_mirror` | 07 | behaviour | on | `[defaults 2026-12-07n]` |
| 172 | `roundtable_trip` | 07 | behaviour | on | n |
| 173 | `world_mirror` | 08 | behaviour | on | `[defaults 2026-12-07o]` |
| 174 | `presence_diff` | 08 | probe | on | o |
| 175 | `revive_watch` | 09 | probe | on | `[defaults 2026-12-07p]` |
| 176 | `revive_full` | 09 | behaviour (research-gated) | on | p |
| 177 | `guest_npc_signs` | 10 | behaviour | on | `[defaults 2026-12-07q]` |
| 178 | `log_budgets` | 11 | behaviour (logs) | on | `[defaults 2026-12-07r]` |
| 179 | `os_query_budget` | 11 | behaviour | on | r |

The final `LIVE_FILE_STAMP` is `[defaults 2026-12-07r]`; `LIVE_NAMES` and `LIVE_ON` grow from 158 to 180 entries
whatever the research finds (reserved entries included). Each spec's last-switch test pins its own last index (01: 158,
02: 160, 03: 161, 04: 164, 05: 168, 06: 170, 07: 172, 08: 174, 09: 176, 10: 177, 11: 179). Spec 01's root fix (the
callback), its crash block, its ping ring, the fix-verdict and the logsend flag have no switch: each only removes a
defect or adds a log line around an event that is already rare.

**The combat plan in `docs/plans/2026-12-07/` was renumbered after this batch on 2026-12-07** (its folder already
says so): built after this batch in build 24, its switches are 180-184 (`LIVE_NAMES` 185 entries), its stamps
`[defaults 2026-12-07s]`-`v` (s for its 01, t for its 03's two switches, u for its 04, v for its 05) and its PORT items
137-141. Its own rule that a stopped spec adds no switch (its 05 -> no 184 and no stamp v; its 03 -> no 181-182 and no
stamp t) shifts its later indices down, as its README says. Its progress kinds 48-50 stay (this batch uses 51-61).

**Merged (build 24, 2026-12-07):** this batch's switches are 158-179 exactly as in the table above (reserved entries
164, 168, 169 `award_one_at_a_time` and 176 included; 163 `boss_retarget` is a built behaviour switch: spec 04's fixes A
and B, on by default; corrected by the cross review of build 24), stamps h-r. The combat batch on top took 180
`combat_watch` (s), 181 `fast_enemy_sync` and 182 `smooth_enemy` (t), 183 `parry_claim_watch` (u); its spec 05
stopped at its research, so there is no 184 and no stamp v. The build's `LIVE_NAMES` and `LIVE_ON` have 184 entries
and the final `LIVE_FILE_STAMP` is `[defaults 2026-12-07u]`, pinned by `parry_claim_watch_sits_after_smooth_enemy`.
PORT items 126-141 in number order; progress kinds 48-61 distinct.

## Gates for the whole batch

`cargo test --workspace`, `cargo clippy --release -- -D warnings` (both clippy runs as in build 23), the release build,
`node scripts/port/check-source.cjs "<eldenring.exe>"` exiting 0 with every new prologue and landmark listed as
`matches` (and `arity ok` for every new returning hook), no Cargo.lock change. Each spec's "Research before code" is done
first (read-only, listings only in the session scratchpad) and its answer recorded in its PORT item. A research answer
that breaks a spec's design stops that spec or that fix (each spec names its stop rule) and is reported, not worked
around: a stopped research-gated fix ships as a reserved switch with its probes. Before the owner publishes: reviewers
per spec, a fixer, an independent second review, and a clean `git status`: build 24 is published from a clean commit
(sweep A F12; build 23 shipped as `-dirty`).

## Plan check

An independent check (2026-12-07, read-only against the judges' notes, both games' logs, the code at 16c8ac9 and the
listings) of this README and every spec, before the revision. At the time of the check the switch indices were
158-175; the revision below moved them to 158-179 (stamps `h`-`r` unchanged, PORT items 126-136 and progress kinds
51-61 unchanged). They are free in the code (the last switch is `rejoin_retry` 157, the stamp `[defaults 2026-12-07g]`,
the highest kind 47) and clear of the combat plan's renumbering (now 180-184, `s`-`v`, 137-141, kinds 48-50). All files
stay LF and ASCII.

Plain errors fixed in the docs:
- README and spec 01: the shared clock lines are not "early in the night / later": the host's lines read +1112..+1195 ms
  and the guest's -1167..-1296 ms all night (one offset seen from each side).
- README, report 4: the talk-question cap was hit at H 02:00:53.7, 2 s after the host's respawn load L6 (not "40 s
  before").
- Spec 05: the wipe signal's sources named as the code has them (`gate_start`'s no-other-player-alive exit, and
  `release_early`'s "every other player is down or gone" line, which `gate_start` never writes); the core watchdog is
  `death_restart::stuck_due` with `STUCK_AFTER`, not a `watchdog(..)`.
- Spec 07: `flag_sync::home_write` is private today; the spec now makes it `pub(crate)` for travel.rs.
- Spec 08: `own_script_set_since_load` is new (built on `LocalChanges.by_script`, which today answers only within 90 s);
  `changed_here_lately` exists and is made `pub(crate)`.
- Spec 11: the heartbeat line is "SendP2PPacket #N" (not "SendPNPPacket"); the hook-timing caps live in `net_watch.rs`
  (`HOOK_LINES_MAX` / `HOOK_LONG_LINES_MAX`), not `net_trace.rs`; the "dump once per id" change is dropped: build 23's
  `dump_key` already dumps once per id, and only the start-up scripts 0 and 50 are keyed per block because they differ
  per block. `log_budgets`' file list names session_probe.rs instead of door_watch.rs; the README's door_watch entry
  loses `dump_event`.
- README: solo_feel.rs (02, and 03's comment) added to the files edited by more than one spec.

Design concerns: all ten resolved in the revision of 2026-12-07 (the specs changed; each spec's decisions name the
concern):
1. **Resolved** (spec 05 decision 7). `hold_by_place`'s hold was let go 3 s later by the unchanged release rule
   (`early_frame` counted a missing copy toward `PARTNER_GONE`) and `spectate_early` had no camera target without a
   copy. Now one test, `alive_by_copy_or_place()`, is used by `gate_start`, by `early_frame`'s missing counter and its
   "every other player is down or gone" release (both the copy and a fresh place must say down or gone), and by
   `spectate_early`: with no living copy and a fresh place saying alive, the camera follows that peer's copy at entry
   status 4 even if it reads dead or stale; with no copy at all the death camera stays (no YOU DIED, the hold goes on)
   until a copy appears. Tests in spec 05 pin the F6 case.
2. **Resolved** (spec 05 decision 9). The host sends `KIND_DEATH_RESET` from `gate_go_home` only when its own death
   restart follows a wipe (`boss_rules::wiped_here()`: its hold released by "every other player is down or gone", or
   `gate_start` finding no other player alive by copy or place in a fight). On the guest, `on_death_reset_pending`
   sets `WIPE_OWED` only while this guest is dead, held or in its own death restart; a living guest logs "ignored" and
   owes nothing. Both rules are in the pure `unseamless_core::wipe` with tests.
3. **Resolved** (spec 05 decision 3). The load-end guard acts only on `WIPE_OWED`. Its second arm ("the host's last
   place alive and not in a fight") is no longer a behaviour: it is a log line written when a bar fills without
   `WIPE_OWED` and again 5 s later (the settle), naming the host's place each time; nothing is written. A guest that
   walks in first after a respawn keeps its real bar.
4. **Resolved** (spec 02). The owner-only list names exactly 2009[4] ActivateMultiplayerdependantBuffs, 2009[6]
   IssueBossRoomEntryNotification, 2009[8] SendInvadingPhantomsHome, 2009[11] SendAllPhantomsHome and 2009[12]
   SendAllPhantomsHomeAndUpdateServerPvpStats (emedf names checked), with the other entries spec 02 already listed;
   2009[0] RegisterLadder and 2009[3] RegisterBonfire stay hand interactions, and a test pins that ladder and grace
   scripts are not owner-only.
5. **Resolved** (spec 03 decisions 4-6, research 6; owner decision 8). The owner answered "Pull the host in". The
   verdict is true only while the host is ready (loaded at entry status 4, no cutscene for 1 s, alive, not held, no
   death restart pending); otherwise the game's own false stands, the start script keeps waiting and re-asks every
   frame, so the start runs the first frame the host is ready. Never refused for good; each wait and the late start are
   logged; the deferrals cover every guest-started start; a menu is not a deferral.
6. **Resolved** (spec 06 decisions 3 and 6, research R6-R7). A held award is first written to `held-awards.txt` (the
   mod's own file beside the logs, keyed per character like `pending-melina.txt`); a failed write means no hold. Lines
   left by a quit or a crash are re-issued at the next in-world load of that character, through the same hold rule,
   as plain local awards. The pickup flag is set by the award itself, never before, so nothing can be lost. An award
   in the same frame as the current dialog's open passes as vanilla (the host's multi-lot boss awards are not split);
   R6 checks what vanilla's same-frame awards do with the dialog and, if they also leave a replaced dialog listed yet
   close, the PORT item says the stacked-dialog cause is weaker and B's research becomes the lead.
7. **Resolved** (spec 01 "Ping context", spec 11). Spec 01 owns `PING_RING`: the last 5 s of probe pings and
   SYN-suppressed sends in memory, flushed at every link end, target change, channel 0 close, refused request,
   LEAVE-REQUEST and TEARDOWN, plus the pings of the next 5 s (capped per event and per session). Spec 11 removes only
   the steady per-ping lines and its R4 checks that every proof line of spec 01 and session_probe survives.
8. **Resolved** (spec 11 decision 3; switch renamed `os_query_budget`). The per-frame 2 ms budget ships (never for a
   caller whose answer decides behaviour). The load-long region cache is built only on a complete static proof (R3)
   that the game never releases those regions within a load; anything less and there is no cache at all (the 1 s
   answer life of build 23 stays), with no weaker form.
9. **Resolved** (spec 04 decision 8). `boss_watch` resolves every boss and copy by handle through WorldChrMan with the
   entry-status check on every read; no pointer is kept across frames or loads; the fixes call the game's functions on
   the pointer of that frame's lookup and drop it.
10. **Resolved** (spec 05 decision 7). The new test is named `alive_by_copy_or_place()`, distinct from the existing
    `others_alive()` and `other_player_dead()`.

Revision of 2026-12-07 (after the plan check), besides the concerns:
- Owner decision 8 answered ("Pull the host in"), with the safety-only deferrals above.
- Probe-only parts upgraded to research-then-fix with stop rules: spec 04 (the boss's target: the game's own clear and
  replan; the guest's battle state by the game's own setter), spec 05 (the grace prompt's gate and its clearer), spec
  09 (the game's in-place revive wrapper, build 23's revive as the fallback). Static leads for each were read in the
  session scratchpad and are restated in the specs in words and addresses.
- Switches renumbered 158-179 (four research-gated, reserved if stopped); stamps, PORT items and kinds unchanged.

## Second plan check (both plans together)

An independent check (2026-12-07, read-only against the code at 16c8ac9 and the exe) of this folder together with the
combat plan `docs/plans/2026-12-07/`, before either is built. Numbers: switches 158-179 then 180-184, unique names
(none in build 23's 158 `LIVE_NAMES`), stamps `h`-`r` then `s`-`v`, PORT items 126-136 then 137-141, progress kinds
51-61 and 48-50 (build 23's highest is 47; 38, 39 and 41-43 stay free), each spec's last-switch test pinning its own
index: all continuous and unique. Every new hook has one owner (table under "What gets built"). Files stay LF and
ASCII.

Plain errors fixed in the docs:
- README: the paragraph that said the combat plan still claimed 158-162 and would be renumbered "when built" (it was
  already renumbered to 180-184, `s`-`v`, 137-141); the registration bullet named `app.rs` for installs and ticks,
  where build 23 installs hooks in `solo_rules::install`'s list and ticks modules in `features/session_actions.rs`
  `module_ticks` (`mod` lines in `lib.rs`); specs 03, 04 and 08 said the same and are corrected; the new-hooks table
  added; the "no OS-query hitch over 2 ms" proof line corrected (spec 11).
- Spec 01: "F1, F3, F4 and F8 have no switch" (sweep A's F3 is G3's refused rejoin, probed under
  `session_drop_watch`, not removed); "probe item 3" named the probes that answer G3.
- Spec 03: research 1 also checks that the region test is no address build 23 already hooks; its stop rule now says
  what switch 161 becomes (reserved, as the README's rule).
- Spec 04: the reserved text matched to the README's (`"reserved: not built in build 24 (see PORT item 129)"`).
- Spec 05: R10 called `0x1405F8DD0` the map-travel load; it is the EMEVD WarpPlayer entry, which ends in the warp
  core `0x1405F8E70` that the map travel uses.
- Spec 06: B's "Retn hook on LeaveAction1" would have been a second hook at `0x140598E70` (boss_clear's
  `gate_leave_action`); B now extends that hook; B's prologue row added to check-source.
- Spec 07: test names `105_...` and `11109786_...` are not valid Rust names (`flag_` prefix); research 7 asked that
  the travel tick run on the EMEVD executor's thread (it cannot; the check is that the call needs nothing from the
  executor); the missing stop rules written from its own research items.
- Spec 08: the missing stop rules written from its own research items; research 4 names the handler spec 04 found.
- Spec 09: `unseamless-core/src/revive.rs` is not new (build 22); the spec and the README now say it is extended.
- Spec 11: test name `0x26_...` is not a valid Rust name; the goal, failure path and proof claimed hitches of at most
  2 ms, but a per-frame time budget cannot stop the one 10-35 ms ask that crosses it (only the proven cache can).
- Combat plan: spec 04 uses spec 05's `FastClaim`, `EnemyState`, `Refuse` and `state_check` but is built first (and
  must have them if 05 stops): spec 04 now writes those four, spec 05 the rest; its README's shared-file list says so
  and gains `net_watch.rs` (01, 02, 03); spec 04's cap test name said "per session" for a per-scope cap; spec 03's
  `on_chase` bullet named mode 0 only where its decision extends the floor to higher modes research 4 finds.

Design concerns not fixed here (for the owner or the builder):
1. Spec 04 fix A is not symmetric: it turns a boss away from a dead, held **host**, but not from a dead, held guest
   copy the host's boss may keep as its target while the host lives ("if it happens to the host, it happens to the
   guest"). R1b's answer on whether the AI's search keeps a 0 HP PlayerIns decides whether a peer-copy arm is needed.
2. Spec 11's per-frame OS-query budget cannot remove a single 10-35 ms ask; without R3's complete proof the guest's
   worst hitch per frame is unchanged (only fewer of them). If the owner wants that hitch gone, another plan has to
   move the slow callers off the frame or find the proof.
3. Index rules differ: this batch reserves a stopped switch's index; the combat plan drops it and shifts the later
   ones (a stopped combat 03 would move 183-184 to 181-182 and skip stamp `t`), while combat specs 02, 04 and 05
   cite 181-184 and "185 entries" literally. Using the reserved form there too would keep every cited index true.
4. Spec 06's B rides on the existing `boss_clear_stays` switch: if B misbehaves it cannot be rolled back without also
   rolling back the boss-clear stay (spec 02's rule is one switch per behaviour).
5. Spec 09's re-death guard (call the wrapper once more, then give up for the load) and build 23's own retry in
   revive_players (`revive::MAX_TRIES` 2, `RETRY_AFTER` 3 s, "still faded 3 s after the revive - trying once more")
   both act within 3 s of a revive; the spec does not say whether the `full` path keeps, replaces or skips the old
   retry, so a copy could get up to three revives in one load.
6. Combat D2 turns fast enemy sync off for a whole session while any roster member's hello is unheard (every 3+
   player session in build 24, with the one-link side channel). It is a safety default, not a block of an item, but
   it is a feature withheld because the session is multiplayer; the owner may want to know.
