# Fix plan, 2026-12-07b (build 22, test 8)

Owner, after build 22's live session (SEAMLESS-TEST-8; host = the owner, guest = a friend on another PC, both on NEW
characters):

- "We beat the Grafted Scion just to see how the game would react. The guest got the items for beating the grafted
  scion, but they could not press get the items off the screen, pressing the button had no action. The host experienced
  the guest going invisible with the nameplate still above their head. Shortly after, it said the guest has lost
  connection. I then tried to jump off the map to progress, and it kept me in the death falling screen until i pressed
  return to desktop, bringing me to the stranded graveyard."
- "After creating a new character, it told the guest to restart the game to join the host, and upon restarting it said
  the same thing. After the host restarted, and the guest restarted, it kept saying couldnt reach your friend to the
  host and the guest. We could not resolve the issue and that was the end of the tests. Is there a reason we are forced
  to restart to leave and rejoin or is there a way to fix this as well."

Where this plan came from: the build 22 logs of both games, two investigators per problem, a judge per problem who
re-checked their evidence in the logs, the code and (read-only, with `scripts/port/peek.cjs` and the PC's
disassembler) the 2.7.2.0 executable, and a sweep of every log for everything else. The judges' write-ups and listings
stayed in the session scratchpad (`test8/`, not kept in the repo); every fact the specs use is restated in them, in
words and addresses. Nothing in these specs has been built or run in the game.

This folder is separate from `docs/plans/2026-12-07/` (the combat plan, written by another workflow): nothing there is
touched. See "Live switches" for the renumbering that plan needs after this batch.

Logs (H = host, G = guest):
- H run 1 (590 s, the Scion win): `run/unseamless-coop/logs/unseamless_coop-1796622491-1124.log`; H run 2 (272 s,
  after the restart): `run/unseamless-coop/logs/unseamless_coop-1796623088-17712.log`; the host's
  `run/unseamless-coop/launcher.log` (its end).
- The guest's copies forwarded live to the host: `run/unseamless-coop/logs/unseamless_coop-forwarded-1796622491-1124-peer-k84fd21a4.log`,
  `...-1796622491-1124-L2-peer-k84fd21a4.log`, `...-1796623088-17712-peer-k84fd21a4.log`.
- The guest's own uploads, four game runs in order (G1-G4): `dist/session-logs/2026-12-07-05-53-15_Partner_<id>/`
  (4 min 28 s), `2026-12-07-05-56-58_Partner_<id>/` (3 min 38 s), `2026-12-07-06-00-09_Partner_<id>/` (3 min 4 s),
  `2026-12-07-06-03-02_Partner_<id>/` (2 min 48 s); each has `launcher.log`, `message.txt` and
  `logs/unseamless_coop-*.log`.
- **The guest's clock read about 13.5 s ahead of the host's** (13.4-13.5 s on shared events: the boss flag 10010800 at
  H 05:51:40.10 / G 05:51:53.51, flag 1103 at H 05:51:45.13 / G 05:51:58.55, the shared-clock line -13465 ms). The
  specs give each line in its own PC's clock.
- Both games ran `build_id 1a00456-dirty-9e2911a4`, release 22.

Status (2026-12-07): plan written; build 23 holds specs 01-04 (with 01's A1 and C4). Specs 05 and 06 (the rest of the
rejoin fix, owner decision 1) written, nothing of them built. Build 22 = commit f5bfbff (published from 1a00456 plus
the then uncommitted changes; spec 04 item 5).

## What the session showed

### 1. "Restart the game to join" and "Couldn't reach your friend" (high confidence; two defects, both ours)

Two separate faults, each held for the life of one game process, so whichever game had not restarted kept the bad
state. Neither comes from the new characters, the save, the password, the friend check, the builds or anything kept in
a file (live: the host reopened its world in place with its new character at H 05:56:18 with no restart).

- **"Joining again needs a game restart" (guest, on the first join of G2 and G3).** About 119.5 s after the guest's
  world load, with no join running, the game itself called the method our join hook sits on (G 05:55:55.90 and G
  05:59:25.08, 119.53 s and 119.49 s after the load). Our hook took that call for our own join: it landed its socket
  holder on that container and latched "done" for the process. At the next F9 the holder read null, so the join was
  blocked for the whole process and the guest was told to restart (G 05:56:34 and G 05:59:38). G1 joined at +34 s and
  G4 quit to the title at +115 s, so neither reached the mark. (live + code)
- **"Couldn't reach your friend, no response" (both sides).** When one game quits, the other keeps sending to it for
  3-4 s after its goodbye (the host keeps the link while "its link still answers"; the old game-link ping also goes on
  every 2 s). Steam has already dropped the old connection, so those sends open a new one to a player who is gone; it
  fails, and the mod never closes it (Steam's close call is not even bound, and sends do not ask Steam to restart a
  broken connection). Every send of the next link to that friend then fails (EResult 35) for the whole 20 s handshake.
  Seen twice the same way: H run 1 after G2 quit, H run 2 after G3 quit. (live + code)
- **Why restarting both did not clear it:** each restart left the other game holding one of the two faults. The guest
  restarted (G3) while host run 1 held a failed connection; the host restarted (run 2) and linked at once, but G3 had
  been at home 2 minutes and hit the first fault; the guest restarted again (G4) while host run 2 held a failed
  connection from G3's quit.

### 2. The Scion win: rewards, the stuck item screen, the invisible guest, the lost connection

- **Rewards (confirmed, live):** both games got lot 10030 from their own event scripts and +3200 runes each;
  items_both de-duplicated. The guest also got the game's extra reward for a summoned helper (flag 710650).
- **The lost connection (high confidence on the mechanism, medium on the exact trigger).** On a boss kill the original
  game runs "the boss is beaten: the helpers go home, the host ends the session" in both games. The mod blocks only its
  last two steps (the guest's go-home and the leave, which both games tried at K+15 and stay_connected suppressed). The
  steps in between still ran: the guest's game broadcast its departure three times (K+0.5, K+7, K+11), and right after
  the third (H 05:51:51.2) the host's game stopped reading that guest's movement and character messages (0x01: 120
  per 2 s, then 9, then 0; 0x18: 0), while it kept reading every other type and packets kept arriving at about 60/s.
  Each unread message holds a buffer; the guest sent about 2060 of them until the network library's receive pool
  (2048 buffers) ran dry and it closed the link at H 05:52:25.65: "lost connection". (live + static) The sweep's
  first reading ("a consequence of the stuck fall") is wrong: the reads stopped 26 s before the fall.
- **The invisible guest with its name above it (probable, same root):** the host's game hid its copy of the departing
  helper and stopped feeding it; the census kept the copy loaded (4/4, mask 0x496), so it is not the death fade
  build 22 fixed. Our own nameplates are off on the host, so the name was the game's.
- **The item screen that would not close (not proven):** the guest stood still from G 05:51:56.7 to G 05:52:05.1 and
  walked again within half a second of its third departure broadcast; no menu line was logged. Leading candidate: the
  half-finished "helper going home" state, which the original game always ends with a loading screen. Earlier pop-ups
  from the same award path (Melina's, four sessions) closed fine.
- **Not Scion-specific:** this was the first boss ever beaten in a session; every boss kill with a guest present would
  do the same. It is the second link loss caused by one unread message type (the first was build 20's cutscene end).

→ spec 02.

### 3. The host stuck in the death fall (high confidence; our own bug)

In the Chapel the game holds the world owner at 1 HP, so the fall left the host at 1 HP while the game ran its real
death (fall animation, the death flags, the Stranded Graveyard as the respawn grace). About 5 s later the game asked
once to send the host to that respawn point. Our go-home gate skips that request for anyone it thinks is alive in a
session, and "alive" means HP above 0: it skipped the host's own respawn and reported success, and the game never asked
again (H 05:52:22.578, caller rva 0x5a8cdd = the host's death kick; static check). The host was stuck 3 s before the
guest's link dropped; neither the drop nor F10 changed anything. Only the menu quit loaded the respawn the game had
already set up: the Stranded Graveyard. (live + code + static) → spec 03.

### 4. Other findings (the sweep, all low or medium)

- Guest frames of 400-450 ms (8 in about 2.6 min); the hot hooks are not timed, so build 22 vs the friend's PC is
  open. → spec 04 item 1.
- horse_watch logs every flicker of one byte with no cap. → 04.2.
- The forwarded guest log: no clock note, "(repeated N times)" lines with later times, NPC-look probe lines eating the
  join's line budget. → 04.3.
- Character names appear in uploads and forwarded copies. → 04.4.
- Build 22 was published from a "-dirty" tree. → 04.5.
- boss_rules called the host's own HP-floor death "another player's death", and its 5-line cap was used up by one
  event. → spec 03.
- Checked and fine: the "failed" lines are features switched off on purpose, no panics, no hook failed, launcher exits
  all 0, no Steam IDs, IPs, Windows user name or passwords in any log. "attempt 1/2" against `join_attempts = 6` is two
  different counters (the rejoin driver's own 2 per request; `join_attempts` belongs to the older join driver; static).

## The answer to the owner's restart question

No: the game does not need a restart to leave and rejoin. The original game sets up and tears down a session for
every summon, and the original Seamless Co-op lets you leave and join again in the same game. The restart rule is our
mod's own. To join from an offline game, the mod builds one network piece by hand that the game would normally build;
it built it once per game process, and any doubt about that piece blocked joining until a restart, because a missing
piece makes the game crash. Tonight the game itself touched that piece about 2 minutes after the guest loaded in, and
the mod mistook it for its own join. Separately, when one game quit, the other kept a broken Steam connection to that
friend and never closed it, so every new try from that game failed for 1-2 minutes, also after the other side
restarted.

Both are fixable in place: set the piece up only inside our own join and again whenever needed, end a link the moment
a goodbye arrives, and close and reopen the Steam connection ourselves before and after every link. Then "restart" is
never the answer. The judge asked for a short static study and probe lines first (what game code makes that call at
+2 min, and what Steam holds in a fresh game), so this batch ships the research and the probes (spec 01) and the fix
follows in the next plan; owner decision 1 below can move the Steam part into this batch. **Owner decision 1: the
whole fix is built in this batch** (below).

**Cross review (2026-12-07): two parts of that fix are built in this batch** (spec 01, "Cross review"), each under its
own switch (on; off = build 22): the join's network piece is set up only inside the mod's own join or create, so the
game's own call 2 minutes after a load no longer blocks joining (`veto_levers_own_calls`, planned fix A1), and every
side-channel send asks Steam to restart a broken connection instead of failing (`send_auto_restart`, planned fix C4).
Together they cover tonight's two stuck states.

**The rest of the fix is in this batch (owner decision 1), as specs 05 and 06:**
- [05](05-rejoin-in-place-game.md), the game side: the join's network piece is checked and rebuilt inside every own
  join (also after the game released it), a joining guest never latches a block for the process, the host's create
  repairs its container instead of stopping, and the restart sentences are gone (a version the mod cannot handle says
  so instead).
- [06](06-rejoin-in-place-link.md), the Steam side channel: a goodbye ends the link on both sides at once with no
  further send, every link end closes the Steam session (toward a build 22 partner only when that cannot refuse it),
  every link start closes a broken leftover, a refused send repairs itself, a lost link ends on both sides, the old
  game-link ping closes its channel, and a guest whose join failed for a reason that can pass tries again by itself
  while its partner's world is listed (owner decision 4).

With 05 and 06 in, no step of the test sheet needs the stopgap (owner decision 11 is withdrawn): a restart text or a
"Couldn't reach" on any row is a failed row, reported with the logs, and the testers go on with the next row.

## What gets built

Build order = spec order. Probes ship in the same build as the behaviour they support. Spec 01 is research and
probes only (the judge's `build_now` is no); 02 and 03 are behaviour fixes with their probes; 04 is the sweep's
worthwhile items.

| spec | what | switches |
| --- | --- | --- |
| [01](01-rejoin-without-restart.md) | leave and rejoin without a restart: the static study, log-only lines on every veto call, the container cleanup and the establish handler, the Steam connection's full state and end reason, the sends after a goodbye, flags in the upload summary; the fix design written out for the next plan; cross review: its steps A1 and C4 built | `rejoin_watch`, `veto_levers_own_calls`, `send_auto_restart` |
| [02](02-boss-clear-keeps-session.md) | a boss clear keeps the session on both games: the guest's helper-going-home steps do not run (its reward stays), the host drops a member's departure events; a guard so one unread message type never closes a link; boss-clear probes | `boss_clear_stays`, `unread_guard`, `boss_clear_watch` |
| [03](03-death-restart-never-skipped.md) | a death restart's go-home always runs, whatever the HP; a death warp is not a living trip; the host's scripted-loss death is the story's move (the guest follows); a guest's own Scion-win jump moves it on; the death watchdog; gate_start's own-death line | `death_restart_runs`, `death_move_follows` |
| [04](04-session-side-fixes.md) | hot-hook timing for the frame stalls; horse_watch cap; forward filter lines; character names masked in uploads and forwarded copies; publish refuses a dirty tree | `hook_timing` |
| [05](05-rejoin-in-place-game.md) | rejoin in place, the game side (planned fix A2-A4, B, D's join driver): the socket layer built and the holder checked inside every own join, rebuilt after the game released it; no process-long join block; the join's end recorded; the host's create repairs its container, its drain never stops for good; the restart sentences replaced | `join_rebuild`, `host_repair` |
| [06](06-rejoin-in-place-link.md) | rejoin in place, the link (planned fix C1-C3, C5, D's link part, owner decision 4): a goodbye ends the link at once; Steam sessions closed at every end and before a start when broken; refused sends repaired; lost links ended; the old ping's channel closed; the guest retries by itself while the partner's world is listed | `link_lifecycle`, `rejoin_retry` |

Files edited by more than one spec (build in spec order, keep each spec's part separate):
- `solo_rules.rs`: every spec's switches (append in spec order); 03 (`gate_go_home`, `dead_guest_stays`,
  `gate_warp_core`); 04 (`log_condition` timing). Every go-home decision line is spec 03's; spec 02 only asks for its
  reason text.
- `session_probe.rs`: 01 (veto hook, `call_join`, probe hooks, the old game-link ping's lines); 05 (every function
  its "Changes" lists: `log_veto_field`, `land_socket_holder`, `call_join`, `holder_gate`, the join and create
  drivers, `TransportStandupDriver`'s steps and `built`, the cleanup hook); 06 only `TransportStandupDriver::drive_p2p`,
  its new field `last_target` and `ISTEAM_CLOSE_CHANNEL_SLOT`. 05 never touches `drive_p2p` or `target_peer`.
- `steam.rs`: 01; 06 (`Networking`'s close binding, `LinkStatus::queue`/`end_of`, `LobbyDiscovery`'s skip, listing
  and owner reads, `host_exists_verdict`); 05 only the new `logged_on`.
- `coop.rs`: 01; 06 (`run_session`, `run_discovery_inner`, `fail_session`, `SteamP2PTransport`, `SessionEnd`,
  `LinkEnd`, `end_link`, `end_generation`).
- `session_flow.rs`: 05 (the version sentences replacing CANNOT_JOIN's and HOST_CANNOT_OPEN's restart texts,
  `guest_cannot_join`, `key_connect`'s host branch); 06 (`join_failed`, `driver_failed`, `held_failures`, the retry
  sentences).
- `features/auto_session.rs`: 06 only (the retry series).
- `logsend.rs`: 01, 04, 05 (`join rebuilt`, `create repaired`), 06 (`link repaired`, `retried by itself`).
- `net_trace.rs`: 02 (read ages, the 0x0e lines, the departure drop), 04 (hook timing).
- `net_watch.rs`: 02 (the unread guard, the pool-use line), 04 (the frame attribution).
- `boss_rules.rs`: 03 (`gate_start`, `OWN_DEATH_RESTART`, the guest's Scion-win hold rule).
- `follow_host.rs`, `respawn_target.rs`, `travel.rs`: 03.
- `show_players.rs` / `revive_players.rs`: 02 (the re-arm entry).
- `scripts/port/check-source.cjs`: 01, 02, 03 (every new `*_PROLOGUE` and return-site check).

Shared numbers (assigned here; the implementer takes the next free one if the tree moved on)
- PORT items: 120 (01), 121 (02), 122 (03), 123 (04), 124 (05), 125 (06), in docs/PORT-2.7.2.0.md.
- Progress kinds: none new (spec 03 reuses `follow_host::KIND_MOVED`, 27).

## Owner decisions (the defaults the specs use)

All defaults are the judges' recommendations.

| choice | default used |
| --- | --- |
| 1. Build the rejoin fix in this batch | **owner: yes, the whole fix in this batch.** Spec 01's probes with A1 and C4 (built), spec 05 (the game side) and spec 06 (the link), each switchable (off = build 23's behaviour) |
| 2. For that fix: replace the 12-04 rule "levers fire on the first call only; any doubt blocks the process" (C10/R4) with "levers only inside our own join, rebuild when needed, never a permanent block" | yes: applied in spec 05 (A2-A4; the only lasting "not available" is a game version the mod cannot handle) |
| 3. For that fix: a received goodbye ends the host's link at once, instead of keeping it while the partner's link still answers | yes: applied in spec 06 (C1, on both sides, with no send after the goodbye is read) |
| 4. For that fix: retry by itself while the partner's lobby is visible, instead of asking for F9 again | yes: applied in spec 06 (`rejoin_retry`: 3 s to 30 s apart, at most 5 minutes, never after a goodbye, an own leave or a differing build) |
| 5. On a boss clear the guest also keeps the original game's helper reward, on top of the same boss reward the host gets | yes, kept (no item is blocked) |
| 6. After a Scion win the guest jumps off first | the guest moves on to the Stranded Graveyard by itself (its own story move); the host is told and follows when it jumps ("if it happens to the host, it happens to the guest") |
| 7. The host's death restart in the Chapel | the story's move: a living guest follows to the Stranded Graveyard, a held dead guest is released there (the owner's 12-03 rule; no new decision needed) |
| 8. The unread-type guard's discard of old messages | only if spec 02's research R5 shows the game's own read can consume one message safely; otherwise the warning and the re-arm only, and the plan says so |
| 9. Character names in uploaded and forwarded logs | masked (as player tags are); the local log keeps them |
| 10. publish.ps1 with uncommitted changes | refuses unless `-AllowDirty` is given |
| 11. The stopgap for test 9 (until spec 01's fix) | withdrawn: with 05 and 06 in this batch no sheet step needs it; a restart text or "Couldn't reach" is a failed row |

## What only the next live run can prove

One session (SEAMLESS-TEST-9, written when build 23 is published), in this order:
- **01 + 05 + 06, rejoin in place** (no file edits, no toggles; every row must end joined with no restart and no
  "Couldn't reach"; the rows and what each spec's lines must show are in 05 and 06, "Test sheet rows"):
  1. the guest idles at home 3 minutes, then F9 (the foreign veto line names its caller; the join works);
  2. the guest quits to the desktop, relaunches and presses F9 within 30 s;
  3. the host quits to the desktop, relaunches and opens its world again; the guest joins;
  4. the guest presses F10, then F9;
  5. both make new characters; the host opens its new prologue world and the new guest character joins it (its first
     join);
  6. one side pulls its network cable for 30 s (once each side), then the guest rejoins in place (the retry series
     may do it with no F9).
  Proven by: no EResult 35 for a whole handshake, every link end line with its reason and close, no `link kept` after a
  goodbye, the join's and the create's end lines with no lasting stop. A build 22 partner (if one is at hand) still
  links.
- **02**: any boss both players reach (Margit is fine): both get the reward and the guest closes every pop-up; the
  guest stays visible and moving on the host for 20 s and more after the kill; no lost connection; the 0x0e lines name
  the departure ids, the drop lines fire on the host, the guard stays silent.
- **03**: in a fresh prologue world, the Scion's normal scripted loss first (unchanged); then the host jumps off the
  Chapel (alone, with a living guest, with a dead held guest): the host loads at the Stranded Graveyard in about 5 s
  and the guest follows or is released there; one plain death in the open world each way (vanilla); a boss kill's
  "skipped a go-home (caller rva 0x598bdd)" still there on the guest.
- **02 + 03 (if one happens)**: a Scion win: jump, and both reach the Stranded Graveyard.
- **04**: the frame lines name the hooks' share of any long frame; the uploaded `message.txt` summary carries the new
  flags; no character names in the uploads.

## Live switches of this batch

Appended after build 22's last switch (`melina_share_guest_first`, index 144, stamp `[defaults 2026-12-06m]`). All
default on. Testers never edit the switch file: the build ships these values.

| index | name | spec | kind | default | stamp |
| --- | --- | --- | --- | --- | --- |
| 145 | `rejoin_watch` | 01 | probe | on | `[defaults 2026-12-07a]` |
| 146 | `boss_clear_stays` | 02 | behaviour | on | `[defaults 2026-12-07b]` |
| 147 | `unread_guard` | 02 | behaviour | on | b |
| 148 | `boss_clear_watch` | 02 | probe | on | b |
| 149 | `death_restart_runs` | 03 | behaviour | on | `[defaults 2026-12-07c]` |
| 150 | `death_move_follows` | 03 | behaviour | on | c |
| 151 | `hook_timing` | 04 | probe | on | `[defaults 2026-12-07d]` |
| 152 | `veto_levers_own_calls` | 01 (cross review) | behaviour | on | `[defaults 2026-12-07e]` |
| 153 | `send_auto_restart` | 01 (cross review) | behaviour | on | e |
| 154 | `join_rebuild` | 05 | behaviour | on | `[defaults 2026-12-07f]` |
| 155 | `host_repair` | 05 | behaviour | on | f |
| 156 | `link_lifecycle` | 06 | behaviour | on | `[defaults 2026-12-07g]` |
| 157 | `rejoin_retry` | 06 | behaviour | on | g |

The final `LIVE_FILE_STAMP` is `[defaults 2026-12-07g]`; `LIVE_NAMES` and `LIVE_ON` grow from 145 to 158 entries (the
cross review added 152-153 after the merge's 152 entries ending at `[defaults 2026-12-07d]`; 05 and 06 add 154-157).
Each new switch's off gives build 23's behaviour.

**The combat plan in `docs/plans/2026-12-07/` is renumbered after this batch:** its switches 145-149 become 158-162
and its stamps `[defaults 2026-12-07a]`-`d` become `[defaults 2026-12-07h]`-`k` (and its PORT items move past 125).
That renumbering is done when that plan is built, not here (this workflow does not touch that folder).

Existing switches whose meaning grows: `recv_pool_watch` (spec 02: the pool-use line for any unread type, not only
cutscenes), `net_watch` (spec 02: the 0x0e lines ride with it when `boss_clear_watch` is off), `forward_priority`
(spec 04 item 3).

## Gates for the whole batch

`cargo test --workspace`, both clippy runs with `-D warnings` (as in build 22), the release build,
`node scripts/port/check-source.cjs "<eldenring.exe>"` exiting 0 with every new `*_PROLOGUE` and return-site check
listed as `matches` (and `arity ok` for every new forwarding hook), no Cargo.lock change. Each spec's "Research before
code" step is done first (read-only, listings only in the session scratchpad) and its answer recorded in its PORT
item; a research answer that breaks a spec's design stops that spec and is reported, not worked around. Before the
owner publishes: reviewers per spec, a fixer, an independent second review, the test sheet with no switch edits, and a
clean `git status` (spec 04 item 5).

Specs 05 and 06 are built in that order on the tree that holds 01-04 (06 reads 05's `last_join_end`). Each gets its
review and fixes; a separate merge step and a cross review of 05 and 06 together happen only if those reviews find a
lot of problems to work on (owner, 2026-12-07: "Lets only do the merge and extra stuff when there is a lot of problems
to work on.").
